//! Persisted O(1) tip metadata and per-attempt panel marker files for
//! [`super::FsEventLog`] (`#1515`, `#1455` Slice 2B).
//!
//! Keeps per-run append validation O(1) by caching only constant-size head
//! metadata (`events_len`, `head_offset`, `head_seq`, `head_hash`, `terminal`,
//! and first `run/started` engine version) in `tip.json`, while storing
//! engine-marked settled panel members per attempt under `marked/<sha256>.json`
//! so `tip.json` stays O(1) regardless of run length. Every append verifies
//! `tip.json` against the actual byte length, tail NDJSON record, and terminal
//! status of `events.ndjson`, falling back to full-stream verification if
//! `tip.json` is absent, malformed, or out of sync.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{EventEnvelope, EventType, EVENT_SCHEMA_VERSION};
use brokkr_core::fold::{lawful_after_terminal, terminal_event, Status};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ports::append_ops::{first_started_of, FirstStarted};
use crate::ports::fs_openat as posix;
use crate::ports::sync_dir;
use crate::{seat_record, StoreError};

use super::{open_dir_at, open_regular_at, parse_ndjson_line, EVENTS_FILE};

pub(super) const TIP_FILE: &str = "tip.json";
const TIP_TMP_PREFIX: &str = ".tip.tmp.";
const MARKED_DIR: &str = "marked";
const MARKED_TMP_PREFIX: &str = ".marked.tmp.";
const MARKED_VERSION: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkedFileV2 {
    version: u8,
    members: BTreeSet<String>,
}

enum MarkerRead {
    V2(BTreeSet<String>),
    Legacy,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TipTerminal {
    Completed,
    Stopped,
}

impl TipTerminal {
    fn from_terminal(status: Status) -> Self {
        match status {
            Status::Completed => Self::Completed,
            _ => Self::Stopped,
        }
    }

