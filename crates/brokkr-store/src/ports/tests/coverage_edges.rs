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
    let now = time::OffsetDateTime::now_utc();
    assert!(crate::queue::cooldowns_in_force_conn(&v1_conn, now)
        .unwrap()
        .is_empty());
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

#[test]
fn read_only_fs_log_and_projection_store_and_export_ndjson() {
    use crate::ports::{
        export_canonical_ndjson, EventLog, FsEventLog, NewEvent, ProjectionStore,
        SqliteProjectionStore,
    };
    use crate::{Damage, StoreError};
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::EventType;
    use serde_json::json;
    use std::io::ErrorKind;

    let tmp = tempfile::tempdir().unwrap();
    let missing_runs = tmp.path().join("missing-runs");
    let err = FsEventLog::open_read_only(&missing_runs).err().unwrap();
    assert!(matches!(err, StoreError::Io(ref e) if e.kind() == ErrorKind::NotFound));
    assert!(!missing_runs.exists());

    let not_a_dir = tmp.path().join("not-a-dir");
    std::fs::write(&not_a_dir, b"x").unwrap();
    let err = FsEventLog::open_read_only(&not_a_dir).err().unwrap();
    assert!(matches!(err, StoreError::Io(ref e) if e.kind() == ErrorKind::NotADirectory));

    let runs_dir = tmp.path().join("runs");
    let writer_log = FsEventLog::open(&runs_dir).unwrap();
    let manifest = json!({"engine": "0.16.1", "feature": "ro-feat", "bundle_name": "fast"});
    writer_log.create_run("ro-run-1", &manifest).unwrap();
    let ev1 = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "ro-feat", "manifest": manifest}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-11-28T00:00:00Z",
    }
    .seal("ro-run-1", 1, "e1".into(), ZERO_HASH);
    writer_log
        .append_envelopes("ro-run-1", (0, ZERO_HASH), std::slice::from_ref(&ev1))
        .unwrap();

    let ro_log = FsEventLog::open_read_only(&runs_dir).unwrap();
    assert_eq!(ro_log.list_run_ids().unwrap(), vec!["ro-run-1"]);
    assert_eq!(ro_log.read_stream("ro-run-1", 1).unwrap().len(), 1);
    let ndjson = export_canonical_ndjson(std::slice::from_ref(&ev1)).unwrap();
    assert!(ndjson.ends_with('\n') && ndjson.contains("\"ro-run-1\""));

    let fresh_idx = tmp.path().join("fresh-index.db");
    drop(rusqlite::Connection::open(&fresh_idx).unwrap());
    assert!(matches!(
        SqliteProjectionStore::list_run_headers_read_only(&fresh_idx),
        Err(StoreError::Damaged {
            damage: Damage::NoSchema,
            ..
        })
    ));

    let legacy_idx = tmp.path().join("legacy-index.db");
    {
        let conn = rusqlite::Connection::open(&legacy_idx).unwrap();
        crate::ports::sqlite_projection::seed_legacy_v1_schema(&conn, 1);
    }
    assert!(matches!(
        SqliteProjectionStore::list_run_headers_read_only(&legacy_idx),
        Err(StoreError::ForeignDatabase { .. })
    ));

    let idx_path = tmp.path().join("index.db");
    {
        let proj = SqliteProjectionStore::open(&idx_path).unwrap();
        assert_eq!(proj.rebuild_from(&ro_log).unwrap(), 1);
    }
    let _ = std::fs::remove_file(tmp.path().join("index.db-wal"));
    let _ = std::fs::remove_file(tmp.path().join("index.db-shm"));
    let listed = SqliteProjectionStore::list_run_headers_read_only(&idx_path).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].0, "ro-run-1");
    assert_eq!(listed[0].1.feature, "ro-feat");
    assert_eq!(listed[0].1.created_at, "2026-11-28T00:00:00Z");
    assert_eq!(listed[0].1.head_seq, 1);
    assert!(!listed[0].1.head_hash.is_empty());
    assert!(!tmp.path().join("index.db-wal").exists());
    assert!(!tmp.path().join("index.db-shm").exists());

    // Negative head_seq in projected_runs fails closed with DivergentEventLog.
    {
        let conn = rusqlite::Connection::open(&idx_path).unwrap();
        conn.execute(
            "UPDATE projected_runs SET head_seq = -1 WHERE run_id = 'ro-run-1'",
            [],
        )
        .unwrap();
    }
    assert!(matches!(
        SqliteProjectionStore::list_run_headers_read_only(&idx_path),
        Err(StoreError::DivergentEventLog { ref run_id }) if run_id == "ro-run-1"
    ));
}

