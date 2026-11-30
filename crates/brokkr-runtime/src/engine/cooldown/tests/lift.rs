//! Decision 0106 ruling 3 (slice 0106c3a): current round on every probe and
//! waiting-driver lift consumption.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use brokkr_store::{LiftId, NewLiftGrant, QueueRefusal, Store, StoreError};
use time::Duration;

use super::held_route::{holds_written, legs, slicing, unended_holds, Gates, Shared};
use super::held_settlement::written;
use super::held_wait::{effect_of, held_until, retried_without_a_park, standing};
use super::probe_rounds::{append_second_row_with, second_run, second_run_with_attempt};
use super::probe_rows::{
    answer_starts, assert_both_cooling, hold_attempts, max_cooldown_seq, start_rows, FOLDABLE_PEER,
};
use super::*;
use crate::engine::broker::admission::tests::{reservation_path, Coordinated};
use crate::engine::EngineError;

#[cfg(target_os = "linux")]
#[path = "lift_rejoin.rs"]
mod lift_rejoin;

/// Read `(standing_attempts, settled_attempts)` from a reservation file.
fn reservation_sets(at: &Path) -> (Vec<String>, Vec<String>) {
    let val: Value = serde_json::from_slice(&std::fs::read(at).unwrap()).unwrap();
    let attempts = val["attempts"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let settled = val["settled"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    (attempts, settled)
}

/// Bind a protected coordination root under `dir/home` when `rooted` is true.
fn maybe_rooted(dir: &Path, rooted: bool) -> Option<(PathBuf, Coordinated)> {
    rooted.then(|| {
        let home = super::lease::home(dir);
        let stand = Coordinated::at(&home);
        (home, stand)
    })
}

/// Plant one lift grant for `(run_id, effect_id, "", rounds)` on
/// `claude/first` and return its [`LiftId`].
fn plant_grant_for(
    journal: &Path,
    (run_id, effect_id, site): (&str, &str, &str),
    (provider, route): (&str, &str),
    (rounds, token, until_at): (u64, &str, OffsetDateTime),
) -> LiftId {
    let mut store = Store::open(journal).unwrap();
    let cmd = format!("cmd-{token}");
    let ids = store
        .grant_lifts(
            &[NewLiftGrant {
                command_id: &cmd,
                run_id,
                effect_id,
                site,
                rounds,
                probe: token,
                provider,
                route,
                until_at,
                operator: "operator",
                reason: "lift early",
            }],
            until_at - Duration::seconds(5),
        )
        .unwrap();
    ids[0]
}

fn plant_grant(
    journal: &Path,
    run_id: &str,
    effect_id: &str,
    rounds: u64,
    token: &str,
    until_at: OffsetDateTime,
) -> LiftId {
    plant_grant_for(
        journal,
        (run_id, effect_id, ""),
        ("claude", "first"),
        (rounds, token, until_at),
    )
}

/// Start a held-wait run on `claude/first` whose first drive ends `Running` at
/// `t0` with `until = t0 + wait_seconds` (past `max_seconds = 2`).
fn held_waiting_run(
    dir: &Path,
    verdicts: &[&str],
    probed: Probed,
    wait_seconds: u64,
    max_attempts: u64,
) -> (Engine, Arc<Mutex<OffsetDateTime>>, crate::bundle::Bundle) {
    let command = driver(
        dir,
        "work",
        verdicts,
        probed,
        Some(wait_seconds),
        "claude",
        "first",
    );
    let limits = Limits {
        max_attempts,
        timeout_seconds: 30,
    };
    let mut engine = started(dir, single_body(command), limits);
    let compiled = engine.bundle.clone();
    engine.cooldown.host = Some(host(dir, 1, 2));
    let (mut engine, now) = with_clock(engine);
    engine.drive().unwrap();
    assert_eq!(standing(&engine), (Status::Running, 0));
    (engine, now, compiled)
}

/// Acquire a standing lifted hold for `peer_run` on `claude/first` at `t0`.
fn plant_peer_lifted_hold(
    journal: &Path,
    peer_run: &str,
    t0: OffsetDateTime,
    until: OffsetDateTime,
) -> brokkr_store::HeldProbe {
    plant_grant(journal, peer_run, "peer-eff", 1, "peer-hold-1", until);
    let mut store = Store::open(journal).unwrap();
    let peer_grant = store
        .unconsumed_lifts(peer_run, "peer-eff")
        .unwrap()
        .remove(0);
    store
        .hold_lifted_probe(
            &brokkr_store::ProbeHold {
                run_id: peer_run,
                effect_id: "peer-eff",
                attempt_id: &peer_grant.probe,
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
                deadline: t0 + Duration::seconds(30),
            },
            &peer_grant,
            t0,
        )
        .unwrap()
}

/// Assert that both the pass and the claim admit `claude/first`.
fn assert_both_admit(legs: &super::held_route::Legs, label: &str) {
    for leg in legs {
        assert!(leg.is_ok(), "{label}: expected admission, got {leg:?}");
    }
}

/// Decision 0106 ruling 3 (slice 0106c3a): after a probe's rate-limit refusal
/// writes round 2 in the same drive, the next probe's `'start'` row carries
/// round 2 rather than the terminal event's round 1.
#[test]
fn a_probe_after_a_refusal_in_its_drive_starts_at_the_current_round() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::RefuseThenAnswer,
        Some(1),
        "claude",
        "first",
    );
    let mut engine = started(dir.path(), single_body(command), work(2));
    engine.cooldown.host = Some(host(dir.path(), 1, 30));
    let (mut engine, _now) = with_clock(engine);
    let journal = engine.store.path().to_path_buf();

    engine.drive().unwrap();
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "probe", "attempt:succeed"]
    );
    let starts = start_rows(&journal);
    let rounds: Vec<i64> = starts.iter().map(|row| row.rounds).collect();
    assert_eq!(rounds, [1, 2], "starts: {starts:?}");
    assert_eq!(answer_starts(&journal), [starts[1].seq]);
}

/// If `current_round` cannot read the effect's episode inside `hold_the_route`,
/// the probe parks with the episode error rather than writing a hold.
#[test]
fn hold_the_route_parks_when_episode_is_unreadable() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::Answer,
        Some(1),
        "claude",
        "first",
    );
    let mut engine = started(dir.path(), single_body(command), work(2));
    engine.cooldown.host = Some(host(dir.path(), 1, 30));
    let (mut engine, _now) = with_clock(engine);
    let bad_event = crate::envelope_builder::EnvelopeBuilder::new(
        EventType::EffectFailed,
        json!({"effect_id": "effect", "waits": "not-an-array"}),
    )
    .seq(2)
    .build();
    let wait = brokkr_core::ProviderWait {
        site: None,
        provider: "claude".into(),
        route: "first".into(),
        words: "rate limited".into(),
        retry_after_seconds: Some(1),
        seconds: 1,
        until: base(),
        rounds: 1,
        held: None,
    };
    request_effect(&mut engine);
    let events = engine.store.load(&engine.run_id).unwrap();
    let state = fold(&events).unwrap();
    let res = engine
        .probe(&[bad_event], &state, "effect", "work", &wait)
        .unwrap();
    match res {
        super::super::probe::Probe::Parked(park) => {
            assert!(
                park.reason().contains("an earlier wait does not read"),
                "unexpected park: {park}"
            );
        }
        _ => panic!("expected Probe::Parked"),
    }
}

