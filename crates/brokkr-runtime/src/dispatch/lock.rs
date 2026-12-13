//! The journal's dispatch lock (decision 0095 ruling 2): an exclusive,
//! non-blocking `flock` on `<journal>.dispatch.lock` beside the journal,
//! opened through the shared lock-file home, and, held, the holder row of
//! the next generation. Liveness is the lock, which the kernel lets go when
//! its process dies: there is no lease, no heartbeat and no clock read for
//! it.
//!
//! The lock is named beside the journal's path as its store was opened.
//! A lock file removed under a live dispatcher, or a journal reached by
//! another path, lets a second dispatcher take a lock of its own; its
//! holder row then fences the first out of the journal, which writes
//! nothing after, as the operator ruled a fence-out crash-equivalent
//! (#430, 2026-10-23).
//!
//! A generation is the journal's own count, so a dispatcher is bound to
//! the journal it took by the id that journal names itself by (#430,
//! 2026-10-24), read through the connection that takes its holder row,
//! and acts in no store whose journal is another, or has no id. A path is
//! not the binding: a symlink retargeted or a file renamed into place
//! since names another journal, and a byte copy carries the id and is the
//! same journal.

use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use brokkr_store::ports::{DynJournal, PortLock, PortLockOutcome};
use brokkr_store::{Generation, Store, StoreError};
use rustix::fs::CWD;
use uuid::Uuid;

use super::DispatcherError;
use crate::lock_file;
use crate::lock_identity::{
    inode_dispatch_name, open_inode_dir_readonly, probe_held, take_inode_dispatch, InodeLockErr,
    LockIdentity,
};

/// What a journal's dispatch lock is named, after the journal's own name.
const LOCK: &str = ".dispatch.lock";

/// This process as a journal's dispatcher: its lock, held until this is
/// dropped or the process ends, the generation its holder row recorded,
/// the one each step it takes is journaled under, and the id of the
/// journal it took, `None` for one with no id.
#[derive(Debug)]
pub struct Dispatcher {
    pub generation: Generation,
    pub(super) journal: Option<Uuid>,
    pub(super) _held: lock_file::Held,
    pub(super) _inode_held: Option<lock_file::Held>,
}

impl Dispatcher {
    /// Refuse a store whose journal, `named` as the store's own
    /// transaction reads it, is not the one this dispatcher took; a
    /// journal with no id is none it took.
    pub(crate) fn took(&self, named: Option<Uuid>) -> Result<(), DispatcherError> {
        match self.journal.is_some() && named == self.journal {
            true => Ok(()),
            false => Err(DispatcherError::OtherJournal(self.journal, named)),
        }
    }
}

/// The dispatch lock beside `journal`.
fn beside(journal: &Path) -> PathBuf {
    let mut name = OsString::from(journal);
    name.push(LOCK);
    PathBuf::from(name)
}

/// Take the journal `store` holds as this process's dispatcher: its lock
/// at once or not at all, and, held, a holder row of the next generation.
/// Refused, recording nothing, where another dispatcher holds the lock,
/// naming the one the journal's latest holder row records, or where the
/// lock file is not this user's own single file.
pub fn take_dispatch(store: &mut Store) -> Result<Result<Dispatcher, DispatcherError>, StoreError> {
    take_dispatch_with(store, |path| lock_file::opened(CWD, path))
}

/// Whether a dispatcher holds `journal`'s lock now (decision 0110 ruling
/// 6): the lock file opened read-only, never made and never through a
/// link, tried shared and at once, and let go at once as it closes. A lock
/// file that is absent, does not open, or is not this user's own single
/// file as the shared home judges one, is held by none: a dispatcher takes
/// no other. The open itself never waits, so a FIFO in its place reads as
/// no lock rather than blocking on a writer. Shared, so two readers asking
/// at once each read it free.
pub fn dispatched(journal: &Path) -> bool {
    let Ok(identity) = LockIdentity::of(journal) else {
        return false;
    };
    if probe_held(CWD, beside(&identity.canonical)) {
        return true;
    }
    let Some(id) = identity.inode else {
        return false;
    };
    let Some(dir) = open_inode_dir_readonly() else {
        return false;
    };
    probe_held(&dir, inode_dispatch_name(id).as_str())
}

