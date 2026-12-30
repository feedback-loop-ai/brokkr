//! Slice 2B PostgreSQL storage-port tests (`#1455`): `PgStore::into_dyn_journal`,
//! `dispatch_hold` / `dispatch_holder`, `queue_entry`, `queue_link_port`,
//! `queue_reclaim_port`, and `CoordinationStore::apply_cooldowns` over both
//! the offline mock PG server and an `#[ignore]` live `BROKKR_TEST_PG_URL`
//! test.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::{ClaimOutcome, CoordinationStore, NewEvent};
use brokkr_store::{
    EntryId, EntryState, Generation, NewEntry, QueueRefusal, StoreError, Wait, WaitOn,
};
use serde_json::json;

use crate::test_support::{claim_admitting, sample_manifest, MockPgServer};
use crate::{PgConfig, PgCoordinationStore, PgStore};

#[test]
fn pg_into_dyn_journal_supports_start_append_load_after_and_cooldowns() {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let pg = PgStore::connect(&cfg).expect("connect pg");
    let journal = pg.into_dyn_journal();
    let run_id = "pg-dyn-1";
    let m = sample_manifest("pg-dyn-feat");

    let e1 = journal
        .start_run(
            run_id,
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "pg-dyn-feat", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .expect("start_run");
    let e2 = journal
        .append_if_head(
            run_id,
            (1, &e1.event_hash),
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "fx-1",
                    "error": "rate limited",
                    "waits": [{
                        "provider": "openai",
                        "route": "responses",
                        "until": "2026-12-06T01:00:00Z",
                        "words": "slow down",
                        "retry_after_seconds": 30,
                        "seconds": 30,
                        "rounds": 1
                    }]
                }),
                causation_id: Some(&e1.event_id),
                attempt_id: Some("a1"),
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .expect("append_if_head");

    assert_eq!(journal.head(run_id).unwrap(), (2, e2.event_hash.clone()));
    assert_eq!(
        journal.load_after(run_id, 1, &e1.event_hash).unwrap().len(),
        1
    );
    assert_eq!(journal.list_runs().unwrap().len(), 1);
    // Unified PgStore persists cooldowns atomically inside `append_envelopes`,
    // so the cooldown is already active before any separate `apply_cooldowns`
    // call, and a follow-up `apply_cooldowns` is an idempotent no-op (0 new).
    assert_eq!(
        journal
            .coordination()
            .active_cooldowns("2026-12-06T00:10:00Z")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        journal
            .apply_cooldowns(run_id, std::slice::from_ref(&e2))
            .unwrap(),
        0
    );
}

