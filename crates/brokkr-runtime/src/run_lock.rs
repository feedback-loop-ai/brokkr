//! The run's lock (decision 0108 ruling 1): an exclusive, non-blocking
//! `flock` on `<journal>.runs/<run-id>.lock`, taken before a driver's
//! first append and held until it stops driving. Liveness is the lock,
//! which the kernel lets go when its process dies: there is no lease, no
//! heartbeat and no clock read for it.
//!
//! The directory is this user's own and mode 0700, and the file is this
//! user's own regular file of one link opened through the shared lock
//! file home (decision 0095 ruling 8), never through a link and closed on
//! exec. The holder's facts are recorded beside the lock for the
//! operator's eyes only; a second driver reads them to name the holder,
//! and the lock alone decides whether the run is held.
//!
//! The lock is held from before the driver's first append until its
//! drive returns, so a run view still painting after
//! [`crate::Engine::drive`] returns does not hold the run. Lock files
//! are never removed: one stays per run for the journal's life, and an
//! entry refused before its first append may leave an empty one. A
//! file's presence says nothing; the lock does, so a file removed under a
//! live driver, or a journal reached through another name, is the one
//! place a second driver can share a run, and the existing head fences
//! (decision 0029), not this lock, are what remain.
//!
//! Linux and macOS exclude alike (decision 0063). A filesystem where
//! `flock` does not exclude, such as some network mounts, is outside this
//! guarantee, as decision 0095 already notes for the dispatcher's lock.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Component, Path, PathBuf};

use brokkr_store::ports::{DynJournal, PortLock, PortLockOutcome};
use brokkr_store::Store;
use rustix::fs::{fstat, ftruncate, mkdirat, openat, FileType, Mode, OFlags, CWD};
use rustix::io::{write, Errno};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::bundle::ENGINE_VERSION;
use crate::engine::EngineError;
use crate::lock_file;
use crate::lock_identity::LockIdentity;

/// The directory the run locks stand in, named after the journal.
pub(crate) const DIRECTORY: &str = ".runs";

/// What a run lock is named, after the run's own id.
const SUFFIX: &str = ".lock";

/// Why a process could not take a run's lock. Nothing was written to the
/// run's journal.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum RunLockError {
    /// The run id is not one plain file name, so its lock cannot be named
    /// inside the run lock directory.
    #[error("run '{0}' is not a safe file name, so it has no run lock")]
    UnsafeId(String),
    /// The run lock directory is a link, not a directory, another user's,
    /// or one others may enter.
    #[error(
        "run lock: the directory {} is not this user's own directory of mode 0700 (decision \
         0108)",
        .0.display()
    )]
    Directory(PathBuf),
    /// The lock file is a link, of more than one link, or not this user's
    /// alone.
    #[error(
        "run lock: the lock {} is not this user's own single file (decision 0108)",
        .0.display()
    )]
    File(PathBuf),
    /// Another driver holds the run. Its facts are what the lock file
    /// recorded, `None` when it has not recorded them yet.
    #[error("{}", named(run_id, holder))]
    Driven {
        run_id: String,
        holder: Option<Holder>,
    },
    /// The SQLite journal file has more than one hard link (`st_nlink > 1`),
    /// which gives each name its own WAL and can corrupt the database
    /// (decision 0156 ruling 7).
    #[error(
        "run lock: {}",
        brokkr_store::StoreError::HardLinkRefused {
            path: path.clone(),
            links: *links,
        }
    )]
    HardLinkRefused { path: PathBuf, links: u64 },
    /// The journal changed identity while taking the run lock (decision 0156
    /// ruling 7).
    #[error(
        "run lock: {}",
        brokkr_store::StoreError::JournalIdentityChanged(.0.clone())
    )]
    JournalIdentityChanged(PathBuf),
    /// The journal path could not be probed for hard links or canonical
    /// identity (for example, `EACCES`, `ENOTDIR`, or a symlink cycle); fail
    /// closed without falling back.
    #[error("run lock: cannot probe journal '{}': {reason}", path.display())]
    JournalProbe { path: PathBuf, reason: String },
}

