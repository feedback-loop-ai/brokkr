//! Live PostgreSQL integration suite gated on `BROKKR_TEST_PG_URL`.
//!
//! Without `BROKKR_TEST_PG_URL`, the non-ignored tests and the following
//! ignored tests return cleanly when selected:
//! `live_pg_workers_enqueue_and_claim_disjoint_entries_in_one_database`,
//! `live_pg_split_schema_fence_holds_after_dead_fence_connection`,
//! `live_pg_split_role_and_least_privilege_without_pg_control_system`,
//! `live_pg_shared_tx_rolls_back_and_projection_failure_reports_rolled_back`,
//! `live_pg_split_role_takeover_holds_after_dead_fence_connection`,
//! `live_pg_multi_address_takeover_holds_after_dead_fence_connection` and
//! `live_pg_cloned_cluster_takeover_holds_after_dead_fence_connection`.
//! The last two also require `BROKKR_TEST_PG_URL_2` and return early without it;
//! `live_pg_queue_merge_releases_merged_wait_and_survives_reread` stays
//! `#[ignore]` and fails naming `BROKKR_TEST_PG_URL` if selected without it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    ClaimCandidate, ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, Journal, Judgement,
    NewEvent, PortLockOutcome, ProjectionStore, RunMetadata,
};
use brokkr_store::{
    Attribution, EntryId, EntryState, Generation, NewEntry, QueueRefusal, StoreError, Wait, WaitOn,
};
use brokkr_store_pg::{
    PgClient, PgConfig, PgCoordinationStore, PgEventLog, PgMigrationRun, PgStore,
};
use serde_json::{json, Value};

use live_pg::live_pg_config;

#[path = "../../../tests/support/live_pg.rs"]
mod live_pg;

static LIVE_SCHEMA_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A claim as `worker` holding lease `generation`, the judge admitting
/// whatever it is offered: a test of locking, not of admission.
fn claim_admitting(
    store: &dyn CoordinationStore,
    worker: &str,
    generation: i64,
    now: &str,
) -> ClaimOutcome {
    let ask = ClaimRequest {
        worker,
        generation: Generation(generation),
        now,
    };
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    store.claim_next(&ask, &mut admit).expect("live claim")
}

const MULTI_WORKERS: usize = 4;
const MULTI_ROUNDS: i64 = 3;

/// Several workers, each on its own connection, enqueue and claim against
/// one shared database (decision 0130 ruling 4). `SKIP LOCKED` hands each
/// racing worker a different row without waiting on another's lock, and no
/// run is exported or imported to make that so.
#[test]
#[ignore = "needs a live PostgreSQL named by BROKKR_TEST_PG_URL"]
fn live_pg_workers_enqueue_and_claim_disjoint_entries_in_one_database() {
    let Some(base_cfg) = live_pg_config() else {
        return;
    };
    let (_guard, cfg) = OwnedSchemaGuard::create(&base_cfg, "mw");
    let entries = enqueue_concurrently(&cfg);
    assert_eq!(entries.len(), MULTI_WORKERS * MULTI_ROUNDS as usize);

    let store = PgStore::connect(&cfg).expect("connect observer");
    let mut defer = |_: &ClaimCandidate<'_>| Judgement::Defer;
    let ask = ClaimRequest {
        worker: "observer",
        generation: Generation(1),
        now: "2026-11-30T09:59:00Z",
    };
    let outcome = store.claim_next(&ask, &mut defer).expect("deferring claim");
    assert_eq!(outcome, ClaimOutcome::Deferred { judged: 12 });
    assert!(store
        .list_queue()
        .expect("list pending")
        .iter()
        .all(|entry| entry.state == EntryState::Queued));

    let claims = claim_in_rounds(&cfg);
    let mut claimed: Vec<EntryId> = claims.iter().map(|(.., id)| *id).collect();
    claimed.sort();
    claimed.dedup();
    assert_eq!(claimed, entries, "every entry claimed once, none twice");
    assert_eq!(
        claim_admitting(&store, "observer", 1, "2026-11-30T10:09:00Z"),
        ClaimOutcome::Empty
    );
    assert!(store
        .list_queue()
        .expect("list launched")
        .iter()
        .all(|entry| entry.state == EntryState::Launching));
    assert_eq!(
        store.list_run_ids().expect("no run moved"),
        Vec::<String>::new()
    );
    verify_leases(&cfg, &claims);
}