/// Ruled test 1: a lifted probe before its `until` takes its hold over the
/// run's own unexpired row and another run's earlier row, answers, clears
/// both, and retries on the same effect id without spending an attempt on the
/// probe.
fn lifted_probe_before_until(rooted: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = maybe_rooted(dir.path(), rooted);
    let (mut engine, now, _compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Answer, 60, 2);
    let journal = engine.store.path().to_path_buf();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let t0 = *now.lock().unwrap();

    // Plant another run's earlier unexpired row on the same route.
    let peer = second_run_with_attempt(dir.path(), Some("peer-a1"));
    append_second_row_with(
        &journal,
        &peer,
        ("claude", "first"),
        t0 + Duration::seconds(120),
        FOLDABLE_PEER,
    );
    let max_before = max_cooldown_seq(&journal);

    let grant_id = plant_grant(&journal, &engine.run_id, &effect_id, 1, "tok-r1", until);
    assert!(*now.lock().unwrap() < until);
    engine.drive().unwrap();

    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    retried_without_a_park(&engine);
    let effect_failed = failed(&engine)
        .into_iter()
        .filter(|e| e.payload["effect_id"].as_str() == Some(effect_id.as_str()))
        .count();
    assert_eq!(effect_failed, 1, "probe spent no attempt");
    assert!(*now.lock().unwrap() < until, "retried before until");

    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].lift, Some(grant_id.0));
    assert_eq!(starts[0].probe, "tok-r1");
    assert_eq!(starts[0].rounds, 1);
    assert!(starts[0].cleared_through_seq >= max_before);
    assert_eq!(hold_attempts(&journal), ["tok-r1"]);
    assert_eq!(answer_starts(&journal), [starts[0].seq]);
    assert_eq!(unended_holds(&journal), 0);
    if let Some((home, _stand)) = root {
        let at = reservation_path(&home, &dir.path().join("work"), &engine.run_id);
        let (attempts, settled) = reservation_sets(&at);
        assert!(
            attempts.is_empty(),
            "all attempts must settle: {attempts:?}"
        );
        assert!(settled.iter().any(|a| a == "tok-r1"), "{settled:?}");
    }
}

#[test]
fn a_lifted_probe_before_its_until_takes_its_hold_and_retries() {
    own_engine!();
    lifted_probe_before_until(false);
}

#[test]
fn a_lifted_probe_before_its_until_takes_its_hold_and_retries_at_a_protected_root() {
    own_engine!();
    lifted_probe_before_until(true);
}

/// Ruled test 2: a lifted probe whose hold contends with another run's
/// standing probe hold writes no start, leaves its grant unconsumed, waits in
/// slices without spinning (at most one hold attempt per wait-slice
/// transition), and probes once the other hold ends.
fn lifted_probe_waits_while_peer_hold_stands(rooted: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = maybe_rooted(dir.path(), rooted);
    let (mut engine, now, _compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Answer, 60, 2);
    let journal = engine.store.path().to_path_buf();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let t0 = *now.lock().unwrap();
    let peer = second_run(dir.path());
    let grant_id = plant_grant(
        &journal,
        &engine.run_id,
        &effect_id,
        1,
        "tok-contend",
        until,
    );

    let peer_hold: Arc<Mutex<Option<brokkr_store::ProbeHoldId>>> = Arc::new(Mutex::new(None));
    let hold_attempts_seen = Arc::new(AtomicUsize::new(0));
    let res_at = root
        .as_ref()
        .map(|(home, _)| reservation_path(home, &dir.path().join("work"), &engine.run_id));
    let (peer_slot, seen_calls, peer_db, peer_run, hook_res) = (
        Arc::clone(&peer_hold),
        Arc::clone(&hold_attempts_seen),
        journal.clone(),
        peer.clone(),
        res_at.clone(),
    );
    super::super::probe::before_hold_here(Some(Box::new(move || {
        let call = seen_calls.fetch_add(1, Ordering::SeqCst);
        assert!(call < 10, "lifted wait spun against a standing probe hold");
        if call == 0 {
            let held = plant_peer_lifted_hold(&peer_db, &peer_run, t0, until);
            *peer_slot.lock().unwrap() = Some(held.hold());
        } else if let Some(at) = &hook_res {
            let (attempts, settled) = reservation_sets(at);
            assert!(attempts.iter().any(|a| a == "tok-contend"), "{attempts:?}");
            assert!(
                !settled.iter().any(|a| a == "tok-contend"),
                "re-admitted attempt must leave settled: {settled:?}"
            );
        }
    })));

    let slices = Arc::new(AtomicUsize::new(0));
    let slices_seen = Arc::clone(&slices);
    let release_slot = Arc::clone(&peer_hold);
    let release_db = journal.clone();
    let mut advance = slicing(&now);
    let read_now = Arc::clone(&now);
    let run_id_check = engine.run_id.clone();
    let effect_check = effect_id.clone();
    engine.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            let n = slices_seen.fetch_add(1, Ordering::SeqCst) + 1;
            if n <= 2 {
                let store = Store::open(&release_db).unwrap();
                assert_eq!(
                    store
                        .unconsumed_lifts(&run_id_check, &effect_check)
                        .unwrap()
                        .len(),
                    1,
                    "grant must stay unconsumed while peer hold stands (slice {n})"
                );
                assert_eq!(
                    start_rows(&release_db)
                        .iter()
                        .filter(|r| r.run_id == run_id_check)
                        .count(),
                    0,
                    "no start written for lifted run while peer hold stands"
                );
            }
            advance(slice);
            if n == 2 {
                if let Some(id) = release_slot.lock().unwrap().take() {
                    let mut store = Store::open(&release_db).unwrap();
                    store
                        .end_probe_hold(Some(id), t0 + Duration::seconds(2))
                        .unwrap();
                }
            }
        }),
    };

    engine.drive().unwrap();
    super::super::probe::before_hold_here(None);

    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    retried_without_a_park(&engine);
    assert_eq!(hold_attempts_seen.load(Ordering::SeqCst), 2);
    assert_eq!(slices.load(Ordering::SeqCst), 2);
    let own_starts: Vec<_> = start_rows(&journal)
        .into_iter()
        .filter(|r| r.run_id == engine.run_id)
        .collect();
    assert_eq!(own_starts.len(), 1);
    assert_eq!(own_starts[0].lift, Some(grant_id.0));
    assert_eq!(own_starts[0].probe, "tok-contend");
    assert_eq!(answer_starts(&journal), [own_starts[0].seq]);
    if let Some(at) = res_at {
        let (attempts, settled) = reservation_sets(&at);
        assert!(attempts.is_empty(), "{attempts:?}");
        assert!(settled.iter().any(|a| a == "tok-contend"), "{settled:?}");
    }
}

