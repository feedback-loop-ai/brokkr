//! Multi-standing Codex rejoin planning and strict engine-origin hands
//! provenance (proposed decision 0056 addendum of 2026-12-08).
//!
//! `CodexRejoinStanding` binds each eligible `(boundary, hands)` coordinate to
//! its exact resume shape (`work-site` or `boxed-workspace`). For
//! `boxed-workspace` (`namespace` + `boxed`), `codex_resume_blocker` is NOT
//! relaxed: only the engine's verified `Origin::Hands` segment (strictly
//! `--sandbox read-only` plus the three `mcp_servers.brokkr.*` `-c` pairs)
//! travels across the rejoin, while every non-hands token still passes through
//! the unchanged `codex_resume_blocker`.

use std::ops::Range;

use serde_json::Value;

use super::{
    build_rejoin_argv, codex_cold, codex_rejoin, codex_resume_blocker, plain_thread_id,
    RejoinCommand, CODEX_SANDBOX_CLASSES,
};
use crate::adapter_data::{sealed_servers, CodexRejoinStanding, TranscriptKind};
use crate::adapters::codex;
use crate::adapters::resume_gate::{resume_assessment, resume_gate};
use crate::adapters::{
    mcp, originating_harness_version, qualify, split_codex_sandbox, split_effort, LaunchPlan,
    ResumeGate,
};
use crate::native_controls::grammar::Bound;
use crate::native_controls::{
    self as controls, Composed, HandsIntent, LaunchRecord, Origin, RebuildRefusal, SealedBoundary,
    SealedServers, Serving,
};

/// The exact three `-c` keys admitted from the engine's verified
/// `hands.workspace` fragment on a boxed Codex rejoin.
const BOXED_HANDS_KEYS: [&str; 3] = [
    "mcp_servers.brokkr.command",
    "mcp_servers.brokkr.args",
    "mcp_servers.brokkr.default_tools_approval_mode",
];

/// Why a Codex rejoin could not be built (decision 0071 ruling 8): typed across
/// `codex_rejoin`, `codex_rejoin_boxed`, `verify_boxed_namespace_hands`, the
/// launch planner, and `codex_serving_command` so no provenance refusal is ever
/// flattened into an uncarriable-argument error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CodexRejoinRefusal {
    /// No sandbox class was present to re-impose on the rejoin.
    SandboxUnavailable,
    /// The sandbox class cannot be re-imposed on this rejoin shape.
    UnsupportedSandbox,
    /// A non-hands argument (or malformed hands fragment) cannot travel on a
    /// rejoin.
    IncompatibleArgv,
    /// Sealed boxed hands provenance or the engine-origin hands range is
    /// missing, unverified, or out of bounds.
    RestrictionsUnavailable,
}

impl CodexRejoinRefusal {
    pub(crate) const fn token(self) -> &'static str {
        match self {
            Self::SandboxUnavailable => "sandbox-unavailable",
            Self::UnsupportedSandbox => "unsupported-sandbox",
            Self::IncompatibleArgv => "incompatible-argv",
            Self::RestrictionsUnavailable => "restrictions-unavailable",
        }
    }
}

impl std::fmt::Display for CodexRejoinRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.token())
    }
}

impl std::error::Error for CodexRejoinRefusal {}

impl From<CodexRejoinRefusal> for RebuildRefusal {
    fn from(refusal: CodexRejoinRefusal) -> Self {
        match refusal {
            CodexRejoinRefusal::SandboxUnavailable => Self::CodexRejoinSandboxUnavailable,
            CodexRejoinRefusal::UnsupportedSandbox => Self::CodexRejoinUnsupportedSandbox,
            CodexRejoinRefusal::IncompatibleArgv => Self::CodexRejoinUncarriableArgument,
            CodexRejoinRefusal::RestrictionsUnavailable => Self::CodexRejoinRestrictionsUnavailable,
        }
    }
}

/// Sealed layout inputs used to locate the engine-origin `hands.workspace`
/// token slice inside a composed Codex `extra` vector. Shared by the planner
/// (`verify_boxed_namespace_hands`) and `check_final` so the range has one home
/// (decision 0071 ruling 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BoxedHandsLayout {
    pub(crate) stands: Option<SealedBoundary>,
    pub(crate) hands_intent: HandsIntent,
    pub(crate) has_boxed_hands: bool,
    pub(crate) hands_len: usize,
    pub(crate) extra_len: usize,
    pub(crate) boundary_len: usize,
    pub(crate) mcp_len: usize,
}