/// The facts a driver records in its run lock, for the operator's eyes.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Holder {
    pub(crate) pid: u32,
    pub(crate) since: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) host: Option<String>,
    pub(crate) engine: String,
}

/// The words a held run is refused with: the run, the holder process, when
/// it took the lock and the engine that did, or that it recorded itself
/// not at all.
pub(crate) fn named(run_id: &str, holder: &Option<Holder>) -> String {
    match holder {
        Some(holder) => format!(
            "run '{run_id}' is driven by pid {} on this host since {} (engine {})",
            holder.pid, holder.since, holder.engine
        ),
        None => format!(
            "run '{run_id}' is driven by another process on this host, which has not recorded \
             its facts yet"
        ),
    }
}

/// A run's lock held either by a local `flock` descriptor (`sqlite:` / `fs:`)
/// or a remote backend session advisory lock (`postgres://`), released on drop
/// or process exit.
#[derive(Debug)]
pub(crate) enum RunLock {
    File { _held: lock_file::Held },
    Remote { _held: PortLock },
}

/// Take the run's lock as this process's driver: at once or not at all,
/// recording the holder's facts where it is taken.
pub(crate) fn take(store: &Store, run_id: &str) -> Result<RunLock, RunLockError> {
    take_at(
        store.path(),
        run_id,
        &Facts {
            host: store.host_fingerprint(),
            since: now(),
            engine: ENGINE_VERSION.to_string(),
        },
    )
}

/// Take a real per-run lock for `store`: canonical local `flock` for
/// `sqlite:<path>` and `fs:<dir>`, or a dedicated-connection PostgreSQL session
/// advisory lock via `CoordinationStore::try_lock_run` for remote backends.
pub(crate) fn take_for_store(
    store: &crate::engine::EngineStore,
    run_id: &str,
) -> Result<RunLock, EngineError> {
    if let Some(path) = store.local_path() {
        return Ok(take_at(
            path,
            run_id,
            &Facts {
                host: store.host_fingerprint(),
                since: now(),
                engine: ENGINE_VERSION.to_string(),
            },
        )?);
    }
    take_remote_lock(
        store.ports_journal().expect("non-local store is Ports"),
        run_id,
    )
}

/// Take a real per-run lock for a [`DynJournal`] (used by `conclude_in_journal`
/// and port-backed operator verbs): canonical `flock` when `local_path` is
/// `Some` (`fs:<dir>`), or backend advisory lock when `None` (`postgres://`).
pub(crate) fn take_for_journal(
    journal: &DynJournal,
    local_path: Option<&Path>,
    run_id: &str,
) -> Result<RunLock, EngineError> {
    if let Some(path) = local_path {
        return Ok(take_at(
            path,
            run_id,
            &Facts {
                host: None,
                since: now(),
                engine: ENGINE_VERSION.to_string(),
            },
        )?);
    }
    take_remote_lock(journal, run_id)
}

fn take_remote_lock(journal: &DynJournal, run_id: &str) -> Result<RunLock, EngineError> {
    if !safe(run_id) {
        return Err(RunLockError::UnsafeId(run_id.to_string()).into());
    }
    match journal.coordination().try_lock_run(run_id)? {
        PortLockOutcome::Acquired(lock) => Ok(RunLock::Remote { _held: lock }),
        PortLockOutcome::Contended => Err(RunLockError::Driven {
            run_id: run_id.to_string(),
            holder: None,
        }
        .into()),
        PortLockOutcome::LocalFilesystem => {
            Err(RunLockError::Directory(PathBuf::from("missing local store root")).into())
        }
    }
}

/// The run `run_id`'s lock taken by this process without recording a
/// holder: the broker's admission holds a quarantined run's lock across
/// the claim that releases its worktree, and `operator settle` holds it
/// while it writes, so no driver of that run starts beneath either. A
/// holder's facts stand as the last driver wrote them (decision 0108
/// ruling 3).
pub(crate) fn held_at(journal: &Path, run_id: &str) -> Result<RunLock, RunLockError> {
    held_at_with(journal, run_id, || {})
}

