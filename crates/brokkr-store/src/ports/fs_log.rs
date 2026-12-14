//! Per-run filesystem [`FsEventLog`] implementation of [`EventLog`] (decision
//! 0126 ruling 4, Slice 2).
//!
//! Each run lives in its own directory `<root>/<run-id>/` holding:
//! - `manifest.json` — immutable run manifest published atomically with the run
//!   directory via a hidden staging directory, `sync_data()`, and `rename`.
//! - `events.ndjson` — append-only canonical NDJSON event stream written with
//!   `O_APPEND`, `sync_data()`, and rollback truncation on write/sync failure.
//! - `.lock` — per-run advisory lock file coordinated via Rust 1.89's
//!   [`std::fs::File::lock`] and [`std::fs::File::lock_shared`].
//!
//! Independent runs share zero locks on appends and reads, eliminating
//! cross-run write contention.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventEnvelope;
use serde::Serialize;
use serde_json::Value;

use crate::{damage, import, Damage, StoreError};

mod lock_io;
mod tip;

#[cfg(test)]
pub(super) use lock_io::open_lock_at_with;
pub(super) use lock_io::open_lock_exclusive;
use lock_io::{
    open_create_lock, open_dir_at, open_lock_at, open_manifest_at, open_regular_at,
    reject_symlink_child,
};
#[cfg(test)]
pub(super) use lock_io::{open_lock_exclusive_with, open_no_symlink_with, open_or_create_lock_at};

use super::append_ops::{validate_append_batch_bounded, BoundedAppendChecks, FirstStarted};
use super::fs_openat as posix;
use super::{
    format_canonical_ndjson, lease_text, normalize_storage_path, reject_symlink,
    reject_symlink_path, sync_dir, validate_append_batch, validate_import_stream,
    validate_manifest, verify_chain_checked, ClaimLease, EventLog, RunMetadata,
};
use tip::{
    collect_marked, filter_marked, load_verified_tip, merge_marked, persist_marked_members,
    read_marked_for, read_tip, write_tip_atomic, MarkedBasis, TipState, TIP_FILE,
};

