//! Pure worktree domain types for dispatcher-managed worktrees (decision 0138
//! rulings 1 and 3). No I/O, clock, path, or environment reads live here.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

use crate::work_order::WorkOrderId;

/// Prefix shared by every Brokkr-managed worktree branch (decision 0138 ruling 3).
pub const BRANCH_PREFIX: &str = "brokkr/";

/// Prefix for standalone entry tree keys.
const ENTRY_KEY_PREFIX: &str = "entry-";

/// Positive standalone queue entry identifier for [`TreeKey::Entry`].
///
/// The inner `u64` is private so a zero entry id (`entry-0`) is
/// unrepresentable (decision 0138 ruling 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TreeEntryId(u64);

impl TreeEntryId {
    /// Construct a positive [`TreeEntryId`], refusing zero or negative ids.
    pub fn new(id: i64) -> Result<Self, TreeKeyError> {
        let positive = u64::try_from(id)
            .ok()
            .filter(|&value| value > 0)
            .ok_or(TreeKeyError::NonPositiveEntry(id))?;
        Ok(Self(positive))
    }

    /// Borrow the validated positive numeric id.
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for TreeEntryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_string())
    }
}

/// Stable key owning a Brokkr-managed worktree (decision 0138 ruling 1):
/// a work order (`WO-<n>`) when the entry serves one, else the standalone
/// queue entry (`entry-<id>`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TreeKey {
    /// A work order's shared worktree (`WO-<n>`).
    WorkOrder(WorkOrderId),
    /// A standalone queue entry's worktree (`entry-<id>`, always positive).
    Entry(TreeEntryId),
}

/// Why a string or numeric id is not a valid [`TreeKey`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TreeKeyError {
    #[error("entry id {0} is not positive; a standalone tree key requires a positive entry id")]
    NonPositiveEntry(i64),
    #[error("'{0}' is not a valid tree key; expected 'WO-<n>' or 'entry-<id>' with a positive id")]
    InvalidKey(String),
}

impl TreeKey {
    /// Key for a work order's shared worktree.
    pub fn work_order(id: WorkOrderId) -> Self {
        Self::WorkOrder(id)
    }

    /// Key for a standalone queue entry, refusing non-positive ids.
    pub fn entry(id: i64) -> Result<Self, TreeKeyError> {
        Ok(Self::Entry(TreeEntryId::new(id)?))
    }

    /// Map a queue entry to its work order's tree key when it serves one,
    /// else to its own entry key (decision 0138 ruling 1).
    pub fn for_entry(work_order: Option<&WorkOrderId>, entry: i64) -> Result<Self, TreeKeyError> {
        match work_order {
            Some(id) => Ok(Self::WorkOrder(id.clone())),
            None => Self::entry(entry),
        }
    }

    /// Deterministic local Git branch name for this tree (decision 0138 ruling 3):
    /// `brokkr/WO-<n>` or `brokkr/entry-<id>`.
    pub fn branch(&self) -> String {
        format!("{BRANCH_PREFIX}{self}")
    }
}

impl fmt::Display for TreeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WorkOrder(id) => f.write_str(&format!("{id}")),
            Self::Entry(id) => f.write_str(&format!("{ENTRY_KEY_PREFIX}{id}")),
        }
    }
}

impl FromStr for TreeKey {
    type Err = TreeKeyError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if let Ok(id) = WorkOrderId::from_str(text) {
            return Ok(Self::WorkOrder(id));
        }
        if let Some(digits) = text.strip_prefix(ENTRY_KEY_PREFIX) {
            if matches!(digits.bytes().next(), Some(b'1'..=b'9')) {
                if let Ok(id) = digits.parse::<u64>() {
                    return Ok(Self::Entry(TreeEntryId(id)));
                }
            }
        }
        Err(TreeKeyError::InvalidKey(text.to_string()))
    }
}

impl Serialize for TreeKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TreeKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::from_str(&text).map_err(serde::de::Error::custom)
    }
}

/// A resolved full Git commit OID (40 lowercase hex characters for SHA-1 or
/// 64 lowercase hex characters for SHA-256).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommitOid(String);

/// Why a string is not a valid full Git commit OID.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("'{0}' is not a full lowercase hex commit OID (40 or 64 hex characters)")]
pub struct CommitOidError(pub String);

impl CommitOid {
    /// Parse and validate a full lowercase hex Git commit OID.
    pub fn parse(raw: &str) -> Result<Self, CommitOidError> {
        let valid_len = raw.len() == 40 || raw.len() == 64;
        let valid_hex = raw
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if valid_len && valid_hex {
            Ok(Self(raw.to_string()))
        } else {
            Err(CommitOidError(raw.to_string()))
        }
    }

    /// Borrow the validated OID string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommitOid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for CommitOid {
    type Err = CommitOidError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl Serialize for CommitOid {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for CommitOid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// Closed lifecycle state of a journaled Brokkr-managed worktree record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TreeState {
    /// The worktree is live and owned by Brokkr.
    Active,
    /// The worktree has been removed by the dispatcher or operator.
    Removed,
}

impl TreeState {
    /// Every state in the closed vocabulary.
    pub const ALL: [TreeState; 2] = [TreeState::Active, TreeState::Removed];

    /// Canonical wire/storage spelling of this state.
    pub const fn word(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Removed => "removed",
        }
    }

    /// Decode a canonical storage spelling into a [`TreeState`].
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.word() == word)
    }
}

impl fmt::Display for TreeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

#[cfg(test)]
mod tests;
