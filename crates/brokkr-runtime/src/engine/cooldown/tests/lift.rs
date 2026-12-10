//! Decision 0106 ruling 3 (slice 0106c3a): current round on every probe and
//! waiting-driver lift consumption.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use brokkr_store::{LiftId, NewLiftGrant, QueueRefusal, Store, StoreError};
use time::Duration;

use super::held_route::{holds_written, legs, slicing, unended_holds, Gates, Shared};
use super::held_wait::{effect_of, held_until, retried_without_a_park, standing};
use super::probe_rounds::{append_second_row_with, second_run, second_run_with_attempt};
use super::probe_rows::{
    answer_starts, assert_both_cooling, hold_attempts, max_cooldown_seq, spawn_during_probe_row,
    start_rows, FOLDABLE_PEER,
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

/// Plant one lift grant for `(run_id, effect_id, site)` on `(provider, route)`.
pub(super) fn plant_grant_for(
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

/// Plant one inline lift grant on `claude/first`.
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

/// Build an inline `claude/first` engine with `verdicts = &["refuse", "succeed"]`
/// and `max_seconds = max_s`.
pub(super) fn ordinary_lift_run(
    dir: &Path,
    probed: Probed,
    wait_seconds: u64,
    max_s: u64,
) -> (Engine, Arc<Mutex<OffsetDateTime>>, PathBuf) {
    let command = driver(
        dir,
        "work",
        &["refuse", "succeed"],
        probed,
        Some(wait_seconds),
        "claude",
        "first",
    );
    let mut engine = started(dir, single_body(command), work(2));
    engine.cooldown.host = Some(host(dir, 1, max_s));
    let (engine, now) = with_clock(engine);
    let journal = engine.store.path().to_path_buf();
    (engine, now, journal)
}

/// A held-wait fixture whose first drive already ended `Running` at `t0`.
struct HeldLift {
    dir: tempfile::TempDir,
    root: Option<(PathBuf, Coordinated)>,
    engine: Engine,
    now: Arc<Mutex<OffsetDateTime>>,
    compiled: crate::bundle::Bundle,
    journal: PathBuf,
    run_id: String,
    effect_id: String,
    until: OffsetDateTime,
    t0: OffsetDateTime,
}

impl HeldLift {
    fn new(probed: Probed, wait_seconds: u64, rooted: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = maybe_rooted(dir.path(), rooted);
        let command = driver(
            dir.path(),
            "work",
            &["refuse", "succeed"],
            probed,
            Some(wait_seconds),
            "claude",
            "first",
        );
        let limits = Limits {
            max_attempts: 2,
            timeout_seconds: 30,
        };
        let mut engine = started(dir.path(), single_body(command), limits);
        let compiled = engine.bundle.clone();
        engine.cooldown.host = Some(host(dir.path(), 1, 2));
        let (mut engine, now) = with_clock(engine);
        let (journal, run_id, effect_id, t0) = drive_to_held(&mut engine, &now);
        let until = held_until(&engine);
        Self {
            dir,
            root,
            engine,
            now,
            compiled,
            journal,
            run_id,
            effect_id,
            until,
            t0,
        }
    }

    fn reservation(&self) -> Option<PathBuf> {
        let (home, _) = self.root.as_ref()?;
        let work = std::fs::canonicalize(self.dir.path().join("work")).unwrap();
        Some(reservation_path(home, &work, &self.run_id))
    }

    fn grant(&self, rounds: u64, token: &str) -> LiftId {
        plant_grant(
            &self.journal,
            &self.run_id,
            &self.effect_id,
            rounds,
            token,
            self.until,
        )
    }

    fn peer_row(&self, attempt: &str, until: OffsetDateTime) -> String {
        let peer = second_run_with_attempt(self.dir.path(), Some(attempt));
        append_second_row_with(
            &self.journal,
            &peer,
            ("claude", "first"),
            until,
            FOLDABLE_PEER,
        );
        peer
    }

    fn gates(&self, horizon_secs: i64) -> Shared {
        Arc::new(Mutex::new(Gates::over(
            &self.journal,
            self.t0 + Duration::seconds(horizon_secs),
        )))
    }

    fn events_and_waits(
        &self,
    ) -> (
        Vec<brokkr_core::EventEnvelope>,
        Vec<brokkr_core::ProviderWait>,
    ) {
        let events = self.engine.store.load(&self.run_id).unwrap();
        let waits = brokkr_core::provider_waits(&failed(&self.engine)[0])
            .unwrap()
            .unwrap();
        (events, waits)
    }
}

/// Resume `run_id` under `compiled` with `host(dir, 1, max_s)` and a clock set
/// to `at`.
pub(super) fn resumed_at_clock(
    dir: &Path,
    compiled: crate::bundle::Bundle,
    run_id: &str,
    max_s: u64,
    at: OffsetDateTime,
) -> (Engine, Arc<Mutex<OffsetDateTime>>) {
    let mut resumed = resume_engine(dir, compiled, run_id);
    resumed.cooldown.host = Some(host(dir, 1, max_s));
    let (resumed, rnow) = with_clock(resumed);
    *rnow.lock().unwrap() = at;
    (resumed, rnow)
}

/// Clock whose `sleep` advances `now` by each slice and invokes `on_slice(n)`
/// with the 1-based slice index (either after advancing when `after_advance`
/// is true, or before advancing when false).
pub(super) fn clock_on_slice(
    now: &Arc<Mutex<OffsetDateTime>>,
    after_advance: bool,
    mut on_slice: impl FnMut(usize) + Send + Sync + 'static,
) -> (Clock, Arc<AtomicUsize>) {
    let slices = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&slices);
    let read_now = Arc::clone(now);
    let mut advance = slicing(now);
    let clock = Clock {
        now: Box::new(move || *read_now.lock().unwrap()),
        sleep: Box::new(move |slice| {
            let n = seen.fetch_add(1, Ordering::SeqCst) + 1;
            if after_advance {
                advance(slice);
                on_slice(n);
            } else {
                on_slice(n);
                advance(slice);
            }
        }),
    };
    (clock, slices)
}

/// Read `(effect_id, first_wait_until)` from the run's first `EffectFailed`.
pub(super) fn failed_effect_and_until(journal: &Path, run_id: &str) -> (String, OffsetDateTime) {
    let events = Store::open(journal).unwrap().load(run_id).unwrap();
    let failed = events
        .iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .unwrap();
    let eff = failed.payload["effect_id"].as_str().unwrap().to_string();
    let until = OffsetDateTime::parse(
        failed.payload["waits"][0]["until"].as_str().unwrap(),
        &Rfc3339,
    )
    .unwrap();
    (eff, until)
}

/// Build an inline `ProbeHold` on `claude/first` with a 30s deadline from `t0`.
fn claude_first_hold<'a>(
    run_id: &'a str,
    effect_id: &'a str,
    attempt_id: &'a str,
    t0: OffsetDateTime,
) -> brokkr_store::ProbeHold<'a> {
    brokkr_store::ProbeHold {
        run_id,
        effect_id,
        attempt_id,
        site: "",
        rounds: 1,
        provider: "claude",
        route: "first",
        deadline: t0 + Duration::seconds(30),
    }
}