#[test]
fn read_only_coordination_store_leaves_no_sidecars() {
    use crate::ports::{NewEvent, SqliteCoordinationStore};
    use crate::{Damage, StoreError};
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::EventType;
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let fresh_q = tmp.path().join("fresh-queue.db");
    drop(rusqlite::Connection::open(&fresh_q).unwrap());
    assert!(matches!(
        SqliteCoordinationStore::active_cooldowns_read_only(&fresh_q, "2026-11-28T00:00:00Z"),
        Err(StoreError::Damaged {
            damage: Damage::NoSchema,
            ..
        })
    ));
    assert!(matches!(
        SqliteCoordinationStore::active_cooldowns_read_only(&fresh_q, "not-a-timestamp"),
        Err(StoreError::Clock { .. })
    ));
    let corrupt_q = tmp.path().join("corrupt-queue.db");
    std::fs::write(&corrupt_q, b"not a sqlite file").unwrap();
    assert!(matches!(
        SqliteCoordinationStore::active_cooldowns_read_only(&corrupt_q, "2026-11-28T00:00:00Z"),
        Err(StoreError::Damaged {
            damage: Damage::NotADatabase,
            ..
        })
    ));

    let q_path = tmp.path().join("queue.db");
    {
        let coord = SqliteCoordinationStore::open(&q_path).unwrap();
        let cd_ev = NewEvent {
            event_type: EventType::EffectFailed,
            payload: json!({
                "effect_id": "eff-wait",
                "attempt_id": "att-wait",
                "waits": [{
                    "site": "implement",
                    "provider": "anthropic",
                    "route": "claude-sonnet",
                    "until": "2026-11-28T01:00:00Z",
                    "words": "rate limited",
                    "retry_after_seconds": 60,
                    "seconds": 60,
                    "rounds": 1
                }]
            }),
            causation_id: None,
            attempt_id: Some("att-wait"),
            ts: "2026-11-28T00:00:05Z",
        }
        .seal("ro-run-1", 1, "e1".into(), ZERO_HASH);
        assert_eq!(coord.apply_cooldowns("ro-run-1", &[cd_ev]).unwrap(), 1);
    }
    let _ = std::fs::remove_file(tmp.path().join("queue.db-wal"));
    let _ = std::fs::remove_file(tmp.path().join("queue.db-shm"));
    let active =
        SqliteCoordinationStore::active_cooldowns_read_only(&q_path, "2026-11-28T00:10:00Z")
            .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].provider, "anthropic");
    assert!(!tmp.path().join("queue.db-wal").exists());
    assert!(!tmp.path().join("queue.db-shm").exists());
}

#[test]
fn read_only_queue_listing_reads_in_dispatch_order_and_refuses_a_schemaless_file() {
    use crate::ports::{CoordinationStore, SqliteCoordinationStore};
    use crate::{Damage, NewEntry, StoreError};

    let tmp = tempfile::tempdir().unwrap();
    let fresh = tmp.path().join("fresh-queue.db");
    drop(rusqlite::Connection::open(&fresh).unwrap());
    assert!(matches!(
        SqliteCoordinationStore::list_queue_read_only(&fresh),
        Err(StoreError::Damaged {
            damage: Damage::NoSchema,
            ..
        })
    ));

    let path = tmp.path().join("queue.db");
    let (low, high) = {
        let coord = SqliteCoordinationStore::open(&path).unwrap();
        let add = |priority| NewEntry {
            payload: "launch",
            priority,
            waits: &[],
        };
        let low = coord.enqueue(&add(0), "2026-11-28T00:00:00Z").unwrap();
        let high = coord.enqueue(&add(9), "2026-11-28T00:00:01Z").unwrap();
        (low, high)
    };
    let listed = SqliteCoordinationStore::list_queue_read_only(&path).unwrap();
    let ids: Vec<_> = listed.iter().map(|entry| entry.id).collect();
    assert_eq!(ids, [high, low]);
}