/// Run `work` for every worker at once, each on a connection of its own,
/// and gather what they return. `work` waits on the barrier it is handed
/// before each step the workers race.
fn on_every_worker<T: Send>(
    cfg: &PgConfig,
    work: impl Fn(usize, &PgStore, &Barrier) -> Vec<T> + Sync,
) -> Vec<T> {
    let barrier = Barrier::new(MULTI_WORKERS);
    thread::scope(|scope| {
        let handles: Vec<_> = (0..MULTI_WORKERS)
            .map(|worker| {
                let (barrier, work) = (&barrier, &work);
                scope.spawn(move || {
                    let store = PgStore::connect(cfg).expect("connect worker");
                    work(worker, &store, barrier)
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("worker finished"))
            .collect()
    })
}

/// Each worker enqueues its share at once, through its own connection.
fn enqueue_concurrently(cfg: &PgConfig) -> Vec<EntryId> {
    let mut ids = on_every_worker(cfg, |worker, store, barrier| {
        barrier.wait();
        (0..MULTI_ROUNDS)
            .map(|n| {
                let payload = format!(r#"{{"worker":{worker},"n":{n}}}"#);
                let entry = NewEntry {
                    payload: &payload,
                    // Two priorities, so a deferring walk crosses from the
                    // higher to the lower by the keyset's `priority <` branch
                    // as well as its `id >`.
                    priority: n % 2,
                    waits: &[],
                };
                store
                    .enqueue(&entry, "2026-11-30T10:00:00Z")
                    .expect("enqueue")
            })
            .collect()
    });
    ids.sort();
    ids
}

/// Every round, all workers race one claim at once under that round's lease
/// generation; each must win exactly one entry without waiting on a lock.
fn claim_in_rounds(cfg: &PgConfig) -> Vec<(usize, i64, EntryId)> {
    on_every_worker(cfg, |worker, store, barrier| {
        let name = format!("worker-{worker}");
        (1..=MULTI_ROUNDS)
            .map(|round| {
                barrier.wait();
                match claim_admitting(store, &name, round, "2026-11-30T10:05:00Z") {
                    ClaimOutcome::Claimed(took) => (worker, round, took.id),
                    other => panic!("{name} round {round} claimed nothing: {other:?}"),
                }
            })
            .collect()
    })
}

/// Each launching row records the lease its claim was taken under.
fn verify_leases(cfg: &PgConfig, claims: &[(usize, i64, EntryId)]) {
    let mut client = PgClient::connect(cfg).expect("connect lease reader");
    let rows = client
        .query("SELECT id, claimed_by FROM brokkr_queue_entries", &[])
        .expect("read leases");
    assert_eq!(rows.rows.len(), claims.len());
    for row in &rows.rows {
        let id = EntryId(row.get_i64(0).expect("entry id"));
        let lease = row.get_str(1).expect("claimed_by");
        let (worker, round, _) = claims.iter().find(|(.., won)| *won == id).expect("a claim");
        assert_eq!(lease, format!("{round}:worker-{worker}"));
    }
}

#[test]
fn live_pg_journal_round_trip_concurrency_rebuild_and_skip_locked() {
    let Some(base_cfg) = live_pg_config() else {
        return;
    };
    let (_guard, cfg) = OwnedSchemaGuard::create(&base_cfg, "rt");
    let (_guard_co, cfg_co) = OwnedSchemaGuard::create(&base_cfg, "rt_co");

    let store = PgStore::connect_split(&cfg, &cfg, &cfg_co).expect("init split pg store");
    let journal = Journal::new(&store, &store, &store).unwrap();

    // 1. Journal round-trip: create_run -> append_event -> HeadMoved -> canonical JSONB
    let manifest = json!({
        "engine": "0.15.2",
        "feature": "pg-slice-3",
        "bundle_name": "fast",
        "neg_zero": -0.0_f64,
        "big_exp": 1e16_f64
    });
    journal
        .create_run("pg-live-run-1", &manifest)
        .expect("create run");
    assert!(matches!(
        journal.create_run("pg-live-run-1", &manifest),
        Err(StoreError::RunExists(_))
    ));

    let failed = append_live_effect_lifecycle(&journal, "pg-live-run-1", &manifest);

    // 2. Genuine concurrent two-connection HeadMoved contention on seq 6.
    verify_concurrent_head_moved(&cfg, "pg-live-run-1", failed.seq, &failed.event_hash);

    // 3. Rebuild projections, verify JSONB columns, cooldown catch-up, and export/import round-trip.
    verify_live_rebuild_and_cooldowns(&cfg, &journal);
    verify_live_export_import_canonical(&base_cfg, &journal, &manifest);
    verify_live_fleet_waits(&base_cfg);
    verify_live_skip_locked_and_unified(&cfg, journal.coordination());
    verify_live_advisory_lock_liveness(&cfg, journal.coordination());
}

/// Exercise the production SQL, including damaged canonical text beside
/// a still valid JSONB index and non-object payloads containing "waits".
fn verify_live_fleet_waits(base: &PgConfig) {
    use brokkr_store::ports::{folded_run, KeptAsk, KeptRow};

    let (_guard, cfg) = OwnedSchemaGuard::create(base, "fleet");
    let store = PgStore::connect(&cfg).unwrap();
    let feature = format!("title\n{}", "x".repeat(65_537));
    let waits = json!([{"provider":"claude","route":"anthropic","words":"busy",
        "seconds":18000,"until":"2026-01-02T05:00:00Z","rounds":1}]);
    let mut ids = Vec::new();
    for (id, rejected) in [
        ("waiting", None),
        ("damaged", None),
        ("missing", None),
        ("compact", None),
        ("exponent", None),
        ("plain", None),
        ("array", Some(json!(["waits"]))),
        ("string", Some(json!("waits"))),
        ("null", Some(json!({"waits": null}))),
    ] {
        let ts = "2026-01-02T00:00:00Z";
        let (manifest, _, mut start) = build_live_migration_fixture(id, &feature, ts);
        start.payload["initial_phase"] = "implement".into();
        if id != "plain" {
            start.payload["waits"] = match id {
                // Compact JSON fits in 16 KiB, JSONB separator spaces push it over.
                "compact" => json!(vec![&waits[0]; 139]),
                "exponent" => {
                    let mut exponent = waits.clone();
                    exponent[0]["rounds"] = json!(1e18);
                    exponent
                }
                _ => waits.clone(),
            };
            start.payload["refused"] = json!({"note":feature});
        }
        start.correlation_id = feature.clone();
        start.causation_id = Some(feature.clone());
        let mut events = vec![start.sealed()];
        if let Some(payload) = rejected {
            events.push(
                NewEvent {
                    event_type: EventType::OperatorRejected,
                    payload,
                    causation_id: None,
                    attempt_id: None,
                    ts,
                }
                .seal(id, 2, format!("reject-{id}"), &events[0].event_hash),
            );
        }
        let manifest = serde_json::from_str(&manifest).unwrap();
        store.import_run_stream(id, &manifest, &events).unwrap();
        store.keep_run(&folded_run(&store, id).unwrap()).unwrap();
        ids.push(id.to_owned());
    }
    PgClient::connect(&cfg)
        .unwrap()
        .query(
            r#"UPDATE brokkr_events SET envelope_json = CASE run_id
                WHEN 'damaged' THEN '{' ELSE '{"payload":{}}' END
                WHERE run_id IN ('damaged', 'missing')"#,
            &[],
        )
        .unwrap();
    let count = ids.len();
    let rows = store.kept_runs(&KeptAsk::FleetOf(ids)).unwrap().unwrap();
    assert_eq!(rows.len(), count);
    for run in rows {
        let id = run.run_id.as_str();
        if matches!(id, "damaged" | "missing") {
            assert!(run.kept.is_none());
            continue;
        }
        let Some(KeptRow::Fleet(row, indexed, head)) = run.kept else {
            panic!("missing fleet row for {id}")
        };
        assert_eq!(row.status, Some(brokkr_core::fold::Status::Running));
        assert_eq!(row.feature_line, "title");
        assert_eq!(row.folded, indexed);
        let waiting = matches!(id, "waiting" | "compact" | "exponent");
        assert_eq!(head.is_some(), waiting || id == "null", "{id}");
        if let Some(head) = head {
            assert_eq!(head.run_id, id);
            assert_eq!((head.seq, &head.event_hash), (indexed.0, &indexed.1));
            verify_projected_wait(&store, &head);
            assert_eq!(head.payload.get("refused").is_some(), waiting);
            assert!(head.payload.get("feature").is_none());
        }
    }
}

fn verify_projected_wait(store: &PgStore, head: &brokkr_core::EventEnvelope) {
    let original = store
        .read_stream(&head.run_id, head.seq)
        .unwrap()
        .pop()
        .unwrap();
    let waits = brokkr_core::provider_waits(head);
    assert_eq!(waits, brokkr_core::provider_waits(&original));
    if head.run_id == "compact" {
        assert_eq!(waits.unwrap().unwrap().len(), 139);
        assert!((16_000..=16_384).contains(&serde_json::to_vec(head).unwrap().len()));
    } else if head.run_id == "exponent" {
        assert_eq!(
            waits,
            Err(brokkr_core::ProviderWaitError::Field {
                seq: 1,
                field: "rounds".into(),
            })
        );
    }
}

fn verify_concurrent_head_moved(cfg: &PgConfig, run_id: &str, head_seq: u64, head_hash: &str) {
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for worker in ["w1", "w2"] {
        let c = cfg.clone();
        let b = Arc::clone(&barrier);
        let rid = run_id.to_string();
        let prev = head_hash.to_string();
        handles.push(thread::spawn(move || {
            let log = PgEventLog::connect(&c).expect("connect racing log");
            let env = NewEvent {
                event_type: EventType::EffectStarted,
                payload: json!({ "effect_id": "eff-1", "attempt_id": format!("att-race-{worker}") }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-11-27T12:02:00Z",
            }
            .seal(&rid, head_seq + 1, format!("race-{worker}"), &prev);
            b.wait();
            log.append_envelopes(&rid, (head_seq, &prev), &[env])
        }));
    }
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let ok_count = results.iter().filter(|r| r.is_ok()).count();
    let moved_count = results
        .iter()
        .filter(|r| matches!(r, Err(StoreError::HeadMoved { .. })))
        .count();
    assert_eq!(ok_count, 1, "expected 1 winner, got {results:?}");
    assert_eq!(moved_count, 1, "expected 1 HeadMoved, got {results:?}");
}

fn verify_live_rebuild_and_cooldowns(
    cfg: &PgConfig,
    journal: &Journal<&PgStore, &PgStore, &PgStore>,
) {
    let loaded = journal
        .load_verified("pg-live-run-1")
        .expect("load verified");
    assert_eq!(loaded.len(), 6);
    brokkr_core::fold::fold(&loaded).expect("live stream folds cleanly");

    let rebuilt = journal.reindex().expect("rebuild projections");
    assert_eq!(rebuilt, 6);

    // Directly verify JSONB columns are populated and queryable for compatible values.
    let mut sql = PgClient::connect(cfg).expect("connect sql verifier");
    let m_res = sql
        .query(
            "SELECT manifest->>'feature' FROM brokkr_runs WHERE run_id = $1",
            &[Some("pg-live-run-1")],
        )
        .expect("query manifest jsonb");
    assert_eq!(m_res.rows[0].get_str(0).unwrap(), "pg-slice-3");
    let e_res = sql
        .query(
            "SELECT envelope->>'type' FROM brokkr_events WHERE run_id = $1 AND seq = 1",
            &[Some("pg-live-run-1")],
        )
        .expect("query envelope jsonb");
    assert_eq!(e_res.rows[0].get_str(0).unwrap(), "run/started");
    let p_res = sql
        .query(
            "SELECT payload->>'phase' FROM brokkr_projected_events WHERE run_id = $1 AND seq = 2",
            &[Some("pg-live-run-1")],
        )
        .expect("query payload jsonb");
    assert_eq!(p_res.rows[0].get_str(0).unwrap(), "build");
    let nul_res = sql
        .query(
            "SELECT envelope IS NULL FROM brokkr_events WHERE run_id = $1 AND seq = 5",
            &[Some("pg-live-run-1")],
        )
        .expect("query nul jsonb");
    assert_eq!(nul_res.rows[0].get_str(0).unwrap(), "t");
    let listed = journal.projections().list_runs().expect("list runs");
    assert_eq!(
        listed,
        vec![(
            "pg-live-run-1".to_string(),
            "pg-slice-3".to_string(),
            "2026-11-27T12:00:00Z".to_string()
        )]
    );

    let inserted = journal
        .coordination()
        .sync_cooldowns_from(journal.event_log())
        .expect("sync cooldowns");
    assert_eq!(inserted, 1);
    let replay = journal
        .coordination()
        .sync_cooldowns_from(journal.event_log())
        .expect("idempotent replay");
    assert_eq!(replay, 0);
    let active = journal
        .coordination()
        .active_cooldowns("2026-11-27T12:15:00Z")
        .expect("active cooldowns");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].provider, "anthropic");
}

fn verify_live_export_import_canonical(
    base_cfg: &PgConfig,
    journal: &Journal<&PgStore, &PgStore, &PgStore>,
    manifest: &Value,
) {
    let ndjson = journal
        .export_ndjson("pg-live-run-1")
        .expect("export canonical ndjson");
    assert!(ndjson.contains("-0.0"));
    assert!(ndjson.contains("\\u0000"));
    let expected = journal.load_verified("pg-live-run-1").expect("load");

    let (_import_guard, import_cfg) = OwnedSchemaGuard::create(base_cfg, "imp");
    let store = PgStore::connect(&import_cfg).expect("reconnect unified store");
    let imported_journal = Journal::new(&store, &store, &store).unwrap();
    let count = imported_journal
        .import_ndjson("pg-live-run-1", manifest, &ndjson)
        .expect("import canonical ndjson");
    assert_eq!(count, 6);
    assert_eq!(
        serde_json::to_string(
            &imported_journal
                .load_verified("pg-live-run-1")
                .expect("verify imported")
        )
        .unwrap(),
        serde_json::to_string(&expected).unwrap()
    );
    assert_eq!(imported_journal.reindex().expect("reindex imported"), 6);
}

fn verify_live_skip_locked_and_unified(cfg: &PgConfig, _coord: &PgStore) {
    let coord = PgCoordinationStore::connect(cfg).expect("reconnect coord");
    let e1 = coord
        .enqueue(
            &NewEntry {
                payload: r#"{"job":"high"}"#,
                priority: 10,
                waits: &[],
            },
            "2026-11-27T12:05:00Z",
        )
        .expect("enqueue high");
    let e2 = coord
        .enqueue(
            &NewEntry {
                payload: r#"{"job":"low"}"#,
                priority: 1,
                waits: &[],
            },
            "2026-11-27T12:05:01Z",
        )
        .expect("enqueue low");

    let mut locker = PgClient::connect(cfg).expect("connect locker");
    locker.query("BEGIN", &[]).expect("begin locker tx");
    let locked = locker
        .query(
            "SELECT id FROM brokkr_queue_entries WHERE status = 'pending' ORDER BY priority DESC, id ASC FOR UPDATE SKIP LOCKED LIMIT 1",
            &[],
        )
        .expect("lock highest priority");
    assert_eq!(locked.rows[0].get_i64(0).unwrap(), e1.0);

    let worker2 = PgCoordinationStore::connect(cfg).expect("worker 2");
    let claimed_by_w2 = claim_admitting(&worker2, "worker-2", 1, "2026-11-27T12:06:00Z");
    let ClaimOutcome::Claimed(claimed_by_w2) = claimed_by_w2 else {
        panic!("worker 2 skips the locked row and claims e2, got {claimed_by_w2:?}");
    };
    assert_eq!(claimed_by_w2.id, e2);
    assert_eq!(claimed_by_w2.worker, "worker-2");

    let listed = worker2.list_queue().expect("list queue");
    assert!(listed
        .iter()
        .any(|e| e.id == e2 && e.state == EntryState::Launching));

    locker.query("ROLLBACK", &[]).expect("release lock on e1");

    let unified = PgStore::connect(cfg).expect("connect unified PgStore");
    // Distinct blocks keep the long lease above the B-tree limit after compression.
    let worker = (0..128)
        .map(|_| uuid::Uuid::new_v4().simple().to_string())
        .collect::<String>();
    let claimed_by_w1 = claim_admitting(&unified, &worker, 1, "2026-11-27T12:06:05Z");
    let ClaimOutcome::Claimed(claimed_by_w1) = claimed_by_w1 else {
        panic!("worker 1 claims e1 once its lock is released, got {claimed_by_w1:?}");
    };
    assert_eq!(claimed_by_w1.id, e1);
    assert_eq!(
        claim_admitting(&unified, "worker-3", 1, "2026-11-27T12:06:10Z"),
        ClaimOutcome::Empty
    );

    assert_eq!(
        unified.list_run_ids().expect("list ids"),
        vec!["pg-live-run-1".to_string()]
    );

    let run = "pg-long-lease";
    let (manifest, _, start) =
        build_live_migration_fixture(run, "long-lease", "2026-11-27T12:06:15Z");
    let lease = brokkr_store::ports::ClaimLease {
        entry: e1,
        worker: &worker,
        generation: Generation(1),
    };
    unified
        .create_run_with_events_fenced(
            run,
            &serde_json::from_str(&manifest).unwrap(),
            &[start],
            lease,
        )
        .unwrap();
    let reopened = PgStore::connect(cfg).unwrap();
    let token = brokkr_store::ports::lease_text(&worker, Generation(1));
    assert_eq!(reopened.find_run_by_claim_lease(&token).unwrap(), [run]);
    assert_eq!(
        reopened.list_active_run_ids().unwrap(),
        reopened.list_run_ids().unwrap()
    );
}

fn verify_live_advisory_lock_liveness(cfg: &PgConfig, coord: &dyn CoordinationStore) {
    // Covers CHECK_ADVISORY_LOCK_SQL on real PostgreSQL for both negative
    // (`dispatch`) and positive (`pg-live-lock-c`) 64-bit advisory keys, and
    // confirms `PortLock::is_held` flips to `false` when the dedicated lock
    // session terminates.
    let PortLockOutcome::Acquired(mut dispatch_lock) = coord
        .try_lock_dispatch()
        .expect("acquire live dispatch lock")
    else {
        panic!("expected live dispatch advisory lock");
    };
    let PortLockOutcome::Acquired(mut run_lock) = coord
        .try_lock_run("pg-live-lock-c")
        .expect("acquire live run lock")
    else {
        panic!("expected live run advisory lock");
    };
    assert!(
        dispatch_lock.is_held(),
        "live PG dispatch lock must report held"
    );
    assert!(run_lock.is_held(), "live PG run lock must report held");
    assert!(matches!(
        coord.try_lock_dispatch().expect("contended dispatch"),
        PortLockOutcome::Contended
    ));
    assert!(matches!(
        coord.try_lock_run("pg-live-lock-c").expect("contended run"),
        PortLockOutcome::Contended
    ));

    let disp_key = brokkr_store_pg::advisory_key("dispatch", "store").to_string();
    let run_key = brokkr_store_pg::advisory_key("run", "pg-live-lock-c").to_string();
    let mut observer = PgClient::connect(cfg).expect("connect observer");
    let terminated = observer
        .query(
            "SELECT pg_terminate_backend(pid) FROM pg_locks              WHERE locktype = 'advisory' AND objsubid = 1 AND granted              AND database = (SELECT oid FROM pg_database WHERE datname = current_database())              AND ((classid::bigint << 32) | objid::bigint) IN ($1::bigint, $2::bigint)              AND pid <> pg_backend_pid()",
            &[Some(disp_key.as_str()), Some(run_key.as_str())],
        )
        .expect("terminate advisory lock sessions");
    assert_eq!(
        terminated.rows.len(),
        2,
        "expected exactly the two test advisory lock sessions to terminate"
    );

    assert!(
        !dispatch_lock.is_held(),
        "live PG dispatch lock must report lost after backend termination"
    );
    assert!(
        !run_lock.is_held(),
        "live PG run lock must report lost after backend termination"
    );
    assert!(matches!(
        coord.try_lock_dispatch().expect("reacquire dispatch"),
        PortLockOutcome::Acquired(_)
    ));
    assert!(matches!(
        coord.try_lock_run("pg-live-lock-c").expect("reacquire run"),
        PortLockOutcome::Acquired(_)
    ));
}

fn append_live_effect_lifecycle(
    journal: &Journal<&PgStore, &PgStore, &PgStore>,
    run_id: &str,
    manifest: &Value,
) -> brokkr_core::envelope::EventEnvelope {
    let started = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({
                    "feature": "pg-slice-3",
                    "manifest": manifest,
                    "neg_zero": -0.0_f64,
                    "big_exp": 1e16_f64
                }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-11-27T12:00:00Z",
            },
        )
        .expect("append RunStarted");
    assert_eq!(started.seq, 1);

    let entered = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::PhaseEntered,
                payload: json!({ "phase": "build" }),
                causation_id: Some(&started.event_id),
                attempt_id: None,
                ts: "2026-11-27T12:00:10Z",
            },
        )
        .expect("append PhaseEntered");
    assert_eq!(entered.seq, 2);

    let requested = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::EffectRequested,
                payload: json!({ "effect_id": "eff-1", "phase": "build", "seat": "build" }),
                causation_id: Some(&entered.event_id),
                attempt_id: None,
                ts: "2026-11-27T12:00:20Z",
            },
        )
        .expect("append EffectRequested");
    assert_eq!(requested.seq, 3);

    let dispatched = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::EffectStarted,
                payload: json!({ "effect_id": "eff-1", "attempt_id": "att-1" }),
                causation_id: Some(&requested.event_id),
                attempt_id: Some("att-1"),
                ts: "2026-11-27T12:00:30Z",
            },
        )
        .expect("append EffectStarted");
    assert_eq!(dispatched.seq, 4);

    let failed = journal
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "eff-1",
                    "phase": "build",
                    "error": "rate_limited",
                    "nul_note": "ok\u{0000}nul",
                    "waits": [{
                        "provider": "anthropic",
                        "route": "default",
                        "until": "2026-11-27T12:30:00Z",
                        "words": "429 too many requests",
                        "retry_after_seconds": 60,
                        "seconds": 60,
                        "rounds": 1
                    }]
                }),
                causation_id: Some(&dispatched.event_id),
                attempt_id: Some("att-1"),
                ts: "2026-11-27T12:01:00Z",
            },
        )
        .expect("append EffectFailed");
    assert_eq!(failed.seq, 5);

    failed
}

