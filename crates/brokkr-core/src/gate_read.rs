//! Pure opt-in delta-read planning and journal provenance for gate return
//! visits (decision 0109; decision 0154; #1088 Slice 1).
//!
//! Zero I/O, zero clocks, zero process execution (decision 0071 ruling 1).
//! `brokkr-runtime` supplies the repository's Git diff observation and
//! calls [`plan_gate_read`] over the phase's prior settled verdict folded
//! from the journal via [`prior_verdict`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::envelope::{EventEnvelope, EventType};
use crate::findings::{Covered, CoveredHead, EngineWritten, Finding, FindingKey};

// The planner and journal share provenance fields. A plan carries full
// findings, while its record retains only their stable keys.
macro_rules! gate_read_provenance {
    ($(#[$meta:meta])* $name:ident, $finding:ty, $carried:ty) => {
        $(#[$meta])*
        pub enum $name {
            Full {
                trigger: WholeReadTrigger,
                since_head: Option<String>,
                current_head: Option<String>,
                worktree_dirty: bool,
            },
            Delta {
                since_head: String,
                current_head: String,
                changed_files: Vec<String>,
                changed_files_total: usize,
                standing_findings: Vec<$finding>,
                carried_findings: Vec<$carried>,
            },
        }
    };
}

mod carry;
pub mod glob;
mod record;
pub use carry::{CarriedFinding, FindingPlacement};
pub use glob::{DeltaGlob, GlobError};
use record::present;
pub use record::{
    is_commit_id, GateReadInput, GateReadMode, GateReadRecordError, WholeReadTrigger,
};

/// Maximum number of changed paths serialized into a `gate_read` journal
/// record and seat input metadata (`changed_files_total` records the full
/// count when truncated).
pub const MAX_CHANGED_FILES_LIST: usize = 100;

/// Configured read mode on an opting gate seat in `bundle.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateReadPolicyMode {
    Full,
    Delta,
}

/// Opt-in delta-read policy compiled from a gate seat's `gate_read` block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawGateReadPolicy", into = "RawGateReadPolicy")]
pub struct GateReadPolicy {
    pub mode: GateReadPolicyMode,
    pub delta_files_gt: Option<usize>,
    pub delta_touches: Vec<DeltaGlob>,
}

/// Why a gate seat's `gate_read` policy was refused at compile time.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GateReadPolicyError {
    #[error("gate_read.delta_files_gt must be at least 1")]
    ZeroDeltaFilesGt,
    #[error("gate_read with mode 'full' cannot declare '{field}'")]
    DeltaOptionOnFull { field: &'static str },
    #[error("gate_read.delta_touches contains invalid glob '{pattern}': {source}")]
    InvalidGlob {
        pattern: String,
        #[source]
        source: GlobError,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGateReadPolicy {
    mode: GateReadPolicyMode,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    delta_files_gt: Option<usize>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    delta_touches: Option<Vec<String>>,
}

impl TryFrom<RawGateReadPolicy> for GateReadPolicy {
    type Error = GateReadPolicyError;

    fn try_from(raw: RawGateReadPolicy) -> Result<Self, Self::Error> {
        if raw.mode == GateReadPolicyMode::Full {
            if raw.delta_files_gt.is_some() {
                return Err(GateReadPolicyError::DeltaOptionOnFull {
                    field: "delta_files_gt",
                });
            }
            if raw.delta_touches.is_some() {
                return Err(GateReadPolicyError::DeltaOptionOnFull {
                    field: "delta_touches",
                });
            }
        }
        if raw.delta_files_gt == Some(0) {
            return Err(GateReadPolicyError::ZeroDeltaFilesGt);
        }
        let raw_touches = raw.delta_touches.unwrap_or_default();
        let mut globs = Vec::with_capacity(raw_touches.len());
        for pattern in raw_touches {
            let parsed =
                DeltaGlob::parse(&pattern).map_err(|source| GateReadPolicyError::InvalidGlob {
                    pattern: pattern.clone(),
                    source,
                })?;
            globs.push(parsed);
        }
        Ok(Self {
            mode: raw.mode,
            delta_files_gt: raw.delta_files_gt,
            delta_touches: globs,
        })
    }
}

impl From<GateReadPolicy> for RawGateReadPolicy {
    fn from(policy: GateReadPolicy) -> Self {
        Self {
            mode: policy.mode,
            delta_files_gt: policy.delta_files_gt,
            delta_touches: (!policy.delta_touches.is_empty())
                .then(|| policy.delta_touches.into_iter().map(String::from).collect()),
        }
    }
}

impl GateReadPolicy {
    /// Whether this policy opts the gate seat into delta return reads.
    pub fn is_delta(&self) -> bool {
        self.mode == GateReadPolicyMode::Delta
    }
}

/// Prior settled verdict for one stage-scoped gate phase, extracted from the
/// run journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorGateVerdict {
    pub head: Option<String>,
    pub has_covered: bool,
    pub findings_readable: bool,
    pub worktree_dirty: bool,
    pub findings: Vec<Finding>,
}

/// Completeness of the commit-to-commit text diff observed by `brokkr-runtime`
/// (decision 0109 rulings 9 and 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchObservation {
    /// Complete text patch within the 256 KiB patch cap.
    Complete,
    /// Generated patch exceeded the 256 KiB cap (`delta_bytes_gt`).
    ExceedsMaxBytes,
    /// Diff contained binary or `-diff` non-text files, or a gitlink on
    /// either side (`delta_incomplete`).
    IncompleteBinary,
}

/// Pure Git observation supplied by `brokkr-runtime` to [`plan_gate_read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitDiffObservation {
    /// Git failed, timed out, returned invalid paths, or HEAD could not be read.
    Unreadable,
    /// Only optional current HEAD and worktree cleanliness were needed (no prior settled commit to diff).
    HeadOnly {
        current_head: Option<String>,
        worktree_dirty: bool,
    },
    /// Current HEAD was read, and `prior_head` is not an ancestor of it.
    AncestorLost {
        current_head: String,
        worktree_dirty: bool,
    },
    /// Verifying ancestry exceeded the cumulative object byte limit.
    ObjectBudgetExceeded {
        current_head: String,
        worktree_dirty: bool,
    },
    /// Current HEAD was read, and the worktree has uncommitted tracked state,
    /// an untracked path no tracked ignore rule hides, or `assume-unchanged`
    /// or `skip-worktree` state
    /// (decision 0109 rulings 9 and 10).
    WorktreeDirty { current_head: String },
    /// `prior_head` is an ancestor of `current_head` on a clean worktree with
    /// this sorted changed-path set and patch completeness observation.
    Delta {
        current_head: String,
        changed_files: Vec<String>,
        patch: PatchObservation,
    },
}

