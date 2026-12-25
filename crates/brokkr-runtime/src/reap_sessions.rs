//! Reaping host-wide kept harness sessions: DSH engine homes under
//! `<HOME>/.local/state/brokkr/dsh-homes/engine-home-*` and Antigravity CLI
//! conversations under `<HOME>/.local/state/brokkr/agy-conversations/<uuid>`
//! (issue #1323, decision 0180).
//!
//! Lifetime belongs to the journal: an entry referenced by any non-terminal
//! run stays; an entry referenced only by terminal runs (and not locked by an
//! active Antigravity turn) is eligible for removal; an entry named by no
//! known journal is listed as an orphan and removed only when `--orphans` is
//! given. Every completed removal writes a sealed tombstone so local
//! transcript surfaces report a typed `reaped` notice rather than
//! `unavailable`.

use std::fmt;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use brokkr_core::fold::FoldError;
use brokkr_hands::tree::{self, Counted, TreeError};
use brokkr_store::StoreError;
use rustix::fs::{
    flock, fstat, openat, statat, AtFlags, Dir, FileType, FlockOperation, Mode, OFlags, CWD,
};
use rustix::io::Errno;
use serde::Serialize;
use thiserror::Error;

mod journals;
mod tombstone;

pub use journals::JournalSource;
pub use tombstone::{
    read_tombstone, tombstone_for_reference, KeptKind, ReapedRecord, AGY_CONVERSATIONS_DIR,
    DSH_ENTRY_PREFIX, DSH_HOMES_DIR, REAPED_SESSIONS_DIR, REAPED_SESSION_FORMAT,
};

use journals::{scan_journals, JournalIndex, KeptRoots};

/// The exclusive advisory lock file an active Antigravity CLI turn holds
/// inside `<agy-conversations>/<uuid>/` (`adapters/agy/restore.rs`).
const AGY_LOCK_FILE: &str = ".rejoin.lock";

/// Options driving one kept-session reap pass (decision 0071 ruling 10).
#[derive(Debug, Clone, Copy)]
pub struct ReapOptions<'a> {
    pub home: &'a Path,
    pub journals: &'a [JournalSource],
    pub dry_run: bool,
    pub include_orphans: bool,
    pub now: &'a str,
}

/// Why a kept-session reap refused before removing any entry.
#[derive(Debug, Error)]
pub enum ReapError {
    #[error("known journal does not exist: {}", .0.display())]
    MissingJournal(PathBuf),
    #[error("inspecting known journal {}: {source}", path.display())]
    JournalStat {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("reading known journal {}: {source}", path.display())]
    Journal {
        path: PathBuf,
        #[source]
        source: StoreError,
    },
    #[error("loading run '{run_id}' from {}: {source}", path.display())]
    RunLoad {
        path: PathBuf,
        run_id: String,
        #[source]
        source: StoreError,
    },
    #[error("folding run '{run_id}' from {}: {source}", path.display())]
    RunFold {
        path: PathBuf,
        run_id: String,
        #[source]
        source: FoldError,
    },
    #[error("kept session root is not a real directory (symlink or non-directory): {}", .0.display())]
    UnsafeRoot(PathBuf),
    #[error("opening kept session root {}: {source}", path.display())]
    RootIo {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Why an eligible entry was removed (or would be removed in dry-run).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "runs", rename_all = "kebab-case")]
pub enum RemovalReason {
    TerminalRuns(Vec<String>),
    Orphan,
}

impl fmt::Display for RemovalReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RemovalReason::TerminalRuns(runs) => {
                write!(f, "referenced only by ended run(s): {}", runs.join(", "))
            }
            RemovalReason::Orphan => f.write_str("no known journal names this session (--orphans)"),
        }
    }
}

/// Why an entry was kept untouched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "runs", rename_all = "kebab-case")]
pub enum KeptReason {
    LiveRuns(Vec<String>),
    Orphan,
    LockHeld,
    UnexpectedEntry,
}

impl fmt::Display for KeptReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeptReason::LiveRuns(runs) => {
                write!(f, "referenced by live run(s): {}", runs.join(", "))
            }
            KeptReason::Orphan => {
                f.write_str("no known journal names this session; pass --orphans to remove")
            }
            KeptReason::LockHeld => f.write_str("another turn holds the conversation lock"),
            KeptReason::UnexpectedEntry => {
                f.write_str("not an engine-owned kept session directory")
            }
        }
    }
}

