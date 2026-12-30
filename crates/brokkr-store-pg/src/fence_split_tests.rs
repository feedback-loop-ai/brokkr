//! Deterministic split-topology route-fence tests (`#1463`, operator ruling
//! 2026-12-14): another schema, another role, multi-address target, and cloned
//! cluster identity. Each topology proves both interleavings when the fence
//! connection dies mid-callback and a new holder acquires:
//! 1. New holder bumps epoch first -> stale append refuses with `LockProofLost`.
//! 2. Stale append takes `FOR SHARE` first -> new holder blocks until stale
//!    append commits wholly before the new tenure begins.

mod session_tests;

use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use brokkr_core::envelope::{ChainError, EventType};
use brokkr_store::ports::{
    CoordinationStore, DynJournal, EventLog, Journal, KeptAsk, LockProofLost, NewEvent,
    OffsetDateTime, ProjectionStore,
};
use brokkr_store::{StoreError, TopologyRefusal};
use serde_json::json;

use crate::fence_epochs::LOCK_FENCE_EPOCH_SHARE_SQL;
use crate::fence_tests::{
    checked_fence, phase_after, session_fence, session_lock, without_relocking,
};
use crate::slice2b_tests::seed_fenced_wait_pair;
use crate::test_support::{
    route_advisory_key, route_epoch_subject, sample_manifest, sealed_env, MockPgServer,
    MultiTargetProxy,
};
use crate::{PgConfig, PgCoordinationStore, PgEventLog, PgProjectionStore, PgStore};

fn append_stale(
    log: &dyn EventLog,
    run: &str,
    old_head: &str,
    event: &brokkr_core::envelope::EventEnvelope,
) -> Result<brokkr_core::envelope::EventEnvelope, StoreError> {
    log.append_envelopes(run, (1, old_head), std::slice::from_ref(event))?;
    Ok(event.clone())
}

fn short_cfg(url: &str) -> PgConfig {
    let mut cfg = PgConfig::parse(url).unwrap();
    cfg.io_timeout = Duration::from_secs(2);
    cfg
}

fn start_run(journal: &DynJournal, run_id: &str, feature: &str) {
    let mf = sample_manifest(feature);
    journal
        .start_run(
            run_id,
            &mf,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": feature, "manifest": mf}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-10T00:00:00Z",
            },
        )
        .unwrap();
}

fn phase_event(phase: &str, ts: &'static str) -> NewEvent<'static> {
    NewEvent {
        event_type: EventType::PhaseEntered,
        payload: json!({"phase": phase}),
        causation_id: None,
        attempt_id: None,
        ts,
    }
}

fn is_lock_proof_lost(err: &StoreError) -> bool {
    matches!(
        err,
        StoreError::Io(io)
            if io
                .get_ref()
                .and_then(|s| s.downcast_ref::<LockProofLost>())
                .is_some()
    )
}

struct SplitTargets<'a> {
    coord_srv: &'a MockPgServer,
    event_srv: &'a MockPgServer,
    event_schema: &'a str,
}

fn assert_split_topology_holds<F>(
    make_journal: F,
    coord_srv: &MockPgServer,
    event_srv: &MockPgServer,
    event_schema: &str,
) where
    F: Fn() -> DynJournal + Send + Sync,
{
    assert_split_pair_holds(
        &make_journal,
        &make_journal,
        coord_srv,
        event_srv,
        event_schema,
    );
}

fn assert_split_pair_holds<P, S>(
    make_pred: &P,
    make_succ: &S,
    coord_srv: &MockPgServer,
    event_srv: &MockPgServer,
    event_schema: &str,
) where
    P: Fn() -> DynJournal + Send + Sync,
    S: Fn() -> DynJournal + Send + Sync,
{
    let targets = SplitTargets {
        coord_srv,
        event_srv,
        event_schema,
    };
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let route_key = route_advisory_key("openai", "responses");

    // Interleaving A: fence dies mid-callback, new holder acquires & bumps
    // epoch first -> stale append refuses with `LockProofLost`.
    let j1 = make_pred();
    let j2 = make_succ();
    let run_refuse = "run-split-refuse";
    let run_peer = "run-split-peer";
    start_run(&j1, run_refuse, "split-refuse");
    start_run(&j2, run_peer, "split-peer");
    let mut j2_slot = Some(j2);

    let mut append_err: Option<StoreError> = None;
    let fence_err = j1
        .append_clear_fenced(run_refuse, &[("openai", "responses")], now, &mut || {
            let fence_conn = coord_srv
                .advisory_lock_holder(route_key)
                .expect("holder 1 holds route lock");
            coord_srv.kill_connection(fence_conn);
            coord_srv.wait_for_advisory_release(route_key);

            // Disconnect wakes the peer if either side fails an assertion.
            let (entered_tx, entered_rx) = std::sync::mpsc::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let j2_bg = j2_slot.take().unwrap();
            let peer = thread::spawn(move || {
                j2_bg
                    .append_clear_fenced(run_peer, &[("openai", "responses")], now, &mut || {
                        entered_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        j2_bg.append_event(run_peer, phase_event("peer", "2026-12-10T00:00:02Z"))
                    })
                    .unwrap()
            });
            entered_rx.recv().unwrap();

            let stale_res =
                j1.append_event(run_refuse, phase_event("stale", "2026-12-10T00:00:01Z"));
            release_tx.send(()).unwrap();
            let peer_env = peer.join().unwrap();
            assert_eq!(peer_env.seq, 2);
            let err = stale_res.expect_err("stale append after epoch bump must refuse");
            assert!(
                is_lock_proof_lost(&err),
                "expected LockProofLost, got: {err:?}"
            );
            append_err = Some(err);
            Err(append_err.take().unwrap())
        })
        .unwrap_err();
    assert!(is_lock_proof_lost(&fence_err), "{fence_err:?}");
    let verify_a = make_pred();
    assert_eq!(verify_a.head(run_refuse).unwrap().0, 1);
    assert_eq!(verify_a.head(run_peer).unwrap().0, 2);

    assert_split_interleaving_b(make_pred, make_succ, &targets);
}

fn assert_split_interleaving_b(
    make_pred: &(dyn Fn() -> DynJournal + Send + Sync),
    make_succ: &(dyn Fn() -> DynJournal + Send + Sync),
    targets: &SplitTargets<'_>,
) {
    let (coord_srv, event_srv, event_schema) =
        (targets.coord_srv, targets.event_srv, targets.event_schema);
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let route_key = route_advisory_key("openai", "responses");
    let subject = route_epoch_subject("openai", "responses");
    // Interleaving B: stale append acquires `FOR SHARE` on `brokkr_fence_epochs`
    // BEFORE new holder bumps epoch -> new holder blocks on `FOR SHARE` until
    // stale append commits wholly before new holder's tenure begins.
    let j_old = make_pred();
    let j_new = make_succ();
    let run_order = "run-split-order";
    start_run(&j_old, run_order, "split-order");

    let entered_share = Arc::new(Barrier::new(2));
    let release_share = Arc::new(Barrier::new(2));
    let es_hook = Arc::clone(&entered_share);
    let rs_hook = Arc::clone(&release_share);
    event_srv.db.lock().unwrap().on_query_unlocked = Some((
        LOCK_FENCE_EPOCH_SHARE_SQL.to_string(),
        Arc::new(move || {
            es_hook.wait();
            rs_hook.wait();
        }),
    ));

    let old_handle = thread::spawn(move || {
        j_old.append_clear_fenced(run_order, &[("openai", "responses")], now, &mut || {
            j_old.append_event(run_order, phase_event("in-flight", "2026-12-10T00:00:03Z"))
        })
    });
    // Wait until old holder holds `FOR SHARE` on `brokkr_fence_epochs`.
    entered_share.wait();
    let old_coord_conn = coord_srv
        .advisory_lock_holder(route_key)
        .expect("old holder holds route lock");
    coord_srv.kill_connection(old_coord_conn);
    coord_srv.wait_for_advisory_release(route_key);

    // Start new holder: it acquires the route lock, then blocks in
    // `prepare_route_fence` waiting on old holder's `FOR SHARE` row lock.
    let new_handle = thread::spawn(move || {
        j_new
            .append_clear_fenced(run_order, &[("openai", "responses")], now, &mut || {
                assert_eq!(
                    j_new.head(run_order).unwrap().0,
                    2,
                    "new holder's tenure must see in-flight append already committed"
                );
                j_new.append_event(run_order, phase_event("new-tenure", "2026-12-10T00:00:04Z"))
            })
            .unwrap()
    });
    event_srv.wait_for_epoch_waiter(event_schema, &subject);
    release_share.wait();

    // Old holder's event committed wholly before new holder's tenure; the dead
    // coordination COMMIT surfaces a typed FencedAppendLanded carrying seq 2.
    let old_res = old_handle.join().unwrap();
    assert!(
        matches!(
            &old_res,
            Err(StoreError::FencedAppendLanded { envelope, source })
                if envelope.run_id == run_order
                    && envelope.seq == 2
                    && matches!(source.as_ref(), StoreError::CommitIndeterminate(_))
        ),
        "expected FencedAppendLanded carrying committed seq 2, got: {old_res:?}"
    );
    let new_env = new_handle.join().unwrap();
    assert_eq!(new_env.seq, 3);
    let verify_b = make_pred();
    assert_eq!(verify_b.head(run_order).unwrap().0, 3);
}

fn split_journal(cfg_ev: &PgConfig, cfg_co: &PgConfig) -> DynJournal {
    PgStore::connect_split(cfg_ev, cfg_ev, cfg_co)
        .unwrap()
        .into_dyn_journal()
}

