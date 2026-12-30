//! Offline conformance and edge-case tests for `PgEventLog`,
//! `PgProjectionStore`, `PgCoordinationStore`, `PgStore`, and
//! `Journal<PgEventLog, PgProjectionStore, PgCoordinationStore>` over the
//! in-process mock PostgreSQL v3 server.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{ChainError, EventEnvelope, EventType};
use brokkr_store::ports::{
    ClaimOutcome, CoordinationStore, EventLog, Journal, NewEvent, ProjectionStore, RunMetadata,
};
use brokkr_store::StoreError;
use serde_json::{json, Value};

use crate::test_support::{
    claim_admitting, sample_manifest, sealed_env, MockPgServer, MockSearchPath,
};
use crate::{PgCoordinationStore, PgError, PgEventLog, PgProjectionStore, PgStore};
use effect_started::effect_started_after;
use pg_queries::assert_no_mutating_queries;

#[path = "../../../tests/support/effect_started.rs"]
mod effect_started;
#[path = "../../../tests/support/pg_queries.rs"]
mod pg_queries;

/// Whether an empty-database migration of `run` alone, its parity check
/// passing, is admitted.
fn migration_admitted(client: &mut crate::PgClient, run: &crate::PgMigrationRun<'_>) -> bool {
    PgStore::migrate_empty_database(client, std::slice::from_ref(run), |_| Ok::<(), ()>(()))
        .unwrap()
        .unwrap()
}

/// A mock server and its store, holding the one run `m-run-1`, started and
/// projected.
fn started_edge_run() -> (MockPgServer, PgStore) {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    import_edge_run(&store);
    (srv, store)
}

fn import_edge_run(store: &PgStore) {
    let m1 = sample_manifest("edge-1");
    let e1 = sealed_env(
        "m-run-1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "edge-1", "manifest": m1 }),
        "2026-11-28T10:00:00Z",
    );
    store
        .import_run_stream("m-run-1", &m1, std::slice::from_ref(&e1))
        .unwrap();
    store.rebuild_from(store).unwrap();
}

#[test]
fn pg_claim_lookup_uses_partial_index_and_returns_every_exact_match() {
    let (srv, store) = started_edge_run();
    let lease = "1:worker\\\0";
    let encoded = crate::schema::encode_pg_text(lease);
    {
        let mut db = srv.db.lock().unwrap();
        assert!(db.queries.iter().any(|q| q == "CREATE INDEX IF NOT EXISTS brokkr_runs_claim_lease_idx ON brokkr_runs (md5(claim_lease)) WHERE claim_lease IS NOT NULL"));
        assert!(!db
            .queries
            .iter()
            .any(|q| q.contains("brokkr_events_genesis_idx")));
        db.run_claim_leases
            .insert("m-run-1".into(), encoded.to_string());
        db.run_claim_leases
            .insert("m-run-2".into(), encoded.to_string());
        db.run_claim_leases
            .insert("other".into(), "1:worker".into());
        db.queries.clear();
    }
    assert_eq!(
        store.find_run_by_claim_lease(lease).unwrap(),
        ["m-run-1", "m-run-2"]
    );
    assert_eq!(
        srv.db.lock().unwrap().queries,
        ["SELECT run_id FROM brokkr_runs WHERE md5(claim_lease) = md5($1) AND claim_lease = $1 ORDER BY run_id ASC"]
    );
    assert_eq!(
        store.find_run_by_claim_lease("2:worker").unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn journal_end_to_end_over_split_pg_ports_and_unified_pg_store() {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let journal = PgStore::connect(&cfg).expect("pg store").into_dyn_journal();

    // The borrowed, boxed coordinator must preserve the no-lease answer.
    let coord = journal.coordination();
    assert!(!CoordinationStore::may_hold_cooldown_append_lock(&coord));
    assert!(coord.lock_cooldown_append().unwrap().is_none());

    let m = sample_manifest("slice-3-feature");
    journal.create_run("run-alpha", &m).expect("create run");
    assert!(matches!(
        journal.create_run("run-alpha", &m),
        Err(StoreError::RunExists(id)) if id == "run-alpha"
    ));

    let e1 = journal
        .append_event(
            "run-alpha",
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({ "feature": "slice-3-feature", "manifest": m }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-11-27T10:00:00Z",
            },
        )
        .expect("append RunStarted");
    assert_eq!(e1.seq, 1);

    let stale = journal.append_if_head(
        "run-alpha",
        (0, ZERO_HASH),
        NewEvent {
            event_type: EventType::PhaseEntered,
            payload: json!({ "note": "stale" }),
            causation_id: Some(&e1.event_id),
            attempt_id: None,
            ts: "2026-11-27T10:00:01Z",
        },
    );
    assert!(matches!(
        stale,
        Err(StoreError::HeadMoved {
            expected_seq: 0,
            found_seq: 1
        })
    ));

    let e2 = journal
        .append_if_head(
            "run-alpha",
            (e1.seq, &e1.event_hash),
            NewEvent {
                event_type: EventType::PhaseEntered,
                payload: json!({ "phase": "build" }),
                causation_id: Some(&e1.event_id),
                attempt_id: Some("att-1"),
                ts: "2026-11-27T10:00:02Z",
            },
        )
        .expect("append RunAnnotated");
    assert_eq!(e2.seq, 2);

    assert_eq!(
        journal.event_log().head("run-alpha").unwrap(),
        (2, e2.event_hash.clone())
    );
    assert_eq!(
        journal
            .event_log()
            .read_stream("run-alpha", 2)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(journal.event_log().manifest("run-alpha").unwrap(), m);
    assert_eq!(
        journal.event_log().list_run_ids().unwrap(),
        vec!["run-alpha".to_string()]
    );

    let ndjson = journal.export_ndjson("run-alpha").expect("export ndjson");

    verify_unified_import_and_rebuild(&m, &ndjson, &e2.event_hash);

    // Verify FOR UPDATE locking on append_envelopes.
    let queries = srv.db.lock().unwrap().queries.clone();
    assert!(queries
        .iter()
        .any(|q| q.contains("SELECT manifest_json FROM brokkr_runs WHERE run_id = $1 FOR UPDATE")));
}

fn verify_unified_import_and_rebuild(m: &Value, ndjson: &str, expected_hash: &str) {
    // Import into a second server via unified PgStore + Journal<&PgStore, &PgStore, &PgStore>.
    let srv2 = MockPgServer::start();
    let unified = PgStore::connect(&srv2.config()).expect("unified pg store");
    let unified_journal = Journal::new(&unified, &unified, &unified).unwrap();
    let imported = unified_journal
        .import_ndjson("run-alpha", m, ndjson)
        .expect("import ndjson");
    assert_eq!(imported, 2);
    assert_eq!(
        unified.head("run-alpha").unwrap(),
        (2, expected_hash.to_string())
    );
    assert_eq!(unified.read_stream("run-alpha", 1).unwrap().len(), 2);
    assert_eq!(unified.manifest("run-alpha").unwrap(), *m);
    assert_eq!(
        unified.list_run_ids().unwrap(),
        vec!["run-alpha".to_string()]
    );
    assert_eq!(
        unified.list_runs().unwrap(),
        vec![(
            "run-alpha".to_string(),
            "slice-3-feature".to_string(),
            "2026-11-27T10:00:00Z".to_string()
        )]
    );

    // Unified PgStore also implements create_run / append_envelopes / rebuild_from directly.
    unified
        .create_run("run-beta", &sample_manifest("beta"))
        .expect("beta");
    let b1 = sealed_env(
        "run-beta",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "beta" }),
        "2026-11-27T11:00:00Z",
    );
    unified
        .append_envelopes("run-beta", (0, ZERO_HASH), std::slice::from_ref(&b1))
        .expect("append beta");
    assert_eq!(unified.rebuild_from(&unified).unwrap(), 3);
    assert_eq!(unified.list_runs().unwrap().len(), 2);
}

#[test]
fn single_export_persists_arrival_across_postgres_connections() {
    let (_source, store) = started_edge_run();
    let events = store.read_stream("m-run-1", 1).unwrap();
    let server = MockPgServer::start();
    let cfg = server.config();
    let log = PgStore::connect(&cfg).unwrap();
    let arrival = brokkr_store::Arrival {
        imported_at: "2026-12-10T00:00:01Z".into(),
        imported_from: "foreign.ndjson".into(),
    };
    assert!(matches!(
        log.adopt_run_stream("m-run-1", &sample_manifest("foreign").try_into().unwrap(), &events, &arrival),
        Err(StoreError::InvalidManifest { run_id, reason: brokkr_store::ManifestRefusal::Unattested })
            if run_id == "m-run-1"
    ));
    assert!(matches!(log.arrival("m-run-1"), Err(StoreError::RunNotFound(id)) if id == "m-run-1"));
    let stream = store.into_dyn_journal().export_ndjson("m-run-1").unwrap();
    let writer = log.into_dyn_journal();
    let receipt = writer
        .import_run(
            &stream,
            &Default::default(),
            std::path::Path::new(r#"a"b\c.ndjson"#),
        )
        .unwrap();
    assert_eq!(
        writer.event_log().arrival("m-run-1").unwrap(),
        Some(receipt.arrival.clone())
    );
    let reader = PgStore::connect_read_only(&cfg).unwrap();
    assert_eq!(reader.arrival("m-run-1").unwrap(), Some(receipt.arrival));
    server
        .db
        .lock()
        .unwrap()
        .omit_tables
        .insert("brokkr_arrivals".into());
    assert_eq!(reader.arrival("m-run-1").unwrap(), None);
}

#[test]
fn event_log_error_and_corruption_paths() {
    let srv = MockPgServer::start();
    let log = PgEventLog::connect(&srv.config()).expect("connect");
    let m = sample_manifest("err-test");

    assert!(matches!(
        log.head("missing"),
        Err(StoreError::RunNotFound(_))
    ));
    assert!(matches!(
        log.read_stream("missing", 1),
        Err(StoreError::RunNotFound(_))
    ));
    assert!(matches!(
        log.manifest("missing"),
        Err(StoreError::RunNotFound(_))
    ));
    assert!(matches!(
        log.run_metadata("missing"),
        Err(StoreError::RunNotFound(_))
    ));
    assert!(matches!(
        log.append_envelopes("missing", (0, ZERO_HASH), &[]),
        Err(StoreError::RunNotFound(_))
    ));

    // Non-23505 server error on create_run
    srv.db.lock().unwrap().force_next_error = Some(("40001".into(), "serialization".into()));
    assert!(matches!(log.create_run("r1", &m), Err(StoreError::Io(_))));

    log.create_run("r1", &m).unwrap();
    let e1 = sealed_env(
        "r1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "err-test", "manifest": m }),
        "2026-11-27T10:00:00Z",
    );
    // Duplicate import_run_stream -> RunExists
    assert!(matches!(
        log.import_run_stream("r1", &m, std::slice::from_ref(&e1)),
        Err(StoreError::RunExists(_))
    ));

    // AppendConflict on SQLSTATE 23505 during INSERT INTO brokkr_events
    log.append_envelopes("r1", (0, ZERO_HASH), std::slice::from_ref(&e1))
        .unwrap();
    // Simulate a race where the mock DB already has seq 2 right when INSERT runs
    let e2 = sealed_env(
        "r1",
        2,
        &e1.event_hash,
        EventType::PhaseEntered,
        json!({ "note": "a" }),
        "2026-11-27T10:00:01Z",
    );
    // Corrupt stored rows: RowBeforeChain, Unparsed, SeqGap, BadHash
    {
        let mut db = srv.db.lock().unwrap();
        db.events.insert(
            ("r1".into(), 0),
            (
                "run/started".into(),
                "h".into(),
                "p".into(),
                "t".into(),
                "{}".into(),
            ),
        );
    }
    assert!(matches!(
        log.head("r1"),
        Err(StoreError::RowBeforeChain { seq: 0, .. })
    ));
    {
        let mut db = srv.db.lock().unwrap();
        db.events.remove(&("r1".into(), 0));
        db.events.get_mut(&("r1".into(), 1)).unwrap().4 = "not-json".into();
    }
    assert!(matches!(
        log.head("r1"),
        Err(StoreError::Unparsed { seq: 1, .. })
    ));
    {
        let mut db = srv.db.lock().unwrap();
        let mut wrong_seq = e1.clone();
        wrong_seq.seq = 9;
        db.events.get_mut(&("r1".into(), 1)).unwrap().4 =
            serde_json::to_string(&wrong_seq).unwrap();
    }
    assert!(matches!(
        log.head("r1"),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 9,
            expected: 1
        }))
    ));
    {
        let mut db = srv.db.lock().unwrap();
        db.events.get_mut(&("r1".into(), 1)).unwrap().4 = serde_json::to_string(&e1).unwrap();
        db.events.get_mut(&("r1".into(), 1)).unwrap().1 = "tampered-hash".into();
    }
    assert!(matches!(
        log.head("r1"),
        Err(StoreError::Chain(ChainError::BadHash { seq: 1 }))
    ));

    verify_append_conflict_and_retry(&srv, &log, &e1, &e2);
}