impl BoxedHandsLayout {
    /// Locate the engine-origin `hands.workspace` token range inside `extra`
    /// for a sealed `namespace` boxed Codex launch, or `None` otherwise.
    pub(crate) fn range(self) -> Option<Range<usize>> {
        if self.stands != Some(SealedBoundary::Namespace)
            || self.hands_intent != HandsIntent::Required
            || !self.has_boxed_hands
            || self.hands_len == 0
        {
            return None;
        }
        let tail = self.boundary_len.checked_add(self.mcp_len)?;
        let end = self.extra_len.checked_sub(tail)?;
        let start = end.checked_sub(self.hands_len)?;
        Some(start..end)
    }
}

/// Inputs for planning one Codex launch (parameter object keeping `plan` within
/// decision 0071 ruling 4's parameter ceiling).
pub(super) struct PlanInput<'a> {
    pub(super) bin: &'a str,
    pub(super) isolated: &'a mcp::Isolated,
    pub(super) edge: &'a mcp::Edge<'a>,
    pub(super) composed: &'a Composed,
    pub(super) workdir: &'a str,
    pub(super) session: Option<&'a str>,
    pub(super) input: &'a Value,
}

/// Plan a cold or resumed Codex invocation across all listed
/// [`CodexRejoinStanding`] coordinates.
pub(super) fn plan(p: PlanInput<'_>) -> LaunchPlan {
    let (extra, store) = (p.isolated.argv.as_slice(), codex::store(p.input));
    let (standing, gate) = standing_gate(p.input, p.isolated);
    let probe = vec![p.bin.to_string(), "--version".to_string()];
    let cold = |refusal: Option<&'static str>, version: Option<String>| LaunchPlan {
        command: codex_cold(p.bin, extra, p.workdir, store, &p.composed.managed),
        rejoining: None,
        refusal,
        sandbox: None,
        kind: TranscriptKind::CodexThread.label(),
        harness_version: version,
        wrapper_digest: None,
        persistent: true,
        confirms_from_locator: true,
        effort: None,
    };
    let Some(session) = p.session else {
        let cold_gate = match standing {
            Some(CodexRejoinStanding::BoxedNamespace)
                if matches!(gate, ResumeGate::Enabled { .. })
                    && verify_boxed_namespace_hands(p.input, p.edge, &p.composed.extra)
                        .is_err() =>
            {
                ResumeGate::Disabled("restrictions-unavailable")
            }
            _ => gate,
        };
        let qualification = qualify(&cold_gate, &probe, None);
        return cold(None, qualification.observed);
    };
    if let ResumeGate::Disabled(reason) = &gate {
        return cold(Some(reason), None);
    }
    if !plain_thread_id(session) {
        return cold(Some("invalid-session-id"), None);
    }
    let Some(standing) = standing else {
        return cold(Some("restrictions-unavailable"), None);
    };
    let bound = Bound {
        workdir: p.workdir,
        store,
    };
    let built = match standing {
        CodexRejoinStanding::WorkSiteHarness | CodexRejoinStanding::WorkSiteInline => {
            codex_rejoin(p.bin, extra, p.workdir, store, &p.composed.managed, session)
        }
        CodexRejoinStanding::BoxedNamespace => {
            verify_boxed_namespace_hands(p.input, p.edge, &p.composed.extra).and_then(|range| {
                codex_rejoin_boxed(p.bin, extra, range, bound, &p.composed.managed, session)
            })
        }
    };
    let (command, class) = match built {
        Ok(rejoin) => rejoin,
        Err(refusal) => return cold(Some(refusal.token()), None),
    };
    let qualification = qualify(&gate, &probe, originating_harness_version(p.input));
    if let Some(refusal) = qualification.refusal {
        return cold(Some(refusal), qualification.observed);
    }
    LaunchPlan {
        command,
        rejoining: Some(session.to_string()),
        refusal: None,
        sandbox: Some(class),
        kind: TranscriptKind::CodexThread.label(),
        harness_version: qualification.observed,
        wrapper_digest: None,
        persistent: true,
        confirms_from_locator: true,
        effort: None,
    }
}