fn held_at_with(
    journal: &Path,
    run_id: &str,
    before_flock: impl FnOnce(),
) -> Result<RunLock, RunLockError> {
    let held = locked_at_with(journal, run_id, before_flock)?;
    Ok(RunLock::File { _held: held })
}

/// Take the local file run lock (`<canonical>.runs/<run_id>.lock`) as a
/// [`PortLockOutcome`] so a journal server (`brokkr serve`) contends on the
/// exact same `flock` a local driver or operator command takes.
pub(crate) fn try_lock_run_file(
    journal: &Path,
    run_id: &str,
) -> Result<PortLockOutcome, brokkr_store::StoreError> {
    try_lock_run_file_with(journal, run_id, || {})
}

pub(crate) fn try_lock_run_file_with(
    journal: &Path,
    run_id: &str,
    before_flock: impl FnOnce(),
) -> Result<PortLockOutcome, brokkr_store::StoreError> {
    match held_at_with(journal, run_id, before_flock) {
        Ok(lock) => Ok(PortLockOutcome::Acquired(PortLock::new(move || drop(lock)))),
        Err(RunLockError::Driven { .. }) => Ok(PortLockOutcome::Contended),
        Err(RunLockError::HardLinkRefused { path, links }) => {
            Err(brokkr_store::StoreError::HardLinkRefused { path, links })
        }
        Err(RunLockError::JournalIdentityChanged(path)) => {
            Err(brokkr_store::StoreError::JournalIdentityChanged(path))
        }
        Err(err) => Err(brokkr_store::StoreError::Io(std::io::Error::other(err))),
    }
}

/// What the lock records of its holder.
struct Facts {
    host: Option<String>,
    since: String,
    engine: String,
}

/// [`take`], over the journal's path and the facts to record.
fn take_at(journal: &Path, run_id: &str, facts: &Facts) -> Result<RunLock, RunLockError> {
    let held = locked_at(journal, run_id)?;
    record(&held, facts);
    Ok(RunLock::File { _held: held })
}

fn map_probe_error(journal: &Path, err: brokkr_store::StoreError) -> RunLockError {
    match err {
        brokkr_store::StoreError::HardLinkRefused { path, links } => {
            RunLockError::HardLinkRefused { path, links }
        }
        brokkr_store::StoreError::JournalIdentityChanged(path) => {
            RunLockError::JournalIdentityChanged(path)
        }
        other => RunLockError::JournalProbe {
            path: journal.to_path_buf(),
            reason: other.to_string(),
        },
    }
}

/// The opened run lock `run_id` of `journal`, taken at once or not at all.
fn locked_at(journal: &Path, run_id: &str) -> Result<lock_file::Held, RunLockError> {
    locked_at_with(journal, run_id, || {})
}

pub(crate) fn locked_at_with(
    journal: &Path,
    run_id: &str,
    before_flock: impl FnOnce(),
) -> Result<lock_file::Held, RunLockError> {
    if !safe(run_id) {
        return Err(RunLockError::UnsafeId(run_id.to_string()));
    }
    let identity = LockIdentity::of(journal).map_err(|err| map_probe_error(journal, err))?;
    before_flock();
    let dir = directory(&identity.canonical)?;
    let name = format!("{run_id}{SUFFIX}");
    let Some(opened) = lock_file::opened(&dir, name.as_str()) else {
        return Err(RunLockError::File(beside(&identity.canonical, run_id)));
    };
    // A lock that cannot be taken now, for whatever reason, is another's.
    let held = match lock_file::hold(opened) {
        Ok(held) => held,
        Err(opened) => {
            return Err(RunLockError::Driven {
                run_id: run_id.to_string(),
                holder: recorded(opened),
            });
        }
    };
    identity
        .verify_unchanged(journal)
        .map_err(|err| map_probe_error(journal, err))?;
    Ok(held)
}

/// The run lock directory: made owner-only where it is missing, opened
/// without following a link, and this user's own directory of mode 0700
/// as it stands. A driver's log stands in it too (decision 0110 ruling 3).
pub(crate) fn directory(journal: &Path) -> Result<OwnedFd, RunLockError> {
    own_directory(&directory_path(journal))
}