/// One entry removed (or scheduled for removal in dry-run).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReapedEntry {
    pub kind: KeptKind,
    pub entry: String,
    pub path: PathBuf,
    pub bytes: Option<u64>,
    pub lower_bound: bool,
    pub reason: RemovalReason,
}

/// One entry left untouched, with its typed reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeptEntry {
    pub kind: KeptKind,
    pub entry: String,
    pub path: PathBuf,
    pub reason: KeptReason,
}

/// One entry whose measurement, removal, lock check or tombstone write failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FailedEntry {
    pub kind: KeptKind,
    pub entry: String,
    pub path: PathBuf,
    pub cause: String,
}

/// Complete structured report of one kept-session reap pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReapReport {
    pub dry_run: bool,
    pub journals_scanned: usize,
    pub removed: Vec<ReapedEntry>,
    pub kept: Vec<KeptEntry>,
    pub failed: Vec<FailedEntry>,
}

impl ReapReport {
    /// Total bytes freed (or projected to be freed in dry-run).
    pub fn freed_bytes(&self) -> u64 {
        self.removed.iter().filter_map(|item| item.bytes).sum()
    }

    /// Format the operator-facing report, sanitizing every path and message
    /// through `safe`.
    pub fn lines_with(&self, safe: fn(&str) -> String) -> String {
        let mut out = String::new();
        let (verb, gone, total_verb) = if self.dry_run {
            ("would remove", "it is already gone", "would free")
        } else {
            ("removed", "it was already gone", "freed")
        };
        for item in &self.removed {
            let path = safe(&item.path.display().to_string());
            let reason = safe(&item.reason.to_string());
            let outcome = match (item.bytes, item.lower_bound) {
                (Some(bytes), true) => format!("at least {bytes} bytes"),
                (Some(bytes), false) => format!("{bytes} bytes"),
                (None, _) => gone.to_string(),
            };
            out.push_str(&format!(
                "reap-sessions: {verb} {path}: {outcome} ({reason})\n"
            ));
        }
        for item in &self.kept {
            let path = safe(&item.path.display().to_string());
            let reason = safe(&item.reason.to_string());
            out.push_str(&format!("reap-sessions: kept {path}: {reason}\n"));
        }
        for item in &self.failed {
            let path = safe(&item.path.display().to_string());
            let cause = safe(&item.cause);
            out.push_str(&format!("reap-sessions: failed {path}: {cause}\n"));
        }
        let least = if self.removed.iter().any(|item| item.lower_bound) {
            "at least "
        } else {
            ""
        };
        out.push_str(&format!(
            "reap-sessions: {total_verb} {least}{} bytes (scanned {} journal(s))\n",
            self.freed_bytes(),
            self.journals_scanned
        ));
        out
    }
}

/// Run one kept-session reap pass (or dry run) over `dsh-homes` and
/// `agy-conversations` under `options.home`.
pub fn reap(options: &ReapOptions<'_>) -> Result<ReapReport, ReapError> {
    reap_with(
        options,
        tree::count_tree,
        tree::remove_tree,
        tombstone::write_tombstone,
    )
}

/// Testable closure seam for [`reap`] (decision 0071 ruling 2).
fn reap_with(
    options: &ReapOptions<'_>,
    count: impl Fn(&Path) -> Result<Option<Counted>, TreeError>,
    remove: impl Fn(&Path) -> Result<Option<u64>, TreeError>,
    record_tombstone: impl Fn(&Path, KeptKind, &str, &str) -> io::Result<()>,
) -> Result<ReapReport, ReapError> {
    let roots = KeptRoots::under(options.home);
    let index = scan_journals(options.journals, &roots)?;
    let mut report = ReapReport {
        dry_run: options.dry_run,
        journals_scanned: index.scanned,
        removed: Vec::new(),
        kept: Vec::new(),
        failed: Vec::new(),
    };
    let ops = ReapOps {
        state_dir: &roots.state_dir,
        options,
        count: &count,
        remove: &remove,
        record_tombstone: &record_tombstone,
    };
    for kind in [KeptKind::DshSession, KeptKind::AgyConversation] {
        reap_root(kind, roots.root_for(kind), &index, &ops, &mut report)?;
    }
    Ok(report)
}

struct ReapOps<'a, C, R, T> {
    state_dir: &'a Path,
    options: &'a ReapOptions<'a>,
    count: &'a C,
    remove: &'a R,
    record_tombstone: &'a T,
}

