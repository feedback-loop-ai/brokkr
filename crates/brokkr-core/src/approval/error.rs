//! Typed fail-closed refusals for operator approvals (proposed decision 0147, #1608).

use thiserror::Error;

use super::{ApprovalId, ApprovalScope, ScopeField};

/// Typed fail-closed refusal for approval validation, folding, consumption,
/// and quorum evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApprovalRefusal {
    #[error("invalid approval_id '{value}': must be 1..=128 ASCII [A-Za-z0-9][A-Za-z0-9._-]*")]
    InvalidApprovalId { value: String },
    #[error("invalid approval field '{field}': {detail}")]
    InvalidField { field: &'static str, detail: String },
    #[error("invalid approval digest for '{field}': '{value}'")]
    InvalidDigest { field: &'static str, value: String },
    #[error("invalid RFC 3339 timestamp for '{field}': '{value}'")]
    InvalidTimestamp { field: &'static str, value: String },
    #[error("malformed approval record: {detail}")]
    MalformedRecord { detail: String },
    #[error("duplicate approval_id '{approval_id}'")]
    DuplicateApprovalId { approval_id: ApprovalId },
    #[error("unknown approval_id '{approval_id}'")]
    UnknownApprovalId { approval_id: ApprovalId },
    #[error("approval '{approval_id}' has already been consumed")]
    AlreadyConsumed { approval_id: ApprovalId },
    #[error("approval '{approval_id}' has already been revoked")]
    AlreadyRevoked { approval_id: ApprovalId },
    #[error("approval '{approval_id}' was revoked and cannot be consumed")]
    Revoked { approval_id: ApprovalId },
    #[error("approval '{approval_id}' is a rejection record and cannot be consumed or revoked")]
    Rejected { approval_id: ApprovalId },
    #[error(
        "approval '{approval_id}' scope mismatch on {field}: expected '{expected}', found '{found}'"
    )]
    ScopeMismatch {
        approval_id: ApprovalId,
        field: ScopeField,
        expected: String,
        found: String,
    },
    #[error("approval '{approval_id}' expired at {expires_at} (now {now})")]
    Expired {
        approval_id: ApprovalId,
        expires_at: String,
        now: String,
    },
    #[error("candidate scope was rejected by '{approver_id}' ({approval_id}): {reason}")]
    ScopeRejected {
        approval_id: ApprovalId,
        approver_id: String,
        reason: String,
    },
    #[error("required_approvals must be at least 1, found {required}")]
    InvalidQuorum { required: u32 },
    #[error(
        "missing operator approval for action '{action}' (risk tier '{risk_tier}'): \
         {valid_distinct} of {required} distinct approvals valid for commit {commit}, \
         tree {tree}, bundle {bundle}, policy {policy}",
        action = expected.action,
        risk_tier = expected.risk_tier,
        commit = expected.candidate_commit,
        tree = expected.candidate_tree,
        bundle = expected.bundle_digest,
        policy = expected.policy_digest,
    )]
    QuorumNotMet {
        required: u32,
        valid_distinct: u32,
        expected: Box<ApprovalScope>,
    },
}
