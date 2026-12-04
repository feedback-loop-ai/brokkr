//! Reading the applied effort an Antigravity CLI turn echoed in its kept
//! `transcript.jsonl` (`#1324`, decision 0035 rulings 3 and 6).
//!
//! Agy's stdout stream carries no effort, so per-turn `seat-turn` checkpoints
//! keep `not reported`. After the turn ends, when the keeper keeps
//! `transcript.jsonl`, this module reads only that kept copy under the same
//! `openat` + `O_NOFOLLOW` + regular-file + [`TRANSCRIPT_SOURCE_CAP`] rules —
//! never walking into the engine HOME a second time — and scans only the
//! `PLANNER_RESPONSE` rows added by this invocation.
//!
//! Because an unboxed seat's own commands can write `transcript.jsonl` in the
//! engine HOME before keeping, every `model` slug is treated as untrusted
//! input:
//! - any slug that changes under [`secret::mask_text`] settles as
//!   `not reported`;
//! - the effort is strictly what remains after `<base_model>-`, with no
//!   hyphen and passing [`super::super::effort_token`] unchanged (the driver
//!   does not hold the adapter's declared `efforts` list);
//! - any unparseable (non-UTF-8, truncated, or non-object) row in this
//!   invocation's slice invalidates an otherwise-agreed effort so a truncated
//!   disagreeing row cannot leave an earlier row's effort standing;
//! - every notice withholds the seat-chosen `model` slug completely so the
//!   keeper's rule (no seat-chosen id, path, or content reaches a notice)
//!   holds without exception.

use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use brokkr_core::seat::{AGY_TRANSCRIPT_FILE, TRANSCRIPT_SOURCE_CAP};
use rustix::fs::{fstat, openat, FileType, Mode};
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::{Map, Value};
use thiserror::Error;

use super::keep;
use super::restore;
use crate::secret::{self, BoundSecret};

/// Tracks traversal into `brain/<id>/.system_generated/logs/transcript.jsonl`
/// while [`restore`] copies a kept rejoin tree into the engine HOME so we count
/// pre-rejoin transcript rows in the same pass without an extra open (`#1324`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TranscriptTrack {
    Off,
    BrainRoot,
    SystemGenerated,
    Logs,
}

impl TranscriptTrack {
    pub(super) fn step_dir(self, name: &OsStr) -> Self {
        match self {
            Self::BrainRoot if name == OsStr::new(".system_generated") => Self::SystemGenerated,
            Self::SystemGenerated if name == OsStr::new("logs") => Self::Logs,
            Self::Off | Self::BrainRoot | Self::SystemGenerated | Self::Logs => Self::Off,
        }
    }

    pub(super) fn is_transcript_file(self, name: &OsStr) -> bool {
        self == Self::Logs && name == OsStr::new(AGY_TRANSCRIPT_FILE)
    }
}

/// Streaming newline-delimited row counter whose count matches [`split_rows`]
/// for every byte sequence, regardless of chunk boundaries.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct LineCounter {
    newlines: usize,
    any_bytes: bool,
    ended_with_newline: bool,
}

impl LineCounter {
    pub(super) fn feed(&mut self, chunk: &[u8]) {
        if chunk.is_empty() {
            return;
        }
        self.any_bytes = true;
        self.newlines += chunk.iter().filter(|&&b| b == b'\n').count();
        self.ended_with_newline = chunk.last() == Some(&b'\n');
    }

    pub(super) fn count(&self) -> usize {
        self.newlines + usize::from(self.any_bytes && !self.ended_with_newline)
    }
}

/// Why no applied effort was recorded from this invocation's `PLANNER_RESPONSE`
/// rows. Reported via [`keep::report_notice`]; every variant withholds the
/// transcript's `model` slug so no seat-chosen id, path, or content reaches a
/// notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(super) enum EffortNotice {
    #[error("agy applied effort not reported: a PLANNER_RESPONSE row had no valid model string")]
    MalformedModel,
    #[error(
        "agy applied effort not reported: a transcript row could not be parsed as a JSON object"
    )]
    MalformedRow,
    #[error("agy applied effort not reported: transcript model slug matched a bound secret")]
    MaskedSlug,
    #[error(
        "agy applied effort not reported: transcript model slug does not carry an effort for \
         the launched model"
    )]
    UnexpectedSlug,
    #[error(
        "agy applied effort not reported: transcript model slug has an invalid effort remainder"
    )]
    InvalidEffort,
    #[error("agy applied effort not reported: PLANNER_RESPONSE rows disagreed on effort")]
    Disagreed,
}

/// Outcome of reading the echoed applied effort for one kept agy transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum EffortReading {
    Applied(String),
    NotReported(Option<EffortNotice>),
}

/// Read this invocation's applied effort from `kept`, write it into
/// `session_meta` when present, and return any notice for the caller to report.
/// On a resumed turn, rows restored from earlier turns are skipped; on a cold
/// turn, all rows of the kept transcript belong to this invocation.
pub(super) fn record_kept(
    kept: &keep::Kept,
    base_model: &str,
    resumed: bool,
    prior_transcript_rows: usize,
    bindings: &[BoundSecret],
    session_meta: &mut Map<String, Value>,
) -> Option<EffortNotice> {
    let prior_rows = if resumed { prior_transcript_rows } else { 0 };
    match read_kept(kept, base_model, prior_rows, bindings) {
        EffortReading::Applied(level) => {
            session_meta.insert("effort".into(), Value::String(level));
            None
        }
        EffortReading::NotReported(notice) => notice,
    }
}