#[test]
fn a_lifted_probe_waits_while_another_runs_hold_stands() {
    own_engine!();
    lifted_probe_waits_while_peer_hold_stands(false);
}

#[test]
fn a_lifted_probe_waits_while_another_runs_hold_stands_at_a_protected_root() {
    own_engine!();
    lifted_probe_waits_while_peer_hold_stands(true);
}

/// Ruled test 3: a cool-down row appended after a lifted probe's start and
/// before its answer survives the answer; the pass, the claim, and the run's
/// own post-probe re-read all still hold the route.
#[test]
fn a_row_recorded_after_a_lifted_start_still_holds_the_route() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, _compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Barrier, 60, 2);
    let journal = engine.store.path().to_path_buf();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let t0 = *now.lock().unwrap();
    let during_end = t0 + Duration::seconds(50);
    let gates: Shared = Arc::new(Mutex::new(Gates::over(
        &journal,
        t0 + Duration::seconds(7200),
    )));
    let peer = second_run_with_attempt(dir.path(), Some("peer-a1"));

    let grant_id = plant_grant(&journal, &engine.run_id, &effect_id, 1, "tok-during", until);

    let started = dir.path().join("work.started");
    let release = dir.path().join("work.release");
    let during_journal = journal.clone();
    let appender = std::thread::spawn(move || {
        written(&started);
        append_second_row_with(
            &during_journal,
            &peer,
            ("claude", "first"),
            during_end,
            FOLDABLE_PEER,
        );
        std::fs::write(release, "").unwrap();
    });

    let checked_after = Arc::new(AtomicUsize::new(0));
    let checked = Arc::clone(&checked_after);
    let gates_check = Arc::clone(&gates);
    let stop_journal = journal.clone();
    let stop_run = engine.run_id.clone();
    let read_now = Arc::clone(&now);
    let mut advance = slicing(&now);
    engine.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            if checked.fetch_add(1, Ordering::SeqCst) == 0 {
                let after = t0 + Duration::seconds(10);
                assert_both_cooling(&legs(&gates_check, after), "post-start row after answer");
                append_stop(&stop_journal, &stop_run);
            }
            advance(slice);
        }),
    };

    engine.drive().unwrap();
    appender.join().unwrap();

    assert_eq!(
        checked_after.load(Ordering::SeqCst),
        1,
        "run's own post-probe re-read must hold the route and re-enter wait"
    );
    assert_eq!(standing(&engine).0, Status::Stopped);
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].lift, Some(grant_id.0));
    assert_eq!(answer_starts(&journal), [starts[0].seq]);
    assert!(starts[0].cleared_through_seq < max_cooldown_seq(&journal));
    assert_eq!(logs(dir.path(), "work"), ["attempt:refuse", "probe"]);
}

/// Ruled test 4: without a grant, an unlifted wait before its `until` makes no
/// probe before `until`.
#[test]
fn an_unlifted_probe_before_its_until_still_waits() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::Answer,
        Some(10),
        "claude",
        "first",
    );
    let mut engine = started(dir.path(), single_body(command), work(2));
    engine.cooldown.host = Some(host(dir.path(), 1, 30));
    let (mut engine, now) = with_clock(engine);
    let read_now = Arc::clone(&now);
    let probe_at: Arc<Mutex<Option<OffsetDateTime>>> = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&probe_at);
    let sample_dir = dir.path().to_path_buf();
    let mut advance = slicing(&now);
    engine.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            assert_eq!(
                logs(&sample_dir, "work"),
                ["attempt:refuse"],
                "no probe may run while unlifted before until"
            );
            advance(slice);
        }),
    };
    super::super::probe::before_hold_here(Some(Box::new(move || {
        *seen.lock().unwrap() = Some(*now.lock().unwrap());
    })));
    engine.drive().unwrap();
    super::super::probe::before_hold_here(None);

    let until = held_until(&engine);
    assert!(
        probe_at.lock().unwrap().expect("probed") >= until,
        "unlifted probe must not run before until"
    );
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
}

/// Decision 0106: an ordinary wait's live engine reads a grant planted during
/// its slices, ends the remaining sleep early, probes once and retries on the
/// same effect.
#[test]
fn an_ordinary_wait_is_lifted_like_a_held_one() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::Answer,
        Some(60),
        "claude",
        "first",
    );
    let mut engine = started(dir.path(), single_body(command), work(2));
    engine.cooldown.host = Some(host(dir.path(), 1, 120));
    let (mut engine, now) = with_clock(engine);
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();

    let slices = Arc::new(AtomicUsize::new(0));
    let slices_seen = Arc::clone(&slices);
    let read_now = Arc::clone(&now);
    let mut advance = slicing(&now);
    engine.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            advance(slice);
            if slices_seen.fetch_add(1, Ordering::SeqCst) == 0 {
                let store = Store::open(&journal).unwrap();
                let events = store.load(&run_id).unwrap();
                let failed = events
                    .iter()
                    .find(|e| e.event_type == EventType::EffectFailed)
                    .unwrap();
                let eff = failed.payload["effect_id"].as_str().unwrap();
                let until = OffsetDateTime::parse(
                    failed.payload["waits"][0]["until"].as_str().unwrap(),
                    &Rfc3339,
                )
                .unwrap();
                plant_grant(&journal, &run_id, eff, 1, "tok-ordinary", until);
            }
        }),
    };

    engine.drive().unwrap();
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    retried_without_a_park(&engine);
    assert_eq!(
        slices.load(Ordering::SeqCst),
        1,
        "must wake on the first slice, well before the 60s wait"
    );
    let starts = start_rows(engine.store.path());
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].probe, "tok-ordinary");
    assert!(starts[0].lift.is_some());
}

/// Decision 0106: a held wait lifted before its `until` is driven by resume,
/// probes once on the same effect, and retries with no park.
#[test]
fn a_held_wait_lifted_early_probes_once_on_the_same_effect() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (engine, now, compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Answer, 60, 2);
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let t0 = *now.lock().unwrap();
    drop(engine);

    let grant_id = plant_grant(&journal, &run_id, &effect_id, 1, "tok-held-early", until);

    let mut resumed = resume_engine(dir.path(), compiled, &run_id);
    resumed.cooldown.host = Some(host(dir.path(), 1, 2));
    let (mut resumed, resumed_now) = with_clock(resumed);
    *resumed_now.lock().unwrap() = t0;
    resumed.drive().unwrap();

    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    retried_without_a_park(&resumed);
    assert!(*resumed_now.lock().unwrap() < until);
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].lift, Some(grant_id.0));
    assert_eq!(starts[0].effect_id, effect_id);
    assert_eq!(answer_starts(&journal), [starts[0].seq]);
}