#[cfg(test)]
thread_local! {
    static FULL_FS_LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_full_fs_loads() -> usize {
    FULL_FS_LOADS.with(std::cell::Cell::take)
}

const MANIFEST_FILE: &str = "manifest.json";
const EVENTS_FILE: &str = "events.ndjson";
const RUN_META_FILE: &str = "run_meta.json";
const CLAIM_LEASE_FILE: &str = "claim_lease";
const LOCK_FILE: &str = ".lock";
const CREATE_LOCK_FILE: &str = ".create.lock";
const STAGING_PREFIX: &str = ".staging-";

type MarkedMap = BTreeMap<String, BTreeSet<String>>;

/// Filesystem-backed per-run [`EventLog`] storing each run under
/// `<root>/<run-id>/manifest.json` and `<root>/<run-id>/events.ndjson`.
pub struct FsEventLog {
    root: PathBuf,
    root_dir: File,
}

impl FsEventLog {
    /// Open (creating if absent) a filesystem event log rooted at `root`.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_at(root.as_ref())
    }

    /// Open an existing filesystem event log strictly read-only, never
    /// creating `root` or any sidecar file.
    pub fn open_read_only(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_at_mode(root.as_ref(), false, |_| {})
    }

    fn open_at(root: &Path) -> Result<Self, StoreError> {
        Self::open_at_with(root, |_| {})
    }

    pub(super) fn open_at_with(
        root: &Path,
        after_open: impl FnOnce(&Path),
    ) -> Result<Self, StoreError> {
        Self::open_at_mode(root, true, after_open)
    }

    fn open_at_mode(
        root: &Path,
        create: bool,
        after_open: impl FnOnce(&Path),
    ) -> Result<Self, StoreError> {
        let root = normalize_storage_path(root)?;
        let existing = reject_symlink_path(&root)?;
        if create {
            fs::create_dir_all(&root)?;
        } else {
            let Some(meta) = existing else {
                return Err(StoreError::Io(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("event log root does not exist: {}", root.display()),
                )));
            };
            if !meta.is_dir() {
                return Err(StoreError::Io(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("event log root is not a directory: {}", root.display()),
                )));
            }
        }
        let pre = reject_symlink_path(&root)?;
        let root_dir = File::open(&root)?;
        let post = root_dir.metadata()?;
        after_open(&root);
        let after = reject_symlink_path(&root)?;
        if (
            post.is_dir(),
            same_dir(&pre, &post),
            same_dir(&after, &post),
        ) != (true, true, true)
        {
            return Err(StoreError::SymlinkRefused(root));
        }
        Ok(Self { root, root_dir })
    }

    /// Enumerate candidate run directory names under this log root without
    /// opening individual manifests (refusing symlinks, non-UTF-8 directory
    /// names, and post-open root swaps). Callers that quarantine broken runs
    /// individually load each run's manifest, metadata, and stream afterward.
    pub fn list_run_dirs(&self) -> Result<Vec<String>, StoreError> {
        self.verify_root()?;
        let mut ids = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            let ft = entry.file_type()?;
            if ft.is_symlink() {
                return Err(StoreError::SymlinkRefused(path));
            }
            if !ft.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                return Err(StoreError::Damaged {
                    journal: path,
                    damage: Damage::NonUtf8RunDir,
                });
            };
            if name.starts_with(STAGING_PREFIX) {
                continue;
            }
            ids.push(name);
        }
        self.verify_root()?;
        ids.sort();
        Ok(ids)
    }

    /// Return the normalized root directory holding per-run subdirectories.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Persist a new run with its immutable `manifest` verbatim plus optional
    /// sidecar listing `metadata` in `run_meta.json`, never mutating
    /// `manifest.json`.
    pub fn create_run_with_metadata(
        &self,
        run_id: &str,
        manifest: &Value,
        metadata: &RunMetadata,
    ) -> Result<(), StoreError> {
        self.create_run_inner(run_id, manifest, Some(metadata))
    }

    fn open_read_run_checked(
        &self,
        run_id: &str,
    ) -> Result<(PathBuf, File, lock_io::RunLock), StoreError> {
        let (run_dir, run_dir_fd) = self.open_run_dir(run_id)?;
        let lock = open_lock_at(&run_dir_fd, &run_dir, false)?;
        let _ = open_manifest_at(&run_dir_fd, &run_dir)?;
        reject_symlink_child(&run_dir_fd, &run_dir, RUN_META_FILE)?;
        Ok((run_dir, run_dir_fd, lock))
    }

    fn read_optional_sidecar(
        &self,
        run_id: &str,
        file_name: &str,
        check_events: bool,
    ) -> Result<Option<(PathBuf, Vec<u8>)>, StoreError> {
        let (run_dir, run_dir_fd) = self.open_run_dir(run_id)?;
        let _lock = open_lock_at(&run_dir_fd, &run_dir, false)?;
        let _ = open_manifest_at(&run_dir_fd, &run_dir)?;
        if check_events {
            reject_symlink_child(&run_dir_fd, &run_dir, EVENTS_FILE)?;
        }
        let path = run_dir.join(file_name);
        let file = match open_regular_at(&run_dir_fd, file_name, &path, posix::O_RDONLY) {
            Ok(file) => file,
            Err(StoreError::Io(err)) if err.kind() == io::ErrorKind::NotFound => {
                self.verify_root()?;
                return Ok(None);
            }
            Err(err) => return Err(err),
        };
        let raw = read_file_bytes(file)?;
        self.verify_root()?;
        Ok(Some((path, raw)))
    }

    fn create_run_dir_checked(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        claim_lease: Option<&str>,
    ) -> Result<(), StoreError> {
        self.verify_root()?;
        import::recordable(run_id)?;
        validate_run_id_segment(run_id)?;
        validate_manifest(run_id, manifest)?;
        validate_append_batch(run_id, manifest, &[], (0, ZERO_HASH), envelopes)?;
        create_run_dir_atomic(&self.root, run_id, manifest, None, claim_lease, envelopes)?;
        self.verify_root()
    }

    fn create_run_inner(
        &self,
        run_id: &str,
        manifest: &Value,
        metadata: Option<&RunMetadata>,
    ) -> Result<(), StoreError> {
        self.verify_root()?;
        import::recordable(run_id)?;
        validate_run_id_segment(run_id)?;
        validate_manifest(run_id, manifest)?;
        create_run_dir_atomic(&self.root, run_id, manifest, metadata, None, &[])?;
        self.verify_root()
    }

    fn verify_root(&self) -> Result<(), StoreError> {
        let anchored = self.root_dir.metadata()?;
        let Some(current) = reject_symlink_path(&self.root)? else {
            return Err(StoreError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                "event log root directory disappeared",
            )));
        };
        if (current.is_dir(), current.dev(), current.ino())
            != (true, anchored.dev(), anchored.ino())
        {
            return Err(StoreError::SymlinkRefused(self.root.clone()));
        }
        Ok(())
    }

    fn open_run_dir(&self, run_id: &str) -> Result<(PathBuf, File), StoreError> {
        self.verify_root()?;
        validate_run_id_segment(run_id)?;
        let dir = self.root.join(run_id);
        let run_dir_fd = open_dir_at(&self.root_dir, run_id, &dir)?
            .ok_or_else(|| StoreError::RunNotFound(run_id.to_string()))?;
        self.verify_root()?;
        Ok((dir, run_dir_fd))
    }

    fn verify_anchored_file(
        &self,
        run_id: &str,
        run_dir: &Path,
        run_dir_fd: &File,
        file_path: &Path,
        file: &File,
    ) -> Result<(), StoreError> {
        self.verify_root()?;
        let anchored_run = run_dir_fd.metadata()?;
        let cur_run = open_dir_at(&self.root_dir, run_id, run_dir)?
            .map(|dir| dir.metadata())
            .transpose()?;
        let cur_file = open_regular_at(run_dir_fd, EVENTS_FILE, file_path, posix::O_RDONLY)
            .ok()
            .and_then(|found| found.metadata().ok());
        let opened = file.metadata()?;
        let ok = same_dir(&cur_run, &anchored_run)
            && cur_file.as_ref().is_some_and(|m| {
                (m.is_file(), m.dev(), m.ino()) == (true, opened.dev(), opened.ino())
            });
        if !ok {
            return Err(StoreError::SymlinkRefused(file_path.to_path_buf()));
        }
        Ok(())
    }

    pub(super) fn append_envelopes_with(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
        before_write: impl FnOnce(),
    ) -> Result<(), StoreError> {
        self.append_envelopes_with_tip(
            run_id,
            expected_head,
            envelopes,
            before_write,
            write_tip_atomic,
        )
    }

    pub(super) fn append_envelopes_with_tip(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
        before_write: impl FnOnce(),
        write_tip: impl FnOnce(&Path, &TipState) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let (run_dir, run_dir_fd) = self.open_run_dir(run_id)?;
        let _lock = open_lock_at(&run_dir_fd, &run_dir, true)?;
        let manifest = read_manifest_at(&run_dir_fd, &run_dir, run_id)?;
        let (mut tip, rebuilt_marked) = load_or_rebuild_tip(&run_dir_fd, &run_dir, run_id)?;
        let head_seq = tip.head_seq;
        let head_hash = tip.head_hash.clone();
        let mut ctx = (
            &tip,
            &run_dir_fd,
            run_dir.as_path(),
            rebuilt_marked.as_ref(),
        );
        validate_append_batch_bounded(
            &mut ctx,
            run_id,
            &manifest,
            (head_seq, head_hash.as_str()),
            expected_head,
            envelopes,
            BoundedAppendChecks {
                existing_terminal: |c, _| Ok(c.0.terminal_status()),
                first_started: |c, _| Ok(c.0.first_started()),
                marked_members: |c, id, attempts| {
                    lookup_marked_for_append(c.1, c.2, id, c.3, attempts)
                },
                existing_events: |c, id| read_verified_events_at(c.1, c.2, id),
            },
        )?;
        if !envelopes.is_empty() {
            self.write_and_cache_append_batch(
                (run_id, &run_dir, &run_dir_fd, head_seq),
                envelopes,
                before_write,
                write_tip,
                (&mut tip, rebuilt_marked),
            )?;
        } else if let Some(marked) = rebuilt_marked {
            persist_marked_members(&run_dir_fd, &run_dir, &marked, MarkedBasis::Complete)?;
            write_tip(&run_dir, &tip)?;
        }
        self.verify_root()
    }

    fn write_and_cache_append_batch(
        &self,
        (run_id, run_dir, run_dir_fd, head_seq): (&str, &Path, &File, u64),
        envelopes: &[EventEnvelope],
        before_write: impl FnOnce(),
        write_tip: impl FnOnce(&Path, &TipState) -> Result<(), StoreError>,
        (tip, rebuilt_marked): (&mut TipState, Option<MarkedMap>),
    ) -> Result<(), StoreError> {
        let ndjson = format_canonical_ndjson(envelopes)?;
        let events_path = run_dir.join(EVENTS_FILE);
        self.verify_root()?;
        let mut file = open_regular_at(
            run_dir_fd,
            EVENTS_FILE,
            &events_path,
            posix::O_WRONLY | posix::O_APPEND,
        )?;
        before_write();
        self.verify_anchored_file(run_id, run_dir, run_dir_fd, &events_path, &file)?;
        append_bytes_atomic_with(&mut file, |f| {
            f.write_all(ndjson.as_bytes())?;
            f.sync_data()
        })?;
        let surveyed = rebuilt_marked.is_some()
            || head_seq == 0
            || (head_seq == 1 && matches!(tip.first_started(), FirstStarted::Found(_)));
        tip.advance(envelopes, ndjson.as_bytes());
        let mut to_persist = rebuilt_marked.unwrap_or_default();
        merge_marked(&mut to_persist, collect_marked(envelopes));
        let mut rebuild_all = || {
            let all = read_verified_events_at(run_dir_fd, run_dir, run_id)?;
            Ok(collect_marked(&all))
        };
        let basis = MarkedBasis::Batch {
            surveyed,
            rebuild_all: &mut rebuild_all,
        };
        let cache_res = persist_marked_members(run_dir_fd, run_dir, &to_persist, basis)
            .and_then(|()| write_tip(run_dir, tip));
        if let Err(err) = cache_res {
            return Err(StoreError::ProjectionLag {
                run_id: run_id.to_string(),
                source: Box::new(err),
            });
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn read_run_events_with(
        &self,
        run_id: &str,
        after_manifest_shared: impl FnOnce(),
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        let (run_dir, run_dir_fd) = self.open_run_dir(run_id)?;
        let _lock = open_lock_at_with(&run_dir_fd, &run_dir, false, after_manifest_shared)?;
        let _ = open_manifest_at(&run_dir_fd, &run_dir)?;
        reject_symlink_child(&run_dir_fd, &run_dir, RUN_META_FILE)?;
        let events = read_verified_events_at(&run_dir_fd, &run_dir, run_id)?;
        self.verify_root()?;
        Ok(events)
    }
}

fn same_dir(candidate: &Option<Metadata>, anchored: &Metadata) -> bool {
    candidate.as_ref().is_some_and(|meta| {
        (meta.is_dir(), meta.dev(), meta.ino()) == (true, anchored.dev(), anchored.ino())
    })
}

fn malformed_json_error(path: &Path, err: &serde_json::Error) -> StoreError {
    StoreError::Damaged {
        journal: path.to_path_buf(),
        damage: Damage::MalformedJson {
            detail: err.to_string(),
        },
    }
}

fn validate_run_id_segment(run_id: &str) -> Result<(), StoreError> {
    if run_id.is_empty()
        || run_id == "."
        || run_id == ".."
        || run_id == CREATE_LOCK_FILE
        || run_id.starts_with(STAGING_PREFIX)
        || run_id.contains(['/', '\\', '\0'])
    {
        return Err(StoreError::UnsafeRunId(import::escaped(run_id)));
    }
    Ok(())
}

fn load_or_rebuild_tip(
    run_dir_fd: &File,
    run_dir: &Path,
    run_id: &str,
) -> Result<(TipState, Option<MarkedMap>), StoreError> {
    if let Some(tip) = load_verified_tip(run_dir_fd, run_dir, run_id)? {
        return Ok((tip, None));
    }
    let (existing, raw) = read_verified_events_with_raw_at(run_dir_fd, run_dir, run_id, None)?;
    Ok((
        TipState::from_stream(&existing, &raw),
        Some(collect_marked(&existing)),
    ))
}

fn lookup_marked_for_append(
    run_dir_fd: &File,
    run_dir: &Path,
    run_id: &str,
    rebuilt: Option<&MarkedMap>,
    attempts: &BTreeSet<&str>,
) -> Result<MarkedMap, StoreError> {
    if let Some(rebuilt) = rebuilt {
        return Ok(filter_marked(rebuilt, attempts));
    }
    if let Some(found) = read_marked_for(run_dir_fd, run_dir, attempts)? {
        return Ok(found);
    }
    let events = read_verified_events_at(run_dir_fd, run_dir, run_id)?;
    Ok(filter_marked(&collect_marked(&events), attempts))
}

fn write_new_synced_file(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if !bytes.is_empty() {
        file.write_all(bytes)?;
    }
    file.sync_data()?;
    Ok(())
}

fn write_json_synced_file<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec(value)?;
    write_new_synced_file(path, &bytes)
}

