//! Cool-downs, the route fence, probe holds and lifts over HTTP.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::Held;
use brokkr_store::ports::{
    CooldownApply, CoordinationStore, EventLog, NewEvent, OffsetDateTime, SqliteCoordinationStore,
};
use brokkr_store::{CooldownRound, NewLiftGrant, ProbeHold, QueueRefusal, RoundAppend, StoreError};
use serde_json::json;

use super::{http_refusal, journal, next, over_http, parity, split_parity, start, Dyn, Served};
use crate::lock_subject::LockSubject;
use crate::server::{http::Status, Server};
use crate::wire::WireError;
use crate::{HttpStore, HttpStoreError, Scope};

fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).unwrap()
}

/// 2026-12-10T00:00:00Z, before every wait here ends.
pub(super) fn now() -> OffsetDateTime {
    at(1_796_860_800)
}

/// A failed effect that waits on openai/responses until 2027-01-16.
pub(super) fn wait_after(prev: &EventEnvelope) -> EventEnvelope {
    let mut wait = next(
        prev,
        EventType::EffectFailed,
        brokkr_store_pg::test_support::fixtures::rate_limited_wait_payload(),
    );
    wait.attempt_id = Some("att-1".to_string());
    wait.event_hash = wait.compute_hash();
    wait
}

/// Start `run_id` and append its wait, returning the wait.
fn waiting(j: &Dyn<'_>, run_id: &str) -> EventEnvelope {
    let first = start(j, run_id);
    let wait = wait_after(&first);
    j.event_log()
        .append_envelopes(run_id, (1, &first.event_hash), std::slice::from_ref(&wait))
        .unwrap();
    wait
}

fn round(rounds: u64) -> CooldownRound<'static> {
    CooldownRound {
        run_id: "run-cd",
        event_seq: 2,
        site: "",
        provider: "openai",
        route: "responses",
        until_at: at(1_850_000_100),
        reason: "429",
        retry_after_seconds: Some(10),
        rounds,
        seconds: 10,
        ends: None,
    }
}

fn grant(probe: &str) -> NewLiftGrant<'_> {
    NewLiftGrant {
        command_id: "cmd-1",
        run_id: "run-cd",
        effect_id: "fx-1",
        site: "",
        rounds: 1,
        probe,
        provider: "openai",
        route: "responses",
        until_at: at(1_850_000_000),
        operator: "op",
        reason: "quota restored",
    }
}

fn probe_hold(rounds: u64) -> ProbeHold<'static> {
    ProbeHold {
        run_id: "run-cd",
        effect_id: "fx-1",
        attempt_id: "att-p1",
        site: "",
        rounds,
        provider: "openai",
        route: "responses",
        deadline: at(1_850_000_060),
    }
}

#[test]
fn cool_downs_are_derived_read_and_rounded_as_directly() {
    let read = parity(|j: &Dyn<'_>| {
        let c = j.coordination();
        let wait = waiting(j, "run-cd");
        let applied = c
            .apply_cooldowns("run-cd", std::slice::from_ref(&wait))
            .unwrap();
        let counted = c
            .apply_cooldowns_counted("run-cd", std::slice::from_ref(&wait))
            .unwrap();
        let active = c.active_cooldowns("2026-12-10T00:00:00Z").unwrap();
        let rounds = c.cooldown_rounds("run-cd", 2, "").unwrap();
        let appended = c
            .append_round(round(2), Some(Held { max_seconds: 60 }))
            .unwrap();
        let held = c.cooldown_held_rounds("run-cd", 2, "").unwrap();
        c.end_probe(None, false, now()).unwrap();
        c.settle_probe_holds("run-cd", &["att-x".to_string()], now())
            .unwrap();
        (applied, counted, active, rounds, appended, held)
    });
    assert_eq!(read.2.len(), 1);
    assert_eq!(read.2[0].provider, "openai");
    assert_eq!(read.4, RoundAppend::Written);
    assert_eq!(read.5.get(&2), Some(&Held { max_seconds: 60 }));
    let _: CooldownApply = read.1;
}

#[test]
fn pending_markers_are_marked_synced_and_cleared_as_directly() {
    let read = split_parity(|j: &Dyn<'_>| {
        let c = j.coordination();
        waiting(j, "run-cd");
        c.mark_cooldown_pending("run-cd", 5).unwrap();
        c.mark_cooldown_pending_writer("run-cd", 6, "writer-1")
            .unwrap();
        let marked = c.pending_cooldown_runs().unwrap();
        let synced = j.sync_pending_cooldowns().unwrap();
        c.clear_cooldown_pending_writer("run-cd", "writer-1")
            .unwrap();
        let writer_cleared = c.pending_cooldown_runs().unwrap();
        c.clear_cooldown_pending("run-cd", 5).unwrap();
        (
            marked,
            synced,
            writer_cleared,
            c.pending_cooldown_runs().unwrap(),
        )
    });
    assert_eq!(read.0, vec![("run-cd".to_string(), 6)]);
    assert_eq!(read.2, vec![("run-cd".to_string(), 5)]);
    assert_eq!(read.3, Vec::new());
}

#[test]
fn lifts_are_granted_read_and_handled_as_directly() {
    let read = parity(|j: &Dyn<'_>| {
        let c = j.coordination();
        waiting(j, "run-cd");
        let ids = c.grant_lifts(&[grant("probe-1")], now()).unwrap();
        let lifts = c.effect_lifts("run-cd", "fx-1").unwrap();
        let granted = c.is_lift_handled("run-cd", "cmd-1").unwrap();
        let before = c.is_lift_handled("run-cd", "cmd-2").unwrap();
        c.mark_lift_handled("run-cd", "cmd-2").unwrap();
        (
            ids,
            lifts,
            c.lift_high_water().unwrap(),
            (granted, before),
            c.is_lift_handled("run-cd", "cmd-2").unwrap(),
        )
    });
    assert_eq!(read.0.len(), 1);
    assert_eq!(read.1.unconsumed[0].probe, "probe-1");
    assert_eq!((read.3, read.4), ((true, false), true));
}

#[test]
fn an_answered_lift_reads_over_http_as_it_was_answered() {
    let served = Served::start();
    let http = served.client(Scope::Worker);
    let j = journal(&http);
    waiting(&j, "run-cd");
    let granted = http.grant_lifts(&[grant("att-p1")], now()).unwrap();
    let beside = served.beside();
    let grant = beside.effect_lifts("run-cd", "fx-1").unwrap().unconsumed;
    assert_eq!(grant[0].id, granted[0]);
    let hold = probe_hold(1);
    let held = beside.hold_probe(&hold, Some(&grant[0]), now()).unwrap();
    beside.end_probe(Some(held), true, now()).unwrap();
    let lifts = http.effect_lifts("run-cd", "fx-1").unwrap();
    assert_eq!(lifts, beside.effect_lifts("run-cd", "fx-1").unwrap());
    assert_eq!(lifts.answered.len(), 1);
}

#[test]
fn probe_holds_are_refused_over_http() {
    let served = Served::start();
    let http = served.client(Scope::Worker);
    waiting(&journal(&http), "run-cd");
    let hold = probe_hold(2);
    let refused = http.hold_probe(&hold, None, now()).unwrap_err();
    assert!(matches!(
        refused,
        StoreError::Queue(QueueRefusal::ProbeHoldUnstorable(ref unwritten))
            if unwritten.run_id == "run-cd" && unwritten.route == "responses"
    ));
    let beside = served.beside();
    let held = beside.hold_probe(&hold, None, now()).unwrap();
    let err = http.end_probe(Some(held), true, now()).unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::ProbeHoldUnserved)
    ));
    let ending = CooldownRound {
        ends: Some(held.hold()),
        ..round(2)
    };
    let err = http.append_round(ending, None).unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::ProbeHoldUnserved)
    ));
}