#[test]
fn pg_coordination_supports_hold_entry_link_and_reclaim_fencing() {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let coord = PgCoordinationStore::connect(&cfg).expect("connect coord");

    assert_eq!(coord.dispatch_holder().unwrap(), None);
    let gen1 = coord.dispatch_hold(7777).unwrap();
    assert_eq!(gen1, Generation(1));
    let holder1 = coord.dispatch_holder().unwrap().expect("recorded holder");
    assert_eq!(holder1.0, Generation(1));
    assert_eq!(holder1.1, 7777);

    let e1 = coord
        .enqueue(
            &NewEntry {
                payload: "feature: pg-1",
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    let e2 = coord
        .enqueue(
            &NewEntry {
                payload: "feature: pg-2",
                priority: 5,
                waits: &[Wait {
                    entry: e1,
                    on: WaitOn::Merged,
                }],
            },
            "2026-12-06T00:00:02Z",
        )
        .unwrap();

    let listed = coord.list_queue().unwrap();
    let fetched1 = coord.queue_entry(e1).unwrap();
    let fetched2 = coord.queue_entry(e2).unwrap();
    assert_eq!(fetched1.position, Some(1));
    assert_eq!(fetched2.position, Some(2));
    assert_eq!(fetched1.position, listed[0].position);
    assert_eq!(fetched2.position, listed[1].position);
    assert_eq!(fetched2.id, e2);
    assert_eq!(fetched2.waits.len(), 1);
    assert_eq!(fetched2.waits[0].entry, e1);
    assert_eq!(fetched2.waits[0].on, WaitOn::Merged);
    assert!(matches!(
        coord.queue_entry(EntryId(99999)),
        Err(StoreError::Queue(QueueRefusal::UnknownEntry(EntryId(
            99999
        ))))
    ));

    let ClaimOutcome::Claimed(claimed) =
        claim_admitting(&coord, "w-pg", "2026-12-06T00:00:03Z").unwrap()
    else {
        panic!("expected claim");
    };
    assert_eq!(claimed.id, e1);
    assert_eq!(claimed.generation, Generation(1));

    // Wrong lease generation is refused as Superseded on both link and reclaim.
    assert!(matches!(
        coord.queue_link_port(e1, "w-pg", Generation(99), "run-pg-1", "wrong gen"),
        Err(StoreError::Queue(QueueRefusal::Superseded(Generation(99))))
    ));
    assert!(matches!(
        coord.queue_reclaim_port(e1, "w-pg", Generation(99), "wrong gen"),
        Err(StoreError::Queue(QueueRefusal::Superseded(Generation(99))))
    ));

    // Reclaim returns entry to Queued; re-claim then link marks it Claimed with run_id.
    coord
        .queue_reclaim_port(e1, "w-pg", Generation(1), "start failed")
        .unwrap();
    assert_eq!(coord.queue_entry(e1).unwrap().state, EntryState::Queued);

    let ClaimOutcome::Claimed(reclaimed) =
        claim_admitting(&coord, "w-pg", "2026-12-06T00:00:04Z").unwrap()
    else {
        panic!("expected re-claim");
    };
    assert_eq!(reclaimed.id, e1);
    coord
        .queue_link_port(e1, "w-pg", Generation(1), "run-pg-1", "started")
        .unwrap();
    assert_eq!(
        coord.queue_entry(e1).unwrap().state,
        EntryState::Claimed {
            run: "run-pg-1".into(),
            merged: false,
        }
    );

    assert_unified_pg_store_coordination_forwarding(&cfg, e1);
}

fn assert_unified_pg_store_coordination_forwarding(cfg: &PgConfig, e1: EntryId) {
    let unified = PgStore::connect(cfg).expect("connect unified");
    let prev = CoordinationStore::dispatch_holder(&unified)
        .unwrap()
        .unwrap();
    assert_eq!(prev.0, Generation(1));
    assert_eq!(CoordinationStore::queue_entry(&unified, e1).unwrap().id, e1);
    assert_eq!(
        CoordinationStore::apply_cooldowns(&unified, "run-pg-1", &[]).unwrap(),
        0
    );
    assert_eq!(
        CoordinationStore::dispatch_hold(&unified, 9999).unwrap(),
        Generation(2)
    );
    assert_eq!(
        CoordinationStore::dispatch_holder(&unified)
            .unwrap()
            .unwrap()
            .0,
        Generation(2)
    );
    assert!(matches!(
        CoordinationStore::queue_link_port(
            &unified,
            e1,
            "w-pg",
            Generation(99),
            "run-pg-1",
            "stale"
        ),
        Err(StoreError::Queue(QueueRefusal::Superseded(Generation(99))))
    ));
    assert!(matches!(
        CoordinationStore::queue_reclaim_port(&unified, e1, "w-pg", Generation(99), "stale"),
        Err(StoreError::Queue(QueueRefusal::Superseded(Generation(99))))
    ));
    let _ = ZERO_HASH;
}

#[test]
#[ignore = "requires BROKKR_TEST_PG_URL pointing at a live PostgreSQL instance"]
fn live_pg_dyn_journal_roundtrip_and_queue_coordination() {
    let url = std::env::var("BROKKR_TEST_PG_URL")
        .expect("set BROKKR_TEST_PG_URL to run live PostgreSQL test");
    let cfg = PgConfig::parse(&url).expect("parse BROKKR_TEST_PG_URL");
    let pg = PgStore::connect(&cfg).expect("connect live PostgreSQL");
    let journal = pg.into_dyn_journal();
    let run_id = format!("live-pg-2b-{}", uuid::Uuid::new_v4());
    let m = sample_manifest("live-pg-2b");
    let e1 = journal
        .start_run(
            &run_id,
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "live-pg-2b", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .expect("live start_run");
    assert_eq!(journal.head(&run_id).unwrap(), (1, e1.event_hash));
    assert!(journal.load_verified(&run_id).unwrap().len() == 1);
    let gen = journal
        .coordination()
        .dispatch_hold(std::process::id())
        .expect("live dispatch_hold");
    assert!(gen.0 >= 1);
}

#[test]
fn pg_advisory_run_and_dispatch_locks_exclude_concurrent_holders_and_release_on_drop() {
    use brokkr_store::ports::OffsetDateTime;
    use brokkr_store::ports::PortLockOutcome;
    use brokkr_store::{CooldownRound, ProbeHold, RoundAppend};

    let srv = MockPgServer::start();
    let cfg = srv.config();
    let s1 = PgStore::connect(&cfg).unwrap();
    let s2 = PgStore::connect(&cfg).unwrap();

    let lock1 = match s1.try_lock_run("run-lock-1").unwrap() {
        PortLockOutcome::Acquired(guard) => guard,
        other => panic!("expected Acquired, got {other:?}"),
    };
    assert!(matches!(
        s2.try_lock_run("run-lock-1").unwrap(),
        PortLockOutcome::Contended
    ));
    // Independent run id is not blocked.
    let other_run = match s2.try_lock_run("run-lock-2").unwrap() {
        PortLockOutcome::Acquired(guard) => guard,
        other => panic!("expected Acquired for other run, got {other:?}"),
    };
    drop(other_run);
    drop(lock1);
    // Released lock is immediately acquirable.
    assert!(matches!(
        s2.try_lock_run("run-lock-1").unwrap(),
        PortLockOutcome::Acquired(_)
    ));

    // Dispatch lock excludes second dispatcher until dropped, and notices
    // when its dedicated session closes while journal connections stay live.
    let mut d1 = match s1.try_lock_dispatch().unwrap() {
        PortLockOutcome::Acquired(guard) => guard,
        other => panic!("expected dispatch Acquired, got {other:?}"),
    };
    assert!(d1.is_held());
    assert!(matches!(
        s2.try_lock_dispatch().unwrap(),
        PortLockOutcome::Contended
    ));
    drop(d1);
    let mut d2 = match s2.try_lock_dispatch().unwrap() {
        PortLockOutcome::Acquired(guard) => guard,
        other => panic!("expected dispatch Acquired, got {other:?}"),
    };
    assert!(d2.is_held());
    srv.close_advisory_lock_sessions();
    assert!(!d2.is_held());
    // Journal connections stay live while the closed lock session released its lock.
    assert!(brokkr_store::ports::EventLog::list_run_ids(&s1)
        .unwrap()
        .is_empty());
    assert!(matches!(
        s1.try_lock_dispatch().unwrap(),
        PortLockOutcome::Acquired(_)
    ));
    drop(d2);

    // PG probe holds and rounds fail closed explicitly (never silent Written/Ok).
    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let hold = ProbeHold {
        run_id: "run-lock-1",
        effect_id: "fx-1",
        attempt_id: "att-1",
        site: "",
        rounds: 2,
        provider: "openai",
        route: "responses",
        deadline: now,
    };
    assert!(matches!(
        s1.hold_probe(&hold, None, now),
        Err(StoreError::Queue(QueueRefusal::ProbeHoldUnstorable(_)))
    ));
    let round = CooldownRound {
        run_id: "run-lock-1",
        event_seq: 2,
        site: "",
        provider: "openai",
        route: "responses",
        until_at: now,
        seconds: 30,
        reason: "limited",
        retry_after_seconds: Some(30),
        rounds: 2,
        ends: None,
    };
    assert_eq!(s1.append_round(round, None).unwrap(), RoundAppend::NoTable);
}

fn mock_pg_handles() -> (MockPgServer, PgStore, crate::PgCoordinationStore) {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    let store = PgStore::connect(&cfg).unwrap();
    let coord = crate::PgCoordinationStore::connect(&cfg).unwrap();
    (srv, store, coord)
}

#[test]
fn pg_coordination_reconcile_and_claim_lease_on_both_handles() {
    use brokkr_store::ports::{ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, Judgement};
    use brokkr_store::{EntryState, NewEntry, QueueRefusal, StoreError};
    use serde_json::json;

    use crate::PgEventLog;

    let (srv, store, coord) = mock_pg_handles();
    let elog = PgEventLog::connect(&srv.config()).unwrap();

    let m_empty = json!({"schema_version": "run-manifest/v14", "feature": "empty", "created_at": "2026-12-06T00:00:00Z"});
    elog.create_run_with_events("pg-empty-run", &m_empty, &[])
        .unwrap();
    assert_eq!(elog.head("pg-empty-run").unwrap().0, 0);

    let enq = |p, pri, ts| {
        coord
            .enqueue(
                &NewEntry {
                    payload: p,
                    priority: pri,
                    waits: &[],
                },
                ts,
            )
            .unwrap()
    };
    let (e1, e2, e3) = (
        enq("p1", 10, "2026-12-06T00:00:01Z"),
        enq("p2", 5, "2026-12-06T00:00:02Z"),
        enq("p3", 1, "2026-12-06T00:00:03Z"),
    );
    assert_eq!(coord.queue_entry(e1).unwrap().position, Some(1));
    assert_eq!(coord.queue_entry(e2).unwrap().position, Some(2));
    assert_eq!(coord.queue_entry(e3).unwrap().position, Some(3));

    let g1 = coord.dispatch_hold(101).unwrap();
    let g2 = store.dispatch_hold(102).unwrap();
    assert!(g2.0 > g1.0);
    assert_eq!(coord.dispatch_holder().unwrap().unwrap().0, g2);

    let ask1 = ClaimRequest {
        worker: "w-1",
        generation: g2,
        now: "2026-12-06T00:00:05Z",
    };
    let ClaimOutcome::Claimed(c1) = coord.claim_next(&ask1, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e1 claimed");
    };
    assert_eq!(c1.id, e1);
    assert!(coord.claim_lease_stands(e1, "w-1", g2).unwrap());
    assert!(store.claim_lease_stands(e1, "w-1", g2).unwrap());
    assert!(!store.claim_lease_stands(e1, "other", g2).unwrap());

    coord
        .queue_reconcile_link(e1, "w-2", g2, "run-e1", "adopted")
        .unwrap();
    assert!(!coord.claim_lease_stands(e1, "w-1", g2).unwrap());
    assert!(matches!(
        store.queue_reconcile_link(e1, "w-2", g2, "run-other", "dup"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g2
    ));
    assert!(matches!(
        store.queue_reconcile_reclaim(e1, "w-2", g2, "dup"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g2
    ));

    let ClaimOutcome::Claimed(c2) = store.claim_next(&ask1, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e2 claimed");
    };
    assert_eq!(c2.id, e2);
    assert!(matches!(
        store.queue_link_port(e2, "w-1", g2, "run-e1", "taken"),
        Err(StoreError::Queue(QueueRefusal::RunTaken { ref run, entry }))
            if run == "run-e1" && entry == e1
    ));
    coord
        .queue_reconcile_reclaim(e2, "w-2", g2, "stranded")
        .unwrap();
    assert_eq!(coord.queue_entry(e2).unwrap().state, EntryState::Queued);

    let ClaimOutcome::Claimed(c2b) = store.claim_next(&ask1, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e2 re-claimed");
    };
    assert_eq!(c2b.id, e2);
    store
        .queue_reconcile_link(e2, "w-2", g2, "run-e2", "adopted")
        .unwrap();
    let ClaimOutcome::Claimed(c3) = coord.claim_next(&ask1, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e3 claimed");
    };
    assert_eq!(c3.id, e3);
    store
        .queue_reconcile_reclaim(e3, "w-2", g2, "reclaim via store")
        .unwrap();
}

#[test]
fn pg_coordination_queue_fail_port_disposal_and_hold() {
    use std::num::NonZeroU32;

    use brokkr_store::ports::{ClaimOutcome, ClaimRequest, CoordinationStore, Judgement};
    use brokkr_store::{Disposal, EntryState, NewEntry, QueueRefusal, StartRefusal, StoreError};

    let (_srv, store, coord) = mock_pg_handles();

    let e3 = coord
        .enqueue(
            &NewEntry {
                payload: "p3",
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:03Z",
        )
        .unwrap();
    let g2 = store.dispatch_hold(102).unwrap();
    let ask1 = ClaimRequest {
        worker: "w-1",
        generation: g2,
        now: "2026-12-06T00:00:05Z",
    };
    let bound = NonZeroU32::new(2).unwrap();

    let ClaimOutcome::Claimed(_) = coord.claim_next(&ask1, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e3 claimed for uncounted fail");
    };
    assert!(matches!(
        store.queue_fail_port(e3, "wrong", g2, None, bound, "bad lease"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g2
    ));
    assert!(matches!(
        store.queue_fail_port(e3, "wrong", g2, Some(StartRefusal::Compile), bound, "bad lease counted"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g2
    ));
    assert_eq!(
        coord
            .queue_fail_port(e3, "w-1", g2, None, bound, "transient")
            .unwrap(),
        Disposal::Reclaimed(0)
    );
    let ClaimOutcome::Claimed(_) = store.claim_next(&ask1, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e3 claimed for first counted fail");
    };
    assert_eq!(
        store
            .queue_fail_port(e3, "w-1", g2, Some(StartRefusal::Compile), bound, "bad 1")
            .unwrap(),
        Disposal::Reclaimed(1)
    );
    let ClaimOutcome::Claimed(_) = store.claim_next(&ask1, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e3 claimed for second counted fail");
    };
    assert_eq!(
        coord
            .queue_fail_port(e3, "w-1", g2, Some(StartRefusal::Compile), bound, "bad 2")
            .unwrap(),
        Disposal::Held(StartRefusal::Compile, 2)
    );
    assert_eq!(coord.queue_entry(e3).unwrap().state, EntryState::Held);
}

#[test]
fn pg_coordination_cooldown_rounds_fenced_clear_and_fail_closed_probes() {
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::EventType;
    use brokkr_store::ports::{CoordinationStore, NewEvent, OffsetDateTime};
    use brokkr_store::{QueueRefusal, StoreError};
    use serde_json::json;

    let (_srv, store, coord) = mock_pg_handles();

    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let env = NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "fx-cd",
            "attempt_id": "att-cd",
            "error": "rate limited",
            "waits": [{
                "provider": "anthropic",
                "route": "messages",
                "until": "2027-01-16T00:00:00Z",
                "words": "429",
                "retry_after_seconds": 60,
                "seconds": 60,
                "rounds": 1,
                "site": "work"
            }]
        }),
        causation_id: None,
        attempt_id: Some("att-cd"),
        ts: "2026-12-06T00:00:10Z",
    }
    .seal("run-cd", 2, "ev-cd".into(), ZERO_HASH);

    let mut called = 0usize;
    let passed = store
        .append_clear_fenced(
            "run-cd",
            &[("anthropic", "messages")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                called += 1;
                Ok(env.clone())
            },
        )
        .unwrap();
    assert_eq!(called, 1);
    assert_eq!(passed.seq, 2);
    assert_eq!(
        store
            .append_clear_fenced(
                "run-cd",
                &[("openai", "responses")],
                now,
                &mut |_, _| Ok(Vec::new()),
                &mut || { Ok(env.clone()) }
            )
            .unwrap()
            .seq,
        2
    );

    assert_eq!(
        coord
            .apply_cooldowns("run-cd", std::slice::from_ref(&env))
            .unwrap(),
        1
    );
    let rounds = store.cooldown_rounds("run-cd", 2, "work").unwrap();
    assert_eq!(rounds.len(), 1);
    assert_eq!(rounds[0].provider, "anthropic");
    assert_eq!(coord.cooldown_rounds("run-cd", 2, "work").unwrap().len(), 1);
    assert!(coord
        .cooldown_rounds("run-cd", 2, "other")
        .unwrap()
        .is_empty());

    let other_route = store
        .append_clear_fenced(
            "run-cd",
            &[("other-provider", "messages"), ("anthropic", "other-route")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || Ok(env.clone()),
        )
        .unwrap();
    assert_eq!(other_route.seq, 2);

    let mut called_when_cooling = false;
    assert!(matches!(
        store.append_clear_fenced(
            "run-cd",
            &[("anthropic", "messages")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
            called_when_cooling = true;
            Ok(env.clone())
        }),
        Err(StoreError::Queue(QueueRefusal::StartHeld(ref hold)))
            if hold.provider == "anthropic" && hold.route == "messages"
    ));
    assert!(!called_when_cooling);
}

#[test]
fn pg_coordination_fail_closed_probes_rounds_and_coord_locks() {
    use brokkr_store::ports::{CoordinationStore, OffsetDateTime, PortLockOutcome};
    use brokkr_store::{CooldownRound, ProbeHold, QueueRefusal, RoundAppend, StoreError};

    let (_srv, store, coord) = mock_pg_handles();
    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();

    assert!(store
        .cooldown_held_rounds("run-cd", 2, "work")
        .unwrap()
        .is_empty());
    assert!(coord
        .cooldown_held_rounds("run-cd", 2, "work")
        .unwrap()
        .is_empty());
    assert!(store
        .effect_lifts("run-cd", "fx-cd")
        .unwrap()
        .unconsumed
        .is_empty());
    assert!(coord
        .effect_lifts("run-cd", "fx-cd")
        .unwrap()
        .unconsumed
        .is_empty());
    assert_eq!(store.lift_high_water().unwrap(), None);
    assert_eq!(coord.lift_high_water().unwrap(), None);
    store.end_probe(None, false, now).unwrap();
    coord.end_probe(None, false, now).unwrap();
    store.settle_probe_holds("run-cd", &[], now).unwrap();
    coord.settle_probe_holds("run-cd", &[], now).unwrap();
    let settled = ["att-elsewhere".to_owned()];
    store.check_probe_holds("run-cd", &settled).unwrap();
    coord.check_probe_holds("run-cd", &settled).unwrap();

    let hold = ProbeHold {
        run_id: "run-cd",
        effect_id: "fx-cd",
        attempt_id: "att-cd",
        site: "work",
        rounds: 2,
        provider: "anthropic",
        route: "messages",
        deadline: now,
    };
    assert!(matches!(
        coord.hold_probe(&hold, None, now),
        Err(StoreError::Queue(QueueRefusal::ProbeHoldUnstorable(_)))
    ));
    let round = CooldownRound {
        run_id: "run-cd",
        event_seq: 2,
        site: "work",
        provider: "anthropic",
        route: "messages",
        until_at: now,
        seconds: 30,
        reason: "429",
        retry_after_seconds: Some(30),
        rounds: 2,
        ends: None,
    };
    assert_eq!(
        coord.append_round(round, None).unwrap(),
        RoundAppend::NoTable
    );

    assert!(matches!(
        coord.try_lock_run("run-coord-lock").unwrap(),
        PortLockOutcome::Acquired(_)
    ));
    assert!(matches!(
        coord.try_lock_dispatch().unwrap(),
        PortLockOutcome::Acquired(_)
    ));
}

#[test]
fn pg_atomic_fenced_start_run_held_cooldowns_latches_claim_gen_and_lift_refusal() {
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_store::ports::{
        ClaimCandidate, ClaimLease, ClaimRequest, CoordinationStore, EventLog, Judgement,
    };
    use brokkr_store::{EntryId, NewEntry, QueueRefusal};

    let server = MockPgServer::start();
    let cfg = server.config();
    let store = PgStore::connect(&cfg).unwrap();

    // 1. Enqueue and claim entry 1 under gen 1.
    let g1 = store.dispatch_hold(100).unwrap();
    let e1 = store
        .enqueue(
            &NewEntry {
                payload: "{}",
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    assert_eq!(store.queue_entry_claim_generation(e1).unwrap(), None);
    let ask1 = ClaimRequest {
        worker: "w-a",
        generation: g1,
        now: "2026-12-06T00:00:02Z",
    };
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    assert!(matches!(
        store.claim_next(&ask1, &mut admit).unwrap(),
        ClaimOutcome::Claimed(_)
    ));
    assert_eq!(store.queue_entry_claim_generation(e1).unwrap(), Some(g1));
    assert!(matches!(
        store.queue_entry_claim_generation(EntryId(999)),
        Err(StoreError::Queue(QueueRefusal::UnknownEntry(EntryId(999))))
    ));

    // 2. Item 6: Race where another dispatcher reclaims e1 right before the
    //    single-TX `SELECT ... FOR UPDATE` in `create_run_with_events_fenced`!
    let manifest = json!({"engine": "0.17.0", "feature": "pg-fence"});
    let start_ev = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "pg-fence", "manifest": manifest}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:03Z",
    }
    .seal("pg-stale-run", 1, "ev-stale-1".into(), ZERO_HASH);
    server.db.lock().unwrap().on_query = Some((
        "SELECT 1 FROM brokkr_queue_entries WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2 FOR UPDATE".into(),
        std::sync::Arc::new(move |db| {
            if let Some(row) = db.queue_entries.get_mut(&e1.0) {
                row.2 = "pending".into();
                row.3 = None;
            }
        }),
    ));
    let stale_err = store
        .create_run_with_events_fenced(
            "pg-stale-run",
            &manifest,
            std::slice::from_ref(&start_ev),
            ClaimLease {
                entry: e1,
                worker: "w-a",
                generation: g1,
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            stale_err,
            StoreError::Queue(QueueRefusal::Superseded(g)) if g == g1
        ),
        "got: {stale_err:?}"
    );
    // Atomically rolled back: 0 rows in brokkr_runs / brokkr_events!
    assert!(store.list_run_ids().unwrap().is_empty());

    store.queue_reclaim_port(e1, "w-a", g1, "reclaim").unwrap();
    let (g2, ok_ev) = verify_pg_reclaimed_fenced_start_commits(&server, &store, e1, &manifest);
    verify_pg_atomic_held_cooldowns(&cfg, &store, &ok_ev);
    verify_pg_latches_and_lift_refusal(&server, &store, e1, g2);
}

fn verify_pg_reclaimed_fenced_start_commits(
    server: &MockPgServer,
    store: &PgStore,
    e1: brokkr_store::EntryId,
    manifest: &serde_json::Value,
) -> (
    brokkr_store::Generation,
    brokkr_core::envelope::EventEnvelope,
) {
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_store::ports::{ClaimCandidate, ClaimLease, ClaimRequest, EventLog, Judgement};
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    // 3. Reclaim succeeded -> re-claim under gen 2 and verify valid fenced start commits
    //    with `SELECT ... FOR UPDATE` inside the same BEGIN..COMMIT transaction.
    let g2 = store.dispatch_hold(200).unwrap();
    let ask2 = ClaimRequest {
        worker: "w-b",
        generation: g2,
        now: "2026-12-06T00:00:04Z",
    };
    assert!(matches!(
        store.claim_next(&ask2, &mut admit).unwrap(),
        ClaimOutcome::Claimed(_)
    ));
    let ok_ev = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "pg-fence", "manifest": manifest}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:05Z",
    }
    .seal("pg-ok-run", 1, "ev-ok-1".into(), ZERO_HASH);
    server.db.lock().unwrap().queries.clear();
    store
        .create_run_with_events_fenced(
            "pg-ok-run",
            manifest,
            std::slice::from_ref(&ok_ev),
            ClaimLease {
                entry: e1,
                worker: "w-b",
                generation: g2,
            },
        )
        .unwrap();
    let queries = server.db.lock().unwrap().queries.clone();
    let for_update_pos = queries
        .iter()
        .position(|q| q.contains("FOR UPDATE"))
        .unwrap();
    let insert_run_pos = queries
        .iter()
        .position(|q| q.contains("INSERT INTO brokkr_runs"))
        .unwrap();
    assert!(for_update_pos < insert_run_pos);
    (g2, ok_ev)
}

fn verify_pg_atomic_held_cooldowns(
    cfg: &PgConfig,
    store: &PgStore,
    ok_ev: &brokkr_core::envelope::EventEnvelope,
) {
    // 4. Item 8: Atomic cross-run cooldown commit + held_rows accounting on PG!
    //    (a) Ordinary future + expired held -> inserted=1, held=0, active_held=0
    let pg_coord_only = PgCoordinationStore::connect(cfg).unwrap();
    let mixed_ev = NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "fx-1",
            "attempt_id": "att-1",
            "error": "429",
            "waits": [
                {
                    "site": "ord-s",
                    "provider": "anthropic",
                    "route": "sonnet",
                    "until": "2026-12-06T01:00:00Z",
                    "words": "ordinary",
                    "seconds": 3600,
                    "rounds": 1
                },
                {
                    "site": "exp-held-s",
                    "provider": "anthropic",
                    "route": "opus",
                    "until": "2026-12-05T23:00:00Z",
                    "words": "expired",
                    "retry_after_seconds": 3600,
                    "seconds": 3600,
                    "rounds": 1,
                    "held": true,
                    "max_seconds": 60
                }
            ]
        }),
        causation_id: Some(&ok_ev.event_id),
        attempt_id: Some("att-1"),
        ts: "2026-12-06T00:00:06Z",
    }
    .seal("pg-ok-run", 2, "ev-ok-2".into(), &ok_ev.event_hash);
    let applied_mixed = pg_coord_only
        .apply_cooldowns_counted("pg-ok-run", std::slice::from_ref(&mixed_ev))
        .unwrap();
    assert_eq!((applied_mixed.inserted, applied_mixed.active_held), (1, 0));
    assert!(store
        .cooldown_held_rounds("pg-ok-run", 2, "exp-held-s")
        .unwrap()
        .is_empty());

    verify_pg_active_held_atomic_append(store, ok_ev, &mixed_ev);
}

fn verify_pg_active_held_atomic_append(
    store: &PgStore,
    ok_ev: &brokkr_core::envelope::EventEnvelope,
    mixed_ev: &brokkr_core::envelope::EventEnvelope,
) {
    use brokkr_core::Held;
    use brokkr_store::ports::EventLog;
    //    (b) Active held wait appended via PgStore::append_envelopes persists atomically
    //        in the SAME transaction, so another run checking route immediately fails closed!
    let held_ev = NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "fx-2",
            "attempt_id": "att-2",
            "error": "429",
            "waits": [{
                "site": "held-s",
                "provider": "openai",
                "route": "responses",
                "until": "2026-12-06T02:00:00Z",
                "words": "active held",
                "retry_after_seconds": 7200,
                "seconds": 7200,
                "rounds": 1,
                "held": true,
                "max_seconds": 120
            }]
        }),
        causation_id: Some(&mixed_ev.event_id),
        attempt_id: Some("att-2"),
        ts: "2026-12-06T00:00:07Z",
    }
    .seal("pg-ok-run", 3, "ev-ok-3".into(), &mixed_ev.event_hash);
    store
        .append_envelopes(
            "pg-ok-run",
            (1, &ok_ev.event_hash),
            &[mixed_ev.clone(), held_ev.clone()],
        )
        .unwrap();
    // Peer run checking ("openai", "responses") WITHOUT any apply_cooldowns call is blocked!
    let now = brokkr_store::ports::OffsetDateTime::from_unix_timestamp(1_796_515_800).unwrap();
    let blocked = store.append_clear_fenced(
        "pg-peer-run",
        &[("openai", "responses")],
        now,
        &mut |_, _| Ok(Vec::new()),
        &mut || panic!("must not run append while route is cooling"),
    );
    assert!(matches!(
        blocked,
        Err(StoreError::Queue(QueueRefusal::StartHeld(_)))
    ));
    // And cooldown_held_rounds returns the persisted Held { max_seconds: 120 }!
    assert_eq!(
        store
            .cooldown_held_rounds("pg-ok-run", 3, "held-s")
            .unwrap()
            .get(&1),
        Some(&Held { max_seconds: 120 })
    );
    // And apply_cooldowns_counted reports inserted=0, held=0, active_held=1!
    let recount = store
        .apply_cooldowns_counted("pg-ok-run", std::slice::from_ref(&held_ev))
        .unwrap();
    assert_eq!((recount.inserted, recount.active_held), (0, 1));
}