fn populate_initial_events(staging: &Path, envelopes: &[EventEnvelope]) -> Result<(), StoreError> {
    let ndjson = if envelopes.is_empty() {
        String::new()
    } else {
        format_canonical_ndjson(envelopes)?
    };
    write_new_synced_file(&staging.join(EVENTS_FILE), ndjson.as_bytes())?;
    let tip = TipState::from_stream(envelopes, ndjson.as_bytes());
    let initial_marked = collect_marked(envelopes);
    if !initial_marked.is_empty() {
        let staging_fd = File::open(staging)?;
        persist_marked_members(&staging_fd, staging, &initial_marked, MarkedBasis::Complete)?;
    }
    write_json_synced_file(&staging.join(TIP_FILE), &tip)
}

fn populate_run_dir(
    staging: &Path,
    manifest: &Value,
    metadata: Option<&RunMetadata>,
    claim_lease: Option<&str>,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    populate_initial_events(staging, envelopes)?;
    write_json_synced_file(&staging.join(MANIFEST_FILE), manifest)?;
    write_new_synced_file(&staging.join(LOCK_FILE), &[])?;
    if let Some(meta) = metadata {
        write_json_synced_file(&staging.join(RUN_META_FILE), meta)?;
    }
    if let Some(lease) = claim_lease {
        write_new_synced_file(&staging.join(CLAIM_LEASE_FILE), lease.as_bytes())?;
    }
    sync_dir(staging)?;
    Ok(())
}

