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

/// Enforce the single-link rule on a regular SQLite file (0156 R7).
fn check_single_link_meta(meta: &Metadata, display: &Path) -> Result<(), StoreError> {
    let links = meta.nlink();
    if links != 1 {
        return Err(StoreError::HardLinkRefused {
            path: display.to_path_buf(),
            links,
        });
    }
    Ok(())
}

fn identity(meta: &Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

/// Return the `(dev, ino)` identity of the file SQLite opened for `"main"` via
/// `fstat` on SQLite's live descriptor (0156 R7).
pub(crate) fn main_identity(conn: &Connection) -> Result<(u64, u64), StoreError> {
    sqlite_main_metadata(conn).map(|meta| identity(&meta))
}

/// Obtain the identity for a local lock root. Verify that a regular journal
/// has one link and is readable without opening a second journal descriptor,
/// which could release SQLite's POSIX record locks on close (0156 R7).
pub fn probe_sqlite_path(path: &Path, display: &Path) -> Result<Option<(u64, u64)>, StoreError> {
    match std::fs::metadata(path) {
        Ok(meta) => {
            if meta.is_file() {
                check_single_link_meta(&meta, display)?;
                use rustix::fs::{accessat, Access, AtFlags, CWD};
                accessat(CWD, path, Access::READ_OK, AtFlags::EACCESS).map_err(io::Error::from)?;
            }
            Ok(Some(identity(&meta)))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(StoreError::Io(err)),
    }
}

/// Refuse a regular SQLite journal file that has more than one hard link
/// or cannot be probed without disturbing SQLite's file locks (0156 R7).
pub fn reject_hard_linked_sqlite(path: &Path, display: &Path) -> Result<(), StoreError> {
    probe_sqlite_path(path, display).map(|_| ())
}

/// Inspect the inode SQLite actually opened for `"main"` via `fstat` on
/// SQLite's own file descriptor, without opening or closing a second
/// descriptor.
fn sqlite_main_metadata(conn: &Connection) -> Result<Metadata, StoreError> {
    // SAFETY: sqlite_main_file borrows the bundled Unix VFS's live file.
    let raw_fd = unsafe { (*sqlite_main_file(conn).cast::<SqliteUnixFilePrefix>()).fd };
    // SAFETY: `raw_fd` is SQLite's live open descriptor; `ManuallyDrop` borrows
    // it solely for `fstat` (`File::metadata`) and never closes it.
    let borrowed = ManuallyDrop::new(unsafe { File::from_raw_fd(raw_fd) });
    borrowed.metadata().map_err(StoreError::Io)
}

fn sqlite_main_file(conn: &Connection) -> *mut rusqlite::ffi::sqlite3_file {
    let mut p_file: *mut rusqlite::ffi::sqlite3_file = std::ptr::null_mut();
    // SAFETY: `conn.handle()` is a live `sqlite3*` for `&conn`; bundled SQLite
    // on Linux/macOS uses the `unix` VFS whose `sqlite3_file` begins with
    // `SqliteUnixFilePrefix`. Unreachable null/VFS error arms are omitted for
    // exact coverage (decision 0071 ruling 9) and pinned by the removal-control
    // test `literal::tests::sqlite_main_metadata_matches_opened_file_inode`.
    unsafe {
        let _ = rusqlite::ffi::sqlite3_file_control(
            conn.handle(),
            c"main".as_ptr(),
            rusqlite::ffi::SQLITE_FCNTL_FILE_POINTER,
            (&mut p_file as *mut *mut rusqlite::ffi::sqlite3_file).cast(),
        );
    }
    p_file
}

/// Lock the VFS file for an untouched rollback-mode read. The immutable
/// pager leaves it alone, and SQLite's Unix VFS unlocks it on connection close.
pub(crate) fn lock_main_shared(conn: &Connection) -> Result<(), StoreError> {
    let file = sqlite_main_file(conn);
    // SAFETY: this connection owns the live main file on the bundled Unix VFS.
    // Its xLock and xClose pair owns the shared lock for the file's lifetime.
    let result = unsafe {
        let lock = (*(*file).pMethods).xLock.expect("Unix VFS supports xLock");
        lock(file, rusqlite::ffi::SQLITE_LOCK_SHARED)
    };
    if result == rusqlite::ffi::SQLITE_OK {
        Ok(())
    } else {
        Err(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(result), None).into())
    }
}

/// Read the main file header through SQLite's own descriptor. A short read
/// (including an empty or damaged file) does not identify a WAL journal.
pub(crate) fn wal_header(conn: &Connection) -> bool {
    let file = sqlite_main_file(conn);
    let mut header = [0u8; 20];
    // SAFETY: the live SQLite main file has xRead on the bundled Unix VFS.
    // The buffer has the requested length and SQLite borrows it for the call.
    let result = unsafe {
        let read = (*(*file).pMethods).xRead.expect("Unix VFS supports xRead");
        read(file, header.as_mut_ptr().cast(), 20, 0)
    };
    result == rusqlite::ffi::SQLITE_OK
        && header.starts_with(b"SQLite format 3\0")
        && header[18..20] == [2, 2]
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
    let mut conn = open_conn().map_err(|error| as_given(error, display, bound))?;
    let opened_meta = sqlite_main_metadata(&conn)?;
    check_single_link_meta(&opened_meta, display)?;
    if pre.is_some_and(|expected| identity(&opened_meta) != expected) {
        return Err(StoreError::JournalIdentityChanged(display.to_path_buf()));
    }
    crate::commit_guard::install(&mut conn, || true)?;
    Ok(conn)
}

#[cfg(test)]
mod tests;
