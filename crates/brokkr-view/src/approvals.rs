//! Pure view derivation for digest-bound, single-use operator approvals
//! (proposed decision 0147, #1608; decision 0071 ruling 7: one derivation).

use std::collections::BTreeMap;

use brokkr_core::approval::{
    latest_candidate_from_events, parse_rfc3339_nanos, read_event, ApprovalAction, ApprovalEntry,
    ApprovalGateRule, ApprovalLedger, ApprovalParkEvidence, ApprovalRecord, ApprovalScope,
    ApprovalStatus, EntryLifecycle, JournalCandidate, RiskTier,
};
use brokkr_core::{EventEnvelope, EventType};
use serde::{Deserialize, Serialize};

/// One operator approval or rejection entry as every surface renders it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApprovalView {
    pub approval_id: String,
    pub kind: String,
    pub status: String,
    pub approver_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub action: String,
    pub risk_tier: String,
    pub candidate_commit: String,
    pub candidate_tree: String,
    pub bundle_digest: String,
    pub policy_digest: String,
    pub seq: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consumed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consumed_phase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Pre-rendered single-line readout shared by CLI and UI surfaces.
    pub line: String,
}

/// Typed ledger fold failure surfaced on [`ApprovalsView`] when a journal
/// carries a poisoned or malformed approval record (proposed decision 0147,
/// decision 0071 ruling 8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApprovalLedgerErrorView {
    pub seq: u64,
    pub message: String,
    /// Pre-rendered single-line readout shared by CLI and UI surfaces.
    pub line: String,
}

/// Derived approval ledger view: valid entries folded up to any error, plus an
/// optional typed ledger error so poisoned journals never silently appear empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ApprovalsView {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<ApprovalView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApprovalLedgerErrorView>,
}

impl ApprovalsView {
    /// True when the run has neither recorded approval entries nor a ledger
    /// fold error, so non-adopting runs omit `approvals` from serialized JSON.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.error.is_none()
    }
}

#[derive(Deserialize)]
struct StartedManifestPayload {
    manifest: Option<StartedManifestApprovals>,
}

#[derive(Deserialize)]
struct StartedManifestApprovals {
    approvals: Option<StartedApprovalsGates>,
}

#[derive(Deserialize)]
struct StartedApprovalsGates {
    gates: Option<BTreeMap<String, ApprovalGateRule>>,
}

#[derive(Deserialize)]
struct ParkedEvidencePayload {
    evidence: Option<ParkedApprovalEvidence>,
}

#[derive(Deserialize)]
struct ParkedApprovalEvidence {
    approval_gate: Option<ApprovalParkEvidence>,
}

struct GateContext {
    candidate: Option<JournalCandidate>,
    parked_by_gate: BTreeMap<(ApprovalAction, RiskTier), ApprovalScope>,
    manifest_gates: BTreeMap<String, ApprovalGateRule>,
}

impl GateContext {
    fn from_events(events: &[EventEnvelope]) -> Self {
        let candidate = latest_candidate_from_events(events);
        let mut parked_by_gate = BTreeMap::new();
        let mut manifest_gates = BTreeMap::new();
        for event in events {
            match event.event_type {
                EventType::RunStarted if manifest_gates.is_empty() => {
                    manifest_gates = started_manifest_gates(event);
                }
                EventType::RunParked => {
                    if let Some(scope) = parked_gate_scope(event) {
                        parked_by_gate.insert((scope.action, scope.risk_tier), scope);
                    }
                }
                _ => {}
            }
        }
        Self {
            candidate,
            parked_by_gate,
            manifest_gates,
        }
    }
}

fn started_manifest_gates(event: &EventEnvelope) -> BTreeMap<String, ApprovalGateRule> {
    StartedManifestPayload::deserialize(&event.payload)
        .ok()
        .and_then(|started| started.manifest)
        .and_then(|manifest| manifest.approvals)
        .and_then(|approvals| approvals.gates)
        .unwrap_or_default()
}

fn parked_gate_scope(event: &EventEnvelope) -> Option<ApprovalScope> {
    let parked = ParkedEvidencePayload::deserialize(&event.payload).ok()?;
    let gate = parked.evidence?.approval_gate?;
    gate.scope.validate().ok()?;
    Some(gate.scope)
}

/// Derive the ordered approval summary rows and any ledger fold error from a
/// run's journal events at an optional explicit `now` timestamp (pure: never
/// reads a clock).
pub(crate) fn approvals_of(events: &[EventEnvelope], now: Option<&str>) -> ApprovalsView {
    let (ledger, ledger_error) = ApprovalLedger::fold_events_with_prefix(events);
    let entries = if ledger.entries().is_empty() {
        Vec::new()
    } else {
        let context = GateContext::from_events(events);
        let now_nanos = now.and_then(|stamp| parse_rfc3339_nanos("now", stamp).ok());
        ledger
            .entries()
            .iter()
            .map(|entry| entry_view(entry, &context, now_nanos))
            .collect()
    };
    let error = ledger_error.map(|(seq, refusal)| {
        let message = refusal.to_string();
        ApprovalLedgerErrorView {
            seq,
            line: format!("ledger error at seq {seq}: {message}"),
            message,
        }
    });
    ApprovalsView { entries, error }
}

