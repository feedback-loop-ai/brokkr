//! Deterministic split-topology route-fence tests (`#1463`, operator ruling
//! 2026-12-14): another schema, another role, multi-address target, and cloned
//! cluster identity. Each topology proves both interleavings when the fence
//! connection dies mid-callback and a new holder acquires:
//! 1. New holder bumps epoch first -> stale append refuses with `LockProofLost`.
//! 2. Stale append takes `FOR SHARE` first -> new holder blocks until stale
//!    append commits wholly before the new tenure begins.

use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    CoordinationStore, DynJournal, EventLog, Journal, LockProofLost, NewEvent, OffsetDateTime,
};
use brokkr_store::StoreError;
use serde_json::json;

use crate::fence_epochs::LOCK_FENCE_EPOCH_SHARE_SQL;
use crate::test_support::{
    route_advisory_key, route_epoch_subject, sample_manifest, sealed_env, MockPgServer,
    MultiTargetProxy,
};
use crate::{PgConfig, PgCoordinationStore, PgEventLog, PgProjectionStore, PgStore};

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

fn assert_split_topology_holds<F>(
    make_journal: F,
    coord_srv: &MockPgServer,
    event_srv: &MockPgServer,
    event_schema: &str,
) where
    F: Fn() -> DynJournal + Send + Sync,
{
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let route_key = route_advisory_key("openai", "responses");
    let subject = route_epoch_subject("openai", "responses");

    // Interleaving A: fence dies mid-callback, new holder acquires & bumps
    // epoch first -> stale append refuses with `LockProofLost`.
    let j1 = make_journal();
    let j2 = make_journal();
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

            let entered = Arc::new(Barrier::new(2));
            let release = Arc::new(Barrier::new(2));
            let entered_bg = Arc::clone(&entered);
            let release_bg = Arc::clone(&release);
            let j2_bg = j2_slot.take().unwrap();
            let peer = thread::spawn(move || {
                j2_bg
                    .append_clear_fenced(run_peer, &[("openai", "responses")], now, &mut || {
                        entered_bg.wait();
                        release_bg.wait();
                        j2_bg.append_event(run_peer, phase_event("peer", "2026-12-10T00:00:02Z"))
                    })
                    .unwrap()
            });
            entered.wait();

            let stale_res =
                j1.append_event(run_refuse, phase_event("stale", "2026-12-10T00:00:01Z"));
            release.wait();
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
    let verify_a = make_journal();
    assert_eq!(verify_a.head(run_refuse).unwrap().0, 1);
    assert_eq!(verify_a.head(run_peer).unwrap().0, 2);

    // Interleaving B: stale append acquires `FOR SHARE` on `brokkr_fence_epochs`
    // BEFORE new holder bumps epoch -> new holder blocks on `FOR SHARE` until
    // stale append commits wholly before new holder's tenure begins.
    let j_old = make_journal();
    let j_new = make_journal();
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

    // Old holder's event committed wholly before new holder's tenure, while its
    // dead coordination connection still reports an I/O error on fence commit.
    let old_res = old_handle.join().unwrap();
    assert!(matches!(old_res, Err(StoreError::Io(_))), "{old_res:?}");
    let new_env = new_handle.join().unwrap();
    assert_eq!(new_env.seq, 3);
    let verify_b = make_journal();
    assert_eq!(verify_b.head(run_order).unwrap().0, 3);
}

#[test]
fn split_topology_another_schema_in_same_database() {
    let srv = MockPgServer::start();
    let cfg_s1 = short_cfg(&format!("{}?search_path=s1", srv.url()));
    let cfg_s2 = short_cfg(&format!("{}?search_path=s2", srv.url()));
    assert_split_topology_holds(
        || {
            Journal::new(
                Box::new(PgEventLog::connect(&cfg_s2).unwrap()),
                Box::new(PgProjectionStore::connect(&cfg_s2).unwrap()),
                Box::new(PgCoordinationStore::connect(&cfg_s1).unwrap()),
            )
        },
        &srv,
        &srv,
        "s2",
    );
}

#[test]
fn split_topology_another_role() {
    let srv = MockPgServer::start();
    let cfg_coord = short_cfg(&format!(
        "postgres://coord_role:pw@127.0.0.1:{}/brokkr",
        srv.port
    ));
    let cfg_event = short_cfg(&format!(
        "postgres://event_role:pw@127.0.0.1:{}/brokkr",
        srv.port
    ));
    assert_split_topology_holds(
        || {
            Journal::new(
                Box::new(PgEventLog::connect(&cfg_event).unwrap()),
                Box::new(PgProjectionStore::connect(&cfg_event).unwrap()),
                Box::new(PgCoordinationStore::connect(&cfg_coord).unwrap()),
            )
        },
        &srv,
        &srv,
        "public",
    );
}

#[test]
fn split_topology_multi_address_target_across_two_servers() {
    let srv_event = MockPgServer::start();
    let srv_coord = MockPgServer::start();
    // Script enough (event, proj, coord) triples for all `PgStore::connect` calls.
    let mut targets = Vec::new();
    for _ in 0..8 {
        targets.extend_from_slice(&[srv_event.port, srv_event.port, srv_coord.port]);
    }
    let proxy = MultiTargetProxy::start(targets);
    let proxy_cfg = short_cfg(&proxy.url());

    // First prove High 5: a multi-address PgStore never copies event_log's
    // identity onto coordination or routes writes onto server B. Seed run at
    // seq 2 on server A (event) and seq 1 on server B (coord); appending
    // expecting seq 1 MUST fail with HeadMoved, never succeed on server B.
    let store_a = PgStore::connect(&short_cfg(&srv_event.url())).unwrap();
    let store_b = PgStore::connect(&short_cfg(&srv_coord.url())).unwrap();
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

    let multi_store = PgStore::connect(&proxy_cfg).unwrap();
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
            &mut || {
                multi_store
                    .append_envelopes(
                        "run-ma-head",
                        (1, &e1.event_hash),
                        std::slice::from_ref(&stale),
                    )
                    .map(|()| stale.clone())
            },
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
    let _ro = PgStore::connect_read_only(&proxy_cfg).unwrap();

    // Now run both deterministic dead-fence interleavings through PgStore -> DynJournal.
    assert_split_topology_holds(
        || PgStore::connect(&proxy_cfg).unwrap().into_dyn_journal(),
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
    let orig_store = PgStore::connect(&cfg_orig).unwrap();
    let clone_store = PgStore::connect(&cfg_clone).unwrap();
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

    let cloned_journal = Journal::new(
        Box::new(PgEventLog::connect(&cfg_clone).unwrap()),
        Box::new(PgProjectionStore::connect(&cfg_clone).unwrap()),
        Box::new(PgCoordinationStore::connect(&cfg_orig).unwrap()),
    );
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
                cloned_journal
                    .event_log()
                    .append_envelopes(
                        "run-clone-head",
                        (1, &e1.event_hash),
                        std::slice::from_ref(&stale),
                    )
                    .map(|()| stale.clone())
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
            Journal::new(
                Box::new(PgEventLog::connect(&cfg_clone).unwrap()),
                Box::new(PgProjectionStore::connect(&cfg_clone).unwrap()),
                Box::new(PgCoordinationStore::connect(&cfg_orig).unwrap()),
            )
        },
        &srv_orig,
        &srv_clone,
        "public",
    );
}