/// Decision 0106: a lift grant is consumed by its one probe and no longer
/// appears in `unconsumed_lifts` afterwards.
#[test]
fn a_lift_is_consumed_by_its_probe_once() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, _now, _compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Answer, 60, 2);
    let journal = engine.store.path().to_path_buf();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let grant_id = plant_grant(&journal, &engine.run_id, &effect_id, 1, "tok-once", until);

    assert_eq!(
        engine
            .store
            .unconsumed_lifts(&engine.run_id, &effect_id)
            .unwrap()
            .len(),
        1
    );
    engine.drive().unwrap();

    assert!(engine
        .store
        .unconsumed_lifts(&engine.run_id, &effect_id)
        .unwrap()
        .is_empty());
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].lift, Some(grant_id.0));
    assert_eq!(starts[0].probe, "tok-once");
    assert_eq!(holds_written(&journal), 1);
}

/// Decision 0106: after a lifted probe is rate-limited (writing round 2) and
/// the engine stops/crashes, a resume before round 2's `until` makes no second
/// probe because the consumed grant named round 1, not round 2.
#[test]
fn a_lift_then_a_rate_limit_refusal_then_a_crash_and_resume_before_the_new_until_makes_no_second_probe(
) {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Refuse, 60, 2);
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let t0 = *now.lock().unwrap();

    plant_grant(&journal, &run_id, &effect_id, 1, "tok-r1-refuse", until);
    // Drive consumes round 1's grant, probes, gets rate-limited (60s > 2s max
    // -> held round 2), and ends the drive running.
    engine.drive().unwrap();
    assert_eq!(standing(&engine), (Status::Running, 0));
    assert_eq!(logs(dir.path(), "work"), ["attempt:refuse", "probe"]);
    assert_eq!(start_rows(&journal).len(), 1);
    assert!(answer_starts(&journal).is_empty());
    drop(engine);

    // Resume before round 2's `until`: must refuse HeldWait and make no second probe.
    let mut resumed = resume_engine(dir.path(), compiled, &run_id);
    resumed.cooldown.host = Some(host(dir.path(), 1, 2));
    let (mut resumed, resumed_now) = with_clock(resumed);
    *resumed_now.lock().unwrap() = t0 + Duration::seconds(1);
    let err = resumed.drive().unwrap_err();
    assert!(
        matches!(err, EngineError::HeldWait(_)),
        "expected HeldWait before round 2 until, got {err}"
    );
    assert_eq!(logs(dir.path(), "work"), ["attempt:refuse", "probe"]);
    assert_eq!(start_rows(&journal).len(), 1);
}

/// Decision 0106: a direct (non-queued) run's lift is driven by `resume` and
/// probes once on the same effect.
#[test]
fn a_direct_runs_lift_is_driven_by_resume_and_probes_once_on_the_same_effect() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (engine, now, compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Answer, 60, 2);
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let t0 = *now.lock().unwrap();
    drop(engine);

    // Confirm no queue entry exists (direct run).
    let queued: i64 = rusqlite::Connection::open(&journal)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM queue_entries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(queued, 0, "direct run has no queue entry");

    plant_grant(&journal, &run_id, &effect_id, 1, "tok-direct", until);

    let mut resumed = resume_engine(dir.path(), compiled, &run_id);
    resumed.cooldown.host = Some(host(dir.path(), 1, 2));
    let (mut resumed, rnow) = with_clock(resumed);
    *rnow.lock().unwrap() = t0;
    resumed.drive().unwrap();

    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    retried_without_a_park(&resumed);
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].effect_id, effect_id);
}

/// Decision 0106: a lift on an ordinary wait with no live engine is taken once
/// by `resume`.
#[test]
fn a_lift_with_no_live_engine_is_taken_by_resume_once() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["succeed"],
        Probed::Answer,
        Some(60),
        "claude",
        "first",
    );
    let limits = Limits {
        max_attempts: 2,
        timeout_seconds: 30,
    };
    let mut seed = started(dir.path(), single_body(command), limits);
    let compiled = seed.bundle.clone();
    let until = base() + Duration::seconds(60);
    append_waited(&mut seed, wait_value(until, 60));
    let terminal = failed(&seed)[0].seq;
    super::probe_rounds::append_round(&mut seed, terminal, until, 1, 60);
    let run_id = seed.run_id.clone();
    let journal = seed.store.path().to_path_buf();
    drop(seed);

    let grant_id = plant_grant(&journal, &run_id, "effect", 1, "tok-nolive", until);

    let mut resumed = resume_engine(dir.path(), compiled, &run_id);
    resumed.cooldown.host = Some(host(dir.path(), 1, 120));
    let (mut resumed, rnow) = with_clock(resumed);
    *rnow.lock().unwrap() = base();
    resumed.drive().unwrap();

    assert_eq!(logs(dir.path(), "work"), ["probe", "attempt:succeed"]);
    assert!(*rnow.lock().unwrap() < until);
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].lift, Some(grant_id.0));
    assert_eq!(answer_starts(&journal), [starts[0].seq]);
}

/// Decision 0106: a lift reaches at most one driver. First line: a live engine
/// holds the run lock so a competing `resume` is refused before reading any
/// grant. Second line: at the store, a second lifted hold of the same grant
/// refuses `LiftAlreadyConsumed`, and a driver whose hold hits
/// `LiftAlreadyConsumed` waits again rather than probing twice.
#[test]
fn a_lift_reaches_exactly_one_driver() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::Answer,
        Some(60),
        "claude",
        "first",
    );
    let limits = work(2);
    let mut live = started(dir.path(), single_body(command), limits);
    let compiled = live.bundle.clone();
    live.cooldown.host = Some(host(dir.path(), 1, 120));
    let (mut live, now) = with_clock(live);
    let journal = live.store.path().to_path_buf();
    let run_id = live.run_id.clone();

    let comp_refused = Arc::new(Mutex::new(false));
    let comp_flag = Arc::clone(&comp_refused);
    let comp_dir = dir.path().to_path_buf();
    let comp_journal = journal.clone();
    let comp_run = run_id.clone();
    let read_now = Arc::clone(&now);
    let mut advance = slicing(&now);
    let did_race = Arc::new(AtomicUsize::new(0));
    live.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            advance(slice);
            if did_race.fetch_add(1, Ordering::SeqCst) == 0 {
                let store = Store::open(&comp_journal).unwrap();
                let events = store.load(&comp_run).unwrap();
                let failed = events
                    .iter()
                    .find(|e| e.event_type == EventType::EffectFailed)
                    .unwrap();
                let eff = failed.payload["effect_id"].as_str().unwrap();
                let until = OffsetDateTime::parse(
                    failed.payload["waits"][0]["until"].as_str().unwrap(),
                    &Rfc3339,
                )
                .unwrap();
                plant_grant(&comp_journal, &comp_run, eff, 1, "tok-one-driver", until);
                let err = match Engine::resume(
                    Store::open(&comp_journal).unwrap(),
                    compiled.clone(),
                    &comp_run,
                    Some(comp_dir.join("work")),
                ) {
                    Ok(_) => panic!("competing resume must be refused by the run lock"),
                    Err(err) => err,
                };
                assert!(
                    matches!(err, EngineError::RunLock(_)),
                    "competing resume must be refused by the run lock, got {err:?}"
                );
                *comp_flag.lock().unwrap() = true;
            }
        }),
    };

    live.drive().unwrap();
    assert!(*comp_refused.lock().unwrap());
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].probe, "tok-one-driver");

    assert_consumed_grant_sends_racer_back_to_wait();
}

