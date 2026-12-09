//! Symlink-refusing file-open primitives and [`RunLock`] flock guard for
//! [`super::FsEventLog`].

use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::super::reject_symlink;
use super::posix;
use super::{LOCK_FILE, MANIFEST_FILE};
use crate::{Damage, StoreError};

/// Exclusive or shared advisory flock held across a run-directory read or write.
///
/// Legacy run directories created before `.lock` existed fall back to locking
/// `manifest.json` while upgrading so readers and writers never overlap.
pub(in crate::ports) struct RunLock {
    _primary: File,
    _fallback: Option<File>,
}

pub(super) fn non_regular_error(path: &Path) -> StoreError {
    StoreError::Io(io::Error::other(format!(
        "refusing non-regular file at '{}'",
        path.display()
    )))
}

pub(in crate::ports) fn open_no_symlink_with(
    path: &Path,
    open: impl FnOnce(&Path) -> io::Result<File>,
) -> Result<File, StoreError> {
    let pre = reject_symlink(path)?;
    if let Some(meta) = &pre {
        if !meta.is_file() {
            return Err(non_regular_error(path));
        }
    }
    let file = open(path)?;
    let post = file.metadata()?;
    if !post.is_file() {
        return Err(non_regular_error(path));
    }
    let after = reject_symlink(path)?;
    let same = |meta: &Metadata| (meta.dev(), meta.ino()) == (post.dev(), post.ino());
    let intact = after.as_ref().is_some_and(same) && pre.as_ref().is_none_or(same);
    if !intact {
        return Err(StoreError::Io(io::Error::other("path changed during open")));
    }
    Ok(file)
}

pub(in crate::ports) fn open_lock_exclusive_with(
    lock_path: &Path,
    mut open_rw: impl FnMut(&Path, bool) -> io::Result<File>,
) -> Result<File, StoreError> {
    if reject_symlink(lock_path)?.is_some() {
        return open_no_symlink_with(lock_path, |path| open_rw(path, false));
    }
    match open_no_symlink_with(lock_path, |path| open_rw(path, true)) {
        Ok(file) => Ok(file),
        Err(StoreError::Io(err)) if err.kind() == io::ErrorKind::AlreadyExists => {
            open_no_symlink_with(lock_path, |path| open_rw(path, false))
        }
        Err(err) => Err(err),
    }
}

pub(in crate::ports) fn open_lock_exclusive(lock_path: &Path) -> Result<File, StoreError> {
    open_lock_exclusive_with(lock_path, |path, create_new| {
        let mut opts = OpenOptions::new();
        opts.read(true).write(true);
        if create_new {
            opts.create_new(true);
        }
        opts.open(path)
    })
}

#[cfg(target_os = "macos")]
fn is_not_dir_or_symlink_dir(err: &io::Error) -> bool {
    err.raw_os_error() == Some(posix::ELOOP) || err.kind() == io::ErrorKind::NotADirectory
}

#[cfg(not(target_os = "macos"))]
fn is_not_dir_or_symlink_dir(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::NotADirectory
}

pub(super) fn open_dir_at(
    parent: &File,
    name: &str,
    display_path: &Path,
) -> Result<Option<File>, StoreError> {
    match posix::open_at(parent, name, posix::O_RDONLY | posix::O_DIRECTORY) {
        Ok(file) => Ok(Some(file)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) if is_not_dir_or_symlink_dir(&err) => {
            // Linux returns ENOTDIR (macOS returns ELOOP) for O_DIRECTORY | O_NOFOLLOW on a
            // symlink; probe anchored to `parent` without O_DIRECTORY to classify symlink vs file.
            match posix::open_at(parent, name, posix::O_RDONLY | posix::O_NONBLOCK) {
                Err(probe) if probe.raw_os_error() == Some(posix::ELOOP) => {
                    Err(StoreError::SymlinkRefused(display_path.to_path_buf()))
                }
                _ => Ok(None),
            }
        }
        Err(err) => Err(StoreError::Io(err)),
    }
}

pub(super) fn open_regular_at(
    dir: &File,
    name: &str,
    display_path: &Path,
    flags: std::os::raw::c_int,
) -> Result<File, StoreError> {
    let file = posix::open_at(dir, name, flags | posix::O_NONBLOCK)
        .map_err(|err| posix::map_err(err, display_path))?;
    if !file.metadata()?.is_file() {
        return Err(non_regular_error(display_path));
    }
    Ok(file)
}