/// Append one phase event to `run_id` inside `route`'s fence at `now`.
pub(super) fn fenced_append_route(
    j: &Dyn<'_>,
    run_id: &str,
    route: (&str, &str),
) -> Result<u64, StoreError> {
    let head = j.event_log().head(run_id).unwrap();
    let appended = j.append_clear_fenced(run_id, &[route], now(), &mut || {
        let event = NewEvent {
            event_type: EventType::PhaseEntered,
            payload: json!({"phase": "retry"}),
            causation_id: None,
            attempt_id: None,
            ts: "2026-12-10T00:00:02Z",
        }
        .seal(run_id, head.0 + 1, format!("ev-{run_id}-fenced"), &head.1);
        j.event_log()
            .append_envelopes(run_id, (head.0, &head.1), std::slice::from_ref(&event))
            .map(|()| event)
    });
    appended.map(|event| event.seq)
}

/// Append one phase event to `run_id` inside the route fence at `now`.
fn fenced_append(j: &Dyn<'_>, run_id: &str) -> Result<u64, StoreError> {
    fenced_append_route(j, run_id, ("openai", "responses"))
}

#[test]
fn a_fenced_append_is_written_when_its_routes_are_clear_and_held_when_not() {
    let read = split_parity(|j: &Dyn<'_>| {
        start(j, "run-ok");
        let clear = fenced_append(j, "run-ok");
        let wait = waiting(j, "run-cd");
        j.coordination()
            .apply_cooldowns("run-cd", std::slice::from_ref(&wait))
            .unwrap();
        let err = fenced_append(j, "run-cd").unwrap_err();
        let StoreError::Queue(held) = err else {
            panic!("expected a route fence refusal, got {err:?}");
        };
        assert_eq!(
            held,
            QueueRefusal::StartHeld(Box::new(brokkr_store::UnwrittenHold {
                run_id: "run-cd".into(),
                provider: "openai".into(),
                route: "responses".into(),
            }))
        );
        (
            clear.unwrap(),
            held,
            j.event_log().head("run-cd").unwrap().0,
        )
    });
    assert_eq!(read.0, 2);
    assert_eq!(read.2, 2);
}

#[test]
fn fenced_wait_with_projection_lag_keeps_the_committed_head_and_reconciles_once() {
    use brokkr_store::ports::Journal;

    let served = Served::split();
    let writer = served.client(Scope::Worker);
    let reader = served.client(Scope::Read);
    let first = start(&journal(&writer), "lag");
    let wait = wait_after(&first);
    // Only the projection write is refused. No route is required to
    // record the wait itself, which carries its own pending marker.
    let j = Journal::new(&writer, &reader, &writer).unwrap();
    let lag = j
        .append_clear_fenced("lag", &[], now(), &mut || {
            j.append_envelopes_if_head("lag", (1, &first.event_hash), std::slice::from_ref(&wait))?;
            Ok(wait.clone())
        })
        .unwrap_err();
    assert!(
        matches!(&lag, StoreError::ProjectionLag { run_id, committed_head: Some(head), source }
        if run_id == "lag" && head.0 == 2 && head.1 == wait.event_hash && matches!(http_refusal(source), Some(HttpStoreError::Forbidden(_)))),
        "{lag:?}"
    );
    assert_eq!(j.head("lag").unwrap(), (2, wait.event_hash));
    assert!(j.list_runs().unwrap().is_empty());
    assert_eq!(
        writer.pending_cooldown_runs().unwrap(),
        vec![("lag".into(), 2)]
    );
    assert_eq!(j.sync_pending_cooldowns().unwrap(), 1);
    assert_eq!(writer.pending_cooldown_runs().unwrap(), Vec::new());
    assert_eq!(j.sync_pending_cooldowns().unwrap(), 0);
    assert_eq!(j.load_verified("lag").unwrap().len(), 2);
}

#[test]
fn a_fenced_append_that_bypasses_the_store_is_refused() {
    over_http(|j: &Dyn<'_>| {
        let first = start(j, "run-b");
        let routes = [("openai", "responses")];
        let err = j
            .append_clear_fenced("run-b", &routes, now(), &mut || Ok(first.clone()))
            .unwrap_err();
        assert!(matches!(
            http_refusal(&err),
            Some(HttpStoreError::FenceUnused(run)) if run == "run-b"
        ));
        let other = start(j, "run-o");
        let err = j
            .append_clear_fenced("run-b", &routes, now(), &mut || {
                let second = next(&other, EventType::PhaseEntered, json!({"phase": "a"}));
                j.event_log()
                    .append_envelopes(
                        "run-o",
                        (1, &other.event_hash),
                        std::slice::from_ref(&second),
                    )
                    .map(|()| second)
            })
            .unwrap_err();
        assert!(matches!(
            http_refusal(&err),
            Some(HttpStoreError::FenceUnused(_))
        ));
        assert_eq!(j.event_log().head("run-o").unwrap().0, 2);
        let err = j
            .append_clear_fenced("run-b", &routes, now(), &mut || {
                Err(StoreError::RunNotFound("run-b".to_string()))
            })
            .unwrap_err();
        assert!(matches!(err, StoreError::RunNotFound(_)));
        let err = j
            .append_clear_fenced("run-b", &routes, now(), &mut || {
                j.event_log()
                    .append_envelopes("run-b", (1, &first.event_hash), &[])
                    .map(|()| first.clone())
            })
            .unwrap_err();
        assert!(matches!(
            http_refusal(&err),
            Some(HttpStoreError::Remote { message, .. })
                if *message == format!("io: {}", HttpStoreError::EmptyFence)
        ));
    });
}

fn cooling_split() -> (Served, HttpStore, EventEnvelope) {
    let served = Served::split();
    let http = served.client(Scope::Worker);
    let j = journal(&http);
    let wait = waiting(&j, "run-cd");
    http.apply_cooldowns("run-cd", std::slice::from_ref(&wait))
        .unwrap();
    (served, http, wait)
}

#[test]
fn checked_fence_stays_unused_after_a_caught_server_refusal() {
    use brokkr_store::ports::CooldownLockCheck;
    let (_served, http, _) = cooling_split();
    let run = "refused";
    let first = start(&journal(&http), run);
    let second = next(&first, EventType::PhaseEntered, json!({"phase": "never"}));
    for batch in [std::slice::from_ref(&second), &[]] {
        let err = http
            .append_fenced_checked(
                &http,
                (run, &[("openai", "responses")], now()),
                &mut |_, _| unreachable!(),
                CooldownLockCheck::Available,
                &mut || {
                    let refused = http
                        .append_envelopes(run, (1, &first.event_hash), batch)
                        .unwrap_err();
                    if batch.is_empty() {
                        assert!(
                            matches!(http_refusal(&refused), Some(HttpStoreError::Remote { .. })),
                            "{refused:?}"
                        );
                    } else {
                        assert!(
                            matches!(refused, StoreError::Queue(QueueRefusal::StartHeld(_))),
                            "{refused:?}"
                        );
                    }
                    Ok(first.clone())
                },
            )
            .unwrap_err();
        assert!(
            matches!(http_refusal(&err), Some(HttpStoreError::FenceUnused(id)) if id == run),
            "{err:?}"
        );
    }
    assert_eq!(http.head(run).unwrap(), (1, first.event_hash));
}