fn create_run_dir_atomic(
    root: &Path,
    run_id: &str,
    manifest: &Value,
    metadata: Option<&RunMetadata>,
    claim_lease: Option<&str>,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    create_run_dir_atomic_with(
        root,
        run_id,
        |staging| populate_run_dir(staging, manifest, metadata, claim_lease, envelopes),
        sync_dir,
    )
}

pub(super) fn create_run_dir_atomic_with(
    root: &Path,
    run_id: &str,
    populate: impl FnOnce(&Path) -> Result<(), StoreError>,
    sync_root: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), StoreError> {
    let _create_lock = open_create_lock(&root.join(CREATE_LOCK_FILE))?;
    let run_dir = root.join(run_id);
    if reject_symlink(&run_dir)?.is_some() {
        return Err(StoreError::RunExists(run_id.to_string()));
    }
    let staging = root.join(format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4()));
    fs::create_dir(&staging)?;
    let published = populate(&staging).and_then(|()| {
        crate::commit_guard::check_current_thread()?;
        fs::rename(&staging, &run_dir)?;
        Ok(())
    });
    if let Err(err) = published {
        let _ = fs::remove_dir_all(&staging);
        return Err(err);
    }
    if let Err(err) = sync_root(root) {
        let _ = fs::remove_dir_all(&run_dir);
        return Err(StoreError::Io(err));
    }
    Ok(())
}