fn role_cfgs(port: u16) -> (PgConfig, PgConfig) {
    (
        short_cfg(&format!("postgres://event_role:pw@127.0.0.1:{port}/brokkr")),
        short_cfg(&format!("postgres://coord_role:pw@127.0.0.1:{port}/brokkr")),
    )
}

fn schema_cfgs(srv: &MockPgServer) -> (PgConfig, PgConfig) {
    (
        short_cfg(&format!("{}?search_path=s1", srv.url())),
        short_cfg(&format!("{}?search_path=s2", srv.url())),
    )
}

#[test]
fn split_topology_another_schema_in_same_database() {
    let srv = MockPgServer::start();
    let (cfg_s1, cfg_s2) = schema_cfgs(&srv);
    assert_split_topology_holds(|| split_journal(&cfg_s2, &cfg_s1), &srv, &srv, "s2");
}

#[test]
fn split_topology_another_role() {
    let srv = MockPgServer::start();
    let (cfg_event, cfg_coord) = role_cfgs(srv.port);
    assert_split_topology_holds(
        || split_journal(&cfg_event, &cfg_coord),
        &srv,
        &srv,
        "public",
    );
}

#[test]
fn split_topology_multi_address_target_across_two_servers() {
    let srv_event = MockPgServer::start();
    let srv_coord = MockPgServer::start();
    // A publisher may dial independently after commit. Give each store
    // its own scripted triple so that cannot consume another store's dial.
    let proxies = std::sync::Mutex::new(Vec::new());
    let endpoint = || {
        let proxy = MultiTargetProxy::start(vec![
            srv_event.port,
            srv_event.port,
            srv_coord.port,
            srv_event.port,
        ]);
        let config = short_cfg(&proxy.url());
        proxies.lock().unwrap().push(proxy);
        config
    };

    // First prove High 5: a multi-address PgStore never copies event_log's
    // identity onto coordination or routes writes onto server B. Seed run at
    // seq 2 on server A (event) and seq 1 on server B (coord); appending
    // expecting seq 1 MUST fail with HeadMoved, never succeed on server B.
    let store_a = PgEventLog::connect(&short_cfg(&srv_event.url())).unwrap();
    let store_b = PgEventLog::connect(&short_cfg(&srv_coord.url())).unwrap();
    let mf = sample_manifest("multi-addr-head");
    let e1 = sealed_env(
        "run-ma-head",
        1,
        brokkr_core::canonical::ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "multi-addr-head", "manifest": mf}),
        "2026-12-10T00:00:00Z",
    );
    let e2 = sealed_env(
        "run-ma-head",
        2,
        &e1.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "already-at-2"}),
        "2026-12-10T00:00:01Z",
    );
    store_a
        .create_run_with_events("run-ma-head", &mf, &[e1.clone(), e2.clone()])
        .unwrap();
    store_b
        .create_run_with_events("run-ma-head", &mf, std::slice::from_ref(&e1))
        .unwrap();

    let multi_store = PgStore::connect(&endpoint()).unwrap();
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let stale = sealed_env(
        "run-ma-head",
        2,
        &e1.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "stale-seq-2"}),
        "2026-12-10T00:00:02Z",
    );
    let head_err = multi_store
        .append_clear_fenced(
            "run-ma-head",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || append_stale(&multi_store, "run-ma-head", &e1.event_hash, &stale),
        )
        .unwrap_err();
    assert!(
        matches!(
            head_err,
            StoreError::HeadMoved {
                expected_seq: 1,
                found_seq: 2
            }
        ),
        "multi-address store must hit event server A and refuse HeadMoved, got: {head_err:?}"
    );
    assert_eq!(store_b.head("run-ma-head").unwrap().0, 1);

    // Also verify connect_read_only across multi-address proxy reads each
    // connection's own context cleanly.
    let _ro = PgStore::connect_read_only(&endpoint()).unwrap();

    // Now run both deterministic dead-fence interleavings through PgStore -> DynJournal.
    assert_split_topology_holds(
        || PgStore::connect(&endpoint()).unwrap().into_dyn_journal(),
        &srv_coord,
        &srv_event,
        "public",
    );
}

#[test]
fn split_topology_cloned_identity_different_live_server() {
    let srv_orig = MockPgServer::start();
    let srv_clone = MockPgServer::start();
    // Give both servers identical system_identifier, database_oid, database,
    // schema, and user — modeling a pg_basebackup / promoted replica clone.
    {
        let orig = srv_orig.db.lock().unwrap();
        let mut clone = srv_clone.db.lock().unwrap();
        clone.system_identifier = orig.system_identifier.clone();
        clone.database_oid = orig.database_oid;
    }
    let cfg_orig = short_cfg(&srv_orig.url());
    let cfg_clone = short_cfg(&srv_clone.url());

    // First prove High 6: with the clone at seq 2 and the original at seq 1,
    // an append expecting seq 1 inside original's fence MUST hit the clone and
    // refuse HeadMoved rather than writing to the original.
    let orig_store = PgEventLog::connect(&cfg_orig).unwrap();
    let clone_store = PgEventLog::connect(&cfg_clone).unwrap();
    let mf = sample_manifest("clone-head");
    let e1 = sealed_env(
        "run-clone-head",
        1,
        brokkr_core::canonical::ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "clone-head", "manifest": mf}),
        "2026-12-10T00:00:00Z",
    );
    let e2 = sealed_env(
        "run-clone-head",
        2,
        &e1.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "clone-seq-2"}),
        "2026-12-10T00:00:01Z",
    );
    orig_store
        .create_run_with_events("run-clone-head", &mf, std::slice::from_ref(&e1))
        .unwrap();
    clone_store
        .create_run_with_events("run-clone-head", &mf, &[e1.clone(), e2.clone()])
        .unwrap();

    let cloned_journal = PgStore::connect_split(&cfg_clone, &cfg_clone, &cfg_orig)
        .unwrap()
        .into_dyn_journal();
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let stale = sealed_env(
        "run-clone-head",
        2,
        &e1.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "stale-seq-2"}),
        "2026-12-10T00:00:02Z",
    );
    let err = cloned_journal
        .append_clear_fenced(
            "run-clone-head",
            &[("openai", "responses")],
            now,
            &mut || {
                append_stale(
                    cloned_journal.event_log(),
                    "run-clone-head",
                    &e1.event_hash,
                    &stale,
                )
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            err,
            StoreError::HeadMoved {
                expected_seq: 1,
                found_seq: 2
            }
        ),
        "cloned cluster must not route onto original's fence tx, got: {err:?}"
    );
    assert_eq!(orig_store.head("run-clone-head").unwrap().0, 1);

    assert_split_topology_holds(
        || {
            PgStore::connect_split(&cfg_clone, &cfg_clone, &cfg_orig)
                .unwrap()
                .into_dyn_journal()
        },
        &srv_orig,
        &srv_clone,
        "public",
    );
}

fn wait_event_for_route(
    provider: &str,
    route: &str,
    until: &str,
    rounds: u64,
    ts: &'static str,
) -> NewEvent<'static> {
    NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "fx-wait",
            "error": "rate limited",
            "waits": [{
                "provider": provider,
                "route": route,
                "until": until,
                "words": "limited",
                "retry_after_seconds": 30,
                "seconds": 30,
                "rounds": rounds
            }]
        }),
        causation_id: None,
        attempt_id: None,
        ts,
    }
}

fn sealed_wait_env(
    run_id: &str,
    prev_hash: &str,
    provider: &str,
    route: &str,
    until: &str,
) -> brokkr_core::envelope::EventEnvelope {
    wait_event_for_route(provider, route, until, 1, "2026-12-10T00:00:01Z").seal(
        run_id,
        2,
        format!("ev-wait-{run_id}"),
        prev_hash,
    )
}

#[test]
fn high1_case_a_mixed_roles_shared_successor_invalidates_split_predecessor() {
    let srv = MockPgServer::start();
    let (cfg_event, cfg_coord) = role_cfgs(srv.port);
    // Predecessor J1 is split (event_role + coord_role); successor J2 is a
    // shared single-role PgStore (event_role) on the same database and schema.
    assert_split_pair_holds(
        &|| split_journal(&cfg_event, &cfg_coord),
        &|| PgStore::connect(&cfg_event).unwrap().into_dyn_journal(),
        &srv,
        &srv,
        "public",
    );
}

#[test]
fn high1_case_b_cooldown_writer_as_successor_invalidates_split_predecessor() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let route_key = route_advisory_key("openai", "responses");

    // Subcase 1: uniform schema split (s2 event log, s1 coordination) where J2
    // appends a wait and applies cooldowns after J1's fence connection dies.
    let srv_schema = MockPgServer::start();
    let (cfg_s1, cfg_s2) = schema_cfgs(&srv_schema);
    let make_split_schema = || split_journal(&cfg_s2, &cfg_s1);
    let j1 = make_split_schema();
    let j2 = make_split_schema();
    start_run(&j1, "run-cb-a", "cb-a");
    start_run(&j2, "run-cb-w", "cb-w");
    let err_schema = j1
        .append_clear_fenced("run-cb-a", &[("openai", "responses")], now, &mut || {
            let conn = srv_schema.advisory_lock_holder(route_key).unwrap();
            srv_schema.kill_connection(conn);
            srv_schema.wait_for_advisory_release(route_key);
            let wait_env = j2
                .append_event(
                    "run-cb-w",
                    wait_event_for_route(
                        "openai",
                        "responses",
                        "2027-01-16T00:00:00Z",
                        1,
                        "2026-12-10T00:00:01Z",
                    ),
                )
                .unwrap();
            assert_eq!(j2.apply_cooldowns("run-cb-w", &[wait_env]).unwrap(), 1);
            j1.append_event("run-cb-a", phase_event("after-cd", "2026-12-10T00:00:02Z"))
        })
        .unwrap_err();
    assert!(is_lock_proof_lost(&err_schema), "{err_schema:?}");
    assert_eq!(make_split_schema().head("run-cb-a").unwrap().0, 1);

    assert_role_split_direct_cooldown_writer_invalidates(now, route_key);
}

