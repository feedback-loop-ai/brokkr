//! Decision 0106 ruling 3 (slice 0106c2): every probe the engine holds a route
//! for writes its `provider_lift_probes` `'start'` row in its hold's own
//! `Immediate` transaction (with `lift` NULL and `probe` equal to its attempt
//! id), and an answered probe whose tree is proven ended writes its `'answer'`
//! row in the same `Immediate` transaction that ends its hold. Nothing else
//! writes an answer, and an unanswered start clears nothing.

use std::path::Path;

use time::Duration;

use super::held_charge::hold_route;
use super::held_deadline::{pausing_at, SAMPLE};
use super::held_park::park_unsettled_answered_probe;
use super::held_route::{acting_on_read, holds_written, legs, probing, unended_holds};
use super::held_settlement::{alive, pid_in, written};
use super::held_wait::{effect_of, standing};
use super::panel::two_route_engine;
use super::probe_rounds::second_run;
use super::*;
use crate::admission::Capacity;

/// One `'start'` row read from `provider_lift_probes`.
#[derive(Debug, PartialEq, Eq)]
struct StartRow {
    seq: i64,
    probe: String,
    lift: Option<i64>,
    run_id: String,
    effect_id: String,
    site: String,
    rounds: i64,
    provider: String,
    route: String,
    cleared_through_seq: i64,
}