/// Acquire a standing lifted hold for `peer_run` on `claude/first` at `t0`.
pub(super) fn plant_peer_lifted_hold(
    journal: &Path,
    peer_run: &str,
    t0: OffsetDateTime,
    until: OffsetDateTime,
) -> brokkr_store::HeldProbe {
    plant_grant(journal, peer_run, "peer-eff", 1, "peer-hold-1", until);
    let mut store = Store::open(journal).unwrap();
    let peer_grant = store
        .effect_lifts(peer_run, "peer-eff")
        .unwrap()
        .unconsumed
        .remove(0);
    let hold = claude_first_hold(peer_run, "peer-eff", &peer_grant.probe, t0);
    store.hold_lifted_probe(&hold, &peer_grant, t0).unwrap()
}

/// Insert a corrupt `provider_lifts` row whose `until_at` overflows RFC3339.
fn insert_corrupt_lift_row(journal: &Path, run_id: &str) {
    rusqlite::Connection::open(journal)
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO provider_lifts
               (command_id, run_id, effect_id, site, rounds, probe, provider, route,
                until_at, operator, reason, recorded_at)
             VALUES ('c', '{run_id}', 'e', '', 1, 'p', 'claude', 'first', 9223372036854775807, 'op', 'r', 1);"
        ))
        .unwrap();
}

/// Assert that both the pass and the claim admit `claude/first`.
fn assert_both_admit(legs: &super::held_route::Legs, label: &str) {
    for leg in legs {
        assert!(leg.is_ok(), "{label}: expected admission, got {leg:?}");
    }
}

/// Assert that `journal` holds one `'start'` row matching `lift` and `probe`,
/// and (when `answered`) one `'answer'` referencing it.
fn assert_single_start(journal: &Path, lift: Option<i64>, probe: Option<&str>, answered: bool) {
    let starts = start_rows(journal);
    assert_eq!(starts.len(), 1, "starts: {starts:?}");
    assert_eq!(starts[0].lift, lift);
    if let Some(tok) = probe {
        assert_eq!(starts[0].probe, tok);
    }
    if answered {
        assert_eq!(answer_starts(journal), [starts[0].seq]);
    }
}

/// Drive `engine` into its held wait (`Status::Running`, 0 parks) and return
/// `(journal, run_id, effect_id, t0)`.
pub(super) fn drive_to_held(
    engine: &mut Engine,
    now: &Arc<Mutex<OffsetDateTime>>,
) -> (PathBuf, String, String, OffsetDateTime) {
    engine.drive().unwrap();
    assert_eq!(standing(engine), (Status::Running, 0));
    (
        engine.store.path().to_path_buf(),
        engine.run_id.clone(),
        effect_of(engine),
        *now.lock().unwrap(),
    )
}

/// Drive `engine` while capturing the clock instant of `before_hold_here`.
fn drive_recording_probe_time(
    engine: &mut Engine,
    now: &Arc<Mutex<OffsetDateTime>>,
) -> OffsetDateTime {
    let probe_at: Arc<Mutex<Option<OffsetDateTime>>> = Arc::new(Mutex::new(None));
    let (seen, probe_clock) = (Arc::clone(&probe_at), Arc::clone(now));
    super::super::probe::before_hold_here(Some(Box::new(move || {
        *seen.lock().unwrap() = Some(*probe_clock.lock().unwrap());
    })));
    engine.drive().unwrap();
    super::super::probe::before_hold_here(None);
    let at = probe_at.lock().unwrap().expect("probed");
    at
}

/// End and clear a saved peer probe hold id in `db` at `at`.
pub(super) fn end_saved_hold(
    slot: &Mutex<Option<brokkr_store::ProbeHoldId>>,
    db: &Path,
    at: OffsetDateTime,
) {
    if let Some(id) = slot.lock().unwrap().take() {
        Store::open(db)
            .unwrap()
            .end_probe_hold(Some(id), at)
            .unwrap();
    }
}

/// Drive an ordinary 60s wait on `claude/first`, running `on_first_slice`
/// after slice 1 completes.
fn drive_ordinary_first_slice(
    mut on_first_slice: impl FnMut(&Path, &str) + Send + Sync + 'static,
) -> (tempfile::TempDir, Engine, PathBuf, Arc<AtomicUsize>) {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, journal) = ordinary_lift_run(dir.path(), Probed::Answer, 60, 120);
    let (db, run) = (journal.clone(), engine.run_id.clone());
    let (clock, slices) = clock_on_slice(&now, true, move |n| {
        if n == 1 {
            on_first_slice(&db, &run);
        }
    });
    engine.cooldown.clock = clock;
    engine.drive().unwrap();
    (dir, engine, journal, slices)
}