fn assert_role_split_direct_cooldown_writer_invalidates(now: OffsetDateTime, route_key: i64) {
    // Subcase 2: split-role on same schema where a standalone cooldown writer
    // calls apply_cooldowns directly on an existing wait envelope (no append_event).
    let srv_role = MockPgServer::start();
    let (cfg_ev, cfg_co) = role_cfgs(srv_role.port);
    let j_role = split_journal(&cfg_ev, &cfg_co);
    let coord_writer = PgCoordinationStore::connect(&cfg_ev).unwrap();
    start_run(&j_role, "run-cb-role", "cb-role");
    let pre_wait = sealed_wait_env(
        "run-cb-pre",
        brokkr_core::canonical::ZERO_HASH,
        "openai",
        "responses",
        "2027-01-16T00:00:00Z",
    );
    let err_role = j_role
        .append_clear_fenced("run-cb-role", &[("openai", "responses")], now, &mut || {
            let conn = srv_role.advisory_lock_holder(route_key).unwrap();
            srv_role.kill_connection(conn);
            srv_role.wait_for_advisory_release(route_key);
            assert_eq!(
                coord_writer
                    .apply_cooldowns("run-cb-pre", std::slice::from_ref(&pre_wait))
                    .unwrap(),
                1
            );
            j_role.append_event(
                "run-cb-role",
                phase_event("after-direct-cd", "2026-12-10T00:00:02Z"),
            )
        })
        .unwrap_err();
    assert!(is_lock_proof_lost(&err_role), "{err_role:?}");
    assert_eq!(
        PgEventLog::connect(&cfg_ev)
            .unwrap()
            .head("run-cb-role")
            .unwrap()
            .0,
        1
    );
}

fn assert_journal_over_pg_store_bumps_once(
    store: &PgStore,
    event_srv: &MockPgServer,
    run_id: &str,
) {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let subject = route_epoch_subject("openai", "responses");
    let j = Journal::new(store, store, store).unwrap();
    let mf = sample_manifest(run_id);
    j.start_run(
        run_id,
        &mf,
        NewEvent {
            event_type: EventType::RunStarted,
            payload: json!({"feature": run_id, "manifest": mf}),
            causation_id: None,
            attempt_id: None,
            ts: "2026-12-10T00:00:00Z",
        },
    )
    .unwrap();
    j.append_clear_fenced(run_id, &[("openai", "responses")], now, &mut || {
        j.append_event(run_id, phase_event("p1", "2026-12-10T00:00:01Z"))
    })
    .unwrap();
    assert_eq!(
        event_srv
            .db
            .lock()
            .unwrap()
            .fence_epochs
            .get(&("public".to_string(), subject)),
        Some(&1),
        "one acquisition through Journal(&PgStore) must advance epoch from 0 to 1, not 2"
    );
}

#[test]
fn low1_single_fence_acquisition_bumps_epoch_once_even_via_journal_over_pg_store() {
    let srv_ev = MockPgServer::start();
    let srv_co = MockPgServer::start();
    let proxy = MultiTargetProxy::start(vec![srv_ev.port, srv_ev.port, srv_co.port]);
    let store_split = PgStore::connect(&short_cfg(&proxy.url())).unwrap();
    assert_journal_over_pg_store_bumps_once(&store_split, &srv_ev, "run-once-split");

    let srv_shared = MockPgServer::start();
    let store_shared = PgStore::connect(&short_cfg(&srv_shared.url())).unwrap();
    assert_journal_over_pg_store_bumps_once(&store_shared, &srv_shared, "run-once-shared");
}

#[test]
fn high1b_non_colocated_committed_wait_without_applied_cooldown_blocks_peer_clear_check() {
    use brokkr_store::QueueRefusal;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let after_expiry = OffsetDateTime::from_unix_timestamp(1_800_100_000).unwrap();

    // Multi-address PgStore: event_log on srv_ev, coordination on srv_co.
    let srv_ev = MockPgServer::start();
    let srv_co = MockPgServer::start();
    let proxy = MultiTargetProxy::start(vec![
        srv_ev.port,
        srv_ev.port,
        srv_co.port,
        srv_ev.port,
        srv_ev.port,
        srv_co.port,
    ]);
    let proxy_cfg = short_cfg(&proxy.url());
    let j1 = PgStore::connect(&proxy_cfg).unwrap().into_dyn_journal();
    let j2 = PgStore::connect(&proxy_cfg).unwrap().into_dyn_journal();
    start_run(&j1, "run-pending-w", "pending-w");
    start_run(&j2, "run-pending-p", "pending-p");

    // Commit wait event on srv_ev WITHOUT calling apply_cooldowns on srv_co.
    j1.append_event(
        "run-pending-w",
        wait_event_for_route(
            "openai",
            "responses",
            "2027-01-16T00:00:00Z",
            1,
            "2026-12-10T00:00:01Z",
        ),
    )
    .unwrap();
    assert!(
        j2.coordination()
            .active_cooldowns("2026-12-10T00:00:00Z")
            .unwrap()
            .is_empty(),
        "cooldown is intentionally not yet applied to coordination"
    );

    // Peer's clear-checked append on the same route MUST refuse StartHeld.
    let held_err = j2
        .append_clear_fenced(
            "run-pending-p",
            &[("openai", "responses")],
            now,
            &mut || {
                j2.append_event(
                    "run-pending-p",
                    phase_event("must-not-land", "2026-12-10T00:00:02Z"),
                )
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            &held_err,
            StoreError::Queue(QueueRefusal::StartHeld(hold))
                if hold.run_id == "run-pending-p"
                    && hold.provider == "openai"
                    && hold.route == "responses"
        ),
        "expected StartHeld for unapplied non-colocated wait, got: {held_err:?}"
    );
    assert_eq!(j2.head("run-pending-p").unwrap().0, 1);

    // Once past the wait's until timestamp, the route is clear again.
    let ok = j2
        .append_clear_fenced(
            "run-pending-p",
            &[("openai", "responses")],
            after_expiry,
            &mut || {
                j2.append_event(
                    "run-pending-p",
                    phase_event("after-expiry", "2027-01-17T00:00:00Z"),
                )
            },
        )
        .unwrap();
    assert_eq!(ok.seq, 2);
}

fn two_route_wait_fixture(run_id: &str, prev_hash: &str) -> brokkr_core::envelope::EventEnvelope {
    sealed_env(
        run_id,
        2,
        prev_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-xy",
            "error": "rate limited",
            "waits": [
                {
                    "site": "site-x",
                    "provider": "openai",
                    "route": "responses",
                    "until": "2027-01-16T00:00:00Z",
                    "words": "limited",
                    "retry_after_seconds": 30,
                    "seconds": 30,
                    "rounds": 1
                },
                {
                    "site": "site-y",
                    "provider": "anthropic",
                    "route": "messages",
                    "until": "2027-01-16T00:00:00Z",
                    "words": "limited",
                    "retry_after_seconds": 30,
                    "seconds": 30,
                    "rounds": 1
                }
            ]
        }),
        "2026-12-10T00:00:01Z",
    )
}

fn append_xy_env(
    store: &PgStore,
    e1: &brokkr_core::envelope::EventEnvelope,
    wait: &brokkr_core::envelope::EventEnvelope,
) -> Result<brokkr_core::envelope::EventEnvelope, StoreError> {
    store
        .append_envelopes(
            "run-xy",
            (e1.seq, &e1.event_hash),
            std::slice::from_ref(wait),
        )
        .map(|()| wait.clone())
}

#[test]
fn high2_nested_split_fences_check_every_covered_route_and_refuse_uncovered() {
    use brokkr_store::TopologyRefusal;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let (cfg_s1, cfg_s2) = schema_cfgs(&srv);
    let split = PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_s1).unwrap();
    let split_inner = PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_s1).unwrap();
    let mf = sample_manifest("nested-xy");
    let e1 = sealed_env(
        "run-xy",
        1,
        brokkr_core::canonical::ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "nested-xy", "manifest": mf}),
        "2026-12-10T00:00:00Z",
    );
    split
        .create_run_with_events("run-xy", &mf, std::slice::from_ref(&e1))
        .unwrap();
    let wait_xy = two_route_wait_fixture("run-xy", &e1.event_hash);
    let wait_y = sealed_wait_env(
        "run-xy",
        &e1.event_hash,
        "anthropic",
        "messages",
        "2027-01-16T00:00:00Z",
    );

    // Nested split fences on one thread (X outer + Y inner) refuse with NestedRouteFence.
    let nested_err = split
        .append_clear_fenced(
            "run-xy",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                split_inner.append_clear_fenced(
                    "run-xy",
                    &[("anthropic", "messages")],
                    now,
                    &mut |_, _| Ok(Vec::new()),
                    &mut || append_xy_env(&split, &e1, &wait_xy),
                )
            },
        )
        .unwrap_err();
    assert!(matches!(
        nested_err,
        StoreError::UnsupportedTopology(TopologyRefusal::NestedRouteFence)
    ));
    assert_eq!(split.head("run-xy").unwrap().0, 1);

    // An uncovered route (both partial overlap X+Y and completely disjoint Y)
    // refuses with LockProofLost on BOTH split AND shared single fences (Fix 5).
    let shared = PgStore::connect(&cfg_s2).unwrap();
    for store in [&split, &shared] {
        for candidate in [&wait_xy, &wait_y] {
            let uncov_err = store
                .append_clear_fenced(
                    "run-xy",
                    &[("openai", "responses")],
                    now,
                    &mut |_, _| Ok(Vec::new()),
                    &mut || append_xy_env(store, &e1, candidate),
                )
                .unwrap_err();
            assert!(is_lock_proof_lost(&uncov_err), "{uncov_err:?}");
        }
    }
    assert_eq!(split.head("run-xy").unwrap().0, 1);

    // A single fence covering BOTH X and Y admits the batch touching both routes.
    let ok = split
        .append_clear_fenced(
            "run-xy",
            &[("openai", "responses"), ("anthropic", "messages")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || append_xy_env(&split, &e1, &wait_xy),
        )
        .unwrap();
    assert_eq!(ok.seq, 2);
    assert_eq!(split.head("run-xy").unwrap().0, 2);
}