impl GitDiffObservation {
    fn current_head(&self) -> Option<&str> {
        match self {
            Self::Unreadable => None,
            Self::HeadOnly { current_head, .. } => current_head.as_deref(),
            Self::AncestorLost { current_head, .. }
            | Self::ObjectBudgetExceeded { current_head, .. }
            | Self::WorktreeDirty { current_head }
            | Self::Delta { current_head, .. } => Some(current_head.as_str()),
        }
    }

    fn worktree_dirty(&self) -> bool {
        match self {
            Self::Unreadable | Self::WorktreeDirty { .. } => true,
            Self::HeadOnly { worktree_dirty, .. }
            | Self::AncestorLost { worktree_dirty, .. }
            | Self::ObjectBudgetExceeded { worktree_dirty, .. } => *worktree_dirty,
            Self::Delta { .. } => false,
        }
    }
}

gate_read_provenance! {
    /// Deterministic read plan for a gate visit computed by [`plan_gate_read`].
    #[derive(Debug, Clone, PartialEq, Eq)]
    GateReadPlan, Finding, Finding
}

gate_read_provenance! {
    /// Optional additive `gate_read` payload field on `effect/requested`
    /// (`contracts/gate-read.v1.schema.json`, `event_schema: 1`), validated
    /// through its wire form, which the `record` module owns.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(
        try_from = "record::RawGateReadRecord",
        into = "record::RawGateReadRecord"
    )]
    GateReadRecord, FindingKey, CarriedFinding
}

