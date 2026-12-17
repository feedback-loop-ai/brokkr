//! Storage path normalization, symlink refusal, SQLite sidecar naming, and
//! directory fsync helpers shared across filesystem and SQLite port adapters.

use std::ffi::{CString, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::StoreError;

/// Lexically normalize an already-absolute path by dropping `.` and trailing
/// separators and resolving `..` segments without touching the filesystem.
pub(crate) fn lexically_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Validate that `path` is non-empty and free of NUL bytes, make it absolute
/// against the current directory, and lexically normalize it before any
/// symlink check, sidecar check, or filesystem mutation.
pub fn normalize_storage_path(path: &Path) -> Result<PathBuf, StoreError> {
    if path.as_os_str().is_empty() || CString::new(path.as_os_str().as_encoded_bytes()).is_err() {
        return Err(StoreError::InvalidPath(path.to_path_buf()));
    }
    let abs = std::path::absolute(path)?;
    Ok(lexically_normalize(&abs))
}

/// Inspect `path` without following symlinks, refusing any symlink with
/// [`StoreError::SymlinkRefused`] and returning `Ok(None)` when absent.
pub fn reject_symlink(path: &Path) -> Result<Option<Metadata>, StoreError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(StoreError::SymlinkRefused(path.to_path_buf()))
        }
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(StoreError::Io(err)),
    }
}

/// Walk every existing prefix of a normalized `path` from root to leaf,
/// refusing any symlink ancestor or leaf with [`StoreError::SymlinkRefused`].
pub fn reject_symlink_path(path: &Path) -> Result<Option<Metadata>, StoreError> {
    let mut ancestors: Vec<&Path> = path.ancestors().collect();
    ancestors.reverse();
    let mut leaf = None;
    for ancestor in ancestors {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let is_leaf = ancestor == path;
        if !is_leaf && ancestor == Path::new("/") {
            continue;
        }
        #[cfg(target_os = "macos")]
        if !is_leaf && matches!(ancestor.to_str(), Some("/tmp" | "/var" | "/etc")) {
            continue;
        }
        match reject_symlink(ancestor)? {
            Some(meta) => {
                if is_leaf {
                    leaf = Some(meta);
                }
            }
            None => break,
        }
    }
    Ok(leaf)
}

/// Append a SQLite sidecar suffix (`"-wal"`, `"-shm"`) to `path`.
pub fn sqlite_sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut raw = OsString::from(path.as_os_str());
    raw.push(suffix);
    PathBuf::from(raw)
}

/// fsync a directory so published directory entries survive power loss.
/// macOS answers `EINVAL` for directory fsync; on Linux `EINVAL` is never
/// suppressed.
pub(crate) fn sync_dir_result(res: io::Result<()>) -> io::Result<()> {
    match res {
        Ok(()) => Ok(()),
        #[cfg(target_os = "macos")]
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => Ok(()),
        Err(error) => Err(error),
    }
}

pub fn sync_dir(dir: &Path) -> io::Result<()> {
    sync_dir_result(File::open(dir).and_then(|file| file.sync_all()))
}
