//! Cool-downs, the route fence, probe holds and lifts over HTTP.

use std::sync::mpsc;
use std::thread;

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::Held;
use brokkr_store::ports::{CooldownApply, CoordinationStore, EventLog, NewEvent, OffsetDateTime};
use brokkr_store::{CooldownRound, NewLiftGrant, ProbeHold, QueueRefusal, RoundAppend, StoreError};
use serde_json::json;

use super::{http_refusal, journal, next, over_http, parity, split_parity, start, Dyn, Served};
use crate::{HttpStore, HttpStoreError, Scope};

fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).unwrap()
}

/// 2026-12-10T00:00:00Z, before every wait here ends.
fn now() -> OffsetDateTime {
    at(1_796_860_800)
}

/// A failed effect that waits on openai/responses until 2027-01-16.
fn wait_after(prev: &EventEnvelope) -> EventEnvelope {
    let mut wait = next(
        prev,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-1",
            "error": "rate limited",
            "waits": [{
                "provider": "openai",
                "route": "responses",
                "until": "2027-01-16T00:00:00Z",
                "words": "limited",
                "retry_after_seconds": 30,
                "seconds": 30,
                "rounds": 1
            }]
        }),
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

/// Append one phase event to `run_id` inside the route fence at `now`.
fn fenced_append(j: &Dyn<'_>, run_id: &str) -> Result<u64, StoreError> {
    let head = j.event_log().head(run_id).unwrap();
    let appended = j.append_clear_fenced(run_id, &[("openai", "responses")], now(), &mut || {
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

#[test]
fn settling_a_probe_over_http_leaves_the_local_hold_standing() {
    let served = Served::start();
    let http = served.client(Scope::Worker);
    waiting(&journal(&http), "run-cd");
    let beside = served.beside();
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
fn filtered_sync_over_http_store_delegates_upstream_and_clears_abandoned_writer_marker() {
    use brokkr_store::ports::{CoordinationStore, EntryPin, EventLog, SqliteCoordinationStore};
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