impl GateReadPlan {
    /// Whether this plan is `Full` or `Delta`.
    pub fn mode(&self) -> GateReadMode {
        match self {
            Self::Full { .. } => GateReadMode::Full,
            Self::Delta { .. } => GateReadMode::Delta,
        }
    }

    /// Compact journal provenance record for `effect/requested.payload["gate_read"]`.
    pub fn to_record(&self) -> GateReadRecord {
        match self {
            Self::Full {
                trigger,
                since_head,
                current_head,
                worktree_dirty,
            } => GateReadRecord::Full {
                trigger: *trigger,
                since_head: since_head.clone(),
                current_head: current_head.clone(),
                worktree_dirty: *worktree_dirty,
            },
            Self::Delta {
                since_head,
                current_head,
                changed_files,
                changed_files_total,
                standing_findings,
                carried_findings,
            } => GateReadRecord::Delta {
                since_head: since_head.clone(),
                current_head: current_head.clone(),
                changed_files: changed_files.clone(),
                changed_files_total: *changed_files_total,
                standing_findings: standing_findings.iter().map(Finding::key).collect(),
                carried_findings: carried_findings.iter().map(CarriedFinding::from).collect(),
            },
        }
    }

    /// Typed `input["gate_read"]` projection shared by runtime and drivers.
    pub fn to_input(&self, patch_summary_path: String) -> GateReadInput {
        match self {
            Self::Full {
                trigger,
                since_head,
                current_head,
                ..
            } => GateReadInput::Full {
                trigger: *trigger,
                since_head: since_head.clone(),
                current_head: current_head.clone(),
            },
            Self::Delta {
                since_head,
                current_head,
                changed_files,
                changed_files_total,
                standing_findings,
                carried_findings,
            } => GateReadInput::Delta {
                since_head: since_head.clone(),
                current_head: current_head.clone(),
                changed_files: changed_files.clone(),
                changed_files_total: *changed_files_total,
                changed_files_truncated: *changed_files_total > changed_files.len(),
                patch_summary_path,
                standing_findings: standing_findings.clone(),
                carried_findings: carried_findings.iter().map(CarriedFinding::from).collect(),
            },
        }
    }

    /// Reconstruct a [`GateReadPlan`] purely from its journaled
    /// [`GateReadRecord`] and the prior settled verdict before that effect
    /// (for deterministic seat-input rebuild on execution/recovery).
    pub fn from_record(
        record: &GateReadRecord,
        prior: Option<&PriorGateVerdict>,
    ) -> Result<Self, GateReadRecordError> {
        match record {
            GateReadRecord::Full {
                trigger,
                since_head,
                current_head,
                worktree_dirty,
            } => Ok(Self::Full {
                trigger: *trigger,
                since_head: since_head.clone(),
                current_head: current_head.clone(),
                worktree_dirty: *worktree_dirty,
            }),
            GateReadRecord::Delta {
                since_head,
                current_head,
                changed_files,
                changed_files_total,
                standing_findings,
                carried_findings,
            } => {
                let mut by_key = prior
                    .into_iter()
                    .flat_map(|verdict| &verdict.findings)
                    .map(|finding| (finding.key(), finding))
                    .collect();
                let standing_findings = hydrate_standing_findings(standing_findings, &mut by_key)?;
                let carried_findings = carry::hydrate(carried_findings, &mut by_key)?;
                if !by_key.is_empty() {
                    return Err(GateReadRecordError::InvalidFindingPartition);
                }
                Ok(Self::Delta {
                    since_head: since_head.clone(),
                    current_head: current_head.clone(),
                    changed_files: changed_files.clone(),
                    changed_files_total: *changed_files_total,
                    standing_findings,
                    carried_findings,
                })
            }
        }
    }
}