/// Assert the standard refuse -> probe -> succeed retry log and no park.
fn assert_lifted_retry(dir: &Path, engine: &Engine) {
    assert_eq!(
        logs(dir, "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    retried_without_a_park(engine);
}

/// Drive the resumed engine, then hold its lifted retry to the one start
/// that consumed `grant`, on `effect_id`, `answered` or not.
fn drive_lifted_retry(
    (dir, journal): (&Path, &Path),
    resumed: &mut Engine,
    (grant, effect_id): (LiftId, &str),
    answered: bool,
) {
    resumed.drive().unwrap();
    assert_lifted_retry(dir, resumed);
    assert_single_start(journal, Some(grant.0), None, answered);
    assert_eq!(start_rows(journal)[0].effect_id, effect_id);
}

/// Decision 0106 ruling 3 (slice 0106c3a): after a probe's rate-limit refusal
/// writes round 2 in the same drive, the next probe's `'start'` row carries
/// round 2 rather than the terminal event's round 1.
#[test]
fn a_probe_after_a_refusal_in_its_drive_starts_at_the_current_round() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, _now, journal) =
        ordinary_lift_run(dir.path(), Probed::RefuseThenAnswer, 1, 30);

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
    let (mut engine, _now, _journal) = ordinary_lift_run(dir.path(), Probed::Answer, 1, 30);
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
    let mut fx = HeldLift::new(Probed::Answer, 60, rooted);
    fx.peer_row("peer-a1", fx.t0 + Duration::seconds(120));
    let max_before = max_cooldown_seq(&fx.journal);

    let grant_id = fx.grant(1, "tok-r1");
    assert!(*fx.now.lock().unwrap() < fx.until);
    fx.engine.drive().unwrap();

    assert_lifted_retry(fx.dir.path(), &fx.engine);
    let effect_failed = failed(&fx.engine)
        .into_iter()
        .filter(|e| e.payload["effect_id"].as_str() == Some(fx.effect_id.as_str()))
        .count();
    assert_eq!(effect_failed, 1, "probe spent no attempt");
    assert!(*fx.now.lock().unwrap() < fx.until, "retried before until");

    assert_single_start(&fx.journal, Some(grant_id.0), Some("tok-r1"), true);
    let starts = start_rows(&fx.journal);
    assert_eq!(starts[0].rounds, 1);
    assert!(starts[0].cleared_through_seq >= max_before);
    assert_eq!(hold_attempts(&fx.journal), ["tok-r1"]);
    assert_eq!(unended_holds(&fx.journal), 0);
    if let Some(at) = fx.reservation() {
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
    let mut fx = HeldLift::new(Probed::Answer, 60, rooted);
    let peer = second_run(fx.dir.path());
    let grant_id = fx.grant(1, "tok-contend");

    let peer_hold: Arc<Mutex<Option<brokkr_store::ProbeHoldId>>> = Arc::new(Mutex::new(None));
    let hold_attempts_seen = Arc::new(AtomicUsize::new(0));
    let res_at = fx.reservation();
    let (peer_slot, seen_calls, peer_db, peer_run, hook_res, t0, until) = (
        Arc::clone(&peer_hold),
        Arc::clone(&hold_attempts_seen),
        fx.journal.clone(),
        peer,
        res_at.clone(),
        fx.t0,
        fx.until,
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

    let (release_slot, release_db, run_id_check, effect_check) = (
        Arc::clone(&peer_hold),
        fx.journal.clone(),
        fx.run_id.clone(),
        fx.effect_id.clone(),
    );
    let (clock, slices) = clock_on_slice(&fx.now, false, move |n| {
        if n <= 2 {
            let store = Store::open(&release_db).unwrap();
            assert_eq!(
                store
                    .effect_lifts(&run_id_check, &effect_check)
                    .unwrap()
                    .unconsumed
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
        if n == 2 {
            end_saved_hold(&release_slot, &release_db, t0 + Duration::seconds(2));
        }
    });
    fx.engine.cooldown.clock = clock;

    fx.engine.drive().unwrap();
    super::super::probe::before_hold_here(None);

    assert_lifted_retry(fx.dir.path(), &fx.engine);
    assert_eq!(hold_attempts_seen.load(Ordering::SeqCst), 2);
    assert_eq!(slices.load(Ordering::SeqCst), 2);
    assert_own_answered_start(&fx.journal, &fx.run_id, grant_id, "tok-contend");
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
    let mut fx = HeldLift::new(Probed::Barrier, 60, false);
    let during_end = fx.t0 + Duration::seconds(50);
    let gates = fx.gates(7200);
    let peer = second_run_with_attempt(fx.dir.path(), Some("peer-a1"));
    let grant_id = fx.grant(1, "tok-during");
    let appender = spawn_during_probe_row(fx.dir.path(), fx.journal.clone(), peer, during_end);

    let (gates_check, stop_journal, stop_run, t0) = (
        Arc::clone(&gates),
        fx.journal.clone(),
        fx.run_id.clone(),
        fx.t0,
    );
    let (clock, checked_after) = clock_on_slice(&fx.now, false, move |n| {
        if n == 1 {
            let after = t0 + Duration::seconds(10);
            assert_both_cooling(&legs(&gates_check, after), "post-start row after answer");
            append_stop(&stop_journal, &stop_run);
        }
    });
    fx.engine.cooldown.clock = clock;

    fx.engine.drive().unwrap();
    appender.join().unwrap();

    assert_eq!(
        checked_after.load(Ordering::SeqCst),
        1,
        "run's own post-probe re-read must hold the route and re-enter wait"
    );
    assert_eq!(standing(&fx.engine).0, Status::Stopped);
    assert_single_start(&fx.journal, Some(grant_id.0), None, true);
    assert!(start_rows(&fx.journal)[0].cleared_through_seq < max_cooldown_seq(&fx.journal));
    assert_eq!(logs(fx.dir.path(), "work"), ["attempt:refuse", "probe"]);
}

/// Ruled test 4: without a grant, an unlifted wait before its `until` makes no
/// probe before `until`.
#[test]
fn an_unlifted_probe_before_its_until_still_waits() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, _journal) = ordinary_lift_run(dir.path(), Probed::Answer, 10, 30);
    let sample_dir = dir.path().to_path_buf();
    engine.cooldown.clock = clock_on_slice(&now, false, move |_| {
        assert_eq!(
            logs(&sample_dir, "work"),
            ["attempt:refuse"],
            "no probe may run while unlifted before until"
        );
    })
    .0;
    let probed_at = drive_recording_probe_time(&mut engine, &now);

    assert!(
        probed_at >= held_until(&engine),
        "unlifted probe must not run before until"
    );
    assert_lifted_retry(dir.path(), &engine);
}

/// Decision 0106: an ordinary wait's live engine reads a grant planted during
/// its slices, ends the remaining sleep early, probes once and retries on the
/// same effect.
#[test]
fn an_ordinary_wait_is_lifted_like_a_held_one() {
    own_engine!();
    let (dir, engine, journal, slices) = drive_ordinary_first_slice(|db, run| {
        let (eff, until) = failed_effect_and_until(db, run);
        plant_grant(db, run, &eff, 1, "tok-ordinary", until);
    });
    assert_lifted_retry(dir.path(), &engine);
    assert_eq!(
        slices.load(Ordering::SeqCst),
        1,
        "must wake on the first slice, well before the 60s wait"
    );
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].probe, "tok-ordinary");
    assert!(starts[0].lift.is_some());
}