pub(super) fn append_bytes_atomic_with(
    file: &mut File,
    write_and_sync: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), StoreError> {
    let original_len = file.metadata()?.len();
    if let Err(err) = write_and_sync(file) {
        let _ = file.set_len(original_len);
        let _ = file.sync_data();
        return Err(StoreError::Io(err));
    }
    Ok(())
}

fn read_file_bytes(mut file: File) -> Result<Vec<u8>, StoreError> {
    let mut out = Vec::new();
    file.read_to_end(&mut out)?;
    Ok(out)
}

fn read_manifest_at(run_dir_fd: &File, run_dir: &Path, run_id: &str) -> Result<Value, StoreError> {
    let path = run_dir.join(MANIFEST_FILE);
    let raw = read_file_bytes(open_manifest_at(run_dir_fd, run_dir)?)?;
    let manifest: Value =
        serde_json::from_slice(&raw).map_err(|err| malformed_json_error(&path, &err))?;
    validate_manifest(run_id, &manifest)?;
    Ok(manifest)
}

fn parse_ndjson_line(
    events_path: &Path,
    run_id: &str,
    line_no: i64,
    line: &str,
) -> Result<EventEnvelope, StoreError> {
    match damage::envelope(run_id, line_no, line) {
        Ok(envelope) if envelope.seq < 1 => Err(StoreError::RowBeforeChain {
            run_id: run_id.to_string(),
            seq: 0,
        }),
        Ok(envelope) => Ok(envelope),
        Err(StoreError::Json(err)) => {
            if let Some(seq) = serde_json::from_str::<Value>(line)
                .ok()
                .and_then(|value| value.get("seq").and_then(Value::as_i64))
                .filter(|seq| *seq < 1)
            {
                return Err(StoreError::RowBeforeChain {
                    run_id: run_id.to_string(),
                    seq,
                });
            }
            Err(malformed_json_error(events_path, &err))
        }
        Err(err) => Err(damage::classified(events_path, err)),
    }
}