struct OwnedSchemaGuard {
    base_cfg: PgConfig,
    schema: String,
}

impl OwnedSchemaGuard {
    fn create(base_cfg: &PgConfig, tag: &str) -> (Self, PgConfig) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after unix epoch")
            .as_nanos();
        let seq = LIVE_SCHEMA_COUNTER.fetch_add(1, Ordering::Relaxed);
        let schema = format!(
            "brokkr_live_{:x}_{seq:x}_{nanos:x}_{tag}",
            std::process::id()
        );
        Self::create_named(base_cfg, schema)
    }

    fn create_named(base_cfg: &PgConfig, schema: String) -> (Self, PgConfig) {
        let mut client = PgClient::connect(base_cfg).expect("connect to create owned schema");
        client
            .query(&format!("CREATE SCHEMA {schema}"), &[])
            .expect("create owned schema");
        // The live lane checks each target even when libtest reports an early return as ok.
        println!("created live schema on port {}", base_cfg.port);
        let hint = base_cfg.hint_url();
        let sep = if hint.contains('?') { '&' } else { '?' };
        let scoped = PgConfig::parse(&format!("{hint}{sep}search_path={schema}"))
            .expect("valid schema-scoped url")
            .with_password(base_cfg.password.clone())
            .expect("preserve password");
        (
            Self {
                base_cfg: base_cfg.clone(),
                schema,
            },
            scoped,
        )
    }
}