/// Decision 0106: a held wait lifted before its `until` is driven by resume,
/// probes once on the same effect, and retries with no park.
#[test]
fn a_held_wait_lifted_early_probes_once_on_the_same_effect() {
    own_engine!();
    let fx = HeldLift::new(Probed::Answer, 60, false);
    let grant_id = fx.grant(1, "tok-held-early");
    drop(fx.engine);

    let (mut resumed, resumed_now) =
        resumed_at_clock(fx.dir.path(), fx.compiled, &fx.run_id, 2, fx.t0);
    let at = (fx.dir.path(), fx.journal.as_path());
    drive_lifted_retry(at, &mut resumed, (grant_id, &fx.effect_id), true);
    assert!(*resumed_now.lock().unwrap() < fx.until);
}

/// Decision 0106: a lift grant is consumed by its one probe and no longer
/// appears in `unconsumed_lifts` afterwards.
#[test]
fn a_lift_is_consumed_by_its_probe_once() {
    own_engine!();
    let mut fx = HeldLift::new(Probed::Answer, 60, false);
    let grant_id = fx.grant(1, "tok-once");

    assert_eq!(
        fx.engine
            .store
            .effect_lifts(&fx.run_id, &fx.effect_id)
            .unwrap()
            .unconsumed
            .len(),
        1
    );
    fx.engine.drive().unwrap();

    assert!(fx
        .engine
        .store
        .effect_lifts(&fx.run_id, &fx.effect_id)
        .unwrap()
        .unconsumed
        .is_empty());
    assert_single_start(&fx.journal, Some(grant_id.0), Some("tok-once"), false);
    assert_eq!(holds_written(&fx.journal), 1);
}

/// Decision 0106: after a lifted probe is rate-limited (writing round 2) and
/// the engine stops/crashes, a resume before round 2's `until` makes no second
/// probe because the consumed grant named round 1, not round 2.
#[test]
fn a_lift_then_a_rate_limit_refusal_then_a_crash_and_resume_before_the_new_until_makes_no_second_probe(
) {
    own_engine!();
    let mut fx = HeldLift::new(Probed::Refuse, 60, false);
    fx.grant(1, "tok-r1-refuse");
    fx.engine.drive().unwrap();
    assert_eq!(standing(&fx.engine), (Status::Running, 0));
    assert_eq!(logs(fx.dir.path(), "work"), ["attempt:refuse", "probe"]);
    assert_eq!(start_rows(&fx.journal).len(), 1);
    assert!(answer_starts(&fx.journal).is_empty());
    drop(fx.engine);

    let (mut resumed, _rnow) = resumed_at_clock(
        fx.dir.path(),
        fx.compiled,
        &fx.run_id,
        2,
        fx.t0 + Duration::seconds(1),
    );
    let err = resumed.drive().unwrap_err();
    assert!(
        matches!(err, EngineError::HeldWait(_)),
        "expected HeldWait before round 2 until, got {err}"
    );
    assert_eq!(logs(fx.dir.path(), "work"), ["attempt:refuse", "probe"]);
    assert_eq!(start_rows(&fx.journal).len(), 1);
}

