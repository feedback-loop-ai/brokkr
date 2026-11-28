//! Unit tests for PostgreSQL `journal migrate` (from monolithic SQLite and
//! local split `fs:<dir>`) and `journal reindex --store postgres://...`.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{EventLog, FsEventLog, ProjectionStore, RunMetadata};
use brokkr_store::Store;
use brokkr_store_pg::mock_pg_tests::{sample_manifest, sealed_env, MockPgServer};
use brokkr_store_pg::PgStore;
use serde_json::json;
use tempfile::tempdir;

use super::pg::{
    migrate_to_postgres, parse_migrate_dest, parse_migrate_source, reindex_postgres, MigrateDest,
    MigrateSource,
};
use super::{migrate, reindex, MigrateArgs, ParityKind, ReindexArgs, SplitError};
use crate::cli_args::JournalArgs;
use crate::store_target::StoreTargetError;

fn seed_sqlite_store(db_path: &std::path::Path) {
    let mut store = Store::open(db_path).unwrap();
    let m1 = sample_manifest("feat-one");
    store
        .create_run("mig-run-1", "feat-one", "fast", &m1)
        .unwrap();
    store
        .append_next(
            "mig-run-1",
            EventType::RunStarted,
            json!({
                "feature": "feat-one",
                "bundle_name": "fast",
                "bundle_digest": "sha256:0000",
                "initial_phase": "implement",
                "manifest": m1
            }),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            "mig-run-1",
            EventType::RunCompleted,
            json!({ "final_phase": "done" }),
            None,
            None,
        )
        .unwrap();
    let m2 = sample_manifest("feat-unstarted");
    store
        .create_run("mig-run-unstarted", "feat-unstarted", "fast", &m2)
        .unwrap();
}

fn seed_fs_store(split_dir: &std::path::Path) {
    let log = FsEventLog::open(split_dir.join("runs")).unwrap();
    let m1 = sample_manifest("fs-feat-1");
    let e1 = sealed_env(
        "fs-run-1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({
            "feature": "fs-feat-1",
            "bundle_name": "fast",
            "bundle_digest": "sha256:0000",
            "initial_phase": "implement",
            "manifest": m1
        }),
        "2026-11-28T11:00:00Z",
    );
    let e2 = sealed_env(
        "fs-run-1",
        2,
        &e1.event_hash,
        EventType::RunCompleted,
        json!({ "final_phase": "done" }),
        "2026-11-28T11:05:00Z",
    );
    log.import_run_stream("fs-run-1", &m1, &[e1, e2]).unwrap();
    let m2 = sample_manifest("fs-unstarted");
    let meta = RunMetadata {
        feature: "fs-unstarted".into(),
        created_at: "2026-11-28T11:10:00Z".into(),
        list_order: Some(1),
    };
    log.create_run_with_metadata("fs-run-2", &m2, &meta)
        .unwrap();
}

#[test]
fn migrate_from_sqlite_and_fs_into_postgres_and_refuse_non_empty() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("forge.db");
    seed_sqlite_store(&db_path);

    // 1. SQLite -> PostgreSQL migration
    let pg1 = MockPgServer::start();
    let rep = migrate_to_postgres(&MigrateSource::Sqlite(db_path.clone()), &pg1.config()).unwrap();
    assert_eq!(rep.runs, 2);
    assert_eq!(rep.events, 2);
    assert!(rep.to.contains("postgres://brokkr:***@127.0.0.1:"));
    assert!(!rep.to.contains(":pw@"));

    // Verify migrated rows and projections in PG
    let store1 = PgStore::connect_read_only(&pg1.config()).unwrap();
    assert_eq!(
        store1.list_run_ids().unwrap(),
        vec!["mig-run-1", "mig-run-unstarted"]
    );
    assert_eq!(store1.list_runs().unwrap().len(), 2);
    assert_eq!(store1.read_stream("mig-run-1", 1).unwrap().len(), 2);
    assert!(store1
        .read_stream("mig-run-unstarted", 1)
        .unwrap()
        .is_empty());

    // 2. Non-empty PG target is refused (both event-log and projection-only non-empty)!
    let err =
        migrate_to_postgres(&MigrateSource::Sqlite(db_path.clone()), &pg1.config()).unwrap_err();
    assert!(matches!(err, SplitError::PgTargetNotEmpty(ref u) if !u.contains(":pw@")));
    let pg_proj_only = MockPgServer::start();
    drop(PgStore::connect(&pg_proj_only.config()).unwrap());
    pg_proj_only.db.lock().unwrap().proj_runs.insert(
        "orphan".into(),
        (
            "f".into(),
            "b".into(),
            "2026-01-01T00:00:00Z".into(),
            0,
            ZERO_HASH.into(),
        ),
    );
    let err2 = migrate_to_postgres(
        &MigrateSource::Sqlite(db_path.clone()),
        &pg_proj_only.config(),
    )
    .unwrap_err();
    assert!(matches!(err2, SplitError::PgTargetNotEmpty(ref u) if !u.contains(":pw@")));

    // 3. Reindex on PostgreSQL clears and rebuilds projections cleanly.
    pg1.db.lock().unwrap().proj_runs.clear();
    pg1.db.lock().unwrap().proj_events.clear();
    let reindexed = reindex_postgres(&pg1.config()).unwrap();
    assert_eq!(reindexed.runs, 2);
    assert_eq!(reindexed.events, 2);
    assert!(!reindexed.store.contains(":pw@"));

    // 4. Local split fs:<dir> -> PostgreSQL migration
    let split_dir = tmp.path().join("split");
    seed_fs_store(&split_dir);
    let pg2 = MockPgServer::start();
    let rep_fs = migrate_to_postgres(&MigrateSource::Fs(split_dir.clone()), &pg2.config()).unwrap();
    assert_eq!(rep_fs.runs, 2);
    assert_eq!(rep_fs.events, 2);
    assert!(rep_fs.from.starts_with("fs:"));
    assert!(!rep_fs.to.contains(":pw@"));

    let store2 = PgStore::connect_read_only(&pg2.config()).unwrap();
    assert_eq!(store2.list_run_ids().unwrap(), vec!["fs-run-1", "fs-run-2"]);
    assert_eq!(store2.read_stream("fs-run-1", 1).unwrap().len(), 2);
}