fn hydrate_standing_findings(
    refs: &[FindingKey],
    prior: &mut BTreeMap<FindingKey, &Finding>,
) -> Result<Vec<Finding>, GateReadRecordError> {
    refs.iter()
        .map(|key| {
            prior
                .remove(key)
                .cloned()
                .ok_or(GateReadRecordError::InvalidFindingPartition)
        })
        .collect()
}

/// Compute the deterministic [`GateReadPlan`] for an opted-in gate visit.
///
/// Trigger precedence (fail-closed):
/// 1. `first_visit` — no prior settled gate verdict exists for this phase.
/// 2. The prior verdict must be keyed, have a commit head, and have a
///    readable non-empty standing set with no security finding.
/// 3. `unreadable_git` — repository HEAD/ancestry/diff could not be read.
/// 4. `ancestor_lost` — prior reviewed commit is no longer an ancestor of HEAD.
/// 5. `worktree_dirty` — either the current or prior visit observed a dirty worktree.
/// 6. `delta_touches` — any changed path matches a protected glob.
/// 7. `delta_files_gt` — changed file count strictly exceeds configured `N`.
/// 8. `delta_incomplete` — the generated patch contains non-text differences.
/// 9. `delta_bytes_gt` — the generated patch exceeds the byte limit.
///
/// Otherwise, return [`GateReadPlan::Delta`] with a bounded changed-file list and
/// prior standing findings.
pub fn plan_gate_read(
    policy: &GateReadPolicy,
    prior: Option<&PriorGateVerdict>,
    git: GitDiffObservation,
) -> GateReadPlan {
    let current_head = git.current_head().map(str::to_string);
    let current_dirty = git.worktree_dirty();
    if let Some(trigger) = prior_trigger(prior) {
        return GateReadPlan::Full {
            trigger,
            since_head: prior
                .and_then(PriorGateVerdict::valid_head)
                .map(str::to_owned),
            current_head,
            worktree_dirty: current_dirty,
        };
    }
    let prior = prior.expect("a delta candidate has a prior verdict");
    let since_head = prior
        .head
        .as_deref()
        .expect("a delta candidate has a valid head");
    match git {
        GitDiffObservation::Unreadable | GitDiffObservation::HeadOnly { .. } => {
            GateReadPlan::Full {
                trigger: WholeReadTrigger::UnreadableGit,
                since_head: Some(since_head.to_string()),
                current_head,
                worktree_dirty: true,
            }
        }
        GitDiffObservation::AncestorLost {
            current_head,
            worktree_dirty,
        } => GateReadPlan::Full {
            trigger: WholeReadTrigger::AncestorLost,
            since_head: Some(since_head.to_string()),
            current_head: Some(current_head),
            worktree_dirty,
        },
        GitDiffObservation::ObjectBudgetExceeded {
            current_head,
            worktree_dirty,
        } => GateReadPlan::Full {
            trigger: if worktree_dirty || prior.worktree_dirty {
                WholeReadTrigger::WorktreeDirty
            } else {
                WholeReadTrigger::DeltaBytesGt
            },
            since_head: Some(since_head.to_string()),
            current_head: Some(current_head),
            worktree_dirty,
        },
        GitDiffObservation::WorktreeDirty { current_head } => GateReadPlan::Full {
            trigger: WholeReadTrigger::WorktreeDirty,
            since_head: Some(since_head.to_string()),
            current_head: Some(current_head),
            worktree_dirty: true,
        },
        GitDiffObservation::Delta {
            current_head,
            changed_files,
            patch,
        } => decide_delta_triggers(
            policy,
            prior,
            since_head,
            current_head,
            changed_files,
            patch,
        ),
    }
}

