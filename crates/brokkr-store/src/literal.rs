//! One literal identity for every path the store is handed (decision 0100
//! ruling 3; #954). The bundled SQLite is built with `SQLITE_USE_URI`, so
//! any name it opens that begins `file:` is read as a URI, whatever the
//! connection's flags: `--db 'file:victim?x=1'` opened `victim`, and
//! `--to 'file:victim?x=1'` wrote a snapshot over it, outside the path that
//! was checked and shown. An absolute path never begins with `file:`, so
//! every open of a journal and every backup and restore binds its paths
//! here before any SQLite or filesystem call, and each check and each write
//! then names the same file. Messages keep the path the operator gave.

use std::fs::{File, Metadata};
use std::io;
use std::mem::ManuallyDrop;
use std::os::raw::{c_int, c_void};
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::FromRawFd;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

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

/// Inode identity `(dev, ino)` of a single-link regular SQLite file observed
/// before SQLite opens it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileIdentity {
    dev: u64,
    ino: u64,
}

/// Prefix of SQLite's bundled `unixFile` struct (`sqlite3.c`), identical on
/// Linux and macOS, used strictly to borrow SQLite's live descriptor for
/// `fstat` without opening or closing a second descriptor on the inode.
#[repr(C)]
struct SqliteUnixFilePrefix {
    p_method: *const c_void,
    p_vfs: *mut rusqlite::ffi::sqlite3_vfs,
    p_inode: *mut c_void,
    fd: c_int,
}

/// Enforce the single-link rule (`st_nlink <= 1`) on `meta` for a regular
/// SQLite file (decision 0156 ruling 7; one home per decision 0071 ruling 5).
fn check_single_link_meta(
    meta: &Metadata,
    display: &Path,
) -> Result<Option<FileIdentity>, StoreError> {
    if !meta.is_file() {
        return Ok(None);
    }
    let links = meta.nlink();
    if links > 1 {
        return Err(StoreError::HardLinkRefused {
            path: display.to_path_buf(),
            links,
        });
    }
    Ok(Some(FileIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
    }))
}

/// Probe `path` with `stat(2)` — opening and closing no descriptor so live
/// SQLite POSIX record locks on the inode are never disturbed — and refuse any
/// regular file with `st_nlink > 1` or any non-`NotFound` error (fail closed).
pub(crate) fn probe_sqlite_path(
    path: &Path,
    display: &Path,
) -> Result<Option<FileIdentity>, StoreError> {
    match std::fs::metadata(path) {
        Ok(meta) => check_single_link_meta(&meta, display),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(StoreError::Io(err)),
    }
}

/// Refuse a regular SQLite journal file that has more than one hard link
/// (`st_nlink > 1`) or cannot be probed (for example, `EACCES` or `ENOTDIR`),
/// without opening or closing a second file descriptor on the inode (decision
/// 0156 ruling 7).
pub fn reject_hard_linked_sqlite(path: &Path, display: &Path) -> Result<(), StoreError> {
    let _ = probe_sqlite_path(path, display)?;
    Ok(())
}

/// Inspect the inode SQLite actually opened for `"main"` via `fstat` on
/// SQLite's own file descriptor, without opening or closing a second
/// descriptor.
fn sqlite_main_metadata(conn: &Connection) -> Result<Metadata, StoreError> {
    let mut p_file: *mut rusqlite::ffi::sqlite3_file = std::ptr::null_mut();
    // SAFETY: `conn.handle()` is a live `sqlite3*` for `&conn`; bundled SQLite
    // on Linux/macOS uses the `unix` VFS whose `sqlite3_file` begins with
    // `SqliteUnixFilePrefix`. Unreachable null/VFS error arms are omitted for
    // exact coverage (decision 0071 ruling 9) and pinned by the removal-control
    // test `literal::tests::sqlite_main_metadata_matches_opened_file_inode`.
    let raw_fd = unsafe {
        let _ = rusqlite::ffi::sqlite3_file_control(
            conn.handle(),
            c"main".as_ptr(),
            rusqlite::ffi::SQLITE_FCNTL_FILE_POINTER,
            (&mut p_file as *mut *mut rusqlite::ffi::sqlite3_file).cast(),
        );
        (*p_file.cast::<SqliteUnixFilePrefix>()).fd
    };
    // SAFETY: `raw_fd` is SQLite's live open descriptor; `ManuallyDrop` borrows
    // it solely for `fstat` (`File::metadata`) and never closes it.
    let borrowed = ManuallyDrop::new(unsafe { File::from_raw_fd(raw_fd) });
    borrowed.metadata().map_err(StoreError::Io)
}

/// Open a SQLite connection via `open_conn`, refusing both pre-existing hard
/// links and any same-user rename race between the pre-probe and SQLite's open
/// by `fstat`ing SQLite's own descriptor and confirming `st_nlink == 1` and
/// matching `(dev, ino)` (decision 0156 ruling 7).
pub(crate) fn open_sqlite_verified(
    bound: &Path,
    display: &Path,
    open_conn: impl FnOnce() -> Result<Connection, rusqlite::Error>,
) -> Result<Connection, StoreError> {
    let pre = match probe_sqlite_path(bound, display) {
        Ok(id) => id,
        Err(err @ StoreError::HardLinkRefused { .. }) => return Err(err),
        Err(probe_err) => {
            let _conn = open_conn().map_err(|error| as_given(error, display, bound))?;
            return Err(probe_err);
        }
    };
    let conn = open_conn().map_err(|error| as_given(error, display, bound))?;
    let opened_meta = sqlite_main_metadata(&conn)?;
    let opened = check_single_link_meta(&opened_meta, display)?;
    if let Some(expected) = pre {
        if opened != Some(expected) {
            return Err(StoreError::Io(io::Error::other(format!(
                "refusing SQLite journal '{}': file changed identity while opening",
                display.display()
            ))));
        }
    }
    Ok(conn)
}

#[cfg(test)]
mod tests;