impl Drop for OwnedSchemaGuard {
    fn drop(&mut self) {
        let _ = std::panic::catch_unwind(|| {
            let mut client = PgClient::connect(&self.base_cfg).expect("connect for schema drop");
            client
                .query(
                    &format!("DROP SCHEMA IF EXISTS {} CASCADE", self.schema),
                    &[],
                )
                .expect("drop owned schema");
        });
    }
}

fn wait_for_pg_advisory_waiter(observer: &mut PgClient, waiter_pid: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let res = observer
            .query(
                "SELECT COUNT(*) FROM pg_locks WHERE pid = $1::int AND locktype = 'advisory' AND granted = false",
                &[Some(waiter_pid)],
            )
            .expect("query pg_locks");
        if res.rows[0].get_i64(0).expect("count") > 0 {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for PostgreSQL session {waiter_pid} to block on advisory lock"
        );
        thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn build_live_migration_fixture(
    run_id: &str,
    feature: &str,
    ts: &str,
) -> (String, RunMetadata, brokkr_core::EventEnvelope) {
    let manifest = json!({ "engine": "0.16.1", "feature": feature, "bundle_name": "fast" });
    let manifest_json = serde_json::to_string(&manifest).unwrap();
    let event = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({ "feature": feature, "manifest": manifest }),
        causation_id: None,
        attempt_id: None,
        ts,
    }
    .seal(run_id, 1, format!("ev-{run_id}-1"), ZERO_HASH);
    let metadata = RunMetadata {
        feature: feature.into(),
        created_at: ts.into(),
        list_order: Some(0),
    };
    (manifest_json, metadata, event)
}

fn configure_bounded_live_session(client: &mut PgClient, repeatable_read: bool) {
    if repeatable_read {
        client
            .query(
                "SET SESSION CHARACTERISTICS AS TRANSACTION ISOLATION LEVEL REPEATABLE READ",
                &[],
            )
            .expect("set repeatable read session default");
    }
    client
        .query("SET lock_timeout = '10s'", &[])
        .expect("set lock_timeout");
    client
        .query("SET statement_timeout = '10s'", &[])
        .expect("set statement_timeout");
}

