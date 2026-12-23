//! One lock-root derivation and hard-link refusal for every local journal and
//! split store (decision 0156 ruling 7, decision 0071 ruling 5).
//!
//! Resolves symlinks left-to-right before any `..` step (including multi-hop
//! and dangling symlink chains, and macOS `/tmp` -> `/private/tmp` and
//! `/var` -> `/private/var`), and refuses any regular SQLite journal file with
//! `st_nlink > 1` checked on the opened descriptor (`fstat`). With hard links
//! refused, the canonical path is the single lock identity on both Linux and
//! macOS.

use std::ffi::CString;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use brokkr_store::{canonical_worktree_path, probe_sqlite_path, StoreError};
use rustix::fs::{flock, openat, FlockOperation, Mode, OFlags};
use rustix::path::Arg;

use crate::lock_file;

/// Canonical path and optional `(dev, ino)` identity of a verified single-link
/// local journal or split-store root.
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
    /// Resolve `path` to its canonical lock root and enforce the shared
    /// single-link rule (`brokkr_store::probe_sqlite_path`, decision
    /// 0156 ruling 7; one home per decision 0071 ruling 5) without opening or
    /// closing a descriptor on the journal inode.
    pub(crate) fn of(path: &Path) -> Result<Self, StoreError> {
        let canonical = resolve_lock_root(path)?;
        let inode = probe_sqlite_path(&canonical, path)?;
        Ok(Self { canonical, inode })
    }

    /// Re-resolve the caller's original `display_path` and re-probe its target
    /// after taking a lock `flock`, refusing hard links (`HardLinkRefused`),
    /// probe errors, symlink-alias retargeting, or any inode replacement
    /// (`JournalIdentityChanged`) (decision 0156 ruling 7).
    pub(crate) fn verify_unchanged(&self, display_path: &Path) -> Result<(), StoreError> {
        if Self::of(display_path)? != *self {
            return Err(StoreError::JournalIdentityChanged(
                display_path.to_path_buf(),
            ));
        }
        Ok(())
    }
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

#[cfg(test)]
mod tests;