#[test]
fn high3_split_append_validates_derived_cooldown_rows_before_commit() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let (cfg_ev, cfg_co) = role_cfgs(srv.port);
    let j = split_journal(&cfg_ev, &cfg_co);
    start_run(&j, "run-h3-split", "h3-split");
    let overflow_rounds = (i64::MAX as u64) + 1;
    assert_eq!(overflow_rounds, 9_223_372_036_854_775_808);
    let err = j
        .append_clear_fenced("run-h3-split", &[("openai", "responses")], now, &mut || {
            j.append_event(
                "run-h3-split",
                wait_event_for_route(
                    "openai",
                    "responses",
                    "2027-01-16T00:00:00Z",
                    overflow_rounds,
                    "2026-12-10T00:00:01Z",
                ),
            )
        })
        .unwrap_err();
    assert!(
        matches!(
            err,
            StoreError::CooldownFieldOutOfRange {
                field: "rounds",
                value
            } if value == overflow_rounds
        ),
        "split append must reject rounds overflow before commit, got: {err:?}"
    );
    assert_eq!(j.head("run-h3-split").unwrap().0, 1);
}

#[test]
fn high4_caught_fenced_append_rolled_back_for_divergent_projection_still_refuses_commit() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let cfg = short_cfg(&srv.url());
    let j = PgStore::connect(&cfg).unwrap().into_dyn_journal();
    start_run(&j, "run-h4-catch", "h4-catch");
    srv.db
        .lock()
        .unwrap()
        .proj_runs
        .get_mut("run-h4-catch")
        .unwrap()
        .4 = "corrupt-hash".into();
    let seed = j.load_verified("run-h4-catch").unwrap()[0].clone();
    let mut caught: Option<StoreError> = None;
    let commit_err = j
        .append_clear_fenced("run-h4-catch", &[("openai", "responses")], now, &mut || {
            caught = j
                .append_event(
                    "run-h4-catch",
                    phase_event("swallowed", "2026-12-10T00:00:01Z"),
                )
                .err();
            Ok(seed.clone())
        })
        .unwrap_err();
    assert!(
        matches!(
            &caught,
            Some(StoreError::FencedAppendRolledBack { run_id, source })
                if run_id == "run-h4-catch"
                    && matches!(source.as_ref(), StoreError::DivergentEventLog { .. })
        ),
        "expected FencedAppendRolledBack(DivergentEventLog), got: {caught:?}"
    );
    assert!(
        matches!(
            &commit_err,
            StoreError::Io(io)
                if io.get_ref()
                    .and_then(|s| s.downcast_ref::<crate::PgError>())
                    .is_some_and(|e| matches!(e, crate::PgError::TransactionAborted))
        ),
        "poisoned fence COMMIT must refuse with TransactionAborted, got: {commit_err:?}"
    );
    let observer = PgStore::connect(&cfg).unwrap();
    assert_eq!(observer.head("run-h4-catch").unwrap(), (1, seed.event_hash));
    assert_eq!(observer.pending_cooldown_runs().unwrap(), Vec::new());
    let db = srv.db.lock().unwrap();
    let projection = &db.proj_runs["run-h4-catch"];
    assert_eq!((projection.3, projection.4.as_str()), (1, "corrupt-hash"));
    assert_eq!(db.proj_events.len(), 1);
}

#[test]
fn medium2_first_standalone_peer_proof_never_inverts_event_mutex_and_route_lock() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let cfg = short_cfg(&srv.url());
    let store = Arc::new(PgStore::connect(&cfg).unwrap());
    let mf = sample_manifest("standalone-order");
    let e1_f = sealed_env(
        "run-m2-f",
        1,
        brokkr_core::canonical::ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "m2-f", "manifest": mf}),
        "2026-12-10T00:00:00Z",
    );
    let e1_u = sealed_env(
        "run-m2-u",
        1,
        brokkr_core::canonical::ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "m2-u", "manifest": mf}),
        "2026-12-10T00:00:00Z",
    );
    store
        .create_run_with_events("run-m2-f", &mf, std::slice::from_ref(&e1_f))
        .unwrap();
    store
        .create_run_with_events("run-m2-u", &mf, std::slice::from_ref(&e1_u))
        .unwrap();
    let wait_u = sealed_wait_env(
        "run-m2-u",
        &e1_u.event_hash,
        "openai",
        "responses",
        "2027-01-16T00:00:00Z",
    );
    let phase_f = sealed_env(
        "run-m2-f",
        2,
        &e1_f.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "after-first-proof"}),
        "2026-12-10T00:00:01Z",
    );
    let key = route_advisory_key("openai", "responses");
    let fence_took_route = Arc::new(Barrier::new(2));
    let start_wait_bg = Arc::clone(&fence_took_route);
    let store_bg = Arc::clone(&store);
    let wait_u_bg = wait_u.clone();
    let e1_u_hash = e1_u.event_hash.clone();
    let unfenced = thread::spawn(move || {
        start_wait_bg.wait();
        store_bg
            .append_envelopes(
                "run-m2-u",
                (1, &e1_u_hash),
                std::slice::from_ref(&wait_u_bg),
            )
            .unwrap();
    });

    let ok = store
        .append_clear_fenced(
            "run-m2-f",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                fence_took_route.wait();
                srv.wait_for_advisory_waiter(key);
                store
                    .append_envelopes(
                        "run-m2-f",
                        (1, &e1_f.event_hash),
                        std::slice::from_ref(&phase_f),
                    )
                    .map(|()| phase_f.clone())
            },
        )
        .unwrap();
    unfenced.join().unwrap();
    assert_eq!(ok.seq, 2);
    assert_eq!(store.head("run-m2-f").unwrap().0, 2);
    assert_eq!(store.head("run-m2-u").unwrap().0, 2);
}

fn separate_event_store() -> (MockPgServer, MockPgServer, PgStore) {
    let events = MockPgServer::start();
    let coord = MockPgServer::start();
    let cfg = coord.config();
    let store = PgStore::connect_split(&events.config(), &cfg, &cfg).unwrap();
    (events, coord, store)
}

#[test]
fn checked_fence_split_session_projects_before_and_after_append() {
    without_relocking(|| {
        let (_events, _coord, store) = separate_event_store();
        let run = "run-1";
        let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
        let second = phase_after(&first);
        let result = session_fence(&store, run, |log, proj| {
            proj.apply_envelopes(run, None, std::slice::from_ref(&first))?;
            log.append_envelopes(run, (1, &first.event_hash), std::slice::from_ref(&second))?;
            proj.apply_envelopes(run, None, std::slice::from_ref(&second))?;
            Ok(second.clone())
        });
        assert_eq!(result.unwrap().event_hash, second.event_hash);
        assert_eq!(store.list_projected_headers().unwrap()[0].1.head_seq, 2);

        let third = phase_after(&second);
        let fourth = phase_after(&third);
        let err = session_fence(&store, run, |log, proj| {
            log.append_envelopes(run, (2, &second.event_hash), std::slice::from_ref(&third))?;
            proj.apply_envelopes(run, None, std::slice::from_ref(&fourth))?;
            Ok(third.clone())
        })
        .unwrap_err();
        assert!(
            matches!(&err, StoreError::FencedAppendLanded { envelope, source }
            if envelope.event_hash == third.event_hash && matches!(**source,
                StoreError::Chain(ChainError::SeqGap { seq: 4, expected: 3 }))),
            "{err:?}"
        );
        assert_eq!(store.head(run).unwrap(), (3, third.event_hash));
        assert_eq!(store.list_projected_headers().unwrap()[0].1.head_seq, 2);
    });
}

pub(super) fn separate_projection_store() -> (MockPgServer, MockPgServer, PgStore) {
    let events = MockPgServer::start();
    let projections = MockPgServer::start();
    let cfg = events.config();
    let store = PgStore::connect_split(&cfg, &projections.config(), &cfg).unwrap();
    (events, projections, store)
}

#[test]
fn checked_fence_does_not_bypass_another_sessions_lost_lock() {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let (first, _) = seed_fenced_wait_pair(&store, "run-b", "p", "r");
    let second = phase_after(&first);
    let lock = session_lock(&store, "run-b");
    let log = lock.session_ports().unwrap().event_log.as_deref().unwrap();
    server.close_advisory_lock_session_for("run", "run-b");
    let result = checked_fence(&store, "run-a", || {
        append_stale(log, "run-b", &first.event_hash, &second)
    });
    assert!(matches!(result, Err(StoreError::LockLost)), "{result:?}");
    assert_eq!(store.head("run-b").unwrap(), (1, first.event_hash));
}