#[test]
fn cli_migrate_and_reindex_dispatch_for_pg_fs_sqlite_and_db_flag() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("forge.db");
    seed_sqlite_store(&db_path);
    let split_dir = tmp.path().join("split");
    seed_fs_store(&split_dir);

    // CLI handler dispatch for migrate (--from fs:<dir> --to postgres://...) and reindex (--store)
    let pg3 = MockPgServer::start();
    let code = migrate(
        tmp.path(),
        MigrateArgs {
            from: Some(format!("fs:{}", split_dir.display())),
            to: pg3.url(),
            journal: JournalArgs {
                realms: None,
                db: None,
            },
        },
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());

    let code = reindex(
        tmp.path(),
        ReindexArgs {
            runs: None,
            index: None,
            store: Some(pg3.url()),
            journal: JournalArgs {
                realms: None,
                db: None,
            },
        },
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());

    // reindex --store fs:<dir>
    let code = reindex(
        tmp.path(),
        ReindexArgs {
            runs: None,
            index: None,
            store: Some(format!("fs:{}", split_dir.display())),
            journal: JournalArgs {
                realms: None,
                db: None,
            },
        },
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());
    assert!(split_dir.join("index.db").is_file());

    // reindex --store sqlite:<path> is refused.
    let err = reindex(
        tmp.path(),
        ReindexArgs {
            runs: None,
            index: None,
            store: Some(format!("sqlite:{}", db_path.display())),
            journal: JournalArgs {
                realms: None,
                db: None,
            },
        },
    )
    .unwrap_err();
    assert!(matches!(
        err.downcast_ref::<SplitError>(),
        Some(SplitError::UnsupportedReindexTarget)
    ));

    // reindex with explicit --db (no --runs/--index/--store) falls through to local sqlite state dir.
    let db_in_split = split_dir.join("forge.db");
    let code = reindex(
        tmp.path(),
        ReindexArgs {
            runs: None,
            index: None,
            store: None,
            journal: JournalArgs {
                realms: None,
                db: Some(db_in_split),
            },
        },
    )
    .unwrap();
    assert_eq!(code, crate::Exit::Completed.into());
}

#[test]
fn migrate_source_and_dest_parsing_and_refusals() {
    assert!(matches!(
        parse_migrate_source("sqlite:/tmp/a.db"),
        Ok(MigrateSource::Sqlite(_))
    ));
    assert!(matches!(
        parse_migrate_source("fs:/tmp/split"),
        Ok(MigrateSource::Fs(_))
    ));
    assert!(matches!(
        parse_migrate_source("postgres://u@h/db"),
        Err(SplitError::UnsupportedMigration(_))
    ));

    assert!(matches!(
        parse_migrate_dest("postgresql://u@h/db", None),
        Ok(MigrateDest::Postgres(_))
    ));
    let pg = parse_migrate_dest("postgres://u@h/db", Some("env_secret")).unwrap();
    let MigrateDest::Postgres(cfg) = pg else {
        panic!("expected postgres dest");
    };
    assert_eq!(cfg.password.as_deref(), Some("env_secret"));
    assert!(matches!(
        parse_migrate_dest("fs:/tmp/out", None),
        Ok(MigrateDest::Fs(_))
    ));
    assert!(matches!(
        parse_migrate_dest("fs:", None),
        Err(SplitError::StoreTarget(StoreTargetError::EmptyPath("fs:")))
    ));
    assert!(matches!(
        parse_migrate_dest("sqlite:/tmp/x.db", None),
        Err(SplitError::UnsupportedMigration(_))
    ));
    assert!(matches!(
        parse_migrate_dest("/plain/dir", None),
        Ok(MigrateDest::Fs(_))
    ));

    // Migrating from fs:<dir> into fs:<dir> is refused.
    let tmp = tempdir().unwrap();
    let err = migrate(
        tmp.path(),
        MigrateArgs {
            from: Some(format!("fs:{}", tmp.path().join("src").display())),
            to: tmp.path().join("dst").to_string_lossy().into_owned(),
            journal: JournalArgs {
                realms: None,
                db: None,
            },
        },
    )
    .unwrap_err();
    assert!(matches!(
        err.downcast_ref::<SplitError>(),
        Some(SplitError::UnsupportedMigration(_))
    ));

    // Missing or non-directory fs source fails cleanly.
    let pg = MockPgServer::start();
    assert!(matches!(
        migrate_to_postgres(&MigrateSource::Fs(tmp.path().join("absent")), &pg.config()),
        Err(SplitError::RunsDirMissing(_))
    ));
    let reg_file = tmp.path().join("not-dir");
    std::fs::write(&reg_file, b"x").unwrap();
    assert!(matches!(
        migrate_to_postgres(&MigrateSource::Fs(reg_file), &pg.config()),
        Err(SplitError::RunsPathNotDirectory(_))
    ));
    assert!(matches!(
        migrate_to_postgres(
            &MigrateSource::Sqlite(tmp.path().join("absent.db")),
            &pg.config()
        ),
        Err(SplitError::SourceOpen(_))
    ));

    // Verify ParityKind::Manifest / EventStream / CanonicalNdjson error paths work.
    let _ = ParityKind::Manifest;
}

