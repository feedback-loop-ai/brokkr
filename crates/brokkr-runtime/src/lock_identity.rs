//! One lock-root and file-identity derivation for every local journal and
//! split store (decision 0156 ruling 7, decision 0071 ruling 5).
//!
//! Resolves symlinks left-to-right before any `..` step (including multi-hop
//! and dangling symlink chains, and macOS `/tmp` -> `/private/tmp` and
//! `/var` -> `/private/var`). On Linux, dispatch locks also take `flock(2)` on
//! the journal or split-store target inode itself (independent of SQLite's
//! POSIX `fcntl(F_SETLK)` locks on Linux), so hard links, bind mounts,
//! `PrivateTmp`, and `/tmp` cleanup can never split exclusion. On macOS
//! (where `flock(2)` shares `lf_advlock` with `fcntl`) and for hard-linked run
//! locks on both hosts, `(dev, ino)` lock files live under the user's own
//! state directory (`$XDG_STATE_HOME/brokkr/locks`, `$HOME/.local/state/brokkr/locks`,
//! or `$XDG_RUNTIME_DIR/brokkr/locks`), never under world-writable `/tmp`.

use std::ffi::{CString, OsString};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use brokkr_store::{canonical_worktree_path, StoreError};
use rustix::fs::{flock, fstat, openat, FileType, FlockOperation, Mode, OFlags, CWD};
use rustix::io::Errno;
use rustix::path::Arg;

use crate::lock_file;

/// Canonical path, optional Unix `(dev, ino)` identity, and hard-link state of
/// a local journal or split-store root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockIdentity {
    pub(crate) canonical: PathBuf,
    pub(crate) inode: Option<(u64, u64)>,
    pub(crate) hard_linked: bool,
}

/// Resolve a journal or local-store path to its canonical lock root,
/// expanding symlinks left-to-right before `..` (including dangling symlink
/// chains and macOS `/tmp` / `/var` links) and refusing empty, NUL-bearing, or
/// cyclic paths.
pub fn resolve_lock_root(path: &Path) -> Result<PathBuf, StoreError> {
    if path.as_os_str().is_empty() || CString::new(path.as_os_str().as_encoded_bytes()).is_err() {
        return Err(StoreError::InvalidPath(path.to_path_buf()));
    }
    Ok(canonical_worktree_path(path)?)
}

impl LockIdentity {
    /// Resolve `path` to its canonical lock root and, when present on disk,
    /// its Unix `(dev, ino)` identity and whether it is a hard-linked file.
    pub(crate) fn of(path: &Path) -> Result<Self, StoreError> {
        let canonical = resolve_lock_root(path)?;
        let (inode, hard_linked) = match std::fs::metadata(&canonical) {
            Ok(meta) => (
                Some((meta.dev(), meta.ino())),
                meta.is_file() && meta.nlink() > 1,
            ),
            Err(err) if err.kind() == io::ErrorKind::NotFound => (None, false),
            Err(err) => return Err(StoreError::Io(err)),
        };
        Ok(Self {
            canonical,
            inode,
            hard_linked,
        })
    }
}

/// Per-user state directory holding `(dev, ino)` lock files for hard-linked
/// journals, derived from `XDG_STATE_HOME`, `HOME`, or `XDG_RUNTIME_DIR`
/// (never world-writable `/tmp`).
pub(crate) fn inode_dir_path_in(
    xdg_state: Option<OsString>,
    home: Option<OsString>,
    xdg_runtime: Option<OsString>,
) -> Option<PathBuf> {
    crate::places::xdg_brokkr_state(xdg_state, home)
        .or_else(|| {
            xdg_runtime
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join("brokkr"))
        })
        .map(|dir| dir.join("locks"))
}

/// [`inode_dir_path_in`] reading the process environment.
pub(crate) fn inode_dir_path() -> Option<PathBuf> {
    inode_dir_path_in(
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
        std::env::var_os("XDG_RUNTIME_DIR"),
    )
}

/// Name of the `(dev, ino)` dispatch lock file inside [`inode_dir_path`].
#[cfg(not(target_os = "linux"))]
pub(crate) fn inode_dispatch_name((dev, ino): (u64, u64)) -> String {
    format!("dispatch-{dev:x}-{ino:x}.lock")
}

/// Name of the `(dev, ino)` run lock file inside [`inode_dir_path`].
pub(crate) fn inode_run_name((dev, ino): (u64, u64), run_id: &str) -> String {
    format!("run-{dev:x}-{ino:x}-{run_id}.lock")
}

/// Create any missing parent directories of `dir_path`, then verify and open
/// `dir_path` as this user's own mode-0700 directory without following links.
pub(crate) fn ensure_inode_dir(dir_path: &Path) -> Result<OwnedFd, PathBuf> {
    if let Some(parent) = dir_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    crate::run_lock::own_directory(dir_path).map_err(|_| dir_path.to_path_buf())
}