fn seed_projected(store: &PgStore, run: &str) -> brokkr_core::envelope::EventEnvelope {
    let (first, _) = seed_fenced_wait_pair(store, run, "p", "r");
    store
        .apply_envelopes(run, None, std::slice::from_ref(&first))
        .unwrap();
    first
}

fn assert_session_refusal<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    assert!(
        matches!(
            result,
            Err(StoreError::UnsupportedTopology(
                TopologyRefusal::MixedStoreHandles
            ))
        ),
        "{result:?}"
    );
}

fn refuse_other_run(store: &PgStore) {
    let first = seed_projected(store, "run-b");
    let lock = session_lock(store, "run-a");
    let ports = lock.session_ports().unwrap();
    let log = ports.event_log.as_deref().unwrap();
    let projection: &dyn ProjectionStore = match ports.projections.as_deref() {
        Some(projection) => projection,
        None => store,
    };
    let journal = Journal::new(log, projection, ports.coordination.as_deref().unwrap()).unwrap();
    let result = journal.append_clear_fenced(
        "run-a",
        &[("p", "r")],
        OffsetDateTime::UNIX_EPOCH,
        &mut || {
            let appended =
                journal.append_event("run-b", phase_event("build", "2026-12-10T00:00:02Z"));
            let second = phase_after(&first);
            assert_session_refusal(append_stale(log, "run-b", &first.event_hash, &second));
            if let Some(session) = ports.projections.as_deref() {
                assert_session_refusal(session.apply_envelopes("run-b", None, &[second]));
            }
            appended
        },
    );
    assert_session_refusal(result);
    assert_eq!(store.head("run-b").unwrap(), (1, first.event_hash.clone()));
    let headers = store.list_projected_headers().unwrap();
    assert_eq!(headers[0].0, "run-b");
    assert_eq!(headers[0].1.head_seq, 1);
    assert_eq!(headers[0].1.head_hash, first.event_hash);
}

#[test]
fn checked_fence_refuses_other_run_on_its_session() {
    without_relocking(|| {
        let server = MockPgServer::start();
        refuse_other_run(&PgStore::connect(&server.config()).unwrap());
    });
}

#[test]
fn checked_fence_refuses_other_run_before_separate_projection() {
    without_relocking(|| {
        let (_events, _projections, store) = separate_projection_store();
        refuse_other_run(&store);
    });
}

#[test]
fn checked_fence_split_journal_keeps_and_lists_on_the_locked_session() {
    without_relocking(|| {
        let (_events, coord, store) = separate_event_store();
        let run = "run-1";
        let first = seed_projected(&store, run);
        // The mock assumes all tables exist unless told the log is elsewhere.
        coord
            .db
            .lock()
            .unwrap()
            .omit_tables
            .insert("brokkr_events".into());
        let lock = session_lock(&store, run);
        let ports = lock.session_ports().unwrap();
        let proj = ports.projections.as_deref().unwrap();
        let journal = Journal::new(&store, proj, ports.coordination.as_deref().unwrap()).unwrap();
        let second = journal
            .append_clear_fenced(run, &[("p", "r")], OffsetDateTime::UNIX_EPOCH, &mut || {
                let mut check = |id: &str| {
                    assert_eq!(id, run);
                    assert_eq!(
                        proj.list_runs()?,
                        [(
                            run.into(),
                            "pg-same-route".into(),
                            first.recorded_at.clone()
                        )]
                    );
                    Ok(())
                };
                let checked = brokkr_store::ports::RebuildCheck::Callback(&mut check);
                assert_eq!(proj.rebuild_from_checked(&store, checked)?, 1);
                let event =
                    journal.append_event(run, phase_event("build", "2026-12-10T00:00:02Z"))?;
                assert!(proj.kept_runs(&KeptAsk::Rows)?.is_none());
                Ok(event)
            })
            .unwrap();
        assert_eq!(store.head(run).unwrap(), (2, second.event_hash.clone()));
        assert_eq!(store.list_projected_headers().unwrap()[0].1.head_seq, 2);
        let db = coord.db.lock().unwrap();
        let kept = &db.kept_runs[run];
        assert_eq!((kept.1, &kept.2), (2, &second.event_hash));
    });
}

#[test]
fn checked_fence_projects_committed_rows_without_a_new_tip() {
    for empty_append in [false, true] {
        let (_events, _projections, store) = separate_projection_store();
        let run = "run-1";
        let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
        checked_fence(&store, run, || {
            if empty_append {
                store.append_envelopes(run, (1, &first.event_hash), &[])?;
            }
            store.apply_envelopes(run, None, std::slice::from_ref(&first))?;
            assert!(store.list_runs()?.is_empty());
            Ok(first.clone())
        })
        .unwrap();
        assert_eq!(
            store.list_runs().unwrap(),
            vec![(run.into(), "pg-same-route".into(), first.recorded_at)]
        );
    }
}

#[test]
fn checked_fence_reports_deferred_gap_without_a_new_tip() {
    let (_events, _projections, store) = separate_projection_store();
    let run = "run-1";
    let (first, _) = seed_fenced_wait_pair(&store, run, "p", "r");
    let second = phase_after(&first);
    let err = checked_fence(&store, run, || {
        store.apply_envelopes(run, None, std::slice::from_ref(&second))?;
        Ok(second.clone())
    })
    .unwrap_err();
    assert!(
        matches!(&err, StoreError::ProjectionLag { run_id, committed_head: None, source }
        if run_id == run && matches!(**source, StoreError::Chain(ChainError::SeqGap { seq: 2, expected: 1 }))),
        "{err:?}"
    );
    assert!(store.list_runs().unwrap().is_empty());
}

fn assert_separate_projection_deferred_until_commit(
    make_journal: impl Fn() -> DynJournal,
    coord_srv: &MockPgServer,
    proj_srv: &MockPgServer,
    verify_cfg: &PgConfig,
    run_id: &str,
) {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let key = route_advisory_key("openai", "responses");
    let j = make_journal();
    start_run(&j, run_id, run_id);
    let err = j
        .append_clear_fenced(run_id, &[("openai", "responses")], now, &mut || {
            let env = j.append_event(run_id, phase_event("phantom", "2026-12-10T00:00:01Z"))?;
            let conn = coord_srv.advisory_lock_holder(key).unwrap();
            coord_srv.kill_connection(conn);
            coord_srv.wait_for_advisory_release(key);
            Ok(env)
        })
        .unwrap_err();
    assert!(matches!(err, StoreError::CommitIndeterminate(_)), "{err:?}");
    assert_eq!(
        PgEventLog::connect(verify_cfg)
            .unwrap()
            .head(run_id)
            .unwrap()
            .0,
        1
    );
    assert_eq!(
        proj_srv.db.lock().unwrap().proj_runs.get(run_id).unwrap().3,
        1,
        "separate projection must stay at seq 1 when shared fence rolls back"
    );
    let j_ok = make_journal();
    let ok = j_ok
        .append_clear_fenced(run_id, &[("openai", "responses")], now, &mut || {
            j_ok.append_event(run_id, phase_event("committed", "2026-12-10T00:00:02Z"))
        })
        .unwrap();
    assert_eq!(ok.seq, 2);
    assert_eq!(
        proj_srv.db.lock().unwrap().proj_runs.get(run_id).unwrap().3,
        2
    );
}

#[test]
fn medium4_separate_projection_on_other_server_or_role_never_publishes_uncommitted_event() {
    use brokkr_store::ports::ProjectionStore;

    // Case 1: Different server — event + coord on srv_a (shared), projection on srv_b.
    let srv_a = MockPgServer::start();
    let srv_b = MockPgServer::start();
    let cfg_a = short_cfg(&srv_a.url());
    let cfg_b = short_cfg(&srv_b.url());
    assert_separate_projection_deferred_until_commit(
        || {
            PgStore::connect_split(&cfg_a, &cfg_b, &cfg_a)
                .unwrap()
                .into_dyn_journal()
        },
        &srv_a,
        &srv_b,
        &cfg_a,
        "run-m4-srv",
    );

    // Case 2: Different role — event + coord on role1 (shared), projection on role2.
    let srv_r = MockPgServer::start();
    let cfg_r1 = short_cfg(&format!(
        "postgres://role1:pw@127.0.0.1:{}/brokkr",
        srv_r.port
    ));
    let cfg_r2 = short_cfg(&format!(
        "postgres://role2:pw@127.0.0.1:{}/brokkr",
        srv_r.port
    ));
    assert_separate_projection_deferred_until_commit(
        || {
            PgStore::connect_split(&cfg_r1, &cfg_r2, &cfg_r1)
                .unwrap()
                .into_dyn_journal()
        },
        &srv_r,
        &srv_r,
        &cfg_r1,
        "run-m4-role",
    );
    assert_eq!(
        PgProjectionStore::connect(&cfg_r2)
            .unwrap()
            .list_runs()
            .unwrap()
            .len(),
        1
    );

    // Post-commit failure of a deferred separate projection surfaces ProjectionLag
    // while the shared event log transaction remains durably committed.
    srv_b
        .db
        .lock()
        .unwrap()
        .proj_runs
        .get_mut("run-m4-srv")
        .unwrap()
        .4 = "corrupt-deferred".into();
    let j_lag: DynJournal = PgStore::connect_split(&cfg_a, &cfg_b, &cfg_a)
        .unwrap()
        .into_dyn_journal();
    let mut committed = None;
    let lag_err = j_lag
        .append_clear_fenced(
            "run-m4-srv",
            &[("openai", "responses")],
            OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap(),
            &mut || {
                let event = j_lag.append_event(
                    "run-m4-srv",
                    phase_event("lag-after-commit", "2026-12-10T00:00:03Z"),
                )?;
                assert_eq!(committed.replace(event.event_hash.clone()), None);
                Ok(event)
            },
        )
        .unwrap_err();
    assert!(
        matches!(&lag_err, StoreError::ProjectionLag { run_id, committed_head: Some(head), .. }
            if run_id == "run-m4-srv" && head.0 == 3 && Some(&head.1) == committed.as_ref()),
        "expected ProjectionLag on deferred projection failure, got: {lag_err:?}"
    );
    let observer = PgEventLog::connect(&cfg_a).unwrap();
    assert_eq!(
        observer.head("run-m4-srv").unwrap(),
        (3, committed.unwrap())
    );
    assert_eq!(
        j_lag.coordination().pending_cooldown_runs().unwrap(),
        Vec::new()
    );
    let db = srv_b.db.lock().unwrap();
    let projection = &db.proj_runs["run-m4-srv"];
    assert_eq!(
        (projection.3, projection.4.as_str()),
        (2, "corrupt-deferred")
    );
    assert_eq!(db.proj_events.len(), 2);
}