#[test]
fn live_pg_concurrent_migrations_refuse_second_disjoint_import_under_repeatable_read_default() {
    let Some(base_cfg) = live_pg_config() else {
        return;
    };
    let (_guard, scoped_cfg) = OwnedSchemaGuard::create(&base_cfg, "mig_rr");

    let mut client1 = PgClient::connect(&scoped_cfg).expect("connect session 1");
    configure_bounded_live_session(&mut client1, false);

    let mut client2 = PgClient::connect(&scoped_cfg).expect("connect session 2");
    configure_bounded_live_session(&mut client2, true);
    let pid2 = client2
        .query("SELECT pg_backend_pid()::text", &[])
        .expect("read session 2 backend pid")
        .rows[0]
        .get_str(0)
        .expect("pid text")
        .to_string();

    let mut observer = PgClient::connect(&scoped_cfg).expect("connect pg_locks observer");
    let (tx_start, rx_start) = std::sync::mpsc::channel::<()>();

    let second = thread::spawn(move || {
        rx_start.recv().expect("start signal");
        let (m2_json, meta2, e2) =
            build_live_migration_fixture("conc-live-2", "second", "2026-11-28T10:01:00Z");
        let run2 = PgMigrationRun {
            run_id: "conc-live-2",
            manifest_json: &m2_json,
            metadata: &meta2,
            events: std::slice::from_ref(&e2),
        };
        PgStore::migrate_empty_database(&mut client2, std::slice::from_ref(&run2), |_| {
            Ok::<(), ()>(())
        })
        .expect("session 2 migrate call")
        .expect("session 2 verify")
    });

    let (m1_json, meta1, e1) =
        build_live_migration_fixture("conc-live-1", "first", "2026-11-28T10:00:00Z");
    let run1 = PgMigrationRun {
        run_id: "conc-live-1",
        manifest_json: &m1_json,
        metadata: &meta1,
        events: std::slice::from_ref(&e1),
    };
    let first_admitted =
        PgStore::migrate_empty_database(&mut client1, std::slice::from_ref(&run1), |_| {
            tx_start.send(()).expect("signal session 2");
            wait_for_pg_advisory_waiter(&mut observer, &pid2);
            Ok::<(), ()>(())
        })
        .expect("session 1 migrate call")
        .expect("session 1 verify");
    assert!(first_admitted);

    let second_admitted = second.join().expect("join session 2");
    assert!(
        !second_admitted,
        "second concurrent migration under REPEATABLE READ session default must see first commit and refuse"
    );
    let ro = PgStore::connect_read_only(&scoped_cfg).expect("connect read only");
    assert_eq!(
        ro.list_run_ids().expect("list run ids"),
        vec!["conc-live-1"]
    );
}

fn terminate_route_lock_holder(admin: &mut PgClient, provider: &str, route: &str) {
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    sha2::Digest::update(&mut hasher, b"brokkr:pg-lock:v1:route\0");
    sha2::Digest::update(&mut hasher, provider.as_bytes());
    sha2::Digest::update(&mut hasher, [0u8]);
    sha2::Digest::update(&mut hasher, route.as_bytes());
    let digest = sha2::Digest::finalize(hasher);
    let key = i64::from_be_bytes(digest[..8].try_into().expect("sha256 has 32 bytes"));
    let classid = ((key as u64) >> 32) as i32;
    let objid = (key as u64) as i32;
    let c_str = classid.to_string();
    let o_str = objid.to_string();
    let res = admin
        .query(
            "SELECT pg_terminate_backend(pid) FROM pg_locks \
             WHERE locktype = 'advisory' AND objsubid = 1 \
               AND classid = $1::oid AND objid = $2::oid AND granted",
            &[Some(c_str.as_str()), Some(o_str.as_str())],
        )
        .expect("terminate live fence holder");
    assert!(
        !res.rows.is_empty(),
        "expected a live backend holding the route advisory lock"
    );
}

#[test]
#[ignore = "needs a live PostgreSQL named by BROKKR_TEST_PG_URL"]
fn live_pg_split_schema_fence_holds_after_dead_fence_connection() {
    let Some(base_cfg) = live_pg_config() else {
        return;
    };
    let (_g1, cfg_s1) = OwnedSchemaGuard::create(&base_cfg, "fence_s1");
    let (_g2, cfg_s2) = OwnedSchemaGuard::create(&base_cfg, "fence_s2");
    let mut admin = PgClient::connect(&base_cfg).expect("admin conn");
    let make = || -> brokkr_store::ports::DynJournal {
        PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_s1)
            .expect("split schema store")
            .into_dyn_journal()
    };
    let verify = PgEventLog::connect(&cfg_s2).expect("verify s2 log");
    assert_live_split_takeover_holds(make(), make(), &verify, &mut admin, "live-split-1");
}

fn provision_live_role(admin: &mut PgClient, schema: &str, role: &str) {
    for sql in [
        format!("CREATE ROLE \"{role}\" LOGIN PASSWORD 'brokkr_test_pw' NOSUPERUSER"),
        format!("GRANT USAGE ON SCHEMA \"{schema}\" TO \"{role}\""),
        format!("GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA \"{schema}\" TO \"{role}\""),
        format!("GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA \"{schema}\" TO \"{role}\""),
    ] {
        admin.query(&sql, &[]).expect("provision live role");
    }
}

fn provision_split_role_pair(
    base_cfg: &PgConfig,
    schema_tag: &str,
    role_prefix: &str,
) -> (
    OwnedSchemaGuard,
    PgClient,
    String,
    String,
    PgConfig,
    PgConfig,
) {
    let (guard, cfg_schema) = OwnedSchemaGuard::create(base_cfg, schema_tag);
    let _init = PgStore::connect(&cfg_schema).expect("init schema");
    let suffix = LIVE_SCHEMA_COUNTER.fetch_add(1, Ordering::Relaxed);
    let role_ev = format!("{role_prefix}_ev_{suffix}");
    let role_co = format!("{role_prefix}_co_{suffix}");
    let mut admin = PgClient::connect(base_cfg).expect("admin conn");
    for role in [&role_ev, &role_co] {
        provision_live_role(&mut admin, &guard.schema, role);
    }
    let mut cfg_ev = cfg_schema.clone();
    cfg_ev.user = role_ev.clone();
    cfg_ev.password = Some("brokkr_test_pw".into());
    let mut cfg_co = cfg_schema;
    cfg_co.user = role_co.clone();
    cfg_co.password = Some("brokkr_test_pw".into());
    (guard, admin, role_ev, role_co, cfg_ev, cfg_co)
}

fn drop_live_role(admin: &mut PgClient, role: &str) {
    for sql in [
        format!("REASSIGN OWNED BY \"{role}\" TO CURRENT_USER"),
        format!("DROP OWNED BY \"{role}\""),
        format!("DROP ROLE IF EXISTS \"{role}\""),
    ] {
        let _ = admin.query(&sql, &[]);
    }
}

fn assert_live_least_priv_shared_fence(cfg_ev: &PgConfig) {
    use brokkr_store::ports::OffsetDateTime;

    let shared_j = PgStore::connect(cfg_ev)
        .expect("least-priv unified PgStore connect without DDL")
        .into_dyn_journal();
    let mf_shared =
        json!({ "engine": "0.18.0", "feature": "live-lp-shared", "bundle_name": "fast" });
    shared_j
        .start_run(
            "live-lp-shared-1",
            &mf_shared,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({ "feature": "live-lp-shared", "manifest": mf_shared }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-10T00:00:00Z",
            },
        )
        .expect("start shared lp run");
    let now_lp = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let shared_ok = shared_j
        .append_clear_fenced(
            "live-lp-shared-1",
            &[("openai", "responses")],
            now_lp,
            &mut || {
                assert!(
                    shared_j.event_log().in_shared_fence_tx("live-lp-shared-1"),
                    "least-privilege single-role PgStore must prove shared fence tx"
                );
                shared_j.append_event(
                    "live-lp-shared-1",
                    NewEvent {
                        event_type: EventType::PhaseEntered,
                        payload: json!({ "phase": "lp-shared" }),
                        causation_id: None,
                        attempt_id: None,
                        ts: "2026-12-10T00:00:01Z",
                    },
                )
            },
        )
        .expect("least-priv shared fenced append succeeds");
    assert_eq!(shared_ok.seq, 2);
}

