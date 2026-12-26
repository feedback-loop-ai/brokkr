//! The one home binds a journal's path before SQLite reads it (#954).

use std::path::{Path, PathBuf};

use super::journal;
use crate::{Store, StoreError};

/// A relative name that SQLite would read as a URI is bound to the literal
/// file of that name in the working directory, and an absolute path is
/// left as it was given.
#[test]
fn a_uri_shaped_name_is_bound_to_the_literal_file_of_that_name() {
    let here = std::env::current_dir().unwrap();
    let named = Path::new("file:other.db?mode=rwc");
    assert_eq!(journal(named).unwrap(), here.join(named));
    assert_eq!(
        journal(&here.join("forge.db")).unwrap(),
        here.join("forge.db")
    );
}

/// The bundled SQLite carries the WAL-reset fix (3.51.3+, #1000) and is
/// compiled with `SQLITE_USE_URI`, which makes this module's literal-path
/// binding load-bearing (#954).
#[test]
fn bundled_sqlite_carries_wal_reset_fix_and_use_uri() {
    assert!(
        rusqlite::version_number() >= 3_051_003,
        "bundled SQLite {} predates the 3.51.3 WAL-reset fix (#1000)",
        rusqlite::version()
    );
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let mut statement = conn.prepare("PRAGMA compile_options").unwrap();
    let options: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        options.iter().any(|opt| opt == "USE_URI"),
        "bundled SQLite missing USE_URI compile option: {options:?}"
    );
}

/// An empty path names no file: both opens refuse it as SQLite's invalid
/// path before SQLite sees it, where SQLite would have opened a private
/// temporary database for the writer.
#[test]
fn an_empty_path_is_refused_by_both_opens() {
    for opened in [
        Store::open(Path::new("")),
        Store::open_read_only(Path::new("")),
    ] {
        match opened.err() {
            Some(StoreError::Sqlite(rusqlite::Error::InvalidPath(path))) => {
                assert_eq!(path, PathBuf::new());
            }
            other => panic!("not refused as an invalid path: {other:?}"),
        }
    }
}

/// SQLite's cannot-open diagnostic naming `path`, the one text this module
/// pins.
fn cannot_open(path: &Path) -> String {
    format!("unable to open database file: {}", path.display())
}

/// SQLite's diagnostic names the absolute path it was handed; it is shown
/// as the path the operator gave, and its code is kept.
#[test]
fn a_diagnostic_naming_the_bound_path_names_the_path_as_given() {
    let code = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN);
    let bound = Path::new("/work/blocked/journal.db");
    let given = Path::new("blocked/journal.db");
    let shown = super::as_given(
        rusqlite::Error::SqliteFailure(code, Some(cannot_open(bound))),
        given,
        bound,
    );
    assert_eq!(
        shown,
        rusqlite::Error::SqliteFailure(code, Some(cannot_open(given)))
    );
}

/// An error that carries no SQLite diagnostic passes as it is, even when
/// it names the bound path.
#[test]
fn an_error_without_a_diagnostic_passes_as_it_is() {
    let bound = Path::new("/work/blocked/journal.db");
    let given = Path::new("blocked/journal.db");
    let shown = super::as_given(
        rusqlite::Error::InvalidPath(bound.to_path_buf()),
        given,
        bound,
    );
    assert_eq!(shown, rusqlite::Error::InvalidPath(bound.to_path_buf()));
}

/// Both opens refuse a journal they cannot open as SQLite's cannot-open,
/// naming the path: the writer's parent is a file, so no directory is
/// made, and the reader finds no file.
#[test]
fn a_journal_that_cannot_be_opened_is_refused_as_cannot_open() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("blocked"), "").unwrap();
    let given = dir.path().join("blocked/journal.db");
    for opened in [Store::open(&given), Store::open_read_only(&given)] {
        match opened.err() {
            Some(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::CannotOpen,
                    ..
                },
                Some(message),
            ))) => assert_eq!(message, cannot_open(&given)),
            other => panic!("not refused as cannot-open: {other:?}"),
        }
    }
}