fn verify_append_conflict_and_retry(
    srv: &MockPgServer,
    log: &PgEventLog,
    e1: &EventEnvelope,
    e2: &EventEnvelope,
) {
    // Restore r1 and verify AppendConflict / non-23505 insert error via force_next_error
    {
        let mut db = srv.db.lock().unwrap();
        db.events.get_mut(&("r1".into(), 1)).unwrap().1 = e1.event_hash.clone();
    }
    let e2_conflict = e2.clone();
    // Inject a 23505 on the INSERT statement by pre-checking: actually test import_run_stream
    // error path and append_envelopes happy path + empty batch on existing run.
    srv.db.lock().unwrap().force_insert_event_error = Some(("23505".into(), "dup seq".into()));
    assert!(matches!(
        log.append_envelopes(
            "r1",
            (1, &e1.event_hash),
            std::slice::from_ref(&e2_conflict)
        ),
        Err(StoreError::AppendConflict { seq: 2 })
    ));
    srv.db.lock().unwrap().force_insert_event_error = Some(("40001".into(), "retry".into()));
    assert!(matches!(
        log.append_envelopes(
            "r1",
            (1, &e1.event_hash),
            std::slice::from_ref(&e2_conflict)
        ),
        Err(StoreError::Io(_))
    ));
    log.append_envelopes("r1", (1, &e1.event_hash), &[])
        .unwrap();
    log.append_envelopes("r1", (1, &e1.event_hash), &[e2_conflict])
        .unwrap();
}

#[test]
fn projection_monotonicity_repair_divergence_and_rebuild() {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let proj = PgProjectionStore::connect(&cfg).expect("connect proj");

    let e1 = sealed_env(
        "p-run",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "" }),
        "2026-11-27T10:00:00Z",
    );
    let e2 = sealed_env(
        "p-run",
        2,
        &e1.event_hash,
        EventType::PhaseEntered,
        json!({ "phase": "build" }),
        "2026-11-27T10:00:01Z",
    );
    let e3 = sealed_env(
        "p-run",
        3,
        &e2.event_hash,
        EventType::PhaseEntered,
        json!({ "phase": "verify" }),
        "2026-11-27T10:00:02Z",
    );

    srv.db.lock().unwrap().queries.clear();
    proj.apply_envelopes("p-run", None, &[])
        .expect("empty fresh");
    {
        let apply_sql = srv.db.lock().unwrap().queries.clone();
        let adv_idx = apply_sql
            .iter()
            .position(|q| q == "SELECT pg_advisory_xact_lock($1::bigint)")
            .expect("per-run projection advisory lock recorded");
        let for_update_idx = apply_sql
            .iter()
            .position(|q| {
                q == "SELECT feature, bundle_name, created_at, head_seq, head_hash FROM brokkr_projected_runs WHERE run_id = $1 FOR UPDATE"
            })
            .expect("per-run projection FOR UPDATE recorded");
        assert!(adv_idx < for_update_idx);
    }
    proj.apply_envelopes(
        "p-run",
        Some(&json!({ "created_at": "2026-11-27T09:00:00Z" })),
        &[],
    )
    .expect("empty with created_at");
    proj.apply_envelopes("p-run", None, &[])
        .expect("empty preserves existing created_at");
    assert_eq!(
        proj.list_runs().unwrap(),
        vec![("p-run".into(), "".into(), "2026-11-27T09:00:00Z".into())]
    );

    proj.apply_envelopes("p-run", None, &[e1.clone(), e2.clone()])
        .expect("apply 1..=2");
    proj.apply_envelopes("p-run", None, &[])
        .expect("empty on started");
    proj.apply_envelopes("p-run", Some(&sample_manifest("filled")), &[])
        .expect("fill feature on empty");
    assert_eq!(
        proj.list_runs().unwrap(),
        vec![(
            "p-run".into(),
            "filled".into(),
            "2026-11-27T10:00:00Z".into()
        )]
    );

    proj.apply_envelopes(
        "p-run",
        Some(&sample_manifest("filled")),
        std::slice::from_ref(&e1),
    )
    .expect("monotonic shorter prefix");
    srv.db
        .lock()
        .unwrap()
        .proj_events
        .remove(&("p-run".into(), 1));
    proj.apply_envelopes("p-run", None, &[e1.clone(), e2.clone()])
        .expect("repair missing row on equal head");
    assert!(srv
        .db
        .lock()
        .unwrap()
        .proj_events
        .contains_key(&("p-run".into(), 1)));

    srv.db
        .lock()
        .unwrap()
        .proj_events
        .remove(&("p-run".into(), 2));
    proj.apply_envelopes("p-run", None, &[e1.clone(), e2.clone(), e3.clone()])
        .expect("advance to 3");
    assert_eq!(srv.db.lock().unwrap().proj_runs["p-run"].3, 3);

    verify_projection_divergence_and_rebuild(&srv, &proj, &e1, &e2, &e3);
}

