//! One literal identity for every path the store is handed (decision 0100
//! ruling 3; #954). The bundled SQLite is built with `SQLITE_USE_URI`, so
//! any name it opens that begins `file:` is read as a URI, whatever the
//! connection's flags: `--db 'file:victim?x=1'` opened `victim`, and
//! `--to 'file:victim?x=1'` wrote a snapshot over it, outside the path that
//! was checked and shown. An absolute path never begins with `file:`, so
//! every open of a journal and every backup and restore binds its paths
//! here before any SQLite or filesystem call, and each check and each write
//! then names the same file. Messages keep the path the operator gave.

use std::fs::OpenOptions;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::StoreError;

/// `path` made absolute against the current directory, without touching
/// the filesystem; an empty path is refused as its I/O error.
pub(crate) fn literal(path: &Path) -> std::io::Result<PathBuf> {
    std::path::absolute(path)
}

/// [`literal`], for a journal SQLite is about to open: a path holding a nul
/// byte is refused at the nul in the path as given, and a path that cannot
/// be bound, an empty one or a relative one under a working directory that
/// is gone, is refused as SQLite's own invalid path, before SQLite sees it.
pub(crate) fn journal(path: &Path) -> Result<PathBuf, rusqlite::Error> {
    std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    literal(path)
        .ok()
        .ok_or(rusqlite::Error::InvalidPath(path.to_path_buf()))
}

/// `error` from SQLite's open of `bound`, the [`journal`] of `given`, with
/// the bound path its diagnostic names shown as `given`, so a refusal to
/// open names the path the operator gave. Any other error passes as it is.
pub(crate) fn as_given(error: rusqlite::Error, given: &Path, bound: &Path) -> rusqlite::Error {
    match error {
        rusqlite::Error::SqliteFailure(code, Some(message)) => {
            let shown = message.replace(&*bound.to_string_lossy(), &given.to_string_lossy());
            rusqlite::Error::SqliteFailure(code, Some(shown))
        }
        error => error,
    }
}

/// Refuse a regular SQLite journal file that has more than one hard link
/// (`st_nlink > 1`), checking `fstat` on the opened descriptor rather than
/// only on the path (decision 0156 ruling 7).
pub fn reject_hard_linked_sqlite(path: &Path, display: &Path) -> Result<(), StoreError> {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(crate::ports::O_NONBLOCK)
        .open(path)
    else {
        return Ok(());
    };
    let meta = file.metadata()?;
    if meta.is_file() && meta.nlink() > 1 {
        return Err(StoreError::HardLinkRefused {
            path: display.to_path_buf(),
            links: meta.nlink(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