/// Every `'start'` row in `provider_lift_probes`, in `seq` order.
fn start_rows(journal: &Path) -> Vec<StartRow> {
    rusqlite::Connection::open(journal)
        .unwrap()
        .prepare(
            "SELECT seq, probe, lift, run_id, effect_id, site, rounds, provider, route,
                    cleared_through_seq
             FROM provider_lift_probes
             WHERE kind = 'start'
             ORDER BY seq",
        )
        .unwrap()
        .query_map([], |r| {
            Ok(StartRow {
                seq: r.get(0)?,
                probe: r.get(1)?,
                lift: r.get(2)?,
                run_id: r.get(3)?,
                effect_id: r.get(4)?,
                site: r.get(5)?,
                rounds: r.get(6)?,
                provider: r.get(7)?,
                route: r.get(8)?,
                cleared_through_seq: r.get(9)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Every `'answer'` row's `start_seq` in `provider_lift_probes`, in `seq` order.
fn answer_starts(journal: &Path) -> Vec<i64> {
    rusqlite::Connection::open(journal)
        .unwrap()
        .prepare("SELECT start_seq FROM provider_lift_probes WHERE kind = 'answer' ORDER BY seq")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The `attempt_id` of every `probe_holds` row, in `seq` order.
fn hold_attempts(journal: &Path) -> Vec<String> {
    rusqlite::Connection::open(journal)
        .unwrap()
        .prepare("SELECT attempt_id FROM probe_holds ORDER BY seq")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Highest `provider_cooldowns.seq` in `journal`.
fn max_cooldown_seq(journal: &Path) -> i64 {
    rusqlite::Connection::open(journal)
        .unwrap()
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM provider_cooldowns",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

/// Create a foldable peer run in `dir/forge.db` at `Cursor::ExecuteEffect`
/// with one started attempt, ready for a terminal refusal row that does not
/// disturb `Gates`'s fold or concurrency budget.
fn foldable_peer(dir: &Path) -> String {
    let store = brokkr_store::Store::open(&dir.join("forge.db")).unwrap();
    let mut peer = Engine::start(
        store,
        crate::engine::tests::bundle(dir, single_body(vec!["other".into()])),
        "Another feature",
        None,
    )
    .unwrap();
    request_effect(&mut peer);
    peer.append(
        EventType::EffectStarted,
        json!({"effect_id": "effect", "attempt_id": "peer-a1", "driver": "d"}),
        Some("peer-a1".into()),
    )
    .unwrap();
    peer.run_id
}

/// Append a foldable cool-down refusal row for `peer` on `claude/first` ending
/// at `until`, then stop `peer` so `Gates` counts zero extra running runs.
fn append_peer_cooldown(journal: &Path, peer: &str, until: OffsetDateTime) {
    let mut store = brokkr_store::Store::open(journal).unwrap();
    store
        .append_with_cooldowns(
            brokkr_store::CooldownAppend {
                run_id: peer,
                fenced: None,
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "effect",
                    "attempt_id": "peer-a1",
                    "error": "peer refused",
                    "waits": [{
                        "provider": "claude", "route": "first",
                        "words": "peer refused", "seconds": 5,
                        "until": until.format(&Rfc3339).unwrap(), "rounds": 1
                    }]
                }),
                causation_id: None,
                attempt_id: Some("peer-a1".into()),
            },
            &[brokkr_store::Cooling {
                site: String::new(),
                provider: "claude".into(),
                route: "first".into(),
                until_at: until,
                reason: "peer refused".into(),
                retry_after_seconds: None,
                rounds: 1,
                held: None,
            }],
        )
        .unwrap();
    store
        .append_with_cooldowns(
            brokkr_store::CooldownAppend {
                run_id: peer,
                fenced: None,
                event_type: EventType::RunStopped,
                payload: json!({"reason": "done"}),
                causation_id: None,
                attempt_id: None,
            },
            &[],
        )
        .unwrap();
}

/// Assert that both the pass and the claim refuse `claude/first` as cooling down.
fn assert_both_cooling(legs: &super::held_route::Legs, label: &str) {
    for leg in legs {
        assert!(
            matches!(leg, Err(Capacity::CoolingDown { .. })),
            "{label}: expected CoolingDown, got {leg:?}"
        );
    }
}

/// An answered probe writes one `'start'` row (with its hold, `lift` NULL,
/// `probe` equal to its attempt id) and one `'answer'` row naming that start.
#[test]
fn an_answered_probe_writes_one_start_and_one_answer() {
    own_engine!();
    let (dir, mut engine, _now, _probe_at, _gates) = probing(Probed::Answer);
    let journal = engine.store.path().to_path_buf();
    let max_before = max_cooldown_seq(&journal);

    engine.drive().unwrap();
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    assert_eq!((holds_written(&journal), unended_holds(&journal)), (1, 0));

    let attempts = hold_attempts(&journal);
    let starts = start_rows(&journal);
    assert_eq!(
        starts,
        [StartRow {
            seq: starts[0].seq,
            probe: attempts[0].clone(),
            lift: None,
            run_id: engine.run_id.clone(),
            effect_id: effect_of(&engine),
            site: String::new(),
            rounds: 1,
            provider: "claude".into(),
            route: "first".into(),
            cleared_through_seq: max_before,
        }]
    );
    assert_eq!(answer_starts(&journal), [starts[0].seq]);
}

/// A rate-limited probe writes its `'start'` row with its hold and its next
/// cool-down round (ending the hold in the round's transaction), and leaves
/// its start unanswered. Removal control: write an answer on `Probe::Extended`
/// too, and `answer_starts` is non-empty.
#[test]
fn a_rate_limited_probe_writes_a_start_and_no_answer() {
    own_engine!();
    let (_dir, mut engine, _now, _probe_at, _gates) = probing(Probed::Refuse);
    let journal = engine.store.path().to_path_buf();
    let seq = failed(&engine)[0].seq;

    engine.drive().unwrap();
    assert_eq!(standing(&engine), (Status::Running, 0));
    assert_eq!(
        engine
            .store
            .cooldown_rounds(&engine.run_id, seq, "")
            .unwrap()
            .len(),
        2
    );
    assert_eq!((holds_written(&journal), unended_holds(&journal)), (1, 0));
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].lift, None);
    assert_eq!(answer_starts(&journal), Vec::<i64>::new());
}

/// Every parked probe end — a provider refusal of another class, a late probe
/// whose deadline passed before spawn, and an unspawned probe — wrote its
/// `'start'` row with its hold and writes no `'answer'` row.
#[test]
fn a_parked_probe_writes_no_answer() {
    own_engine!();

    // 1. Provider refusal of another class.
    {
        let (_dir, mut engine, _now, _probe_at, _gates) = probing(Probed::OtherRefusal);
        let journal = engine.store.path().to_path_buf();
        engine.drive().unwrap();
        assert_eq!(standing(&engine), (Status::AwaitingOperator, 1));
        assert_eq!((holds_written(&journal), unended_holds(&journal)), (1, 0));
        assert_eq!(start_rows(&journal).len(), 1);
        assert_eq!(answer_starts(&journal), Vec::<i64>::new());
    }

    // 2. Late probe whose deadline passed before spawn.
    {
        let (_dir, mut engine, now, _probe_at, _gates) = probing(Probed::Answer);
        let journal = engine.store.path().to_path_buf();
        let pause = (SAMPLE, Duration::milliseconds(3_300));
        engine.cooldown.clock = pausing_at(&now, journal.clone(), pause);
        engine.drive().unwrap();
        assert_eq!(standing(&engine), (Status::AwaitingOperator, 1));
        assert!(park_reason(&engine).contains("was not spawned: its deadline"));
        assert_eq!((holds_written(&journal), unended_holds(&journal)), (1, 0));
        assert_eq!(start_rows(&journal).len(), 1);
        assert_eq!(answer_starts(&journal), Vec::<i64>::new());
    }

    // 3. Unspawned probe whose driver command cannot spawn.
    {
        let dir = tempfile::tempdir().unwrap();
        let engine = journaled(
            dir.path(),
            single_body(vec!["missing-driver".into()]),
            wait_value(base(), 1),
        );
        let (mut engine, _now) = with_clock_at(engine, base());
        let journal = engine.store.path().to_path_buf();
        engine.drive().unwrap();
        assert!(park_reason(&engine).contains("did not spawn"));
        assert_eq!((holds_written(&journal), unended_holds(&journal)), (1, 0));
        assert_eq!(start_rows(&journal).len(), 1);
        assert_eq!(answer_starts(&journal), Vec::<i64>::new());
    }
}

/// A probe kept from its route by a contended hold (`ProbeHoldContended`,
/// `Probe::Held`) writes neither a `'start'` nor an `'answer'` row.
#[test]
fn a_probe_kept_from_its_route_writes_neither() {
    own_engine!();
    let (dir, mut engine, _now, probe_at, _gates) = probing(Probed::Answer);
    let journal = engine.store.path().to_path_buf();
    let peer = second_run(dir.path());
    let run_id = engine.run_id.clone();
    let planted = Arc::new(Mutex::new(false));
    let (flag, peer_journal) = (Arc::clone(&planted), journal.clone());
    super::super::probe::before_hold_here(Some(Box::new(move || {
        let mut done = flag.lock().unwrap();
        if !*done {
            *done = true;
            hold_route(
                &peer_journal,
                (&peer, "peer-hold"),
                ("claude", "first"),
                probe_at,
            );
        }
    })));
    engine.drive().unwrap();
    super::super::probe::before_hold_here(None);

    assert!(*planted.lock().unwrap(), "before_hold_here never ran");
    assert_eq!(logs(dir.path(), "work"), ["attempt:refuse"]);
    assert_eq!(standing(&engine), (Status::AwaitingOperator, 1));
    let own_holds: i64 = rusqlite::Connection::open(&journal)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM probe_holds WHERE run_id = ?1",
            [&run_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(own_holds, 0, "contended probe wrote a hold");
    let own_starts: Vec<StartRow> = start_rows(&journal)
        .into_iter()
        .filter(|row| row.run_id == run_id)
        .collect();
    assert_eq!(own_starts, [], "contended probe wrote a start");
    assert_eq!(answer_starts(&journal), Vec::<i64>::new());
}

/// A probe that emitted an answer checkpoint whose process tree is left
/// `Cleanup::Unresolved` parks in `probe_end` before any `Probe::Answered` can
/// arise (`Probe::Answered` implies `Cleanup::Settled`): its hold stands, no
/// `'answer'` row is written, and settling its hold via `settle_probe_holds`
/// ends the hold without writing an answer.
#[test]
fn a_probe_parked_with_an_unsettled_tree_writes_no_answer_even_when_reaped() {
    own_engine!();
    let (_dir, mut engine, probe_at, _gates, ended) = park_unsettled_answered_probe("lingering");
    let journal = engine.store.path().to_path_buf();
    let run = engine.run_id.clone();

    assert!(matches!(ended, super::super::Probe::Parked(_)));
    assert_eq!(unended_holds(&journal), 1);
    assert_eq!(start_rows(&journal).len(), 1);
    assert_eq!(answer_starts(&journal), Vec::<i64>::new());

    engine
        .store
        .settle_probe_holds(&run, &["lingering".into()], probe_at)
        .unwrap();
    assert_eq!(unended_holds(&journal), 0);
    assert_eq!(answer_starts(&journal), Vec::<i64>::new());
}

/// A probe that answers and lingers through grace (`held_settlement.rs:160`
/// shape) holds its route with no `'answer'` row while its driver process still
/// lives; once the watchdog kills and reaps the tree (`Cleanup::Settled`),
/// `probe_ended` sees `Settled` + `Probe::Answered`, ends the hold with one
/// `'answer'` row referencing its `'start'`, and retries the effect.
#[test]
fn a_lingering_answered_probe_writes_its_answer_only_after_it_is_reaped() {
    own_engine!();
    let (dir, mut engine, _now, _probe_at, _gates) = probing(Probed::AnswerThenLinger);
    let journal = engine.store.path().to_path_buf();
    let watch_journal = journal.clone();
    let answered = dir.path().join("work.answered");
    let pid_file = dir.path().join("work.pid");
    let watch = std::thread::spawn(move || {
        written(&answered);
        let pid = pid_in(&pid_file);
        let mut observed = Vec::new();
        while alive(pid) {
            let state = (
                unended_holds(&watch_journal),
                answer_starts(&watch_journal).len(),
            );
            if alive(pid) {
                observed.push(state);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        observed
    });
    engine.drive().unwrap();
    let seen = watch.join().unwrap();
    assert!(!seen.is_empty(), "never observed lingering answered probe");
    assert!(
        seen.iter()
            .all(|&(holds, answers)| holds == 1 && answers == 0),
        "answer row appeared while tree still lingered: {seen:?}"
    );

    let starts = start_rows(&journal);
    assert_eq!(unended_holds(&journal), 0);
    assert_eq!(starts.len(), 1);
    assert_eq!(answer_starts(&journal), [starts[0].seq]);
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
}

/// A crash between a probe's hold+start and its answer leaves an unanswered
/// start row that clears nothing for either `Store::cooldowns_in_force` (the
/// pass) or the claim: both return the exact pre-crash readings.
#[test]
fn a_crash_between_the_start_and_the_answer_clears_nothing() {
    own_engine!();
    let (dir, mut engine, now, probe_at, gates) = probing(Probed::Answer);
    let journal = engine.store.path().to_path_buf();
    let peer = foldable_peer(dir.path());
    append_peer_cooldown(&journal, &peer, probe_at);
    let early = probe_at - Duration::seconds(1);

    let before_in_force = engine.store.cooldowns_in_force(early).unwrap();
    assert_eq!(
        before_in_force.len(),
        2,
        "expected both the run's own row and the peer's row before the crash"
    );
    let before_legs = legs(&gates, early);
    assert_both_cooling(&before_legs, "before crash");

    let done = dir.path().join("work.done");
    engine.cooldown.clock = acting_on_read(&now, move |_| {
        if done.exists() {
            panic!("simulated crash before answer");
        }
    });
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.drive()));
    assert!(crashed.is_err(), "engine did not crash before answering");

    // Settle the crashed hold so only the unanswered `'start'` row remains.
    let attempts = hold_attempts(&journal);
    assert_eq!(attempts.len(), 1);
    engine
        .store
        .settle_probe_holds(&engine.run_id, &attempts, probe_at)
        .unwrap();
    assert_eq!(unended_holds(&journal), 0);
    assert_eq!(start_rows(&journal).len(), 1);
    assert_eq!(answer_starts(&journal), Vec::<i64>::new());

    assert_eq!(
        engine.store.cooldowns_in_force(early).unwrap(),
        before_in_force,
        "unanswered start changed the cool-down rows read at {early}"
    );
    assert_eq!(
        legs(&gates, early),
        before_legs,
        "unanswered start changed the admission gates' reading at {early}"
    );
}

/// An answered probe clears another run's cool-down row recorded before the
/// probe's start (whose own end is at or before the start) for every reader
/// reading at an instant before that end — both `Store::cooldowns_in_force`
/// (the pass) and the claim. Removal control: drop the answer, and both
/// readers still see the route cooling down at `early`.
#[test]
fn an_answered_probe_clears_the_rows_before_its_start_for_every_reader() {
    own_engine!();
    let (dir, mut engine, _now, probe_at, gates) = probing(Probed::Answer);
    let journal = engine.store.path().to_path_buf();
    let peer = foldable_peer(dir.path());
    append_peer_cooldown(&journal, &peer, probe_at);
    let early = probe_at - Duration::seconds(1);

    // Before the probe answers, both the pass and the claim hold the route at `early`.
    assert_eq!(engine.store.cooldowns_in_force(early).unwrap().len(), 2);
    assert_both_cooling(&legs(&gates, early), "before probe answered");

    engine.drive().unwrap();
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    // After the probe answered, rows at or below its start's snapshot are cleared
    // even when read at `early`, before those rows' stored ends.
    assert_eq!(engine.store.cooldowns_in_force(early).unwrap(), []);
    assert_eq!(legs(&gates, early), [Ok(()), Ok(())]);
    assert_eq!(answer_starts(&journal).len(), 1);
}

/// A cool-down row recorded after the probe's start and before its answer has
/// a higher `seq` than `cleared_through_seq` and still holds the route for
/// both the pass and the claim after the probe answers.
#[test]
fn a_row_recorded_during_the_probe_still_holds_the_route() {
    own_engine!();
    let (dir, mut engine, _now, probe_at, gates) = probing(Probed::Barrier);
    let journal = engine.store.path().to_path_buf();
    let peer = foldable_peer(dir.path());
    let started = dir.path().join("work.started");
    let release = dir.path().join("work.release");
    let during_end = probe_at + Duration::seconds(60);
    let during_journal = journal.clone();
    let appender = std::thread::spawn(move || {
        written(&started);
        append_peer_cooldown(&during_journal, &peer, during_end);
        std::fs::write(release, "").unwrap();
    });

    engine.drive().unwrap();
    appender.join().unwrap();

    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(answer_starts(&journal), [starts[0].seq]);
    assert!(
        starts[0].cleared_through_seq < max_cooldown_seq(&journal),
        "during-probe row must have higher seq than start snapshot"
    );
    assert_eq!(unended_holds(&journal), 0);

    let after = probe_at + Duration::seconds(10);
    let in_force = engine.store.cooldowns_in_force(after).unwrap();
    assert_eq!(in_force.len(), 1);
    assert_eq!(in_force[0].until_at, during_end);
    assert_both_cooling(&legs(&gates, after), "row recorded during probe");
}

/// Each cooled panel member's probe writes its own `'start'` row (naming its
/// site, provider, route and attempt) and its own `'answer'` row.
#[test]
fn each_panel_members_probe_writes_its_own_start_and_answer() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let mut engine = two_route_engine(
        dir.path(),
        &["refuse", "succeed"],
        &["refuse", "succeed"],
        Probed::Answer,
        Probed::Answer,
        2,
    );
    let journal = engine.store.path().to_path_buf();
    engine.drive().unwrap();
    assert_eq!(
        logs(dir.path(), "a"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    assert_eq!(
        logs(dir.path(), "b"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    assert_eq!((holds_written(&journal), unended_holds(&journal)), (2, 0));

    let starts = start_rows(&journal);
    let answers = answer_starts(&journal);
    assert_eq!(starts.len(), 2);
    assert_ne!(starts[0].probe, starts[1].probe);
    let sites: Vec<(&str, &str, &str, Option<i64>, i64)> = starts
        .iter()
        .map(|s| {
            (
                s.site.as_str(),
                s.provider.as_str(),
                s.route.as_str(),
                s.lift,
                s.rounds,
            )
        })
        .collect();
    assert_eq!(
        sites,
        [
            ("a", "claude", "first", None, 1),
            ("b", "codex", "second", None, 1),
        ]
    );
    assert_eq!(answers, [starts[0].seq, starts[1].seq]);
}