#[test]
#[ignore = "needs a live PostgreSQL named by BROKKR_TEST_PG_URL"]
fn live_pg_split_role_and_least_privilege_without_pg_control_system() {
    use brokkr_store::ports::OffsetDateTime;

    let Some(base_cfg) = live_pg_config() else {
        return;
    };
    let (guard, mut admin, role_ev, role_co, cfg_ev, cfg_co) =
        provision_split_role_pair(&base_cfg, "fence_role", "brokkr");
    let schema = &guard.schema;

    // Read-only open works with only table grants (no pg_control_system).
    let _ro = PgStore::connect_read_only(&cfg_ev).expect("least-priv read-only connect");

    assert_live_least_priv_shared_fence(&cfg_ev);

    let j = PgStore::connect_split(&cfg_ev, &cfg_ev, &cfg_co)
        .expect("split role store")
        .into_dyn_journal();
    let mf = json!({ "engine": "0.18.0", "feature": "live-role", "bundle_name": "fast" });
    j.start_run(
        "live-role-1",
        &mf,
        NewEvent {
            event_type: EventType::RunStarted,
            payload: json!({ "feature": "live-role", "manifest": mf }),
            causation_id: None,
            attempt_id: None,
            ts: "2026-12-10T00:00:00Z",
        },
    )
    .expect("start run");
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let ok = j
        .append_clear_fenced("live-role-1", &[("openai", "responses")], now, &mut || {
            j.append_event(
                "live-role-1",
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({ "phase": "role-fenced" }),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:01Z",
                },
            )
        })
        .expect("split-role fenced append succeeds");
    assert_eq!(ok.seq, 2);

    // Same-schema split-role cooldown writer must bump brokkr_fence_epochs once
    // inside the coordination transaction without waiting on its own row lock.
    let wait_env = j
        .append_event(
            "live-role-1",
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "fx-live-role",
                    "error": "rate limited",
                    "waits": [{
                        "provider": "anthropic",
                        "route": "messages",
                        "until": "2027-01-16T00:00:00Z",
                        "words": "limited",
                        "retry_after_seconds": 30,
                        "seconds": 30,
                        "rounds": 1
                    }]
                }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-10T00:00:01Z",
            },
        )
        .expect("append split-role wait");
    assert_eq!(
        j.apply_cooldowns("live-role-1", std::slice::from_ref(&wait_env))
            .expect("same-schema split-role cooldown writer must not self-wait"),
        1
    );

    // Revoke INSERT on brokkr_events from role_ev while role_co keeps it:
    // fenced append must refuse 42501 rather than running as role_co.
    admin
        .query(
            &format!("REVOKE INSERT ON \"{schema}\".brokkr_events FROM \"{role_ev}\""),
            &[],
        )
        .expect("revoke insert");
    let acl_err = j
        .append_clear_fenced("live-role-1", &[("openai", "responses")], now, &mut || {
            j.append_event(
                "live-role-1",
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({ "phase": "acl-blocked" }),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:02Z",
                },
            )
        })
        .unwrap_err();
    assert!(matches!(acl_err, StoreError::Io(_)), "{acl_err:?}");
    assert_eq!(j.head("live-role-1").expect("head").0, 3);

    drop(j);
    drop(_ro);
    for role in [&role_ev, &role_co] {
        drop_live_role(&mut admin, role);
    }
}

fn assert_shared_rollback(
    observer: &PgStore,
    admin: &mut PgClient,
    schema: &str,
    first_hash: &str,
    projected_hash: &str,
) {
    let run = "live-shared-1";
    assert_eq!(observer.head(run).unwrap(), (1, first_hash.to_owned()));
    assert_eq!(observer.pending_cooldown_runs().unwrap(), Vec::new());
    let snapshot = admin
        .query(
            &format!(
                r#"SELECT head_seq, head_hash,
            (SELECT count(*) FROM "{schema}".brokkr_projected_events WHERE run_id = $1)
            FROM "{schema}".brokkr_projected_runs WHERE run_id = $1"#
            ),
            &[Some(run)],
        )
        .unwrap();
    let row = &snapshot.rows[0];
    assert_eq!(row.get_i64(0).unwrap(), 1);
    assert_eq!(row.get_str(1).unwrap(), projected_hash);
    assert_eq!(row.get_i64(2).unwrap(), 1);
}

#[test]
#[ignore = "needs a live PostgreSQL named by BROKKR_TEST_PG_URL"]
fn live_pg_shared_tx_rolls_back_and_projection_failure_reports_rolled_back() {
    use brokkr_store::ports::OffsetDateTime;

    let Some(base_cfg) = live_pg_config() else {
        return;
    };
    let (guard, cfg) = OwnedSchemaGuard::create(&base_cfg, "fence_shared");
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();

    // 1. Unified PgStore shares the fencing tx: terminating the fence backend
    //    rolls back both the event and its projection.
    let j = PgStore::connect(&cfg)
        .expect("connect unified")
        .into_dyn_journal();
    let mf = json!({ "engine": "0.18.0", "feature": "live-shared", "bundle_name": "fast" });
    let first = j
        .start_run(
            "live-shared-1",
            &mf,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({ "feature": "live-shared", "manifest": mf }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-10T00:00:00Z",
            },
        )
        .expect("start shared run");

    let mut admin = PgClient::connect(&base_cfg).expect("admin conn");
    let err = j
        .append_clear_fenced(
            "live-shared-1",
            &[("openai", "responses")],
            now,
            &mut || {
                let env = j.append_event(
                    "live-shared-1",
                    NewEvent {
                        event_type: EventType::PhaseEntered,
                        payload: json!({ "phase": "rolled-back" }),
                        causation_id: None,
                        attempt_id: None,
                        ts: "2026-12-10T00:00:01Z",
                    },
                )?;
                terminate_route_lock_holder(&mut admin, "openai", "responses");
                Ok(env)
            },
        )
        .unwrap_err();
    assert!(
        matches!(err, StoreError::Io(_) | StoreError::CommitIndeterminate(_)),
        "{err:?}"
    );
    let verify = PgStore::connect(&cfg).expect("verify unified");
    let schema = &guard.schema;
    let hash = &first.event_hash;
    assert_shared_rollback(&verify, &mut admin, schema, hash, hash);

    // 2. Divergent projection inside shared fence returns FencedAppendRolledBack
    //    (never ProjectionLag) and rolls back the event.
    admin
        .query(
            &format!(
                "UPDATE \"{schema}\".brokkr_projected_runs SET head_hash = 'corrupt' WHERE run_id = 'live-shared-1'"
            ),
            &[],
        )
        .expect("corrupt projection head");
    let j2 = PgStore::connect(&cfg)
        .expect("connect unified 2")
        .into_dyn_journal();
    let proj_err = j2
        .append_clear_fenced(
            "live-shared-1",
            &[("openai", "responses")],
            now,
            &mut || {
                j2.append_event(
                    "live-shared-1",
                    NewEvent {
                        event_type: EventType::PhaseEntered,
                        payload: json!({ "phase": "proj-rb" }),
                        causation_id: None,
                        attempt_id: None,
                        ts: "2026-12-10T00:00:02Z",
                    },
                )
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            &proj_err,
            StoreError::FencedAppendRolledBack { run_id, .. } if run_id == "live-shared-1"
        ),
        "expected FencedAppendRolledBack on live PG, got: {proj_err:?}"
    );
    assert_shared_rollback(&verify, &mut admin, schema, hash, "corrupt");
}