fn verify_projection_divergence_and_rebuild(
    srv: &MockPgServer,
    proj: &PgProjectionStore,
    e1: &EventEnvelope,
    e2: &EventEnvelope,
    e3: &EventEnvelope,
) {
    {
        let mut db = srv.db.lock().unwrap();
        db.proj_events.insert(
            ("p-run".into(), 99),
            (
                "id".into(),
                "run/annotated".into(),
                None,
                None,
                "h".into(),
                "t".into(),
                "{}".into(),
            ),
        );
    }
    assert!(matches!(
        proj.apply_envelopes("p-run", None, std::slice::from_ref(e1)),
        Err(StoreError::DivergentEventLog { .. })
    ));
    srv.db
        .lock()
        .unwrap()
        .proj_events
        .remove(&("p-run".into(), 99));

    srv.db
        .lock()
        .unwrap()
        .proj_events
        .remove(&("p-run".into(), 1));
    assert!(matches!(
        proj.apply_envelopes("p-run", None, std::slice::from_ref(e1)),
        Err(StoreError::DivergentEventLog { .. })
    ));
    proj.apply_envelopes("p-run", None, &[e1.clone(), e2.clone(), e3.clone()])
        .unwrap();

    let alt_e3 = sealed_env(
        "p-run",
        3,
        &e2.event_hash,
        EventType::PhaseEntered,
        json!({ "phase": "alt" }),
        "2026-11-27T10:00:02Z",
    );
    assert!(matches!(
        proj.apply_envelopes("p-run", None, &[e1.clone(), e2.clone(), alt_e3]),
        Err(StoreError::DivergentEventLog { .. })
    ));
    let alt_e4 = sealed_env(
        "p-run",
        4,
        &e3.event_hash,
        EventType::PhaseEntered,
        json!({ "phase": "ship" }),
        "2026-11-27T10:00:03Z",
    );
    srv.db.lock().unwrap().proj_runs.get_mut("p-run").unwrap().4 = "wrong-hash".into();
    assert!(matches!(
        proj.apply_envelopes("p-run", None, &[e1.clone(), e2.clone(), e3.clone(), alt_e4]),
        Err(StoreError::DivergentEventLog { .. })
    ));
    assert!(matches!(
        proj.apply_envelopes("p-run", None, &[]),
        Err(StoreError::DivergentEventLog { .. })
    ));

    verify_corrupt_projection_and_rebuild(srv, proj, e1, e2, e3);
}

fn verify_corrupt_projection_and_rebuild(
    srv: &MockPgServer,
    proj: &PgProjectionStore,
    e1: &EventEnvelope,
    e2: &EventEnvelope,
    e3: &EventEnvelope,
) {
    {
        let mut db = srv.db.lock().unwrap();
        db.proj_runs.insert(
            "z-bad".into(),
            ("".into(), "".into(), "".into(), 0, "not-zero".into()),
        );
        db.proj_runs.insert(
            "neg-bad".into(),
            ("".into(), "".into(), "".into(), -1, ZERO_HASH.into()),
        );
    }
    assert!(matches!(
        proj.apply_envelopes("z-bad", None, &[]),
        Err(StoreError::DivergentEventLog { .. })
    ));
    assert!(matches!(
        proj.apply_envelopes("neg-bad", None, &[]),
        Err(StoreError::DivergentEventLog { .. })
    ));
    srv.db.lock().unwrap().proj_runs.get_mut("p-run").unwrap().4 = e3.event_hash.clone();
    // Gap detection on empty batch: deleting seq 2 while head_seq == 3 must refuse!
    let saved_e2 = srv
        .db
        .lock()
        .unwrap()
        .proj_events
        .remove(&("p-run".into(), 2))
        .expect("seq 2 present");
    assert!(matches!(
        proj.apply_envelopes("p-run", None, &[]),
        Err(StoreError::DivergentEventLog { .. })
    ));
    srv.db
        .lock()
        .unwrap()
        .proj_events
        .insert(("p-run".into(), 2), saved_e2);

    for bad_payload in ["not-json", r#"{"different":true}"#] {
        srv.db
            .lock()
            .unwrap()
            .proj_events
            .get_mut(&("p-run".into(), 1))
            .unwrap()
            .6 = bad_payload.into();
        assert!(matches!(
            proj.apply_envelopes("p-run", None, &[e1.clone(), e2.clone(), e3.clone()]),
            Err(StoreError::DivergentEventLog { .. })
        ));
    }

    verify_unstarted_metadata_and_rebuild(srv, proj, e1, e2, e3);
}

fn verify_unstarted_metadata_and_rebuild(
    srv: &MockPgServer,
    proj: &PgProjectionStore,
    e1: &EventEnvelope,
    e2: &EventEnvelope,
    e3: &EventEnvelope,
) {
    let cfg = srv.config();
    let log = PgEventLog::connect(&cfg).expect("connect log");
    log.create_run("p-run", &sample_manifest("rebuilt"))
        .unwrap();
    log.append_envelopes(
        "p-run",
        (0, ZERO_HASH),
        &[e1.clone(), e2.clone(), e3.clone()],
    )
    .unwrap();
    assert_eq!(proj.rebuild_from(&log).unwrap(), 3);
    // Unstarted run preserves feature and created_at via run_metadata across rebuild_from.
    let unstarted_manifest = json!({
        "engine": "0.15.2",
        "feature": "queued-feat",
        "bundle_name": "fast",
        "created_at": "2026-11-27T08:30:00Z"
    });
    log.create_run("unstarted-run", &unstarted_manifest)
        .unwrap();
    assert_eq!(
        log.run_metadata("unstarted-run").unwrap(),
        Some(RunMetadata {
            feature: "queued-feat".into(),
            created_at: "2026-11-27T08:30:00Z".into(),
            list_order: Some(2),
        })
    );
    let unified = PgStore::connect(&cfg).expect("connect unified");
    assert_eq!(
        unified.run_metadata("unstarted-run").unwrap(),
        log.run_metadata("unstarted-run").unwrap()
    );
    let before_rebuild = srv.db.lock().unwrap().queries.len();
    assert_eq!(proj.rebuild_from(&log).unwrap(), 3);
    assert_eq!(
        proj.list_runs().unwrap(),
        vec![
            (
                "unstarted-run".into(),
                "queued-feat".into(),
                "2026-11-27T08:30:00Z".into()
            ),
            (
                "p-run".into(),
                "rebuilt".into(),
                "2026-11-27T10:00:00Z".into()
            ),
        ]
    );
    let queries = srv.db.lock().unwrap().queries.clone();
    let rebuild_sql = &queries[before_rebuild..];
    let lock_idx = rebuild_sql
        .iter()
        .position(|q| {
            q == "LOCK TABLE brokkr_projected_runs, brokkr_projected_events IN EXCLUSIVE MODE"
        })
        .expect("LOCK TABLE recorded");
    let select_runs_idx = rebuild_sql
        .iter()
        .position(|q| q == "SELECT run_id FROM brokkr_runs ORDER BY run_id ASC")
        .expect("event-log run list SELECT recorded");
    let select_events_idx = rebuild_sql
        .iter()
        .position(|q| q.starts_with("SELECT seq, event_hash, envelope_json FROM brokkr_events"))
        .expect("event-log events SELECT recorded");
    let delete_events_idx = rebuild_sql
        .iter()
        .position(|q| q == "DELETE FROM brokkr_projected_events")
        .expect("DELETE projected_events recorded");
    let delete_runs_idx = rebuild_sql
        .iter()
        .position(|q| q == "DELETE FROM brokkr_projected_runs")
        .expect("DELETE projected_runs recorded");
    assert!(lock_idx < select_runs_idx);
    assert!(select_runs_idx < select_events_idx);
    assert!(select_events_idx < delete_events_idx);
    assert!(delete_events_idx < delete_runs_idx);
}

#[test]
fn canonical_json_preserves_negative_zero_exponent_and_nul_alongside_jsonb() {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let journal = PgStore::connect(&cfg).unwrap().into_dyn_journal();
    let manifest = json!({
        "engine": "0.15.2",
        "feature": "canon-json",
        "bundle_name": "fast",
        "neg_zero": -0.0_f64,
        "big_exp": 1e16_f64,
        "flag": true,
        "empty": null,
        "items": ["ok"]
    });
    journal.create_run("canon-run", &manifest).unwrap();
    assert!(srv.db.lock().unwrap().runs_jsonb["canon-run"].is_some());

    let e1 = journal
        .append_event(
            "canon-run",
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({
                    "feature": "canon-json",
                    "manifest": manifest,
                    "neg_zero": -0.0_f64,
                    "big_exp": 1e16_f64,
                }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-11-27T10:00:00Z",
            },
        )
        .unwrap();
    let e2 = journal
        .append_event(
            "canon-run",
            NewEvent {
                event_type: EventType::PhaseEntered,
                payload: json!({
                    "phase": "build",
                    "nul_str": "a\u{0000}b",
                    "nul_arr": ["x\u{0000}y"],
                    "k\u{0000}ey": 1
                }),
                causation_id: Some(&e1.event_id),
                attempt_id: None,
                ts: "2026-11-27T10:00:01Z",
            },
        )
        .unwrap();
    {
        let db = srv.db.lock().unwrap();
        assert!(db.events_jsonb[&("canon-run".into(), 1)].is_some());
        assert!(db.events_jsonb[&("canon-run".into(), 2)].is_none());
        assert!(db.proj_events_jsonb[&("canon-run".into(), 1)].is_some());
        assert!(db.proj_events_jsonb[&("canon-run".into(), 2)].is_none());
    }

    let loaded = journal.load_verified("canon-run").unwrap();
    assert_eq!(
        serde_json::to_string(&loaded).unwrap(),
        serde_json::to_string(&[&e1, &e2]).unwrap()
    );
    assert_eq!(journal.reindex().unwrap(), 2);

    let ndjson = journal.export_ndjson("canon-run").unwrap();
    assert!(ndjson.contains("-0.0"));
    assert!(ndjson.contains("\\u0000"));
    let srv2 = MockPgServer::start();
    let store2 = PgStore::connect(&srv2.config()).unwrap();
    let j2 = Journal::new(&store2, &store2, &store2).unwrap();
    assert_eq!(
        j2.import_ndjson("canon-run", &manifest, &ndjson).unwrap(),
        2
    );
    assert_eq!(
        serde_json::to_string(&j2.load_verified("canon-run").unwrap()).unwrap(),
        serde_json::to_string(&[&e1, &e2]).unwrap()
    );
}

