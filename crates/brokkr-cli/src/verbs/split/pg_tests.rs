//! Unit tests for PostgreSQL `journal migrate` (from monolithic SQLite and
//! local split `fs:<dir>`) and `journal reindex --store postgres://...`.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    export_canonical_ndjson, CoordinationStore, EventLog, FsEventLog, NewEvent, ProjectionStore,
    RunMetadata,
};
use brokkr_store::{Store, StoreError};
use brokkr_store_pg::test_support::{sample_manifest, sealed_env, MockPgServer};
use brokkr_store_pg::{PgClient, PgMigrationRun, PgStore};
use serde_json::json;
use tempfile::tempdir;

use super::pg::{
    migrate_to_postgres, parse_migrate_dest, parse_migrate_source, reindex_postgres,
    verify_pg_parity_tx, MigrateDest, MigrateSource, SourceRun,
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
fn migrate_from_sqlite_and_fs_into_postgres_and_refuse_non_empty_tables() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("forge.db");
    seed_sqlite_store(&db_path);

    // 1. SQLite -> PostgreSQL migration executes inside one locked transaction.
    let pg1 = MockPgServer::start();
    let rep = migrate_to_postgres(&MigrateSource::Sqlite(db_path.clone()), &pg1.config()).unwrap();
    assert_eq!(rep.runs, 2);
    assert_eq!(rep.events, 2);
    assert!(rep.to.contains("postgres://brokkr:***@127.0.0.1:"));
    assert!(!rep.to.contains(":pw@"));
    {
        let qs = &pg1.db.lock().unwrap().queries;
        assert!(qs
            .iter()
            .any(|q| q == "SELECT pg_advisory_xact_lock($1::bigint)"));
        assert!(qs
            .iter()
            .any(|q| q.starts_with("LOCK TABLE brokkr_runs, brokkr_events")));
        assert!(qs
            .iter()
            .any(|q| q == "SELECT COUNT(*) FROM brokkr_projected_events"));
    }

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

    // 2. Non-empty PG target is refused across ALL 7 tables (event log, projections, coordination)!
    let err =
        migrate_to_postgres(&MigrateSource::Sqlite(db_path.clone()), &pg1.config()).unwrap_err();
    assert!(matches!(err, SplitError::PgTargetNotEmpty(ref u) if !u.contains(":pw@")));

    assert_refuses_non_empty_coordination_and_projection_pg(&db_path);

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
fn migrate_rolls_back_atomically_on_mid_import_failure_and_preserves_local_quarantined_runs() {
    let tmp = tempdir().unwrap();

    // Local split fs:<dir> containing a quarantined (non-folding) local run
    // (RunCompleted without RunStarted) and a normal run: matches filesystem
    // migration local-journal adoption rules without foreign-import rejection.
    let split_dir = tmp.path().join("local-split");
    let log = FsEventLog::open(split_dir.join("runs")).unwrap();
    let m1 = sample_manifest("quarantined-local");
    let non_folding_ev = sealed_env(
        "local-quarantined-1",
        1,
        ZERO_HASH,
        EventType::RunCompleted,
        json!({ "final_phase": "done" }),
        "2026-11-28T09:00:00Z",
    );
    log.create_run("local-quarantined-1", &m1).unwrap();
    log.append_envelopes(
        "local-quarantined-1",
        (0, ZERO_HASH),
        std::slice::from_ref(&non_folding_ev),
    )
    .unwrap();
    let m2 = sample_manifest("healthy-local");
    let e2 = sealed_env(
        "local-healthy-2",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "healthy-local", "manifest": m2 }),
        "2026-11-28T09:05:00Z",
    );
    log.create_run("local-healthy-2", &m2).unwrap();
    log.append_envelopes("local-healthy-2", (0, ZERO_HASH), std::slice::from_ref(&e2))
        .unwrap();

    // 1. Mid-import failure leaves target DB completely empty and retryable!
    let pg = MockPgServer::start();
    pg.db.lock().unwrap().force_insert_event_error = Some(("57P01".into(), "disk full".into()));
    let fail =
        migrate_to_postgres(&MigrateSource::Fs(split_dir.clone()), &pg.config()).unwrap_err();
    assert!(matches!(fail, SplitError::Store(_)));
    {
        let db = pg.db.lock().unwrap();
        assert!(db.runs.is_empty(), "failed migration left brokkr_runs rows");
        assert!(
            db.events.is_empty(),
            "failed migration left brokkr_events rows"
        );
        assert!(
            db.proj_runs.is_empty(),
            "failed migration left brokkr_projected_runs rows"
        );
        assert!(
            db.proj_events.is_empty(),
            "failed migration left brokkr_projected_events rows"
        );
    }

    // 2. Retrying the same migration after failure succeeds and preserves the non-folding local run!
    let rep = migrate_to_postgres(&MigrateSource::Fs(split_dir), &pg.config()).unwrap();
    assert_eq!(rep.runs, 2);
    assert_eq!(rep.events, 2);
    let ro = PgStore::connect_read_only(&pg.config()).unwrap();
    assert_eq!(
        ro.list_run_ids().unwrap(),
        vec!["local-healthy-2", "local-quarantined-1"]
    );
    assert_eq!(ro.read_stream("local-quarantined-1", 1).unwrap().len(), 1);
}