/// Second line of `a_lift_reaches_exactly_one_driver`: a second lifted hold of
/// the same grant refuses `LiftAlreadyConsumed` at the store, and an engine
/// hitting `LiftAlreadyConsumed` waits again rather than probing twice.
fn assert_consumed_grant_sends_racer_back_to_wait() {
    let dir2 = tempfile::tempdir().unwrap();
    let (mut engine2, now2, _compiled2) =
        held_waiting_run(dir2.path(), &["refuse", "succeed"], Probed::Answer, 5, 2);
    let journal2 = engine2.store.path().to_path_buf();
    let run2 = engine2.run_id.clone();
    let eff2 = effect_of(&engine2);
    let until2 = held_until(&engine2);
    let t0 = *now2.lock().unwrap();
    let grant2 = plant_grant(&journal2, &run2, &eff2, 1, "tok-race", until2);

    let stolen = Arc::new(AtomicUsize::new(0));
    let stolen_flag = Arc::clone(&stolen);
    let (steal_db, steal_run, steal_eff) = (journal2.clone(), run2.clone(), eff2.clone());
    super::super::probe::before_hold_here(Some(Box::new(move || {
        if stolen_flag.fetch_add(1, Ordering::SeqCst) == 0 {
            let mut store = Store::open(&steal_db).unwrap();
            let g = store
                .unconsumed_lifts(&steal_run, &steal_eff)
                .unwrap()
                .remove(0);
            let hold = brokkr_store::ProbeHold {
                run_id: &steal_run,
                effect_id: &steal_eff,
                attempt_id: &g.probe,
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
                deadline: t0 + Duration::seconds(30),
            };
            let first = store.hold_lifted_probe(&hold, &g, t0).unwrap();
            store.end_probe_hold(Some(first.hold()), t0).unwrap();
            let second = store.hold_lifted_probe(&hold, &g, t0).unwrap_err();
            assert!(matches!(
                second,
                StoreError::Queue(QueueRefusal::LiftAlreadyConsumed { lift }) if lift == grant2.0
            ));
        }
    })));
    engine2.drive().unwrap();
    super::super::probe::before_hold_here(None);
    assert!(*now2.lock().unwrap() >= until2);
    assert_eq!(
        logs(dir2.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    let starts2 = start_rows(&journal2);
    assert_eq!(starts2.len(), 2);
    assert_eq!(starts2[0].lift, Some(grant2.0));
    assert_eq!(starts2[1].lift, None);
}

/// Decision 0106: a stop journaled after a lift, before the probe runs, ends
/// the run at `Status::Stopped` without probing or consuming the grant.
#[test]
fn a_stop_after_a_lift_wins() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, _now, _compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Answer, 60, 2);
    let journal = engine.store.path().to_path_buf();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);

    plant_grant(
        &journal,
        &engine.run_id,
        &effect_id,
        1,
        "tok-stopped",
        until,
    );
    append_stop(&journal, &engine.run_id);

    engine.drive().unwrap();
    assert_eq!(standing(&engine).0, Status::Stopped);
    assert_eq!(logs(dir.path(), "work"), ["attempt:refuse"]);
    assert!(start_rows(&journal).is_empty());
    assert_eq!(
        engine
            .store
            .unconsumed_lifts(&engine.run_id, &effect_id)
            .unwrap()
            .len(),
        1,
        "stopped run must not consume the grant"
    );
}

/// Decision 0106: a lifted probe's answer clears rows recorded before its
/// start snapshot while a row planted during the probe survives.
#[test]
fn a_probe_answer_clears_only_rows_recorded_before_it() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, _compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Barrier, 60, 2);
    let journal = engine.store.path().to_path_buf();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let t0 = *now.lock().unwrap();

    let peer_before = second_run_with_attempt(dir.path(), Some("peer-b1"));
    append_second_row_with(
        &journal,
        &peer_before,
        ("claude", "first"),
        t0 + Duration::seconds(120),
        FOLDABLE_PEER,
    );
    plant_grant(
        &journal,
        &engine.run_id,
        &effect_id,
        1,
        "tok-clear-before",
        until,
    );

    let peer_during = second_run_with_attempt(dir.path(), Some("peer-d1"));
    let during_end = t0 + Duration::seconds(180);
    let started = dir.path().join("work.started");
    let release = dir.path().join("work.release");
    let during_journal = journal.clone();
    let appender = std::thread::spawn(move || {
        written(&started);
        append_second_row_with(
            &during_journal,
            &peer_during,
            ("claude", "first"),
            during_end,
            FOLDABLE_PEER,
        );
        std::fs::write(release, "").unwrap();
    });

    let stop_journal = journal.clone();
    let stop_run = engine.run_id.clone();
    let read_now = Arc::clone(&now);
    let mut advance = slicing(&now);
    engine.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            append_stop(&stop_journal, &stop_run);
            advance(slice);
        }),
    };

    engine.drive().unwrap();
    appender.join().unwrap();

    let in_force = engine
        .store
        .cooldowns_in_force(t0 + Duration::seconds(10))
        .unwrap();
    assert_eq!(in_force.len(), 1, "only the during-probe row survives");
    assert_eq!(in_force[0].until_at, during_end);
}

/// Decision 0106: B's seq-1 row ends at T+1h; A's lifted probe answers at T
/// with snapshot >= 1; at T+10m, both the pass (`cooldowns_in_force` + Gates
/// pass) and the claim admit.
#[test]
fn an_admission_and_a_claim_admit_after_an_answered_probe_clears_an_unexpired_row() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, _compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Answer, 3600, 2);
    let journal = engine.store.path().to_path_buf();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let t0 = *now.lock().unwrap();

    let peer_b = second_run_with_attempt(dir.path(), Some("peer-b1"));
    append_second_row_with(
        &journal,
        &peer_b,
        ("claude", "first"),
        t0 + Duration::seconds(3600),
        FOLDABLE_PEER,
    );
    let gates: Shared = Arc::new(Mutex::new(Gates::over(
        &journal,
        t0 + Duration::seconds(7200),
    )));
    assert_both_cooling(&legs(&gates, t0 + Duration::seconds(600)), "before lift");

    plant_grant(&journal, &engine.run_id, &effect_id, 1, "tok-admit", until);
    engine.drive().unwrap();
    retried_without_a_park(&engine);

    let at_10m = t0 + Duration::seconds(600);
    assert!(
        engine.store.cooldowns_in_force(at_10m).unwrap().is_empty(),
        "unexpired rows at or below snapshot must be cleared at T+10m"
    );
    assert_both_admit(
        &legs(&gates, at_10m),
        "after lifted answer clears seq<=snap",
    );
}