/// Acquire both the `(dev, ino)` lock and the canonical path lock beside
/// `identity.canonical` using `open` for the canonical path lock.
fn acquire_local_dispatch(
    identity: &LockIdentity,
    display_path: &Path,
    open: impl FnOnce(&Path) -> Option<OwnedFd>,
    holder: impl FnOnce() -> Result<Option<(Generation, u32, String)>, StoreError>,
) -> Result<Result<(lock_file::Held, Option<lock_file::Held>), DispatcherError>, StoreError> {
    let inode_held = match take_inode_dispatch(identity.inode) {
        Ok(held) => held,
        Err(InodeLockErr::Contended) => {
            // The inode lock is already contended, so refusal is unconditional.
            // A hard-linked SQLite WAL database opened beside the holder in one
            // process can fail its diagnostic holder read; keep the refusal.
            return Ok(Err(DispatcherError::Dispatched(
                display_path.to_path_buf(),
                holder().ok().flatten(),
            )));
        }
        Err(InodeLockErr::Invalid(path)) => return Ok(Err(DispatcherError::Lock(path))),
    };
    let path = beside(&identity.canonical);
    let Some(opened) = open(&path) else {
        return Ok(Err(DispatcherError::Lock(path)));
    };
    // A lock that cannot be taken now, for whatever reason, is another's.
    let Ok(held) = lock_file::hold(opened) else {
        return Ok(Err(DispatcherError::Dispatched(
            display_path.to_path_buf(),
            holder()?,
        )));
    };
    Ok(Ok((held, inode_held)))
}

/// [`take_dispatch`], opening its lock file by `open`.
pub(super) fn take_dispatch_with(
    store: &mut Store,
    open: impl FnOnce(&Path) -> Option<OwnedFd>,
) -> Result<Result<Dispatcher, DispatcherError>, StoreError> {
    let given = store.path().to_path_buf();
    let identity = LockIdentity::of(&given)?;
    let (held, inode_held) =
        match acquire_local_dispatch(&identity, &given, open, || store.dispatch_holder())? {
            Ok(locks) => locks,
            Err(refused) => return Ok(Err(refused)),
        };
    // Held from here, so a holder row the journal does not record lets
    // the lock go as surely as a dispatcher dropped.
    let journal = store.journal()?;
    let generation = store.dispatch_hold(std::process::id())?;
    Ok(Ok(Dispatcher {
        generation,
        journal,
        _held: held,
        _inode_held: inode_held,
    }))
}

/// Held dispatch lock for a decoupled port store (`fs:<dir>` or `postgres://`).
#[derive(Debug)]
enum PortDispatchLock {
    File {
        _held: lock_file::Held,
        _inode_held: Option<lock_file::Held>,
    },
    Remote {
        _held: PortLock,
    },
}

/// Active dispatcher holding a per-store dispatch lock, a monotonic
/// `Generation`, and a unique worker lease token (`#1455` Slice 2B).
#[derive(Debug)]
pub struct PortDispatcher {
    pub generation: Generation,
    pub worker: String,
    _lock: PortDispatchLock,
}

impl PortDispatcher {
    /// Hand the underlying dispatch lock guard to a caller that owns its
    /// lifetime and liveness checks (such as `brokkr serve`).
    pub fn into_lock(self) -> PortLock {
        match self._lock {
            PortDispatchLock::File { _held, _inode_held } => {
                PortLock::new(move || drop((_held, _inode_held)))
            }
            PortDispatchLock::Remote { _held } => _held,
        }
    }
}

/// Acquire the local file run lock (`<canonical>.runs/<run_id>.lock`) as a
/// [`PortLockOutcome`] so a journal server contends on the same `flock` as
/// local drivers and operator commands.
pub fn try_lock_run_file(journal: &Path, run_id: &str) -> Result<PortLockOutcome, StoreError> {
    crate::run_lock::try_lock_run_file(journal, run_id)
}

/// Acquire a real per-store dispatch lock and monotonic generation for a
/// decoupled [`DynJournal`]: canonical `flock` on `<canonical_root>.dispatch.lock`
/// for `fs:<dir>`, or a PostgreSQL session advisory lock via
/// `CoordinationStore::try_lock_dispatch` for `postgres://`.
pub fn take_port_dispatch(
    journal: &DynJournal,
    local_path: Option<&Path>,
) -> Result<Result<PortDispatcher, DispatcherError>, StoreError> {
    let lock = if let Some(path) = local_path {
        let identity = LockIdentity::of(path)?;
        let (held, inode_held) = match acquire_local_dispatch(
            &identity,
            &identity.canonical,
            |p| lock_file::opened(CWD, p),
            || journal.coordination().dispatch_holder(),
        )? {
            Ok(locks) => locks,
            Err(refused) => return Ok(Err(refused)),
        };
        PortDispatchLock::File {
            _held: held,
            _inode_held: inode_held,
        }
    } else {
        match journal.coordination().try_lock_dispatch()? {
            PortLockOutcome::Acquired(guard) => PortDispatchLock::Remote { _held: guard },
            PortLockOutcome::Contended => {
                let holder = journal.coordination().dispatch_holder()?;
                return Ok(Err(DispatcherError::Dispatched(
                    PathBuf::from("remote store"),
                    holder,
                )));
            }
            PortLockOutcome::LocalFilesystem => {
                return Ok(Err(DispatcherError::Lock(PathBuf::from(
                    "missing local store root",
                ))));
            }
        }
    };
    let generation = journal.coordination().dispatch_hold(std::process::id())?;
    let worker = format!("dispatch-{}-{}", std::process::id(), Uuid::new_v4());
    Ok(Ok(PortDispatcher {
        generation,
        worker,
        _lock: lock,
    }))
}