#[test]
fn medium5_least_privilege_role_connects_without_ddl_and_runs_live_shared_fence() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let _admin = PgStore::connect(&short_cfg(&srv.url())).unwrap();
    srv.db
        .lock()
        .unwrap()
        .denied_ddl_roles
        .insert("app_role".into());
    let cfg_app = short_cfg(&format!(
        "postgres://app_role:pw@127.0.0.1:{}/brokkr",
        srv.port
    ));
    let j = PgStore::connect(&cfg_app).unwrap().into_dyn_journal();
    start_run(&j, "run-lp", "lp");
    let ok = j
        .append_clear_fenced("run-lp", &[("openai", "responses")], now, &mut || {
            assert!(
                j.event_log().in_shared_fence_tx("run-lp"),
                "least-privilege single-role PgStore must prove and use shared fence tx"
            );
            j.append_event("run-lp", phase_event("lp-shared", "2026-12-10T00:00:01Z"))
        })
        .unwrap();
    assert_eq!(ok.seq, 2);
    assert_eq!(j.head("run-lp").unwrap().0, 2);

    // Without admin initialization first, the least-privilege role still fails with 42501.
    let srv_empty = MockPgServer::start();
    {
        let mut db = srv_empty.db.lock().unwrap();
        db.denied_ddl_roles.insert("app_role".into());
        db.omit_tables.insert("brokkr_schema_meta".into());
    }
    let cfg_empty = short_cfg(&format!(
        "postgres://app_role:pw@127.0.0.1:{}/brokkr",
        srv_empty.port
    ));
    let err = PgStore::connect(&cfg_empty).err().unwrap();
    assert_eq!(err.sqlstate(), Some("42501"), "unexpected error: {err:?}");
}

#[test]
fn direct_standalone_shared_port_bumps_epoch_and_checks_pending_non_colocated_waits() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let route_key = route_advisory_key("openai", "responses");
    let srv = MockPgServer::start();
    let (cfg_ev, cfg_co) = role_cfgs(srv.port);

    // 1. Split predecessor J1 holds epoch 1; its coord dies; direct standalone
    // shared PgCoordinationStore + PgEventLog (NO manual prepare_route_fence)
    // bumps epoch to 2 so J1's stale append refuses with LockProofLost.
    let j1 = split_journal(&cfg_ev, &cfg_co);
    start_run(&j1, "run-ds-stale", "ds-stale");
    start_run(&j1, "run-ds-succ", "ds-succ");
    let succ_seed = j1.load_verified("run-ds-succ").unwrap()[0].clone();
    let succ_phase = phase_event("succ-direct", "2026-12-10T00:00:01Z").seal(
        "run-ds-succ",
        2,
        "ev-ds-succ-2".into(),
        &succ_seed.event_hash,
    );
    // 1a. Standalone same-schema PgCoordinationStore successor refuses MixedStoreHandles.
    let raw_coord = PgCoordinationStore::connect(&cfg_ev).unwrap();
    let raw_log = PgEventLog::connect(&cfg_ev).unwrap();
    let standalone_err = raw_coord
        .append_clear_fenced(
            "run-ds-succ",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || unreachable!("standalone coordination must refuse"),
        )
        .unwrap_err();
    assert!(matches!(
        standalone_err,
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::MixedStoreHandles)
    ));

    // 1b. Fix 2: Real shared PgStore successor bumps brokkr_fence_epochs AT ACQUISITION
    // BEFORE its callback appends; resuming the dead split predecessor BEFORE the
    // successor appends MUST refuse with LockProofLost.
    let succ_entered = Arc::new(Barrier::new(2));
    let pred_done = Arc::new(Barrier::new(2));
    let cfg_ev_bg = cfg_ev.clone();
    let succ_seed_bg = succ_seed.clone();
    let succ_phase_bg = succ_phase.clone();
    let succ_entered_bg = Arc::clone(&succ_entered);
    let pred_done_bg = Arc::clone(&pred_done);
    let mut succ_thread: Option<thread::JoinHandle<()>> = None;
    let stale_err = j1
        .append_clear_fenced("run-ds-stale", &[("openai", "responses")], now, &mut || {
            let conn = srv.advisory_lock_holder(route_key).unwrap();
            srv.kill_connection(conn);
            srv.wait_for_advisory_release(route_key);
            let cfg_t = cfg_ev_bg.clone();
            let seed_t = succ_seed_bg.clone();
            let phase_t = succ_phase_bg.clone();
            let b_enter = Arc::clone(&succ_entered_bg);
            let b_done = Arc::clone(&pred_done_bg);
            succ_thread = Some(thread::spawn(move || {
                let succ_store = PgStore::connect(&cfg_t).unwrap();
                succ_store
                    .append_clear_fenced(
                        "run-ds-succ",
                        &[("openai", "responses")],
                        now,
                        &mut |_, _| Ok(Vec::new()),
                        &mut || {
                            // Signal predecessor BEFORE successor appends!
                            b_enter.wait();
                            b_done.wait();
                            succ_store
                                .append_envelopes(
                                    "run-ds-succ",
                                    (seed_t.seq, &seed_t.event_hash),
                                    std::slice::from_ref(&phase_t),
                                )
                                .map(|()| phase_t.clone())
                        },
                    )
                    .unwrap();
            }));
            succ_entered.wait();
            let res = j1.append_event("run-ds-stale", phase_event("stale", "2026-12-10T00:00:02Z"));
            pred_done.wait();
            res
        })
        .unwrap_err();
    succ_thread.unwrap().join().unwrap();
    assert!(is_lock_proof_lost(&stale_err), "{stale_err:?}");
    assert_eq!(raw_log.head("run-ds-stale").unwrap().0, 1);
    assert_eq!(raw_log.head("run-ds-succ").unwrap().0, 2);

    let shared_store = PgStore::connect(&cfg_ev).unwrap();
    assert_direct_standalone_shared_checks_pending_waits(&shared_store, &raw_log, &j1, now);
}

fn assert_direct_standalone_shared_checks_pending_waits(
    shared_store: &PgStore,
    raw_log: &PgEventLog,
    j1: &DynJournal,
    now: OffsetDateTime,
) {
    use brokkr_store::QueueRefusal;

    // 2. Non-colocated wait (plus expired and multi-wait on the same route)
    // committed via PgEventLog without apply_cooldowns blocks a direct
    // standalone shared PgCoordinationStore + PgEventLog clear check.
    let multi_wait = sealed_env(
        "run-ds-stale",
        2,
        &j1.head("run-ds-stale").unwrap().1,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-mw",
            "error": "rate limited",
            "waits": [
                {
                    "site": "s-exp",
                    "provider": "gemini",
                    "route": "generate",
                    "until": "2020-01-01T00:00:00Z",
                    "words": "old",
                    "retry_after_seconds": 10,
                    "seconds": 10,
                    "rounds": 1
                },
                {
                    "site": "s-early",
                    "provider": "anthropic",
                    "route": "messages",
                    "until": "2027-01-10T00:00:00Z",
                    "words": "limited",
                    "retry_after_seconds": 20,
                    "seconds": 20,
                    "rounds": 1
                },
                {
                    "site": "s-late",
                    "provider": "anthropic",
                    "route": "messages",
                    "until": "2027-01-20T00:00:00Z",
                    "words": "limited",
                    "retry_after_seconds": 30,
                    "seconds": 30,
                    "rounds": 2
                },
                {
                    "site": "s-mid",
                    "provider": "anthropic",
                    "route": "messages",
                    "until": "2027-01-15T00:00:00Z",
                    "words": "limited",
                    "retry_after_seconds": 25,
                    "seconds": 25,
                    "rounds": 3
                }
            ]
        }),
        "2026-12-10T00:00:03Z",
    );
    let head_now = raw_log.head("run-ds-stale").unwrap();
    raw_log
        .append_envelopes(
            "run-ds-stale",
            (head_now.0, &head_now.1),
            std::slice::from_ref(&multi_wait),
        )
        .unwrap();
    let held_err = shared_store
        .append_clear_fenced(
            "run-ds-succ",
            &[("anthropic", "messages")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || unreachable!("pending non-colocated wait must refuse before callback"),
        )
        .unwrap_err();
    assert!(
        matches!(
            &held_err,
            StoreError::Queue(QueueRefusal::StartHeld(hold))
                if hold.provider == "anthropic" && hold.route == "messages"
        ),
        "direct standalone shared port must refuse StartHeld on unapplied wait, got: {held_err:?}"
    );
    assert_eq!(raw_log.head("run-ds-succ").unwrap().0, 2);
}