// A crash can leave complete records followed by one incomplete JSON value.
// Verify and project the complete records, retaining strict reads everywhere
// else and never rewriting the damaged stream.
fn discard_abandoned_tail(raw: &mut Vec<u8>, target: u64, persisted_len: u64) {
    let last_delimiter = raw.iter().rposition(|&b| b == b'\n');
    let boundary = last_delimiter.map_or(0, |idx| idx + 1);
    let tail = &raw[boundary..];
    if persisted_len > boundary as u64
        || !tail.starts_with(b"{")
        || !serde_json::from_slice::<serde::de::IgnoredAny>(tail).is_err_and(|e| e.is_eof())
    {
        return;
    }
    if std::str::from_utf8(tail).is_err_and(|error| error.error_len().is_some()) {
        return;
    }
    let complete = raw[..boundary].iter().filter(|&&b| b == b'\n').count() as u64;
    if complete < target {
        raw.truncate(boundary);
    }
}

fn read_verified_events_with_raw_at(
    run_dir_fd: &File,
    run_dir: &Path,
    run_id: &str,
    abandoned_target: Option<u64>,
) -> Result<(Vec<EventEnvelope>, Vec<u8>), StoreError> {
    #[cfg(test)]
    FULL_FS_LOADS.with(|n| n.set(n.get() + 1));
    let path = run_dir.join(EVENTS_FILE);
    let mut raw = read_file_bytes(open_regular_at(
        run_dir_fd,
        EVENTS_FILE,
        &path,
        posix::O_RDONLY,
    )?)?;
    if let Some(target) = abandoned_target {
        let persisted_len = read_tip(run_dir_fd, run_dir)?.map_or(0, |tip| tip.events_len);
        discard_abandoned_tail(&mut raw, target, persisted_len);
    }
    if raw.is_empty() {
        return Ok((Vec::new(), raw));
    }
    let content = String::from_utf8(raw.clone()).map_err(|err| StoreError::Damaged {
        journal: path.clone(),
        damage: Damage::MalformedJson {
            detail: err.to_string(),
        },
    })?;
    let Some(body) = content.strip_suffix('\n') else {
        let line_no = content.lines().count().max(1) as i64;
        return Err(StoreError::Damaged {
            journal: path,
            damage: Damage::Envelope {
                run_id: run_id.to_string(),
                seq: line_no,
            },
        });
    };
    let mut events = Vec::new();
    for (idx, line) in body.split('\n').enumerate() {
        events.push(parse_ndjson_line(&path, run_id, (idx + 1) as i64, line)?);
    }
    verify_chain_checked(run_id, (0, ZERO_HASH), &events)?;
    Ok((events, raw))
}

fn read_verified_events_at(
    run_dir_fd: &File,
    run_dir: &Path,
    run_id: &str,
) -> Result<Vec<EventEnvelope>, StoreError> {
    read_verified_events_with_raw_at(run_dir_fd, run_dir, run_id, None).map(|(events, _)| events)
}