#[test]
fn cli_migrate_and_reindex_dispatch_for_pg_fs_sqlite_and_db_flag() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("forge.db");
    seed_sqlite_store(&db_path);
    let split_dir = tmp.path().join("split");
    seed_fs_store(&split_dir);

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

    // reindex --store fs:<dir> with invalid --realms validates --realms instead of ignoring it.
    let bad_realms = tmp.path().join("missing-realms.json");
    let err = reindex(
        tmp.path(),
        ReindexArgs {
            runs: None,
            index: None,
            store: Some(format!("fs:{}", split_dir.display())),
            journal: JournalArgs {
                realms: Some(bad_realms.clone()),
                db: None,
            },
        },
    )
    .unwrap_err();
    assert_missing_realms_error(&err, &bad_realms);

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
    // Unrecognized URL schemes must be refused without leaking embedded secrets.
    let bad_scheme = parse_migrate_dest("mysql://admin:TOPSECRET@host/db", None)
        .err()
        .unwrap();
    assert!(matches!(
        bad_scheme,
        SplitError::StoreTarget(StoreTargetError::UnsupportedScheme)
    ));
    assert!(!bad_scheme.to_string().contains("TOPSECRET"));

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

    // Missing or non-directory fs source fails cleanly, and missing sqlite preserves typed StoreError.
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
    let absent_db = tmp.path().join("absent.db");
    let open_err =
        migrate_to_postgres(&MigrateSource::Sqlite(absent_db.clone()), &pg.config()).unwrap_err();
    assert!(matches!(
        open_err,
        SplitError::SourceOpen {
            ref path,
            source: StoreError::Sqlite(_),
        } if path == &absent_db
    ));
}

#[test]
fn pg_connect_error_redacts_password() {
    use brokkr_store_pg::PgConfig;
    use std::net::TcpListener;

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
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("empty.db");
    drop(Store::open(&db).unwrap());
    let mig_err = migrate_to_postgres(&MigrateSource::Sqlite(db), &bad_cfg).unwrap_err();
    assert!(
        matches!(mig_err, SplitError::Postgres { ref target, .. } if !target.contains("TOPSECRET"))
    );
}