#[test]
fn read_only_projection_and_coordination_retry_on_busy_without_panicking() {
    use crate::ports::sqlite_coordination::read_only_coordination;
    use crate::ports::sqlite_projection::read_only_projection;
    use crate::ports::{SqliteCoordinationStore, SqliteProjectionStore};
    use crate::StoreError;

    let tmp = tempfile::tempdir().unwrap();
    let idx_path = tmp.path().join("index.db");
    drop(SqliteProjectionStore::open(&idx_path).unwrap());
    let q_path = tmp.path().join("queue.db");
    drop(SqliteCoordinationStore::open(&q_path).unwrap());

    let mut proj_attempts = 0u32;
    let proj_res = read_only_projection(&idx_path, "busy_retry_proj", |_, _| {
        proj_attempts += 1;
        if proj_attempts == 1 {
            Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                Some("simulated busy".into()),
            )))
        } else {
            Ok("projection-ok")
        }
    })
    .unwrap();
    assert_eq!(proj_res, "projection-ok");
    assert_eq!(proj_attempts, 2);

    let mut coord_attempts = 0u32;
    let coord_res = read_only_coordination(&q_path, "busy_retry_coord", |_, _| {
        coord_attempts += 1;
        if coord_attempts == 1 {
            Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                Some("simulated busy".into()),
            )))
        } else {
            Ok("coordination-ok")
        }
    })
    .unwrap();
    assert_eq!(coord_res, "coordination-ok");
    assert_eq!(coord_attempts, 2);
}

fn make_parity_test_run(
    id: &str,
    list_order: Option<u64>,
    with_events: bool,
) -> crate::ports::VerifiedRun {
    use crate::ports::{NewEvent, RunMetadata, VerifiedRun};
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::EventType;
    use serde_json::json;

    let m = json!({ "engine": "0.16.1", "feature": "f", "bundle_name": "fast" });
    let events = if with_events {
        let e1 = NewEvent {
            event_type: EventType::RunStarted,
            payload: json!({ "feature": "f", "manifest": m }),
            causation_id: None,
            attempt_id: None,
            ts: "2026-11-28T10:00:00Z",
        }
        .seal(id, 1, format!("ev-{id}-1"), ZERO_HASH);
        let e2 = NewEvent {
            event_type: EventType::EffectStarted,
            payload: json!({ "effect_id": "eff-1", "attempt_id": "att-1", "member": "m1" }),
            causation_id: Some(&e1.event_id),
            attempt_id: Some("att-1"),
            ts: "2026-11-28T10:01:00Z",
        }
        .seal(id, 2, format!("ev-{id}-2"), &e1.event_hash);
        vec![e1, e2]
    } else {
        Vec::new()
    };
    VerifiedRun {
        run_id: id.into(),
        manifest: m,
        metadata: Some(RunMetadata {
            feature: "f".into(),
            created_at: "2026-11-28T10:00:00Z".into(),
            list_order,
        }),
        events,
    }
}

fn stored_event_of(
    run: &crate::ports::VerifiedRun,
    idx: usize,
) -> crate::ports::StoredProjectionEvent {
    let ev = &run.events[idx];
    let indexed = brokkr_core::event_index::Indexed::of(ev);
    crate::ports::StoredProjectionEvent {
        run_id: run.run_id.clone(),
        seq: ev.seq as i64,
        event_id: ev.event_id.clone(),
        event_type: ev.event_type.as_str().into(),
        attempt_id: indexed.attempt_id.map(str::to_string),
        member: indexed.member.map(str::to_string),
        event_hash: ev.event_hash.clone(),
        recorded_at: ev.recorded_at.clone(),
        payload: ev.payload.to_string(),
    }
}

#[test]
fn sort_verified_runs_puts_recorded_list_order_before_absent() {
    let mut runs = vec![
        make_parity_test_run("run-none-b", None, false),
        make_parity_test_run("run-ord-1", Some(1), false),
        make_parity_test_run("run-none-a", None, false),
        make_parity_test_run("run-ord-0", Some(0), false),
    ];
    crate::ports::sort_verified_runs(&mut runs);
    let ids: Vec<&str> = runs.iter().map(|r| r.run_id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["run-ord-0", "run-ord-1", "run-none-a", "run-none-b"]
    );
}