/// Decision 0106: a row recorded during or after a lifted probe has a higher
/// seq than the probe's snapshot and still refuses both the pass and the claim.
#[test]
fn a_row_recorded_during_or_after_the_probe_still_refuses_the_pass_and_the_claim() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, _compiled) =
        held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Answer, 3600, 2);
    let journal = engine.store.path().to_path_buf();
    let effect_id = effect_of(&engine);
    let until = held_until(&engine);
    let t0 = *now.lock().unwrap();
    let gates: Shared = Arc::new(Mutex::new(Gates::over(
        &journal,
        t0 + Duration::seconds(7200),
    )));

    plant_grant(&journal, &engine.run_id, &effect_id, 1, "tok-after", until);
    engine.drive().unwrap();
    retried_without_a_park(&engine);

    let peer = second_run_with_attempt(dir.path(), Some("peer-after"));
    append_second_row_with(
        &journal,
        &peer,
        ("claude", "first"),
        t0 + Duration::seconds(3600),
        FOLDABLE_PEER,
    );
    let at_10m = t0 + Duration::seconds(600);
    assert_eq!(engine.store.cooldowns_in_force(at_10m).unwrap().len(), 1);
    assert_both_cooling(&legs(&gates, at_10m), "row recorded after lifted probe");
}

/// Decision 0106: a rate-limit refusal after a lift writes round 2 and waits;
/// a stale grant naming round 1 authorizes nothing, and a fresh grant naming
/// round 2 wakes the wait, probes round 2, and retries.
#[test]
fn a_refusal_after_a_lift_writes_a_new_round_and_waits_for_a_fresh_lift() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::RefuseThenAnswer,
        Some(60),
        "claude",
        "first",
    );
    let mut engine = started(dir.path(), single_body(command), work(2));
    engine.cooldown.host = Some(host(dir.path(), 1, 200));
    let (mut engine, now) = with_clock(engine);
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();

    let slices = Arc::new(AtomicUsize::new(0));
    let slices_seen = Arc::clone(&slices);
    let read_now = Arc::clone(&now);
    let mut advance = slicing(&now);
    let grant_db = journal.clone();
    let grant_run = run_id.clone();
    engine.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            advance(slice);
            let n = slices_seen.fetch_add(1, Ordering::SeqCst) + 1;
            let store = Store::open(&grant_db).unwrap();
            let events = store.load(&grant_run).unwrap();
            let failed = events
                .iter()
                .find(|e| e.event_type == EventType::EffectFailed)
                .unwrap();
            let eff = failed.payload["effect_id"].as_str().unwrap();
            let until = OffsetDateTime::parse(
                failed.payload["waits"][0]["until"].as_str().unwrap(),
                &Rfc3339,
            )
            .unwrap();
            match n {
                1 => {
                    plant_grant(&grant_db, &grant_run, eff, 1, "tok-r1", until);
                }
                2 => {
                    plant_grant(&grant_db, &grant_run, eff, 1, "tok-stale-r1", until);
                }
                4 => {
                    assert_eq!(
                        start_rows(&grant_db).len(),
                        1,
                        "stale round-1 grant must not trigger a round-2 probe"
                    );
                    plant_grant(
                        &grant_db,
                        &grant_run,
                        eff,
                        2,
                        "tok-r2",
                        until + Duration::seconds(60),
                    );
                }
                _ => {}
            }
        }),
    };

    engine.drive().unwrap();
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "probe", "attempt:succeed"]
    );
    retried_without_a_park(&engine);
    assert_eq!(slices.load(Ordering::SeqCst), 4);
    let starts = start_rows(&journal);
    let summary: Vec<(&str, i64)> = starts
        .iter()
        .map(|s| (s.probe.as_str(), s.rounds))
        .collect();
    assert_eq!(summary, [("tok-r1", 1), ("tok-r2", 2)]);
    assert_eq!(answer_starts(&journal), [starts[1].seq]);
}

/// Fail-closed coverage: a corrupted lift grant row refuses both an ordinary
/// wait slice and a held-wait resume, parking with `LiftsUnreadable`.
#[test]
fn an_unreadable_lift_row_parks_ordinary_and_held_waits_by_name() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::Answer,
        Some(60),
        "claude",
        "first",
    );
    let mut engine = started(dir.path(), single_body(command), work(2));
    engine.cooldown.host = Some(host(dir.path(), 1, 120));
    let (mut engine, now) = with_clock(engine);
    let journal = engine.store.path().to_path_buf();
    let read_now = Arc::clone(&now);
    let mut advance = slicing(&now);
    let did = Arc::new(AtomicUsize::new(0));
    let bad_db = journal.clone();
    let run_id = engine.run_id.clone();
    engine.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            advance(slice);
            if did.fetch_add(1, Ordering::SeqCst) == 0 {
                let conn = rusqlite::Connection::open(&bad_db).unwrap();
                conn.execute_batch(&format!(
                    "INSERT INTO provider_lifts
                       (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                        until_at, operator, reason, recorded_at)
                     VALUES ('c', '{run_id}', 'e', '', 1, 'p', 'claude', 'first', 9223372036854775807, 'op', 'r', 1);"
                ))
                .unwrap();
            }
        }),
    };
    engine.drive().unwrap();
    assert_eq!(standing(&engine), (Status::AwaitingOperator, 1));
    assert!(
        park_reason(&engine).contains("the cool-down lifts for run"),
        "{}",
        park_reason(&engine)
    );

    let dir2 = tempfile::tempdir().unwrap();
    let (mut held_eng, _now2, _compiled2) =
        held_waiting_run(dir2.path(), &["refuse", "succeed"], Probed::Answer, 60, 2);
    let db2 = held_eng.store.path().to_path_buf();
    let run2 = held_eng.run_id.clone();
    let conn = rusqlite::Connection::open(&db2).unwrap();
    conn.execute_batch(&format!(
        "INSERT INTO provider_lifts
           (command_id, run_id, effect_id, site, rounds, probe, provider, route,
            until_at, operator, reason, recorded_at)
         VALUES ('c', '{run2}', 'e', '', 1, 'p', 'claude', 'first', 9223372036854775807, 'op', 'r', 1);"
    ))
    .unwrap();
    drop(conn);
    held_eng.drive().unwrap();
    assert_eq!(standing(&held_eng), (Status::AwaitingOperator, 1));
    assert!(
        park_reason(&held_eng).contains("the cool-down lifts for run"),
        "{}",
        park_reason(&held_eng)
    );

    // 3. With a valid grant present and an unreadable episode event, active_lifts
    //    and probe_gate both park with the episode error.
    let dir3 = tempfile::tempdir().unwrap();
    let (eng3, _now3, _compiled3) =
        held_waiting_run(dir3.path(), &["refuse", "succeed"], Probed::Answer, 60, 2);
    let eff3 = effect_of(&eng3);
    let until3 = held_until(&eng3);
    plant_grant(
        eng3.store.path(),
        &eng3.run_id,
        &eff3,
        1,
        "tok-bad-ep",
        until3,
    );
    let bad_ev = crate::envelope_builder::EnvelopeBuilder::new(
        EventType::EffectFailed,
        json!({"effect_id": eff3, "waits": "not-an-array"}),
    )
    .seq(99)
    .build();
    let wait3 = brokkr_core::ProviderWait {
        site: None,
        provider: "claude".into(),
        route: "first".into(),
        words: "rate limited".into(),
        retry_after_seconds: Some(60),
        seconds: 60,
        until: until3,
        rounds: 1,
        held: None,
    };
    assert!(matches!(
        eng3.probe_gate(&[bad_ev], &eff3, std::slice::from_ref(&wait3), &[], &wait3),
        super::super::lift::ProbeGate::Parked(park)
            if park.reason().contains("an earlier wait does not read")
    ));
}

