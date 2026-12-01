//! Tests for PostgreSQL migration sequence rollback invariance (Finding 3),
//! single-snapshot `REPEATABLE READ READ ONLY` doctor parity (Finding 4), and
//! projected `bundle_name` parity/decoding checks (Finding 11).

use std::sync::Arc;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{EventLog, ProjectionStore, RunMetadata};
use brokkr_store::StoreError;
use serde_json::json;

use crate::test_support::{sample_manifest, sealed_env, MockPgServer};
use crate::{PgClient, PgMigrationRun, PgStore};

#[test]
fn migration_rollback_leaves_list_order_identical_on_next_import() {
    let srv = MockPgServer::start();
    // Pre-initialize empty target schema before migration.
    let store = PgStore::connect(&srv.config()).unwrap();

    let m1 = sample_manifest("feat-1");
    let m2 = sample_manifest("feat-2");
    let m1_json = serde_json::to_string(&m1).unwrap();
    let m2_json = serde_json::to_string(&m2).unwrap();
    let e1 = sealed_env(
        "mig-ord-1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "feat-1", "manifest": m1 }),
        "2026-11-28T10:00:00Z",
    );
    let e2 = sealed_env(
        "mig-ord-2",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "feat-2", "manifest": m2 }),
        "2026-11-28T10:01:00Z",
    );
    let meta1 = RunMetadata {
        feature: "feat-1".into(),
        created_at: "2026-11-28T10:00:00Z".into(),
        list_order: Some(0),
    };
    let meta2 = RunMetadata {
        feature: "feat-2".into(),
        created_at: "2026-11-28T10:01:00Z".into(),
        list_order: Some(1),
    };
    let batch = [
        PgMigrationRun {
            run_id: "mig-ord-1",
            manifest_json: &m1_json,
            metadata: &meta1,
            events: std::slice::from_ref(&e1),
        },
        PgMigrationRun {
            run_id: "mig-ord-2",
            manifest_json: &m2_json,
            metadata: &meta2,
            events: std::slice::from_ref(&e2),
        },
    ];

    let mut client = PgClient::connect(&srv.config()).unwrap();
    // 0. Duplicate run_id inside batch fails create_run_with_metadata_order and rolls back cleanly.
    let dup_batch = [
        PgMigrationRun {
            run_id: "mig-ord-1",
            manifest_json: &m1_json,
            metadata: &meta1,
            events: std::slice::from_ref(&e1),
        },
        PgMigrationRun {
            run_id: "mig-ord-1",
            manifest_json: &m1_json,
            metadata: &meta1,
            events: std::slice::from_ref(&e1),
        },
    ];
    assert!(matches!(
        PgStore::migrate_empty_database(&mut client, &dup_batch, |_| Ok::<(), ()>(())),
        Err(StoreError::RunExists(_))
    ));
    assert_eq!(srv.db.lock().unwrap().run_next_order, 0);

    // 1. Roll back on verify failure: sequence must NOT advance.
    let err = PgStore::migrate_empty_database(&mut client, &batch, |_| Err("parity-abort"))
        .unwrap()
        .unwrap_err();
    assert_eq!(err, "parity-abort");
    assert_eq!(srv.db.lock().unwrap().run_next_order, 0);

    // 2. Empty migration commits without advancing sequence.
    assert!(
        PgStore::migrate_empty_database(&mut client, &[], |_| Ok::<(), ()>(()))
            .unwrap()
            .unwrap()
    );
    assert_eq!(srv.db.lock().unwrap().run_next_order, 0);

    // 3. Successful migration assigns deterministic 1..=2 list_order and syncs sequence.
    assert!(
        PgStore::migrate_empty_database(&mut client, &batch, |_| Ok::<(), ()>(()))
            .unwrap()
            .unwrap()
    );
    assert_eq!(
        store.run_metadata("mig-ord-1").unwrap().unwrap().list_order,
        Some(1)
    );
    assert_eq!(
        store.run_metadata("mig-ord-2").unwrap().unwrap().list_order,
        Some(2)
    );

    // 4. Subsequent live create_run continues cleanly at list_order = 3.
    store.create_run("live-after-mig", &m1).unwrap();
    assert_eq!(
        store
            .run_metadata("live-after-mig")
            .unwrap()
            .unwrap()
            .list_order,
        Some(3)
    );
}