/// A path holding a nul byte is refused before it is bound or SQLite sees
/// it, at the nul in the path as given.
#[test]
fn a_nul_byte_is_refused_at_its_place_in_the_path_as_given() {
    for opened in [
        Store::open(Path::new("nul\0byte")),
        Store::open_read_only(Path::new("nul\0byte")),
    ] {
        match opened.err() {
            Some(StoreError::Sqlite(rusqlite::Error::NulError(nul))) => {
                assert_eq!(nul.nul_position(), 3);
            }
            other => panic!("not refused as a nul byte: {other:?}"),
        }
    }
}

/// Every SQLite open and cooldown-lock acquisition refuses a hard-linked file
/// (`st_nlink > 1`) by name, naming SQLite's per-name WAL corruption risk
/// (decision 0156 ruling 7).
#[test]
fn hard_linked_sqlite_journals_are_refused_by_every_open_and_lock() {
    use crate::ports::{CoordinationStore, SqliteCoordinationStore, SqliteProjectionStore};

    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("journal.db");
    let alias = dir.path().join("archive.db");
    drop(Store::open(&journal).unwrap());
    std::fs::hard_link(&journal, &alias).unwrap();

    for target in [&journal, &alias] {
        for err in [
            Store::open(target).err().expect("open refused"),
            Store::open_read_only(target)
                .err()
                .expect("open_read_only refused"),
            Store::read_untouched(target, std::time::Duration::from_secs(1), |_| {
                Ok::<_, StoreError>(())
            })
            .unwrap_err(),
        ] {
            let msg = err.to_string();
            assert!(
                matches!(err, StoreError::HardLinkRefused { ref path, links: 2 } if path == target),
                "expected HardLinkRefused for {target:?}, got {err:?}"
            );
            assert!(msg.contains("WAL") && msg.contains("corrupt"), "{msg}");
        }
    }

    let proj = dir.path().join("index.db");
    let proj_alias = dir.path().join("index-alias.db");
    drop(SqliteProjectionStore::open(&proj).unwrap());
    std::fs::hard_link(&proj, &proj_alias).unwrap();
    assert!(matches!(
        SqliteProjectionStore::open(&proj_alias),
        Err(StoreError::HardLinkRefused { ref path, links: 2 }) if path == &proj_alias
    ));

    let coord_path = dir.path().join("queue.db");
    let coord_alias = dir.path().join("queue-alias.db");
    let coord = SqliteCoordinationStore::open(&coord_path).unwrap();
    coord.mark_cooldown_pending("r1", 1).unwrap();
    std::fs::hard_link(&coord_path, &coord_alias).unwrap();
    assert!(matches!(
        SqliteCoordinationStore::open(&coord_alias),
        Err(StoreError::HardLinkRefused { ref path, links: 2 }) if path == &coord_alias
    ));
    assert!(matches!(
        coord.lock_cooldown_append(),
        Err(StoreError::HardLinkRefused { ref path, links: 2 }) if path == &coord_path
    ));
    assert!(matches!(
        coord.sync_pending_cooldowns(&mut |_, _| Ok(Vec::new())),
        Err(StoreError::HardLinkRefused { ref path, links: 2 }) if path == &coord_path
    ));
    // Directories and missing paths are not regular SQLite files and pass.
    super::reject_hard_linked_sqlite(dir.path(), dir.path()).unwrap();
    let absent = dir.path().join("absent.db");
    super::reject_hard_linked_sqlite(&absent, &absent).unwrap();
    assert!(StoreError::LockLost
        .to_string()
        .contains("lock session was lost"));
}