#[test]
fn schema_compatibility_refuses_legacy_columns_checks_and_version() {
    for (table, col, kind) in [
        ("brokkr_runs", "manifest_json", "log"),
        ("brokkr_events", "envelope_json", "log"),
        ("brokkr_projected_runs", "created_at", "proj"),
        ("brokkr_projected_events", "payload_json", "proj"),
    ] {
        let srv = MockPgServer::start();
        srv.db
            .lock()
            .unwrap()
            .omit_columns
            .insert((table.to_string(), col.to_string()));
        let cfg = srv.config();
        let err = match kind {
            "log" => PgEventLog::connect(&cfg).err().expect("legacy log error"),
            _ => PgProjectionStore::connect(&cfg)
                .err()
                .expect("legacy proj error"),
        };
        assert!(matches!(err, PgError::IncompatibleSchema(_)), "got {err}");
        assert_eq!(err.sqlstate(), None);
        let _ = err.into_store_error();
    }

    let srv_chk = MockPgServer::start();
    srv_chk.db.lock().unwrap().omit_checks.insert((
        "brokkr_provider_cooldowns".to_string(),
        "brokkr_cooldown_window_chk".to_string(),
    ));
    assert!(matches!(
        PgCoordinationStore::connect(&srv_chk.config()),
        Err(PgError::IncompatibleSchema(_))
    ));

    for (component, legacy_ver) in [("event_log", 1), ("coordination", 2)] {
        let srv_ver = MockPgServer::start();
        srv_ver
            .db
            .lock()
            .unwrap()
            .schema_meta
            .insert(component.to_string(), legacy_ver);
        let res = if component == "event_log" {
            PgEventLog::connect(&srv_ver.config()).map(|_| ())
        } else {
            PgCoordinationStore::connect(&srv_ver.config()).map(|_| ())
        };
        assert!(matches!(res, Err(PgError::IncompatibleSchema(_))));
    }
}

#[test]
fn schema_compatibility_verifies_advisory_lock_index_order_types_and_check_defs() {
    // Verify advisory lock is the first statement after BEGIN, and missing priority
    // fails cleanly before CREATE INDEX runs (never raw SQLSTATE 42703).
    let srv_order = MockPgServer::start();
    srv_order
        .db
        .lock()
        .unwrap()
        .omit_columns
        .insert(("brokkr_queue_entries".into(), "priority".into()));
    assert!(matches!(
        PgCoordinationStore::connect(&srv_order.config()),
        Err(PgError::IncompatibleSchema(_))
    ));
    {
        let db = srv_order.db.lock().unwrap();
        assert_eq!(db.queries[0], "BEGIN");
        assert_eq!(db.queries[1], "SELECT pg_advisory_xact_lock($1::bigint)");
        assert!(db.queries.iter().all(|q| !q.starts_with("CREATE INDEX")));
        assert!(!db.schema_meta.contains_key("coordination"));
    }

    // Projection schema installs no redundant secondary indexes (list_runs sorts in Rust)
    // and drops the legacy brokkr_projected_runs_created_idx on reconnect to v3 databases.
    let srv_proj_idx = MockPgServer::start();
    {
        let mut db = srv_proj_idx.db.lock().unwrap();
        db.schema_meta
            .insert("projection".into(), crate::schema::CURRENT_SCHEMA_VERSION);
        db.indexes.insert(
            ("public".into(), "brokkr_projected_runs_created_idx".into()),
            "brokkr_projected_runs".into(),
        );
    }
    let _proj = PgProjectionStore::connect(&srv_proj_idx.config()).unwrap();
    {
        let db = srv_proj_idx.db.lock().unwrap();
        assert!(db.queries.iter().all(|q| !q.starts_with("CREATE INDEX")));
        assert!(!db
            .indexes
            .contains_key(&("public".into(), "brokkr_projected_runs_created_idx".into())));
        assert!(db
            .queries
            .iter()
            .any(|q| q == "DROP INDEX IF EXISTS \"public\".\"brokkr_projected_runs_created_idx\""));
    }

    // Wrong column data_type, non-nullable JSONB mirror, or nullable canonical TEXT must fail.
    for (table, col, dtype, nullable) in [
        ("brokkr_runs", "manifest_json", "jsonb", "NO"),
        ("brokkr_runs", "manifest", "jsonb", "NO"),
        ("brokkr_runs", "manifest_json", "text", "YES"),
    ] {
        let srv_meta = MockPgServer::start();
        srv_meta
            .db
            .lock()
            .unwrap()
            .override_column_meta
            .insert((table.into(), col.into()), (dtype.into(), nullable.into()));
        assert!(matches!(
            PgEventLog::connect(&srv_meta.config()),
            Err(PgError::IncompatibleSchema(_))
        ));
        assert!(!srv_meta
            .db
            .lock()
            .unwrap()
            .schema_meta
            .contains_key("event_log"));
    }

    // Weakened or malformed CHECK constraint definitions must fail before recording schema version.
    for bad_def in [
        "CHECK ((until_at >= recorded_at))",
        "UNIQUE (until_at)",
        "bad",
    ] {
        let srv_def = MockPgServer::start();
        srv_def.db.lock().unwrap().override_check_defs.insert(
            (
                "brokkr_provider_cooldowns".into(),
                "brokkr_cooldown_window_chk".into(),
            ),
            bad_def.into(),
        );
        assert!(matches!(
            PgCoordinationStore::connect(&srv_def.config()),
            Err(PgError::IncompatibleSchema(_))
        ));
        assert!(!srv_def
            .db
            .lock()
            .unwrap()
            .schema_meta
            .contains_key("coordination"));
    }
}

#[test]
fn projection_init_drops_legacy_index_only_in_current_schema() {
    // 1-3. Legacy index cleanup checks both current_schema() (derived from search_path)
    //      and the indexed table: another schema's index and a same-named index on another
    //      table in the current schema both survive without issuing DROP INDEX, while an
    //      index on brokkr_projected_runs in current_schema() (including quoted names) drops.
    const LEGACY_IDX: &str = "brokkr_projected_runs_created_idx";
    for (schema, preseed_v3, local_table, want_drop_sql) in [
        ("tenant", false, None, None),
        ("tenant", true, Some("other_table"), None),
        (
            "tenant",
            true,
            Some("brokkr_projected_runs"),
            Some("DROP INDEX IF EXISTS \"tenant\".\"brokkr_projected_runs_created_idx\""),
        ),
        (
            "app\"schema",
            true,
            Some("brokkr_projected_runs"),
            Some("DROP INDEX IF EXISTS \"app\"\"schema\".\"brokkr_projected_runs_created_idx\""),
        ),
    ] {
        let srv = MockPgServer::start();
        {
            let mut db = srv.db.lock().unwrap();
            if preseed_v3 {
                db.schema_meta
                    .insert("projection".into(), crate::schema::CURRENT_SCHEMA_VERSION);
            }
            db.search_path = MockSearchPath::Schemas(vec![schema.into(), "other_schema".into()]);
            if let Some(table) = local_table {
                db.indexes
                    .insert((schema.into(), LEGACY_IDX.into()), table.into());
            }
            db.indexes.insert(
                ("other_schema".into(), LEGACY_IDX.into()),
                "brokkr_projected_runs".into(),
            );
        }
        let _proj = PgProjectionStore::connect(&srv.config()).unwrap();
        let db = srv.db.lock().unwrap();
        let expect_local_survives = local_table.is_some() && want_drop_sql.is_none();
        assert_eq!(
            db.indexes.contains_key(&(schema.into(), LEGACY_IDX.into())),
            expect_local_survives
        );
        assert!(db
            .indexes
            .contains_key(&("other_schema".into(), LEGACY_IDX.into())));
        let want_lock_sql = format!(
            "LOCK TABLE \"{}\".\"brokkr_projected_runs\" IN ACCESS EXCLUSIVE MODE",
            schema.replace('"', "\"\"")
        );
        let lock_pos = db
            .queries
            .iter()
            .position(|q| q == &want_lock_sql)
            .expect("ACCESS EXCLUSIVE lock on brokkr_projected_runs recorded");
        let check_pos = db
            .queries
            .iter()
            .position(|q| q.starts_with("SELECT 1 FROM pg_index ix"))
            .expect("legacy index ownership query recorded");
        assert!(lock_pos < check_pos);
        match want_drop_sql {
            Some(sql) => {
                let drop_pos = db
                    .queries
                    .iter()
                    .position(|q| q == sql)
                    .expect("DROP INDEX recorded");
                assert!(check_pos < drop_pos);
            }
            None => assert!(db.queries.iter().all(|q| !q.starts_with("DROP INDEX"))),
        }
    }

    // 4. Empty search_path (NULL current_schema()) or empty schema name fails closed.
    for empty_path in [vec![], vec![String::new()]] {
        let srv_none = MockPgServer::start();
        srv_none.db.lock().unwrap().search_path = MockSearchPath::Schemas(empty_path);
        assert!(matches!(
            PgProjectionStore::connect(&srv_none.config()),
            Err(PgError::IncompatibleSchema(_))
        ));
        assert!(!srv_none
            .db
            .lock()
            .unwrap()
            .schema_meta
            .contains_key("projection"));
    }
}