fn decide_delta_triggers(
    policy: &GateReadPolicy,
    prior: &PriorGateVerdict,
    since_head: &str,
    current_head: String,
    changed_files: Vec<String>,
    patch: PatchObservation,
) -> GateReadPlan {
    let full = |trigger: WholeReadTrigger| GateReadPlan::Full {
        trigger,
        since_head: Some(since_head.to_string()),
        current_head: Some(current_head.clone()),
        worktree_dirty: false,
    };
    if prior.worktree_dirty {
        return full(WholeReadTrigger::WorktreeDirty);
    }
    if changed_files
        .iter()
        .any(|path| policy.delta_touches.iter().any(|glob| glob.matches(path)))
    {
        return full(WholeReadTrigger::DeltaTouches);
    }
    let total = changed_files.len();
    if policy.delta_files_gt.is_some_and(|limit| total > limit) {
        return full(WholeReadTrigger::DeltaFilesGt);
    }
    match patch {
        PatchObservation::IncompleteBinary => return full(WholeReadTrigger::DeltaIncomplete),
        PatchObservation::ExceedsMaxBytes => return full(WholeReadTrigger::DeltaBytesGt),
        PatchObservation::Complete => {}
    }
    let bounded = changed_files
        .into_iter()
        .take(MAX_CHANGED_FILES_LIST)
        .collect();
    GateReadPlan::Delta {
        since_head: since_head.to_string(),
        current_head,
        changed_files: bounded,
        changed_files_total: total,
        standing_findings: prior.findings.clone(),
        carried_findings: Vec::new(),
    }
}

/// Find the most recent settled gate verdict for `phase` in `events`.
///
/// Strictly stage-scoped: matches only effects requested for `phase` and
/// settled by a valid `transition/decided` with `from == phase` and no
/// schema `problem`. A stage A gate verdict (`stage_a__review`) never leaks
/// into stage B (`stage_b__review`).
pub fn prior_verdict(events: &[EventEnvelope], target_phase: &str) -> Option<PriorGateVerdict> {
    let mut effect_meta: BTreeMap<&str, (&str, Option<bool>)> = BTreeMap::new();
    let mut pending: Option<PriorGateVerdict> = None;
    let mut settled: Option<PriorGateVerdict> = None;

    for event in events {
        match event.event_type {
            EventType::EffectRequested => {
                let id = event.payload.get("effect_id").and_then(Value::as_str);
                let phase = event.payload.get("phase").and_then(Value::as_str);
                if let (Some(id), Some(phase)) = (id, phase) {
                    let requested_dirty = match GateReadRecord::read(&event.payload) {
                        Ok(Some(GateReadRecord::Full { worktree_dirty, .. })) => {
                            Some(worktree_dirty)
                        }
                        Ok(Some(GateReadRecord::Delta { .. })) => Some(false),
                        Ok(None) => None,
                        Err(_) => Some(true),
                    };
                    effect_meta.insert(id, (phase, requested_dirty));
                }
            }
            EventType::EffectSucceeded => {
                let matched = event
                    .payload
                    .get("effect_id")
                    .and_then(Value::as_str)
                    .and_then(|id| effect_meta.get(id).copied())
                    .filter(|(ep, _)| *ep == target_phase);
                if let (Some((_, requested_dirty)), Some(result)) =
                    (matched, event.payload.get("result"))
                {
                    pending = Some(extract_verdict(result, requested_dirty));
                }
            }
            EventType::TransitionDecided => {
                let from = event.payload.get("from").and_then(Value::as_str);
                let has_problem = event.payload.get("problem").is_some_and(|v| !v.is_null());
                if from == Some(target_phase) && !has_problem {
                    if let Some(mut verdict) = pending.take() {
                        verdict.head = verdict
                            .head
                            .or_else(|| fallback_reviewed_head(&event.payload));
                        settled = Some(verdict);
                    }
                }
            }
            _ => {}
        }
    }
    settled
}