fn assert_mixed_log_refused(
    served: &Served,
    coord: &HttpStore,
    log: &dyn EventLog,
    switch_in_callback: bool,
) {
    use brokkr_store::ports::CooldownLockCheck;
    use brokkr_store::TopologyRefusal;

    let run = "mixed";
    let manifest = super::manifest("mixed");
    let first = super::started(run, &manifest);
    log.create_run_with_events(run, &manifest, std::slice::from_ref(&first))
        .unwrap();
    let second = next(&first, EventType::PhaseEntered, json!({"phase": "never"}));
    let active = coord.active_cooldowns("2026-12-10T00:00:00Z").unwrap();
    assert_eq!(active.len(), 1);
    let mut called = false;
    let result = coord.append_fenced_checked(
        if switch_in_callback { coord } else { log },
        (run, &[("openai", "responses")], now()),
        &mut |_, _| unreachable!(),
        CooldownLockCheck::Available,
        &mut || {
            called = true;
            let before = served.requests();
            let result =
                log.append_envelopes(run, (1, &first.event_hash), std::slice::from_ref(&second));
            assert_eq!(served.requests(), before);
            result?;
            Ok(second.clone())
        },
    );
    assert!(
        matches!(
            result,
            Err(StoreError::UnsupportedTopology(
                TopologyRefusal::MixedStoreHandles
            ))
        ),
        "{result:?}"
    );
    assert_eq!(called, switch_in_callback);
    assert_eq!(log.head(run).unwrap(), (1, first.event_hash));
    assert!(log.read_stream(run, 2).unwrap().is_empty());
    assert_eq!(
        coord.active_cooldowns("2026-12-10T00:00:00Z").unwrap(),
        active
    );
}

#[test]
fn checked_fence_refuses_a_filesystem_log_before_append() {
    let (served, http, _) = cooling_split();
    let dir = tempfile::tempdir().unwrap();
    let log = brokkr_store::ports::FsEventLog::open(dir.path().join("runs")).unwrap();
    assert_mixed_log_refused(&served, &http, &log, false);
}

#[test]
fn checked_fence_refuses_a_second_client_of_the_same_server() {
    let (served, http, _) = cooling_split();
    assert_mixed_log_refused(&served, &http, &served.client(Scope::Worker), false);
    let clone = http.clone();
    let shared = Dyn::new(&clone, &http, &http).unwrap();
    let held = fenced_append(&shared, "mixed");
    assert!(matches!(
        held,
        Err(StoreError::Queue(QueueRefusal::StartHeld(_)))
    ));
    assert_eq!(http.head("mixed").unwrap().0, 1);
}

#[test]
fn checked_fence_refuses_switching_clients_inside_the_callback() {
    let (served, http, _) = cooling_split();
    assert_mixed_log_refused(&served, &http, &served.client(Scope::Worker), true);
}

#[test]
fn a_fence_stands_only_for_the_thread_that_stood_it() {
    let (_served, http, _) = cooling_split();
    let j = journal(&http);
    let first = start(&j, "run-t");
    let (entered, fence_stands) = mpsc::channel();
    let (go, appended) = mpsc::channel::<()>();
    thread::scope(|scope| {
        let http = &http;
        let fenced = scope.spawn(move || {
            let routes = [("openai", "responses")];
            http.append_clear_fenced(
                "run-t",
                &routes,
                now(),
                &mut |_, _| Ok(Vec::new()),
                &mut || {
                    entered.send(()).unwrap();
                    appended.recv().unwrap();
                    Err(StoreError::RunNotFound("ended".into()))
                },
            )
        });
        fence_stands.recv().unwrap();
        let second = next(&first, EventType::PhaseEntered, json!({"phase": "a"}));
        let unfenced = http.append_envelopes("run-t", (1, &first.event_hash), &[second]);
        go.send(()).unwrap();
        unfenced.unwrap();
        assert!(matches!(
            fenced.join().unwrap(),
            Err(StoreError::RunNotFound(_))
        ));
    });
    assert_eq!(http.head("run-t").unwrap().0, 2);
}

fn assert_settle_leaves_local_hold_standing(
    http: &crate::HttpStore,
    beside: &brokkr_store::ports::OwnedSqlitePorts,
) {
    waiting(&journal(http), "run-cd");
    let hold = probe_hold(2);
    let held = beside.hold_probe(&hold, None, now()).unwrap();
    let settled = ["att-p1".to_owned()];
    let err = http
        .settle_probe_holds("run-cd", &settled, now())
        .unwrap_err();
    assert!(
        matches!(http_refusal(&err), Some(HttpStoreError::ProbeHoldUnserved)),
        "{err:?}"
    );
    let cooling = beside.active_cooldowns("2026-12-10T00:00:00Z").unwrap();
    assert_eq!(cooling.iter().filter(|row| row.probe).count(), 1);
    beside.end_probe(Some(held), false, now()).unwrap();
    http.settle_probe_holds("run-cd", &settled, now()).unwrap();
    http.check_probe_holds("run-cd", &settled).unwrap();
}

#[test]
fn settling_a_probe_over_http_leaves_the_local_hold_standing() {
    let served = Served::start();
    assert_settle_leaves_local_hold_standing(&served.client(Scope::Worker), &served.beside());
}

#[test]
fn unwinding_a_fenced_append_leaves_the_next_append_unfenced() {
    let (_served, http, wait) = cooling_split();
    let j = journal(&http);
    let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        j.append_clear_fenced("run-cd", &[("openai", "responses")], now(), &mut || {
            panic!("test unwind")
        })
    }));
    assert!(matches!(unwind, Err(panic) if panic.downcast_ref::<&str>() == Some(&"test unwind")));
    let next = next(&wait, EventType::PhaseEntered, json!({"phase": "ordinary"}));
    j.event_log()
        .append_envelopes(
            "run-cd",
            (wait.seq, &wait.event_hash),
            std::slice::from_ref(&next),
        )
        .unwrap();
    assert_eq!(
        j.event_log().head("run-cd").unwrap(),
        (next.seq, next.event_hash)
    );
}

#[test]
fn settling_a_probe_through_two_servers_keeps_probe_hold_unserved_typed() {
    let upstream = Served::start();
    let proxy_server = crate::Server::new(upstream.client(Scope::Admin), super::config()).unwrap();
    let proxy = Served::serving(proxy_server, (), std::path::PathBuf::new(), None);
    assert_settle_leaves_local_hold_standing(&proxy.client(Scope::Worker), &upstream.beside());
}