#[test]
fn projection_tiebreaks_equal_created_at_by_run_id_and_roundtrips_nul_fields() {
    let srv = MockPgServer::start();
    let cfg_ev = crate::PgConfig::parse(&format!("{}?search_path=s1", srv.url())).unwrap();
    let cfg_co = crate::PgConfig::parse(&format!("{}?search_path=s2", srv.url())).unwrap();
    let store = PgStore::connect_split(&cfg_ev, &cfg_ev, &cfg_co).unwrap();
    let journal = Journal::new(&store, &store, &store).unwrap();

    // 1. Deterministic (created_at, run_id) tie-break: even when "run-z" is created
    // and projected before "run-a" with identical created_at, incremental apply and
    // rebuild_from both return ("run-a", "run-z") without ever swapping positions.
    let mz = json!({
        "engine": "0.15.2",
        "feature": "feat\u{0000}z\\slash",
        "bundle_name": "bun\u{0000}dle",
        "created_at": "2026-11-27T10:00:00Z"
    });
    let ma = json!({
        "engine": "0.15.2",
        "feature": "feat-a",
        "bundle_name": "fast",
        "created_at": "2026-11-27T10:00:00Z"
    });
    journal.create_run("run-z", &mz).unwrap();
    journal.create_run("run-a", &ma).unwrap();
    journal
        .projections()
        .apply_envelopes("run-z", Some(&mz), &[])
        .unwrap();
    journal
        .projections()
        .apply_envelopes("run-a", Some(&ma), &[])
        .unwrap();

    append_nul_effect_stream(&journal, "run-z", &mz);

    // Equal created_at orders deterministically by run_id ("run-a" before "run-z") and decodes NUL losslessly.
    let expected_list = vec![
        (
            "run-a".to_string(),
            "feat-a".to_string(),
            "2026-11-27T10:00:00Z".to_string(),
        ),
        (
            "run-z".to_string(),
            "feat\u{0000}z\\slash".to_string(),
            "2026-11-27T10:00:00Z".to_string(),
        ),
    ];
    assert_eq!(journal.projections().list_runs().unwrap(), expected_list);

    // Replaying prefix verifies NUL-encoded projected columns (including checkpoint.member) without false divergence.
    let loaded = journal.load_verified("run-z").unwrap();
    assert_eq!(
        brokkr_core::event_index::Indexed::of(&loaded[3]).member,
        Some("mem\u{0000}ber\\1")
    );
    brokkr_core::fold::fold(&loaded).expect("lawful stream folds cleanly");
    {
        let db = srv.db.lock().unwrap();
        let stored_member = db.proj_events[&("run-z".into(), 4)]
            .3
            .as_deref()
            .expect("projected member stored");
        assert!(!stored_member.as_bytes().contains(&0));
        assert_eq!(
            crate::schema::decode_pg_text(stored_member).unwrap(),
            "mem\u{0000}ber\\1"
        );
    }
    journal
        .projections()
        .apply_envelopes("run-z", Some(&mz), &loaded)
        .unwrap();

    // rebuild_from preserves identical (created_at, run_id) order, lossless NUL fields, and checkpoint.member.
    assert_eq!(journal.reindex().unwrap(), 5);
    assert_eq!(journal.projections().list_runs().unwrap(), expected_list);
    {
        let db = srv.db.lock().unwrap();
        let rebuilt_member = db.proj_events[&("run-z".into(), 4)]
            .3
            .as_deref()
            .expect("rebuilt member stored");
        assert_eq!(
            crate::schema::decode_pg_text(rebuilt_member).unwrap(),
            "mem\u{0000}ber\\1"
        );
    }

    // Cooldown catch-up with NUL bytes in site/provider/route/reason succeeds and decodes losslessly.
    assert_eq!(
        journal
            .coordination()
            .sync_cooldowns_from(journal.event_log())
            .unwrap(),
        1
    );
    assert_eq!(
        journal
            .coordination()
            .sync_cooldowns_from(journal.event_log())
            .unwrap(),
        0
    );
    let active = journal
        .coordination()
        .active_cooldowns("2026-11-27T10:15:00Z")
        .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].site, "site-1");
    assert_eq!(active[0].provider, "anthropic");
    assert_eq!(active[0].route, "default");
    assert_eq!(active[0].reason, "429\u{0000}rate\\limit");
}

fn append_nul_effect_stream(
    journal: &Journal<&PgStore, &PgStore, &PgStore>,
    run_id: &str,
    mz: &Value,
) {
    let s1 = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({ "feature": "feat\u{0000}z\\slash", "manifest": mz }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-11-27T10:00:00Z",
            },
        )
        .unwrap();
    let s2 = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::PhaseEntered,
                payload: json!({ "phase": "build" }),
                causation_id: Some(&s1.event_id),
                attempt_id: None,
                ts: "2026-11-27T10:00:01Z",
            },
        )
        .unwrap();
    let s3 = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::EffectRequested,
                payload: json!({ "effect_id": "eff-1", "phase": "build", "seat": "build" }),
                causation_id: Some(&s2.event_id),
                attempt_id: None,
                ts: "2026-11-27T10:00:02Z",
            },
        )
        .unwrap();
    let s4 = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::EffectStarted,
                payload: json!({
                    "effect_id": "eff-1",
                    "attempt_id": "att\u{0000}1",
                    "checkpoint": { "member": "mem\u{0000}ber\\1" }
                }),
                causation_id: Some(&s3.event_id),
                attempt_id: Some("att\u{0000}1"),
                ts: "2026-11-27T10:00:03Z",
            },
        )
        .unwrap();
    let _s5 = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "eff-1",
                    "member": "mem\u{0000}ber\\1",
                    "waits": [{
                        "site": "site-1",
                        "provider": "anthropic",
                        "route": "default",
                        "until": "2026-11-27T12:30:00Z",
                        "words": "429\u{0000}rate\\limit",
                        "retry_after_seconds": 60,
                        "seconds": 60,
                        "rounds": 1
                    }]
                }),
                causation_id: Some(&s4.event_id),
                attempt_id: Some("att\u{0000}1"),
                ts: "2026-11-27T10:00:04Z",
            },
        )
        .unwrap();
}

#[test]
fn projection_list_runs_sorts_unescaped_timestamps_in_byte_order() {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let proj = PgProjectionStore::connect(&cfg).unwrap();

    // Unescaped byte order: '\0' (0x00) < 'A' (0x41) < 'Z' (0x5A) < 'a' (0x61),
    // whereas escaped "\0" starts with '\' (0x5C) > 'Z' (0x5A).
    for (run_id, ts) in [
        ("run-lower", "2026-11-27T10:00:00a"),
        ("run-upper-z", "2026-11-27T10:00:00Z"),
        ("run-tie-b", "2026-11-27T10:00:00Z"),
        ("run-tie-a", "2026-11-27T10:00:00Z"),
        ("run-nul", "2026-11-27T10:00:00\u{0000}Z"),
        ("run-upper-a", "2026-11-27T10:00:00A"),
    ] {
        let m = json!({
            "engine": "0.15.2",
            "feature": run_id,
            "created_at": ts
        });
        proj.apply_envelopes(run_id, Some(&m), &[]).unwrap();
    }

    let listed = proj.list_runs().unwrap();
    let ids: Vec<&str> = listed.iter().map(|(id, _, _)| id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "run-nul",
            "run-upper-a",
            "run-tie-a",
            "run-tie-b",
            "run-upper-z",
            "run-lower",
        ]
    );
}