/// Fix round 0106c3ar1, L1: a failing `lift_high_water` read never counts as
/// unchanged against an earlier failure; it forces the judged grant read on
/// the next slice (which parks by name when `provider_lifts` is unreadable, or
/// sees a planted grant when the read recovers).
#[test]
fn a_failing_lift_watermark_forces_the_judged_read() {
    own_engine!();
    let known = super::super::lift::ActiveLifts::empty();
    let run_slice = |prepare: &dyn Fn(
        &Engine,
        &Path,
        &str,
        OffsetDateTime,
    ) -> super::super::lift::LiftWater| {
        let dir = tempfile::tempdir().unwrap();
        let (mut engine, now, _compiled) =
            held_waiting_run(dir.path(), &["refuse", "succeed"], Probed::Answer, 60, 2);
        let journal = engine.store.path().to_path_buf();
        let effect_id = effect_of(&engine);
        let until = held_until(&engine);
        let events = engine.store.load(&engine.run_id).unwrap();
        let waits = brokkr_core::provider_waits(&failed(&engine)[0])
            .unwrap()
            .unwrap();
        let expected_water = prepare(&engine, &journal, &effect_id, until);
        let (clock, slept) = super::held_charge::sleeping(&now, Duration::seconds(1), |_, _| {});
        engine.cooldown.clock = clock;
        let mut watch = super::super::lift::SliceWatch {
            events: &events,
            effect_id: &effect_id,
            waits: &waits,
            known: &known,
            seen_lifts: super::super::lift::LiftWater::Unknown,
        };
        let woke = engine.wait_in_slices(&mut watch, until).unwrap();
        assert_eq!(woke, super::super::wait::Slept::Lifted);
        assert_eq!(
            *slept.lock().unwrap(),
            1,
            "must force judged read on slice 1"
        );
        assert_eq!(watch.seen_lifts, expected_water);
        (dir, engine, events, effect_id, waits)
    };

    // 1. Persistent watermark failure (Unknown vs Unknown): dropping
    //    `provider_lifts` forces the judged read on slice 1, `active_lifts`
    //    parks by name (`LiftsUnreadable`), and driving parks naming the missing table.
    let (_d1, mut eng1, ev1, eff1, waits1) = run_slice(&|_, journal, _, _| {
        rusqlite::Connection::open(journal)
            .unwrap()
            .execute_batch("DROP TABLE provider_lifts;")
            .unwrap();
        super::super::lift::LiftWater::Unknown
    });
    let park = eng1.active_lifts(&ev1, &eff1, &waits1).unwrap_err();
    assert!(
        park.reason().contains("the cool-down lifts for run"),
        "{park}"
    );
    eng1.drive().unwrap();
    assert_eq!(standing(&eng1), (Status::AwaitingOperator, 1));
    assert!(
        park_reason(&eng1).contains("provider_lifts"),
        "{}",
        park_reason(&eng1)
    );

    // 2. Prior failed watermark (Unknown) followed by a planted grant: the
    //    next slice reads the grant and updates the watermark to Known.
    let _ = run_slice(&|engine, journal, effect_id, until| {
        let id = plant_grant(journal, &engine.run_id, effect_id, 1, "tok-wm", until);
        super::super::lift::LiftWater::Known(id.0)
    });
}

/// Two-route panel helper (`a` on `claude/first`, `b` on `codex/second`) for
/// partial-lift tests.
fn two_site_lift_engine(
    dir: &Path,
    (a_wait, b_wait): (u64, u64),
    (a_max, b_max): (u64, u64),
) -> (Engine, Arc<Mutex<OffsetDateTime>>, crate::bundle::Bundle) {
    let verdicts = ["refuse", "succeed"];
    let a = driver(
        dir,
        "a",
        &verdicts,
        Probed::Answer,
        Some(a_wait),
        "claude",
        "first",
    );
    let b = driver(
        dir,
        "b",
        &verdicts,
        Probed::Answer,
        Some(b_wait),
        "codex",
        "second",
    );
    let host_file = super::panel::route_host(dir, (1, a_max), (1, b_max));
    let engine =
        super::panel::panel_engine(dir, super::panel::two_candidate_panel(a, b), 2, host_file);
    let compiled = engine.bundle.clone();
    let (engine, now) = with_clock(engine);
    (engine, now, compiled)
}