#[test]
fn filtered_sync_over_http_store_delegates_upstream_and_clears_abandoned_writer_marker() {
    use brokkr_store::ports::EntryPin;
    use brokkr_store::{EntryId, Generation, QueueRefusal, StoreError};

    let upstream = super::Served::split();
    let upstream_client = upstream.client(Scope::Worker);
    let manifest = super::manifest("run-a");
    let ev = super::started("run-a", &manifest);
    upstream_client
        .create_run_with_events("run-a", &manifest, &[ev])
        .unwrap();
    // Abandoned writer marker at target 2 while run-a head is 1 and no live writer exists.
    upstream_client
        .mark_cooldown_pending_writer("run-a", 2, "dead-writer")
        .unwrap();
    assert_eq!(
        upstream_client.pending_cooldown_runs().unwrap(),
        vec![("run-a".to_string(), 2)]
    );

    let outer_server =
        crate::server::Server::new(upstream.client(Scope::Worker), super::config()).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopping = std::sync::Arc::clone(&stop);
    let serving = std::thread::spawn(move || {
        outer_server.serve(&listener, &stopping);
    });
    let outer_client = crate::HttpStore::connect(
        &format!("http://127.0.0.1:{}", addr.port()),
        crate::Token::new(super::secret(Scope::Worker)).unwrap(),
    )
    .unwrap();

    // Hold a lock proof for unrelated run-b so the outer server resolves subjects and calls
    // `sync_pending_cooldowns_for(&["run-a"])` on its backing `HttpStore`.
    let unrelated = outer_client.try_lock_run("run-b").unwrap();
    assert_eq!(journal(&outer_client).sync_pending_cooldowns().unwrap(), 0);

    // Upstream SQLite reconciliation must have cleared the abandoned writer marker on run-a.
    let check = SqliteCoordinationStore::open(&upstream.path).unwrap();
    assert!(
        check.pending_cooldown_runs().unwrap().is_empty(),
        "abandoned-writer marker on run-a must be cleared by upstream SQLite reconciliation"
    );

    // Empty-slice filtered sync short-circuits cleanly; NotClaimed pins refuse cleanly.
    assert_eq!(
        outer_client
            .sync_pending_cooldowns_for(Some(&[]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        0
    );
    assert!(matches!(
        outer_client.queue_adopt_port_pinned(
            EntryId(1),
            "w",
            Generation(1),
            "1:w",
            "r",
            Some(&EntryPin::NotClaimed)
        ),
        Err(StoreError::Queue(QueueRefusal::Superseded(Generation(1))))
    ));
    assert!(matches!(
        outer_client.queue_spawn_port_pinned(
            EntryId(1),
            "w",
            Generation(1),
            "r",
            Some(&EntryPin::NotClaimed)
        ),
        Err(StoreError::Queue(QueueRefusal::Superseded(Generation(1))))
    ));

    drop(unrelated);
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = std::net::TcpStream::connect(addr);
    serving.join().unwrap();
}

fn step_req(entry: i64, worker: &str, gen: i64, reason: &str) -> crate::body::StepReq {
    crate::body::StepReq {
        lease: crate::body::LeaseReq {
            entry,
            worker: worker.into(),
            generation: gen,
        },
        reason: reason.into(),
    }
}

fn adopt_body(
    entry: i64,
    worker: &str,
    gen: i64,
    expected: &str,
    pin: Option<crate::wire::WireEntryPin>,
) -> Vec<u8> {
    serde_json::to_vec(&crate::body::AdoptReq {
        step: step_req(entry, worker, gen, "adopt"),
        expected_lease: expected.into(),
        pin,
    })
    .unwrap()
}

fn spawn_body(
    entry: i64,
    worker: &str,
    gen: i64,
    pin: Option<crate::wire::WireEntryPin>,
) -> Vec<u8> {
    serde_json::to_vec(&crate::body::SpawnReq {
        step: step_req(entry, worker, gen, "spawn"),
        pin,
    })
    .unwrap()
}

fn answer_worker<B: Send>(
    server: &crate::server::Server<B>,
    path: &str,
    locks: Vec<&crate::body::LockProof>,
    body: Vec<u8>,
) -> (crate::server::http::Status, String) {
    super::locks::whole(server.answer_proved(&super::proof::Request {
        path: path.into(),
        token: Some(super::secret(Scope::Worker).into_bytes()),
        locks,
        body,
    }))
}

#[test]
fn chained_sync_pending_carries_checked_run_set_and_refuses_empty_body() {
    use crate::body::{SyncPendingReq, SyncPendingScope};
    use crate::lock_subject::subjects_of;
    use crate::op::Op;

    for scope in [
        SyncPendingScope::Runs(vec!["run-a".into()]),
        SyncPendingScope::CheckLocks(vec!["run-a".into()]),
    ] {
        let scoped = subjects_of(
            Op::SyncPending,
            &serde_json::to_vec(&SyncPendingReq { scope }).unwrap(),
        );
        assert!(
            scoped.covers(&LockSubject::CooldownAppend)
                && scoped.covers(&LockSubject::Run("run-a".into()))
                && !scoped.covers(&LockSubject::Run("run-b".into()))
        );
    }
    for raw in [
        serde_json::to_vec(&SyncPendingReq {
            scope: SyncPendingScope::Runs(Vec::new()),
        })
        .unwrap(),
        serde_json::to_vec(&SyncPendingReq {
            scope: SyncPendingScope::CheckLocks(Vec::new()),
        })
        .unwrap(),
        b"{}".to_vec(),
    ] {
        assert_eq!(subjects_of(Op::SyncPending, &raw), Default::default());
    }

    let upstream = super::Served::split();
    let upstream_client = upstream.client(Scope::Worker);
    for run in ["run-a", "run-b"] {
        let m = super::manifest(run);
        let ev = super::started(run, &m);
        upstream_client
            .create_run_with_events(run, &m, &[ev])
            .unwrap();
    }
    upstream_client
        .mark_cooldown_pending_writer("run-a", 2, "dead-a")
        .unwrap();

    let outer = Server::new(upstream.client(Scope::Worker), super::config()).unwrap();
    let (lost_b, _) =
        outer.insert_checked_lock_for_test(LockSubject::Run("run-b".into()), || false);
    let injected = Arc::new(AtomicBool::new(false));
    let injected_hook = Arc::clone(&injected);
    let upstream_writer = upstream.client(Scope::Worker);
    let (live_a, _) =
        outer.insert_checked_lock_for_test(LockSubject::Run("run-a".into()), move || {
            if !injected_hook.swap(true, Ordering::SeqCst) {
                upstream_writer
                    .mark_cooldown_pending_writer("run-b", 2, "dead-b")
                    .unwrap();
            }
            true
        });

    let (empty_status, _) = answer_worker(
        &outer,
        "/v1/cooldown/sync-pending",
        vec![&lost_b, &live_a],
        b"{}".to_vec(),
    );
    assert_eq!(empty_status, Status::BadRequest);

    let (status, body) = answer_worker(
        &outer,
        "/v1/cooldown/sync-pending",
        vec![&lost_b, &live_a],
        br#"{"scope":"all"}"#.to_vec(),
    );
    assert_eq!((status, body.as_str()), (Status::Ok, "0"));
    assert!(injected.load(Ordering::SeqCst));

    let check = SqliteCoordinationStore::open(&upstream.path).unwrap();
    assert_eq!(
        check.pending_cooldown_runs().unwrap(),
        vec![("run-b".to_string(), 2)],
        "upstream must sync only run-a and leave run-b untouched"
    );
}

#[test]
fn upstream_sync_pending_checks_explicit_run_set_against_proofs() {
    use crate::body::{SyncPendingReq, SyncPendingScope};

    let local = super::Local::new();
    for run in ["run-a", "run-b"] {
        let m = super::manifest(run);
        let ev = super::started(run, &m);
        local.ports.create_run_with_events(run, &m, &[ev]).unwrap();
        local
            .ports
            .mark_cooldown_pending_writer(run, 2, "dead")
            .unwrap();
    }
    let up_srv = Server::new(local.ports, super::config()).unwrap();
    let (lost_a, _) =
        up_srv.insert_checked_lock_for_test(LockSubject::Run("run-a".into()), || false);
    let (lost_b, _) =
        up_srv.insert_checked_lock_for_test(LockSubject::Run("run-b".into()), || false);
    let (live_a, _) =
        up_srv.insert_checked_lock_for_test(LockSubject::Run("run-a".into()), || true);
    let only_a = serde_json::to_vec(&SyncPendingReq {
        scope: SyncPendingScope::Runs(vec!["run-a".into()]),
    })
    .unwrap();

    let (refused_status, refused_body) = answer_worker(
        &up_srv,
        "/v1/cooldown/sync-pending",
        vec![&lost_a],
        only_a.clone(),
    );
    assert_eq!(refused_status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&refused_body).unwrap(),
        WireError::lock_lost()
    );

    let (ok_status, ok_body) = answer_worker(
        &up_srv,
        "/v1/cooldown/sync-pending",
        vec![&lost_b, &live_a],
        only_a,
    );
    assert_eq!((ok_status, ok_body.as_str()), (Status::Ok, "0"));

    let (runs_status, runs_body) = answer_worker(
        &up_srv,
        "/v1/cooldown/pending-runs",
        Vec::new(),
        b"{}".to_vec(),
    );
    assert_eq!(runs_status, Status::Ok);
    assert_eq!(
        serde_json::from_str::<Vec<(String, u64)>>(&runs_body).unwrap(),
        vec![("run-b".to_string(), 2)]
    );
}

fn dispatch_clients() -> (Served, HttpStore, HttpStore, brokkr_store::Generation) {
    let upstream = super::Served::split();
    let client = upstream.client(Scope::Worker);
    let admin = upstream.client(Scope::Admin);
    let gen1 = client.dispatch_hold(42).unwrap();
    (upstream, client, admin, gen1)
}

#[test]
fn chained_pinned_adopt_and_spawn_refuse_concurrent_link_port_upstream() {
    let (upstream, client, admin, gen1) = dispatch_clients();
    let outer = Server::new(upstream.client(Scope::Worker), super::config()).unwrap();
    let expected = WireError::from(StoreError::Queue(QueueRefusal::Superseded(gen1)));
    let (lost_b, _) =
        outer.insert_checked_lock_for_test(LockSubject::Run("run-b".into()), || false);

    let link_on_check = |entry: brokkr_store::EntryId, run_id: &'static str| {
        let linked = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&linked);
        let up = upstream.client(Scope::Worker);
        let (proof, _) = outer.insert_checked_lock_for_test(LockSubject::Dispatch, move || {
            if !flag.swap(true, Ordering::SeqCst) {
                up.queue_link_port(entry, "w1", gen1, run_id, "link")
                    .unwrap();
            }
            true
        });
        (proof, linked)
    };

    let adopt_entry = super::locks_session::claim_launching_on(
        &admin,
        &client,
        gen1,
        "adopt",
        "2026-12-15T00:00:00Z",
    );
    let (disp_adopt, linked_adopt) = link_on_check(adopt_entry, "run-b-adopt");
    let (status, body) = answer_worker(
        &outer,
        "/v1/queue/adopt-port",
        vec![&disp_adopt, &lost_b],
        adopt_body(adopt_entry.0, "w2", gen1.0, "1:w1", None),
    );
    assert_eq!(status, Status::Conflict, "body={body}");
    assert_eq!(serde_json::from_str::<WireError>(&body).unwrap(), expected);
    assert!(linked_adopt.load(Ordering::SeqCst));

    let spawn_entry = super::locks_session::claim_launching_on(
        &admin,
        &client,
        gen1,
        "spawn",
        "2026-12-15T00:00:01Z",
    );
    let (disp_spawn, linked_spawn) = link_on_check(spawn_entry, "run-b-spawn");
    let (status, body) = answer_worker(
        &outer,
        "/v1/queue/spawn-port",
        vec![&disp_spawn, &lost_b],
        spawn_body(spawn_entry.0, "w1", gen1.0, None),
    );
    assert_eq!(status, Status::Conflict, "body={body}");
    assert_eq!(serde_json::from_str::<WireError>(&body).unwrap(), expected);
    assert!(linked_spawn.load(Ordering::SeqCst));

    let check = SqliteCoordinationStore::open(&upstream.path).unwrap();
    assert_eq!(
        check.queue_entry_claim_lease(adopt_entry).unwrap(),
        Some(("1:w1".to_string(), gen1))
    );
    assert!(!check.queue_entry_spawned(spawn_entry).unwrap());
}