pub(super) fn open_manifest_at(run_dir_fd: &File, run_dir: &Path) -> Result<File, StoreError> {
    let path = run_dir.join(MANIFEST_FILE);
    match posix::open_at(
        run_dir_fd,
        MANIFEST_FILE,
        posix::O_RDONLY | posix::O_NONBLOCK,
    ) {
        Ok(file) if file.metadata()?.is_file() => Ok(file),
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(posix::map_err(err, &path)),
        Ok(_) | Err(_) => Err(StoreError::Damaged {
            journal: path,
            damage: Damage::MissingManifest,
        }),
    }
}

pub(super) fn reject_symlink_child(
    run_dir_fd: &File,
    run_dir: &Path,
    name: &str,
) -> Result<(), StoreError> {
    let path = run_dir.join(name);
    match posix::open_at(run_dir_fd, name, posix::O_RDONLY | posix::O_NONBLOCK) {
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(posix::map_err(err, &path)),
    }
}

pub(super) fn open_create_lock(lock_path: &Path) -> Result<File, StoreError> {
    let file = open_lock_exclusive(lock_path)?;
    file.lock()?;
    Ok(file)
}

pub(in crate::ports) fn open_or_create_lock_at(
    run_dir_fd: &File,
    lock_path: &Path,
) -> Result<File, StoreError> {
    match open_regular_at(
        run_dir_fd,
        LOCK_FILE,
        lock_path,
        posix::O_RDWR | posix::O_CREAT | posix::O_EXCL,
    ) {
        Ok(file) => Ok(file),
        Err(StoreError::Io(err)) if err.kind() == io::ErrorKind::AlreadyExists => {
            open_regular_at(run_dir_fd, LOCK_FILE, lock_path, posix::O_RDWR)
        }
        Err(err) => Err(err),
    }
}

fn open_exclusive_run_lock(
    run_dir_fd: &File,
    run_dir: &Path,
    lock_path: &Path,
) -> Result<RunLock, StoreError> {
    match open_regular_at(run_dir_fd, LOCK_FILE, lock_path, posix::O_RDWR) {
        Ok(primary) => {
            primary.lock()?;
            Ok(RunLock {
                _primary: primary,
                _fallback: None,
            })
        }
        Err(StoreError::Io(err)) if err.kind() == io::ErrorKind::NotFound => {
            // Legacy run directory without `.lock`: serialize against readers
            // holding `lock_shared()` on `manifest.json` before creating `.lock`
            // and keep that lock held across creating `.lock` + appending.
            let fallback = open_manifest_at(run_dir_fd, run_dir)?;
            fallback.lock()?;
            let primary = open_or_create_lock_at(run_dir_fd, lock_path)?;
            primary.lock()?;
            Ok(RunLock {
                _primary: primary,
                _fallback: Some(fallback),
            })
        }
        Err(err) => Err(err),
    }
}

pub(super) fn open_lock_at(
    run_dir_fd: &File,
    run_dir: &Path,
    exclusive: bool,
) -> Result<RunLock, StoreError> {
    open_lock_at_with(run_dir_fd, run_dir, exclusive, || {})
}

pub(in crate::ports) fn open_lock_at_with(
    run_dir_fd: &File,
    run_dir: &Path,
    exclusive: bool,
    after_manifest_shared: impl FnOnce(),
) -> Result<RunLock, StoreError> {
    let lock_path = run_dir.join(LOCK_FILE);
    if exclusive {
        return open_exclusive_run_lock(run_dir_fd, run_dir, &lock_path);
    }
    match open_regular_at(run_dir_fd, LOCK_FILE, &lock_path, posix::O_RDONLY) {
        Ok(primary) => {
            primary.lock_shared()?;
            Ok(RunLock {
                _primary: primary,
                _fallback: None,
            })
        }
        Err(StoreError::Io(err)) if err.kind() == io::ErrorKind::NotFound => {
            let manifest = open_manifest_at(run_dir_fd, run_dir)?;
            manifest.lock_shared()?;
            after_manifest_shared();
            // Re-check whether `.lock` appeared while acquiring `manifest.json`;
            // if so, drop `manifest.json` and switch to `lock_shared()` on `.lock`
            // so a subsequent writer locking only `.lock` cannot overlap this read.
            match open_regular_at(run_dir_fd, LOCK_FILE, &lock_path, posix::O_RDONLY) {
                Ok(lock_file) => {
                    drop(manifest);
                    lock_file.lock_shared()?;
                    Ok(RunLock {
                        _primary: lock_file,
                        _fallback: None,
                    })
                }
                Err(StoreError::Io(err)) if err.kind() == io::ErrorKind::NotFound => Ok(RunLock {
                    _primary: manifest,
                    _fallback: None,
                }),
                Err(err) => Err(err),
            }
        }
        Err(err) => Err(err),
    }
}