/// Open `dir_path` read-only without creating it, verifying the same
/// owner-only 0700 directory invariants as `run_lock::own_directory`.
pub(crate) fn open_inode_dir_readonly_at(dir_path: &Path) -> Option<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = openat(CWD, dir_path, flags, Mode::empty()).ok()?;
    let stat = fstat(&dir).ok()?;
    let ours = (FileType::from_raw_mode(stat.st_mode) == FileType::Directory)
        && ((stat.st_mode & 0o777) == 0o700)
        && lock_file::alone(&stat, lock_file::user());
    ours.then_some(dir)
}

/// Open the per-user inode lock directory read-only without creating it.
pub(crate) fn open_inode_dir_readonly() -> Option<OwnedFd> {
    open_inode_dir_readonly_at(&inode_dir_path()?)
}

/// Probe whether lock file `name` under `dir` is validly held right now,
/// without creating any file or following links.
pub(crate) fn probe_held(dir: impl AsFd, name: impl Arg) -> bool {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let Ok(lock) = openat(dir, name, flags, Mode::empty()) else {
        return false;
    };
    lock_file::judged(&lock, lock_file::user()).is_ok()
        && flock(&lock, FlockOperation::NonBlockingLockShared).is_err()
}

/// Why taking an inode-level dispatch lock failed.
#[derive(Debug)]
pub(crate) enum InodeLockErr {
    Contended,
    Invalid(PathBuf),
}

/// Open a local journal file or split-store directory directly without
/// following symlinks or blocking on FIFOs, verifying it is a regular file or
/// directory.
#[cfg(target_os = "linux")]
fn open_target_inode(path: &Path) -> Result<Option<OwnedFd>, InodeLockErr> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let fd = match openat(CWD, path, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(_) => return Err(InodeLockErr::Invalid(path.to_path_buf())),
    };
    let stat = fstat(&fd).map_err(|_| InodeLockErr::Invalid(path.to_path_buf()))?;
    match FileType::from_raw_mode(stat.st_mode) {
        FileType::RegularFile | FileType::Directory => Ok(Some(fd)),
        _ => Err(InodeLockErr::Invalid(path.to_path_buf())),
    }
}

/// Acquire the dispatch inode lock for `identity`.
///
/// On Linux, takes `flock(2)` directly on `identity.canonical`'s own inode
/// (independent of SQLite's `fcntl(F_SETLK)` locks), surviving hard links,
/// bind mounts, `PrivateTmp`, and `/tmp` cleanup.
#[cfg(target_os = "linux")]
pub(crate) fn take_dispatch_inode(
    identity: &LockIdentity,
) -> Result<Option<lock_file::Held>, InodeLockErr> {
    let Some(fd) = open_target_inode(&identity.canonical)? else {
        return Ok(None);
    };
    lock_file::hold(fd)
        .map(Some)
        .map_err(|_| InodeLockErr::Contended)
}

/// Probe whether `identity`'s dispatch inode lock is held right now.
#[cfg(target_os = "linux")]
pub(crate) fn probe_dispatch_inode(identity: &LockIdentity) -> bool {
    let Ok(Some(fd)) = open_target_inode(&identity.canonical) else {
        return false;
    };
    flock(&fd, FlockOperation::NonBlockingLockShared).is_err()
}

/// Acquire the `(dev, ino)` dispatch lock file under `dir_path` when
/// `identity` is hard-linked (macOS, where `flock(2)` on the SQLite `.db`
/// file shares `lf_advlock` with SQLite's POSIX `fcntl` locks).
#[cfg(not(target_os = "linux"))]
pub(crate) fn take_dispatch_inode(
    identity: &LockIdentity,
) -> Result<Option<lock_file::Held>, InodeLockErr> {
    if !identity.hard_linked {
        return Ok(None);
    }
    let Some(id) = identity.inode else {
        return Ok(None);
    };
    let dir_path = inode_dir_path().ok_or_else(|| {
        InodeLockErr::Invalid(PathBuf::from("XDG_STATE_HOME/HOME/XDG_RUNTIME_DIR"))
    })?;
    let dir = ensure_inode_dir(&dir_path).map_err(InodeLockErr::Invalid)?;
    let name = inode_dispatch_name(id);
    let opened = lock_file::opened(&dir, name.as_str())
        .ok_or_else(|| InodeLockErr::Invalid(dir_path.join(&name)))?;
    lock_file::hold(opened)
        .map(Some)
        .map_err(|_| InodeLockErr::Contended)
}