#[test]
fn http_pinned_adopt_and_spawn_forward_claimed_pin_and_refuse_wrong_run() {
    use crate::wire::WireEntryPin;
    use brokkr_store::ports::EntryPin;

    let (upstream, client, admin, gen1) = dispatch_clients();
    let adopt_entry = super::locks_session::claim_launching_on(
        &admin,
        &client,
        gen1,
        "adopt",
        "2026-12-15T00:00:00Z",
    );
    client
        .queue_link_port(adopt_entry, "w1", gen1, "run-b-adopt", "link")
        .unwrap();
    let spawn_entry = super::locks_session::claim_launching_on(
        &admin,
        &client,
        gen1,
        "spawn",
        "2026-12-15T00:00:01Z",
    );
    client
        .queue_link_port(spawn_entry, "w1", gen1, "run-b-spawn", "link")
        .unwrap();

    let wrong = EntryPin::Claimed("run-a".into());
    let adopt_err = client
        .queue_adopt_port_pinned(adopt_entry, "w2", gen1, "1:w1", "adopt", Some(&wrong))
        .unwrap_err();
    assert!(matches!(adopt_err, StoreError::Queue(QueueRefusal::Superseded(g)) if g == gen1));
    let spawn_err = client
        .queue_spawn_port_pinned(spawn_entry, "w1", gen1, "spawn", Some(&wrong))
        .unwrap_err();
    assert!(matches!(spawn_err, StoreError::Queue(QueueRefusal::Superseded(g)) if g == gen1));

    let outer = Server::new(upstream.client(Scope::Worker), super::config()).unwrap();
    let expected = WireError::from(StoreError::Queue(QueueRefusal::Superseded(gen1)));
    let (live_disp, _) = outer.insert_checked_lock_for_test(LockSubject::Dispatch, || true);
    let (mismatch_status, mismatch_body) = answer_worker(
        &outer,
        "/v1/queue/adopt-port",
        vec![&live_disp],
        adopt_body(
            adopt_entry.0,
            "w2",
            gen1.0,
            "1:w1",
            Some(WireEntryPin::Claimed("run-a".into())),
        ),
    );
    assert_eq!(mismatch_status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&mismatch_body).unwrap(),
        expected
    );

    let (adopt_ok, _) = answer_worker(
        &outer,
        "/v1/queue/adopt-port",
        vec![&live_disp],
        adopt_body(
            adopt_entry.0,
            "w2",
            gen1.0,
            "1:w1",
            Some(WireEntryPin::Claimed("run-b-adopt".into())),
        ),
    );
    assert_eq!(adopt_ok, Status::Ok);
    let (spawn_ok, _) = answer_worker(
        &outer,
        "/v1/queue/spawn-port",
        vec![&live_disp],
        spawn_body(
            spawn_entry.0,
            "w1",
            gen1.0,
            Some(WireEntryPin::Claimed("run-b-spawn".into())),
        ),
    );
    assert_eq!(spawn_ok, Status::Ok);

    let check = SqliteCoordinationStore::open(&upstream.path).unwrap();
    assert_eq!(
        check.queue_entry_claim_lease(adopt_entry).unwrap(),
        Some(("1:w2".to_string(), gen1))
    );
    assert!(check.queue_entry_spawned(spawn_entry).unwrap());
}

fn seed_linked_split(
    run_adopt: &str,
    run_spawn: &str,
) -> (
    super::Split,
    brokkr_store::Generation,
    brokkr_store::EntryId,
    brokkr_store::EntryId,
) {
    let split = super::Split::new();
    let coord = &split.coordination;
    let gen1 = coord.dispatch_hold(42).unwrap();
    let link = |label: &str, run: &str, at: &str| {
        let id = super::locks_session::claim_launching_on(coord, coord, gen1, label, at);
        coord.queue_link_port(id, "w1", gen1, run, "link").unwrap();
        id
    };
    let adopt_entry = link("adopt", run_adopt, "2026-12-15T00:00:00Z");
    let spawn_entry = link("spawn", run_spawn, "2026-12-15T00:00:01Z");
    (split, gen1, adopt_entry, spawn_entry)
}

fn run_proof<B: Send>(
    srv: &crate::server::Server<B>,
    run_id: &str,
    live: bool,
) -> crate::body::LockProof {
    srv.insert_checked_lock_for_test(
        crate::lock_subject::LockSubject::Run(run_id.into()),
        move || live,
    )
    .0
}

