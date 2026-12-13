//! One lock-root and file-identity derivation for every local journal and
//! split store (decision 0156 ruling 7, decision 0071 ruling 5).
//!
//! Resolves symlinks left-to-right before any `..` step (including multi-hop
//! and dangling symlink chains, and macOS `/tmp` -> `/private/tmp` and
//! `/var` -> `/private/var`), and records Unix `(dev, ino)` file identity when
//! the target exists on disk so hard links to the same SQLite journal contend
//! on one lock without taking `flock` on the SQLite file descriptor itself
//! (which shares `lf_advlock` with SQLite's POSIX `fcntl` locks on macOS).

use std::ffi::CString;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use brokkr_store::{canonical_worktree_path, StoreError};
use rustix::fs::{flock, fstat, openat, FileType, FlockOperation, Mode, OFlags, CWD};
use rustix::path::Arg;

use crate::lock_file;

#[cfg(target_os = "macos")]
const HOST_TMP: &str = "/private/tmp";
#[cfg(not(target_os = "macos"))]
const HOST_TMP: &str = "/tmp";

/// Canonical path and optional Unix `(dev, ino)` identity of a local journal
/// or split-store root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockIdentity {
    pub(crate) canonical: PathBuf,
    pub(crate) inode: Option<(u64, u64)>,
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
    /// its Unix `(dev, ino)` identity.
    pub(crate) fn of(path: &Path) -> Result<Self, StoreError> {
        let canonical = resolve_lock_root(path)?;
        let inode = match std::fs::metadata(&canonical) {
            Ok(meta) => Some((meta.dev(), meta.ino())),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(StoreError::Io(err)),
        };
        Ok(Self { canonical, inode })
    }
}

/// Host-wide per-user directory holding `(dev, ino)` lock files so hard-linked
/// journal paths contend regardless of `HOME`, `TMPDIR`, or working directory.
pub(crate) fn inode_dir_path() -> PathBuf {
    Path::new(HOST_TMP).join(format!("brokkr-locks-{}", lock_file::user()))
}

/// Name of the `(dev, ino)` dispatch lock file inside [`inode_dir_path`].
pub(crate) fn inode_dispatch_name((dev, ino): (u64, u64)) -> String {
    format!("dispatch-{dev:x}-{ino:x}.lock")
}

