//! Configuration parsing and scratch-path exclusion matching for opt-in
//! `verify` seat snapshots (proposed decision 0139, #1571).

use std::collections::BTreeSet;
use std::path::{Component, Path};

use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

use crate::bundle::CompileError;
use crate::phase_name;

/// Default scratch paths excluded from deterministic snapshot staging and
/// verified-candidate untracked-file scans when `snapshot` is opted into.
pub(crate) const DEFAULT_SCRATCH_EXCLUDES: [&str; 4] =
    [".forge/", ".brokkr/", ".tmp/", ".pytest-tmp/"];

/// Default deterministic local git author/committer name for snapshot commits.
pub(crate) const DEFAULT_AUTHOR_NAME: &str = "Brokkr Snapshot";

/// Default deterministic local git author/committer email for snapshot commits.
pub(crate) const DEFAULT_AUTHOR_EMAIL: &str = "brokkr-snapshot@local";

/// Default deterministic commit message for snapshot commits.
pub(crate) const DEFAULT_COMMIT_MESSAGE: &str = "chore(brokkr): snapshot candidate";

/// Typed, validated configuration for an opt-in `verify` seat snapshot step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapshotConfig {
    pub(crate) author_name: String,
    pub(crate) author_email: String,
    pub(crate) message: String,
    /// Normalized relative scratch path prefixes (no leading or trailing `/`),
    /// always containing [`DEFAULT_SCRATCH_EXCLUDES`] plus any extra configured
    /// scratch paths in deterministic order.
    pub(crate) ignore: Vec<String>,
}

impl Default for SnapshotConfig {
    fn default() -> Self {
        Self {
            author_name: DEFAULT_AUTHOR_NAME.to_string(),
            author_email: DEFAULT_AUTHOR_EMAIL.to_string(),
            message: DEFAULT_COMMIT_MESSAGE.to_string(),
            ignore: normalized_defaults(),
        }
    }
}

/// Wire shape of a `snapshot` object in `bundle.json` (decision 0071 ruling 3).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSnapshot {
    #[serde(default)]
    author_name: Option<String>,
    #[serde(default)]
    author_email: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    ignore: Vec<String>,
}

/// Why a seat's `snapshot` declaration was refused at bundle compile time.
#[derive(Debug, PartialEq, Eq, Error)]
pub(crate) enum SnapshotConfigError {
    #[error(
        "seat '{phase}' declares 'snapshot'; 'snapshot' is only admitted on the 'verify' seat"
    )]
    NotVerifySeat { phase: String },
    #[error("seat '{phase}' snapshot must be a boolean or an object")]
    InvalidType { phase: String },
    #[error("seat '{phase}' snapshot object is invalid: {detail}")]
    InvalidObject { phase: String, detail: String },
    #[error("seat '{phase}' snapshot.{field} must be non-empty and free of control characters")]
    InvalidIdentity { phase: String, field: &'static str },
    #[error("seat '{phase}' snapshot.message must be non-empty and free of NUL bytes")]
    InvalidMessage { phase: String },
    #[error(
        "seat '{phase}' snapshot.ignore entry '{entry}' must be a relative path without '..', \
         leading '/', control characters, or glob/pathspec syntax"
    )]
    InvalidIgnore { phase: String, entry: String },
}

/// Parse and validate an optional seat-level `snapshot` declaration.
pub(crate) fn parse_seat_snapshot(
    phase: &str,
    raw: &Value,
) -> Result<Option<SnapshotConfig>, CompileError> {
    parse_seat_snapshot_typed(phase, raw).map_err(|err| CompileError::Invalid(err.to_string()))
}

pub(super) fn parse_seat_snapshot_typed(
    phase: &str,
    raw: &Value,
) -> Result<Option<SnapshotConfig>, SnapshotConfigError> {
    let Some(value) = raw.get("snapshot") else {
        return Ok(None);
    };
    if phase != phase_name::VERIFY {
        return Err(SnapshotConfigError::NotVerifySeat {
            phase: phase.to_string(),
        });
    }
    match value {
        Value::Bool(false) => Ok(None),
        Value::Bool(true) => Ok(Some(SnapshotConfig::default())),
        Value::Object(_) => parse_snapshot_object(phase, value).map(Some),
        _ => Err(SnapshotConfigError::InvalidType {
            phase: phase.to_string(),
        }),
    }
}