fn assert_live_split_takeover_holds(
    j1: brokkr_store::ports::DynJournal,
    j2: brokkr_store::ports::DynJournal,
    verify: &dyn EventLog,
    coord_admin: &mut PgClient,
    run_id: &str,
) {
    use brokkr_store::ports::{LockProofLost, OffsetDateTime};

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let mf = json!({ "engine": "0.18.0", "feature": run_id, "bundle_name": "fast" });
    j1.start_run(
        run_id,
        &mf,
        NewEvent {
            event_type: EventType::RunStarted,
            payload: json!({ "feature": run_id, "manifest": mf }),
            causation_id: None,
            attempt_id: None,
            ts: "2026-12-10T00:00:00Z",
        },
    )
    .expect("start live takeover run");

    let mut j2_slot = Some(j2);
    let err = j1
        .append_clear_fenced(run_id, &[("openai", "responses")], now, &mut || {
            terminate_route_lock_holder(coord_admin, "openai", "responses");
            let entered = Arc::new(Barrier::new(2));
            let release = Arc::new(Barrier::new(2));
            let entered_bg = Arc::clone(&entered);
            let release_bg = Arc::clone(&release);
            let j2 = j2_slot.take().unwrap();
            let peer = thread::spawn(move || {
                j2.append_clear_fenced(
                    "live-takeover-peer",
                    &[("openai", "responses")],
                    now,
                    &mut || {
                        entered_bg.wait();
                        release_bg.wait();
                        Err(StoreError::RunNotFound("peer-noop".into()))
                    },
                )
                .unwrap_err()
            });
            entered.wait();
            let stale = j1.append_event(
                run_id,
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({ "phase": "stale" }),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:01Z",
                },
            );
            release.wait();
            let _ = peer.join().unwrap();
            stale
        })
        .unwrap_err();
    let StoreError::Io(io_err) = &err else {
        panic!("stale split append must refuse LockProofLost on live PG, got: {err:?}");
    };
    assert!(
        io_err
            .get_ref()
            .and_then(|src| src.downcast_ref::<LockProofLost>())
            .is_some(),
        "expected LockProofLost source, got: {err:?}"
    );
    assert_eq!(verify.head(run_id).expect("head").0, 1);
}

#[test]
#[ignore = "needs a live PostgreSQL named by BROKKR_TEST_PG_URL"]
fn live_pg_split_role_takeover_holds_after_dead_fence_connection() {
    let Some(base_cfg) = live_pg_config() else {
        return;
    };
    let (_guard, mut admin, role_ev, role_co, cfg_ev, cfg_co) =
        provision_split_role_pair(&base_cfg, "fence_role_tk", "brokkr_tk");

    let j1: brokkr_store::ports::DynJournal = PgStore::connect_split(&cfg_ev, &cfg_ev, &cfg_co)
        .expect("split role store")
        .into_dyn_journal();
    // Successor is a shared single-role PgStore on the same schema.
    let j2 = PgStore::connect(&cfg_ev)
        .expect("shared successor")
        .into_dyn_journal();
    let verify = PgEventLog::connect(&cfg_ev).expect("verify log");
    assert_live_split_takeover_holds(j1, j2, &verify, &mut admin, "live-role-tk-1");
    drop(verify);
    for role in [&role_ev, &role_co] {
        drop_live_role(&mut admin, role);
    }
}

fn live_pg_secondary_config() -> Option<PgConfig> {
    let url = std::env::var("BROKKR_TEST_PG_URL_2").ok()?;
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(PgConfig::parse(trimmed).expect("valid BROKKR_TEST_PG_URL_2"))
}

fn assert_equal_live_session_context(cfg_a: &PgConfig, cfg_b: &PgConfig) {
    let read_ctx = |cfg: &PgConfig| -> (String, String, String) {
        let mut c = PgClient::connect(cfg).expect("connect for session context check");
        let res = c
            .query(
                "SELECT current_database(), current_schema(), current_user",
                &[],
            )
            .expect("session context query");
        let row = &res.rows[0];
        (
            row.get_str(0).unwrap().to_string(),
            row.get_str(1).unwrap().to_string(),
            row.get_str(2).unwrap().to_string(),
        )
    };
    let ctx_a = read_ctx(cfg_a);
    let ctx_b = read_ctx(cfg_b);
    assert_eq!(
        ctx_a, ctx_b,
        "multi-address and cloned-cluster twins require equal (database, schema, role) across both live servers"
    );
}

fn forward_proxy_connection(mut client: std::net::TcpStream, host: &str, port: u16) {
    use std::io;
    use std::net::{Shutdown, TcpStream};
    let Ok(mut upstream) = TcpStream::connect((host, port)) else {
        return;
    };
    let _ = client.set_nonblocking(false);
    let Ok(mut c_in) = client.try_clone() else {
        return;
    };
    let Ok(mut u_out) = upstream.try_clone() else {
        return;
    };
    let t = thread::spawn(move || {
        let _ = io::copy(&mut c_in, &mut u_out);
        let _ = u_out.shutdown(Shutdown::Write);
    });
    let _ = io::copy(&mut upstream, &mut client);
    let _ = client.shutdown(Shutdown::Write);
    let _ = t.join();
}