/// Decision 0106: a direct (non-queued) run's lift is driven by `resume` and
/// probes once on the same effect.
#[test]
fn a_direct_runs_lift_is_driven_by_resume_and_probes_once_on_the_same_effect() {
    own_engine!();
    let fx = HeldLift::new(Probed::Answer, 60, false);
    let grant_id = fx.grant(1, "tok-direct");
    drop(fx.engine);

    let queued: i64 = rusqlite::Connection::open(&fx.journal)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM queue_entries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(queued, 0, "direct run has no queue entry");
    let (mut resumed, _rnow) = resumed_at_clock(fx.dir.path(), fx.compiled, &fx.run_id, 2, fx.t0);
    let at = (fx.dir.path(), fx.journal.as_path());
    drive_lifted_retry(at, &mut resumed, (grant_id, &fx.effect_id), false);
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
    let (mut resumed, rnow) = resumed_at_clock(dir.path(), compiled, &run_id, 120, base());
    resumed.drive().unwrap();

    assert_eq!(logs(dir.path(), "work"), ["probe", "attempt:succeed"]);
    assert!(*rnow.lock().unwrap() < until);
    assert_single_start(&journal, Some(grant_id.0), None, true);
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
    let (mut live, now, journal) = ordinary_lift_run(dir.path(), Probed::Answer, 60, 120);
    let compiled = live.bundle.clone();
    let run_id = live.run_id.clone();

    let comp_refused = Arc::new(Mutex::new(false));
    let (comp_flag, comp_dir, comp_journal, comp_run) = (
        Arc::clone(&comp_refused),
        dir.path().to_path_buf(),
        journal.clone(),
        run_id.clone(),
    );
    live.cooldown.clock = clock_on_slice(&now, true, move |n| {
        if n == 1 {
            let (eff, until) = failed_effect_and_until(&comp_journal, &comp_run);
            plant_grant(&comp_journal, &comp_run, &eff, 1, "tok-one-driver", until);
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
    })
    .0;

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
    let mut fx = HeldLift::new(Probed::Answer, 5, false);
    let grant2 = fx.grant(1, "tok-race");

    let stolen = Arc::new(AtomicUsize::new(0));
    let (stolen_flag, steal_db, steal_run, steal_eff, t0) = (
        Arc::clone(&stolen),
        fx.journal.clone(),
        fx.run_id.clone(),
        fx.effect_id.clone(),
        fx.t0,
    );
    super::super::probe::before_hold_here(Some(Box::new(move || {
        if stolen_flag.fetch_add(1, Ordering::SeqCst) == 0 {
            let mut store = Store::open(&steal_db).unwrap();
            let g = store
                .effect_lifts(&steal_run, &steal_eff)
                .unwrap()
                .unconsumed
                .remove(0);
            let hold = claude_first_hold(&steal_run, &steal_eff, &g.probe, t0);
            let first = store.hold_lifted_probe(&hold, &g, t0).unwrap();
            store.end_probe_hold(Some(first.hold()), t0).unwrap();
            let second = store.hold_lifted_probe(&hold, &g, t0).unwrap_err();
            assert!(matches!(
                second,
                StoreError::Queue(QueueRefusal::LiftAlreadyConsumed { lift }) if lift == grant2.0
            ));
        }
    })));
    fx.engine.drive().unwrap();
    super::super::probe::before_hold_here(None);
    assert!(*fx.now.lock().unwrap() >= fx.until);
    assert_eq!(
        logs(fx.dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    let starts2 = start_rows(&fx.journal);
    assert_eq!(starts2.len(), 2);
    assert_eq!(starts2[0].lift, Some(grant2.0));
    assert_eq!(starts2[1].lift, None);
}

/// Decision 0106: a stop journaled after a lift, before the probe runs, ends
/// the run at `Status::Stopped` without probing or consuming the grant.
#[test]
fn a_stop_after_a_lift_wins() {
    own_engine!();
    let mut fx = HeldLift::new(Probed::Answer, 60, false);
    fx.grant(1, "tok-stopped");
    append_stop(&fx.journal, &fx.run_id);

    fx.engine.drive().unwrap();
    assert_eq!(standing(&fx.engine).0, Status::Stopped);
    assert_eq!(logs(fx.dir.path(), "work"), ["attempt:refuse"]);
    assert!(start_rows(&fx.journal).is_empty());
    assert_eq!(
        fx.engine
            .store
            .effect_lifts(&fx.run_id, &fx.effect_id)
            .unwrap()
            .unconsumed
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
    let mut fx = HeldLift::new(Probed::Barrier, 60, false);
    fx.peer_row("peer-b1", fx.t0 + Duration::seconds(120));
    fx.grant(1, "tok-clear-before");

    let peer_during = second_run_with_attempt(fx.dir.path(), Some("peer-d1"));
    let during_end = fx.t0 + Duration::seconds(180);
    let appender =
        spawn_during_probe_row(fx.dir.path(), fx.journal.clone(), peer_during, during_end);

    let (stop_journal, stop_run) = (fx.journal.clone(), fx.run_id.clone());
    fx.engine.cooldown.clock = clock_on_slice(&fx.now, false, move |_| {
        append_stop(&stop_journal, &stop_run);
    })
    .0;

    fx.engine.drive().unwrap();
    appender.join().unwrap();

    let in_force = fx
        .engine
        .store
        .cooldowns_in_force(fx.t0 + Duration::seconds(10))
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
    let mut fx = HeldLift::new(Probed::Answer, 3600, false);
    fx.peer_row("peer-b1", fx.t0 + Duration::seconds(3600));
    let gates = fx.gates(7200);
    let at_10m = fx.t0 + Duration::seconds(600);
    assert_both_cooling(&legs(&gates, at_10m), "before lift");

    fx.grant(1, "tok-admit");
    fx.engine.drive().unwrap();
    retried_without_a_park(&fx.engine);

    assert!(
        fx.engine
            .store
            .cooldowns_in_force(at_10m)
            .unwrap()
            .is_empty(),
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
    let mut fx = HeldLift::new(Probed::Answer, 3600, false);
    let gates = fx.gates(7200);

    fx.grant(1, "tok-after");
    fx.engine.drive().unwrap();
    retried_without_a_park(&fx.engine);

    fx.peer_row("peer-after", fx.t0 + Duration::seconds(3600));
    let at_10m = fx.t0 + Duration::seconds(600);
    assert_eq!(fx.engine.store.cooldowns_in_force(at_10m).unwrap().len(), 1);
    assert_both_cooling(&legs(&gates, at_10m), "row recorded after lifted probe");
}

/// Decision 0106: a rate-limit refusal after a lift writes round 2 and waits;
/// a stale grant naming round 1 authorizes nothing, and a fresh grant naming
/// round 2 wakes the wait, probes round 2, and retries.
#[test]
fn a_refusal_after_a_lift_writes_a_new_round_and_waits_for_a_fresh_lift() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, journal) =
        ordinary_lift_run(dir.path(), Probed::RefuseThenAnswer, 60, 200);
    let (grant_db, grant_run) = (journal.clone(), engine.run_id.clone());
    let (clock, slices) = clock_on_slice(&now, true, move |n| {
        let (eff, until) = failed_effect_and_until(&grant_db, &grant_run);
        match n {
            1 => {
                plant_grant(&grant_db, &grant_run, &eff, 1, "tok-r1", until);
            }
            2 => {
                plant_grant(&grant_db, &grant_run, &eff, 1, "tok-stale-r1", until);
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
                    &eff,
                    2,
                    "tok-r2",
                    until + Duration::seconds(60),
                );
            }
            _ => {}
        }
    });
    engine.cooldown.clock = clock;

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
    let (dir, engine, _journal, _slices) = drive_ordinary_first_slice(|db, run| {
        insert_corrupt_lift_row(db, run);
    });
    drop(dir);
    assert_eq!(standing(&engine), (Status::AwaitingOperator, 1));
    assert!(
        park_reason(&engine).contains("the cool-down lifts for run"),
        "{}",
        park_reason(&engine)
    );

    let mut fx2 = HeldLift::new(Probed::Answer, 60, false);
    insert_corrupt_lift_row(&fx2.journal, &fx2.run_id);
    fx2.engine.drive().unwrap();
    assert_eq!(standing(&fx2.engine), (Status::AwaitingOperator, 1));
    assert!(
        park_reason(&fx2.engine).contains("the cool-down lifts for run"),
        "{}",
        park_reason(&fx2.engine)
    );

    let fx3 = HeldLift::new(Probed::Answer, 60, false);
    fx3.grant(1, "tok-bad-ep");
    let bad_ev = crate::envelope_builder::EnvelopeBuilder::new(
        EventType::EffectFailed,
        json!({"effect_id": fx3.effect_id, "waits": "not-an-array"}),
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
        until: fx3.until,
        rounds: 1,
        held: None,
    };
    assert!(matches!(
        fx3.engine.probe_gate(
            &[bad_ev],
            &fx3.effect_id,
            std::slice::from_ref(&wait3),
            &[],
            &wait3
        ),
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
    let run_slice = |prepare: &dyn Fn(&HeldLift) -> super::super::lift::LiftWater,
                     head_changed: bool| {
        let mut fx = HeldLift::new(Probed::Answer, 60, false);
        let (events, waits) = fx.events_and_waits();
        let expected_water = prepare(&fx);
        let sliced = SlicedWait {
            known: &known,
            slice: Duration::seconds(1),
            head_changed,
        };
        let (woke, slept, seen_lifts) = sliced.wait(&mut fx, &events, &waits);
        assert_eq!(woke, super::super::wait::Slept::Lifted);
        assert_eq!(
            slept,
            u32::from(!head_changed),
            "an updated journal head must check for the lift before sleeping"
        );
        if !head_changed {
            assert_eq!(seen_lifts, expected_water);
        }
        (fx, events, waits)
    };

    let (mut fx1, ev1, waits1) = run_slice(
        &|fx| {
            rusqlite::Connection::open(&fx.journal)
                .unwrap()
                .execute_batch("DROP TABLE provider_lifts;")
                .unwrap();
            super::super::lift::LiftWater::Unknown
        },
        false,
    );
    let park = fx1
        .engine
        .site_lifts(&ev1, &fx1.effect_id, &waits1)
        .unwrap_err();
    assert!(
        park.reason().contains("the cool-down lifts for run"),
        "{park}"
    );
    fx1.engine.drive().unwrap();
    assert_eq!(standing(&fx1.engine), (Status::AwaitingOperator, 1));
    assert!(
        park_reason(&fx1.engine).contains("provider_lifts"),
        "{}",
        park_reason(&fx1.engine)
    );

    for head_changed in [false, true] {
        let _ = run_slice(
            &|fx| super::super::lift::LiftWater::Known(fx.grant(1, "tok-wm").0),
            head_changed,
        );
    }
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

/// The partial-lift tests' two-site wait: site `a` ends at `+600s` and `b`
/// at `+60s`, both under a `700s` maximum, with the journal and the run id.
pub(super) fn late_a_early_b() -> (
    tempfile::TempDir,
    Engine,
    Arc<Mutex<OffsetDateTime>>,
    (PathBuf, String),
) {
    let dir = tempfile::tempdir().unwrap();
    let (engine, now, _compiled) = two_site_lift_engine(dir.path(), (600, 60), (700, 700));
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();
    (dir, engine, now, (journal, run_id))
}

fn assert_own_answered_start(journal: &Path, run_id: &str, gid: LiftId, token: &str) {
    let own: Vec<_> = start_rows(journal)
        .into_iter()
        .filter(|r| r.run_id == run_id)
        .collect();
    assert_eq!(own.len(), 1, "starts: {own:?}");
    assert_eq!(own[0].lift, Some(gid.0));
    assert_eq!(own[0].probe, token);
    assert_eq!(answer_starts(journal), [own[0].seq]);
}

pub(super) fn assert_panel_retried_once(dir: &Path) {
    assert_eq!(
        logs(dir, "a"),
        ["attempt:refuse", "probe", "attempt:succeed"],
        "site a must probe once and retry"
    );
    assert_eq!(
        logs(dir, "b"),
        ["attempt:refuse", "probe", "attempt:succeed"],
        "site b must probe once and retry"
    );
}

pub(super) struct HeldPanel {
    pub(super) dir: tempfile::TempDir,
    pub(super) compiled: crate::bundle::Bundle,
    pub(super) journal: PathBuf,
    pub(super) run_id: String,
    pub(super) t0: OffsetDateTime,
    pub(super) host_file: PathBuf,
    pub(super) gid: LiftId,
}

pub(super) fn held_panel_with_grant(
    waits: (u64, u64),
    maxes: (u64, u64),
    (site, provider, route, token): (&str, &str, &str, &str),
) -> HeldPanel {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, compiled) = two_site_lift_engine(dir.path(), waits, maxes);
    let (journal, run_id, effect_id, t0) = drive_to_held(&mut engine, &now);
    let until = site_until(&engine, site);
    drop(engine);
    let gid = plant_grant_for(
        &journal,
        (&run_id, &effect_id, site),
        (provider, route),
        (1, token, until),
    );
    let host_file = super::panel::route_host(dir.path(), (1, maxes.0), (1, maxes.1));
    HeldPanel {
        dir,
        compiled,
        journal,
        run_id,
        t0,
        host_file,
        gid,
    }
}

fn site_until(engine: &Engine, site: &str) -> OffsetDateTime {
    let entries = super::panel::wait_entries(&failed(engine)[0]);
    let raw = entries.iter().find(|w| w["site"] == site).unwrap()["until"]
        .as_str()
        .unwrap();
    OffsetDateTime::parse(raw, &Rfc3339).unwrap()
}

pub(super) fn resumed_panel_at(
    dir: &Path,
    compiled: &crate::bundle::Bundle,
    run_id: &str,
    host_file: &Path,
    at: OffsetDateTime,
) -> (Engine, Arc<Mutex<OffsetDateTime>>) {
    let mut engine = resume_engine(dir, compiled.clone(), run_id);
    engine.cooldown.host = Some(host_file.to_path_buf());
    let (engine, now) = with_clock(engine);
    *now.lock().unwrap() = at;
    (engine, now)
}

/// Fix round 0106c3ar1, L2: in a two-site wait where site `a` ends much later
/// (`+600s`) than site `b` (`+60s`), a grant for `a` probes `a` on slice 1,
/// carries `a`'s answer across the deferral without a second unlifted probe,
/// and retries at `b`'s `+60s` rather than sleeping to `a`'s `+600s`.
#[test]
fn a_partial_lift_on_a_two_site_wait_probes_only_the_lifted_site_early() {
    own_engine!();
    let (dir, mut engine, now, (journal, run_id)) = late_a_early_b();

    let grant_id: Arc<Mutex<Option<LiftId>>> = Arc::new(Mutex::new(None));
    let (g_slot, check_dir, db) = (
        Arc::clone(&grant_id),
        dir.path().to_path_buf(),
        journal.clone(),
    );
    let (clock, slices) = clock_on_slice(&now, true, move |n| {
        if n == 1 {
            let (eff, until) = failed_effect_and_until(&db, &run_id);
            let id = plant_grant_for(
                &db,
                (&run_id, &eff, "a"),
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
    });
    engine.cooldown.clock = clock;

    engine.drive().unwrap();
    let gid = grant_id.lock().unwrap().expect("grant planted on slice 1");
    let waited = slices.load(Ordering::SeqCst);
    assert!(
        (50..120).contains(&waited),
        "must retry at b's +60s, not a's +600s; slices={waited}"
    );
    assert_panel_retried_once(dir.path());
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 2, "expected one start per site: {starts:?}");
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
    let p = held_panel_with_grant((120, 60), (2, 2), ("b", "codex", "second", "tok-second-b"));
    let (dir, compiled, journal, run_id, t0, panel_host, gid) = (
        p.dir,
        p.compiled,
        p.journal,
        p.run_id,
        p.t0,
        p.host_file,
        p.gid,
    );
    let (mut resumed, rnow) = resumed_panel_at(dir.path(), &compiled, &run_id, &panel_host, t0);
    resumed.drive().unwrap();

    assert_eq!(standing(&resumed), (Status::Running, 0));
    assert_eq!(
        *rnow.lock().unwrap(),
        t0,
        "must not sleep site a's held wait"
    );
    assert_eq!(logs(dir.path(), "b"), ["attempt:refuse", "probe"]);
    assert_eq!(logs(dir.path(), "a"), ["attempt:refuse"]);
    assert_single_start(&journal, Some(gid.0), Some("tok-second-b"), true);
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

    let (mut again, _) = resumed_panel_at(
        dir.path(),
        &compiled,
        &run_id,
        &panel_host,
        t0 + Duration::seconds(1),
    );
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
    let (mut engine, now, journal) = ordinary_lift_run(dir.path(), Probed::Answer, 10, 30);
    let run_id = engine.run_id.clone();

    let (check_dir, db, run_check) = (dir.path().to_path_buf(), journal.clone(), run_id.clone());
    engine.cooldown.clock = clock_on_slice(&now, false, move |n| {
        assert_eq!(logs(&check_dir, "work"), ["attempt:refuse"]);
        if n == 1 {
            let (eff, until) = failed_effect_and_until(&db, &run_check);
            plant_grant_for(
                &db,
                (&run_check, &eff, ""),
                ("claude", "second"),
                (1, "tok-wrong-route", until),
            );
            plant_grant_for(
                &db,
                (&run_check, &eff, ""),
                ("codex", "first"),
                (1, "tok-wrong-provider", until),
            );
        }
    })
    .0;
    let probed_at = drive_recording_probe_time(&mut engine, &now);
    assert!(probed_at >= held_until(&engine));
    assert_lifted_retry(dir.path(), &engine);
    assert_single_start(&journal, None, None, false);
    let effect_id = effect_of(&engine);
    assert_eq!(
        engine
            .store
            .effect_lifts(&run_id, &effect_id)
            .unwrap()
            .unconsumed
            .len(),
        2
    );
}

/// Fail-closed coverage: even with an active lift grant for its cooled site,
/// `probe_gate` returns `ProbeGate::Held` while an additional fenced route
/// holds an unexpired cool-down row.
#[test]
fn a_lifted_probe_gate_holds_while_a_fenced_route_is_cooled() {
    own_engine!();
    let mut fx = HeldLift::new(Probed::Answer, 60, false);
    fx.grant(1, "tok-fenced");
    let peer = second_run_with_attempt(fx.dir.path(), Some("peer-fenced"));
    append_second_row_with(
        &fx.journal,
        &peer,
        ("codex", "second"),
        fx.t0 + Duration::seconds(120),
        FOLDABLE_PEER,
    );
    fx.engine
        .cooldown
        .fenced
        .push(("codex".into(), "second".into()));
    let (events, waits) = fx.events_and_waits();
    assert!(matches!(
        fx.engine
            .probe_gate(&events, &fx.effect_id, &waits, &[], &waits[0]),
        super::super::lift::ProbeGate::Held
    ));
}

/// Fix round 0106c3ar1, L2 (Case B): after the longer held site (`a`, `+600s`)
/// answers via a lift while `b` (`+120s`) stays held, a resume before `b`'s
/// `until` refuses naming `b` (not `a`), and a resume after `b`'s `until`
/// (still before `a`'s `+600s`) retries at once without blocking on `a`.
#[test]
fn a_lifted_held_site_does_not_block_later_resumes_and_retries_at_siblings_until() {
    own_engine!();
    let p = held_panel_with_grant((600, 120), (2, 2), ("a", "claude", "first", "tok-held-a"));
    let (dir, compiled, run_id, t0, panel_host) = (p.dir, p.compiled, p.run_id, p.t0, p.host_file);
    let (mut r1, r1_now) = resumed_panel_at(dir.path(), &compiled, &run_id, &panel_host, t0);
    r1.drive().unwrap();
    assert_eq!(standing(&r1), (Status::Running, 0));
    assert_eq!(*r1_now.lock().unwrap(), t0);
    assert_eq!(logs(dir.path(), "a"), ["attempt:refuse", "probe"]);
    assert_eq!(logs(dir.path(), "b"), ["attempt:refuse"]);
    drop(r1);

    let (mut r2, _) = resumed_panel_at(
        dir.path(),
        &compiled,
        &run_id,
        &panel_host,
        t0 + Duration::seconds(10),
    );
    let err = r2.drive().unwrap_err();
    assert!(
        matches!(err, EngineError::HeldWait(ref hw) if hw.provider == "codex" && hw.route == "second"),
        "answered site a must not mask remaining held site b, got {err:?}"
    );
    drop(r2);

    let after_b = t0 + Duration::seconds(125);
    let (mut r3, r3_now) = resumed_panel_at(dir.path(), &compiled, &run_id, &panel_host, after_b);
    r3.drive().unwrap();
    assert_eq!(
        *r3_now.lock().unwrap(),
        after_b,
        "must not sleep to answered site a's +600s until"
    );
    assert_panel_retried_once(dir.path());
}

/// Fix round 0106c3ar1, L2 (mixed held + ordinary): when the sole held site
/// (`a`, `+600s`) answers via a lift and its ordinary sibling (`b`, `+60s`)
/// defers, the drive stays alive to sleep `b`'s ordinary wait and retries at
/// `+60s` without double-probing `a`.
#[test]
fn a_lifted_held_site_with_an_ordinary_sibling_sleeps_the_sibling_and_retries() {
    own_engine!();
    let p = held_panel_with_grant((600, 60), (2, 200), ("a", "claude", "first", "tok-mixed-a"));
    let (mut resumed, rnow) =
        resumed_panel_at(p.dir.path(), &p.compiled, &p.run_id, &p.host_file, p.t0);
    resumed.drive().unwrap();
    assert!(
        *rnow.lock().unwrap() < p.t0 + Duration::seconds(120),
        "must retry at ordinary sibling b's +60s, not a's +600s"
    );
    assert_panel_retried_once(p.dir.path());
}

/// Fix round 0106c3ar1, L2 (re-cooled route): if a peer records a new row on
/// the lifted site's route while its sibling is still waiting, the carried
/// answer is evicted so the lifted site re-probes after the peer row passes.
#[test]
fn a_lifted_answer_is_evicted_if_its_route_is_recooled_before_its_sibling() {
    own_engine!();
    let (dir, mut engine, now, (journal, run_id)) = late_a_early_b();
    let peer = second_run_with_attempt(dir.path(), Some("peer-recool"));
    let db = journal.clone();
    let peer_end = *now.lock().unwrap() + Duration::seconds(90);
    let (clock, slices) = clock_on_slice(&now, true, move |n| {
        if n == 1 {
            let (eff, until) = failed_effect_and_until(&db, &run_id);
            plant_grant_for(
                &db,
                (&run_id, &eff, "a"),
                ("claude", "first"),
                (1, "tok-recool-a", until),
            );
        } else if n == 2 {
            append_second_row_with(&db, &peer, ("claude", "first"), peer_end, FOLDABLE_PEER);
        }
    });
    engine.cooldown.clock = clock;
    engine.drive().unwrap();
    let waited = slices.load(Ordering::SeqCst);
    assert!(
        (80..150).contains(&waited),
        "must wait for peer's +90s row, not a's +600s; slices={waited}"
    );
    assert_eq!(
        logs(dir.path(), "a"),
        ["attempt:refuse", "probe", "probe", "attempt:succeed"],
        "evicted site a must re-probe after the peer row passes"
    );
}

/// Fix round 0106c3ar1 (deferred-lifted-hold-ends-drive): when a peer takes a
/// standing probe hold between `wait_round`'s snapshot and `probe_gate`, the
/// lifted held site defers back to the sliced wait rather than ending the
/// drive quietly with its grant unconsumed.
#[test]
fn a_lifted_site_deferred_by_a_peer_hold_at_probe_gate_waits_and_consumes_its_grant() {
    own_engine!();
    let mut fx = HeldLift::new(Probed::Answer, 60, false);
    let gid = fx.grant(1, "tok-defer-gate");
    let peer_run = second_run(fx.dir.path());
    let peer_hold: Arc<Mutex<Option<brokkr_store::ProbeHoldId>>> = Arc::new(Mutex::new(None));
    let route_reads = Arc::new(AtomicUsize::new(0));
    let (slot, reads, db, t0, until) = (
        Arc::clone(&peer_hold),
        Arc::clone(&route_reads),
        fx.journal.clone(),
        fx.t0,
        fx.until,
    );
    super::held_start::before_route_here(Some(Box::new(move |_, _| {
        // Calls 0..=1 are `wait_round`'s snapshots (clear); call 2 is `probe_gate` (peer holds).
        if reads.fetch_add(1, Ordering::SeqCst) == 2 {
            let held = plant_peer_lifted_hold(&db, &peer_run, t0, until);
            *slot.lock().unwrap() = Some(held.hold());
        }
    })));
    let (release_slot, release_db) = (Arc::clone(&peer_hold), fx.journal.clone());
    let (clock, slices) = clock_on_slice(&fx.now, true, move |_| {
        end_saved_hold(&release_slot, &release_db, t0 + Duration::seconds(1));
    });
    fx.engine.cooldown.clock = clock;
    fx.engine.drive().unwrap();
    super::held_start::before_route_here(None);

    assert!(slices.load(Ordering::SeqCst) >= 1, "must wait in slices");
    assert_lifted_retry(fx.dir.path(), &fx.engine);
    assert_own_answered_start(&fx.journal, &fx.run_id, gid, "tok-defer-gate");
}

/// Fix round 0106c3ar1 (held-wait-lift-route-wide): when an ordinary site and
/// a held site share the same route, a grant naming only the ordinary site
/// does not lift the held wait; a grant naming the held site itself does.
#[test]
fn a_grant_for_an_ordinary_site_sharing_a_held_sites_route_still_refuses_held_wait() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let verdicts = ["refuse", "succeed"];
    let a = driver(
        dir.path(),
        "a",
        &verdicts,
        Probed::Answer,
        Some(2),
        "claude",
        "first",
    );
    let b = driver(
        dir.path(),
        "b",
        &verdicts,
        Probed::Answer,
        Some(120),
        "claude",
        "first",
    );
    let host_file = super::panel::route_host(dir.path(), (1, 5), (1, 5));
    let engine = super::panel::panel_engine(
        dir.path(),
        super::panel::two_candidate_panel(a, b),
        2,
        host_file.clone(),
    );
    let compiled = engine.bundle.clone();
    let (mut engine, now) = with_clock(engine);
    let (journal, run_id, effect_id, t0) = drive_to_held(&mut engine, &now);
    let (a_until, b_until) = (site_until(&engine, "a"), site_until(&engine, "b"));
    drop(engine);

    plant_grant_for(
        &journal,
        (&run_id, &effect_id, "a"),
        ("claude", "first"),
        (1, "tok-ordinary-shared", a_until),
    );
    let (mut r1, _) = resumed_panel_at(dir.path(), &compiled, &run_id, &host_file, t0);
    assert!(
        matches!(r1.drive(), Err(EngineError::HeldWait(_))),
        "grant for ordinary site a must not lift held site b on the same route"
    );
    drop(r1);

    plant_grant_for(
        &journal,
        (&run_id, &effect_id, "b"),
        ("claude", "first"),
        (1, "tok-held-shared", b_until),
    );
    let (mut r2, _) = resumed_panel_at(dir.path(), &compiled, &run_id, &host_file, t0);
    r2.drive().unwrap();
    assert_panel_retried_once(dir.path());
}

/// One sliced wait over a [`HeldLift`]'s effect, every sleep taking
/// `slice`, its journal head sampled one event behind when `head_changed`.
struct SlicedWait<'a> {
    known: &'a super::super::lift::ActiveLifts,
    slice: Duration,
    head_changed: bool,
}

impl SlicedWait<'_> {
    /// How the wait woke, the slices it slept and the lift water it last saw.
    fn wait(
        &self,
        fx: &mut HeldLift,
        events: &[brokkr_core::EventEnvelope],
        waits: &[brokkr_core::ProviderWait],
    ) -> (
        super::super::wait::Slept,
        u32,
        super::super::lift::LiftWater,
    ) {
        let (clock, slept) = super::held_charge::sleeping(&fx.now, self.slice, |_, _| {});
        fx.engine.cooldown.clock = clock;
        let mut watch = super::super::lift::SliceWatch {
            events,
            effect_id: &fx.effect_id,
            waits,
            known: self.known,
            seen_lifts: super::super::lift::LiftWater::Unknown,
            seen_high: self
                .head_changed
                .then(|| fx.engine.store.high_water(&fx.engine.run_id).unwrap() - 1),
        };
        let woke = fx.engine.wait_in_slices(&mut watch, fx.until).unwrap();
        let slept = *slept.lock().unwrap();
        (woke, slept, watch.seen_lifts)
    }
}

/// A journal head that moved since the wait sampled it wakes the wait only
/// for a new lift: with none standing, the wait sleeps out its remainder.
#[test]
fn a_moved_head_without_a_new_lift_keeps_the_wait_sleeping() {
    own_engine!();
    let known = super::super::lift::ActiveLifts::empty();
    let mut fx = HeldLift::new(Probed::Answer, 60, false);
    let (events, waits) = fx.events_and_waits();
    let sliced = SlicedWait {
        known: &known,
        slice: Duration::seconds(30),
        head_changed: true,
    };
    let (woke, slept, _) = sliced.wait(&mut fx, &events, &waits);
    assert_eq!((woke, slept), (super::super::wait::Slept::Ended, 2));
}