#[test]
fn pg_parity_mismatch_rolls_back_and_verifies_persisted_projected_events() {
    let m = sample_manifest("par-feat");
    let m_json = serde_json::to_string(&m).unwrap();
    let e1 = sealed_env(
        "par-1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "par-feat", "manifest": m }),
        "2026-11-28T10:00:00Z",
    );
    let base_meta = RunMetadata {
        feature: "par-feat".into(),
        created_at: "2026-11-28T10:00:00Z".into(),
        list_order: Some(0),
    };
    let base_run = || SourceRun {
        run_id: "par-1".into(),
        manifest_json: m_json.clone(),
        metadata: base_meta.clone(),
        events: vec![e1.clone()],
        ndjson: export_canonical_ndjson(std::slice::from_ref(&e1)).unwrap(),
        expected_listing: (
            "par-1".into(),
            "par-feat".into(),
            "2026-11-28T10:00:00Z".into(),
        ),
    };
    let mig_run = PgMigrationRun {
        run_id: "par-1",
        manifest_json: &m_json,
        metadata: &base_meta,
        events: std::slice::from_ref(&e1),
    };

    // Each parity mismatch (Manifest, EventStream, CanonicalNdjson, persisted projected event count)
    // must fail AND roll back the migration transaction leaving zero tables, zero schema_meta, and zero rows!
    let server = MockPgServer::start();
    let mut client = PgClient::connect(&server.config()).unwrap();

    let mut bad_manifest = base_run();
    bad_manifest.manifest_json = serde_json::to_string(&sample_manifest("other-feat")).unwrap();
    let mut bad_events = base_run();
    bad_events.events = Vec::new();
    let mut bad_ndjson = base_run();
    bad_ndjson.ndjson = "tampered\n".into();
    for (bad, expected_events, expected_kind) in [
        (bad_manifest, 1, ParityKind::Manifest),
        (bad_events, 0, ParityKind::EventStream),
        (bad_ndjson, 1, ParityKind::CanonicalNdjson),
    ] {
        let err =
            PgStore::migrate_empty_database(&mut client, std::slice::from_ref(&mig_run), |view| {
                verify_pg_parity_tx(view, &[bad], expected_events)
            })
            .unwrap()
            .unwrap_err();
        assert!(matches!(
            err,
            SplitError::ParityMismatch { kind, .. } if kind == expected_kind
        ));
        let db = server.db.lock().unwrap();
        assert!(db.runs.is_empty() && db.created_tables.is_empty() && db.schema_meta.is_empty());
    }

    // Persisted projected event count mismatch (querying brokkr_projected_events directly)
    // fails with ProjectionMismatch and rolls back cleanly!
    let err =
        PgStore::migrate_empty_database(&mut client, std::slice::from_ref(&mig_run), |view| {
            server.db.lock().unwrap().proj_events.clear();
            verify_pg_parity_tx(view, &[base_run()], 1)
        })
        .unwrap()
        .unwrap_err();
    assert!(matches!(
        err,
        SplitError::ProjectionMismatch {
            expected_events: 1,
            indexed_events: 0,
            ..
        }
    ));
    assert!(server.db.lock().unwrap().runs.is_empty());
    assert!(server.db.lock().unwrap().created_tables.is_empty());

    assert_pg_migration_timestamp_tie_break(&server, &mut client, mig_run, base_run());
}

fn assert_refuses_non_empty_coordination_and_projection_pg(db_path: &std::path::Path) {
    // Queue-only database refused atomically.
    let pg_queue_only = MockPgServer::start();
    {
        let q_store = PgStore::connect(&pg_queue_only.config()).unwrap();
        let entry = brokkr_store::NewEntry {
            payload: r#"{"kind":"launch"}"#,
            priority: 0,
            waits: &[],
        };
        q_store.enqueue(&entry, "2026-11-28T00:00:00Z").unwrap();
    }
    let err_q = migrate_to_postgres(
        &MigrateSource::Sqlite(db_path.to_path_buf()),
        &pg_queue_only.config(),
    )
    .unwrap_err();
    assert!(matches!(err_q, SplitError::PgTargetNotEmpty(ref u) if !u.contains(":pw@")));
    assert!(pg_queue_only.db.lock().unwrap().runs.is_empty());

    // Cooldown-only database refused atomically.
    let pg_cd_only = MockPgServer::start();
    {
        let cd_store = PgStore::connect(&pg_cd_only.config()).unwrap();
        let cd_ev = NewEvent {
            event_type: EventType::EffectFailed,
            payload: json!({
                "effect_id": "eff-1",
                "attempt_id": "att-1",
                "waits": [{
                    "provider": "anthropic",
                    "route": "sonnet",
                    "until": "2026-11-28T13:00:00Z",
                    "words": "rate limited",
                    "retry_after_seconds": 60,
                    "seconds": 60,
                    "rounds": 1
                }]
            }),
            causation_id: None,
            attempt_id: Some("att-1"),
            ts: "2026-11-28T11:59:00Z",
        }
        .seal("cd-only-run", 1, "e1".into(), ZERO_HASH);
        cd_store.apply_cooldowns("cd-only-run", &[cd_ev]).unwrap();
    }
    let err_cd = migrate_to_postgres(
        &MigrateSource::Sqlite(db_path.to_path_buf()),
        &pg_cd_only.config(),
    )
    .unwrap_err();
    assert!(matches!(err_cd, SplitError::PgTargetNotEmpty(_)));

    // Projection-only database refused atomically.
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
        &MigrateSource::Sqlite(db_path.to_path_buf()),
        &pg_proj_only.config(),
    )
    .unwrap_err();
    assert!(matches!(err2, SplitError::PgTargetNotEmpty(ref u) if !u.contains(":pw@")));
}

