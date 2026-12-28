//! Pure validation and journal provenance for the operated repository's
//! `AGENTS.md` (decision 0187).
//!
//! Zero I/O, zero clocks, zero process execution (decision 0071 ruling 1).
//! `brokkr-runtime` reads `<workdir>/AGENTS.md` with `O_NOFOLLOW | O_NONBLOCK`,
//! passes its raw bytes to [`validate_bytes`], delivers the verified text to
//! every model harness through the seat prompt, and records [`AgentsMdRecord`]
//! on `effect/started`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::canonical::{is_sha256_hex, sha256_bytes};

/// The single canonical filename for operated-repository agent rules
/// (decision 0187 ruling 1). Harness-native names such as `CLAUDE.md` are
/// never read in its place.
pub const FILENAME: &str = "AGENTS.md";

/// Maximum accepted size of `<workdir>/AGENTS.md` in bytes (64 KiB,
/// decision 0187 ruling 2). Files over this cap are refused fail-closed.
pub const MAX_BYTES: usize = 64 * 1024;

/// Payload field on `effect/started` naming which site tags of a mixed panel
/// or sequence received `AGENTS.md` (decision 0187 ruling 4). Omitted when
/// every site in the attempt received it or when no site received it.
pub const SITES_FIELD: &str = "agents_md_sites";

/// Number of leading SHA-256 hex characters shown in compact summaries.
const SHORT_DIGEST_LEN: usize = 12;

/// Why raw bytes read from `<workdir>/AGENTS.md` were refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AgentsMdContentError {
    #[error("AGENTS.md exceeds the {limit}-byte limit")]
    TooLarge { limit: usize },
    #[error("AGENTS.md contains a NUL byte")]
    NulByte,
    #[error("AGENTS.md is not valid UTF-8")]
    InvalidUtf8,
}

/// Validated provenance of a present `<workdir>/AGENTS.md` file: `sha256` is
/// guaranteed to be 64 lowercase ASCII hex characters and `bytes` is at most
/// [`MAX_BYTES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentsMdPresent {
    sha256: String,
    bytes: usize,
}

impl AgentsMdPresent {
    /// Construct a validated present-file provenance record.
    pub fn new(sha256: String, bytes: usize) -> Result<Self, AgentsMdRecordError> {
        if !is_sha256_hex(&sha256) {
            return Err(AgentsMdRecordError::InvalidDigest);
        }
        if bytes > MAX_BYTES {
            return Err(AgentsMdRecordError::ExceedsLimit {
                bytes,
                limit: MAX_BYTES,
            });
        }
        Ok(Self { sha256, bytes })
    }

    /// Validated 64-character lowercase hexadecimal SHA-256 digest.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Validated byte length (at most [`MAX_BYTES`]).
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Leading 12 hex characters of the validated 64-hex ASCII digest.
    pub fn short_digest(&self) -> &str {
        &self.sha256[..SHORT_DIGEST_LEN]
    }
}

/// Verified operated-repository `AGENTS.md` content and its SHA-256 identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentsMdDocument {
    text: String,
    present: AgentsMdPresent,
}

impl AgentsMdDocument {
    /// Exact validated UTF-8 bytes of `<workdir>/AGENTS.md`.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The journal provenance record corresponding to this verified document.
    pub fn record(&self) -> AgentsMdRecord {
        AgentsMdRecord::Present(self.present.clone())
    }
}

/// Validate raw bytes of `<workdir>/AGENTS.md` under decision 0187 ruling 2:
/// at most [`MAX_BYTES`], no NUL byte, and valid UTF-8.
pub fn validate_bytes(bytes: &[u8]) -> Result<AgentsMdDocument, AgentsMdContentError> {
    if bytes.len() > MAX_BYTES {
        return Err(AgentsMdContentError::TooLarge { limit: MAX_BYTES });
    }
    if bytes.contains(&0) {
        return Err(AgentsMdContentError::NulByte);
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| AgentsMdContentError::InvalidUtf8)?
        .to_owned();
    let sha256 = sha256_bytes(bytes);
    let present = AgentsMdPresent {
        sha256,
        bytes: bytes.len(),
    };
    Ok(AgentsMdDocument { text, present })
}

/// Why a journaled `agents_md` record failed typed validation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AgentsMdRecordError {
    #[error("agents_md record does not match expected shape: {0}")]
    Shape(String),
    #[error("agents_md present record requires both sha256 and bytes")]
    IncompletePresent,
    #[error("agents_md absent record must not carry sha256 or bytes")]
    FieldsOnAbsent,
    #[error("agents_md sha256 must be 64 lowercase hex characters")]
    InvalidDigest,
    #[error("agents_md byte count {bytes} exceeds the {limit}-byte limit")]
    ExceedsLimit { bytes: usize, limit: usize },
    #[error("agents_md_sites must be a non-empty array of non-empty site tags")]
    InvalidSites,
    #[error("agents_md_sites cannot appear without an agents_md record")]
    SitesWithoutRecord,
}