#[test]
fn evaluate_projection_parity_distinguishes_lag_from_divergence() {
    use crate::ports::{evaluate_projection_parity, ProjectionParity, StoredProjectionRun};
    use brokkr_core::canonical::ZERO_HASH;

    let run = make_parity_test_run("r1", Some(0), true);
    let ev1 = stored_event_of(&run, 0);
    let ev2 = stored_event_of(&run, 1);
    let full = StoredProjectionRun {
        feature: "f".into(),
        created_at: "2026-11-28T10:00:00Z".into(),
        head_seq: 2,
        head_hash: run.events[1].event_hash.clone(),
    };
    let one = std::slice::from_ref(&run);
    let both = [ev1.clone(), ev2.clone()];

    assert_eq!(
        evaluate_projection_parity(one, &[("r1".into(), full.clone())], &both).unwrap(),
        ProjectionParity {
            projected_runs: 1,
            orphan_runs: 0,
            unindexed_runs: 0,
            lagging_runs: 0,
            divergent_runs: 0,
        }
    );
    let mut bad_ev2 = ev2;
    bad_ev2.payload = r#"{"tampered":true}"#.into();
    let mut altered = full.clone();
    altered.feature = "tampered".into();
    let mut ahead = full.clone();
    ahead.head_seq = 3;
    for (hdr, evs) in [
        (full.clone(), vec![ev1.clone()]),
        (full, vec![ev1.clone(), bad_ev2]),
        (altered, both.to_vec()),
        (ahead, both.to_vec()),
    ] {
        assert_eq!(
            evaluate_projection_parity(one, &[("r1".into(), hdr)], &evs)
                .unwrap()
                .divergent_runs,
            1
        );
    }

    let lag = StoredProjectionRun {
        feature: "f".into(),
        created_at: "2026-11-28T10:00:00Z".into(),
        head_seq: 1,
        head_hash: run.events[0].event_hash.clone(),
    };
    assert_eq!(
        evaluate_projection_parity(
            one,
            &[("r1".into(), lag.clone())],
            std::slice::from_ref(&ev1)
        )
        .unwrap()
        .lagging_runs,
        1
    );
    let mut bad_hash = lag.clone();
    bad_hash.head_hash = ZERO_HASH.into();
    let mut bad_feat = lag;
    bad_feat.feature = "wrong".into();
    for hdr in [bad_hash, bad_feat] {
        assert_eq!(
            evaluate_projection_parity(one, &[("r1".into(), hdr)], std::slice::from_ref(&ev1))
                .unwrap()
                .divergent_runs,
            1
        );
    }

    assert_eq!(
        evaluate_projection_parity(one, &[], &[])
            .unwrap()
            .unindexed_runs,
        1
    );

    let mut orphan_ev = ev1.clone();
    orphan_ev.run_id = "ghost-run".into();
    let p_unidx = evaluate_projection_parity(one, &[], &[ev1, orphan_ev]).unwrap();
    assert_eq!(
        (
            p_unidx.orphan_runs,
            p_unidx.divergent_runs,
            p_unidx.unindexed_runs
        ),
        (1, 1, 0)
    );
}