#[test]
fn pinned_adopt_and_spawn_return_superseded_before_drifted_runs_lost_proof() {
    use crate::wire::WireEntryPin;

    let (split, gen1, adopt_entry, spawn_entry) = seed_linked_split("run-b-adopt", "run-b-spawn");
    let srv = Server::with_ports(split, super::split_ports, super::config()).unwrap();
    let superseded = WireError::from(StoreError::Queue(QueueRefusal::Superseded(gen1)));
    let (live_disp, _) = srv.insert_checked_lock_for_test(LockSubject::Dispatch, || true);
    let live_a_adopt = run_proof(&srv, "run-a-adopt", true);
    let live_a_spawn = run_proof(&srv, "run-a-spawn", true);
    let lost_a_adopt = run_proof(&srv, "run-a-adopt", false);
    let lost_a_spawn = run_proof(&srv, "run-a-spawn", false);
    let lost_b_adopt = run_proof(&srv, "run-b-adopt", false);
    let lost_b_spawn = run_proof(&srv, "run-b-spawn", false);

    let cases = [
        (
            "/v1/queue/adopt-port",
            vec![&live_disp, &live_a_adopt, &lost_b_adopt],
            adopt_body(
                adopt_entry.0,
                "w2",
                gen1.0,
                "1:w1",
                Some(WireEntryPin::Claimed("run-a-adopt".into())),
            ),
            &superseded,
        ),
        (
            "/v1/queue/adopt-port",
            vec![&live_disp, &lost_b_adopt],
            adopt_body(
                adopt_entry.0,
                "w2",
                gen1.0,
                "1:w1",
                Some(WireEntryPin::NotClaimed),
            ),
            &superseded,
        ),
        (
            "/v1/queue/spawn-port",
            vec![&live_disp, &live_a_spawn, &lost_b_spawn],
            spawn_body(
                spawn_entry.0,
                "w1",
                gen1.0,
                Some(WireEntryPin::Claimed("run-a-spawn".into())),
            ),
            &superseded,
        ),
        (
            "/v1/queue/spawn-port",
            vec![&live_disp, &lost_b_spawn],
            spawn_body(spawn_entry.0, "w1", gen1.0, Some(WireEntryPin::NotClaimed)),
            &superseded,
        ),
        (
            "/v1/queue/adopt-port",
            vec![&live_disp, &lost_a_adopt],
            adopt_body(
                adopt_entry.0,
                "w2",
                gen1.0,
                "1:w1",
                Some(WireEntryPin::Claimed("run-a-adopt".into())),
            ),
            &WireError::lock_lost(),
        ),
        (
            "/v1/queue/spawn-port",
            vec![&live_disp, &lost_a_spawn],
            spawn_body(
                spawn_entry.0,
                "w1",
                gen1.0,
                Some(WireEntryPin::Claimed("run-a-spawn".into())),
            ),
            &WireError::lock_lost(),
        ),
    ];
    for (path, locks, body, want) in cases {
        let (status, raw) = answer_worker(&srv, path, locks, body);
        assert_eq!(status, Status::Conflict, "path={path} body={raw}");
        assert_eq!(
            &serde_json::from_str::<WireError>(&raw).unwrap(),
            want,
            "path={path} refusal precedence mismatch"
        );
    }
}

#[test]
fn chained_pinned_adopt_and_spawn_forward_outer_claimed_pin_on_upstream_drift() {
    let (split_a, gen1, adopt_entry, spawn_entry) = seed_linked_split("run-a-adopt", "run-a-spawn");
    let (split_b, gen_b, adopt_b, spawn_b) = seed_linked_split("run-b-adopt", "run-b-spawn");
    assert_eq!((gen1, adopt_entry, spawn_entry), (gen_b, adopt_b, spawn_b));
    let b_queue_path = split_b._dir.as_ref().unwrap().path().join("queue.db");

    let switched = Arc::new(AtomicBool::new(false));
    let upstream_srv = Server::with_ports(
        (split_a, split_b, Arc::clone(&switched)),
        |(a, b, flag)| {
            if flag.load(Ordering::SeqCst) {
                super::split_ports(b)
            } else {
                super::split_ports(a)
            }
        },
        super::config(),
    )
    .unwrap();
    let upstream = super::Served::from_server(upstream_srv, b_queue_path);
    let outer = Server::new(upstream.client(Scope::Worker), super::config()).unwrap();
    let expected = WireError::from(StoreError::Queue(QueueRefusal::Superseded(gen1)));

    let flip = Arc::clone(&switched);
    let (disp_switch, _) = outer.insert_checked_lock_for_test(LockSubject::Dispatch, move || {
        flip.store(true, Ordering::SeqCst);
        true
    });
    let a_adopt = run_proof(&outer, "run-a-adopt", true);
    let b_adopt = run_proof(&outer, "run-b-adopt", false);
    let a_spawn = run_proof(&outer, "run-a-spawn", true);
    let b_spawn = run_proof(&outer, "run-b-spawn", false);
    let rounds = [
        (
            "/v1/queue/adopt-port",
            vec![&disp_switch, &a_adopt, &b_adopt],
            adopt_body(adopt_entry.0, "w2", gen1.0, "1:w1", None),
        ),
        (
            "/v1/queue/spawn-port",
            vec![&disp_switch, &a_spawn, &b_spawn],
            spawn_body(spawn_entry.0, "w1", gen1.0, None),
        ),
    ];
    for (path, locks, body) in rounds {
        switched.store(false, Ordering::SeqCst);
        let (status, raw) = answer_worker(&outer, path, locks, body);
        assert_eq!(status, Status::Conflict, "path={path} body={raw}");
        assert_eq!(serde_json::from_str::<WireError>(&raw).unwrap(), expected);
        assert!(switched.load(Ordering::SeqCst));
    }

    let check = SqliteCoordinationStore::open(&upstream.path).unwrap();
    assert_eq!(
        (
            check.queue_entry_claim_lease(adopt_entry).unwrap(),
            check.queue_entry_spawned(spawn_entry).unwrap(),
        ),
        (Some(("1:w1".to_string(), gen1)), false),
    );
}

