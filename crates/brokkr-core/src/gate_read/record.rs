//! Typed `gate-read/v1` journal provenance record (`effect/requested.payload["gate_read"]`,
//! `contracts/gate-read.v1.schema.json`, `event_schema: 1`).

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

use super::{CarriedFinding, GateReadRecord};
use crate::findings::{Finding, FindingKey};

/// The taken read mode for a single gate visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateReadMode {
    Full,
    Delta,
}

impl GateReadMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Delta => "delta",
        }
    }
}

/// Closed whole-read trigger vocabulary (decision 0154; #1088 Slice 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WholeReadTrigger {
    FirstVisit,
    UnkeyedResult,
    CleanPrior,
    StandingSecurity,
    UnplaceableFinding,
    OutsideThreshold,
    MissingPriorHead,
    UnreadableGit,
    AncestorLost,
    WorktreeDirty,
    DeltaFilesGt,
    DeltaTouches,
    DeltaBytesGt,
    DeltaIncomplete,
}

impl WholeReadTrigger {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FirstVisit => "first_visit",
            Self::UnkeyedResult => "unkeyed_result",
            Self::CleanPrior => "clean_prior",
            Self::StandingSecurity => "standing_security",
            Self::UnplaceableFinding => "unplaceable_finding",
            Self::OutsideThreshold => "outside_threshold",
            Self::MissingPriorHead => "missing_prior_head",
            Self::UnreadableGit => "unreadable_git",
            Self::AncestorLost => "ancestor_lost",
            Self::WorktreeDirty => "worktree_dirty",
            Self::DeltaFilesGt => "delta_files_gt",
            Self::DeltaTouches => "delta_touches",
            Self::DeltaBytesGt => "delta_bytes_gt",
            Self::DeltaIncomplete => "delta_incomplete",
        }
    }
}

impl fmt::Display for WholeReadTrigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a journaled `gate_read` record failed typed validation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GateReadRecordError {
    #[error("gate_read record does not match gate-read/v1 or v2 shape: {0}")]
    Shape(String),
    #[error("gate_read full record must carry a trigger and no delta fields")]
    InvalidFull,
    #[error(
        "gate_read delta record must carry since_head, current_head, \
         changed_files_total >= changed_files.len(), and no trigger"
    )]
    InvalidDelta,
    #[error("gate_read delta finding references do not partition the prior findings into standing findings and nonblocking carries")]
    InvalidFindingPartition,
    #[error("gate_read commit id '{field}' must be 40 or 64 lowercase hex characters")]
    InvalidCommitId { field: &'static str },
}

/// A present optional field must carry a typed value, never JSON `null`,
/// matching `contracts/gate-read.v1.schema.json`.
pub(super) fn present<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// The wire form [`GateReadRecord`] reads and writes through, validated
/// once by its `TryFrom`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawGateReadRecord {
    mode: GateReadMode,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    trigger: Option<WholeReadTrigger>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    since_head: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    current_head: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    worktree_dirty: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    changed_files: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    changed_files_total: Option<usize>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    standing_findings: Option<Vec<FindingKey>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    carried_findings: Option<Vec<CarriedFinding>>,
}

impl TryFrom<RawGateReadRecord> for GateReadRecord {
    type Error = GateReadRecordError;

    fn try_from(raw: RawGateReadRecord) -> Result<Self, Self::Error> {
        validate_opt_commit(raw.since_head.as_deref(), "since_head")?;
        validate_opt_commit(raw.current_head.as_deref(), "current_head")?;
        match raw.mode {
            GateReadMode::Full => parse_full_record(raw),
            GateReadMode::Delta => parse_delta_record(raw),
        }
    }
}

fn parse_full_record(raw: RawGateReadRecord) -> Result<GateReadRecord, GateReadRecordError> {
    let Some(trigger) = raw.trigger else {
        return Err(GateReadRecordError::InvalidFull);
    };
    if raw.changed_files.is_some()
        || raw.changed_files_total.is_some()
        || raw.standing_findings.is_some()
        || raw.carried_findings.is_some()
    {
        return Err(GateReadRecordError::InvalidFull);
    }
    let worktree_dirty = raw.worktree_dirty.unwrap_or(matches!(
        trigger,
        WholeReadTrigger::WorktreeDirty | WholeReadTrigger::UnreadableGit
    ));
    Ok(GateReadRecord::Full {
        trigger,
        since_head: raw.since_head,
        current_head: raw.current_head,
        worktree_dirty,
    })
}