/// Probe whether `identity`'s hard-link `(dev, ino)` dispatch lock is held.
#[cfg(not(target_os = "linux"))]
pub(crate) fn probe_dispatch_inode(identity: &LockIdentity) -> bool {
    if !identity.hard_linked {
        return false;
    }
    let Some(id) = identity.inode else {
        return false;
    };
    let Some(dir) = open_inode_dir_readonly() else {
        return false;
    };
    probe_held(&dir, inode_dispatch_name(id).as_str())
}

/// Why taking an inode-keyed run lock failed.
#[derive(Debug)]
pub(crate) enum InodeRunErr {
    Directory(PathBuf),
    File(PathBuf),
    Contended(OwnedFd),
}

/// Acquire the `(dev, ino)` run lock file under `dir_path` when `inode` is
/// present.
pub(crate) fn take_inode_run_in(
    dir_path: &Path,
    inode: Option<(u64, u64)>,
    run_id: &str,
) -> Result<Option<lock_file::Held>, InodeRunErr> {
    let Some(id) = inode else {
        return Ok(None);
    };
    let dir = ensure_inode_dir(dir_path).map_err(InodeRunErr::Directory)?;
    let name = inode_run_name(id, run_id);
    let opened = lock_file::opened(&dir, name.as_str())
        .ok_or_else(|| InodeRunErr::File(dir_path.join(&name)))?;
    lock_file::hold(opened)
        .map(Some)
        .map_err(InodeRunErr::Contended)
}

/// Acquire the `(dev, ino)` run lock file under [`inode_dir_path`] when
/// `identity` is a hard-linked journal file (`st_nlink > 1`). Normal single-link
/// journals use `<canonical>.runs/<run_id>.lock` beside the journal without
/// creating files in the per-user lock directory.
pub(crate) fn take_inode_run_with(
    identity: &LockIdentity,
    dir_path: Option<PathBuf>,
    run_id: &str,
) -> Result<Option<lock_file::Held>, InodeRunErr> {
    if !identity.hard_linked {
        return Ok(None);
    }
    let dir_path = dir_path.ok_or_else(|| {
        InodeRunErr::Directory(PathBuf::from("XDG_STATE_HOME/HOME/XDG_RUNTIME_DIR"))
    })?;
    take_inode_run_in(&dir_path, identity.inode, run_id)
}