/// Resolve the Codex standing from `input`'s `(boundary, hands)` markers and
/// evaluate the shared `resume_gate` and MCP isolation check for that
/// standing's paired shape alone.
fn standing_gate(
    input: &Value,
    isolated: &mcp::Isolated,
) -> (Option<CodexRejoinStanding>, ResumeGate) {
    if resume_assessment(input).is_none() {
        return (None, ResumeGate::Disabled("unsupported-resume"));
    }
    let standing = input
        .get("boundary")
        .and_then(Value::as_str)
        .zip(input.get("hands").and_then(Value::as_str))
        .and_then(|(boundary, hands)| CodexRejoinStanding::lookup(boundary, hands));
    let Some(standing) = standing else {
        return (None, ResumeGate::Disabled("restrictions-unavailable"));
    };
    let gate = match resume_gate(input, standing.shape()) {
        ResumeGate::Enabled { .. } if !isolated.resumes("codex", standing.shape()) => {
            ResumeGate::Disabled("restrictions-unavailable")
        }
        gate => gate,
    };
    (Some(standing), gate)
}

/// Verify that a `BoxedNamespace` launch carries sealed serving inputs, sealed
/// `namespace` boxed hands, and a valid `LaunchRecord` + `launch_arguments`
/// whose `Origin::Hands` segments match the single [`BoxedHandsLayout`] range
/// inside the engine's managed fragment of `composed_extra`.
fn verify_boxed_namespace_hands(
    input: &Value,
    edge: &mcp::Edge<'_>,
    composed_extra: &[String],
) -> Result<Range<usize>, CodexRejoinRefusal> {
    let Some(Ok(sealed)) = edge.sealed() else {
        return Err(CodexRejoinRefusal::RestrictionsUnavailable);
    };
    let Ok(Some(controls)) = controls::managed(input) else {
        return Err(CodexRejoinRefusal::RestrictionsUnavailable);
    };
    let Some(raw_record) = input.get("launch_record") else {
        return Err(CodexRejoinRefusal::RestrictionsUnavailable);
    };
    let Ok(record) = LaunchRecord::decode(Some(raw_record)) else {
        return Err(CodexRejoinRefusal::RestrictionsUnavailable);
    };
    if controls::reassemble(&record.segments, composed_extra).is_err() {
        return Err(CodexRejoinRefusal::RestrictionsUnavailable);
    }
    let Ok((authored, _managed)) = controls::launch_arguments(input, composed_extra) else {
        return Err(CodexRejoinRefusal::RestrictionsUnavailable);
    };
    let range = BoxedHandsLayout {
        stands: sealed.dialect.stands,
        hands_intent: record.expected.hands,
        has_boxed_hands: sealed_servers(sealed) == SealedServers::Hands,
        hands_len: controls.provenance.hands,
        extra_len: composed_extra.len(),
        boundary_len: sealed.dialect.boundary.len(),
        mcp_len: 0,
    }
    .range()
    .ok_or(CodexRejoinRefusal::RestrictionsUnavailable)?;
    if range.start < authored.len() || !hands_segment_matches(&record.segments, &range) {
        return Err(CodexRejoinRefusal::RestrictionsUnavailable);
    }
    Ok(range)
}

/// Verify that `segments`'s `Origin::Hands` tokens coincide exactly with
/// `expected`, with no non-hands tokens inside `expected` and no `Origin::Hands`
/// tokens outside `expected`.
fn hands_segment_matches(segments: &[controls::Segment], expected: &Range<usize>) -> bool {
    let mut offset: usize = 0;
    for segment in segments {
        let next = offset + segment.argv.len();
        let overlaps = offset < expected.end && next > expected.start;
        let contained = offset >= expected.start && next <= expected.end;
        let ok = match segment.origin {
            Origin::Hands => contained,
            _ => !overlaps,
        };
        if !ok {
            return false;
        }
        offset = next;
    }
    offset >= expected.end
}