fn parse_delta_record(raw: RawGateReadRecord) -> Result<GateReadRecord, GateReadRecordError> {
    if raw.trigger.is_some() || raw.worktree_dirty.is_some() {
        return Err(GateReadRecordError::InvalidDelta);
    }
    let (Some(since_head), Some(current_head), Some(changed_files), Some(total), Some(findings)) = (
        raw.since_head,
        raw.current_head,
        raw.changed_files,
        raw.changed_files_total,
        raw.standing_findings,
    ) else {
        return Err(GateReadRecordError::InvalidDelta);
    };
    if total < changed_files.len() || changed_files.iter().any(String::is_empty) {
        return Err(GateReadRecordError::InvalidDelta);
    }
    Ok(GateReadRecord::Delta {
        since_head,
        current_head,
        changed_files,
        changed_files_total: total,
        standing_findings: findings,
        carried_findings: raw.carried_findings.unwrap_or_default(),
    })
}

impl From<GateReadRecord> for RawGateReadRecord {
    fn from(record: GateReadRecord) -> Self {
        match record {
            GateReadRecord::Full {
                trigger,
                since_head,
                current_head,
                worktree_dirty,
            } => Self {
                mode: GateReadMode::Full,
                trigger: Some(trigger),
                since_head,
                current_head,
                worktree_dirty: Some(worktree_dirty),
                changed_files: None,
                changed_files_total: None,
                standing_findings: None,
                carried_findings: None,
            },
            GateReadRecord::Delta {
                since_head,
                current_head,
                changed_files,
                changed_files_total,
                standing_findings,
                carried_findings,
            } => Self {
                mode: GateReadMode::Delta,
                trigger: None,
                since_head: Some(since_head),
                current_head: Some(current_head),
                worktree_dirty: None,
                changed_files: Some(changed_files),
                changed_files_total: Some(changed_files_total),
                standing_findings: Some(standing_findings),
                carried_findings: (!carried_findings.is_empty()).then_some(carried_findings),
            },
        }
    }
}

impl GateReadRecord {
    /// Read the optional `gate_read` field from an `effect/requested` payload.
    /// Absent means a non-adopting visit (`Ok(None)`); present and malformed
    /// fails closed with [`GateReadRecordError`].
    pub fn read(payload: &Value) -> Result<Option<Self>, GateReadRecordError> {
        let Some(raw) = payload.get("gate_read") else {
            return Ok(None);
        };
        serde_json::from_value(raw.clone())
            .map(Some)
            .map_err(|err| GateReadRecordError::Shape(err.to_string()))
    }

    /// The taken read mode (`full` or `delta`).
    pub fn mode(&self) -> GateReadMode {
        match self {
            Self::Full { .. } => GateReadMode::Full,
            Self::Delta { .. } => GateReadMode::Delta,
        }
    }

    /// The whole-read trigger when `mode == Full`, or `None` for `Delta`.
    pub fn trigger(&self) -> Option<WholeReadTrigger> {
        match self {
            Self::Full { trigger, .. } => Some(*trigger),
            Self::Delta { .. } => None,
        }
    }
}

fn validate_opt_commit(
    value: Option<&str>,
    field: &'static str,
) -> Result<(), GateReadRecordError> {
    if let Some(commit) = value {
        if !is_commit_id(commit) {
            return Err(GateReadRecordError::InvalidCommitId { field });
        }
    }
    Ok(())
}

/// Whether `s` is a valid 40-char SHA-1 or 64-char SHA-256 lowercase hex commit id.
pub fn is_commit_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Typed `input["gate_read"]` payload shared between `brokkr-runtime` (writer)
/// and `brokkr-drivers` (prompt renderer) (decision 0071 rulings 3 and 5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum GateReadInput {
    Full {
        trigger: WholeReadTrigger,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since_head: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current_head: Option<String>,
    },
    Delta {
        since_head: String,
        current_head: String,
        changed_files: Vec<String>,
        changed_files_total: usize,
        #[serde(default)]
        changed_files_truncated: bool,
        patch_summary_path: String,
        #[serde(default)]
        standing_findings: Vec<Finding>,
        /// Bind follow-up keys and translated locators to the request input digest.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        carried_findings: Vec<CarriedFinding>,
    },
}
