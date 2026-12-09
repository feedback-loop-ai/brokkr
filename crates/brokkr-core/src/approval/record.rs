//! Journal record representations (`operator-approval/v1`) and manifest/event
//! helpers for operator approvals (proposed decision 0147, #1608).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::canonical::{is_sha256_hex, sha256_hex};
use crate::envelope::{EventEnvelope, EventType};

use super::types::{check_nonblank, is_git_oid_hex, parse_rfc3339_nanos};
use super::{
    ApprovalGateRule, ApprovalId, ApprovalRefusal, ApprovalScope, ApproverIdentity,
    APPROVAL_COMMAND,
};

/// Maximum byte length for an operator approval note or rejection/revocation reason.
const MAX_NOTE_BYTES: usize = 1024;
/// Maximum byte length for a phase name recorded on consumption.
pub const MAX_PHASE_BYTES: usize = 128;

/// Operator grant record bound to an exact [`ApprovalScope`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalGrant {
    pub approval_id: ApprovalId,
    pub scope: ApprovalScope,
    pub approver: ApproverIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl ApprovalGrant {
    /// Validate every field of this grant fail-closed.
    pub fn validate(&self) -> Result<(), ApprovalRefusal> {
        self.validate_and_parse_expiry().map(|_| ())
    }

    pub(super) fn validate_and_parse_expiry(&self) -> Result<Option<i128>, ApprovalRefusal> {
        self.scope.validate()?;
        self.approver.validate()?;
        let expires_nanos = self
            .expires_at
            .as_deref()
            .map(|expires_at| parse_rfc3339_nanos("expires_at", expires_at))
            .transpose()?;
        if let Some(note) = &self.note {
            check_nonblank("note", note, MAX_NOTE_BYTES)?;
        }
        Ok(expires_nanos)
    }
}

/// Explicit operator rejection of an exact [`ApprovalScope`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRejection {
    pub approval_id: ApprovalId,
    pub scope: ApprovalScope,
    pub approver: ApproverIdentity,
    pub reason: String,
}

impl ApprovalRejection {
    /// Validate every field of this rejection fail-closed.
    pub fn validate(&self) -> Result<(), ApprovalRefusal> {
        self.scope.validate()?;
        self.approver.validate()?;
        check_nonblank("reason", &self.reason, MAX_NOTE_BYTES)?;
        Ok(())
    }
}

/// Revocation of a previously granted [`ApprovalId`] before consumption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRevocation {
    pub approval_id: ApprovalId,
    pub approver: ApproverIdentity,
    pub reason: String,
}

impl ApprovalRevocation {
    /// Validate every field of this revocation fail-closed.
    pub fn validate(&self) -> Result<(), ApprovalRefusal> {
        self.approver.validate()?;
        check_nonblank("reason", &self.reason, MAX_NOTE_BYTES)?;
        Ok(())
    }
}

/// Single-use consumption of a granted [`ApprovalId`] against its exact scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalConsumption {
    pub approval_id: ApprovalId,
    pub scope: ApprovalScope,
    pub consumed_at: String,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl ApprovalConsumption {
    /// Validate every field of this consumption record fail-closed.
    pub fn validate(&self) -> Result<(), ApprovalRefusal> {
        self.validate_and_parse_consumed_at().map(|_| ())
    }

    pub(super) fn validate_and_parse_consumed_at(&self) -> Result<i128, ApprovalRefusal> {
        self.scope.validate()?;
        let consumed_nanos = parse_rfc3339_nanos("consumed_at", &self.consumed_at)?;
        check_nonblank("phase", &self.phase, MAX_PHASE_BYTES)?;
        if let Some(note) = &self.note {
            check_nonblank("note", note, MAX_NOTE_BYTES)?;
        }
        Ok(consumed_nanos)
    }
}

/// Closed tagged union stored under `operator/commanded.args` for
/// `command: "approval"` (future schema upon acceptance of proposed decision
/// 0147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ApprovalRecord {
    Grant(ApprovalGrant),
    Reject(ApprovalRejection),
    Revoke(ApprovalRevocation),
    Consume(ApprovalConsumption),
}