#[test]
fn config_redaction_with_password_and_store_read_only_and_metadata() {
    use brokkr_store::ports::RunMetadata;

    let cfg =
        crate::PgConfig::parse("postgres://alice:supersecret@db.internal:5433/brokkr").unwrap();
    assert_eq!(
        cfg.redacted_url(),
        "postgres://alice:***@db.internal:5433/brokkr"
    );
    let dbg = format!("{cfg:?}");
    assert!(!dbg.contains("supersecret"), "Debug leaked secret: {dbg}");
    assert!(dbg.contains("[REDACTED]"));

    let no_pw = cfg.clone().with_password(None).unwrap();
    assert_eq!(
        no_pw.redacted_url(),
        "postgres://alice@db.internal:5433/brokkr"
    );
    let ipv6 = crate::PgConfig::parse("postgres://alice@[::1]:5432/brokkr").unwrap();
    assert_eq!(ipv6.redacted_url(), "postgres://alice@[::1]:5432/brokkr");
    let nul_err = no_pw.with_password(Some("bad\0pw".into())).unwrap_err();
    assert!(matches!(nul_err, PgError::InvalidUrl(_)));

    // connect_read_only on an uninitialized DB refuses without any DDL/write.
    let server = MockPgServer::start();
    let err = PgStore::connect_read_only(&server.config()).err().unwrap();
    assert!(matches!(err, PgError::IncompatibleSchema(_)));
    assert_no_mutating_queries(&server.db.lock().unwrap().queries, "read-only connect");

    // Initialize once via connect(), create an unstarted run with metadata, rebuild.
    let writer = PgStore::connect(&server.config()).unwrap();
    let manifest = sample_manifest("manifest-feat");
    let meta = RunMetadata {
        feature: "override-feat".into(),
        created_at: "2026-11-28T00:00:00Z".into(),
        list_order: Some(1),
    };
    {
        let mut raw = crate::PgClient::connect(&server.config()).unwrap();
        let create = |c: &mut crate::PgClient, ord| {
            crate::event_log::create_run_with_metadata_order(
                c,
                "pg-unstarted",
                &manifest,
                &meta,
                ord,
            )
        };
        create(&mut raw, 1).unwrap();
        assert!(matches!(create(&mut raw, 2), Err(StoreError::RunExists(_))));
    }
    assert_eq!(writer.rebuild_from(&writer).unwrap(), 0);
    drop(writer);

    // Clear query log and connect strictly read-only.
    server.db.lock().unwrap().queries.clear();
    let ro = PgStore::connect_read_only(&server.config()).unwrap();
    assert_eq!(ro.list_run_ids().unwrap(), vec!["pg-unstarted"]);
    assert_eq!(
        ro.list_runs().unwrap(),
        vec![(
            "pg-unstarted".to_string(),
            "override-feat".to_string(),
            "2026-11-28T00:00:00Z".to_string()
        )]
    );
    assert!(ro
        .active_cooldowns("2026-11-28T00:00:00Z")
        .unwrap()
        .is_empty());
    assert_no_mutating_queries(&server.db.lock().unwrap().queries, "read-only operations");

    // Missing schema_meta column -> IncompatibleSchema.
    server
        .db
        .lock()
        .unwrap()
        .omit_columns
        .insert(("brokkr_pg_schema_meta".into(), "version".into()));
    let err = PgStore::connect_read_only(&server.config()).err().unwrap();
    assert!(matches!(err, PgError::IncompatibleSchema(_)));
}

#[test]
fn config_hint_url_and_atomic_migration() {
    use crate::{PgClient, PgError};
    use std::time::Duration;

    let with_pw =
        crate::PgConfig::parse("postgres://alice:secret@db.internal:5433/brokkr").unwrap();
    assert_eq!(
        with_pw.hint_url(),
        "postgres://alice@db.internal:5433/brokkr"
    );
    let ipv6 = crate::PgConfig::parse("postgres://alice:secret@[::1]:5432/brokkr").unwrap();
    assert_eq!(ipv6.hint_url(), "postgres://alice@[::1]:5432/brokkr");

    // Encoded colon in username + special host/db + timeout & search_path options round-trip cleanly.
    let encoded = crate::PgConfig::parse(
        "postgres://role%3Aname:secret@db%20host:5433/my%2Fdb?connect_timeout=5&io_timeout=15&search_path=brokkr_e2e_1",
    )
    .unwrap();
    assert_eq!(
        encoded.hint_url(),
        "postgres://role%3Aname@db%20host:5433/my%2Fdb?connect_timeout=5&io_timeout=15&search_path=brokkr_e2e_1"
    );
    assert_eq!(
        encoded.redacted_url(),
        "postgres://role%3Aname:***@db%20host:5433/my%2Fdb?search_path=brokkr_e2e_1"
    );
    let reparsed = crate::PgConfig::parse(&encoded.hint_url()).unwrap();
    assert_eq!(reparsed.user, "role:name");
    assert_eq!(reparsed.password, None);
    assert_eq!(reparsed.host, "db host");
    assert_eq!(reparsed.port, 5433);
    assert_eq!(reparsed.database, "my/db");
    assert_eq!(reparsed.connect_timeout, Duration::from_secs(5));
    assert_eq!(reparsed.io_timeout, Duration::from_secs(15));
    assert_eq!(reparsed.search_path(), Some("brokkr_e2e_1"));

    // Single-option hints preserve separator '?' properly.
    let only_io = crate::PgConfig::parse("postgres://alice@host/db?io_timeout=12").unwrap();
    assert_eq!(
        only_io.hint_url(),
        "postgres://alice@host:5432/db?io_timeout=12"
    );
    let only_sp = crate::PgConfig::parse("postgres://alice@host/db?search_path=s1").unwrap();
    assert_eq!(
        only_sp.hint_url(),
        "postgres://alice@host:5432/db?search_path=s1"
    );
    assert!(matches!(
        crate::PgConfig::parse("postgres://alice@host/db?search_path=1bad"),
        Err(PgError::InvalidUrl(_))
    ));
    assert!(matches!(
        crate::PgConfig::parse("postgres://alice@host/db?search_path=a,b"),
        Err(PgError::InvalidUrl(_))
    ));
    assert!(matches!(
        crate::PgConfig::parse(&format!(
            "postgres://alice@host/db?search_path={}",
            "a".repeat(64)
        )),
        Err(PgError::InvalidUrl(_))
    ));

    let srv = MockPgServer::start();
    // Startup propagates search_path via PostgreSQL options parameter.
    let scoped_cfg = crate::PgConfig::parse(&format!(
        "postgres://brokkr:pw@127.0.0.1:{}/brokkr?search_path=s_live",
        srv.port
    ))
    .unwrap();
    let mut scoped_client = PgClient::connect(&scoped_cfg).unwrap();
    let cur = scoped_client.query("SELECT current_schema()", &[]).unwrap();
    assert_eq!(cur.rows[0].get_str(0).unwrap(), "s_live");
    assert!(srv
        .db
        .lock()
        .unwrap()
        .startup_options
        .contains(&"-c search_path=s_live".to_string()));
    drop(scoped_client);
}

#[test]
fn atomic_migration_rolls_back_ddl_legacy_indexes_and_reads_headers() {
    use crate::{PgClient, PgMigrationRun, PgStore};

    let srv = MockPgServer::start();
    // Raw PgClient connects with ZERO upfront DDL.
    let mut client = PgClient::connect(&srv.config()).unwrap();
    assert!(srv.db.lock().unwrap().created_tables.is_empty());
    assert!(srv.db.lock().unwrap().schema_meta.is_empty());

    let m = sample_manifest("mig-pg");
    let m_json = serde_json::to_string(&m).unwrap();
    let e1 = sealed_env(
        "m-run-1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "mig-pg", "manifest": m }),
        "2026-11-28T10:00:00Z",
    );
    let meta = RunMetadata {
        feature: "mig-pg".into(),
        created_at: "2026-11-28T10:00:00Z".into(),
        list_order: Some(0),
    };
    let run = PgMigrationRun {
        run_id: "m-run-1",
        manifest_json: &m_json,
        metadata: &meta,
        events: std::slice::from_ref(&e1),
    };

    // PgError on BEGIN maps cleanly via pg_abort to Err(StoreError).
    srv.db.lock().unwrap().force_next_error = Some(("57P01".into(), "shutting down".into()));
    let err = PgStore::migrate_empty_database(&mut client, std::slice::from_ref(&run), |_| {
        Ok::<(), ()>(())
    })
    .unwrap_err();
    assert!(matches!(err, StoreError::Io(_)));

    // Verify failure rolls back ALL schema DDL and schema_meta cleanly!
    let verify_err =
        PgStore::migrate_empty_database(&mut client, std::slice::from_ref(&run), |_| {
            Err::<(), &str>("parity-abort")
        })
        .unwrap();
    assert_eq!(verify_err, Err("parity-abort"));
    assert!(srv.db.lock().unwrap().created_tables.is_empty());
    assert!(srv.db.lock().unwrap().schema_meta.is_empty());
    assert!(srv.db.lock().unwrap().runs.is_empty());

    // Non-empty DB with a legacy index is refused AND rolls back legacy-index drop + DDL!
    {
        let mut db = srv.db.lock().unwrap();
        db.events.insert(
            ("orphan".into(), 1),
            ("t".into(), "h".into(), "p".into(), "ts".into(), "{}".into()),
        );
        db.indexes.insert(
            ("public".into(), "brokkr_projected_runs_created_idx".into()),
            "brokkr_projected_runs".into(),
        );
    }
    assert!(!migration_admitted(&mut client, &run));
    assert!(srv.db.lock().unwrap().created_tables.is_empty());
    assert!(srv.db.lock().unwrap().schema_meta.is_empty());
    assert!(srv
        .db
        .lock()
        .unwrap()
        .indexes
        .contains_key(&("public".into(), "brokkr_projected_runs_created_idx".into())));
    srv.db.lock().unwrap().events.clear();
    srv.db.lock().unwrap().indexes.clear();

    assert_atomic_migration_remaining_probes_and_headers(&srv, &mut client, &run, &m_json, &e1);
}