/// Human-readable trail row text for an `operator/commanded` event carrying an
/// `operator-approval/v1` record, or `None` for any other event.
pub(crate) fn approval_trail_text(event: &EventEnvelope) -> Option<String> {
    let record = read_event(event)?.ok()?;
    let seq = event.seq;
    let text = match record {
        ApprovalRecord::Grant(grant) => format!(
            "approval grant {} ({}/{}, commit {}) by {} · seq {seq}",
            grant.approval_id,
            grant.scope.action,
            grant.scope.risk_tier,
            short_oid(&grant.scope.candidate_commit),
            grant.approver.approver_id,
        ),
        ApprovalRecord::Reject(rejection) => format!(
            "approval reject {} ({}/{}, commit {}) by {} · seq {seq}",
            rejection.approval_id,
            rejection.scope.action,
            rejection.scope.risk_tier,
            short_oid(&rejection.scope.candidate_commit),
            rejection.approver.approver_id,
        ),
        ApprovalRecord::Revoke(revocation) => format!(
            "approval revoke {} by {} · seq {seq}",
            revocation.approval_id, revocation.approver.approver_id,
        ),
        ApprovalRecord::Consume(consumption) => format!(
            "approval consume {} ({}, phase {}, commit {}) · seq {seq}",
            consumption.approval_id,
            consumption.scope.action,
            consumption.phase,
            short_oid(&consumption.scope.candidate_commit),
        ),
    };
    Some(text)
}

fn entry_view(
    entry: &ApprovalEntry,
    context: &GateContext,
    now_nanos: Option<i128>,
) -> ApprovalView {
    let expected = comparison_scope(entry, context);
    let status = entry.evaluate_status(expected.as_ref(), now_nanos);
    let kind = match entry.lifecycle {
        EntryLifecycle::Rejected { .. } => "reject",
        EntryLifecycle::Granted
        | EntryLifecycle::Revoked { .. }
        | EntryLifecycle::Consumed { .. } => "grant",
    };
    let (status_word, consumed_at, consumed_phase, detail) = status_fields(&status);
    let seq = entry.recorded_seq;
    let short_commit = short_oid(&entry.scope.candidate_commit);
    let extra = detail
        .as_deref()
        .map(|text| format!(" · {text}"))
        .unwrap_or_default();
    let line = format!(
        "{} · {} ({}/{} · {} · commit {}{} · seq {})",
        entry.approval_id,
        status_word,
        entry.scope.action,
        entry.scope.risk_tier,
        entry.approver.approver_id,
        short_commit,
        extra,
        seq,
    );
    ApprovalView {
        approval_id: entry.approval_id.to_string(),
        kind: kind.to_string(),
        status: status_word.to_string(),
        approver_id: entry.approver.approver_id.clone(),
        source: entry.approver.source.clone(),
        action: entry.scope.action.to_string(),
        risk_tier: entry.scope.risk_tier.to_string(),
        candidate_commit: entry.scope.candidate_commit.clone(),
        candidate_tree: entry.scope.candidate_tree.clone(),
        bundle_digest: entry.scope.bundle_digest.clone(),
        policy_digest: entry.scope.policy_digest.clone(),
        seq,
        expires_at: entry.expires_at().map(str::to_string),
        consumed_at,
        consumed_phase,
        detail,
        line,
    }
}

fn comparison_scope(entry: &ApprovalEntry, context: &GateContext) -> Option<ApprovalScope> {
    let cand = context.candidate.as_ref()?;
    let entry_key = (entry.scope.action, entry.scope.risk_tier);
    if let Some(gate_scope) = context.parked_by_gate.get(&entry_key) {
        return Some(ApprovalScope {
            candidate_commit: cand.commit.clone(),
            candidate_tree: cand.tree.clone(),
            ..gate_scope.clone()
        });
    }
    if let Some(expected) = &cand.expected_scope {
        let configured = context
            .manifest_gates
            .values()
            .any(|rule| (rule.action, rule.risk_tier) == entry_key);
        if configured {
            return Some(ApprovalScope {
                action: entry.scope.action,
                risk_tier: entry.scope.risk_tier,
                ..expected.clone()
            });
        }
        return Some(expected.clone());
    }
    Some(ApprovalScope {
        candidate_commit: cand.commit.clone(),
        candidate_tree: cand.tree.clone(),
        ..entry.scope.clone()
    })
}

fn status_fields(
    status: &ApprovalStatus,
) -> (&'static str, Option<String>, Option<String>, Option<String>) {
    match status {
        ApprovalStatus::Active => ("active", None, None, None),
        ApprovalStatus::Consumed { consumed_at, phase } => (
            "consumed",
            Some(consumed_at.clone()),
            Some(phase.clone()),
            Some(format!("phase {phase}")),
        ),
        ApprovalStatus::Revoked { revoker_id, reason } => (
            "revoked",
            None,
            None,
            Some(format!("revoked by {revoker_id}: {reason}")),
        ),
        ApprovalStatus::Rejected { reason } => ("rejected", None, None, Some(reason.clone())),
        ApprovalStatus::Expired { expires_at } => (
            "expired",
            None,
            None,
            Some(format!("expired at {expires_at}")),
        ),
        ApprovalStatus::Invalidated { field, .. } => {
            ("invalidated", None, None, Some(format!("{field} mismatch")))
        }
    }
}

fn short_oid(oid: &str) -> &str {
    &oid[..7]
}

#[cfg(test)]
mod tests;