/// Removal-control test for `sqlite_main_metadata` (decision 0071 ruling 9):
/// verifies bundled SQLite's `unix` VFS exposes `SQLITE_FCNTL_FILE_POINTER`,
/// `SQLITE_FCNTL_VFS_POINTER`, and `SqliteUnixFilePrefix::fd` matching the
/// opened file's `(dev, ino, nlink)` on both standard and `immutable=1` opens.
#[test]
fn sqlite_main_metadata_matches_opened_file_inode() {
    use std::ffi::CStr;
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("journal.db");
    let store = Store::open(&path).unwrap();
    let expected = std::fs::metadata(&path).unwrap();
    assert_eq!(
        store.main_identity().unwrap(),
        (expected.dev(), expected.ino())
    );
    drop(store);

    for conn in [
        rusqlite::Connection::open(&path).unwrap(),
        rusqlite::Connection::open_with_flags(
            format!("file:{}?mode=ro&immutable=1", path.display()),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .unwrap(),
    ] {
        let mut p_file: *mut rusqlite::ffi::sqlite3_file = std::ptr::null_mut();
        let mut p_vfs: *mut rusqlite::ffi::sqlite3_vfs = std::ptr::null_mut();
        // SAFETY: inspecting live `conn` handles to bind bundled SQLite layout.
        unsafe {
            let rc_file = rusqlite::ffi::sqlite3_file_control(
                conn.handle(),
                c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_FILE_POINTER,
                (&mut p_file as *mut *mut rusqlite::ffi::sqlite3_file).cast(),
            );
            let rc_vfs = rusqlite::ffi::sqlite3_file_control(
                conn.handle(),
                c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_VFS_POINTER,
                (&mut p_vfs as *mut *mut rusqlite::ffi::sqlite3_vfs).cast(),
            );
            assert_eq!(rc_file, rusqlite::ffi::SQLITE_OK);
            assert_eq!(rc_vfs, rusqlite::ffi::SQLITE_OK);
            assert!(!p_file.is_null());
            assert!(!p_vfs.is_null());
            let name = CStr::from_ptr((*p_vfs).zName).to_bytes();
            assert!(name.starts_with(b"unix"), "unexpected VFS: {name:?}");
            let prefix = &*p_file.cast::<super::SqliteUnixFilePrefix>();
            assert!(!prefix.p_method.is_null());
            assert_eq!(prefix.p_vfs, p_vfs);
            assert!(prefix.fd >= 0);
        }
        let meta = super::sqlite_main_metadata(&conn).unwrap();
        assert_eq!(
            (meta.dev(), meta.ino(), meta.nlink()),
            (expected.dev(), expected.ino(), expected.nlink())
        );
    }
}

/// A same-user rename swapping a hard-linked or different inode into place
/// between the pre-open probe and SQLite's open — even if swapped back right
/// after open — is refused via `fstat` on SQLite's own opened descriptor.
#[test]
fn rename_swap_between_probe_and_open_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("journal.db");
    let backup = dir.path().join("backup.db");
    let hard = dir.path().join("hard.db");
    let hard_alias = dir.path().join("hard-alias.db");
    let other = dir.path().join("other.db");

    drop(Store::open(&journal).unwrap());
    drop(Store::open(&hard).unwrap());
    std::fs::hard_link(&hard, &hard_alias).unwrap();
    drop(Store::open(&other).unwrap());

    // Swap in a 2-link inode for SQLite's open, then immediately swap the
    // original 1-link inode back before `open_sqlite_verified` checks post-open.
    let err = super::open_sqlite_verified(&journal, &journal, || {
        std::fs::rename(&journal, &backup).unwrap();
        std::fs::rename(&hard, &journal).unwrap();
        let conn = rusqlite::Connection::open(&journal);
        std::fs::rename(&journal, &hard).unwrap();
        std::fs::rename(&backup, &journal).unwrap();
        conn
    })
    .unwrap_err();
    assert!(
        matches!(err, StoreError::HardLinkRefused { ref path, links: 2 } if path == &journal),
        "expected HardLinkRefused on hard-link swap, got {err:?}"
    );

    // Swap in a different 1-link inode between probe and open.
    let err = super::open_sqlite_verified(&journal, &journal, || {
        std::fs::rename(&journal, &backup).unwrap();
        std::fs::rename(&other, &journal).unwrap();
        let conn = rusqlite::Connection::open(&journal);
        std::fs::rename(&journal, &other).unwrap();
        std::fs::rename(&backup, &journal).unwrap();
        conn
    })
    .unwrap_err();
    assert!(
        matches!(err, StoreError::JournalIdentityChanged(ref path) if path == &journal),
        "expected identity mismatch refusal, got {err:?}"
    );

    // Unprobeable path (ENOTDIR) refuses fail-closed even if `open_conn` succeeds.
    let file_parent = dir.path().join("not-a-dir");
    std::fs::write(&file_parent, "").unwrap();
    let impossible = file_parent.join("journal.db");
    let err = super::open_sqlite_verified(&impossible, &impossible, || {
        rusqlite::Connection::open(&journal)
    })
    .unwrap_err();
    assert!(
        matches!(err, StoreError::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::NotADirectory),
        "expected fail-closed ENOTDIR refusal, got {err:?}"
    );
}