#[test]
fn doctor_snapshot_checks_bundle_name_and_isolates_concurrent_commits() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let m = sample_manifest("pg-snap");
    let e1 = sealed_env(
        "pg-snap-1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "pg-snap", "manifest": m }),
        "2026-11-28T10:00:00Z",
    );
    let e2 = sealed_env(
        "pg-snap-1",
        2,
        &e1.event_hash,
        EventType::PhaseEntered,
        json!({ "phase": "verify" }),
        "2026-11-28T10:01:00Z",
    );

    store.create_run("pg-snap-1", &m).unwrap();
    store
        .append_envelopes("pg-snap-1", (0, ZERO_HASH), std::slice::from_ref(&e1))
        .unwrap();
    store.rebuild_from(&store).unwrap();

    // 1. Concurrent writer commits seq 2 + projection updates AFTER event log read
    //    inside doctor's REPEATABLE READ READ ONLY snapshot -> no false divergence.
    let e2_clone = e2.clone();
    {
        let mut db = srv.db.lock().unwrap();
        db.queries.clear();
        db.on_query = Some((
            "SELECT run_id, feature, bundle_name, created_at, head_seq, head_hash FROM brokkr_projected_runs".into(),
            Arc::new(move |db| {
                let env_json = serde_json::to_string(&e2_clone).unwrap();
                db.events.insert(
                    ("pg-snap-1".into(), 2),
                    (
                        e2_clone.event_type.as_str().into(),
                        e2_clone.event_hash.clone(),
                        e2_clone.previous_hash.clone(),
                        e2_clone.recorded_at.clone(),
                        env_json,
                    ),
                );
                let hdr = db.proj_runs.get_mut("pg-snap-1").unwrap();
                hdr.3 = 2;
                hdr.4 = e2_clone.event_hash.clone();
                db.proj_events.insert(
                    ("pg-snap-1".into(), 2),
                    (
                        e2_clone.event_id.clone(),
                        e2_clone.event_type.as_str().into(),
                        None,
                        None,
                        e2_clone.event_hash.clone(),
                        e2_clone.recorded_at.clone(),
                        e2_clone.payload.to_string(),
                    ),
                );
            }),
        ));
    }
    let (verified, parity_res) = store.inspect_doctor_snapshot().unwrap();
    assert_eq!(verified[0].events.len(), 1);
    let parity = parity_res.unwrap();
    assert_eq!(
        (
            parity.projected_runs,
            parity.orphan_runs,
            parity.unindexed_runs,
            parity.lagging_runs,
            parity.divergent_runs
        ),
        (1, 0, 0, 0, 0)
    );
    assert!(srv
        .db
        .lock()
        .unwrap()
        .queries
        .iter()
        .any(|q| q == "BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"));

    assert_bundle_name_and_error_cases(&srv, &store, &m, &e1.event_hash);
}

fn assert_bundle_name_and_error_cases(
    srv: &MockPgServer,
    store: &PgStore,
    m: &serde_json::Value,
    e1_hash: &str,
) {
    // 2. Mismatched bundle_name on synced run -> divergent (not synced).
    srv.db
        .lock()
        .unwrap()
        .proj_runs
        .get_mut("pg-snap-1")
        .unwrap()
        .1 = "wrong-bundle".into();
    let (_, p_sync_bad_bundle) = store.inspect_doctor_snapshot().unwrap();
    let p_sync = p_sync_bad_bundle.unwrap();
    assert_eq!((p_sync.divergent_runs, p_sync.lagging_runs), (1, 0));

    // 3. Mismatched bundle_name on lagging run (head_seq 1 < 2) -> divergent (not lagging).
    {
        let mut db = srv.db.lock().unwrap();
        let hdr = db.proj_runs.get_mut("pg-snap-1").unwrap();
        hdr.3 = 1;
        hdr.4 = e1_hash.to_string();
        db.proj_events.remove(&("pg-snap-1".into(), 2));
    }
    let (_, p_lag_bad_bundle) = store.inspect_doctor_snapshot().unwrap();
    let p_lag = p_lag_bad_bundle.unwrap();
    assert_eq!((p_lag.divergent_runs, p_lag.lagging_runs), (1, 0));

    // 4. Already-divergent run (wrong feature) + wrong bundle_name -> divergent == 1 (no double count).
    srv.db
        .lock()
        .unwrap()
        .proj_runs
        .get_mut("pg-snap-1")
        .unwrap()
        .0 = "wrong-feat".into();
    let (_, p_double) = store.inspect_doctor_snapshot().unwrap();
    assert_eq!(p_double.unwrap().divergent_runs, 1);

    // 5. Unindexed run alongside tampered bundle_name does not panic or double count.
    store.create_run("pg-snap-unidx", m).unwrap();
    let (_, p_with_unidx) = store.inspect_doctor_snapshot().unwrap();
    let pu = p_with_unidx.unwrap();
    assert_eq!((pu.unindexed_runs, pu.divergent_runs), (1, 1));

    // 6. Invalid escape in stored bundle_name -> verified log succeeds, projection returns Err.
    srv.db
        .lock()
        .unwrap()
        .proj_runs
        .get_mut("pg-snap-1")
        .unwrap()
        .1 = r"bad\escape".into();
    let (verified_ok, proj_err) = store.inspect_doctor_snapshot().unwrap();
    assert_eq!(verified_ok.len(), 2);
    assert!(matches!(proj_err, Err(StoreError::Io(_))));

    // 7. Server error at BEGIN propagates as Err(StoreError::Io(_)).
    srv.db.lock().unwrap().force_next_error =
        Some(("08006".into(), "snapshot begin failed".into()));
    assert!(matches!(
        store.inspect_doctor_snapshot(),
        Err(StoreError::Io(_))
    ));
}