fn verify_pg_latches_and_lift_refusal(
    server: &MockPgServer,
    store: &PgStore,
    e1: brokkr_store::EntryId,
    g2: brokkr_store::Generation,
) {
    use brokkr_store::ports::{ClaimCandidate, ClaimRequest, Judgement};
    use brokkr_store::{Attribution, EntryId, NewEntry, QueueRefusal, Seen};
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    // 5. Item 3 (PG): queue_latch persists, blocks claim_next, and enforces Seen & state checks.
    let e2 = store
        .enqueue(
            &NewEntry {
                payload: "{}",
                priority: 5,
                waits: &[],
            },
            "2026-12-06T00:00:08Z",
        )
        .unwrap();
    let by = Attribution {
        operator: "disp",
        reason: "drift",
    };
    store
        .queue_latch(e2, r#"{"realm":"r"}"#, Seen::default(), by)
        .unwrap();
    let e2_row = store.queue_entry(e2).unwrap();
    assert!(e2_row.latch.is_some());
    assert!(store
        .list_queue()
        .unwrap()
        .iter()
        .find(|r| r.id == e2)
        .unwrap()
        .latch
        .is_some());
    // Stale Seen is refused as Unmeasured; claiming skips latched e2!
    assert!(matches!(
        store.queue_latch(e2, r#"{"realm":"r2"}"#, Seen::default(), by),
        Err(StoreError::Queue(QueueRefusal::Unmeasured { entry })) if entry == e2
    ));
    let ask3 = ClaimRequest {
        worker: "w-c",
        generation: Generation(3),
        now: "2026-12-06T00:00:09Z",
    };
    assert_eq!(
        store.claim_next(&ask3, &mut admit).unwrap(),
        ClaimOutcome::Empty
    );
    // Non-waiting entry states refuse queue_latch cleanly.
    assert!(matches!(
        store.queue_latch(e1, "x", Seen::default(), by),
        Err(StoreError::Queue(QueueRefusal::Launching(id))) if id == e1
    ));
    store
        .queue_link_port(e1, "w-b", g2, "pg-ok-run", "link")
        .unwrap();
    assert!(matches!(
        store.queue_latch(e1, "x", Seen::default(), by),
        Err(StoreError::Queue(QueueRefusal::Claimed { entry, .. })) if entry == e1
    ));
    assert!(matches!(
        store.queue_latch(EntryId(999), "x", Seen::default(), by),
        Err(StoreError::Queue(QueueRefusal::UnknownEntry(EntryId(999))))
    ));
    let e_drop = store
        .enqueue(
            &NewEntry {
                payload: "{}",
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:10Z",
        )
        .unwrap();
    server
        .db
        .lock()
        .unwrap()
        .queue_entries
        .get_mut(&e_drop.0)
        .unwrap()
        .2 = "dropped".into();
    assert!(matches!(
        store.queue_latch(e_drop, "x", Seen::default(), by),
        Err(StoreError::Queue(QueueRefusal::Dropped(id))) if id == e_drop
    ));

    verify_pg_lift_unstorable_and_pending_noop(store, &server.config());
}

fn verify_pg_lift_unstorable_and_pending_noop(store: &PgStore, config: &PgConfig) {
    use brokkr_store::{NewLiftGrant, QueueRefusal};
    // 6. Item 9 (PG): grant_lifts fails closed with LiftUnstorable; pending markers are no-ops.
    let now = brokkr_store::ports::OffsetDateTime::from_unix_timestamp(1_796_515_800).unwrap();
    let grant = NewLiftGrant {
        command_id: "c1",
        run_id: "pg-ok-run",
        effect_id: "fx-2",
        site: "held-s",
        rounds: 1,
        probe: "p1",
        provider: "openai",
        route: "responses",
        until_at: now,
        operator: "op",
        reason: "why",
    };
    assert!(matches!(
        store.grant_lifts(&[grant], now),
        Err(StoreError::Queue(QueueRefusal::LiftUnstorable))
    ));
    let split = PgCoordinationStore::connect(config).unwrap();
    for coord in [store as &dyn CoordinationStore, &split] {
        assert!(matches!(
            coord.mark_lift_handled("pg-ok-run", "c1"),
            Err(StoreError::Queue(QueueRefusal::LiftUnstorable))
        ));
        assert!(!coord.is_lift_handled("pg-ok-run", "c1").unwrap());
    }
    store.mark_cooldown_pending("pg-ok-run", 1).unwrap();
    store.clear_cooldown_pending("pg-ok-run", 1).unwrap();
    assert!(store.pending_cooldown_runs().unwrap().is_empty());
}

#[test]
fn pg_schema_v3_migrates_cleanly_to_current_and_refuses_read_only_before_upgrade() {
    use crate::PgError;
    let srv = MockPgServer::start();
    {
        let mut db = srv.db.lock().unwrap();
        // Simulate a v0.17.0 schema v3 database lacking v4 additive columns.
        db.schema_meta.insert("event_log".into(), 3);
        db.schema_meta.insert("projection".into(), 3);
        db.schema_meta.insert("coordination".into(), 3);
        db.omit_columns
            .insert(("brokkr_provider_cooldowns".into(), "held".into()));
        db.omit_columns
            .insert(("brokkr_provider_cooldowns".into(), "max_seconds".into()));
        db.omit_columns
            .insert(("brokkr_runs".into(), "claim_lease".into()));
        db.omit_columns
            .insert(("brokkr_queue_entries".into(), "spawned_at".into()));
    }

    // Strict read-only open against an un-upgraded v3 store fails closed without executing DDL.
    let ro_err = PgStore::connect_read_only(&srv.config()).err().unwrap();
    assert!(
        matches!(ro_err, PgError::IncompatibleSchema(_)),
        "read-only open on v3 must refuse with IncompatibleSchema, got: {ro_err:?}"
    );
    assert_eq!(
        srv.db.lock().unwrap().schema_meta.get("coordination"),
        Some(&3)
    );

    // Read-write open migrates all components through the current version.
    let store = PgStore::connect(&srv.config()).unwrap();
    {
        let db = srv.db.lock().unwrap();
        let expected = crate::schema::CURRENT_SCHEMA_VERSION;
        assert_eq!(db.schema_meta.get("event_log"), Some(&expected));
        assert_eq!(db.schema_meta.get("projection"), Some(&expected));
        assert_eq!(db.schema_meta.get("coordination"), Some(&expected));
        assert!(db.omit_columns.is_empty());
    }

    // Subsequent read-only and read-write opens both succeed cleanly.
    drop(store);
    let _ro_ok = PgStore::connect_read_only(&srv.config()).unwrap();
    let _rw_ok = PgStore::connect(&srv.config()).unwrap();
}

#[test]
fn pg_repin_releases_latched_entry_and_admits_claim() {
    use brokkr_store::ports::{ClaimRequest, Judgement};
    use brokkr_store::{Attribution, Seen};
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();

    let id = store
        .enqueue(
            &NewEntry {
                payload: r#"{"v":1}"#,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    assert!(!store.queue_entry_spawned(id).unwrap());
    assert_eq!(store.queue_entry_claim_lease(id).unwrap(), None);

    // Latch entry -> claim_next skips it -> stale seen refuses -> repin releases and admits claim!
    let by = Attribution {
        operator: "disp",
        reason: "realm drift",
    };
    store
        .queue_latch(id, r#"{"realm":"r"}"#, Seen::default(), by)
        .unwrap();
    let gen = store.dispatch_hold(42).unwrap();
    let ask = ClaimRequest {
        worker: "dispatch-42-uuid",
        generation: gen,
        now: "2026-12-06T00:00:02Z",
    };
    assert!(matches!(
        store.claim_next(&ask, &mut |_| Judgement::Admit).unwrap(),
        ClaimOutcome::Empty
    ));
    let stale_repin = store.queue_repin(id, r#"{"v":2}"#, Seen::default(), by);
    assert!(matches!(
        stale_repin,
        Err(StoreError::Queue(QueueRefusal::LatchMoved {
            entry,
            standing: Some(ref latch),
        })) if entry == id && latch.finding == r#"{"realm":"r"}"#
    ));

    let latched = store.queue_entry(id).unwrap();
    assert!(latched.latch.is_some());
    store
        .queue_repin(id, r#"{"v":2}"#, latched.seen(), by)
        .unwrap();
    let repinned = store.queue_entry(id).unwrap();
    assert!(repinned.latch.is_none());
    assert_eq!(repinned.payload, r#"{"v":2}"#);

    let claimed = store.claim_next(&ask, &mut |_| Judgement::Admit).unwrap();
    assert!(matches!(claimed, ClaimOutcome::Claimed(ref c) if c.id == id));
    assert_pg_claim_lease_provenance_and_spawn(&store, id, gen);
}

fn assert_pg_claim_lease_provenance_and_spawn(store: &PgStore, id: EntryId, gen: Generation) {
    use brokkr_store::ports::EventLog;
    let expected_lease = brokkr_store::ports::lease_text("dispatch-42-uuid", gen);
    assert_eq!(
        store.queue_entry_claim_lease(id).unwrap(),
        Some((expected_lease.clone(), gen))
    );

    // Fenced start records claim_lease on brokkr_runs; imported run leaves claim_lease NULL.
    let manifest = json!({"engine": "0.17.0", "feature": "pg-prov"});
    let e_local = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "pg-prov", "manifest": manifest}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:03Z",
    }
    .seal("pg-local-run", 1, "ev-local-1".into(), ZERO_HASH);
    store
        .create_run_with_events_fenced(
            "pg-local-run",
            &manifest,
            &[e_local],
            brokkr_store::ports::ClaimLease {
                entry: id,
                worker: "dispatch-42-uuid",
                generation: gen,
            },
        )
        .unwrap();
    assert_eq!(
        store.run_claim_lease("pg-local-run").unwrap(),
        Some(expected_lease.clone())
    );
    let e_imp = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "pg-prov", "manifest": manifest}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:03Z",
    }
    .seal("pg-imported-run", 1, "ev-imp-1".into(), ZERO_HASH);
    store
        .import_run_stream("pg-imported-run", &manifest, &[e_imp])
        .unwrap();
    assert_eq!(store.run_claim_lease("pg-imported-run").unwrap(), None);
    assert_eq!(
        store.find_run_by_claim_lease(&expected_lease).unwrap(),
        ["pg-local-run"]
    );
    assert!(matches!(
        store.run_claim_lease("pg-missing-run"),
        Err(StoreError::RunNotFound(_))
    ));

    // Unlinked entry refuses queue_spawn_port; linked entry records spawned_at idempotently.
    assert!(matches!(
        store.queue_spawn_port(id, "dispatch-42-uuid", gen, "spawn"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == gen
    ));
    store
        .queue_link_port(id, "dispatch-42-uuid", gen, "pg-local-run", "linked")
        .unwrap();
    assert!(!store.queue_entry_spawned(id).unwrap());
    assert_eq!(
        store.list_active_queue().unwrap(),
        store.list_queue().unwrap()
    );
    store
        .queue_spawn_port(id, "dispatch-42-uuid", gen, "spawned")
        .unwrap();
    assert!(store.queue_entry_spawned(id).unwrap());
    assert_eq!(store.list_active_queue().unwrap(), []);
    store
        .queue_spawn_port(id, "dispatch-42-uuid", gen, "spawned-again")
        .unwrap();
    assert!(store.queue_entry_spawned(id).unwrap());
}

fn enqueue_parity_entry(store: &PgStore, payload: &str, priority: i64, now: &str) -> EntryId {
    store
        .enqueue(
            &NewEntry {
                payload,
                priority,
                waits: &[],
            },
            now,
        )
        .unwrap()
}

fn pg_entry_fixture(payload: &str, priority: i64) -> (MockPgServer, PgStore, EntryId) {
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let id = enqueue_parity_entry(&store, payload, priority, "2026-12-06T00:00:00Z");
    (server, store, id)
}

#[test]
fn pg_queue_refuses_empty_run_links_and_spawn_marks() {
    use brokkr_store::ports::EntryPin;

    let (srv, store, id) = pg_entry_fixture("{}", 1);
    let generation = store.dispatch_hold(101).unwrap();
    let worker = "w-live";
    let claim = claim_admitting(&store, worker, "2026-12-06T00:00:01Z").unwrap();
    assert!(matches!(claim, ClaimOutcome::Claimed(entry) if entry.id == id));
    for result in [
        store.queue_link_port(id, worker, generation, "", "link"),
        store.queue_reconcile_link(id, worker, generation, "", "reconcile"),
    ] {
        assert!(matches!(result, Err(StoreError::RunIdUnnameable(run)) if run.is_empty()));
    }
    assert_eq!(store.queue_entry(id).unwrap().state, EntryState::Launching);

    // A legacy claimed row with an empty link still represents a launch.
    {
        let mut db = srv.db.lock().unwrap();
        let row = db.queue_entries.get_mut(&id.0).unwrap();
        row.2 = "claimed".into();
        row.5 = Some(String::new());
    }
    let pin = EntryPin::Claimed(String::new());
    for pin in [None, Some(&pin)] {
        assert!(matches!(
            store.queue_spawn_port_pinned(id, worker, generation, "spawn", pin),
            Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == generation
        ));
    }
    assert!(!store.queue_entry_spawned(id).unwrap());

    let old_lease = brokkr_store::ports::lease_text(worker, generation);
    let next = store.dispatch_hold(102).unwrap();
    for pin in [None, Some(&pin)] {
        assert!(matches!(
            store.queue_adopt_port_pinned(id, "w-next", next, &old_lease, "adopt", pin),
            Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == next
        ));
    }
    assert_eq!(
        store.queue_entry_claim_lease(id).unwrap(),
        Some((old_lease, generation))
    );
}

#[test]
fn b6_item5_pg_queue_spawn_port_fences_worker_and_generation() {
    use brokkr_store::ports::{ClaimRequest, Judgement};
    let (_server, store, id) = pg_entry_fixture(r#"{"v":1}"#, 1);
    let g1 = store.dispatch_hold(101).unwrap();
    let ask = ClaimRequest {
        worker: "w-live",
        generation: g1,
        now: "2026-12-06T00:00:01Z",
    };
    let ClaimOutcome::Claimed(claimed) = store.claim_next(&ask, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected claim");
    };
    assert_eq!(claimed.id, id);
    store
        .queue_link_port(id, "w-live", g1, "run-spawn-fence", "linked")
        .unwrap();

    // Stale worker is refused and leaves spawned_at NULL.
    let stale_worker = store.queue_spawn_port(id, "w-stale", g1, "stale worker");
    assert!(
        matches!(stale_worker, Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g1),
        "expected Superseded for stale worker, got {stale_worker:?}"
    );
    assert!(!store.queue_entry_spawned(id).unwrap());

    // Stale generation is refused and leaves spawned_at NULL.
    let stale_gen = Generation(g1.0 + 7);
    let wrong_gen = store.queue_spawn_port(id, "w-live", stale_gen, "stale gen");
    assert!(
        matches!(wrong_gen, Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == stale_gen),
        "expected Superseded for stale gen, got {wrong_gen:?}"
    );
    assert!(!store.queue_entry_spawned(id).unwrap());

    // Exact (worker, generation) succeeds and marks spawned_at.
    store
        .queue_spawn_port(id, "w-live", g1, "spawned by owner")
        .unwrap();
    assert!(store.queue_entry_spawned(id).unwrap());
}

#[test]
fn b6_item7_pg_queue_repin_persists_audit_attribution_and_released_latch() {
    use brokkr_store::Attribution;
    let (server, store, id) = pg_entry_fixture(r#"{"pin":"P1"}"#, 5);
    let initial = store.queue_entry(id).unwrap();
    assert_eq!(initial.seen().pin(), None);

    let drift_finding = "realm 'prod' moved from sha-1 to sha-2";
    store
        .queue_latch(
            id,
            drift_finding,
            initial.seen(),
            Attribution {
                operator: "dispatch-1",
                reason: "realm drift",
            },
        )
        .unwrap();
    let latched = store.queue_entry(id).unwrap();
    assert_eq!(
        latched.latch.as_ref().map(|l| l.finding.as_str()),
        Some(drift_finding)
    );

    // Repin with operator attribution + reason releases active latch without deleting history.
    store
        .queue_repin(
            id,
            r#"{"pin":"P2"}"#,
            latched.seen(),
            Attribution {
                operator: "alice",
                reason: "reviewed realm diff",
            },
        )
        .unwrap();

    let repinned = store.queue_entry(id).unwrap();
    assert!(repinned.latch.is_none());
    assert_eq!(repinned.payload, r#"{"pin":"P2"}"#);
    assert!(repinned.seen().pin().is_some());

    // Round-trip verification of durable audit records in MockDb.
    let db = server.db.lock().unwrap();
    assert_eq!(db.queue_repins.len(), 1);
    let repin_row = db.queue_repins.values().next().unwrap();
    assert_eq!(repin_row.0, id.0);
    assert_eq!(repin_row.1, r#"{"pin":"P2"}"#);
    assert_eq!(repin_row.2, "alice");
    assert_eq!(repin_row.3, "reviewed realm diff");
    assert!(!repin_row.4.is_empty());

    assert_eq!(
        db.queue_latches.len(),
        1,
        "latch history must not be deleted"
    );
    let latch_row = db.queue_latches.values().next().unwrap();
    assert_eq!(latch_row.0, id.0);
    assert_eq!(latch_row.1, drift_finding);
    assert_eq!(latch_row.5.as_deref(), Some("alice"));
    assert_eq!(latch_row.6.as_deref(), Some("reviewed realm diff"));
    assert!(latch_row.7.as_deref().is_some_and(|ts| !ts.is_empty()));
    drop(db);

    assert_pg_repin_pin_fencing(&store, id, initial.seen(), repinned.seen().pin());
}

fn assert_pg_repin_pin_fencing(
    store: &PgStore,
    id: EntryId,
    initial_seen: brokkr_store::Seen,
    expected_pin: Option<i64>,
) {
    use brokkr_store::ports::{ClaimRequest, Judgement};
    use brokkr_store::Attribution;
    // Pin fencing: stale pre-repin Seen refuses latching stale P1 drift over P2.
    let stale_latch = store.queue_latch(
        id,
        "stale P1 drift",
        initial_seen,
        Attribution {
            operator: "dispatch-stale",
            reason: "stale drift",
        },
    );
    assert!(
        matches!(stale_latch, Err(StoreError::Queue(QueueRefusal::Unmeasured { entry })) if entry == id),
        "expected Unmeasured on stale pin latch, got {stale_latch:?}"
    );
    let stale_repin = store.queue_repin(
        id,
        r#"{"pin":"P3"}"#,
        initial_seen,
        Attribution {
            operator: "bob",
            reason: "stale repin",
        },
    );
    assert!(
        matches!(stale_repin, Err(StoreError::Queue(QueueRefusal::PinMoved { entry })) if entry == id),
        "expected PinMoved on stale pin repin, got {stale_repin:?}"
    );
    let gen = store.dispatch_hold(202).unwrap();
    let mut saw_pin = None;
    let ask = ClaimRequest {
        worker: "w-pin",
        generation: gen,
        now: "2026-12-06T00:00:05Z",
    };
    let outcome = store
        .claim_next(&ask, &mut |cand| {
            saw_pin = cand.seen.pin();
            Judgement::Defer
        })
        .unwrap();
    assert!(matches!(outcome, ClaimOutcome::Deferred { judged: 1 }));
    assert_eq!(saw_pin, expected_pin);
}

#[test]
fn b7_item1_pg_spawn_fence_prelink_reconcile_and_postlink_adopt() {
    use brokkr_store::ports::{ClaimRequest, Judgement};
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let e1 = enqueue_parity_entry(&store, r#"{"v":1}"#, 10, "2026-12-06T00:00:00Z");
    let e2 = enqueue_parity_entry(&store, r#"{"v":2}"#, 5, "2026-12-06T00:00:01Z");

    // D1 (g1) claims e1 and crashes pre-link; D2 (g2) pre-link reconciles e1.
    let g1 = store.dispatch_hold(101).unwrap();
    let ask1 = ClaimRequest {
        worker: "D1",
        generation: g1,
        now: "2026-12-06T00:00:02Z",
    };
    let ClaimOutcome::Claimed(c1) = store.claim_next(&ask1, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e1 claimed");
    };
    assert_eq!(c1.id, e1);

    let g2 = store.dispatch_hold(202).unwrap();
    assert!(g2.0 > g1.0);
    // Stale earlier generation g1 cannot pre-link reconcile after g2 holds dispatch.
    assert!(matches!(
        store.queue_reconcile_link(e1, "D1", g1, "run-stale", "stale"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g1
    ));
    store
        .queue_reconcile_link(e1, "D2", g2, "run-e1", "pre-link reconcile")
        .unwrap();
    assert_eq!(store.queue_entry_claim_generation(e1).unwrap(), Some(g2));
    assert_eq!(
        store.queue_entry_claim_lease(e1).unwrap(),
        Some((format!("{}:D2", g2.0), g2))
    );
    // Stale earlier generation (g1 < g2) and wrong worker at g2 are both refused.
    assert!(matches!(
        store.queue_spawn_port(e1, "D1", g1, "stale gen"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g1
    ));
    assert!(matches!(
        store.queue_spawn_port(e1, "D-wrong", g2, "wrong worker"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g2
    ));
    assert!(!store.queue_entry_spawned(e1).unwrap());
    store.queue_spawn_port(e1, "D2", g2, "spawned D2").unwrap();
    assert!(store.queue_entry_spawned(e1).unwrap());

    // D2 (g2) claims + links e2, crashes before spawn; D3 (g3) post-link adopts e2.
    let ask2 = ClaimRequest {
        worker: "D2",
        generation: g2,
        now: "2026-12-06T00:00:03Z",
    };
    let ClaimOutcome::Claimed(c2) = store.claim_next(&ask2, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e2 claimed");
    };
    assert_eq!(c2.id, e2);
    assert!(matches!(
        store.queue_reconcile_reclaim(e2, "D1", g1, "stale reclaim"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g1
    ));
    assert!(store.claim_lease_stands(e2, "D2", g2).unwrap());
    store
        .queue_link_port(e2, "D2", g2, "run-e2", "linked by D2")
        .unwrap();

    let old_lease = format!("{}:D2", g2.0);
    let unregistered = Generation(g2.0 + 1);
    assert!(matches!(
        store.queue_adopt_port(e2, "D3", unregistered, &old_lease, "no holder"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == unregistered
    ));
    assert_eq!(store.queue_entry_claim_generation(e2).unwrap(), Some(g2));
    let g3 = store.dispatch_hold(303).unwrap();
    let queries_before = server.db.lock().unwrap().queries.len();
    assert!(matches!(
        store.queue_adopt_port(e2, "D3", g3, "missing-generation", "bad lease"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g3
    ));
    assert_eq!(server.db.lock().unwrap().queries.len(), queries_before);
    // Stale D2 (g2 < g3) is refused before adoption even while claimed_by is still 2:D2.
    assert!(matches!(
        store.queue_spawn_port(e2, "D2", g2, "stale D2"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g2
    ));
    assert!(matches!(
        store.queue_adopt_port(e2, "D3", g3, "1:D1", "wrong expected lease"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g3
    ));
    store
        .queue_adopt_port(e2, "D3", g3, &old_lease, "adopt unspawned")
        .unwrap();
    assert_eq!(store.queue_entry_claim_generation(e2).unwrap(), Some(g3));
    assert_eq!(
        store.queue_entry_claim_lease(e2).unwrap(),
        Some((format!("{}:D3", g3.0), g3))
    );
    store.queue_spawn_port(e2, "D3", g3, "spawned D3").unwrap();
    assert!(store.queue_entry_spawned(e2).unwrap());
    let g4 = store.dispatch_hold(404).unwrap();
    let d3_lease = format!("{}:D3", g3.0);
    assert!(matches!(
        store.queue_adopt_port(e2, "D4", g4, &d3_lease, "already spawned"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g4
    ));
}

#[test]
fn b7_item4_pg_claim_next_commits_realm_drift_latch_before_returning_deferred() {
    use brokkr_store::ports::{ClaimRequest, Judgement};
    let (_server, store, id) = pg_entry_fixture(r#"{"v":1}"#, 1);
    let g1 = store.dispatch_hold(10).unwrap();
    let ask = ClaimRequest {
        worker: "D1",
        generation: g1,
        now: "2026-12-06T00:00:01Z",
    };
    let outcome = store
        .claim_next(&ask, &mut |_| Judgement::Latch("pg-drifted".into()))
        .unwrap();
    assert_eq!(outcome, ClaimOutcome::Deferred { judged: 1 });
    let entry = store.queue_entry(id).unwrap();
    assert_eq!(
        entry.latch.as_ref().map(|l| l.finding.as_str()),
        Some("pg-drifted"),
        "PG realm-drift latch must already be durable when claim_next returns Deferred"
    );
}

#[test]
fn b7_item5_pg_list_queue_and_queue_entry_read_single_snapshot_pin_and_payload() {
    use brokkr_store::Attribution;
    let (server, store, id) = pg_entry_fixture(r#"{"pin":"P1"}"#, 5);
    let seen_p1 = store.queue_entry(id).unwrap().seen();
    store
        .queue_latch(
            id,
            "drifted",
            seen_p1,
            Attribution {
                operator: "disp",
                reason: "drift",
            },
        )
        .unwrap();

    // Clear query log and execute list_queue + queue_entry: each MUST start a
    // REPEATABLE READ READ ONLY transaction and read payload + pin + latch in
    // ONE SQL query (zero separate repin/latch reads that could tear under
    // READ COMMITTED).
    server.db.lock().unwrap().queries.clear();
    let listed = store.list_queue().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].payload, r#"{"pin":"P1"}"#);
    assert_eq!(listed[0].seen().pin(), None);
    assert_eq!(
        listed[0].latch.as_ref().map(|l| l.finding.as_str()),
        Some("drifted")
    );
    let single = store.queue_entry(id).unwrap();
    assert_eq!(single.payload, r#"{"pin":"P1"}"#);
    assert_eq!(single.seen().pin(), None);
    assert_eq!(
        single.latch.as_ref().map(|l| l.finding.as_str()),
        Some("drifted")
    );
    let queries = server.db.lock().unwrap().queries.clone();
    let rr_count = queries
        .iter()
        .filter(|q| q.as_str() == "BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .count();
    assert_eq!(
        rr_count, 2,
        "both list_queue and queue_entry must use REPEATABLE READ READ ONLY"
    );
    assert!(
        !queries
            .iter()
            .any(|q| q == "SELECT entry_id, MAX(seq) FROM brokkr_queue_repins GROUP BY entry_id"),
        "list_queue must not issue a separate pin query"
    );
    assert!(
        !queries
            .iter()
            .any(|q| q == "SELECT MAX(seq) FROM brokkr_queue_repins WHERE entry_id = $1::bigint"),
        "queue_entry must not issue a separate pin query"
    );

    // Repin to P2 and verify payload + new pin seq + released latch come back consistently.
    store
        .queue_repin(
            id,
            r#"{"pin":"P2"}"#,
            single.seen(),
            Attribution {
                operator: "op",
                reason: "repin to P2",
            },
        )
        .unwrap();
    let after = store.queue_entry(id).unwrap();
    assert_eq!(after.payload, r#"{"pin":"P2"}"#);
    assert_eq!(after.seen().pin(), Some(1));
    assert!(after.latch.is_none());
}

#[test]
fn pg_fenced_append_checked_never_checks_cooldown_append_lock() {
    use brokkr_store::ports::CooldownLockCheck;

    let srv = MockPgServer::start();
    let cfg = srv.config();
    let store = PgStore::connect(&cfg).unwrap();
    let now = brokkr_store::ports::OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let env = NewEvent {
        event_type: EventType::EffectStarted,
        payload: json!({"effect_id": "fx-1"}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:00Z",
    }
    .seal("run-pg-fence", 1, "ev-1".into(), ZERO_HASH);

    let dyn_journal = PgStore::connect(&srv.config()).unwrap().into_dyn_journal();
    let mut lock_checks = 0usize;
    let mut missing_lock = || {
        lock_checks += 1;
        Err(StoreError::Io(std::io::Error::other("cooldown lock lost")))
    };
    for backend in [
        &store as &dyn CoordinationStore,
        dyn_journal.coordination().as_ref(),
    ] {
        let passed = backend
            .append_clear_fenced_checked(
                "run-pg-fence",
                &[("anthropic", "messages")],
                now,
                &mut |_, _| Ok(Vec::new()),
                CooldownLockCheck::Callback(&mut missing_lock),
                &mut || Ok(env.clone()),
            )
            .unwrap();
        assert_eq!(passed.seq, 1);
        assert_eq!(
            backend
                .sync_pending_cooldowns_checked(
                    None,
                    &mut |_, _| Ok(Vec::new()),
                    CooldownLockCheck::Callback(&mut missing_lock)
                )
                .unwrap(),
            0
        );
    }
    assert_eq!(lock_checks, 0);
}

#[test]
fn pg_rebuild_from_checked_checks_projected_and_log_runs_inside_tx() {
    use brokkr_store::ports::{EventLog, ProjectionStore, RebuildCheck};

    let srv = MockPgServer::start();
    let cfg = srv.config();
    let store = PgStore::connect(&cfg).unwrap();
    let proj = crate::PgProjectionStore::connect(&cfg).unwrap();
    let mf = sample_manifest("pg-rebuild");
    let make_started = |run_id: &str| {
        NewEvent {
            event_type: EventType::RunStarted,
            payload: json!({"feature": "pg-rebuild", "manifest": mf}),
            causation_id: None,
            attempt_id: None,
            ts: "2026-12-10T00:00:01Z",
        }
        .seal(run_id, 1, format!("ev-{run_id}"), ZERO_HASH)
    };
    let ev_a = make_started("run-a");
    let ev_b = make_started("run-b");

    // Seed run-b in the event log and run-a in projections only.
    store
        .create_run_with_events("run-b", &mf, std::slice::from_ref(&ev_b))
        .unwrap();
    proj.apply_envelopes("run-a", Some(&mf), std::slice::from_ref(&ev_a))
        .unwrap();

    // Refusing existing projected run-a rolls back without deleting run-a.
    let err = store
        .rebuild_from_checked(
            &store,
            RebuildCheck::Callback(&mut |run_id| {
                if run_id == "run-a" {
                    Err(StoreError::UnknownHead { seq: 47 })
                } else {
                    Ok(())
                }
            }),
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::UnknownHead { seq: 47 }));
    assert_eq!(proj.list_runs().unwrap()[0].0, "run-a");

    // Refusing log run-b also rolls back without deleting run-a.
    let err = proj
        .rebuild_from_checked(
            &store,
            RebuildCheck::Callback(&mut |run_id| {
                if run_id == "run-b" {
                    Err(StoreError::UnknownHead { seq: 48 })
                } else {
                    Ok(())
                }
            }),
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::UnknownHead { seq: 48 }));
    assert_eq!(proj.list_runs().unwrap()[0].0, "run-a");

    // Allowing all rebuilds cleanly.
    assert_eq!(
        proj.rebuild_from_checked(&store, RebuildCheck::LostRuns(&Default::default()))
            .unwrap(),
        1
    );
    assert_eq!(proj.list_runs().unwrap()[0].0, "run-b");
}

#[test]
fn pg_rebuild_checks_a_run_present_only_in_projected_events() {
    use crate::test_support::sealed_env;
    use brokkr_store::ports::{ProjectionStore, RebuildCheck};

    let srv = MockPgServer::start();
    let cfg = srv.config();
    let store = PgStore::connect(&cfg).unwrap();
    let manifest = sample_manifest("pg-rebuild");
    let event = sealed_env(
        "run-a",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "pg-rebuild", "manifest": manifest}),
        "2026-12-10T00:00:00Z",
    );
    store
        .apply_envelopes("run-a", Some(&manifest), &[event])
        .unwrap();
    srv.db.lock().unwrap().proj_runs.remove("run-a").unwrap();

    let mut checked = Vec::new();
    let err = store
        .rebuild_from_checked(
            &store,
            RebuildCheck::Callback(&mut |id| {
                checked.push(id.to_owned());
                Err(StoreError::UnknownHead { seq: 47 })
            }),
        )
        .unwrap_err();
    assert_eq!(checked, ["run-a"]);
    assert!(matches!(err, StoreError::UnknownHead { seq: 47 }));
    assert_eq!(
        srv.db.lock().unwrap().proj_events.keys().next(),
        Some(&("run-a".to_string(), 1))
    );
}

pub(crate) fn assert_responses_cooling(store: &PgStore) {
    assert!(store
        .active_cooldowns("2026-12-10T00:00:02Z")
        .unwrap()
        .iter()
        .any(|c| c.provider == "openai" && c.route == "responses"));
}

pub(crate) fn seed_fenced_wait_pair(
    log: &dyn brokkr_store::ports::EventLog,
    run_id: &str,
    provider: &str,
    route: &str,
) -> (
    brokkr_core::envelope::EventEnvelope,
    brokkr_core::envelope::EventEnvelope,
) {
    use crate::test_support::sealed_env;

    let mf = sample_manifest("pg-same-route");
    let started = sealed_env(
        run_id,
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "pg-same-route", "manifest": mf}),
        "2026-12-10T00:00:00Z",
    );
    log.create_run_with_events(run_id, &mf, std::slice::from_ref(&started))
        .unwrap();
    let wait = sealed_env(
        run_id,
        2,
        &started.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-1",
            "error": "rate limited",
            "waits": [{
                "provider": provider,
                "route": route,
                "until": "2027-01-16T00:00:00Z",
                "words": "limited",
                "retry_after_seconds": 30,
                "seconds": 30,
                "rounds": 1
            }]
        }),
        "2026-12-10T00:00:01Z",
    );
    (started, wait)
}

#[test]
fn pg_fenced_append_on_wait_route_avoids_self_deadlock_and_distinguishes_locks() {
    use crate::test_support::route_advisory_key;
    use brokkr_store::ports::{CoordinationStore, EventLog};

    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let now = brokkr_store::ports::OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();

    // Same-route wait append on PgStore must not self-deadlock on the route lock.
    let (started_same, wait_same) =
        seed_fenced_wait_pair(&store, "run-same", "openai", "responses");
    srv.db.lock().unwrap().advisory_xact_locks.clear();
    store
        .append_clear_fenced(
            "run-same",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store
                    .append_envelopes(
                        "run-same",
                        (started_same.seq, &started_same.event_hash),
                        std::slice::from_ref(&wait_same),
                    )
                    .map(|()| wait_same.clone())
            },
        )
        .unwrap();
    assert_eq!(
        store.head("run-same").unwrap(),
        (wait_same.seq, wait_same.event_hash)
    );
    assert_responses_cooling(&store);
    let (coord_conn, event_conn, same_locks) = srv.fence_lock_connections();
    assert_eq!(coord_conn, event_conn);
    assert_eq!(
        same_locks,
        vec![
            (coord_conn, route_advisory_key("openai", "responses")),
            (coord_conn, route_advisory_key("openai", "responses")),
        ]
    );

    // Uncovered off-route wait append inside a shared fence refuses with LockProofLost.
    let (started_off, wait_off) = seed_fenced_wait_pair(&store, "run-off", "gemini", "generate");
    srv.db.lock().unwrap().advisory_xact_locks.clear();
    let off_err = store
        .append_clear_fenced(
            "run-off",
            &[("anthropic", "messages")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store
                    .append_envelopes(
                        "run-off",
                        (started_off.seq, &started_off.event_hash),
                        std::slice::from_ref(&wait_off),
                    )
                    .map(|()| wait_off.clone())
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            &off_err,
            StoreError::Io(io)
                if io
                    .get_ref()
                    .and_then(|s| s.downcast_ref::<brokkr_store::ports::LockProofLost>())
                    .is_some()
        ),
        "expected LockProofLost for uncovered route in shared fence, got: {off_err:?}"
    );
    assert_eq!(store.head("run-off").unwrap().0, 1);
}

#[test]
fn pg_into_dyn_journal_and_cross_db_fence_respect_route_lock_target() {
    use crate::test_support::route_advisory_key;
    use brokkr_store::ports::{CoordinationStore, EventLog};

    let now = brokkr_store::ports::OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();

    // PgStore::into_dyn_journal avoids self-deadlock on the fenced route.
    let dyn_srv = MockPgServer::start();
    let dyn_journal = PgStore::connect(&dyn_srv.config())
        .unwrap()
        .into_dyn_journal();
    let (started_dyn, wait_dyn) =
        seed_fenced_wait_pair(dyn_journal.event_log(), "run-dyn", "openai", "responses");
    dyn_srv.db.lock().unwrap().advisory_xact_locks.clear();
    dyn_journal
        .append_clear_fenced("run-dyn", &[("openai", "responses")], now, &mut || {
            dyn_journal
                .event_log()
                .append_envelopes(
                    "run-dyn",
                    (started_dyn.seq, &started_dyn.event_hash),
                    std::slice::from_ref(&wait_dyn),
                )
                .map(|()| wait_dyn.clone())
        })
        .unwrap();
    assert_eq!(
        dyn_journal.event_log().head("run-dyn").unwrap(),
        (wait_dyn.seq, wait_dyn.event_hash)
    );
    let (dyn_coord, dyn_event, dyn_locks) = dyn_srv.fence_lock_connections();
    assert_eq!(dyn_coord, dyn_event);
    assert_eq!(
        dyn_locks,
        vec![
            (dyn_coord, route_advisory_key("openai", "responses")),
            (dyn_coord, route_advisory_key("openai", "responses")),
        ]
    );

    // One split PgStore across two PostgreSQL servers fences via other_srv's
    // route lock and srv's fence epochs without sharing the transaction.
    let srv = MockPgServer::start();
    let other_srv = MockPgServer::start();
    let split_store =
        PgStore::connect_split(&srv.config(), &srv.config(), &other_srv.config()).unwrap();
    let (started_cross, wait_cross) =
        seed_fenced_wait_pair(&split_store, "run-cross", "openai", "responses");
    srv.db.lock().unwrap().advisory_xact_locks.clear();
    other_srv.db.lock().unwrap().advisory_xact_locks.clear();
    split_store
        .append_clear_fenced(
            "run-cross",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                split_store
                    .append_envelopes(
                        "run-cross",
                        (started_cross.seq, &started_cross.event_hash),
                        std::slice::from_ref(&wait_cross),
                    )
                    .map(|()| wait_cross.clone())
            },
        )
        .unwrap();
    let key = route_advisory_key("openai", "responses");
    assert!(srv.db.lock().unwrap().advisory_xact_locks.is_empty());
    assert_eq!(other_srv.db.lock().unwrap().advisory_xact_locks.len(), 1);
    assert_eq!(other_srv.db.lock().unwrap().advisory_xact_locks[0].1, key);
    assert_eq!(split_store.head("run-cross").unwrap().0, 2);

    // Mixing a standalone PgCoordinationStore on another server refuses.
    let other_coord = PgCoordinationStore::connect(&other_srv.config()).unwrap();
    let mixed_err = other_coord
        .append_clear_fenced(
            "run-cross",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || unreachable!("standalone coordination must refuse before callback"),
        )
        .unwrap_err();
    assert!(matches!(
        mixed_err,
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::MixedStoreHandles)
    ));
}

#[test]
fn pg_standalone_coordination_refuses_append_clear_fenced() {
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::EventType;
    use brokkr_store::ports::{CoordinationStore, NewEvent, OffsetDateTime};
    use brokkr_store::{StoreError, TopologyRefusal};
    use serde_json::json;

    let (_srv, _store, coord) = mock_pg_handles();
    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let env = NewEvent {
        event_type: EventType::PhaseEntered,
        payload: json!({"phase": "p"}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:10Z",
    }
    .seal("run-cd", 2, "ev-cd".into(), ZERO_HASH);
    let err = coord
        .append_clear_fenced(
            "run-cd",
            &[("anthropic", "messages")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || Ok(env.clone()),
        )
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles)
    ));
}