/// Hard-link probing fails closed on unreadable (`EACCES`) journals and never
/// opens/closes a second descriptor on an inode where this process holds live
/// SQLite POSIX record locks.
#[test]
fn hard_link_probe_fails_closed_on_eacces_and_preserves_posix_locks() {
    use std::os::unix::fs::PermissionsExt;

    const CHILD_ENV: &str = "BROKKR_TEST_SQLITE_POSIX_LOCK_CHILD";
    if let Some(path) = std::env::var_os(CHILD_ENV) {
        assert!(
            crate::test_support::write_refused_busy(std::path::Path::new(&path)),
            "expected SQLITE_BUSY from parent's live POSIX lock"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();

    // EACCES case 1: mode 0000 hard-linked file inside a readable dir.
    let unreadable = dir.path().join("unreadable.db");
    let unreadable_alias = dir.path().join("unreadable-alias.db");
    drop(Store::open(&unreadable).unwrap());
    std::fs::hard_link(&unreadable, &unreadable_alias).unwrap();
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
    let res_file = super::reject_hard_linked_sqlite(&unreadable, &unreadable);
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        matches!(res_file, Err(StoreError::HardLinkRefused { links: 2, .. })),
        "expected HardLinkRefused on mode-0000 hard-linked file, got {res_file:?}"
    );

    // EACCES case 2: mode 0000 parent directory makes stat fail with EACCES.
    let locked_dir = dir.path().join("no-search");
    std::fs::create_dir(&locked_dir).unwrap();
    let hidden = locked_dir.join("hidden.db");
    let hidden_alias = dir.path().join("hidden-alias.db");
    drop(Store::open(&hidden).unwrap());
    std::fs::hard_link(&hidden, &hidden_alias).unwrap();
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let res_dir = super::reject_hard_linked_sqlite(&hidden, &hidden);
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(res_dir, Err(StoreError::Io(ref e)) if e.kind() == std::io::ErrorKind::PermissionDenied),
        "expected PermissionDenied on unreadable parent dir, got {res_dir:?}"
    );

    // Live SQLite POSIX record lock preservation on Linux: hold BEGIN IMMEDIATE
    // on a rollback-mode DB, probe + open_read_only, then confirm from a child
    // process that this process's POSIX lock is still held.
    let rollback_db = dir.path().join("rollback.db");
    {
        let mut conn = crate::test_support::rollback_journal(&rollback_db);
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        super::reject_hard_linked_sqlite(&rollback_db, &rollback_db).unwrap();
        let ro = super::open_sqlite_verified(&rollback_db, &rollback_db, || {
            rusqlite::Connection::open_with_flags(
                &rollback_db,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
        })
        .unwrap();
        drop(ro);

        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("literal::tests::hard_link_probe_fails_closed_on_eacces_and_preserves_posix_locks")
            .arg("--nocapture")
            .env(CHILD_ENV, &rollback_db)
            .status()
            .unwrap();
        assert!(
            status.success(),
            "child acquired conflicting write lock: parent's POSIX record lock was dropped"
        );
        drop(tx);
    }
    assert!(!crate::test_support::write_refused_busy(&rollback_db));

    assert!(StoreError::CommitIndeterminate("timeout".into())
        .to_string()
        .contains("indeterminate"));
    let plain_lock = crate::ports::PortLock::new(|| {});
    assert!(plain_lock.liveness_probe().is_none());
    assert!(!plain_lock.set_peer_guard(None));
    let checked_lock = crate::ports::PortLock::checked(|| {}, || true);
    let probe = checked_lock.liveness_probe().unwrap();
    assert!(probe.is_held());
    let hooked = crate::ports::PortLock::checked(|| {}, || true).with_co_guard_hook(|_| {});
    assert!(hooked.set_peer_guard(Some(probe)));
}

#[test]
fn sqlite_descriptor_unlinked_during_open_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unlinked.db");
    drop(rusqlite::Connection::open(&path).unwrap());
    let refused = super::open_sqlite_verified(&path, &path, || {
        let conn = rusqlite::Connection::open(&path)?;
        std::fs::remove_file(&path).unwrap();
        Ok(conn)
    });
    assert!(matches!(
        refused,
        Err(StoreError::HardLinkRefused { links: 0, .. })
    ));
}
