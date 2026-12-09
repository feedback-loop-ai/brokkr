//! Typed value objects and validators for digest-bound, single-use operator
//! approvals (proposed decision 0147, #1608).

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::canonical::is_sha256_hex;

use super::ApprovalRefusal;

/// Maximum byte length of an [`ApprovalId`] or approver identifier.
const MAX_ID_BYTES: usize = 128;
/// Maximum byte length of a short descriptor such as a source.
const MAX_SHORT_BYTES: usize = 64;

/// A validated approval record identifier: 1..=128 ASCII bytes starting with
/// an alphanumeric character and containing only ASCII alphanumerics, `-`,
/// `_`, or `.`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct ApprovalId(String);

impl ApprovalId {
    /// Construct and validate an [`ApprovalId`].
    pub fn new(raw: impl Into<String>) -> Result<Self, ApprovalRefusal> {
        let value = raw.into();
        if !is_valid_approval_id(&value) {
            return Err(ApprovalRefusal::InvalidApprovalId { value });
        }
        Ok(Self(value))
    }

    /// Borrow the identifier as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ApprovalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ApprovalId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        ApprovalId::new(raw).map_err(serde::de::Error::custom)
    }
}

fn is_valid_approval_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    bytes.len() <= MAX_ID_BYTES
        && first.is_ascii_alphanumeric()
        && rest
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Closed set of high-impact actions an operator approval may authorize.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalAction {
    /// Irreversible delivery / ship phase execution.
    Ship,
    /// Clearing a protected gate or policy approval checkpoint.
    GateClearance,
    /// Activating a vested external capability (research 0014).
    CapabilityActivation,
}

impl ApprovalAction {
    /// All closed variants in declaration order.
    pub(super) const ALL: [ApprovalAction; 3] = [
        ApprovalAction::Ship,
        ApprovalAction::GateClearance,
        ApprovalAction::CapabilityActivation,
    ];

    /// Canonical wire name for this action.
    pub const fn as_str(self) -> &'static str {
        match self {
            ApprovalAction::Ship => "ship",
            ApprovalAction::GateClearance => "gate-clearance",
            ApprovalAction::CapabilityActivation => "capability-activation",
        }
    }

    /// Parse a wire name into its closed [`ApprovalAction`] variant.
    pub fn parse(word: &str) -> Option<ApprovalAction> {
        Self::ALL.into_iter().find(|action| action.as_str() == word)
    }
}

impl fmt::Display for ApprovalAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Closed risk tier bound into an approval scope and policy gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RiskTier {
    Low,
    Medium,
    High,
}

impl RiskTier {
    /// All closed risk tiers from lowest to highest.
    pub(super) const ALL: [RiskTier; 3] = [RiskTier::Low, RiskTier::Medium, RiskTier::High];

    /// Canonical wire name for this risk tier.
    pub const fn as_str(self) -> &'static str {
        match self {
            RiskTier::Low => "low",
            RiskTier::Medium => "medium",
            RiskTier::High => "high",
        }
    }

    /// Parse a wire name into its closed [`RiskTier`] variant.
    pub fn parse(word: &str) -> Option<RiskTier> {
        Self::ALL.into_iter().find(|tier| tier.as_str() == word)
    }
}

impl fmt::Display for RiskTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which field of [`ApprovalScope`] differed between a recorded approval and
/// the current expected execution scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ScopeField {
    RunId,
    Action,
    CandidateCommit,
    CandidateTree,
    BundleDigest,
    PolicyDigest,
    RiskTier,
}

impl ScopeField {
    /// Canonical field name reported in diagnostics and view details.
    pub const fn as_str(self) -> &'static str {
        match self {
            ScopeField::RunId => "run_id",
            ScopeField::Action => "action",
            ScopeField::CandidateCommit => "candidate_commit",
            ScopeField::CandidateTree => "candidate_tree",
            ScopeField::BundleDigest => "bundle_digest",
            ScopeField::PolicyDigest => "policy_digest",
            ScopeField::RiskTier => "risk_tier",
        }
    }
}

impl fmt::Display for ScopeField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Exact immutable execution context an approval binds to. Any change to any
/// field invalidates the approval fail-closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalScope {
    pub run_id: String,
    pub action: ApprovalAction,
    pub candidate_commit: String,
    pub candidate_tree: String,
    pub bundle_digest: String,
    pub policy_digest: String,
    pub risk_tier: RiskTier,
}

impl ApprovalScope {
    /// Validate every field shape of this scope fail-closed.
    pub fn validate(&self) -> Result<(), ApprovalRefusal> {
        check_nonblank("run_id", &self.run_id, MAX_ID_BYTES)?;
        check_git_oid("candidate_commit", &self.candidate_commit)?;
        check_git_oid("candidate_tree", &self.candidate_tree)?;
        check_sha256("bundle_digest", &self.bundle_digest)?;
        check_sha256("policy_digest", &self.policy_digest)?;
        Ok(())
    }

