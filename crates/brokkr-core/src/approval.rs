//! Digest-bound, single-use operator approval records and pure approval ledger
//! (proposed decision 0147, #1608; research 0014).
//!
//! Approvals are journaled as additive `operator/commanded` annotations with
//! `command: "approval"` (future schema upon acceptance of proposed decision
//! 0147) at `event_schema: 1`, so `fold` and non-adopting runs stay
//! byte-identical.
//!
//! Strictly pure: zero I/O, zero wall-clock reads; callers supply `now`
//! explicitly when checking expiry or evaluating a quorum.

mod error;
mod ledger;
mod record;
mod types;

/// The reserved `operator/commanded` word carrying an `operator-approval/v1`
/// record in its `args` object.
pub const APPROVAL_COMMAND: &str = "approval";

pub use error::ApprovalRefusal;
pub use ledger::{ApprovalEntry, ApprovalLedger, ApprovalStatus, EntryLifecycle, QuorumMet};
pub use record::{
    latest_candidate_from_events, manifest_approvals, policy_digest_from_manifest, read_event,
    ApprovalConsumption, ApprovalGateProblemCode, ApprovalGateProblemEvidence, ApprovalGrant,
    ApprovalParkEvidence, ApprovalRecord, ApprovalRejection, ApprovalRevocation, JournalCandidate,
    ManifestApprovals, MAX_PHASE_BYTES,
};
pub use types::{
    check_nonblank, parse_rfc3339_nanos, ApprovalAction, ApprovalGateRule, ApprovalId,
    ApprovalScope, ApproverIdentity, RiskTier, ScopeField,
};

#[cfg(test)]
mod tests;
