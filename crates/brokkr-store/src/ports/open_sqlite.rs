//! Symlink-refusing standalone SQLite open and read-only inspection helpers
//! shared by [`super::SqliteProjectionStore`] and [`super::SqliteCoordinationStore`].

use std::fs::Metadata;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use super::{normalize_storage_path, reject_symlink, reject_symlink_path, sqlite_sidecar_path};
use crate::{ensure_wal, literal, patiently, StoreError, BUSY_TIMEOUT};

pub(super) fn reject_non_regular_file(path: &Path) -> Result<Option<Metadata>, StoreError> {
    let meta = reject_symlink_path(path)?;
    if let Some(ref found) = meta {
        if !found.is_file() {
            return Err(StoreError::InvalidPath(path.to_path_buf()));
        }
    }
    Ok(meta)
}

fn open_standalone_sqlite_inner(
    path: &Path,
    migrate_op: &'static str,
    inspect_existing: &dyn Fn(&Connection, &Path) -> Result<(), StoreError>,
) -> Result<(Connection, PathBuf), StoreError> {
    let normalized = normalize_storage_path(path)?;
    let _ = reject_non_regular_file(&normalized)?;
    let _ = reject_symlink(&sqlite_sidecar_path(&normalized, "-wal"))?;
    let _ = reject_symlink(&sqlite_sidecar_path(&normalized, "-shm"))?;
    let parent = normalized
        .parent()
        .expect("non-root regular file path has a parent");
    std::fs::create_dir_all(parent)?;
    let _ = reject_non_regular_file(&normalized)?;
    literal::reject_hard_linked_sqlite(&normalized, path)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(&normalized, flags)
        .map_err(|e| literal::as_given(e, path, &normalized))?;
    literal::reject_hard_linked_sqlite(&normalized, path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    patiently(migrate_op, BUSY_TIMEOUT, &normalized, || {
        let tx = Transaction::new_unchecked(&conn, TransactionBehavior::Deferred)?;
        inspect_existing(&tx, &normalized)?;
        tx.commit()?;
        Ok(())
    })?;
    ensure_wal(&conn, &normalized)?;
    Ok((conn, normalized))
}

pub(crate) fn open_standalone_sqlite(
    path: &Path,
    migrate_op: &'static str,
    inspect_existing: impl Fn(&Connection, &Path) -> Result<(), StoreError>,
) -> Result<(Connection, PathBuf), StoreError> {
    let display_path = normalize_storage_path(path).unwrap_or_else(|_| path.to_path_buf());
    open_standalone_sqlite_inner(path, migrate_op, &inspect_existing)
        .map_err(|err| crate::damage::classified(&display_path, err))
}

pub(super) fn open_standalone_store(
    path: &Path,
    migrate_op: &'static str,
    inspect_existing: impl Fn(&Connection, &Path) -> Result<(), StoreError>,
    configure: impl FnOnce(&Connection) -> Result<(), StoreError>,
    ensure_schema: impl Fn(&Connection, &Path) -> Result<(), StoreError>,
) -> Result<(Connection, PathBuf), StoreError> {
    let (conn, normalized) = open_standalone_sqlite(path, migrate_op, inspect_existing)?;
    configure(&conn)?;
    patiently(migrate_op, BUSY_TIMEOUT, &normalized, || {
        ensure_schema(&conn, &normalized)
    })?;
    Ok((conn, normalized))
}

/// Read a standalone store's database as it stands, writing nothing: in one
/// deferred transaction, `inspect` reads the schema state and `f` reads over
/// it.
pub(super) fn read_only_store<S, T>(
    normalized: &Path,
    op: &'static str,
    inspect: fn(&Connection, &Path) -> Result<S, StoreError>,
    mut f: impl FnMut(&Transaction<'_>, S) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let _ = reject_non_regular_file(normalized)?;
    let _ = reject_symlink(&sqlite_sidecar_path(normalized, "-wal"))?;
    let _ = reject_symlink(&sqlite_sidecar_path(normalized, "-shm"))?;
    crate::untouched::read_connection_untouched(normalized, |conn| {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        patiently(op, BUSY_TIMEOUT, normalized, || {
            let tx = Transaction::new_unchecked(&conn, TransactionBehavior::Deferred)?;
            let state = inspect(&tx, normalized)?;
            let out = f(&tx, state)?;
            tx.commit()?;
            Ok(out)
        })
    })
}