fn parse_snapshot_object(
    phase: &str,
    value: &Value,
) -> Result<SnapshotConfig, SnapshotConfigError> {
    let parsed: RawSnapshot = serde_json::from_value(value.clone()).map_err(|err| {
        SnapshotConfigError::InvalidObject {
            phase: phase.to_string(),
            detail: err.to_string(),
        }
    })?;
    let author_name = match parsed.author_name {
        Some(name) => validate_identity(phase, "author_name", name)?,
        None => DEFAULT_AUTHOR_NAME.to_string(),
    };
    let author_email = match parsed.author_email {
        Some(email) => validate_identity(phase, "author_email", email)?,
        None => DEFAULT_AUTHOR_EMAIL.to_string(),
    };
    let message = match parsed.message {
        Some(msg) => validate_message(phase, msg)?,
        None => DEFAULT_COMMIT_MESSAGE.to_string(),
    };
    let ignore = merge_ignores(phase, &parsed.ignore)?;
    Ok(SnapshotConfig {
        author_name,
        author_email,
        message,
        ignore,
    })
}

fn validate_identity(
    phase: &str,
    field: &'static str,
    value: String,
) -> Result<String, SnapshotConfigError> {
    let trimmed = value.trim();
    let invalid = trimmed.is_empty()
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '<' | '>'));
    if invalid {
        return Err(SnapshotConfigError::InvalidIdentity {
            phase: phase.to_string(),
            field,
        });
    }
    Ok(trimmed.to_string())
}

fn validate_message(phase: &str, value: String) -> Result<String, SnapshotConfigError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(SnapshotConfigError::InvalidMessage {
            phase: phase.to_string(),
        });
    }
    Ok(trimmed.to_string())
}

fn merge_ignores(phase: &str, extra: &[String]) -> Result<Vec<String>, SnapshotConfigError> {
    let mut merged: Vec<String> = normalized_defaults();
    let mut seen: BTreeSet<String> = merged.iter().cloned().collect();
    let mut extras = BTreeSet::new();
    for entry in extra {
        let normalized = normalize_ignore_entry(phase, entry)?;
        if seen.insert(normalized.clone()) {
            extras.insert(normalized);
        }
    }
    merged.extend(extras);
    Ok(merged)
}

fn normalized_defaults() -> Vec<String> {
    DEFAULT_SCRATCH_EXCLUDES
        .iter()
        .map(|entry| entry.trim_end_matches('/').to_string())
        .collect()
}

fn normalize_ignore_entry(phase: &str, raw: &str) -> Result<String, SnapshotConfigError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let bad_chars = trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with(':')
        || trimmed.contains('\\')
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '*' | '?' | '[' | ']'));
    if bad_chars {
        return Err(SnapshotConfigError::InvalidIgnore {
            phase: phase.to_string(),
            entry: raw.to_string(),
        });
    }
    let mut parts = Vec::new();
    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(seg) => parts.push(seg.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SnapshotConfigError::InvalidIgnore {
                    phase: phase.to_string(),
                    entry: raw.to_string(),
                });
            }
        }
    }
    if parts.is_empty() {
        return Err(SnapshotConfigError::InvalidIgnore {
            phase: phase.to_string(),
            entry: raw.to_string(),
        });
    }
    Ok(parts.join("/"))
}

/// Whether a repository-relative path `rel` lies within any normalized scratch
/// exclusion in `excludes`. Single-segment entries match any path component
/// (like `.tmp/` or `.pytest-tmp/` anywhere in the tree); multi-segment entries
/// match that prefix from the repository root.
pub(crate) fn is_excluded_path(rel: &str, excludes: &[String]) -> bool {
    let rel = rel.trim_start_matches("./").trim_end_matches('/');
    excludes.iter().any(|pattern| {
        if pattern.contains('/') {
            rel == pattern
                || rel
                    .strip_prefix(pattern.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        } else {
            rel.split('/').any(|component| component == pattern)
        }
    })
}