#[test]
fn r16_cooldown_writer_bumps_event_log_epoch_before_coord_commit_with_prerecorded_wait() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let route_key = route_advisory_key("openai", "responses");
    let srv = Arc::new(MockPgServer::start());
    let (cfg_s1, cfg_s2) = schema_cfgs(&srv);
    let j_pred = split_journal(&cfg_s2, &cfg_s1);
    start_run(&j_pred, "run-r16-cd", "r16-cd");

    // Commit a valid wait whose window has already expired by `now` (2026-12-10T00:00:00Z)
    // to the durable chain BEFORE predecessor preparation, so the wait is on the log
    // while predecessor preparation still sees the route clear and enters its callback.
    let pre_wait = j_pred
        .append_event(
            "run-r16-cd",
            wait_event_for_route(
                "openai",
                "responses",
                "2026-12-09T23:59:30Z",
                1,
                "2026-12-09T23:59:00Z",
            ),
        )
        .unwrap();
    assert_eq!(pre_wait.seq, 2);

    // Pause cooldown writer INSIDE its coordination transaction (after inserting
    // cooldown row, BEFORE coordination COMMIT) and resume predecessor right then.
    let writer_before_commit = Arc::new(Barrier::new(2));
    let pred_checked = Arc::new(Barrier::new(2));
    let b_before = Arc::clone(&writer_before_commit);
    let b_after = Arc::clone(&pred_checked);
    srv.db.lock().unwrap().on_query_unlocked = Some((
        "INSERT INTO brokkr_provider_cooldowns (run_id, event_seq, site, provider, route, until_at, reason, retry_after_seconds, rounds, recorded_at, held, max_seconds) VALUES ($1, $2::bigint, $3, $4, $5, $6::bigint, $7, $8::bigint, $9::bigint, $10::bigint, $11::bigint, $12::bigint) ON CONFLICT (run_id, event_seq, site, rounds) DO NOTHING".into(),
        Arc::new(move || {
            b_before.wait();
            b_after.wait();
        }),
    ));

    let cfg_s1_bg = cfg_s1.clone();
    let cfg_s2_bg = cfg_s2.clone();
    let pre_wait_bg = pre_wait.clone();
    let mut writer_handle: Option<thread::JoinHandle<u64>> = None;
    let pred_err = j_pred
        .append_clear_fenced("run-r16-cd", &[("openai", "responses")], now, &mut || {
            let conn = srv.advisory_lock_holder(route_key).unwrap();
            srv.kill_connection(conn);
            srv.wait_for_advisory_release(route_key);
            let c1 = cfg_s1_bg.clone();
            let c2 = cfg_s2_bg.clone();
            let w = pre_wait_bg.clone();
            // Direct CoordinationStore::apply_cooldowns on a split PgStore (also covers adversarial Low).
            writer_handle = Some(thread::spawn(move || {
                let writer_store = PgStore::connect_split(&c2, &c2, &c1).unwrap();
                writer_store
                    .apply_cooldowns("run-r16-cd", std::slice::from_ref(&w))
                    .unwrap()
            }));
            // Wait until writer is inside its coordination tx, BEFORE COMMIT!
            writer_before_commit.wait();
            let res = j_pred.append_event(
                "run-r16-cd",
                phase_event("stale-before-coord-commit", "2026-12-10T00:00:02Z"),
            );
            pred_checked.wait();
            res
        })
        .unwrap_err();
    assert_eq!(writer_handle.unwrap().join().unwrap(), 1);
    assert!(
        is_lock_proof_lost(&pred_err),
        "predecessor token must already be dead before coordination COMMIT, got: {pred_err:?}"
    );
    assert_eq!(j_pred.head("run-r16-cd").unwrap().0, 2);

    // Same-schema single PgStore apply_cooldowns bumps brokkr_fence_epochs exactly once (Low 1).
    let srv_same = MockPgServer::start();
    let same_j = PgStore::connect(&short_cfg(&srv_same.url()))
        .unwrap()
        .into_dyn_journal();
    start_run(&same_j, "run-r16-once", "r16-once");
    let h = same_j.head("run-r16-once").unwrap();
    let w_once = sealed_wait_env(
        "run-r16-once",
        &h.1,
        "openai",
        "responses",
        "2027-01-16T00:00:00Z",
    );
    assert_eq!(
        same_j
            .apply_cooldowns("run-r16-once", std::slice::from_ref(&w_once))
            .unwrap(),
        1
    );
    let subj = crate::fence_epochs::route_epoch_subject("openai", "responses");
    assert_eq!(
        srv_same
            .db
            .lock()
            .unwrap()
            .fence_epochs
            .get(&("public".into(), subj))
            .copied(),
        Some(1),
        "colocated Journal::apply_cooldowns must bump fence epoch once, not twice"
    );
}

#[test]
fn r16_shared_append_checks_pending_wait_inside_event_tx() {
    use brokkr_store::QueueRefusal;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv_a = MockPgServer::start();
    let cfg_a = short_cfg(&srv_a.url());

    // Fix 3: Pause a shared PgStore fence after preparation; commit a future wait
    // via a standalone PgEventLog on the same schema (no cooldown applied); resume
    // the shared append -> MUST refuse StartHeld inside the event transaction.
    let shared_j = PgStore::connect(&cfg_a).unwrap().into_dyn_journal();
    start_run(&shared_j, "run-r16-p3", "r16-p3");
    start_run(&shared_j, "run-r16-w3", "r16-w3");
    let standalone_log = PgEventLog::connect(&cfg_a).unwrap();
    let w3_head = standalone_log.head("run-r16-w3").unwrap();
    let post_prep_wait = sealed_wait_env(
        "run-r16-w3",
        &w3_head.1,
        "openai",
        "responses",
        "2027-01-16T00:00:00Z",
    );
    let err_p3 = shared_j
        .append_clear_fenced("run-r16-p3", &[("openai", "responses")], now, &mut || {
            standalone_log
                .append_envelopes(
                    "run-r16-w3",
                    (w3_head.0, &w3_head.1),
                    std::slice::from_ref(&post_prep_wait),
                )
                .unwrap();
            shared_j.append_event(
                "run-r16-p3",
                phase_event("after-post-prep-wait", "2026-12-10T00:00:02Z"),
            )
        })
        .unwrap_err();
    assert!(
        matches!(
            &err_p3,
            StoreError::Queue(QueueRefusal::StartHeld(h))
                if h.provider == "openai" && h.route == "responses"
        ),
        "shared append must re-check pending waits inside event tx, got: {err_p3:?}"
    );
    assert_eq!(standalone_log.head("run-r16-p3").unwrap().0, 1);

    // Also cover epoch-changed-without-cooldown and missing-epoch-row branches in
    // require_shared_fence_epochs_clear_tx.
    let subj_b = crate::fence_epochs::route_epoch_subject("anthropic", "messages");
    for delete_row in [false, true] {
        let err_ep = shared_j
            .append_clear_fenced("run-r16-p3", &[("anthropic", "messages")], now, &mut || {
                let mut db = srv_a.db.lock().unwrap();
                let key = ("public".to_string(), subj_b.clone());
                if delete_row {
                    db.fence_epochs.remove(&key);
                } else {
                    *db.fence_epochs.entry(key).or_insert(0) += 1;
                }
                drop(db);
                shared_j.append_event(
                    "run-r16-p3",
                    phase_event("after-epoch-move", "2026-12-10T00:00:03Z"),
                )
            })
            .unwrap_err();
        assert!(is_lock_proof_lost(&err_ep), "{err_ep:?}");
    }
    assert_eq!(standalone_log.head("run-r16-p3").unwrap().0, 1);
}

#[test]
fn r16_colocated_waits_and_pre_epoch_waits_seed_cooldown_until() {
    use brokkr_store::QueueRefusal;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv_a = MockPgServer::start();
    let srv_b = MockPgServer::start();
    let cfg_a = short_cfg(&srv_a.url());
    let cfg_b = short_cfg(&srv_b.url());

    // Fix 4a: Colocated wait append (unfenced AND fenced) records cooldown_until in
    // brokkr_fence_epochs, so a split peer (A's event log + empty coord on B) refuses StartHeld.
    let unified_a = PgStore::connect(&cfg_a).unwrap().into_dyn_journal();
    start_run(&unified_a, "run-r16-coloc-u", "coloc-u");
    let _ = unified_a
        .append_event(
            "run-r16-coloc-u",
            wait_event_for_route(
                "gemini",
                "generate",
                "2027-01-16T00:00:00Z",
                1,
                "2026-12-10T00:00:01Z",
            ),
        )
        .unwrap();
    start_run(&unified_a, "run-r16-coloc-f", "coloc-f");
    let _ = unified_a
        .append_clear_fenced("run-r16-coloc-f", &[("cohere", "embed")], now, &mut || {
            unified_a.append_event(
                "run-r16-coloc-f",
                wait_event_for_route(
                    "cohere",
                    "embed",
                    "2027-01-16T00:00:00Z",
                    1,
                    "2026-12-10T00:00:01Z",
                ),
            )
        })
        .unwrap();

    let split_ab = split_journal(&cfg_a, &cfg_b);
    start_run(&split_ab, "run-r16-peer", "r16-peer");
    for route in [("gemini", "generate"), ("cohere", "embed")] {
        let held = split_ab
            .append_clear_fenced("run-r16-peer", &[route], now, &mut || {
                unreachable!("colocated wait must block split peer clear check")
            })
            .unwrap_err();
        assert!(
            matches!(
                &held,
                StoreError::Queue(QueueRefusal::StartHeld(h))
                    if h.provider == route.0 && h.route == route.1
            ),
            "expected StartHeld for {route:?}, got: {held:?}"
        );
    }

    // Fix 4b: Pre-epoch wait (committed in brokkr_events with NO brokkr_fence_epochs
    // row) is seeded on the first prepare that finds no epoch row.
    let subj_pre = crate::fence_epochs::route_epoch_subject("gemini", "generate");
    {
        let mut db = srv_a.db.lock().unwrap();
        let key = ("public".to_string(), subj_pre.clone());
        db.fence_epochs.remove(&key);
        db.fence_cooldown_until.remove(&key);
    }
    for attempt in 0..2 {
        let held = split_ab
            .append_clear_fenced("run-r16-peer", &[("gemini", "generate")], now, &mut || {
                unreachable!("pre-epoch wait must block on prepare #{attempt}")
            })
            .unwrap_err();
        assert!(
            matches!(
                &held,
                StoreError::Queue(QueueRefusal::StartHeld(h))
                    if h.provider == "gemini" && h.route == "generate"
            ),
            "attempt {attempt}: expected StartHeld from seeded pre-epoch wait, got: {held:?}"
        );
    }
    assert_eq!(
        srv_a
            .db
            .lock()
            .unwrap()
            .fence_epochs
            .get(&("public".into(), subj_pre))
            .copied(),
        Some(2),
        "first prepare seeds at epoch 1 and second prepare reads seeded cooldown at epoch 2"
    );
}

