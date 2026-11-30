//! Targeted edge-case coverage tests for storage ports, filesystem locking,
//! standalone SQLite schema checks, and idempotent cooldown writes.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use brokkr_core::canonical::ZERO_HASH;
use rusqlite::Connection;
use tempfile::tempdir;

use super::sample_manifest;
use crate::ports::{EventLog, FsEventLog, SqliteCoordinationStore, SqliteProjectionStore};
use crate::{Damage, StoreError};

#[test]
fn coverage_edges_paths_fs_log_and_locks() {
    let dir = tempdir().unwrap();

    // ports.rs: lexically_normalize CurDir, reject_symlink_path relative empty ancestor, open error
    assert_eq!(
        crate::ports::lexically_normalize(Path::new("./a/b/../c")),
        std::path::PathBuf::from("a/c")
    );
    assert!(
        crate::ports::reject_symlink_path(Path::new("nonexistent-rel-path-cov"))
            .unwrap()
            .is_none()
    );
    let ro_parent = dir.path().join("ro-parent");
    fs::create_dir(&ro_parent).unwrap();
    fs::set_permissions(&ro_parent, fs::Permissions::from_mode(0o555)).unwrap();
    let open_err = SqliteProjectionStore::open(ro_parent.join("index.db"));
    fs::set_permissions(&ro_parent, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(open_err.is_err());

    // fs_log.rs: open_at_with root swapped after File::open
    let swap_root = dir.path().join("swap-open-root");
    let moved_swap = dir.path().join("swap-open-moved");
    let decoy_swap = dir.path().join("swap-open-decoy");
    fs::create_dir(&decoy_swap).unwrap();
    let err = FsEventLog::open_at_with(&swap_root, |p| {
        fs::rename(p, &moved_swap).unwrap();
        fs::rename(&decoy_swap, p).unwrap();
    })
    .err()
    .unwrap();
    assert!(matches!(err, StoreError::SymlinkRefused(_)));

    // fs_log.rs: open_lock_exclusive_with non-AlreadyExists error
    let lock_p = dir.path().join("perm.lock");
    let err = crate::ports::fs_log::open_lock_exclusive_with(&lock_p, |_, _| {
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    })
    .unwrap_err();
    assert!(matches!(err, StoreError::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied));

    // fs_log.rs: chmod-000 regular file at run_id (open_dir_at), manifest dir, chmod-000 .lock, list_run_ids
    let root = dir.path().join("edge-runs");
    let log = FsEventLog::open(&root).unwrap();
    let reg_file = root.join("not-a-dir");
    fs::write(&reg_file, b"x").unwrap();
    fs::set_permissions(&reg_file, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(matches!(
        log.head("not-a-dir"),
        Err(StoreError::RunNotFound(_))
    ));
    fs::set_permissions(&reg_file, fs::Permissions::from_mode(0o644)).unwrap();
    fs::remove_file(&reg_file).unwrap();

    fs::create_dir_all(root.join("dir-manifest").join("manifest.json")).unwrap();
    assert!(matches!(
        log.manifest("dir-manifest"),
        Err(StoreError::Damaged {
            damage: Damage::MissingManifest,
            ..
        })
    ));
    fs::remove_dir_all(root.join("dir-manifest")).unwrap();

    log.create_run("r-lock", &sample_manifest("lock")).unwrap();
    let lock_file = root.join("r-lock").join(".lock");
    fs::set_permissions(&lock_file, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(log.read_stream("r-lock", 1).is_err());
    assert!(log.append_envelopes("r-lock", (0, ZERO_HASH), &[]).is_err());
    fs::set_permissions(&lock_file, fs::Permissions::from_mode(0o644)).unwrap();

    // Legacy handoff: chmod-000 `.lock` created during after_manifest_shared
    fs::remove_file(&lock_file).unwrap();
    let run_dir = root.join("r-lock");
    let run_dir_fd = fs::File::open(&run_dir).unwrap();
    let handoff_err = crate::ports::fs_log::open_lock_at_with(&run_dir_fd, &run_dir, false, || {
        fs::write(&lock_file, b"").unwrap();
        fs::set_permissions(&lock_file, fs::Permissions::from_mode(0o000)).unwrap();
    });
    fs::set_permissions(&lock_file, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(handoff_err.is_err());

    // list_run_ids: unreadable run subdir triggers open_at map_err
    let no_access = root.join("r-no-access");
    fs::create_dir(&no_access).unwrap();
    fs::set_permissions(&no_access, fs::Permissions::from_mode(0o000)).unwrap();
    let list_err = log.list_run_ids();
    fs::set_permissions(&no_access, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(list_err.is_err());
}

#[test]
fn coverage_edges_schema_and_projection() {
    let dir = tempdir().unwrap();

    // sqlite_schema.rs: normalize_sql leading whitespace, same-count renamed table, altered SQL
    assert_eq!(
        crate::ports::sqlite_schema::normalize_sql("  CREATE TABLE ( a , b ) ; "),
        "CREATE TABLE (a, b);"
    );
    let renamed_db = dir.path().join("renamed-proj.db");
    let proj = SqliteProjectionStore::open(&renamed_db).unwrap();
    drop(proj);
    let conn = Connection::open(&renamed_db).unwrap();
    conn.execute_batch("DROP TABLE projected_events; CREATE TABLE other_events (x INT);")
        .unwrap();
    drop(conn);
    assert!(matches!(
        SqliteProjectionStore::open(&renamed_db),
        Err(StoreError::ForeignDatabase { .. })
    ));

    let altered_sql_db = dir.path().join("altered-sql-proj.db");
    let proj = SqliteProjectionStore::open(&altered_sql_db).unwrap();
    drop(proj);
    let conn = Connection::open(&altered_sql_db).unwrap();
    conn.execute_batch(
        "DROP INDEX projected_runs_created_idx;
         CREATE INDEX projected_runs_created_idx ON projected_runs (run_id);",
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        SqliteProjectionStore::open(&altered_sql_db),
        Err(StoreError::ForeignDatabase { .. })
    ));

    // sqlite_projection.rs: legacy V1 DB with user_version = 2 is refused
    let v1_uv2 = dir.path().join("legacy-v1-uv2.db");
    let conn = Connection::open(&v1_uv2).unwrap();
    conn.execute_batch(
        "CREATE TABLE projection_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO projection_meta (key, value) VALUES ('projection_schema_version', '1');
         CREATE TABLE projected_runs (
             run_id TEXT PRIMARY KEY,
             feature TEXT NOT NULL,
             created_at TEXT NOT NULL,
             head_seq INTEGER NOT NULL,
             head_hash TEXT NOT NULL
         );
         CREATE INDEX projected_runs_created_idx ON projected_runs (created_at, run_id);
         CREATE TABLE projected_events (
             run_id TEXT NOT NULL,
             seq INTEGER NOT NULL,
             event_type TEXT NOT NULL,
             event_hash TEXT NOT NULL,
             recorded_at TEXT NOT NULL,
             payload TEXT NOT NULL,
             PRIMARY KEY (run_id, seq)
         );
         PRAGMA user_version = 2;",
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        SqliteProjectionStore::open(&v1_uv2),
        Err(StoreError::ForeignDatabase { .. })
    ));
}

#[test]
fn coverage_edges_coordination_and_cooldowns() {
    let dir = tempdir().unwrap();

    // sqlite_coordination.rs: monolith_meta > 0 and wrong queue_schema version
    let mono_meta_db = dir.path().join("coord-mono-meta.db");
    let coord = SqliteCoordinationStore::open(&mono_meta_db).unwrap();
    drop(coord);
    let conn = Connection::open(&mono_meta_db).unwrap();
    conn.execute(
        "INSERT INTO meta (key, value) VALUES ('database_schema', '1')",
        [],
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        SqliteCoordinationStore::open(&mono_meta_db),
        Err(StoreError::ForeignDatabase { .. })
    ));

    let bad_qver_db = dir.path().join("coord-bad-qver.db");
    let coord = SqliteCoordinationStore::open(&bad_qver_db).unwrap();
    drop(coord);
    let conn = Connection::open(&bad_qver_db).unwrap();
    conn.execute(
        "UPDATE meta SET value = '999' WHERE key = 'queue_schema'",
        [],
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        SqliteCoordinationStore::open(&bad_qver_db),
        Err(StoreError::ForeignDatabase { .. })
    ));

    // cooldown.rs active_in_force & cooldown/write.rs insert_idempotent edges
    let v1_conn = Connection::open_in_memory().unwrap();
    v1_conn
        .execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO meta (key, value) VALUES ('queue_schema', '1');",
        )
        .unwrap();
    let coord_v1_path = dir.path().join("coord-v1.db");
    let coord_v1 = SqliteCoordinationStore::open(&coord_v1_path).unwrap();
    Connection::open(&coord_v1_path)
        .unwrap()
        .execute("UPDATE meta SET value = '1' WHERE key = 'queue_schema'", [])
        .unwrap();
    let now = time::OffsetDateTime::now_utc();
    assert!(
        crate::queue::cooldowns_in_force_coordination(&coord_v1, now)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        crate::queue::insert_cooldowns_idempotent(&v1_conn, "r1", 1, "2026-11-26T00:00:00Z", &[])
            .unwrap(),
        0
    );
    let sample_cooling = crate::Cooling {
        site: "s1".into(),
        provider: "claude".into(),
        route: "default".into(),
        until_at: now + time::Duration::hours(1),
        reason: "429".into(),
        retry_after_seconds: Some(3600),
        rounds: 1,
        held: None,
    };
    assert_eq!(
        crate::queue::insert_cooldowns_idempotent(
            &v1_conn,
            "r1",
            1,
            "2026-11-26T00:00:00Z",
            std::slice::from_ref(&sample_cooling),
        )
        .unwrap(),
        0
    );
    let valid_q = Connection::open_in_memory().unwrap();
    valid_q
        .execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
        .unwrap();
    crate::queue::migrate_queue(&valid_q).unwrap();
    assert!(matches!(
        crate::queue::insert_cooldowns_idempotent(
            &valid_q,
            "r1",
            1,
            "not-an-rfc3339-timestamp",
            std::slice::from_ref(&sample_cooling),
        ),
        Err(StoreError::Clock { .. })
    ));
}