fn assert_atomic_migration_remaining_probes_and_headers(
    srv: &MockPgServer,
    client: &mut crate::PgClient,
    run: &crate::PgMigrationRun<'_>,
    m_json: &str,
    e1: &brokkr_core::envelope::EventEnvelope,
) {
    use crate::PgStore;
    // Non-empty brokkr_projected_events / brokkr_queue_waits refused atomically.
    srv.db.lock().unwrap().proj_events.insert(
        ("orphan".into(), 1),
        (
            "e".into(),
            "t".into(),
            None,
            None,
            "h".into(),
            "ts".into(),
            "{}".into(),
        ),
    );
    assert!(!migration_admitted(client, run));
    srv.db.lock().unwrap().proj_events.clear();

    srv.db
        .lock()
        .unwrap()
        .queue_waits
        .insert((1, 1), "cond".into());
    assert!(!migration_admitted(client, run));
    srv.db.lock().unwrap().queue_waits.clear();

    // Clean empty-DB migration commits DDL + started & unstarted runs (with equal created_at) atomically.
    let unstarted_meta = RunMetadata {
        feature: "mig-pg-0".into(),
        created_at: "2026-11-28T10:00:00Z".into(),
        list_order: Some(1),
    };
    let unstarted = crate::PgMigrationRun {
        run_id: "m-run-0",
        manifest_json: m_json,
        metadata: &unstarted_meta,
        events: &[],
    };
    let batch = [
        crate::PgMigrationRun {
            run_id: run.run_id,
            manifest_json: run.manifest_json,
            metadata: run.metadata,
            events: run.events,
        },
        unstarted,
    ];
    assert!(PgStore::migrate_empty_database(client, &batch, |view| {
        assert_eq!(view.manifest_json("m-run-1").unwrap(), m_json);
        assert_eq!(view.read_stream("m-run-1", 1).unwrap().len(), 1);
        assert_eq!(view.projected_runs().unwrap().len(), 2);
        assert_eq!(view.projected_event_count().unwrap(), 1);
        Ok::<(), ()>(())
    })
    .unwrap()
    .unwrap());

    // list_projected_headers returns exact headers in (created_at, run_id) order + refuses negative head_seq.
    let store = PgStore::connect_read_only(&srv.config()).unwrap();
    let headers = store.list_projected_headers().unwrap();
    assert_eq!(headers.len(), 2);
    assert_eq!(headers[0].0, "m-run-0");
    assert_eq!(headers[0].1.head_seq, 0);
    assert_eq!(headers[1].0, "m-run-1");
    assert_eq!(headers[1].1.feature, "mig-pg");
    assert_eq!(headers[1].1.created_at, "2026-11-28T10:00:00Z");
    assert_eq!(headers[1].1.head_seq, 1);
    assert_eq!(headers[1].1.head_hash, e1.event_hash);

    srv.db
        .lock()
        .unwrap()
        .proj_runs
        .get_mut("m-run-1")
        .unwrap()
        .3 = -1;
    assert!(matches!(
        store.list_projected_headers(),
        Err(StoreError::DivergentEventLog { ref run_id }) if run_id == "m-run-1"
    ));
}

#[test]
fn concurrent_migrations_refuse_second_disjoint_import_under_repeatable_read_default() {
    use crate::{PgClient, PgMigrationRun, PgStore};
    use std::sync::mpsc;

    let srv = MockPgServer::start();
    srv.db.lock().unwrap().default_repeatable_read = true;
    let cfg = srv.config();

    let m1 = sample_manifest("first");
    let m1_json = serde_json::to_string(&m1).unwrap();
    let e1 = sealed_env(
        "conc-run-1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "first", "manifest": m1 }),
        "2026-11-28T10:00:00Z",
    );
    let meta1 = RunMetadata {
        feature: "first".into(),
        created_at: "2026-11-28T10:00:00Z".into(),
        list_order: Some(0),
    };
    let run1 = PgMigrationRun {
        run_id: "conc-run-1",
        manifest_json: &m1_json,
        metadata: &meta1,
        events: std::slice::from_ref(&e1),
    };

    let (tx_start, rx_start) = mpsc::channel::<()>();
    let cfg2 = cfg.clone();
    let second = std::thread::spawn(move || {
        rx_start.recv().unwrap();
        let m2 = sample_manifest("second");
        let m2_json = serde_json::to_string(&m2).unwrap();
        let e2 = sealed_env(
            "conc-run-2",
            1,
            ZERO_HASH,
            EventType::RunStarted,
            json!({ "feature": "second", "manifest": m2 }),
            "2026-11-28T10:01:00Z",
        );
        let meta2 = RunMetadata {
            feature: "second".into(),
            created_at: "2026-11-28T10:01:00Z".into(),
            list_order: Some(0),
        };
        let run2 = PgMigrationRun {
            run_id: "conc-run-2",
            manifest_json: &m2_json,
            metadata: &meta2,
            events: std::slice::from_ref(&e2),
        };
        let mut client2 = PgClient::connect(&cfg2).unwrap();
        PgStore::migrate_empty_database(&mut client2, std::slice::from_ref(&run2), |_| {
            Ok::<(), ()>(())
        })
        .unwrap()
        .unwrap()
    });

    let mut client1 = PgClient::connect(&cfg).unwrap();
    let first_admitted =
        PgStore::migrate_empty_database(&mut client1, std::slice::from_ref(&run1), |_| {
            // Conn 1 holds MIGRATE_LOCK_KEY and has not yet committed; launch Conn 2
            // and wait until it is blocked on the advisory lock before Conn 1 commits.
            tx_start.send(()).unwrap();
            srv.wait_for_advisory_waiter(0x6272_6f6b_6d69_6772);
            Ok::<(), ()>(())
        })
        .unwrap()
        .unwrap();
    assert!(first_admitted);
    let second_admitted = second.join().unwrap();
    assert!(
        !second_admitted,
        "second concurrent migration must see first commit under READ COMMITTED and refuse"
    );
    let ro = PgStore::connect_read_only(&cfg).unwrap();
    assert_eq!(ro.list_run_ids().unwrap(), vec!["conc-run-1"]);
}

#[test]
fn mock_pg_server_edge_paths() {
    use crate::{PgClient, PgError};

    // The store stays connected while the raw client queries beside it.
    let (srv, _store) = started_edge_run();

    let mut raw = PgClient::connect(&srv.config()).unwrap();
    assert_eq!(
        raw.query("SELECT $1", &[Some("a\0b")])
            .unwrap_err()
            .sqlstate(),
        Some("22P05")
    );
    let dup_ev = raw
        .query(
            "INSERT INTO brokkr_events (run_id, seq, event_type, event_hash, prev_hash, recorded_at, envelope, envelope_json) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
            &[
                Some("m-run-1"),
                Some("1"),
                Some("t"),
                Some("h"),
                Some("p"),
                Some("ts"),
                Some("{}"),
                Some("{}"),
            ],
        )
        .unwrap_err();
    assert_eq!(dup_ev.sqlstate(), Some("23505"));

    srv.db
        .lock()
        .unwrap()
        .omit_columns
        .insert(("brokkr_queue_entries".into(), "priority".into()));
    let ci_err = raw
        .query(
            "CREATE INDEX IF NOT EXISTS idx_q ON brokkr_queue_entries (priority)",
            &[],
        )
        .unwrap_err();
    assert_eq!(ci_err.sqlstate(), Some("42703"));
    srv.db
        .lock()
        .unwrap()
        .omit_columns
        .remove(&("brokkr_queue_entries".into(), "priority".into()));

    let unk_err = raw.query("SELECT 1", &[]).unwrap_err();
    assert!(matches!(unk_err, PgError::Server { ref sqlstate, .. } if sqlstate == "42601"));
}

#[test]
fn mock_pg_server_wait_claims_and_eof_close() {
    let (srv, store) = started_edge_run();

    let m2 = sample_manifest("second-proj");
    let e2 = sealed_env(
        "m-run-2",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "second-proj", "manifest": m2 }),
        "2026-11-28T10:01:00Z",
    );
    store
        .apply_envelopes("m-run-2", Some(&m2), std::slice::from_ref(&e2))
        .unwrap();
    store
        .apply_envelopes("m-run-2", Some(&m2), std::slice::from_ref(&e2))
        .unwrap();

    let wait_parent = store
        .enqueue(
            &brokkr_store::NewEntry {
                payload: r#"{"k":"p"}"#,
                priority: 1,
                waits: &[],
            },
            "2026-11-28T10:00:00Z",
        )
        .unwrap();
    let parent = claim_admitting(&store, "w-parent", "2026-11-28T10:00:01Z").unwrap();
    assert!(matches!(parent, ClaimOutcome::Claimed(ref c) if c.id == wait_parent));
    let waits = [brokkr_store::Wait {
        entry: wait_parent,
        on: brokkr_store::WaitOn::Completed,
    }];
    let _child = store
        .enqueue(
            &brokkr_store::NewEntry {
                payload: r#"{"k":"c"}"#,
                priority: 1,
                waits: &waits,
            },
            "2026-11-28T10:00:02Z",
        )
        .unwrap();
    let ClaimOutcome::Claimed(claimed) =
        claim_admitting(&store, "w-child", "2026-11-28T10:00:03Z").unwrap()
    else {
        panic!("the child is pending and the judge admits it");
    };
    assert_eq!(claimed.waits.len(), 1);

    {
        use std::io::{Read, Write};
        let mut sock = std::net::TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
        sock.write_all(&[0, 0, 0, 8, 0, 3, 0, 0]).unwrap();
        let mut buf = [0u8; 15];
        sock.read_exact(&mut buf).unwrap();
    }
}

