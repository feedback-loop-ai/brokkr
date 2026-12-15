//! The journal's dispatch lock (decision 0095 ruling 2): an exclusive,
//! non-blocking `flock` on `<journal>.dispatch.lock` beside the journal plus a
//! journal-identity lock `<parent>/.brokkr-dispatch-<dev>-<ino>.lock` keyed on
//! the journal's `(dev, ino)` in its own parent directory (zero external or
//! env-dependent lock directory, decision 0156 ruling 7), opened through the
//! shared lock-file home, and, held, the holder row of the next generation.
//! Liveness is the lock, which the kernel lets go when its process dies: there
//! is no lease, no heartbeat and no clock read for it.
//!
//! After taking each `flock`, acquisition re-`lstat`s the lock path to confirm
//! it still names the locked inode (retrying or refusing if removed or
//! replaced mid-acquire). Live file guards handed to `brokkr serve` carry a
//! `stat`/`lstat` liveness check (opening no descriptor on the journal inode)
//! that immediately reports lost if either lock file is removed/replaced or
//! the journal is renamed.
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
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use brokkr_store::ports::{CoordinationStore, DynJournal, PortLock, PortLockOutcome};
use brokkr_store::{EntryId, Generation, Store, StoreError};
use rustix::fs::{fstat, CWD};
use uuid::Uuid;

use super::DispatcherError;
use crate::lock_file;
use crate::lock_identity::{probe_held, LockIdentity};

/// What a journal's dispatch lock is named, after the journal's own name.
const LOCK: &str = ".dispatch.lock";

/// Maximum attempts to acquire and verify a lock file whose directory entry
/// was unlinked or replaced concurrently during acquisition.
const LOCK_VERIFY_RETRIES: usize = 4;

/// Held local dispatch lock files plus the `(dev, ino)` identities verified on
/// liveness probes (without opening or closing any descriptor on the journal).
#[derive(Debug)]
pub(super) struct LocalDispatchHold {
    _path_lock: lock_file::Held,
    _identity_lock: Option<lock_file::Held>,
    paths: Arc<DispatchPaths>,
}

#[derive(Debug, Clone)]
struct DispatchPaths {
    path_file: PathBuf,
    path_inode: (u64, u64),
    identity_file: Option<(PathBuf, (u64, u64))>,
    journal_path: PathBuf,
    journal_inode: Option<(u64, u64)>,
}

impl DispatchPaths {
    fn is_intact(&self) -> bool {
        path_still_matches(&self.path_file, self.path_inode)
            && self
                .identity_file
                .as_ref()
                .is_none_or(|(path, inode)| path_still_matches(path, *inode))
            && self
                .journal_inode
                .is_none_or(|inode| target_still_matches(&self.journal_path, inode))
    }
}

impl LocalDispatchHold {
    pub(super) fn guarded<T>(&self, write: impl FnOnce() -> T) -> T {
        let paths = Arc::clone(&self.paths);
        brokkr_store::with_sqlite_commit_guard(move || paths.is_intact(), write)
    }

    #[cfg(test)]
    pub(super) fn try_clone(&self) -> std::io::Result<OwnedFd> {
        self._path_lock.try_clone()
    }

    fn into_port_lock(self) -> PortLock {
        let slot = Arc::new(Mutex::new(Some(self)));
        let release_slot = Arc::clone(&slot);
        PortLock::checked(
            move || {
                let _ = release_slot
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
            },
            move || {
                slot.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_ref()
                    .is_some_and(|held| held.paths.is_intact())
            },
        )
    }
}

/// This process as a journal's dispatcher: its lock, held until this is
/// dropped or the process ends, the generation its holder row recorded,
/// the one each step it takes is journaled under, and the id of the
/// journal it took, `None` for one with no id.
#[derive(Debug)]
pub struct Dispatcher {
    pub generation: Generation,
    pub(super) journal: Option<Uuid>,
    pub(super) _held: LocalDispatchHold,
}

impl Dispatcher {
    pub(super) fn guarded<T>(&self, write: impl FnOnce() -> T) -> T {
        self._held.guarded(write)
    }

    /// Refuse a store whose journal, `named` as the store's own
    /// transaction reads it, is not the one this dispatcher took; a
    /// journal with no id is none it took.
    pub(crate) fn took(&self, named: Option<Uuid>) -> Result<(), DispatcherError> {
        match self.journal.is_some() && named == self.journal {
            true => Ok(()),
            false => Err(DispatcherError::OtherJournal(self.journal, named)),
        }
    }