#[test]
fn sqlite_read_only_parity_and_coordination_inspect_refuse_corrupt_and_empty_dbs() {
    use crate::ports::{
        CoordinationStore, FsEventLog, ProjectionStore, SqliteCoordinationStore,
        SqliteProjectionStore,
    };
    use crate::{Damage, NewEntry, StoreError};
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::EventType;
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let empty_idx = tmp.path().join("empty_idx.db");
    drop(rusqlite::Connection::open(&empty_idx).unwrap());
    assert!(matches!(
        SqliteProjectionStore::read_projection_snapshot_read_only(&empty_idx),
        Err(StoreError::Damaged {
            damage: Damage::NoSchema,
            ..
        })
    ));

    let legacy_idx = tmp.path().join("legacy_idx.db");
    {
        let conn = rusqlite::Connection::open(&legacy_idx).unwrap();
        crate::ports::sqlite_projection::seed_legacy_v1_schema(&conn, 1);
    }
    assert!(matches!(
        SqliteProjectionStore::read_projection_snapshot_read_only(&legacy_idx),
        Err(StoreError::ForeignDatabase { .. })
    ));

    let runs_dir = tmp.path().join("runs");
    let log = FsEventLog::open(&runs_dir).unwrap();
    let m = json!({ "engine": "0.16.1", "feature": "f", "bundle_name": "fast" });
    let e1 = crate::ports::NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({ "feature": "f", "manifest": m }),
        causation_id: None,
        attempt_id: None,
        ts: "2026-11-28T10:00:00Z",
    }
    .seal("r-parity", 1, "ev-1".into(), ZERO_HASH);
    log.import_run_stream("r-parity", &m, std::slice::from_ref(&e1))
        .unwrap();
    let idx_path = tmp.path().join("index.db");
    let idx = SqliteProjectionStore::open(&idx_path).unwrap();
    idx.rebuild_from(&log).unwrap();
    let verified = crate::ports::read_verified_log(&log).unwrap();
    let (hdrs, evs) = SqliteProjectionStore::read_projection_snapshot_read_only(&idx_path).unwrap();
    let synced = crate::ports::evaluate_projection_parity(&verified, &hdrs, &evs).unwrap();
    assert_eq!(synced.projected_runs, 1);
    assert_eq!(synced.divergent_runs, 0);

    // Delete projected event row -> parity detects divergence!
    rusqlite::Connection::open(&idx_path)
        .unwrap()
        .execute("DELETE FROM projected_events WHERE run_id = 'r-parity'", [])
        .unwrap();
    let (hdrs, evs) = SqliteProjectionStore::read_projection_snapshot_read_only(&idx_path).unwrap();
    let div = crate::ports::evaluate_projection_parity(&verified, &hdrs, &evs).unwrap();
    assert_eq!(div.divergent_runs, 1);

    // Coordination inspect: empty DB refused, valid DB counts queued + active cooldowns at `now`,
    // corrupt queue entry status refused!
    let empty_q = tmp.path().join("empty_q.db");
    drop(rusqlite::Connection::open(&empty_q).unwrap());
    assert!(matches!(
        SqliteCoordinationStore::inspect_coordination_read_only(&empty_q, "2026-11-28T12:00:00Z"),
        Err(StoreError::Damaged {
            damage: Damage::NoSchema,
            ..
        })
    ));

    let q_path = tmp.path().join("queue.db");
    let coord = SqliteCoordinationStore::open(&q_path).unwrap();
    coord
        .enqueue(
            &NewEntry {
                payload: r#"{"k":1}"#,
                priority: 0,
                waits: &[],
            },
            "2026-11-28T10:00:00Z",
        )
        .unwrap();
    let (q_cnt, cd_cnt) =
        SqliteCoordinationStore::inspect_coordination_read_only(&q_path, "2026-11-28T12:00:00Z")
            .unwrap();
    assert_eq!((q_cnt, cd_cnt), (1, 0));

    rusqlite::Connection::open(&q_path)
        .unwrap()
        .execute("UPDATE queue_entries SET state = 'corrupt-status'", [])
        .unwrap();
    assert!(matches!(
        SqliteCoordinationStore::inspect_coordination_read_only(&q_path, "2026-11-28T12:00:00Z"),
        Err(StoreError::Sqlite(
            rusqlite::Error::FromSqlConversionFailure(_, _, _)
        ))
    ));
}

#[test]
fn evaluate_projection_parity_rejects_unverified_sequence_bounds() {
    use crate::ports::{evaluate_projection_parity, StoredProjectionRun};
    use crate::StoreError;
    use brokkr_core::envelope::ChainError;

    let mut run = make_parity_test_run("r-oob", Some(0), true);
    run.events.truncate(1);
    run.events[0].seq = 5;
    let hdr = StoredProjectionRun {
        feature: "f".into(),
        created_at: "2026-11-28T10:00:00Z".into(),
        head_seq: 3,
        head_hash: run.events[0].event_hash.clone(),
    };
    let err = evaluate_projection_parity(std::slice::from_ref(&run), &[("r-oob".into(), hdr)], &[])
        .expect_err("caller-constructed out-of-bounds seq must return typed error, not panic");
    assert!(matches!(
        err,
        StoreError::Chain(ChainError::SeqGap {
            seq: 5,
            expected: 1
        })
    ));
}

#[test]
fn evaluate_projection_parity_checks_zero_head_listing_fields() {
    use crate::ports::{evaluate_projection_parity, StoredProjectionRun};
    use brokkr_core::canonical::ZERO_HASH;

    let run = make_parity_test_run("r1", Some(0), true);
    let one = std::slice::from_ref(&run);
    for (valid_f, valid_ts) in [("f", ""), ("f", "2026-11-28T10:00:00Z")] {
        let hdr = StoredProjectionRun {
            feature: valid_f.into(),
            created_at: valid_ts.into(),
            head_seq: 0,
            head_hash: ZERO_HASH.into(),
        };
        let p = evaluate_projection_parity(one, &[("r1".into(), hdr)], &[]).unwrap();
        assert_eq!((p.lagging_runs, p.divergent_runs), (1, 0));
    }
    for (bad_f, bad_ts) in [("corrupted", ""), ("f", "2026-11-28T09:00:00Z")] {
        let hdr = StoredProjectionRun {
            feature: bad_f.into(),
            created_at: bad_ts.into(),
            head_seq: 0,
            head_hash: ZERO_HASH.into(),
        };
        let p = evaluate_projection_parity(one, &[("r1".into(), hdr)], &[]).unwrap();
        assert_eq!((p.lagging_runs, p.divergent_runs), (0, 1));
    }
}
