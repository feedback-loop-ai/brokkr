//! Live PostgreSQL integration suite gated on `BROKKR_TEST_PG_URL`.
//!
//! When `BROKKR_TEST_PG_URL` is unset, the non-ignored tests (and the ignored
//! `live_pg_workers_enqueue_and_claim_disjoint_entries_in_one_database`)
//! return cleanly so offline `cargo test --workspace` runs without an external
//! PostgreSQL daemon; `live_pg_queue_merge_releases_merged_wait_and_survives_reread`
//! stays `#[ignore]` and fails naming `BROKKR_TEST_PG_URL` if selected
//! without it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    ClaimCandidate, ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, Journal, Judgement,
    NewEvent, ProjectionStore, RunMetadata,
};
use brokkr_store::{
    Attribution, EntryId, EntryState, Generation, NewEntry, QueueRefusal, StoreError, Wait, WaitOn,
};
use brokkr_store_pg::{
    PgClient, PgConfig, PgCoordinationStore, PgEventLog, PgMigrationRun, PgProjectionStore, PgStore,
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

    let event_log = PgEventLog::connect(&cfg).expect("init event log");
    let projections = PgProjectionStore::connect(&cfg).expect("init projections");
    let coordination = PgCoordinationStore::connect(&cfg).expect("init coordination");
    let journal = Journal::new(event_log, projections, coordination);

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
    verify_live_skip_locked_and_unified(&cfg, journal.coordination());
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
    journal: &Journal<PgEventLog, PgProjectionStore, PgCoordinationStore>,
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
    journal: &Journal<PgEventLog, PgProjectionStore, PgCoordinationStore>,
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
    let imported_journal = Journal::new(&store, &store, &store);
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

fn verify_live_skip_locked_and_unified(cfg: &PgConfig, _coord: &PgCoordinationStore) {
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
    let claimed_by_w1 = claim_admitting(&unified, "worker-1", 1, "2026-11-27T12:06:05Z");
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
}

fn append_live_effect_lifecycle(
    journal: &Journal<PgEventLog, PgProjectionStore, PgCoordinationStore>,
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
        let mut client = PgClient::connect(base_cfg).expect("connect to create owned schema");
        client
            .query(&format!("CREATE SCHEMA {schema}"), &[])
            .expect("create owned schema");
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