    fn into_status(self) -> Status {
        match self {
            Self::Completed => Status::Completed,
            Self::Stopped => Status::Stopped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TipTerminalRef {
    status: TipTerminal,
    seq: u64,
    offset: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum TipTerminalField {
    Ref(TipTerminalRef),
    Legacy(TipTerminal),
}

impl TipTerminalField {
    fn status(self) -> TipTerminal {
        match self {
            Self::Ref(term) => term.status,
            Self::Legacy(status) => status,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "engine", rename_all = "snake_case")]
enum TipFirstStarted {
    None,
    Found(Option<String>),
}

impl TipFirstStarted {
    fn to_first_started(&self) -> FirstStarted {
        match self {
            Self::None => FirstStarted::None,
            Self::Found(engine) => FirstStarted::Found(engine.clone()),
        }
    }
}

/// Persisted O(1) bounded-append tip metadata stored in `<run-dir>/tip.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::ports) struct TipState {
    pub(super) events_len: u64,
    pub(super) head_offset: u64,
    pub(super) head_seq: u64,
    pub(super) head_hash: String,
    terminal: Option<TipTerminalField>,
    first_started: TipFirstStarted,
}

impl TipState {
    /// Initial tip state for an empty event stream.
    pub(super) fn empty() -> Self {
        Self {
            events_len: 0,
            head_offset: 0,
            head_seq: 0,
            head_hash: ZERO_HASH.to_string(),
            terminal: None,
            first_started: TipFirstStarted::None,
        }
    }

    /// Build a [`TipState`] from a verified stream and its serialized NDJSON bytes.
    pub(super) fn from_stream(events: &[EventEnvelope], ndjson_bytes: &[u8]) -> Self {
        let mut tip = Self::empty();
        tip.advance(events, ndjson_bytes);
        tip
    }

    /// Advance this tip state by a newly appended, already-validated batch and
    /// its exact canonical NDJSON bytes.
    pub(super) fn advance(&mut self, envelopes: &[EventEnvelope], appended_bytes: &[u8]) {
        let base_offset = self.events_len;
        if let Some(last) = envelopes.last() {
            let line_start = last_line_offset(appended_bytes);
            self.head_offset = base_offset + line_start;
            self.events_len += appended_bytes.len() as u64;
            self.head_seq = last.seq;
            self.head_hash = last.event_hash.clone();
        }
        let mut cursor = base_offset;
        for (env, line_bytes) in envelopes
            .iter()
            .zip(appended_bytes.split_inclusive(|&b| b == b'\n'))
        {
            if self.terminal.is_none() {
                if let Some(status) = terminal_event(env.event_type) {
                    self.terminal = Some(TipTerminalField::Ref(TipTerminalRef {
                        status: TipTerminal::from_terminal(status),
                        seq: env.seq,
                        offset: cursor,
                    }));
                }
            }
            if self.first_started == TipFirstStarted::None {
                if let FirstStarted::Found(engine) = first_started_of(env) {
                    self.first_started = TipFirstStarted::Found(engine);
                }
            }
            cursor += line_bytes.len() as u64;
        }
    }

    pub(super) fn terminal_status(&self) -> Option<Status> {
        self.terminal.map(|term| term.status().into_status())
    }

    pub(super) fn first_started(&self) -> FirstStarted {
        self.first_started.to_first_started()
    }
}

fn last_line_offset(ndjson_bytes: &[u8]) -> u64 {
    let body = ndjson_bytes.strip_suffix(b"\n").unwrap_or(ndjson_bytes);
    body.iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |idx| (idx + 1) as u64)
}

fn attempt_marker_name(attempt_id: &str) -> String {
    let digest = Sha256::digest(attempt_id.as_bytes());
    format!("{}.json", hex::encode(digest))
}

/// Extract engine-marked settled panel members grouped by `attempt_id`, plus
/// empty initial entries for attempts opened by `effect/started`.
pub(super) fn collect_marked(envelopes: &[EventEnvelope]) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for env in envelopes {
        if env.event_type == EventType::EffectStarted {
            if let Some(attempt) = started_attempt_id(env) {
                out.entry(attempt.to_owned()).or_default();
            }
        }
        if let Some(member) = seat_record::marked_member(env.event_type, &env.payload) {
            let attempt = env.payload["attempt_id"].as_str().unwrap_or_default();
            out.entry(attempt.to_owned())
                .or_default()
                .insert(member.to_owned());
        }
    }
    out
}

fn started_attempt_id(env: &EventEnvelope) -> Option<&str> {
    env.attempt_id
        .as_deref()
        .or_else(|| env.payload.get("attempt_id").and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
}

/// Merge `extra` marked panel members into `target`.
pub(super) fn merge_marked(
    target: &mut BTreeMap<String, BTreeSet<String>>,
    extra: BTreeMap<String, BTreeSet<String>>,
) {
    for (attempt, members) in extra {
        target.entry(attempt).or_default().extend(members);
    }
}

/// Filter an in-memory marked map down to `attempts`.
pub(super) fn filter_marked(
    source: &BTreeMap<String, BTreeSet<String>>,
    attempts: &BTreeSet<&str>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut out = BTreeMap::new();
    for (attempt, members) in source {
        if attempts.contains(attempt.as_str()) {
            out.insert(attempt.clone(), members.clone());
        }
    }
    out
}

/// Read per-attempt marked panel records for `attempts` from `<run-dir>/marked/`.
///
/// Returns `Ok(None)` when `<run-dir>/marked/` or any requested attempt's
/// marker file is missing so the caller rebuilds the authoritative marked
/// member set from `events.ndjson` instead of silently returning an empty set.
pub(super) fn read_marked_for(
    run_dir_fd: &File,
    run_dir: &Path,
    attempts: &BTreeSet<&str>,
) -> Result<Option<BTreeMap<String, BTreeSet<String>>>, StoreError> {
    let marked_dir = run_dir.join(MARKED_DIR);
    let Some(marked_fd) = open_dir_at(run_dir_fd, MARKED_DIR, &marked_dir)? else {
        return Ok(None);
    };
    let mut out = BTreeMap::new();
    for attempt in attempts {
        let name = attempt_marker_name(attempt);
        let path = marked_dir.join(&name);
        let MarkerRead::V2(members) = read_marker_set(&marked_fd, &name, &path)? else {
            return Ok(None);
        };
        if !members.is_empty() {
            out.insert((*attempt).to_owned(), members);
        }
    }
    Ok(Some(out))
}

/// What a [`persist_marked_members`] caller holds in its `marked` sets.
pub(super) enum MarkedBasis<'a> {
    /// Every member the run has marked for each attempt `marked` names, so a
    /// missing or legacy marker is replaced by `marked` whole.
    Complete,
    /// Only the appended batch's members. When `surveyed`, the run had no
    /// earlier marker to lose and a missing marker starts empty. Otherwise
    /// a missing or legacy marker is never recreated from the batch alone:
    /// `rebuild_all` rebuilds the authoritative member sets from the
    /// verified stream, so previously checkpointed members cannot disappear
    /// from validation.
    Batch {
        surveyed: bool,
        rebuild_all: &'a mut dyn FnMut() -> Result<BTreeMap<String, BTreeSet<String>>, StoreError>,
    },
}

/// Persist per-attempt marked panel records under `<run-dir>/marked/` in O(1)
/// per touched attempt, doing zero I/O when `marked` is empty; `basis` says
/// how a missing or legacy marker is filled.
pub(super) fn persist_marked_members(
    run_dir_fd: &File,
    run_dir: &Path,
    marked: &BTreeMap<String, BTreeSet<String>>,
    mut basis: MarkedBasis<'_>,
) -> Result<(), StoreError> {
    if marked.is_empty() {
        return Ok(());
    }
    let marked_dir = run_dir.join(MARKED_DIR);
    if let Err(err) = fs::create_dir(&marked_dir) {
        if err.kind() != io::ErrorKind::AlreadyExists {
            return Err(StoreError::Io(err));
        }
    }
    let marked_fd =
        open_dir_at(run_dir_fd, MARKED_DIR, &marked_dir)?.expect("marked directory created above");
    let mut rebuilt: Option<BTreeMap<String, BTreeSet<String>>> = None;
    for (attempt, members) in marked {
        let name = attempt_marker_name(attempt);
        let path = marked_dir.join(&name);
        let mut stored =
            resolve_stored_markers(&marked_fd, &name, &path, attempt, &mut basis, &mut rebuilt)?;
        stored.extend(members.iter().cloned());
        let payload = MarkedFileV2 {
            version: MARKED_VERSION,
            members: stored,
        };
        write_atomic_file(
            &marked_dir,
            MARKED_TMP_PREFIX,
            &name,
            &serde_json::to_vec(&payload)?,
        )?;
    }
    sync_dir(run_dir)?;
    Ok(())
}

fn resolve_stored_markers(
    marked_fd: &File,
    name: &str,
    path: &Path,
    attempt: &str,
    basis: &mut MarkedBasis<'_>,
    rebuilt: &mut Option<BTreeMap<String, BTreeSet<String>>>,
) -> Result<BTreeSet<String>, StoreError> {
    match (read_marker_set(marked_fd, name, path)?, basis) {
        (MarkerRead::V2(existing), _) => Ok(existing),
        (_, MarkedBasis::Complete)
        | (MarkerRead::Missing, MarkedBasis::Batch { surveyed: true, .. }) => Ok(BTreeSet::new()),
        (MarkerRead::Missing | MarkerRead::Legacy, MarkedBasis::Batch { rebuild_all, .. }) => {
            let all = match rebuilt.as_ref() {
                Some(all) => all,
                None => rebuilt.insert(rebuild_all()?),
            };
            Ok(all.get(attempt).cloned().unwrap_or_default())
        }
    }
}

fn read_marker_set(marked_fd: &File, name: &str, path: &Path) -> Result<MarkerRead, StoreError> {
    let mut file = match open_regular_at(marked_fd, name, path, posix::O_RDONLY) {
        Ok(file) => file,
        Err(StoreError::Io(err)) if err.kind() == io::ErrorKind::NotFound => {
            return Ok(MarkerRead::Missing);
        }
        Err(err) => return Err(err),
    };
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)?;
    match serde_json::from_slice::<MarkedFileV2>(&raw) {
        Ok(v2) if v2.version == MARKED_VERSION => Ok(MarkerRead::V2(v2.members)),
        Ok(_) => Ok(MarkerRead::Legacy),
        Err(v2_err) => {
            if serde_json::from_slice::<BTreeSet<String>>(&raw).is_ok() {
                Ok(MarkerRead::Legacy)
            } else {
                Err(v2_err.into())
            }
        }
    }
}

pub(super) fn read_tip(run_dir_fd: &File, run_dir: &Path) -> Result<Option<TipState>, StoreError> {
    let tip_path = run_dir.join(TIP_FILE);
    let mut tip_file = match open_regular_at(run_dir_fd, TIP_FILE, &tip_path, posix::O_RDONLY) {
        Ok(file) => file,
        Err(StoreError::Io(err)) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let mut raw = Vec::new();
    tip_file.read_to_end(&mut raw)?;
    Ok(serde_json::from_slice::<TipState>(&raw).ok())
}

/// Try to load `tip.json` and verify it in O(1) against `events.ndjson`'s
/// length, tail NDJSON line, and terminal status. Returns `Ok(None)` when
/// `tip.json` is missing, unreadable as valid JSON, or inconsistent with
/// `events.ndjson` so the caller falls back to full-stream verification.
/// Refuses symlinks with [`StoreError::SymlinkRefused`].
pub(super) fn load_verified_tip(
    run_dir_fd: &File,
    run_dir: &Path,
    run_id: &str,
) -> Result<Option<TipState>, StoreError> {
    let Some(tip) = read_tip(run_dir_fd, run_dir)? else {
        return Ok(None);
    };
    let events_path = run_dir.join(EVENTS_FILE);
    let mut events_file = open_regular_at(run_dir_fd, EVENTS_FILE, &events_path, posix::O_RDONLY)?;
    let file_len = events_file.metadata()?.len();
    if tip.events_len != file_len {
        return Ok(None);
    }
    if file_len == 0 {
        return Ok((tip == TipState::empty()).then_some(tip));
    }
    verify_nonempty_tip(&mut events_file, &events_path, run_id, file_len, tip)
}

fn verify_nonempty_tip(
    events_file: &mut File,
    events_path: &Path,
    run_id: &str,
    file_len: u64,
    tip: TipState,
) -> Result<Option<TipState>, StoreError> {
    if tip.head_seq == 0 || tip.head_offset >= file_len {
        return Ok(None);
    }
    events_file.seek(SeekFrom::Start(tip.head_offset))?;
    let mut tail_bytes = Vec::with_capacity((file_len - tip.head_offset) as usize);
    events_file.read_to_end(&mut tail_bytes)?;
    let Ok(tail_str) = std::str::from_utf8(&tail_bytes) else {
        return Ok(None);
    };
    let Some(line) = tail_str.strip_suffix('\n') else {
        return Ok(None);
    };
    if line.contains('\n') {
        return Ok(None);
    }
    let Ok(env) = parse_ndjson_line(events_path, run_id, tip.head_seq as i64, line) else {
        return Ok(None);
    };
    // Post-terminal annotations (`operator/commanded` and `operator/rejected`,
    // never `operator/accepted`) are lawful after a terminal event. When
    // `tip.terminal` names the terminal record's `(status, seq, offset)`, verify
    // that single terminal record in O(1) instead of rescanning the full stream;
    // when `tip.terminal` is `None` on a post-terminal-lawful tail, force a
    // full-stream rebuild so a tampered `terminal: null` cannot hide an earlier
    // terminal event. Any other non-terminal tail cannot lawfully follow a
    // terminal, so `tip.terminal` must be `None`.
    let mut tip = tip;
    if tip.head_seq == 1 && tip.first_started() != first_started_of(&env) {
        return Ok(None);
    }
    let terminal_ok = verify_tip_terminal(events_file, events_path, run_id, &env, &mut tip)?;
    let matches = (
        env.run_id.as_str(),
        env.seq,
        env.event_hash.as_str(),
        env.event_schema_version,
    ) == (
        run_id,
        tip.head_seq,
        tip.head_hash.as_str(),
        EVENT_SCHEMA_VERSION,
    ) && env.event_hash == env.compute_hash()
        && terminal_ok;
    Ok(matches.then_some(tip))
}

fn verify_tip_terminal(
    events_file: &mut File,
    events_path: &Path,
    run_id: &str,
    env: &EventEnvelope,
    tip: &mut TipState,
) -> Result<bool, StoreError> {
    Ok(match terminal_event(env.event_type) {
        Some(status) => {
            let expected = TipTerminal::from_terminal(status);
            match tip.terminal {
                Some(TipTerminalField::Ref(term_ref)) => {
                    term_ref
                        == TipTerminalRef {
                            status: expected,
                            seq: tip.head_seq,
                            offset: tip.head_offset,
                        }
                }
                Some(TipTerminalField::Legacy(legacy)) if legacy == expected => {
                    tip.terminal = Some(TipTerminalField::Ref(TipTerminalRef {
                        status: expected,
                        seq: tip.head_seq,
                        offset: tip.head_offset,
                    }));
                    true
                }
                Some(TipTerminalField::Legacy(_)) | None => false,
            }
        }
        None if !lawful_after_terminal(env.event_type) => tip.terminal.is_none(),
        None => match tip.terminal {
            Some(TipTerminalField::Ref(term_ref)) => verify_terminal_line(
                events_file,
                events_path,
                run_id,
                tip.head_offset,
                tip.head_seq,
                term_ref,
            )?,
            Some(TipTerminalField::Legacy(status)) => {
                let found =
                    find_legacy_terminal(events_file, events_path, env, tip.head_offset, status)?;
                tip.terminal = found.map(TipTerminalField::Ref);
                found.is_some()
            }
            None => false,
        },
    })
}

// Legacy tips did not record the terminal offset. Walk backwards only over
// the linked annotation suffix, checking each record until its terminal.
fn find_legacy_terminal(
    file: &mut File,
    path: &Path,
    head: &EventEnvelope,
    mut offset: u64,
    status: TipTerminal,
) -> Result<Option<TipTerminalRef>, StoreError> {
    let mut previous_hash = head.previous_hash.clone();
    let mut seq = head.seq;
    while offset > 0 && seq > 1 {
        let start = preceding_line_start(file, offset)?;
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![0; (offset - start) as usize];
        file.read_exact(&mut bytes)?;
        seq -= 1;
        let line = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| s.strip_suffix('\n'));
        let Some(event) =
            line.and_then(|s| parse_ndjson_line(path, &head.run_id, seq as i64, s).ok())
        else {
            return Ok(None);
        };
        if (
            event.run_id.as_str(),
            event.seq,
            event.event_schema_version,
            event.event_hash.as_str(),
        ) != (
            head.run_id.as_str(),
            seq,
            EVENT_SCHEMA_VERSION,
            previous_hash.as_str(),
        ) || event.event_hash != event.compute_hash()
        {
            return Ok(None);
        }
        if let Some(terminal) = terminal_event(event.event_type) {
            let actual = TipTerminal::from_terminal(terminal);
            return Ok((actual == status).then_some(TipTerminalRef {
                status,
                seq,
                offset: start,
            }));
        }
        if !lawful_after_terminal(event.event_type) {
            return Ok(None);
        }
        offset = start;
        previous_hash = event.previous_hash;
    }
    Ok(None)
}

fn preceding_line_start(file: &mut File, offset: u64) -> Result<u64, StoreError> {
    let mut end = offset - 1;
    let mut buffer = [0; 4096];
    while end > 0 {
        let start = end.saturating_sub(buffer.len() as u64);
        let chunk = &mut buffer[..(end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(chunk)?;
        if let Some(index) = chunk.iter().rposition(|&b| b == b'\n') {
            return Ok(start + index as u64 + 1);
        }
        end = start;
    }
    Ok(0)
}

fn verify_terminal_line(
    events_file: &mut File,
    events_path: &Path,
    run_id: &str,
    head_offset: u64,
    head_seq: u64,
    term_ref: TipTerminalRef,
) -> Result<bool, StoreError> {
    if term_ref.seq == 0 || term_ref.seq >= head_seq || term_ref.offset >= head_offset {
        return Ok(false);
    }
    events_file.seek(SeekFrom::Start(term_ref.offset))?;
    let max_len = head_offset - term_ref.offset;
    let mut reader = BufReader::new(events_file.take(max_len));
    let mut line_bytes = Vec::new();
    let read = reader.read_until(b'\n', &mut line_bytes)?;
    if read == 0 {
        return Ok(false);
    }
    let Ok(line_str) = std::str::from_utf8(&line_bytes) else {
        return Ok(false);
    };
    let Some(line) = line_str.strip_suffix('\n') else {
        return Ok(false);
    };
    let Ok(env) = parse_ndjson_line(events_path, run_id, term_ref.seq as i64, line) else {
        return Ok(false);
    };
    Ok((
        env.run_id.as_str(),
        env.seq,
        env.event_schema_version,
        terminal_event(env.event_type).map(TipTerminal::from_terminal),
    ) == (
        run_id,
        term_ref.seq,
        EVENT_SCHEMA_VERSION,
        Some(term_ref.status),
    ) && env.event_hash == env.compute_hash())
}

/// Atomically write `tip.json` inside `run_dir` via temp file + `sync_data` +
/// `rename` + `sync_dir`.
pub(super) fn write_tip_atomic(run_dir: &Path, tip: &TipState) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec(tip)?;
    write_atomic_file(run_dir, TIP_TMP_PREFIX, TIP_FILE, &bytes)
}

fn write_atomic_file(
    dir: &Path,
    tmp_prefix: &str,
    target_name: &str,
    bytes: &[u8],
) -> Result<(), StoreError> {
    let tmp_name = format!("{tmp_prefix}{}", uuid::Uuid::new_v4());
    let tmp_path = dir.join(tmp_name);
    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_data()?;
        fs::rename(&tmp_path, dir.join(target_name))?;
        sync_dir(dir)?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(StoreError::Io(err));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tip_tests.rs"]
mod tests;