/// Closed status vocabulary of [`AgentsMdRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentsMdStatus {
    Present,
    Absent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAgentsMdRecord {
    status: AgentsMdStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bytes: Option<usize>,
}

/// Journaled provenance of `<workdir>/AGENTS.md` on `effect/started`
/// (decision 0187 ruling 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(into = "RawAgentsMdRecord")]
pub enum AgentsMdRecord {
    Present(AgentsMdPresent),
    Absent,
}

impl From<AgentsMdRecord> for RawAgentsMdRecord {
    fn from(record: AgentsMdRecord) -> Self {
        match record {
            AgentsMdRecord::Present(present) => Self {
                status: AgentsMdStatus::Present,
                sha256: Some(present.sha256),
                bytes: Some(present.bytes),
            },
            AgentsMdRecord::Absent => Self {
                status: AgentsMdStatus::Absent,
                sha256: None,
                bytes: None,
            },
        }
    }
}

impl TryFrom<RawAgentsMdRecord> for AgentsMdRecord {
    type Error = AgentsMdRecordError;

    fn try_from(raw: RawAgentsMdRecord) -> Result<Self, Self::Error> {
        match raw.status {
            AgentsMdStatus::Absent => {
                if raw.sha256.is_some() || raw.bytes.is_some() {
                    return Err(AgentsMdRecordError::FieldsOnAbsent);
                }
                Ok(Self::Absent)
            }
            AgentsMdStatus::Present => {
                let (Some(sha256), Some(bytes)) = (raw.sha256, raw.bytes) else {
                    return Err(AgentsMdRecordError::IncompletePresent);
                };
                Ok(Self::Present(AgentsMdPresent::new(sha256, bytes)?))
            }
        }
    }
}

/// Read the optional `agents_md` record from an `effect/started` payload.
///
/// Returns `Ok(None)` when the field is absent (pre-0187 journals),
/// `Ok(Some(record))` when valid, and `Err` when present but malformed.
pub fn record_of(payload: &Value) -> Result<Option<AgentsMdRecord>, AgentsMdRecordError> {
    let Some(raw) = payload.get("agents_md") else {
        return Ok(None);
    };
    let parsed: RawAgentsMdRecord = serde_json::from_value(raw.clone())
        .map_err(|err| AgentsMdRecordError::Shape(err.to_string()))?;
    AgentsMdRecord::try_from(parsed).map(Some)
}

/// Typed `agents_md` provenance on one `effect/started` event: the file record
/// plus an optional site allowlist (`agents_md_sites`) when a mixed panel or
/// sequence delivered `AGENTS.md` to only a subset of its sites (decision 0187
/// ruling 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentsMdAttempt {
    record: AgentsMdRecord,
    sites: Option<Vec<String>>,
}

impl AgentsMdAttempt {
    /// The validated `AGENTS.md` file provenance record for this attempt.
    pub fn record(&self) -> &AgentsMdRecord {
        &self.record
    }

    /// Whether this attempt's `AGENTS.md` record applies to `member`.
    /// Returns `true` when every site in the attempt received `AGENTS.md`, or
    /// when `member` is listed in `agents_md_sites`.
    pub fn applies_to_member(&self, member: &str) -> bool {
        match &self.sites {
            None => true,
            Some(sites) => sites.iter().any(|site| site == member),
        }
    }
}

/// Read both `agents_md` and optional `agents_md_sites` from an
/// `effect/started` payload.
pub fn attempt_of(payload: &Value) -> Result<Option<AgentsMdAttempt>, AgentsMdRecordError> {
    let record = record_of(payload)?;
    let raw_sites = payload.get(SITES_FIELD);
    let Some(record) = record else {
        if raw_sites.is_some() {
            return Err(AgentsMdRecordError::SitesWithoutRecord);
        }
        return Ok(None);
    };
    let sites = match raw_sites {
        None => None,
        Some(raw) => Some(parse_sites(raw)?),
    };
    Ok(Some(AgentsMdAttempt { record, sites }))
}

fn parse_sites(raw: &Value) -> Result<Vec<String>, AgentsMdRecordError> {
    let sites: Vec<String> =
        serde_json::from_value(raw.clone()).map_err(|_| AgentsMdRecordError::InvalidSites)?;
    if sites.is_empty() || sites.iter().any(String::is_empty) {
        return Err(AgentsMdRecordError::InvalidSites);
    }
    Ok(sites)
}

#[cfg(test)]
mod tests;