fn root_io(path: &Path) -> impl FnOnce(Errno) -> ReapError + '_ {
    move |errno| ReapError::RootIo {
        path: path.to_path_buf(),
        source: io::Error::from_raw_os_error(errno.raw_os_error()),
    }
}

fn open_root(path: &Path) -> Result<Option<OwnedFd>, ReapError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match openat(CWD, path, flags, Mode::empty()) {
        Ok(fd) => Ok(Some(fd)),
        Err(Errno::NOENT) => Ok(None),
        Err(Errno::LOOP | Errno::NOTDIR) => Err(ReapError::UnsafeRoot(path.to_path_buf())),
        Err(errno) => Err(root_io(path)(errno)),
    }
}

fn read_dir_names(root_fd: &OwnedFd) -> Result<Vec<String>, Errno> {
    let mut names = Vec::new();
    for item in Dir::read_from(root_fd)? {
        let entry = item?;
        let name = entry.file_name().to_string_lossy();
        if name == "." || name == ".." {
            continue;
        }
        names.push(name.into_owned());
    }
    names.sort();
    Ok(names)
}

fn list_entry_names(root_fd: &OwnedFd, root_path: &Path) -> Result<Vec<String>, ReapError> {
    read_dir_names(root_fd).map_err(root_io(root_path))
}

fn reap_root<C, R, T>(
    kind: KeptKind,
    root_path: &Path,
    index: &JournalIndex,
    ops: &ReapOps<'_, C, R, T>,
    report: &mut ReapReport,
) -> Result<(), ReapError>
where
    C: Fn(&Path) -> Result<Option<Counted>, TreeError>,
    R: Fn(&Path) -> Result<Option<u64>, TreeError>,
    T: Fn(&Path, KeptKind, &str, &str) -> io::Result<()>,
{
    let Some(root_fd) = open_root(root_path)? else {
        return Ok(());
    };
    let names = list_entry_names(&root_fd, root_path)?;
    for name in names {
        let path = root_path.join(&name);
        if !is_expected_dir(root_fd.as_fd(), kind, &name) {
            report.kept.push(KeptEntry {
                kind,
                entry: name,
                path,
                reason: KeptReason::UnexpectedEntry,
            });
            continue;
        }
        let reason = match classify_entry(kind, &name, index, ops.options.include_orphans) {
            Ok(reason) => reason,
            Err(kept_reason) => {
                report.kept.push(KeptEntry {
                    kind,
                    entry: name,
                    path,
                    reason: kept_reason,
                });
                continue;
            }
        };
        act_on_entry(root_fd.as_fd(), kind, name, path, reason, ops, report);
    }
    Ok(())
}

fn is_expected_dir(root_fd: BorrowedFd<'_>, kind: KeptKind, name: &str) -> bool {
    kind.is_valid_entry(name)
        && statat(root_fd, name, AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode) == FileType::Directory)
}

fn classify_entry(
    kind: KeptKind,
    name: &str,
    index: &JournalIndex,
    include_orphans: bool,
) -> Result<RemovalReason, KeptReason> {
    if let Some(ownership) = index.owners.get(&(kind, name.to_string())) {
        if !ownership.live_runs.is_empty() {
            return Err(KeptReason::LiveRuns(
                ownership.live_runs.iter().cloned().collect(),
            ));
        }
        return Ok(RemovalReason::TerminalRuns(
            ownership.terminal_runs.iter().cloned().collect(),
        ));
    }
    if include_orphans {
        Ok(RemovalReason::Orphan)
    } else {
        Err(KeptReason::Orphan)
    }
}

struct HeldLock(OwnedFd);