struct LiveMultiTargetProxy {
    port: u16,
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl LiveMultiTargetProxy {
    fn start(targets: Vec<(String, u16)>) -> Self {
        use std::collections::VecDeque;
        use std::net::TcpListener;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind live multi-target proxy");
        listener.set_nonblocking(true).expect("nonblocking proxy");
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let fallback = targets.last().cloned().expect("at least one target");
        let mut queue: VecDeque<(String, u16)> = targets.into();
        let handle = thread::spawn(move || {
            let mut workers = Vec::new();
            while !stop_bg.load(Ordering::Relaxed) {
                let Ok((client, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                };
                if stop_bg.load(Ordering::Relaxed) {
                    break;
                }
                let (host, tport) = queue.pop_front().unwrap_or_else(|| fallback.clone());
                workers.push(thread::spawn(move || {
                    forward_proxy_connection(client, &host, tport);
                }));
            }
            for w in workers {
                let _ = w.join();
            }
        });
        Self {
            port,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for LiveMultiTargetProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = std::net::TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[test]
#[ignore = "needs two live PostgreSQL targets named by BROKKR_TEST_PG_URL and BROKKR_TEST_PG_URL_2"]
fn live_pg_multi_address_takeover_holds_after_dead_fence_connection() {
    let Some(cfg_a) = live_pg_config() else {
        return;
    };
    let Some(cfg_b) = live_pg_secondary_config() else {
        return;
    };
    // Create the exact same schema name on both independent servers and assert
    // identical (database, schema, role) so replacing live proof with context
    // equality fails this twin.
    let (ga, schema_a) = OwnedSchemaGuard::create(&cfg_a, "fence_ma");
    let (_gb, schema_b) = OwnedSchemaGuard::create_named(&cfg_b, ga.schema.clone());
    assert_equal_live_session_context(&schema_a, &schema_b);

    let target_a = (cfg_a.host.clone(), cfg_a.port);
    let target_b = (cfg_b.host.clone(), cfg_b.port);
    // Route each PgStore::connect trio (event, proj, coord) -> (A, A, B) through one URL.
    let proxy = LiveMultiTargetProxy::start(vec![
        target_a.clone(),
        target_a.clone(),
        target_b.clone(),
        target_a.clone(),
        target_a,
        target_b,
    ]);
    let proxy_url = format!(
        "postgres://{}@127.0.0.1:{}/{}?search_path={}",
        cfg_a.user, proxy.port, cfg_a.database, ga.schema
    );
    let proxy_cfg = PgConfig::parse(&proxy_url)
        .expect("valid proxy url")
        .with_password(cfg_a.password.clone())
        .expect("preserve password");
    let mut admin_b = PgClient::connect(&cfg_b).expect("admin b");
    let j1 = PgStore::connect(&proxy_cfg)
        .expect("multi-address store 1")
        .into_dyn_journal();
    let j2 = PgStore::connect(&proxy_cfg)
        .expect("multi-address store 2")
        .into_dyn_journal();
    let verify = PgEventLog::connect(&schema_a).expect("verify a");
    assert_live_split_takeover_holds(j1, j2, &verify, &mut admin_b, "live-ma-tk-1");
}

#[test]
#[ignore = "needs primary and cloned PostgreSQL targets named by BROKKR_TEST_PG_URL and BROKKR_TEST_PG_URL_2"]
fn live_pg_cloned_cluster_takeover_holds_after_dead_fence_connection() {
    let Some(cfg_orig) = live_pg_config() else {
        return;
    };
    let Some(cfg_clone) = live_pg_secondary_config() else {
        return;
    };
    // Create the exact same schema name on both primary and cloned servers and
    // assert identical (database, schema, role) so replacing live proof with
    // context equality fails this twin.
    let (g1, schema_orig) = OwnedSchemaGuard::create(&cfg_orig, "fence_clone");
    let (_g2, schema_clone) = OwnedSchemaGuard::create_named(&cfg_clone, g1.schema.clone());
    assert_equal_live_session_context(&schema_orig, &schema_clone);

    let mut admin_orig = PgClient::connect(&cfg_orig).expect("admin orig");
    let make = || -> brokkr_store::ports::DynJournal {
        PgStore::connect_split(&schema_clone, &schema_clone, &schema_orig)
            .expect("cloned split store")
            .into_dyn_journal()
    };
    let verify = PgEventLog::connect(&schema_clone).expect("verify clone");
    assert_live_split_takeover_holds(make(), make(), &verify, &mut admin_orig, "live-clone-tk-1");
}

/// Live PostgreSQL proof of queue merge witnesses (`#1695`): DDL creation is
/// idempotent, `queue_merge` enforces the same entry-state refusals as SQLite,
/// the `EXISTS` predicate releases `--after N:merged` waits and survives a
/// fresh read-only re-read, and a pre-existing v4 database lacking the
/// additive `brokkr_queue_merges` table opens and reads cleanly read-only.
#[test]
#[ignore = "needs a live PostgreSQL named by BROKKR_TEST_PG_URL"]
fn live_pg_queue_merge_releases_merged_wait_and_survives_reread() {
    let base_cfg =
        live_pg_config().expect("set BROKKR_TEST_PG_URL to run this ignored live PostgreSQL test");
    let (_guard, cfg) = OwnedSchemaGuard::create(&base_cfg, "merge");
    let pg = PgStore::connect(&cfg).expect("initial connect");
    let _pg_again = PgStore::connect(&cfg).expect("idempotent second connect");

    let by = Attribution {
        operator: "live-reviewer",
        reason: "PR #1695 merged",
    };
    let (prereq, dependent, run_id) = setup_live_linked_merge_pair(&pg, by);
    verify_live_merge_wait_and_reread(&pg, &cfg, prereq, dependent, run_id, by);
    verify_live_additive_merges_read_only(&cfg, prereq, run_id);
}

fn live_merge_judge(wait: Wait) -> impl FnMut(&ClaimCandidate<'_>) -> Judgement {
    move |candidate: &ClaimCandidate<'_>| {
        if candidate
            .waits
            .iter()
            .all(|w| w.wait == wait && matches!(w.state, EntryState::Claimed { merged: true, .. }))
        {
            Judgement::Admit
        } else {
            Judgement::Defer
        }
    }
}

fn setup_live_linked_merge_pair(
    pg: &PgStore,
    by: Attribution<'_>,
) -> (EntryId, EntryId, &'static str) {
    let now = "2026-12-12T12:00:00Z";
    let prereq = pg
        .enqueue(
            &NewEntry {
                payload: "prereq",
                priority: 0,
                waits: &[],
            },
            now,
        )
        .expect("enqueue prereq");
    let wait = Wait {
        entry: prereq,
        on: WaitOn::Merged,
    };
    let dependent = pg
        .enqueue(
            &NewEntry {
                payload: "dependent",
                priority: 1,
                waits: &[wait],
            },
            now,
        )
        .expect("enqueue dependent");

    assert!(matches!(
        pg.queue_merge(EntryId(999_999), by),
        Err(StoreError::Queue(QueueRefusal::UnknownEntry(EntryId(
            999_999
        ))))
    ));
    assert!(matches!(
        pg.queue_merge(prereq, by),
        Err(StoreError::Queue(QueueRefusal::Unstarted(id))) if id == prereq
    ));

    let ask = ClaimRequest {
        worker: "live-worker",
        generation: pg.dispatch_hold(42).expect("dispatch hold"),
        now,
    };
    let mut judge = live_merge_judge(wait);
    let ClaimOutcome::Claimed(first) = pg.claim_next(&ask, &mut judge).expect("claim prereq")
    else {
        panic!("expected prerequisite claim");
    };
    assert_eq!(first.id, prereq);
    assert!(matches!(
        pg.queue_merge(prereq, by),
        Err(StoreError::Queue(QueueRefusal::Launching(id))) if id == prereq
    ));

    pg.queue_reclaim_port(prereq, ask.worker, ask.generation, "released")
        .expect("release prereq");
    assert!(matches!(
        pg.queue_merge(prereq, by),
        Err(StoreError::Queue(QueueRefusal::Unstarted(id))) if id == prereq
    ));

    let ClaimOutcome::Claimed(reclaimed) = pg.claim_next(&ask, &mut judge).expect("reclaim prereq")
    else {
        panic!("expected prerequisite reclaim");
    };
    assert_eq!(reclaimed.id, prereq);
    let run_id = "live-merge-run";
    pg.create_run(
        run_id,
        &json!({
            "schema_version": 1,
            "run_id": run_id,
            "feature": "live-merge",
            "bundle_name": "self",
            "created_at": now,
            "phase_machine_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
            "bundle_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
        }),
    )
    .expect("create run");
    pg.queue_link_port(prereq, ask.worker, ask.generation, run_id, "linked")
        .expect("link prereq");
    (prereq, dependent, run_id)
}

fn verify_live_merge_wait_and_reread(
    pg: &PgStore,
    cfg: &PgConfig,
    prereq: EntryId,
    dependent: EntryId,
    run_id: &str,
    by: Attribution<'_>,
) {
    let wait = Wait {
        entry: prereq,
        on: WaitOn::Merged,
    };
    let ask = ClaimRequest {
        worker: "live-worker",
        generation: pg.dispatch_hold(43).expect("dispatch hold"),
        now: "2026-12-12T12:01:00Z",
    };
    let mut judge = live_merge_judge(wait);
    assert_eq!(
        pg.claim_next(&ask, &mut judge).expect("defer dependent"),
        ClaimOutcome::Deferred { judged: 1 }
    );

    pg.queue_merge(prereq, by).expect("record merge");
    pg.queue_merge(prereq, by)
        .expect("repeat merge appends witness");

    let expected = EntryState::Claimed {
        run: run_id.into(),
        merged: true,
    };
    let ro = PgStore::connect_read_only(cfg).expect("read-only reconnect");
    assert_eq!(ro.queue_entry(prereq).expect("read entry").state, expected);
    assert_eq!(
        ro.list_queue()
            .expect("list queue")
            .into_iter()
            .find(|entry| entry.id == prereq)
            .expect("prereq listed")
            .state,
        expected
    );

    let ClaimOutcome::Claimed(dep_claim) = pg
        .claim_next(&ask, &mut judge)
        .expect("claim dependent after merge")
    else {
        panic!("expected dependent claim after merge");
    };
    assert_eq!(dep_claim.id, dependent);
}

fn verify_live_additive_merges_read_only(cfg: &PgConfig, prereq: EntryId, run_id: &str) {
    let mut admin = PgClient::connect(cfg).expect("admin connect");
    admin
        .query("DROP TABLE brokkr_queue_merges", &[])
        .expect("drop additive merges table");
    let ro_legacy = PgStore::connect_read_only(cfg).expect("read-only without merges table");
    let unmerged = EntryState::Claimed {
        run: run_id.into(),
        merged: false,
    };
    assert_eq!(
        ro_legacy
            .queue_entry(prereq)
            .expect("legacy queue_entry")
            .state,
        unmerged
    );
    assert_eq!(
        ro_legacy
            .list_queue()
            .expect("legacy list_queue")
            .into_iter()
            .find(|entry| entry.id == prereq)
            .expect("legacy prereq listed")
            .state,
        unmerged
    );
    let _repaired = PgStore::connect(cfg).expect("writable connect recreates merges table");
}