#[test]
fn sync_pending_runs_chunks_past_small_body_max_and_refuses_oversized_single_run() {
    let run_a = format!("run-{}", "a".repeat(28));
    let run_b = format!("run-{}", "b".repeat(28));
    assert_eq!((run_a.len(), run_b.len()), (32, 32));
    let short_runs: Vec<String> = (0..8).map(|i| format!("run-{i}")).collect();

    let split = super::Split::new();
    let path = split._dir.as_ref().unwrap().path().join("queue.db");
    seed_wait_pending_runs(&split, &[&run_a, &run_b], "dead");
    for run in &short_runs {
        let m = super::manifest(run);
        let ev = super::started(run, &m);
        split.log.create_run_with_events(run, &m, &[ev]).unwrap();
    }
    let bounded = super::config().with_body_max(64).unwrap();
    let upstream_srv = Server::with_ports(split, super::split_ports, bounded).unwrap();
    let upstream = super::Served::from_server(upstream_srv, path);

    let outer = Server::new(upstream.client(Scope::Worker), super::config()).unwrap();
    let (live_a, _) = outer.insert_checked_lock_for_test(LockSubject::Run(run_a.clone()), || true);
    let (status, body) = answer_worker(
        &outer,
        "/v1/cooldown/sync-pending",
        vec![&live_a],
        br#"{"scope":"all"}"#.to_vec(),
    );
    assert_eq!((status, body.as_str()), (Status::Ok, "2"));
    let check = SqliteCoordinationStore::open(&upstream.path).unwrap();
    assert_eq!(check.pending_cooldown_runs().unwrap(), Vec::new());

    // Multi-item chunks: 8 short runs exceed body_max=64 as one batch (93B) and
    // split into chunks of 4 runs (61B) so every marker reconciles.
    for run in &short_runs {
        check
            .mark_cooldown_pending_writer(run, 2, "dead-short")
            .unwrap();
    }
    let worker = upstream.client(Scope::Worker);
    assert_eq!(
        worker
            .sync_pending_cooldowns_for(Some(&short_runs), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        0
    );
    assert_eq!(check.pending_cooldown_runs().unwrap(), Vec::new());

    // A single run ID exceeding cached body_max=64 sends one empty refresh
    // probe and refuses up front with BodyTooLarge without sending any write.
    let before_single = upstream.requests();
    let single_too_big = vec!["r".repeat(50)];
    let too_big_err = worker
        .sync_pending_cooldowns_for(Some(&single_too_big), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert!(matches!(
        super::http_refusal(&too_big_err),
        Some(HttpStoreError::BodyTooLarge {
            op: "sync-pending",
            bytes: 82,
            body_max: Some(64),
        })
    ));
    assert_eq!(upstream.requests() - before_single, 1);

    // A non-413 error on a multi-run batch propagates in a single request
    // without retrying or splitting.
    let before_forbidden = upstream.requests();
    let forbidden_err = upstream
        .client(Scope::Read)
        .sync_pending_cooldowns_for(Some(&short_runs[..2]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert!(matches!(
        super::http_refusal(&forbidden_err),
        Some(HttpStoreError::Forbidden(_))
    ));
    assert_eq!(upstream.requests() - before_forbidden, 1);
}

pub(super) fn seed_wait_pending_ports(
    log: &dyn brokkr_store::ports::EventLog,
    coordination: &dyn brokkr_store::ports::CoordinationStore,
    runs: &[&str],
    writer: &str,
) {
    for &run in runs {
        let m = super::manifest(run);
        let ev = super::started(run, &m);
        log.create_run_with_events(run, &m, &[ev]).unwrap();
        let first = log.read_stream(run, 1).unwrap().pop().unwrap();
        let wait = wait_after(&first);
        log.append_envelopes(run, (1, &first.event_hash), &[wait])
            .unwrap();
        coordination
            .mark_cooldown_pending_writer(run, 2, writer)
            .unwrap();
    }
}

pub(super) fn seed_wait_pending_runs(split: &super::Split, runs: &[&str], writer: &str) {
    seed_wait_pending_ports(&split.log, &split.coordination, runs, writer);
}

#[test]
fn sync_pending_mixed_batch_refuses_up_front_and_relays_typed_error() {
    let run_a = format!("run-{}", "a".repeat(28));
    let oversized = "r".repeat(50);
    let run_b = format!("run-{}", "b".repeat(28));
    let split = super::Split::new();
    let path = split._dir.as_ref().unwrap().path().join("queue.db");
    seed_wait_pending_runs(&split, &[&run_a, &run_b], "dead-mixed");
    split
        .coordination
        .mark_cooldown_pending_writer(&oversized, 2, "dead-mixed")
        .unwrap();

    let bounded = super::config().with_body_max(64).unwrap();
    let upstream = super::Served::from_server(
        Server::with_ports(split, super::split_ports, bounded).unwrap(),
        path,
    );
    let relay = super::Served::from_server(
        Server::new(upstream.client(Scope::Worker), super::config()).unwrap(),
        upstream.path.clone(),
    );

    let mut expected_pending = vec![
        (run_a.clone(), 2),
        (run_b.clone(), 2),
        (oversized.clone(), 2),
    ];
    expected_pending.sort();

    let batch = vec![run_a, oversized, run_b];
    for client in [upstream.client(Scope::Worker), relay.client(Scope::Worker)] {
        let err = client
            .sync_pending_cooldowns_for(Some(&batch), &mut |_, _| Ok(Vec::new()))
            .unwrap_err();
        let refusal = super::http_refusal(&err).unwrap();
        assert!(
            matches!(
                refusal,
                HttpStoreError::BodyTooLarge {
                    op: "sync-pending",
                    bytes: 82,
                    body_max: Some(64),
                }
            ),
            "{refusal:?}"
        );
        assert_eq!(
            refusal.to_string(),
            "the store refused sync-pending because the request body (82 bytes) exceeds its \
             body_max bound (64 bytes)"
        );
        let check = SqliteCoordinationStore::open(&upstream.path).unwrap();
        let mut pending = check.pending_cooldown_runs().unwrap();
        pending.sort();
        assert_eq!(pending, expected_pending);
    }

    // Even when body_max is smaller than the 30-byte empty probe, an advertising
    // server's 413 surfaces the typed bound on probe as well.
    let tiny = super::config().with_body_max(16).unwrap();
    let tiny_split = super::Split::new();
    let tiny_path = tiny_split._dir.as_ref().unwrap().path().join("queue.db");
    let tiny_served = super::Served::from_server(
        Server::with_ports(tiny_split, super::split_ports, tiny).unwrap(),
        tiny_path,
    );
    let huge_batch: Vec<String> = (0..1_000)
        .map(|i| format!("run-{i:04}-{}", "z".repeat(25)))
        .collect();
    let tiny_err = tiny_served
        .client(Scope::Worker)
        .sync_pending_cooldowns_for(Some(&huge_batch), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert!(matches!(
        super::http_refusal(&tiny_err),
        Some(HttpStoreError::BodyTooLarge {
            op: "sync-pending",
            body_max: Some(16),
            ..
        })
    ));

    // Unauthenticated 401 answers must not advertise x-brokkr-body-max.
    let unauth = upstream.raw(
        b"POST /v1/cooldown/sync-pending HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}",
    );
    assert!(unauth.starts_with("HTTP/1.1 401"));
    assert!(!unauth.to_ascii_lowercase().contains("x-brokkr-body-max"));
}

fn spawn_bare_413_once(refusal: &'static str) -> (u16, std::thread::JoinHandle<()>) {
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        super::serve_bare_413(stream, refusal);
    });
    (port, handle)
}

#[test]
fn sync_pending_runs_probes_before_huge_upload_and_handles_bare_413() {
    // 1. Fresh client with a >12 MiB checked run set against a 128 KiB body_max
    //    probes the bound first so it never hits a transport reset during upload.
    let split = super::Split::new();
    let path = split._dir.as_ref().unwrap().path().join("queue.db");
    let huge_runs: Vec<String> = (0..100_000)
        .map(|i| format!("run-{i:06}-{}", "x".repeat(109)))
        .collect();
    let first_run = huge_runs[0].clone();
    let last_run = huge_runs[huge_runs.len() - 1].clone();
    seed_wait_pending_runs(&split, &[&first_run, &last_run], "dead-huge");

    let bounded = super::config().with_body_max(128 * 1024).unwrap();
    let huge_served = super::Served::from_server(
        Server::with_ports(split, super::split_ports, bounded).unwrap(),
        path,
    );
    let fresh = huge_served.client(Scope::Worker);
    assert_eq!(
        fresh
            .sync_pending_cooldowns_for(Some(&huge_runs), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );
    let check = SqliteCoordinationStore::open(&huge_served.path).unwrap();
    assert_eq!(check.pending_cooldown_runs().unwrap(), Vec::new());

    // 2. A singleton 413 names the run size even if the server goes away.
    let (raw_port, raw_srv) = spawn_bare_413_once("bare 413");
    let raw_client = crate::HttpStore::connect(
        &format!("http://127.0.0.1:{raw_port}"),
        super::token(Scope::Worker),
    )
    .unwrap();
    let raw_err = raw_client
        .sync_pending_cooldowns_for(Some(&[first_run]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    raw_srv.join().unwrap();
    assert!(matches!(
        super::http_refusal(&raw_err),
        Some(HttpStoreError::BodyTooLarge {
            op: "sync-pending",
            body_max: None,
            ..
        })
    ));
}

pub(super) fn assert_lost_pair(client: &HttpStore, run_a: &str, run_b: &str) {
    let err = client
        .sync_pending_cooldowns_for(Some(&[run_a.to_owned(), run_b.to_owned()]), &mut |_, _| {
            Ok(Vec::new())
        })
        .unwrap_err();
    assert!(
        matches!(
            super::http_refusal(&err),
            Some(HttpStoreError::LockLost("sync-pending"))
        ),
        "{err:?}"
    );
}

#[test]
fn sync_pending_runs_preflights_held_locks_before_chunked_writes() {
    use brokkr_store::ports::{PortLock, PortLockOutcome};

    struct LockSplit {
        split: super::Split,
        alive_a: Arc<AtomicBool>,
        alive_b: Arc<AtomicBool>,
        run_a: String,
    }
    fn lock_ports(s: &LockSplit) -> crate::Ports<'_> {
        super::split_ports(&s.split)
    }
    fn lock_run(s: &LockSplit, run_id: &str) -> Result<PortLockOutcome, brokkr_store::StoreError> {
        let flag = if run_id == s.run_a {
            Arc::clone(&s.alive_a)
        } else {
            Arc::clone(&s.alive_b)
        };
        Ok(PortLockOutcome::Acquired(PortLock::checked(
            || {},
            move || flag.load(Ordering::SeqCst),
        )))
    }

    let run_a = format!("run-{}", "a".repeat(28));
    let run_b = format!("run-{}", "b".repeat(28));
    let alive_a = Arc::new(AtomicBool::new(true));
    let alive_b = Arc::new(AtomicBool::new(true));
    let split = super::Split::new();
    let path = split._dir.as_ref().unwrap().path().join("queue.db");
    seed_wait_pending_runs(&split, &[&run_a, &run_b], "dead-locked");

    // With both labelled proofs a singleton is 278 bytes, the pair 313.
    let small = super::config().with_body_max(278).unwrap();
    let srv = Server::with_ports(
        LockSplit {
            split,
            alive_a: Arc::clone(&alive_a),
            alive_b: Arc::clone(&alive_b),
            run_a: run_a.clone(),
        },
        lock_ports,
        small,
    )
    .unwrap()
    .with_run_lock_for_test(lock_run);
    let served = super::Served::from_server(srv, path);
    let client = served.client(Scope::Worker);
    let _lock_a = match client.try_lock_run(&run_a).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_a acquired, got {other:?}"),
    };
    let lock_b = match client.try_lock_run(&run_b).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_b acquired, got {other:?}"),
    };

    alive_b.store(false, Ordering::SeqCst);
    assert_lost_pair(&client, &run_a, &run_b);
    let check = SqliteCoordinationStore::open(&served.path).unwrap();
    let mut pending = check.pending_cooldown_runs().unwrap();
    pending.sort();
    assert_eq!(pending, vec![(run_a.clone(), 2), (run_b.clone(), 2)]);

    drop(lock_b);
    assert_eq!(
        client
            .sync_pending_cooldowns_for(Some(&[run_a, run_b]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );
    assert_eq!(check.pending_cooldown_runs().unwrap(), Vec::new());
}

#[test]
fn sync_pending_runs_refreshes_stale_cached_body_max_after_server_restart() {
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    use brokkr_store::ports::{FsEventLog, SqliteProjectionStore};

    let dir = tempfile::tempdir().unwrap();
    let open_ports = || {
        (
            FsEventLog::open(dir.path().join("runs")).unwrap(),
            SqliteProjectionStore::open(dir.path().join("index.db")).unwrap(),
            SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap(),
        )
    };
    type SharedSplit = (FsEventLog, SqliteProjectionStore, SqliteCoordinationStore);
    fn ports_of(s: &SharedSplit) -> crate::Ports<'_> {
        crate::Ports {
            event_log: &s.0,
            projections: &s.1,
            coordination: &s.2,
        }
    }

    let run = "r".repeat(50);
    {
        let (log, _, coordination) = open_ports();
        seed_wait_pending_ports(&log, &coordination, &[run.as_str()], "dead-restart");
    }

    let small = super::config().with_body_max(64).unwrap();
    let srv_small = Server::with_ports(open_ports(), ports_of, small).unwrap();

    let larger = super::config().with_body_max(128).unwrap();
    let srv_large = Server::with_ports(open_ports(), ports_of, larger).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let restarted = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let restarted_srv = Arc::clone(&restarted);
    let stop_srv = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        for incoming in listener.incoming() {
            if stop_srv.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = incoming else { break };
            if restarted_srv.load(Ordering::SeqCst) {
                srv_large.connection(stream);
            } else {
                srv_small.connection(stream);
            }
        }
    });

    let worker = crate::HttpStore::connect(
        &format!("http://127.0.0.1:{}", addr.port()),
        super::token(Scope::Worker),
    )
    .unwrap();

    // Warm the client's cached body_max to 64, then observe up-front refusal.
    assert_eq!(
        worker.pending_cooldown_runs().unwrap(),
        vec![(run.clone(), 2)]
    );
    let err = worker
        .sync_pending_cooldowns_for(Some(std::slice::from_ref(&run)), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert!(matches!(
        super::http_refusal(&err),
        Some(HttpStoreError::BodyTooLarge {
            op: "sync-pending",
            bytes: 82,
            body_max: Some(64),
        })
    ));

    // Server restarts with body_max = 128; the same client heals on retry.
    restarted.store(true, Ordering::SeqCst);
    assert_eq!(
        worker
            .sync_pending_cooldowns_for(Some(&[run]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        1
    );
    let check = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    assert_eq!(check.pending_cooldown_runs().unwrap(), Vec::new());

    stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(addr);
    handle.join().unwrap();
}

fn spawn_headerless_bounded(
    server: crate::server::Server<super::Split>,
    body_max: usize,
) -> (
    std::net::SocketAddr,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<()>,
) {
    super::sync_pending::spawn_tcp_loop(move |stream| {
        super::sync_pending::serve_headerless(&server, stream, body_max);
    })
}

#[test]
fn sync_pending_runs_adapts_against_headerless_server_past_small_body_max() {
    use std::net::TcpStream;

    let run_a = format!("run-{}", "a".repeat(28));
    let run_b = format!("run-{}", "b".repeat(28));
    // 960 32-byte run IDs serialize to ~32.8 KiB (> 32 KiB SYNC_PROBE_THRESHOLD),
    // while each singleton serializes to 64 bytes (<= body_max = 64).
    let many_runs: Vec<String> = (0..960)
        .map(|i| format!("run-{i:04}-{}", "m".repeat(23)))
        .collect();
    let split = super::Split::new();
    let path = split._dir.as_ref().unwrap().path().join("queue.db");
    seed_wait_pending_runs(
        &split,
        &[many_runs[0].as_str(), many_runs[769].as_str()],
        "dead-headerless-many",
    );
    seed_wait_pending_runs(&split, &[&run_a, &run_b], "dead-headerless-pair");

    let cfg = super::config().with_body_max(64).unwrap();
    let server = Server::with_ports(split, super::split_ports, cfg).unwrap();
    let (addr, stop, handle) = spawn_headerless_bounded(server, 64);
    let url = format!("http://127.0.0.1:{}", addr.port());

    // 1. Fresh client syncing >32 KiB against headerless body_max=64: the empty
    //    probe returns 200 without x-brokkr-body-max; adaptive halving reconciles
    //    every fitting run rather than failing on a 32 KiB chunk.
    let fresh_many = crate::HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
    assert_eq!(
        fresh_many
            .sync_pending_cooldowns_for(Some(&many_runs), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );

    // 2. Fresh client syncing a small >64B batch against headerless body_max=64:
    //    the first batch gets bare 413 and halves down to fitting singletons.
    let fresh_pair = crate::HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
    assert_eq!(
        fresh_pair
            .sync_pending_cooldowns_for(Some(&[run_a, run_b]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );
    let check = SqliteCoordinationStore::open(&path).unwrap();
    assert_eq!(check.pending_cooldown_runs().unwrap(), Vec::new());

    // 3. Two oversized singletons against headerless body_max=64 bisect to a
    //    singleton and propagate the bare 413 refusal.
    let oversized_pair = vec!["x".repeat(50), "y".repeat(50)];
    let pair_err = fresh_pair
        .sync_pending_cooldowns_for(Some(&oversized_pair), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert!(matches!(
        super::http_refusal(&pair_err),
        Some(HttpStoreError::BodyTooLarge {
            op: "sync-pending",
            bytes: 82,
            body_max: None,
        })
    ));

    stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(addr);
    handle.join().unwrap();

    // 4. Huge batch (>32 KiB) whose empty probe receives a bare 413 without
    //    x-brokkr-body-max reports an oversized run with an unknown bound.
    let (raw_port, raw_srv) = spawn_bare_413_once("bare probe 413");
    let raw_client = crate::HttpStore::connect(
        &format!("http://127.0.0.1:{raw_port}"),
        super::token(Scope::Worker),
    )
    .unwrap();
    let probe_err = raw_client
        .sync_pending_cooldowns_for(Some(&many_runs), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    raw_srv.join().unwrap();
    assert!(matches!(
        super::http_refusal(&probe_err),
        Some(HttpStoreError::BodyTooLarge {
            op: "sync-pending",
            body_max: None,
            ..
        })
    ));
}