/// The directory at `at`, held as [`directory`] holds the run locks': made
/// owner-only where it is missing, opened without following a link, and
/// this user's own directory of mode 0700 as it stands. A storage port's
/// driver logs stand in one too (decision 0148 ruling 3.5).
pub(crate) fn own_directory(at: &Path) -> Result<OwnedFd, RunLockError> {
    let at = at.to_path_buf();
    match mkdirat(CWD, &at, Mode::RWXU) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(_) => return Err(RunLockError::Directory(at)),
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = match openat(CWD, &at, flags, Mode::empty()) {
        Ok(dir) => dir,
        Err(_) => return Err(RunLockError::Directory(at)),
    };
    let ours = fstat(&dir).is_ok_and(|stat| {
        (FileType::from_raw_mode(stat.st_mode) == FileType::Directory)
            & ((stat.st_mode & 0o777) == 0o700)
            & lock_file::alone(&stat, lock_file::user())
    });
    ours.then_some(dir).ok_or(RunLockError::Directory(at))
}

/// The run lock directory beside `journal`: `.runs` is a name added to
/// the journal's own, never a replacement of its extension, so
/// `<journal>.runs`, not `<journal without extension>.runs`.
pub(crate) fn directory_path(journal: &Path) -> PathBuf {
    let mut named = OsString::from(journal);
    named.push(DIRECTORY);
    PathBuf::from(named)
}

/// Whether `run_id` is one plain file name: no separator, no `.` or `..`,
/// no NUL, and the whole string.
pub(crate) fn safe(run_id: &str) -> bool {
    match Path::new(run_id)
        .components()
        .collect::<Vec<_>>()
        .as_slice()
    {
        [Component::Normal(name)] => *name == OsStr::new(run_id) && !run_id.contains('\0'),
        _ => false,
    }
}

/// The holder `run_id`'s lock beside `journal` records, read without
/// taking the lock, making the directory or following a link, for
/// admission's read of a running run's driver (decision 0125 ruling 1):
/// `None` where nothing is recorded or it does not read. The facts are the
/// last driver's, and a pid in them may since be another process's.
fn read_recorded_file(dir: impl AsFd, name: impl rustix::path::Arg) -> Option<Holder> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = openat(dir, name, flags, Mode::empty()).ok()?;
    let kind = fstat(&file).ok()?;
    let regular = FileType::from_raw_mode(kind.st_mode) == FileType::RegularFile;
    regular.then(|| recorded(file)).flatten()
}

pub(crate) fn recorded_at(journal: &Path, run_id: &str) -> Option<Holder> {
    if !safe(run_id) {
        return None;
    }
    let identity = LockIdentity::of(journal).ok()?;
    read_recorded_file(CWD, beside(&identity.canonical, run_id))
}

/// The lock's path, for the operator's refusal.
fn beside(journal: &Path, run_id: &str) -> PathBuf {
    directory_path(journal).join(format!("{run_id}{SUFFIX}"))
}

/// The holder facts in a lock that could not be taken, or `None` when the
/// holder has not recorded them.
fn recorded(held: OwnedFd) -> Option<Holder> {
    serde_json::from_reader(File::from(held)).ok()
}

/// Record `facts` in the lock just taken. The lock is liveness; these are
/// for the operator, so a file that cannot be written leaves the lock
/// held rather than failing it.
fn record(held: &lock_file::Held, facts: &Facts) {
    let holder = Holder {
        pid: std::process::id(),
        since: facts.since.clone(),
        host: facts.host.clone(),
        engine: facts.engine.clone(),
    };
    let text = serde_json::to_vec(&holder).unwrap_or_default();
    let _ = ftruncate(held.as_fd(), 0);
    let _ = write(held.as_fd(), &text);
}

/// This process's start of the hold, in the spelling the dispatcher's
/// holder rows use.
fn now() -> String {
    OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .expect("a nanosecond is a valid component")
        .format(&Rfc3339)
        .expect("an RFC 3339 time formats")
}

#[cfg(test)]
pub(crate) mod tests;