/// Read the applied effort for this invocation from `kept`'s already-kept
/// `transcript.jsonl`, skipping `prior_rows` restored from earlier turns.
/// Never opens the engine HOME and never fails the turn.
pub(super) fn read_kept(
    kept: &keep::Kept,
    base_model: &str,
    prior_rows: usize,
    bindings: &[BoundSecret],
) -> EffortReading {
    let Some(bytes) = read_kept_bytes(kept.home(), kept.locator(), TRANSCRIPT_SOURCE_CAP) else {
        return EffortReading::NotReported(None);
    };
    read_effort(&bytes, base_model, prior_rows, bindings)
}

pub(super) fn read_kept_bytes(parent: &Path, id: &str, cap: u64) -> Option<Vec<u8>> {
    let parent_fd = restore::open_existing_owned_parent(parent).ok()??;
    let conv_fd = openat(&parent_fd, id, keep::dir_flags(), Mode::empty()).ok()?;
    let conv_stat = fstat(&conv_fd).ok()?;
    let uid = rustix::process::geteuid().as_raw();
    if !keep::is_owned_private_dir(conv_stat.st_mode, conv_stat.st_uid, uid) {
        return None;
    }
    let file_fd = openat(
        &conv_fd,
        AGY_TRANSCRIPT_FILE,
        keep::source_file_flags(),
        Mode::empty(),
    )
    .ok()?;
    let file_stat = fstat(&file_fd).ok()?;
    if FileType::from_raw_mode(file_stat.st_mode) != FileType::RegularFile
        || file_stat.st_size.unsigned_abs() > cap
    {
        return None;
    }
    let mut bytes = Vec::new();
    File::from(file_fd)
        .take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= cap).then_some(bytes)
}

/// Extract the agreed applied effort from the `PLANNER_RESPONSE` rows in
/// `bytes` after skipping `prior_rows`.
pub(super) fn read_effort(
    bytes: &[u8],
    base_model: &str,
    prior_rows: usize,
    bindings: &[BoundSecret],
) -> EffortReading {
    let mut agreed: Option<String> = None;
    let mut saw_unparseable = false;
    for line in split_rows(bytes).skip(prior_rows) {
        let slug = match parse_transcript_row(line) {
            TranscriptRow::Other => continue,
            TranscriptRow::Unparseable => {
                saw_unparseable = true;
                continue;
            }
            TranscriptRow::PlannerMalformedModel => {
                return EffortReading::NotReported(Some(EffortNotice::MalformedModel));
            }
            TranscriptRow::PlannerModel(slug) => slug,
        };
        let level = match extract_effort(&slug, base_model, bindings) {
            Ok(level) => level,
            Err(notice) => return EffortReading::NotReported(Some(notice)),
        };
        match &agreed {
            None => agreed = Some(level),
            Some(prev) if prev == &level => {}
            Some(_) => return EffortReading::NotReported(Some(EffortNotice::Disagreed)),
        }
    }
    match (agreed, saw_unparseable) {
        (Some(_), true) => EffortReading::NotReported(Some(EffortNotice::MalformedRow)),
        (Some(level), false) => EffortReading::Applied(level),
        (None, _) => EffortReading::NotReported(None),
    }
}

pub(super) fn split_rows(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let trimmed = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let empty = bytes.is_empty();
    trimmed.split(|&b| b == b'\n').skip(usize::from(empty))
}

fn extract_effort(
    slug: &str,
    base_model: &str,
    bindings: &[BoundSecret],
) -> Result<String, EffortNotice> {
    if secret::mask_text(slug.as_bytes(), bindings) != slug {
        return Err(EffortNotice::MaskedSlug);
    }
    let Some(remainder) = slug
        .strip_prefix(base_model)
        .and_then(|rest| rest.strip_prefix('-'))
    else {
        return Err(EffortNotice::UnexpectedSlug);
    };
    if remainder.contains('-') {
        return Err(EffortNotice::InvalidEffort);
    }
    match super::super::effort_token(remainder) {
        Some(level) if level == remainder => Ok(level),
        _ => Err(EffortNotice::InvalidEffort),
    }
}

enum TranscriptRow {
    Other,
    Unparseable,
    PlannerModel(String),
    PlannerMalformedModel,
}

fn parse_transcript_row(line: &[u8]) -> TranscriptRow {
    let Ok(text) = std::str::from_utf8(line) else {
        return TranscriptRow::Unparseable;
    };
    serde_json::from_str::<RowWrapper>(text).map_or(TranscriptRow::Unparseable, |w| w.0)
}

struct RowWrapper(TranscriptRow);

impl<'de> Deserialize<'de> for RowWrapper {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(RowVisitor).map(Self)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawField {
    Text(String),
    Other(IgnoredAny),
}

struct RowVisitor;

impl<'de> Visitor<'de> for RowVisitor {
    type Value = TranscriptRow;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a transcript JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<TranscriptRow, A::Error> {
        let (mut type_count, mut is_planner) = (0usize, false);
        let (mut model_count, mut model) = (0usize, None);
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "type" => {
                    type_count += 1;
                    is_planner |= matches!(
                        map.next_value::<RawField>()?,
                        RawField::Text(kind) if kind == "PLANNER_RESPONSE"
                    );
                }
                "model" => {
                    model_count += 1;
                    let value = map.next_value::<RawField>()?;
                    if model_count == 1 {
                        model = Some(value);
                    }
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        if !is_planner {
            return Ok(TranscriptRow::Other);
        }
        if type_count != 1 {
            return Ok(TranscriptRow::PlannerMalformedModel);
        }
        Ok(match (model_count, model) {
            (1, Some(RawField::Text(slug))) => TranscriptRow::PlannerModel(slug),
            _ => TranscriptRow::PlannerMalformedModel,
        })
    }
}