    /// Hand the underlying dispatch lock guard — carrying its `lstat`/`stat`
    /// removal and rename liveness check — to a caller that owns its lifetime
    /// (such as `brokkr serve`).
    pub fn into_lock(self) -> PortLock {
        // The server scopes the check to dispatch-subject writes.
        // Transfer the same witness data with a separate lifetime.
        let mut held = self._held;
        held.paths = Arc::new((*held.paths).clone());
        held.into_port_lock()
    }

    #[cfg(test)]
    pub(super) fn drop_identity_lock_for_test(&mut self) {
        self._held._identity_lock = None;
    }
}

/// The dispatch lock beside `journal`.
fn beside(journal: &Path) -> PathBuf {
    let mut name = OsString::from(journal);
    name.push(LOCK);
    PathBuf::from(name)
}

/// The journal-identity dispatch lock in `identity.canonical`'s own parent
/// directory, keyed by `(dev, ino)` so removing `.dispatch.lock` or renaming
/// the journal within its directory cannot admit a second dispatcher.
fn identity_lock_path(identity: &LockIdentity) -> Option<PathBuf> {
    let (dev, ino) = identity.inode?;
    let parent = identity.canonical.parent()?;
    Some(parent.join(format!(".brokkr-dispatch-{dev:x}-{ino:x}.lock")))
}

fn fd_inode(held: &lock_file::Held) -> (u64, u64) {
    let stat = fstat(held).expect("held lock descriptor is valid");
    (stat.st_dev as u64, stat.st_ino as u64)
}

fn path_still_matches(path: &Path, expected: (u64, u64)) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_file() && meta.nlink() == 1 && (meta.dev(), meta.ino()) == expected
    })
}

fn target_still_matches(path: &Path, expected: (u64, u64)) -> bool {
    brokkr_store::probe_sqlite_path(path, path).is_ok_and(|found| found == Some(expected))
}

type VerifiedLock = (lock_file::Held, (u64, u64));

fn acquire_verified_lock(
    path: &Path,
    display_path: &Path,
    open: &mut impl FnMut(&Path) -> Option<OwnedFd>,
    holder: &mut impl FnMut() -> Result<Option<(Generation, u32, String)>, StoreError>,
) -> Result<Result<VerifiedLock, DispatcherError>, StoreError> {
    for _ in 0..LOCK_VERIFY_RETRIES {
        let Some(opened) = open(path) else {
            return Ok(Err(DispatcherError::Lock(path.to_path_buf())));
        };
        // A lock that cannot be taken now, for whatever reason, is another's.
        // The diagnostic holder read is best-effort so a renamed WAL file
        // cannot turn a lock refusal into a storage error.
        let Ok(held) = lock_file::hold(opened) else {
            return Ok(Err(DispatcherError::Dispatched(
                display_path.to_path_buf(),
                holder().ok().flatten(),
            )));
        };
        let inode = fd_inode(&held);
        if path_still_matches(path, inode) {
            return Ok(Ok((held, inode)));
        }
    }
    Ok(Err(DispatcherError::Lock(path.to_path_buf())))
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
    probe_held(CWD, beside(&identity.canonical))
        || identity_lock_path(&identity).is_some_and(|path| probe_held(CWD, path))
}

/// Acquire both the journal-identity lock (when the journal exists on disk) and
/// the canonical path lock beside `identity.canonical` using `open`, verifying
/// each lock path still names the locked inode after taking `flock`.
fn acquire_local_dispatch(
    identity: &LockIdentity,
    display_path: &Path,
    mut open: impl FnMut(&Path) -> Option<OwnedFd>,
    mut holder: impl FnMut() -> Result<Option<(Generation, u32, String)>, StoreError>,
) -> Result<Result<LocalDispatchHold, DispatcherError>, StoreError> {
    let identity_lock = if let Some(id_path) = identity_lock_path(identity) {
        let mut open_id = |p: &Path| lock_file::opened(CWD, p);
        match acquire_verified_lock(&id_path, display_path, &mut open_id, &mut holder)? {
            Ok((held, inode)) => Some((held, id_path, inode)),
            Err(refused) => return Ok(Err(refused)),
        }
    } else {
        None
    };
    let path = beside(&identity.canonical);
    let (path_lock, path_inode) =
        match acquire_verified_lock(&path, display_path, &mut open, &mut holder)? {
            Ok(pair) => pair,
            Err(refused) => return Ok(Err(refused)),
        };
    identity.verify_unchanged(display_path)?;
    let (identity_lock, identity_file) = identity_lock
        .map_or((None, None), |(lock, path, inode)| {
            (Some(lock), Some((path, inode)))
        });
    Ok(Ok(LocalDispatchHold {
        _path_lock: path_lock,
        _identity_lock: identity_lock,
        paths: Arc::new(DispatchPaths {
            path_file: path,
            path_inode,
            identity_file,
            journal_path: identity.canonical.clone(),
            journal_inode: identity.inode,
        }),
    }))
}