/// Fix round 0106c3ar1, L2: in a two-site wait, a grant for one site probes
/// that site on the next slice while the unlifted sibling waits for its own
/// `until`.
#[test]
fn a_partial_lift_on_a_two_site_wait_probes_only_the_lifted_site_early() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, _compiled) = two_site_lift_engine(dir.path(), (60, 60), (200, 200));
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();

    let grant_id: Arc<Mutex<Option<LiftId>>> = Arc::new(Mutex::new(None));
    let slices = Arc::new(AtomicUsize::new(0));
    let (g_slot, slices_seen, read_now, check_dir) = (
        Arc::clone(&grant_id),
        Arc::clone(&slices),
        Arc::clone(&now),
        dir.path().to_path_buf(),
    );
    let mut advance = slicing(&now);
    let db = journal.clone();
    engine.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            advance(slice);
            let n = slices_seen.fetch_add(1, Ordering::SeqCst) + 1;
            if n == 1 {
                let events = Store::open(&db).unwrap().load(&run_id).unwrap();
                let ev = events
                    .iter()
                    .find(|e| e.event_type == EventType::EffectFailed)
                    .unwrap();
                let eff = ev.payload["effect_id"].as_str().unwrap();
                let until = OffsetDateTime::parse(
                    ev.payload["waits"][0]["until"].as_str().unwrap(),
                    &Rfc3339,
                )
                .unwrap();
                let id = plant_grant_for(
                    &db,
                    (&run_id, eff, "a"),
                    ("claude", "first"),
                    (1, "tok-partial-a", until),
                );
                *g_slot.lock().unwrap() = Some(id);
            } else if n == 2 {
                assert_eq!(logs(&check_dir, "a"), ["attempt:refuse", "probe"]);
                assert_eq!(logs(&check_dir, "b"), ["attempt:refuse"]);
            } else {
                assert_eq!(logs(&check_dir, "b"), ["attempt:refuse"]);
            }
        }),
    };

    engine.drive().unwrap();
    let gid = grant_id.lock().unwrap().expect("grant planted on slice 1");
    assert!(
        slices.load(Ordering::SeqCst) >= 50,
        "site b must wait to its until"
    );
    assert_eq!(
        logs(dir.path(), "b"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    let starts = start_rows(&journal);
    let lifted_a: Vec<_> = starts.iter().filter(|s| s.lift == Some(gid.0)).collect();
    assert_eq!(lifted_a.len(), 1, "starts: {starts:?}");
    assert_eq!(lifted_a[0].probe, "tok-partial-a");
    assert!(answer_starts(&journal).contains(&lifted_a[0].seq));
}

/// Fix round 0106c3ar1, L2: in a two-site held wait where site `a` ends last
/// (`+120s`) and site `b` ends sooner (`+60s`), a grant for `b` lets resume
/// take the wait, probes `b` early without probing `a`, clears `b`'s route,
/// and ends the drive running without sleeping `a`'s held wait.
#[test]
fn a_held_wait_with_a_grant_for_its_second_site_takes_the_wait() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, compiled) = two_site_lift_engine(dir.path(), (120, 60), (2, 2));
    engine.drive().unwrap();
    assert_eq!(standing(&engine), (Status::Running, 0));
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();
    let effect_id = effect_of(&engine);
    let t0 = *now.lock().unwrap();
    let entries = super::panel::wait_entries(&failed(&engine)[0]);
    let b_until = OffsetDateTime::parse(
        entries.iter().find(|w| w["site"] == "b").unwrap()["until"]
            .as_str()
            .unwrap(),
        &Rfc3339,
    )
    .unwrap();
    drop(engine);

    let gid = plant_grant_for(
        &journal,
        (&run_id, &effect_id, "b"),
        ("codex", "second"),
        (1, "tok-second-b", b_until),
    );
    let mut resumed = resume_engine(dir.path(), compiled.clone(), &run_id);
    resumed.cooldown.host = Some(super::panel::route_host(dir.path(), (1, 2), (1, 2)));
    let (mut resumed, rnow) = with_clock(resumed);
    *rnow.lock().unwrap() = t0;
    resumed.drive().unwrap();

    assert_eq!(standing(&resumed), (Status::Running, 0));
    assert_eq!(
        *rnow.lock().unwrap(),
        t0,
        "must not sleep site a's held wait"
    );
    assert_eq!(logs(dir.path(), "b"), ["attempt:refuse", "probe"]);
    assert_eq!(logs(dir.path(), "a"), ["attempt:refuse"]);
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].lift, Some(gid.0));
    assert_eq!(starts[0].probe, "tok-second-b");
    assert_eq!(answer_starts(&journal), [starts[0].seq]);
    assert_eq!(
        resumed
            .store
            .cooldown("codex", "second", t0 + Duration::seconds(10))
            .unwrap(),
        None
    );
    assert!(resumed
        .store
        .cooldown("claude", "first", t0 + Duration::seconds(10))
        .unwrap()
        .is_some());
    drop(resumed);

    // A second resume now that b's grant is consumed refuses HeldWait on a.
    let mut again = resume_engine(dir.path(), compiled, &run_id);
    again.cooldown.host = Some(super::panel::route_host(dir.path(), (1, 2), (1, 2)));
    let (mut again, anow) = with_clock(again);
    *anow.lock().unwrap() = t0 + Duration::seconds(1);
    let err = again.drive().unwrap_err();
    assert!(
        matches!(err, EngineError::HeldWait(ref hw) if hw.provider == "claude" && hw.route == "first"),
        "expected HeldWait on claude/first, got {err:?}"
    );
}

/// Fix round 0106c3ar1, I1: a grant whose site and round match but whose
/// provider or route differs authorizes nothing: no probe before `until` and
/// no `LiftGrantMismatch` park.
#[test]
fn a_grant_for_another_route_or_provider_authorizes_nothing_and_does_not_park() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let command = driver(
        dir.path(),
        "work",
        &["refuse", "succeed"],
        Probed::Answer,
        Some(10),
        "claude",
        "first",
    );
    let mut engine = started(dir.path(), single_body(command), work(2));
    engine.cooldown.host = Some(host(dir.path(), 1, 30));
    let (mut engine, now) = with_clock(engine);
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();

    let probe_at: Arc<Mutex<Option<OffsetDateTime>>> = Arc::new(Mutex::new(None));
    let seen_probe = Arc::clone(&probe_at);
    let probe_clock = Arc::clone(&now);
    let slices = Arc::new(AtomicUsize::new(0));
    let (slices_seen, read_now, check_dir, db, run_check) = (
        Arc::clone(&slices),
        Arc::clone(&now),
        dir.path().to_path_buf(),
        journal.clone(),
        run_id.clone(),
    );
    let mut advance = slicing(&now);
    engine.cooldown.clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            assert_eq!(logs(&check_dir, "work"), ["attempt:refuse"]);
            advance(slice);
            if slices_seen.fetch_add(1, Ordering::SeqCst) == 0 {
                let events = Store::open(&db).unwrap().load(&run_check).unwrap();
                let ev = events
                    .iter()
                    .find(|e| e.event_type == EventType::EffectFailed)
                    .unwrap();
                let eff = ev.payload["effect_id"].as_str().unwrap();
                let until = OffsetDateTime::parse(
                    ev.payload["waits"][0]["until"].as_str().unwrap(),
                    &Rfc3339,
                )
                .unwrap();
                plant_grant_for(
                    &db,
                    (&run_check, eff, ""),
                    ("claude", "second"),
                    (1, "tok-wrong-route", until),
                );
                plant_grant_for(
                    &db,
                    (&run_check, eff, ""),
                    ("codex", "first"),
                    (1, "tok-wrong-provider", until),
                );
            }
        }),
    };
    super::super::probe::before_hold_here(Some(Box::new(move || {
        *seen_probe.lock().unwrap() = Some(*probe_clock.lock().unwrap());
    })));
    engine.drive().unwrap();
    super::super::probe::before_hold_here(None);

    let until = held_until(&engine);
    assert!(probe_at.lock().unwrap().expect("probed") >= until);
    retried_without_a_park(&engine);
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].lift, None);
    let effect_id = effect_of(&engine);
    assert_eq!(
        engine
            .store
            .unconsumed_lifts(&run_id, &effect_id)
            .unwrap()
            .len(),
        2
    );
}