/// Build the boxed `codex exec resume` command from `extra` using the verified
/// engine-origin `hands_range` alone.
///
/// The hands slice must carry strictly `--sandbox read-only` plus the three
/// `mcp_servers.brokkr.{command,args,default_tools_approval_mode}` `-c` pairs.
/// Every token outside `hands_range` still passes through the unchanged
/// `codex_resume_blocker` (so any seat-authored `-c`, even spelling
/// `mcp_servers.brokkr.*`, still declines as `incompatible-argv`).
pub(crate) fn codex_rejoin_boxed(
    bin: &str,
    extra: &[String],
    hands_range: Range<usize>,
    bound: Bound<'_>,
    managed: &[String],
    session: &str,
) -> Result<(Vec<String>, String), CodexRejoinRefusal> {
    if hands_range.start >= hands_range.end || hands_range.end > extra.len() {
        return Err(CodexRejoinRefusal::RestrictionsUnavailable);
    }
    let hands_argv = &extra[hands_range.clone()];
    let (class, hands_pairs) = split_codex_sandbox(hands_argv);
    let Some(class) = class else {
        return Err(CodexRejoinRefusal::SandboxUnavailable);
    };
    if !CODEX_SANDBOX_CLASSES.contains(&class.as_str()) || class != "read-only" {
        return Err(CodexRejoinRefusal::UnsupportedSandbox);
    }
    if !verified_boxed_hands_pairs(&hands_pairs) {
        return Err(CodexRejoinRefusal::IncompatibleArgv);
    }
    let (effort_before, before_kept) = split_effort(&extra[..hands_range.start]);
    let (effort_after, after_kept) = split_effort(&extra[hands_range.end..]);
    if effort_before.is_some() && effort_after.is_some() {
        return Err(CodexRejoinRefusal::IncompatibleArgv);
    }
    let effort = effort_before.or(effort_after);
    if codex_resume_blocker(&before_kept).is_some() || codex_resume_blocker(&after_kept).is_some() {
        return Err(CodexRejoinRefusal::IncompatibleArgv);
    }
    let command = build_rejoin_argv(
        RejoinCommand {
            bin,
            class: &class,
            bound,
            effort: effort.as_deref(),
            managed,
            session,
        },
        before_kept.into_iter().chain(hands_pairs).chain(after_kept),
    );
    Ok((command, class))
}

fn verified_boxed_hands_pairs(pairs: &[String]) -> bool {
    if pairs.len() != BOXED_HANDS_KEYS.len() * 2 {
        return false;
    }
    let mut seen = [false; BOXED_HANDS_KEYS.len()];
    for pair in pairs.as_chunks::<2>().0 {
        if pair[0] != "-c" {
            return false;
        }
        let Some((key, _value)) = pair[1].split_once('=') else {
            return false;
        };
        let Some(index) = BOXED_HANDS_KEYS.iter().position(|allowed| *allowed == key) else {
            return false;
        };
        if seen[index] {
            return false;
        }
        seen[index] = true;
    }
    seen.into_iter().all(|present| present)
}

/// Rebuild the Codex serving command for `serving_command` and `check_final`,
/// sharing both `codex_cold`, `codex_rejoin`, and `codex_rejoin_boxed` with
/// the driver's own planner so `check_final` matches token for token.
pub(crate) fn codex_serving_command(
    serving: &Serving<'_>,
    composed: &Composed,
    boxed_hands: Option<Range<usize>>,
) -> Result<Vec<String>, RebuildRefusal> {
    let program = serving.program;
    match serving.session {
        None => Ok(codex_cold(
            program,
            &composed.extra,
            serving.workdir,
            serving.store,
            &composed.managed,
        )),
        Some(session) => {
            let built = match boxed_hands {
                Some(range) => codex_rejoin_boxed(
                    program,
                    &composed.extra,
                    range,
                    Bound {
                        workdir: serving.workdir,
                        store: serving.store,
                    },
                    &composed.managed,
                    session,
                ),
                None => codex_rejoin(
                    program,
                    &composed.extra,
                    serving.workdir,
                    serving.store,
                    &composed.managed,
                    session,
                ),
            };
            built
                .map(|(command, _)| command)
                .map_err(RebuildRefusal::from)
        }
    }
}

#[cfg(test)]
mod tests;