/// [`take_dispatch`], opening its lock file by `open`.
pub(super) fn take_dispatch_with(
    store: &mut Store,
    open: impl FnMut(&Path) -> Option<OwnedFd>,
) -> Result<Result<Dispatcher, DispatcherError>, StoreError> {
    let given = store.path().to_path_buf();
    let identity = LockIdentity::of(&given)?;
    if identity.inode != Some(store.main_identity()?) {
        return Err(StoreError::JournalIdentityChanged(given));
    }
    let held = match acquire_local_dispatch(&identity, &given, open, || store.dispatch_holder())? {
        Ok(lock) => lock,
        Err(refused) => return Ok(Err(refused)),
    };
    // Held from here, so a holder row the journal does not record lets
    // the lock go as surely as a dispatcher dropped.
    let paths = Arc::downgrade(&held.paths);
    store.guard_dispatch_commits(move || paths.upgrade().is_none_or(|paths| paths.is_intact()))?;
    let journal = store.journal()?;
    let generation = store.dispatch_hold(std::process::id())?;
    Ok(Ok(Dispatcher {
        generation,
        journal,
        _held: held,
    }))
}

/// Held dispatch lock for a decoupled port store (`fs:<dir>` or `postgres://`).
#[derive(Debug)]
enum PortDispatchLock {
    File { _held: LocalDispatchHold },
    Remote { _held: PortLock },
}

impl PortDispatchLock {
    fn guarded<T>(&self, write: impl FnOnce() -> T) -> T {
        match self {
            Self::File { _held } => _held.guarded(write),
            Self::Remote { .. } => write(),
        }
    }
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
    pub(super) fn guarded<T>(&self, write: impl FnOnce() -> T) -> T {
        self._lock.guarded(write)
    }

    /// Record the detached driver spawn under this dispatcher's commit guard.
    pub fn record_spawned(
        &self,
        coordination: &dyn CoordinationStore,
        entry: EntryId,
        reason: &str,
    ) -> Result<(), StoreError> {
        self.guarded(|| coordination.queue_spawn_port(entry, &self.worker, self.generation, reason))
    }

    /// Hand the underlying dispatch lock guard to a caller that owns its
    /// lifetime and liveness checks (such as `brokkr serve`).
    pub fn into_lock(self) -> PortLock {
        match self._lock {
            PortDispatchLock::File { _held } => _held.into_port_lock(),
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
/// plus its journal-identity lock for `fs:<dir>`, or a PostgreSQL session
/// advisory lock via `CoordinationStore::try_lock_dispatch` for `postgres://`.
pub fn take_port_dispatch(
    journal: &DynJournal,
    local_path: Option<&Path>,
) -> Result<Result<PortDispatcher, DispatcherError>, StoreError> {
    take_port_dispatch_with(journal, local_path, |p| lock_file::opened(CWD, p))
}

/// [`take_port_dispatch`], opening its local lock file by `open`.
pub(super) fn take_port_dispatch_with(
    journal: &DynJournal,
    local_path: Option<&Path>,
    open: impl FnMut(&Path) -> Option<OwnedFd>,
) -> Result<Result<PortDispatcher, DispatcherError>, StoreError> {
    let lock = if let Some(path) = local_path {
        let identity = LockIdentity::of(path)?;
        let held = match acquire_local_dispatch(&identity, path, open, || {
            journal.coordination().dispatch_holder()
        })? {
            Ok(lock) => lock,
            Err(refused) => return Ok(Err(refused)),
        };
        PortDispatchLock::File { _held: held }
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
    let generation = lock.guarded(|| journal.coordination().dispatch_hold(std::process::id()))?;
    let worker = format!("dispatch-{}-{}", std::process::id(), Uuid::new_v4());
    Ok(Ok(PortDispatcher {
        generation,
        worker,
        _lock: lock,
    }))
}