impl ApprovalRecord {
    /// Validate this record's contents fail-closed.
    pub fn validate(&self) -> Result<(), ApprovalRefusal> {
        match self {
            ApprovalRecord::Grant(grant) => grant.validate(),
            ApprovalRecord::Reject(rejection) => rejection.validate(),
            ApprovalRecord::Revoke(revocation) => revocation.validate(),
            ApprovalRecord::Consume(consumption) => consumption.validate(),
        }
    }

    /// The [`ApprovalId`] this record creates, revokes, or consumes.
    pub fn approval_id(&self) -> &ApprovalId {
        match self {
            ApprovalRecord::Grant(grant) => &grant.approval_id,
            ApprovalRecord::Reject(rejection) => &rejection.approval_id,
            ApprovalRecord::Revoke(revocation) => &revocation.approval_id,
            ApprovalRecord::Consume(consumption) => &consumption.approval_id,
        }
    }
}

/// Structured evidence attached under `run/parked.evidence.approval_gate`
/// whenever an opt-in approval gate parks a run awaiting operator approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalParkEvidence {
    pub phase: String,
    pub scope: ApprovalScope,
    pub required_approvals: u32,
    pub valid_distinct: u32,
    pub refusal: String,
}

/// Closed diagnostic code for pre-quorum or handoff approval-gate parks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalGateProblemCode {
    DirtyWorktree,
    NoCommit,
    CandidateDrift,
    MissingWitness,
    HandoffCandidateDrift,
}

/// Typed evidence attached under `evidence.approval_gate_problem` when a gated
/// phase refuses before quorum evaluation or at driver handoff (proposed
/// decision 0147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalGateProblemEvidence {
    pub code: ApprovalGateProblemCode,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_tree: Option<String>,
}

/// Candidate commit/tree pair observed in the journal (either from a passing
/// verification's `verified_candidate` witness or from an approval-gate park).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalCandidate {
    pub commit: String,
    pub tree: String,
    pub expected_scope: Option<ApprovalScope>,
}

#[derive(Deserialize)]
struct CommandedCommand<'a> {
    command: &'a str,
}

#[derive(Deserialize)]
struct ApprovalCommandArgs {
    args: Value,
}

/// The complete policy section pinned when a bundle opts into approval gates.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestApprovals {
    pub policy_digest: String,
    pub gates: BTreeMap<String, ApprovalGateRule>,
}