#[test]
fn decode_count_validates_cardinality_and_non_negative_range_and_pg_parity_checks_events() {
    use crate::projection::decode_count;
    use crate::wire::PgRow;
    use crate::{PgError, PgStore};

    let row = |val: Option<&str>| PgRow {
        columns: vec![val.map(str::to_string)],
    };
    assert!(matches!(
        decode_count(&[]),
        Err(PgError::Protocol(ref msg)) if msg == "expected exactly 1 count row, got 0"
    ));
    assert!(matches!(
        decode_count(&[row(Some("1")), row(Some("2"))]),
        Err(PgError::Protocol(ref msg)) if msg == "expected exactly 1 count row, got 2"
    ));
    assert!(matches!(
        decode_count(&[row(Some("-1"))]),
        Err(PgError::Protocol(ref msg)) if msg == "expected non-negative count, got -1"
    ));
    assert_eq!(decode_count(&[row(Some("0"))]).unwrap(), 0);
    assert_eq!(decode_count(&[row(Some("7"))]).unwrap(), 7);

    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let m = sample_manifest("pg-par");
    let e1 = sealed_env(
        "pg-par-1",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({ "feature": "pg-par", "manifest": m }),
        "2026-11-28T10:00:00Z",
    );
    let e2 = effect_started_after(&e1, "pg-par-1", "ev-pg-par-2".into());
    store.create_run("pg-par-1", &m).unwrap();
    store
        .append_envelopes("pg-par-1", (0, ZERO_HASH), &[e1, e2])
        .unwrap();
    store.rebuild_from(&store).unwrap();

    let (verified, synced_res) = store.inspect_doctor_snapshot().unwrap();
    let synced = synced_res.unwrap();
    assert_eq!(verified.len(), 1);
    assert_eq!(synced.projected_runs, 1);
    assert_eq!(synced.divergent_runs, 0);

    // Delete projected event row -> inspect_doctor_snapshot detects divergence.
    srv.db
        .lock()
        .unwrap()
        .proj_events
        .remove(&("pg-par-1".into(), 2));
    let (_, div_res) = store.inspect_doctor_snapshot().unwrap();
    assert_eq!(div_res.unwrap().divergent_runs, 1);
}

#[test]
fn mock_pg_server_bounded_wait_repeatable_read_committed_snapshot_and_disconnect_rollback() {
    use crate::PgClient;

    let srv = MockPgServer::start();
    srv.db.lock().unwrap().default_repeatable_read = true;
    assert!(!srv.wait_for_advisory_waiter_within(42, std::time::Duration::from_millis(1)));

    // Conn 1 inserts uncommitted data, Conn 2 under plain BEGIN snapshots ONLY committed state (empty),
    // and dropping Conn 1 mid-tx rolls back cleanly.
    let mut c1 = PgClient::connect(&srv.config()).unwrap();
    c1.query("BEGIN", &[]).unwrap();
    c1.query("SELECT pg_advisory_xact_lock($1::bigint)", &[Some("99")])
        .unwrap();
    c1.query("CREATE TABLE IF NOT EXISTS brokkr_runs (run_id TEXT)", &[])
        .unwrap();
    assert!(!srv.db.lock().unwrap().created_tables.is_empty());

    let mut c2 = PgClient::connect(&srv.config()).unwrap();
    c2.query("BEGIN", &[]).unwrap();
    c2.query("SELECT pg_advisory_xact_lock($1::bigint)", &[Some("100")])
        .unwrap();
    c2.query("SELECT pg_advisory_xact_lock($1::bigint)", &[Some("101")])
        .unwrap();
    let empty_check = c2.query("SELECT 1 FROM brokkr_runs LIMIT 1", &[]).unwrap();
    assert!(empty_check.rows.is_empty());
    c2.query("ROLLBACK", &[]).unwrap();

    // Drop c1 without COMMIT/ROLLBACK -> server rolls back uncommitted DDL and releases locks.
    drop(c1);
    let mut c3 = PgClient::connect(&srv.config()).unwrap();
    c3.query("BEGIN", &[]).unwrap();
    c3.query("SELECT pg_advisory_xact_lock($1::bigint)", &[Some("99")])
        .unwrap();
    c3.query("ROLLBACK", &[]).unwrap();
    assert!(srv.db.lock().unwrap().created_tables.is_empty());
}

#[test]
fn pg_journal_append_scales_o1_without_full_stream_reads_or_prefix_scans() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).expect("connect");
    let journal = Journal::new(&store, &store, &store).unwrap();
    let manifest = sample_manifest("pg-o1");
    journal.create_run("pg-scale-1", &manifest).unwrap();

    let e1 = journal
        .append_event(
            "pg-scale-1",
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "pg-o1", "manifest": manifest}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-11-27T10:00:00Z",
            },
        )
        .unwrap();
    let mut head = (e1.seq, e1.event_hash.clone());
    let mut queries_at_5 = 0usize;
    let mut queries_at_50 = 0usize;
    const TOTAL: u64 = 50;
    for seq in 2..=TOTAL {
        let before = srv.db.lock().unwrap().queries.len();
        let ts = format!("2026-11-27T10:{:02}:{:02}Z", seq / 60, seq % 60);
        let ev = journal
            .append_if_head(
                "pg-scale-1",
                (head.0, &head.1),
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({"phase": format!("p-{seq}")}),
                    causation_id: None,
                    attempt_id: None,
                    ts: &ts,
                },
            )
            .unwrap();
        let delta = srv.db.lock().unwrap().queries.len() - before;
        if seq == 5 {
            queries_at_5 = delta;
        }
        if seq == TOTAL {
            queries_at_50 = delta;
        }
        assert_eq!(ev.seq, seq);
        head = (ev.seq, ev.event_hash);
    }

    assert_eq!(queries_at_5, queries_at_50);
    let queries = srv.db.lock().unwrap().queries.clone();
    assert!(
        !queries.iter().any(|q| q == "SELECT seq, event_hash, envelope_json FROM brokkr_events WHERE run_id = $1 ORDER BY seq ASC"),
        "append_checked must never full-scan brokkr_events"
    );
    assert!(
        !queries.iter().any(|q| q.starts_with("SELECT seq, event_id, event_type, attempt_id, member, event_hash, recorded_at, payload_json FROM brokkr_projected_events")),
        "incremental append_checked must never rescan brokkr_projected_events prefix"
    );
    let (_, parity) = store.inspect_doctor_snapshot().unwrap();
    assert_eq!(
        parity.unwrap(),
        brokkr_store::ports::ProjectionParity {
            projected_runs: 1,
            orphan_runs: 0,
            unindexed_runs: 0,
            lagging_runs: 0,
            divergent_runs: 0,
        }
    );

    // Fail-closed invariants still hold on PG after N bounded appends.
    let done = journal
        .append_event(
            "pg-scale-1",
            NewEvent {
                event_type: EventType::RunCompleted,
                payload: json!({}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-11-27T10:02:00Z",
            },
        )
        .unwrap();
    assert_eq!(done.seq, TOTAL + 1);
    assert!(matches!(
        journal.append_event(
            "pg-scale-1",
            NewEvent {
                event_type: EventType::PhaseEntered,
                payload: json!({"phase": "illegal"}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-11-27T10:02:01Z",
            },
        ),
        Err(StoreError::AfterTerminal {
            event_type: EventType::PhaseEntered,
            ..
        })
    ));
}

#[test]
fn postgres_subscription_wakes_on_commit_and_resumes_without_a_shared_session() {
    use brokkr_store::ports::subscription::Cursor;
    use std::time::Duration;

    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    // Observe the asynchronous import notification before testing idle.
    let mut feed = store.subscriber().unwrap()().unwrap();
    import_edge_run(&store);
    assert!(feed.wait(Duration::from_secs(1)).unwrap());
    let mut cursor = Cursor {
        run_id: "m-run-1".into(),
        after: 1,
        event_type: None,
    };
    assert!(feed.catch_up(&cursor).unwrap().events.is_empty());
    assert!(!feed.wait(Duration::from_millis(1)).unwrap());
    let head = store.head(&cursor.run_id).unwrap();
    let mut hash = head.1.clone();
    let batch: Vec<_> = (2..=11)
        .map(|seq| {
            let event = sealed_env(
                &cursor.run_id,
                seq,
                &hash,
                EventType::PhaseEntered,
                json!({"phase":"work"}),
                "2026-11-28T10:01:00Z",
            );
            hash.clone_from(&event.event_hash);
            event
        })
        .collect();
    store
        .append_envelopes(&cursor.run_id, (head.0, &head.1), &batch)
        .unwrap();
    assert!(feed.wait(Duration::from_secs(1)).unwrap());
    let first = feed.catch_up(&cursor).unwrap();
    assert!(first.lagged);
    assert_eq!(first.through, 9);
    cursor.after = first.through;
    assert!(!feed.wait(Duration::ZERO).unwrap());
    server.kill_connection(server.last_query_connection("LISTEN "));
    assert!(matches!(
        feed.wait(Duration::from_secs(1)),
        Err(StoreError::Io(_))
    ));
    assert!(matches!(feed.catch_up(&cursor), Err(StoreError::Io(_))));
    drop(feed);
    let mut reopened = store.subscriber().unwrap()().unwrap();
    let rest = reopened.catch_up(&cursor).unwrap();
    assert_eq!(rest.through, 11);
    assert!(!rest.lagged);
    let received: Vec<_> = first
        .events
        .iter()
        .chain(&rest.events)
        .map(|e| e.seq)
        .collect();
    assert_eq!(received, (2..=11).collect::<Vec<_>>());
    server.db.lock().unwrap().search_path = MockSearchPath::Schemas(vec!["moved".to_string()]);
    assert!(matches!(
        store.subscriber().unwrap()(),
        Err(StoreError::UnsupportedTopology(
            brokkr_store::TopologyRefusal::EventLogMismatch
        ))
    ));
}