impl EventLog for FsEventLog {
    fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
        self.create_run_inner(run_id, manifest, None)
    }

    fn create_run_with_events(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.create_run_dir_checked(run_id, manifest, envelopes, None)
    }

    fn create_run_with_events_fenced(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        lease: ClaimLease<'_>,
    ) -> Result<(), StoreError> {
        let token = lease_text(lease.worker, lease.generation);
        self.create_run_dir_checked(run_id, manifest, envelopes, Some(&token))
    }

    fn append_envelopes(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.append_envelopes_with(run_id, expected_head, envelopes, || {})
    }

    fn import_run_stream(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.verify_root()?;
        validate_import_stream(run_id, manifest, envelopes)?;
        validate_run_id_segment(run_id)?;
        create_run_dir_atomic(&self.root, run_id, manifest, None, None, envelopes)?;
        self.verify_root()
    }

    fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        let (run_dir, run_dir_fd, _lock) = self.open_read_run_checked(run_id)?;
        let head = match load_verified_tip(&run_dir_fd, &run_dir, run_id)? {
            Some(tip) => (tip.head_seq, tip.head_hash),
            None => {
                let events = read_verified_events_at(&run_dir_fd, &run_dir, run_id)?;
                events.last().map_or((0, ZERO_HASH.to_string()), |last| {
                    (last.seq, last.event_hash.clone())
                })
            }
        };
        self.verify_root()?;
        Ok(head)
    }

    fn read_pending_cooldown_stream(
        &self,
        run_id: &str,
        abandoned_target: Option<u64>,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        let Some(target) = abandoned_target else {
            return self.read_stream(run_id, 1);
        };
        let (run_dir, run_dir_fd, _lock) = self.open_read_run_checked(run_id)?;
        let (events, _) =
            read_verified_events_with_raw_at(&run_dir_fd, &run_dir, run_id, Some(target))?;
        self.verify_root()?;
        Ok(events)
    }

    fn read_stream(&self, run_id: &str, from_seq: u64) -> Result<Vec<EventEnvelope>, StoreError> {
        let (run_dir, run_dir_fd, _lock) = self.open_read_run_checked(run_id)?;
        // Empty-suffix incremental poll (`from_seq > tip.head_seq`, used by
        // `Journal::load_after` at a verified head) verifies the tail record
        // (and any post-terminal terminal record) in O(1) without rescanning
        // already-verified prefix bytes, matching SQLite and PostgreSQL
        // `WHERE seq >= from_seq` index seeks. Full prefix tamper detection is
        // performed by `read_stream(run_id, 1)` / `Journal::load_verified`.
        if let Some(tip) = load_verified_tip(&run_dir_fd, &run_dir, run_id)? {
            if from_seq > tip.head_seq {
                self.verify_root()?;
                return Ok(Vec::new());
            }
        }
        let events = read_verified_events_at(&run_dir_fd, &run_dir, run_id)?;
        self.verify_root()?;
        Ok(events
            .into_iter()
            .filter(|event| event.seq >= from_seq)
            .collect())
    }

    fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
        let (run_dir, run_dir_fd) = self.open_run_dir(run_id)?;
        let _lock = open_lock_at(&run_dir_fd, &run_dir, false)?;
        reject_symlink_child(&run_dir_fd, &run_dir, EVENTS_FILE)?;
        reject_symlink_child(&run_dir_fd, &run_dir, RUN_META_FILE)?;
        let manifest = read_manifest_at(&run_dir_fd, &run_dir, run_id)?;
        self.verify_root()?;
        Ok(manifest)
    }

    fn run_metadata(&self, run_id: &str) -> Result<Option<RunMetadata>, StoreError> {
        let Some((meta_path, raw)) = self.read_optional_sidecar(run_id, RUN_META_FILE, true)?
        else {
            return Ok(None);
        };
        serde_json::from_slice(&raw)
            .map(Some)
            .map_err(|err| malformed_json_error(&meta_path, &err))
    }

    fn run_claim_lease(&self, run_id: &str) -> Result<Option<String>, StoreError> {
        let Some((_, raw)) = self.read_optional_sidecar(run_id, CLAIM_LEASE_FILE, false)? else {
            return Ok(None);
        };
        String::from_utf8(raw).map(Some).map_err(|err| {
            StoreError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("claim_lease is not valid UTF-8: {err}"),
            ))
        })
    }

    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        let ids = self.list_run_dirs()?;
        for name in &ids {
            let path = self.root.join(name);
            let run_dir_fd =
                posix::open_at(&self.root_dir, name, posix::O_RDONLY | posix::O_DIRECTORY)
                    .map_err(|err| posix::map_err(err, &path))?;
            let _ = open_manifest_at(&run_dir_fd, &path)?;
            reject_symlink_child(&run_dir_fd, &path, EVENTS_FILE)?;
            reject_symlink_child(&run_dir_fd, &path, RUN_META_FILE)?;
        }
        self.verify_root()?;
        Ok(ids)
    }
}