#[derive(Deserialize)]
struct ManifestPolicyProjection {
    files: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
struct VerifiedCandidateRef {
    head: String,
    tree: String,
}

#[derive(Deserialize)]
struct TransitionCandidateInputs {
    verified_candidate: Option<VerifiedCandidateRef>,
}

#[derive(Deserialize)]
struct TransitionCandidatePayload {
    inputs: Option<TransitionCandidateInputs>,
}

#[derive(Deserialize)]
struct ParkedGateEvidence {
    approval_gate: Option<ApprovalParkEvidence>,
}

#[derive(Deserialize)]
struct ParkedGatePayload {
    evidence: Option<ParkedGateEvidence>,
}

/// Parse and validate `operator/commanded.args` as an [`ApprovalRecord`].
pub(super) fn read_args(value: &Value) -> Result<ApprovalRecord, ApprovalRefusal> {
    let record =
        ApprovalRecord::deserialize(value).map_err(|err| ApprovalRefusal::MalformedRecord {
            detail: err.to_string(),
        })?;
    record.validate()?;
    Ok(record)
}

/// Read an [`ApprovalRecord`] from an [`EventEnvelope`], returning `None` for
/// unrelated events and for empty-object bridge args (`{}`).
pub fn read_event(event: &EventEnvelope) -> Option<Result<ApprovalRecord, ApprovalRefusal>> {
    if event.event_type != EventType::OperatorCommanded {
        return None;
    }
    let header = CommandedCommand::deserialize(&event.payload).ok()?;
    if header.command != APPROVAL_COMMAND {
        return None;
    }
    let payload = match ApprovalCommandArgs::deserialize(&event.payload) {
        Ok(payload) => payload,
        Err(err) => {
            return Some(Err(ApprovalRefusal::MalformedRecord {
                detail: err.to_string(),
            }));
        }
    };
    if matches!(&payload.args, Value::Object(map) if map.is_empty()) {
        return None;
    }
    Some(read_args(&payload.args))
}

/// Read and validate all pinned gates together. An absent section opts out.
pub fn manifest_approvals(manifest: &Value) -> Result<Option<ManifestApprovals>, ApprovalRefusal> {
    let Some(value) = manifest.get("approvals") else {
        return Ok(None);
    };
    let section =
        ManifestApprovals::deserialize(value).map_err(|error| ApprovalRefusal::InvalidField {
            field: "manifest.approvals",
            detail: error.to_string(),
        })?;
    super::types::check_sha256("policy_digest", &section.policy_digest)?;
    if section.gates.is_empty() {
        return Err(ApprovalRefusal::InvalidField {
            field: "manifest.approvals.gates",
            detail: "must be non-empty".to_string(),
        });
    }
    for (phase, rule) in &section.gates {
        check_nonblank("phase", phase, MAX_PHASE_BYTES)?;
        rule.validate()?;
    }
    Ok(Some(section))
}

/// Deterministically derive `policy_digest` from a run's pinned manifest JSON.
///
/// 1. When the bundle opted into `approvals`, returns the pinned
///    `manifest.approvals.policy_digest` (the SHA-256 of the flat resolved
///    policy table).
/// 2. Otherwise returns `manifest.files["policy.json"]` when present.
/// 3. Otherwise hashes the sorted `@compose/*` entries in `manifest.files`
///    (or the full `manifest.files` object if no compose entries exist).
pub fn policy_digest_from_manifest(manifest: &Value) -> Result<String, ApprovalRefusal> {
    if let Some(section) = manifest_approvals(manifest)? {
        return Ok(section.policy_digest);
    }
    let proj = ManifestPolicyProjection::deserialize(manifest).map_err(|_| {
        ApprovalRefusal::InvalidField {
            field: "manifest.files",
            detail: "missing files map".to_string(),
        }
    })?;
    let Some(files) = proj.files else {
        return Err(ApprovalRefusal::InvalidField {
            field: "manifest.files",
            detail: "missing files map".to_string(),
        });
    };
    if let Some(digest) = files.get("policy.json").and_then(Value::as_str) {
        if is_sha256_hex(digest) {
            return Ok(digest.to_string());
        }
        return Err(ApprovalRefusal::InvalidDigest {
            field: "policy_digest",
            value: digest.to_string(),
        });
    }
    let compose: Map<String, Value> = files
        .iter()
        .filter(|(key, _)| key.starts_with("@compose/"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    if !compose.is_empty() {
        return Ok(sha256_hex(&Value::Object(compose)));
    }
    if !files.is_empty() {
        return Ok(sha256_hex(&Value::Object(files)));
    }
    Err(ApprovalRefusal::InvalidField {
        field: "manifest.files",
        detail: "contains no policy digest source".to_string(),
    })
}

/// Extract the latest candidate commit/tree (and optional approval-gate scope)
/// recorded in a run's journal.
pub fn latest_candidate_from_events(events: &[EventEnvelope]) -> Option<JournalCandidate> {
    let mut latest: Option<JournalCandidate> = None;
    for event in events {
        if let Some(candidate) = candidate_from_event(event) {
            latest = Some(candidate);
        }
    }
    latest
}

fn candidate_from_event(event: &EventEnvelope) -> Option<JournalCandidate> {
    match event.event_type {
        EventType::TransitionDecided => verified_candidate_from_event(event),
        EventType::RunParked => parked_candidate_from_event(event),
        _ => None,
    }
}

fn verified_candidate_from_event(event: &EventEnvelope) -> Option<JournalCandidate> {
    let parsed = TransitionCandidatePayload::deserialize(&event.payload).ok()?;
    let verified = parsed.inputs?.verified_candidate?;
    if !is_git_oid_hex(&verified.head) || !is_git_oid_hex(&verified.tree) {
        return None;
    }
    Some(JournalCandidate {
        commit: verified.head,
        tree: verified.tree,
        expected_scope: None,
    })
}

fn parked_candidate_from_event(event: &EventEnvelope) -> Option<JournalCandidate> {
    let payload = ParkedGatePayload::deserialize(&event.payload).ok()?;
    let parsed = payload.evidence?.approval_gate?;
    parsed.scope.validate().ok()?;
    Some(JournalCandidate {
        commit: parsed.scope.candidate_commit.clone(),
        tree: parsed.scope.candidate_tree.clone(),
        expected_scope: Some(parsed.scope),
    })
}