#[test]
fn pg_connect_error_redacts_password() {
    use brokkr_store_pg::PgConfig;
    use std::net::TcpListener;

    // Connect error on closed port reports redacted URL without secret.
    let closed_port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let bad_cfg = PgConfig::parse(&format!(
        "postgres://u:TOPSECRET@127.0.0.1:{closed_port}/db"
    ))
    .unwrap();
    let err = reindex_postgres(&bad_cfg).unwrap_err();
    assert!(
        matches!(err, SplitError::Postgres { ref target, .. } if !target.contains("TOPSECRET"))
    );
}

#[test]
fn pg_parity_mismatch_and_timestamp_tie_break_paths() {
    use super::pg::{verify_pg_parity, SourceRun};
    use brokkr_store::ports::export_canonical_ndjson;

    // Parity mismatches: Manifest, EventStream, CanonicalNdjson.
    let server = MockPgServer::start();
    let pg = PgStore::connect(&server.config()).unwrap();
    let m = sample_manifest("par-feat");
    let e1 = sealed_env(
        "par-1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "par-feat", "manifest": m }),
        "2026-11-28T10:00:00Z",
    );
    pg.import_run_stream("par-1", &m, std::slice::from_ref(&e1))
        .unwrap();
    pg.rebuild_from(&pg).unwrap();

    let base_run = || SourceRun {
        run_id: "par-1".into(),
        manifest: m.clone(),
        metadata: RunMetadata {
            feature: "par-feat".into(),
            created_at: "2026-11-28T10:00:00Z".into(),
            list_order: Some(0),
        },
        events: vec![e1.clone()],
        ndjson: export_canonical_ndjson(std::slice::from_ref(&e1)).unwrap(),
        expected_listing: (
            "par-1".into(),
            "par-feat".into(),
            "2026-11-28T10:00:00Z".into(),
        ),
    };

    let mut bad_manifest = base_run();
    bad_manifest.manifest = sample_manifest("other-feat");
    assert!(matches!(
        verify_pg_parity(&pg, &[bad_manifest], 1, 1),
        Err(SplitError::ParityMismatch {
            kind: ParityKind::Manifest,
            ..
        })
    ));

    let mut bad_events = base_run();
    bad_events.events = Vec::new();
    assert!(matches!(
        verify_pg_parity(&pg, &[bad_events], 0, 1),
        Err(SplitError::ParityMismatch {
            kind: ParityKind::EventStream,
            ..
        })
    ));

    let mut bad_ndjson = base_run();
    bad_ndjson.ndjson = "mismatched\n".into();
    assert!(matches!(
        verify_pg_parity(&pg, &[bad_ndjson], 1, 1),
        Err(SplitError::ParityMismatch {
            kind: ParityKind::CanonicalNdjson,
            ..
        })
    ));

    // Equal created_at timestamps exercise tie-break sorting by run_id in verify_pg_parity.
    let e2 = sealed_env(
        "par-2",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "par-feat", "manifest": m }),
        "2026-11-28T10:00:00Z",
    );
    pg.import_run_stream("par-2", &m, std::slice::from_ref(&e2))
        .unwrap();
    pg.rebuild_from(&pg).unwrap();
    let run2 = SourceRun {
        run_id: "par-2".into(),
        manifest: m.clone(),
        metadata: RunMetadata {
            feature: "par-feat".into(),
            created_at: "2026-11-28T10:00:00Z".into(),
            list_order: Some(1),
        },
        events: vec![e2.clone()],
        ndjson: export_canonical_ndjson(std::slice::from_ref(&e2)).unwrap(),
        expected_listing: (
            "par-2".into(),
            "par-feat".into(),
            "2026-11-28T10:00:00Z".into(),
        ),
    };
    verify_pg_parity(&pg, &[run2, base_run()], 2, 2).unwrap();
}