impl Drop for HeldLock {
    fn drop(&mut self) {
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

enum AgyLock {
    Free(Option<HeldLock>),
    Held,
    Failed(io::Error),
}

fn open_agy_lock(root_fd: BorrowedFd<'_>, entry: &str) -> io::Result<Option<OwnedFd>> {
    let to_io = |errno: Errno| io::Error::from_raw_os_error(errno.raw_os_error());
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let entry_fd = openat(root_fd, entry, dir_flags, Mode::empty()).map_err(to_io)?;
    let lock_flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let lock_fd = match openat(entry_fd.as_fd(), AGY_LOCK_FILE, lock_flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(errno) => return Err(to_io(errno)),
    };
    let stat = fstat(&lock_fd).map_err(to_io)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(io::Error::other(
            "conversation lock entry is not a regular file",
        ));
    }
    Ok(Some(lock_fd))
}

fn try_lock_agy(root_fd: BorrowedFd<'_>, entry: &str) -> AgyLock {
    let lock_fd = match open_agy_lock(root_fd, entry) {
        Ok(Some(fd)) => fd,
        Ok(None) => return AgyLock::Free(None),
        Err(err) => return AgyLock::Failed(err),
    };
    // `lock_fd` is an open regular file and `LOCK_EX | LOCK_NB` is non-blocking,
    // so contention is the reachable error; any error keeps the entry untouched
    // (removal-control: `locked_agy_conversation_is_kept`).
    match flock(&lock_fd, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => AgyLock::Free(Some(HeldLock(lock_fd))),
        Err(_) => AgyLock::Held,
    }
}

fn acquire_entry_lock(
    root_fd: BorrowedFd<'_>,
    kind: KeptKind,
    name: &str,
    path: &Path,
    report: &mut ReapReport,
) -> Option<Option<HeldLock>> {
    match kind {
        KeptKind::DshSession => Some(None),
        KeptKind::AgyConversation => match try_lock_agy(root_fd, name) {
            AgyLock::Free(lock) => Some(lock),
            AgyLock::Held => {
                report.kept.push(KeptEntry {
                    kind,
                    entry: name.to_string(),
                    path: path.to_path_buf(),
                    reason: KeptReason::LockHeld,
                });
                None
            }
            AgyLock::Failed(err) => {
                report.failed.push(FailedEntry {
                    kind,
                    entry: name.to_string(),
                    path: path.to_path_buf(),
                    cause: err.to_string(),
                });
                None
            }
        },
    }
}

fn act_on_entry<C, R, T>(
    root_fd: BorrowedFd<'_>,
    kind: KeptKind,
    name: String,
    path: PathBuf,
    reason: RemovalReason,
    ops: &ReapOps<'_, C, R, T>,
    report: &mut ReapReport,
) where
    C: Fn(&Path) -> Result<Option<Counted>, TreeError>,
    R: Fn(&Path) -> Result<Option<u64>, TreeError>,
    T: Fn(&Path, KeptKind, &str, &str) -> io::Result<()>,
{
    let Some(_held) = acquire_entry_lock(root_fd, kind, &name, &path, report) else {
        return;
    };
    if ops.options.dry_run {
        measure_entry(kind, name, path, reason, ops.count, report);
    } else {
        remove_entry(kind, name, path, reason, ops, report);
    }
}

fn measure_entry<C>(
    kind: KeptKind,
    name: String,
    path: PathBuf,
    reason: RemovalReason,
    count: &C,
    report: &mut ReapReport,
) where
    C: Fn(&Path) -> Result<Option<Counted>, TreeError>,
{
    match count(&path) {
        Ok(counted) => report.removed.push(ReapedEntry {
            kind,
            entry: name,
            path,
            bytes: counted.as_ref().map(|c| c.bytes),
            lower_bound: counted.is_some_and(|c| c.unreadable.is_some()),
            reason,
        }),
        Err(err) => report.failed.push(FailedEntry {
            kind,
            entry: name,
            path,
            cause: err.cause(),
        }),
    }
}

fn remove_entry<C, R, T>(
    kind: KeptKind,
    name: String,
    path: PathBuf,
    reason: RemovalReason,
    ops: &ReapOps<'_, C, R, T>,
    report: &mut ReapReport,
) where
    R: Fn(&Path) -> Result<Option<u64>, TreeError>,
    T: Fn(&Path, KeptKind, &str, &str) -> io::Result<()>,
{
    match (ops.remove)(&path) {
        Ok(bytes) => {
            if let Err(err) = (ops.record_tombstone)(ops.state_dir, kind, &name, ops.options.now) {
                report.failed.push(FailedEntry {
                    kind,
                    entry: name.clone(),
                    path: path.clone(),
                    cause: format!("could not record reaped-session tombstone: {err}"),
                });
            }
            report.removed.push(ReapedEntry {
                kind,
                entry: name,
                path,
                bytes,
                lower_bound: false,
                reason,
            });
        }
        Err(err) => report.failed.push(FailedEntry {
            kind,
            entry: name,
            path,
            cause: err.cause(),
        }),
    }
}

#[cfg(test)]
mod tests;