#[test]
fn r16_mixed_handle_journals_are_refused() {
    use brokkr_store::TopologyRefusal;
    let srv_ev = MockPgServer::start();
    let srv_co = MockPgServer::start();
    let cfg_ev = short_cfg(&srv_ev.url());
    let cfg_co = short_cfg(&srv_co.url());

    // Adversarial member's exact two-server mixed Journal::new refuses MixedStoreHandles.
    let err_adv = Journal::new(
        Box::new(PgStore::connect(&cfg_ev).unwrap()),
        Box::new(PgProjectionStore::connect(&cfg_ev).unwrap()),
        Box::new(PgCoordinationStore::connect(&cfg_co).unwrap()),
    )
    .err()
    .expect("two-server mixed Journal must refuse");
    assert!(matches!(
        err_adv,
        StoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles)
    ));

    // Two distinct PgStore instances mixed in Journal::new refuse MixedStoreHandles.
    let s1 = PgStore::connect(&cfg_ev).unwrap();
    let s2 = PgStore::connect(&cfg_ev).unwrap();
    assert!(matches!(
        Journal::new(&s1, &s1, &s2).err(),
        Some(StoreError::UnsupportedTopology(
            TopologyRefusal::MixedStoreHandles
        ))
    ));
    assert!(matches!(
        Journal::new(&s1, &s2, &s1).err(),
        Some(StoreError::UnsupportedTopology(
            TopologyRefusal::MixedStoreHandles
        ))
    ));
    // Standalone same-schema trio refuses at Journal::new.
    assert!(matches!(
        Journal::new(
            PgEventLog::connect(&cfg_ev).unwrap(),
            PgProjectionStore::connect(&cfg_ev).unwrap(),
            PgCoordinationStore::connect(&cfg_ev).unwrap(),
        )
        .err(),
        Some(StoreError::UnsupportedTopology(
            TopologyRefusal::MixedStoreHandles
        ))
    ));
}

#[test]
fn r16_mixed_prepare_and_projection_refuse_and_lows_hold() {
    use brokkr_store::ports::{NewEvent, ProjectionStore};
    use brokkr_store::TopologyRefusal;

    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv_ev = MockPgServer::start();
    let cfg_ev = short_cfg(&srv_ev.url());
    let s1 = PgStore::connect(&cfg_ev).unwrap();
    let s2 = PgStore::connect(&cfg_ev).unwrap();

    // Direct mixed prepare_route_fence and mixed projection apply inside an active
    // PgStore fence refuse MixedStoreHandles and poison the fence so nothing commits.
    let j1 = Journal::new(&s1, &s1, &s1).unwrap();
    let mf_mix = sample_manifest("r16-mix");
    j1.start_run(
        "run-r16-mix",
        &mf_mix,
        NewEvent {
            event_type: EventType::RunStarted,
            payload: json!({"feature": "r16-mix", "manifest": mf_mix}),
            causation_id: None,
            attempt_id: None,
            ts: "2026-12-10T00:00:00Z",
        },
    )
    .unwrap();
    let err_mix_prep = s1
        .append_clear_fenced(
            "run-r16-mix",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                s2.prepare_route_fence("run-r16-mix", &[("openai", "responses")])?;
                j1.append_event("run-r16-mix", phase_event("never", "2026-12-10T00:00:01Z"))
            },
        )
        .unwrap_err();
    assert!(matches!(
        err_mix_prep,
        StoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles)
    ));
    let mf = j1.manifest("run-r16-mix").unwrap();
    let err_mix_proj = s1
        .append_clear_fenced(
            "run-r16-mix",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                let h = s1.head("run-r16-mix")?;
                let ev = phase_event("rolled-back", "2026-12-10T00:00:01Z").seal(
                    "run-r16-mix",
                    h.0 + 1,
                    "ev-mix-proj".into(),
                    &h.1,
                );
                s1.append_envelopes("run-r16-mix", (h.0, &h.1), std::slice::from_ref(&ev))?;
                s2.apply_envelopes("run-r16-mix", Some(&mf), std::slice::from_ref(&ev))?;
                Ok(ev)
            },
        )
        .unwrap_err();
    assert!(matches!(
        err_mix_proj,
        StoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles)
    ));
    assert_eq!(s1.head("run-r16-mix").unwrap().0, 1);

    // Low 3: Zero sentinel (cooldown_until = 0) is NOT treated as an active hold at
    // a negative Unix timestamp (1969-12-31T23:59:59Z).
    let neg_now = OffsetDateTime::from_unix_timestamp(-1).unwrap();
    let ok_neg = j1
        .append_clear_fenced("run-r16-mix", &[("fresh", "route")], neg_now, &mut || {
            j1.append_event("run-r16-mix", phase_event("neg-ts", "2026-12-10T00:00:02Z"))
        })
        .unwrap();
    assert_eq!(ok_neg.seq, 2);

    // Low 2: Batch with a valid wait followed by a malformed wait returns ProviderWait
    // on a single decode pass and writes nothing.
    let h2 = s1.head("run-r16-mix").unwrap();
    let valid_wait = sealed_wait_env(
        "run-r16-mix",
        &h2.1,
        "openai",
        "responses",
        "2027-01-16T00:00:00Z",
    );
    let bad_wait = NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({"effect_id": "fx-bad", "error": "bad", "waits": []}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:03Z",
    }
    .seal(
        "run-r16-mix",
        h2.0 + 2,
        "ev-bad".into(),
        &valid_wait.event_hash,
    );
    let err_bad = s1
        .append_envelopes("run-r16-mix", (h2.0, &h2.1), &[valid_wait, bad_wait])
        .unwrap_err();
    assert!(
        matches!(err_bad, StoreError::ProviderWait(_)),
        "{err_bad:?}"
    );
    assert_eq!(s1.head("run-r16-mix").unwrap().0, 2);
}

#[test]
fn r16_writer_fallback_refuses_missing_stale_and_legacy_indexes() {
    // Writer fallback index checks (schema.rs:611): DML-only role on a v5 schema
    // missing brokkr_events_checkpoint_attempt_idx refuses with IncompatibleSchema
    // naming the missing index (plus malformed-def and legacy-index branches).
    let srv_idx = MockPgServer::start();
    let _admin = PgStore::connect(&short_cfg(&srv_idx.url())).unwrap();
    srv_idx
        .db
        .lock()
        .unwrap()
        .denied_ddl_roles
        .insert("dml_role".into());
    let cfg_dml = short_cfg(&format!(
        "postgres://dml_role:pw@127.0.0.1:{}/brokkr",
        srv_idx.port
    ));
    let idx_key = (
        "public".to_string(),
        "brokkr_events_checkpoint_attempt_idx".to_string(),
    );
    let saved_def = srv_idx
        .db
        .lock()
        .unwrap()
        .index_defs
        .remove(&idx_key)
        .expect("admin created checkpoint attempt index");
    let err_missing = PgStore::connect(&cfg_dml).err().unwrap();
    assert!(
        matches!(
            &err_missing,
            crate::PgError::IncompatibleSchema(msg)
                if msg.contains("brokkr_events_checkpoint_attempt_idx")
        ),
        "expected IncompatibleSchema naming missing index, got: {err_missing:?}"
    );
    srv_idx.db.lock().unwrap().index_defs.insert(
        idx_key.clone(),
        "CREATE INDEX brokkr_events_checkpoint_attempt_idx ON public.brokkr_events (run_id, envelope_json)".into(),
    );
    let err_stale = PgStore::connect(&cfg_dml).err().unwrap();
    assert!(
        matches!(
            &err_stale,
            crate::PgError::IncompatibleSchema(msg)
                if msg.contains("brokkr_events_checkpoint_attempt_idx")
        ),
        "expected IncompatibleSchema for stale index def, got: {err_stale:?}"
    );
    srv_idx
        .db
        .lock()
        .unwrap()
        .index_defs
        .insert(idx_key, saved_def);
    srv_idx.db.lock().unwrap().indexes.insert(
        ("public".into(), "brokkr_projected_runs_created_idx".into()),
        "brokkr_projected_runs".into(),
    );
    let err_legacy = PgStore::connect(&cfg_dml).err().unwrap();
    assert!(
        matches!(
            &err_legacy,
            crate::PgError::IncompatibleSchema(msg)
                if msg.contains("brokkr_projected_runs_created_idx")
        ),
        "expected IncompatibleSchema naming legacy index, got: {err_legacy:?}"
    );
}