/// Name of the `(dev, ino)` run lock file inside [`inode_dir_path`].
pub(crate) fn inode_run_name((dev, ino): (u64, u64), run_id: &str) -> String {
    format!("run-{dev:x}-{ino:x}-{run_id}.lock")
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

/// Open the host-wide per-user inode lock directory read-only without creating
/// it.
pub(crate) fn open_inode_dir_readonly() -> Option<OwnedFd> {
    open_inode_dir_readonly_at(&inode_dir_path())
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

/// Why taking an inode-keyed dispatch lock failed.
#[derive(Debug)]
pub(crate) enum InodeLockErr {
    Contended,
    Invalid(PathBuf),
}

/// Acquire the `(dev, ino)` dispatch lock file under `dir_path` when `inode`
/// is present.
pub(crate) fn take_inode_dispatch_in(
    dir_path: &Path,
    inode: Option<(u64, u64)>,
) -> Result<Option<lock_file::Held>, InodeLockErr> {
    let Some(id) = inode else {
        return Ok(None);
    };
    let dir = crate::run_lock::own_directory(dir_path)
        .map_err(|_| InodeLockErr::Invalid(dir_path.to_path_buf()))?;
    let name = inode_dispatch_name(id);
    let opened = lock_file::opened(&dir, name.as_str())
        .ok_or_else(|| InodeLockErr::Invalid(dir_path.join(&name)))?;
    lock_file::hold(opened)
        .map(Some)
        .map_err(|_| InodeLockErr::Contended)
}

/// Acquire the `(dev, ino)` dispatch lock file under [`inode_dir_path`].
pub(crate) fn take_inode_dispatch(
    inode: Option<(u64, u64)>,
) -> Result<Option<lock_file::Held>, InodeLockErr> {
    take_inode_dispatch_in(&inode_dir_path(), inode)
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
    let dir = crate::run_lock::own_directory(dir_path)
        .map_err(|_| InodeRunErr::Directory(dir_path.to_path_buf()))?;
    let name = inode_run_name(id, run_id);
    let opened = lock_file::opened(&dir, name.as_str())
        .ok_or_else(|| InodeRunErr::File(dir_path.join(&name)))?;
    lock_file::hold(opened)
        .map(Some)
        .map_err(InodeRunErr::Contended)
}

/// Acquire the `(dev, ino)` run lock file under [`inode_dir_path`].
pub(crate) fn take_inode_run(
    inode: Option<(u64, u64)>,
    run_id: &str,
) -> Result<Option<lock_file::Held>, InodeRunErr> {
    take_inode_run_in(&inode_dir_path(), inode, run_id)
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

        // Symlink cycle fails closed.
        let cyc_a = dir.path().join("cyc-a");
        let cyc_b = dir.path().join("cyc-b");
        std::os::unix::fs::symlink(&cyc_b, &cyc_a).unwrap();
        std::os::unix::fs::symlink(&cyc_a, &cyc_b).unwrap();
        assert!(matches!(
            resolve_lock_root(&cyc_a),
            Err(StoreError::Worktree(WorktreeRefusal::SymlinkCycle(_)))
        ));

        // Dangling chain of symlinks resolves all the way to the missing target.
        let c = dir.path().join("c.db");
        let b = dir.path().join("b.db");
        let a = dir.path().join("a.db");
        std::os::unix::fs::symlink("c.db", &b).unwrap();
        std::os::unix::fs::symlink("b.db", &a).unwrap();
        assert_eq!(
            resolve_lock_root(&a).unwrap(),
            resolve_lock_root(&c).unwrap()
        );

        // `..` after a symlinked directory resolves the symlink before stepping up.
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
    fn lock_identity_and_inode_locks_cover_hard_links_and_error_paths() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("absent.db");
        let missing_id = LockIdentity::of(&missing).unwrap();
        assert_eq!(missing_id.inode, None);
        assert!(take_inode_dispatch_in(dir.path(), None).unwrap().is_none());
        assert!(take_inode_run_in(dir.path(), None, "r1").unwrap().is_none());

        let file = dir.path().join("regular");
        std::fs::write(&file, "").unwrap();
        assert!(matches!(
            LockIdentity::of(&file.join("child.db")),
            Err(StoreError::Io(_))
        ));

        // Invalid directory mode refuses both dispatch and run inode locks and readonly probe.
        let bad_dir = dir.path().join("bad-dir");
        std::fs::create_dir(&bad_dir).unwrap();
        std::fs::set_permissions(&bad_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(open_inode_dir_readonly_at(&bad_dir).is_none());
        assert!(matches!(
            take_inode_dispatch_in(&bad_dir, Some((1, 2))),
            Err(InodeLockErr::Invalid(_))
        ));
        assert!(matches!(
            take_inode_run_in(&bad_dir, Some((1, 2)), "r1"),
            Err(InodeRunErr::Directory(_))
        ));

        // Symlinked lock file inside a valid 0700 directory refuses both dispatch and run locks.
        let lock_dir = dir.path().join("locks");
        std::fs::create_dir(&lock_dir).unwrap();
        std::fs::set_permissions(&lock_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(open_inode_dir_readonly_at(&lock_dir).is_some());
        std::os::unix::fs::symlink(&file, lock_dir.join(inode_dispatch_name((1, 2)))).unwrap();
        std::os::unix::fs::symlink(&file, lock_dir.join(inode_run_name((1, 2), "r1"))).unwrap();
        assert!(matches!(
            take_inode_dispatch_in(&lock_dir, Some((1, 2))),
            Err(InodeLockErr::Invalid(_))
        ));
        assert!(matches!(
            take_inode_run_in(&lock_dir, Some((1, 2)), "r1"),
            Err(InodeRunErr::File(_))
        ));

        // Hard-linked SQLite journals contend on both dispatch and run locks and report status.
        let primary = dir.path().join("journal.db");
        let hard = dir.path().join("archive.db");
        drop(Store::open(&primary).unwrap());
        std::fs::hard_link(&primary, &hard).unwrap();
        let mut s1 = Store::open(&primary).unwrap();
        let mut s2 = Store::open(&hard).unwrap();
        assert_eq!(
            LockIdentity::of(&primary).unwrap().inode,
            LockIdentity::of(&hard).unwrap().inode
        );
        let disp = take_dispatch(&mut s1).unwrap().unwrap();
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