pub(crate) fn take_inode_run(
    identity: &LockIdentity,
    run_id: &str,
) -> Result<Option<lock_file::Held>, InodeRunErr> {
    take_inode_run_with(identity, inode_dir_path(), run_id)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use brokkr_store::{Store, StoreError, WorktreeRefusal};

    use super::*;
    use crate::dispatch::{dispatched, take_dispatch};
    use crate::run_lock;

    #[test]
    fn resolve_lock_root_handles_aliases_and_refuses_invalid_or_cyclic_paths() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            resolve_lock_root(Path::new("")),
            Err(StoreError::InvalidPath(_))
        ));
        assert!(matches!(
            resolve_lock_root(Path::new("bad\0path")),
            Err(StoreError::InvalidPath(_))
        ));

        let cyc_a = dir.path().join("cyc-a");
        let cyc_b = dir.path().join("cyc-b");
        std::os::unix::fs::symlink(&cyc_b, &cyc_a).unwrap();
        std::os::unix::fs::symlink(&cyc_a, &cyc_b).unwrap();
        assert!(matches!(
            resolve_lock_root(&cyc_a),
            Err(StoreError::Worktree(WorktreeRefusal::SymlinkCycle(_)))
        ));

        let c = dir.path().join("c.db");
        let b = dir.path().join("b.db");
        let a = dir.path().join("a.db");
        std::os::unix::fs::symlink("c.db", &b).unwrap();
        std::os::unix::fs::symlink("b.db", &a).unwrap();
        assert_eq!(
            resolve_lock_root(&a).unwrap(),
            resolve_lock_root(&c).unwrap()
        );

        let data_sub = dir.path().join("data/sub");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&data_sub).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::os::unix::fs::symlink(&data_sub, work.join("link")).unwrap();
        let via_dotdot = work.join("link/../journal.db");
        let expected = dir.path().join("data/journal.db");
        assert_eq!(
            resolve_lock_root(&via_dotdot).unwrap(),
            resolve_lock_root(&expected).unwrap()
        );
    }

    #[test]
    fn inode_dir_path_prefers_user_state_and_runtime_never_world_tmp() {
        assert_eq!(
            inode_dir_path_in(
                Some(OsString::from("/state")),
                Some(OsString::from("/home/u")),
                Some(OsString::from("/run/user/1000")),
            ),
            Some(PathBuf::from("/state/brokkr/locks"))
        );
        assert_eq!(
            inode_dir_path_in(
                None,
                Some(OsString::from("/home/u")),
                Some(OsString::from("/run/user/1000")),
            ),
            Some(PathBuf::from("/home/u/.local/state/brokkr/locks"))
        );
        assert_eq!(
            inode_dir_path_in(
                Some(OsString::from("relative")),
                None,
                Some(OsString::from("/run/user/1000")),
            ),
            Some(PathBuf::from("/run/user/1000/brokkr/locks"))
        );
        assert_eq!(
            inode_dir_path_in(None, None, Some(OsString::from("relative"))),
            None
        );
        assert_eq!(inode_dir_path_in(None, None, None), None);
    }

    #[test]
    fn lock_identity_and_inode_locks_cover_hard_links_and_error_paths() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("absent.db");
        let missing_id = LockIdentity::of(&missing).unwrap();
        assert_eq!(missing_id.inode, None);
        assert!(!missing_id.hard_linked);
        assert!(take_dispatch_inode(&missing_id).unwrap().is_none());
        assert!(!probe_dispatch_inode(&missing_id));
        assert!(take_inode_run(&missing_id, "r1").unwrap().is_none());
        assert!(take_inode_run_in(dir.path(), None, "r1").unwrap().is_none());

        let file = dir.path().join("regular");
        std::fs::write(&file, "").unwrap();
        assert!(matches!(
            LockIdentity::of(&file.join("child.db")),
            Err(StoreError::Io(_))
        ));

        let fifo = dir.path().join("pipe.db");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        let fifo_id = LockIdentity::of(&fifo).unwrap();
        assert!(matches!(
            take_dispatch_inode(&fifo_id),
            Err(InodeLockErr::Invalid(_))
        ));
        assert!(!probe_dispatch_inode(&fifo_id));

        let bad_target = LockIdentity {
            canonical: file.join("not-a-dir"),
            inode: None,
            hard_linked: false,
        };
        assert!(matches!(
            take_dispatch_inode(&bad_target),
            Err(InodeLockErr::Invalid(_))
        ));

        let bad_dir = dir.path().join("bad-dir");
        std::fs::create_dir(&bad_dir).unwrap();
        std::fs::set_permissions(&bad_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(open_inode_dir_readonly_at(&bad_dir).is_none());
        assert!(ensure_inode_dir(Path::new("/")).is_err());
        assert!(matches!(
            take_inode_run_in(&bad_dir, Some((1, 2)), "r1"),
            Err(InodeRunErr::Directory(_))
        ));

        let lock_dir = dir.path().join("nested/locks");
        assert!(ensure_inode_dir(&lock_dir).is_ok());
        assert!(open_inode_dir_readonly_at(&lock_dir).is_some());
        std::os::unix::fs::symlink(&file, lock_dir.join(inode_run_name((1, 2), "r1"))).unwrap();
        assert!(matches!(
            take_inode_run_in(&lock_dir, Some((1, 2)), "r1"),
            Err(InodeRunErr::File(_))
        ));
    }

    #[test]
    fn hard_linked_journals_contend_on_dispatch_and_run_locks_without_beside_lock() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("journal.db");
        let hard = dir.path().join("archive.db");
        drop(Store::open(&primary).unwrap());
        std::fs::hard_link(&primary, &hard).unwrap();
        let mut s1 = Store::open(&primary).unwrap();
        let mut s2 = Store::open(&hard).unwrap();
        let id_primary = LockIdentity::of(&primary).unwrap();
        let id_hard = LockIdentity::of(&hard).unwrap();
        assert_eq!(id_primary.inode, id_hard.inode);
        assert!(id_primary.hard_linked);
        assert!(id_hard.hard_linked);
        assert!(matches!(
            take_inode_run_with(&id_primary, None, "r1"),
            Err(InodeRunErr::Directory(_))
        ));

        let disp = take_dispatch(&mut s1).unwrap().unwrap();
        assert!(dispatched(&hard));
        // Removing the beside-journal lock file cannot break Linux target-inode exclusion.
        std::fs::remove_file(format!("{}.dispatch.lock", primary.display())).unwrap();
        assert!(dispatched(&hard));
        assert!(matches!(
            take_dispatch(&mut s2).unwrap(),
            Err(crate::dispatch::DispatcherError::Dispatched(ref at, _)) if at == &hard
        ));
        drop(disp);
        assert!(!dispatched(&hard));

        let run_guard = run_lock::take(&s1, "run-hard").unwrap();
        assert!(matches!(
            run_lock::take(&s2, "run-hard"),
            Err(run_lock::RunLockError::Driven { ref run_id, .. }) if run_id == "run-hard"
        ));
        assert_eq!(
            run_lock::recorded_at(&hard, "run-hard").unwrap().pid,
            std::process::id()
        );
        drop(run_guard);
    }
}