    /// Return the first field where `self` differs from `expected`, if any.
    pub fn mismatch(&self, expected: &ApprovalScope) -> Option<(ScopeField, String, String)> {
        if self.run_id != expected.run_id {
            return Some((
                ScopeField::RunId,
                expected.run_id.clone(),
                self.run_id.clone(),
            ));
        }
        if self.action != expected.action {
            return Some((
                ScopeField::Action,
                expected.action.to_string(),
                self.action.to_string(),
            ));
        }
        if self.candidate_commit != expected.candidate_commit {
            return Some((
                ScopeField::CandidateCommit,
                expected.candidate_commit.clone(),
                self.candidate_commit.clone(),
            ));
        }
        if self.candidate_tree != expected.candidate_tree {
            return Some((
                ScopeField::CandidateTree,
                expected.candidate_tree.clone(),
                self.candidate_tree.clone(),
            ));
        }
        if self.bundle_digest != expected.bundle_digest {
            return Some((
                ScopeField::BundleDigest,
                expected.bundle_digest.clone(),
                self.bundle_digest.clone(),
            ));
        }
        if self.policy_digest != expected.policy_digest {
            return Some((
                ScopeField::PolicyDigest,
                expected.policy_digest.clone(),
                self.policy_digest.clone(),
            ));
        }
        if self.risk_tier != expected.risk_tier {
            return Some((
                ScopeField::RiskTier,
                expected.risk_tier.to_string(),
                self.risk_tier.to_string(),
            ));
        }
        None
    }
}

/// Identity of the operator who granted, rejected, or revoked an approval.
///
/// Quorum deduplicates canonically by ASCII-lowercased [`Self::approver_id`]
/// after rejecting leading or trailing whitespace. Local approver strings
/// provide audit attribution and unauthenticated local distinctness; external
/// cryptographic signer verification is a follow-up layer (proposed decision
/// 0147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApproverIdentity {
    pub approver_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl ApproverIdentity {
    /// Construct and validate an [`ApproverIdentity`].
    pub fn new(
        approver_id: impl Into<String>,
        source: Option<String>,
    ) -> Result<Self, ApprovalRefusal> {
        let identity = Self {
            approver_id: approver_id.into(),
            source,
        };
        identity.validate()?;
        Ok(identity)
    }

    /// Validate all fields of this identity.
    pub fn validate(&self) -> Result<(), ApprovalRefusal> {
        check_nonblank("approver_id", &self.approver_id, MAX_ID_BYTES)?;
        if let Some(source) = &self.source {
            check_nonblank("source", source, MAX_SHORT_BYTES)?;
        }
        Ok(())
    }

    /// Canonical ASCII-lowercased key used for distinct-approver quorum
    /// deduplication.
    pub(super) fn canonical_id(&self) -> String {
        self.approver_id.to_ascii_lowercase()
    }
}

/// Opt-in per-phase approval gate configuration declared in a recipe bundle
/// and pinned in the run manifest (future run-manifest schema upon acceptance
/// of proposed decision 0147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalGateRule {
    pub action: ApprovalAction,
    pub risk_tier: RiskTier,
    pub required_approvals: u32,
}

impl ApprovalGateRule {
    /// Validate that this gate requires at least one distinct approver.
    pub fn validate(&self) -> Result<(), ApprovalRefusal> {
        if self.required_approvals == 0 {
            return Err(ApprovalRefusal::InvalidQuorum { required: 0 });
        }
        Ok(())
    }
}

/// True when `value` is a 40- or 64-character lowercase hexadecimal Git OID.
pub(crate) fn is_git_oid_hex(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

pub(crate) fn check_git_oid(field: &'static str, value: &str) -> Result<(), ApprovalRefusal> {
    if !is_git_oid_hex(value) {
        return Err(ApprovalRefusal::InvalidDigest {
            field,
            value: value.to_string(),
        });
    }
    Ok(())
}

pub(crate) fn check_sha256(field: &'static str, value: &str) -> Result<(), ApprovalRefusal> {
    if !is_sha256_hex(value) {
        return Err(ApprovalRefusal::InvalidDigest {
            field,
            value: value.to_string(),
        });
    }
    Ok(())
}

/// Validate a nonblank field against its byte limit and text rules.
pub fn check_nonblank(
    field: &'static str,
    value: &str,
    max_bytes: usize,
) -> Result<(), ApprovalRefusal> {
    if value.trim().is_empty() {
        return Err(ApprovalRefusal::InvalidField {
            field,
            detail: "must be non-empty".to_string(),
        });
    }
    if value.len() != value.trim().len() {
        return Err(ApprovalRefusal::InvalidField {
            field,
            detail: "must not have leading or trailing whitespace".to_string(),
        });
    }
    if value.len() > max_bytes {
        return Err(ApprovalRefusal::InvalidField {
            field,
            detail: format!("exceeds {max_bytes} bytes"),
        });
    }
    if value.chars().any(char::is_control) {
        return Err(ApprovalRefusal::InvalidField {
            field,
            detail: "contains control characters".to_string(),
        });
    }
    Ok(())
}

/// Parse an RFC 3339 timestamp into UTC nanoseconds since the Unix epoch,
/// failing closed on any invalid syntax or calendar date.
pub fn parse_rfc3339_nanos(field: &'static str, value: &str) -> Result<i128, ApprovalRefusal> {
    OffsetDateTime::parse(value, &Rfc3339)
        .map(OffsetDateTime::unix_timestamp_nanos)
        .map_err(|_| ApprovalRefusal::InvalidTimestamp {
            field,
            value: value.to_string(),
        })
}