/// Same as [`prior_verdict`], stopping before the latest `effect/requested`
/// event with `effect_id` so recovery and retried deduplicated effects rebuild
/// the exact standing findings visible when `effect_id` was requested.
pub fn prior_verdict_before_effect(
    events: &[EventEnvelope],
    phase: &str,
    effect_id: &str,
) -> Option<PriorGateVerdict> {
    let prefix = match events.iter().rposition(|event| {
        event.event_type == EventType::EffectRequested
            && event.payload.get("effect_id").and_then(Value::as_str) == Some(effect_id)
    }) {
        Some(idx) => &events[..idx],
        None => events,
    };
    prior_verdict(prefix, phase)
}

/// A prior verdict whose `covered` or `findings` does not parse cannot say
/// what it read or what it left standing, so it is read as dirty and the next
/// visit reads whole, as a malformed `gate_read` record is (decision 0109).
fn extract_verdict(result: &Value, requested_dirty: Option<bool>) -> PriorGateVerdict {
    let checked = result
        .get(EngineWritten::CheckedHead.field())
        .and_then(Value::as_str)
        .filter(|h| is_commit_id(h))
        .map(str::to_string);
    let covered = result
        .get(EngineWritten::Covered.field())
        .map(Covered::deserialize);
    let covered = covered.transpose().ok().flatten();
    let covered_head = covered.as_ref().and_then(|c| match c.head() {
        CoveredHead::Commit(commit) => Some(commit.clone()),
        CoveredHead::Digest(_) => None,
    });
    let covered_dirty = covered.as_ref().map(Covered::dirty).unwrap_or(true);
    let mut findings = Vec::new();
    let findings_readable = read_findings(result, "findings", &mut findings)
        && read_findings(result, EngineWritten::FollowUps.field(), &mut findings);
    PriorGateVerdict {
        head: checked.or(covered_head),
        has_covered: covered.is_some(),
        findings_readable,
        worktree_dirty: requested_dirty.unwrap_or(false) || covered_dirty || !findings_readable,
        findings,
    }
}

fn read_findings(result: &Value, field: &str, findings: &mut Vec<Finding>) -> bool {
    match result.get(field).map(Vec::<Finding>::deserialize) {
        None => true,
        Some(Ok(mut read)) => {
            findings.append(&mut read);
            true
        }
        Some(Err(_)) => false,
    }
}

impl PriorGateVerdict {
    fn valid_head(&self) -> Option<&str> {
        self.head.as_deref().filter(|head| is_commit_id(head))
    }

    /// The base worth observing for a delta, after prior-verdict whole-read triggers.
    pub fn delta_base(&self) -> Option<&str> {
        if prior_trigger(Some(self)).is_some() {
            return None;
        }
        self.head.as_deref()
    }
}

fn prior_trigger(prior: Option<&PriorGateVerdict>) -> Option<WholeReadTrigger> {
    let Some(prior) = prior else {
        return Some(WholeReadTrigger::FirstVisit);
    };
    if !prior.has_covered {
        return Some(WholeReadTrigger::UnkeyedResult);
    }
    if prior.valid_head().is_none() {
        return Some(WholeReadTrigger::MissingPriorHead);
    }
    if !prior.findings_readable {
        return Some(WholeReadTrigger::UnplaceableFinding);
    }
    if prior.findings.iter().any(Finding::security) {
        return Some(WholeReadTrigger::StandingSecurity);
    }
    if prior.findings.is_empty() {
        return Some(WholeReadTrigger::CleanPrior);
    }
    None
}

fn fallback_reviewed_head(payload: &Value) -> Option<String> {
    let map = payload
        .get("inputs")
        .and_then(|inputs| inputs.get("reviewed_heads"))
        .and_then(Value::as_object)?;
    if map.len() != 1 {
        return None;
    }
    map.values()
        .next()
        .and_then(Value::as_str)
        .filter(|h| is_commit_id(h))
        .map(str::to_string)
}

#[cfg(test)]
mod tests;