fn assert_pg_migration_timestamp_tie_break(
    server: &MockPgServer,
    client: &mut PgClient,
    mig_run: PgMigrationRun<'_>,
    base: SourceRun,
) {
    // Timestamp tie-break sorting (equal created_at tie-breaks by run_id).
    let m2 = sample_manifest("par-feat-2");
    let m2_json = serde_json::to_string(&m2).unwrap();
    let e2 = sealed_env(
        "par-0",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "par-feat-2", "manifest": m2 }),
        "2026-11-28T10:00:00Z",
    );
    let meta2 = RunMetadata {
        feature: "par-feat-2".into(),
        created_at: "2026-11-28T10:00:00Z".into(),
        list_order: Some(1),
    };
    let run2 = SourceRun {
        run_id: "par-0".into(),
        manifest_json: m2_json.clone(),
        metadata: meta2.clone(),
        events: vec![e2.clone()],
        ndjson: export_canonical_ndjson(std::slice::from_ref(&e2)).unwrap(),
        expected_listing: (
            "par-0".into(),
            "par-feat-2".into(),
            "2026-11-28T10:00:00Z".into(),
        ),
    };
    let mig_runs = [
        mig_run,
        PgMigrationRun {
            run_id: "par-0",
            manifest_json: &m2_json,
            metadata: &meta2,
            events: std::slice::from_ref(&e2),
        },
    ];
    assert!(PgStore::migrate_empty_database(client, &mig_runs, |view| {
        verify_pg_parity_tx(view, &[base, run2], 2)
    })
    .unwrap()
    .unwrap());
    let pg = PgStore::connect_read_only(&server.config()).unwrap();
    assert_eq!(pg.list_runs().unwrap().len(), 2);
}

#[test]
fn migrate_with_explicit_from_validates_supplied_realms_map() {
    let tmp = tempfile::tempdir().unwrap();
    let split_dir = tmp.path().join("split");
    let paths = crate::store_target::FsStorePaths::of(&split_dir);
    let _log = FsEventLog::open(&paths.runs).unwrap();
    let bad_realms = tmp.path().join("missing-realms.json");
    let pg = MockPgServer::start();

    let err = migrate(
        tmp.path(),
        MigrateArgs {
            from: Some(format!("fs:{}", split_dir.display())),
            to: pg.url(),
            journal: JournalArgs {
                realms: Some(bad_realms.clone()),
                db: None,
            },
        },
    )
    .unwrap_err();
    assert_missing_realms_error(&err, &bad_realms);
    assert!(pg.db.lock().unwrap().created_tables.is_empty());
}

fn assert_missing_realms_error(err: &anyhow::Error, expected: &std::path::Path) {
    assert!(
        matches!(
            err.downcast_ref::<brokkr_runtime::WorldError>(),
            Some(brokkr_runtime::WorldError::Missing(path)) if std::path::Path::new(path) == expected
        ),
        "expected WorldError::Missing for {}, got: {err:?}",
        expected.display()
    );
}
