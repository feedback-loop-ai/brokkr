//! Decision 0106 ruling 3 (slice 0106c3b): end-to-end driven operator lifts.

use std::sync::{Arc, Mutex};

use brokkr_core::envelope::EventType;
use brokkr_core::fold::{fold, Cursor, OperatorCommand, Run, Status};
use brokkr_store::Store;
use time::Duration;

use super::held_wait::{effect_of, retried_without_a_park, standing};
use super::lift::{clock_on_slice, drive_to_held, ordinary_lift_run, resumed_at_clock};
use super::panel::{
    indeterminate_once, last_terminal, member, panel_engine, resume_run, route_host,
};
use super::probe_rows::start_rows;
use super::*;
use crate::engine::operator::{operator_command, operator_command_racing, FencedCommandOutcome};
use crate::engine::EngineError;

/// Decision 0106 ruling 3: `retry` on a waiting run journals `lift`, keeps the
/// same open effect and writes one grant per cooled site; `retry` on a parked
/// run accepts `retry`, moves to `RequestEffect` and requests a new effect.
#[test]
fn retry_on_a_waiting_run_lifts_it_and_retry_on_a_parked_run_requests_a_new_effect() {
    own_engine!();
    // Waiting run: held wait -> operator retry -> lift grant -> resume probes same effect.
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, _) = ordinary_lift_run(dir.path(), Probed::Answer, 60, 2);
    let compiled = engine.bundle.clone();
    let (journal, run_id, effect_id, t0) = drive_to_held(&mut engine, &now);

    let mut store = Store::open(&journal).unwrap();
    let outcome = operator_command(
        &mut store,
        &run_id,
        OperatorCommand::Retry,
        "operator",
        "quota raised",
    )
    .unwrap();
    assert!(matches!(outcome, FencedCommandOutcome::Accepted { .. }));

    let events = store.load(&run_id).unwrap();
    let commanded = events
        .iter()
        .rev()
        .find(|e| e.event_type == EventType::OperatorCommanded)
        .unwrap();
    assert_eq!(commanded.payload["command"], "lift");
    let state = fold(&events).unwrap();
    assert!(matches!(
        state.run,
        Run::Running(Cursor::ExecuteEffect { effect_id: ref open, .. }) if open == &effect_id
    ));
    let grants = store.effect_lifts(&run_id, &effect_id).unwrap().unconsumed;
    assert_eq!(grants.len(), 1);
    assert_eq!((grants[0].site.as_str(), grants[0].rounds), ("", 1));

    let (mut resumed, _) = resumed_at_clock(dir.path(), compiled, &run_id, 2, t0);
    resumed.drive().unwrap();
    retried_without_a_park(&resumed);
    assert_eq!(effect_of(&resumed), effect_id);
    assert_eq!(
        logs(dir.path(), "work"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );

    // Parked run: attempt-cap park -> operator retry -> RequestEffect -> new effect id.
    let dir2 = tempfile::tempdir().unwrap();
    let cmd = driver(
        dir2.path(),
        "work",
        &["refuse", "succeed"],
        Probed::Answer,
        Some(1),
        "claude",
        "first",
    );
    let mut parked_engine = started(dir2.path(), single_body(cmd), work(1));
    parked_engine.cooldown.host = Some(host(dir2.path(), 1, 60));
    let (mut parked_engine, _) = with_clock(parked_engine);
    let compiled2 = parked_engine.bundle.clone();
    parked_engine.drive().unwrap();
    assert_eq!(standing(&parked_engine), (Status::AwaitingOperator, 1));
    let first_effect = effect_of(&parked_engine);
    let journal2 = parked_engine.store.path().to_path_buf();
    let run_id2 = parked_engine.run_id.clone();

    let mut store2 = Store::open(&journal2).unwrap();
    let outcome2 = operator_command(
        &mut store2,
        &run_id2,
        OperatorCommand::Retry,
        "operator",
        "retry parked",
    )
    .unwrap();
    assert!(matches!(outcome2, FencedCommandOutcome::Accepted { .. }));
    let events2 = store2.load(&run_id2).unwrap();
    let commanded2 = events2
        .iter()
        .rev()
        .find(|e| e.event_type == EventType::OperatorCommanded)
        .unwrap();
    assert_eq!(commanded2.payload["command"], "retry");
    assert_eq!(
        fold(&events2).unwrap().run,
        Run::Running(Cursor::RequestEffect)
    );

    let (mut resumed2, _) = resumed_at_clock(dir2.path(), compiled2, &run_id2, 60, base());
    resumed2.drive().unwrap();
    let final_events = resumed2.store.load(&run_id2).unwrap();
    let requested: Vec<String> = final_events
        .iter()
        .filter(|e| e.event_type == EventType::EffectRequested && e.payload["seat"] == "work")
        .map(|e| e.payload["effect_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(requested.len(), 2);
    assert_eq!(requested[0], first_effect);
    assert_ne!(requested[1], first_effect);
    let succeeded = final_events
        .iter()
        .find(|e| e.event_type == EventType::EffectSucceeded)
        .expect("parked retry requested and succeeded a new work effect");
    assert_eq!(succeeded.payload["effect_id"], requested[1]);
}

/// Decision 0106 ruling 3: `operator/accepted` is already in the journal when
/// the lifted probe reaches its hold; no probe can observe a grant written
/// before the acceptance lands.
#[test]
fn the_lift_acceptance_is_journaled_before_the_probe() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, _) = ordinary_lift_run(dir.path(), Probed::Answer, 60, 2);
    let compiled = engine.bundle.clone();
    let (journal, run_id, effect_id, t0) = drive_to_held(&mut engine, &now);

    let seen_accepted: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let seen_in_hook = Arc::clone(&seen_accepted);
    let hook_journal = journal.clone();
    let hook_run = run_id.clone();
    super::super::probe::before_hold_here(Some(Box::new(move || {
        let store = Store::open(&hook_journal).unwrap();
        let events = store.load(&hook_run).unwrap();
        let accepted = events
            .iter()
            .rev()
            .find(|e| e.event_type == EventType::OperatorAccepted)
            .map(|e| e.payload["command_id"].as_str().unwrap().to_string());
        *seen_in_hook.lock().unwrap() = accepted;
    })));

    let mut store = Store::open(&journal).unwrap();
    let dir_path = dir.path().to_path_buf();
    let between_compiled = compiled.clone();
    let between_run = run_id.clone();
    let outcome = operator_command_racing(
        &mut store,
        &run_id,
        OperatorCommand::Retry,
        "operator",
        "lift before probe",
        move |_| {
            let (mut early, _) =
                resumed_at_clock(&dir_path, between_compiled.clone(), &between_run, 2, t0);
            let err = early.drive().unwrap_err();
            assert!(matches!(err, EngineError::HeldWait(_)), "{err}");
        },
    )
    .unwrap();
    assert!(matches!(outcome, FencedCommandOutcome::Accepted { .. }));
    assert_eq!(
        *seen_accepted.lock().unwrap(),
        None,
        "a probe ran before operator/accepted landed"
    );

    let grants = store.effect_lifts(&run_id, &effect_id).unwrap().unconsumed;
    assert_eq!(grants.len(), 1);
    let grant_cmd_id = grants[0].command_id.clone();
    let grant_token = grants[0].probe.clone();

    let (mut resumed, _) = resumed_at_clock(dir.path(), compiled, &run_id, 2, t0);
    resumed.drive().unwrap();
    super::super::probe::before_hold_here(None);

    assert_eq!(
        seen_accepted.lock().unwrap().as_deref(),
        Some(grant_cmd_id.as_str()),
        "operator/accepted matching the grant must already be journaled at the lifted hold"
    );
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].probe, grant_token);
    retried_without_a_park(&resumed);
}

/// Decision 0103 ruling 7 + 0106 ruling 3: an operator retry of an
/// indeterminate panel whose new effect stands on the old effect's wait is
/// lifted on that old effect id and probes once.
#[test]
fn an_indeterminate_panels_retried_wait_is_lifted_on_its_waited_effect() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let a = indeterminate_once(dir.path(), "a");
    let b = driver(
        dir.path(),
        "b",
        &["refuse", "succeed"],
        Probed::Answer,
        Some(60),
        "codex",
        "second",
    );
    let body = SeatBody::Invocation(Invocation::Panel {
        members: vec![
            crate::engine::tests::member("a", a),
            member("b", vec![candidate("codex", "codex/second", b)]),
        ],
        aggregate: Aggregate::UnanimousPass,
    });
    let host_file = route_host(dir.path(), (1, 120), (1, 120));
    let engine = panel_engine(dir.path(), body, 2, host_file.clone());
    let (mut engine, now) = with_clock(engine);
    let compiled = engine.bundle.clone();
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();

    // First drive: `a` is indeterminate, `b` records a 60s wait on `old_effect` -> parks.
    engine.drive().unwrap();
    let indet = last_terminal(&engine);
    assert_eq!(indet.event_type, EventType::EffectIndeterminate);
    let old_effect = indet.payload["effect_id"].as_str().unwrap().to_string();
    assert_eq!(standing(&engine), (Status::AwaitingOperator, 1));

    // Parked operator retry moves to RequestEffect.
    let mut store = Store::open(&journal).unwrap();
    assert!(matches!(
        operator_command(
            &mut store,
            &run_id,
            OperatorCommand::Retry,
            "op",
            "retry indet"
        )
        .unwrap(),
        FencedCommandOutcome::Accepted { .. }
    ));

    // Resuming requests a new effect and enters the sliced wait on `old_effect`'s wait;
    // on slice 1, an operator retry journals a lift naming `old_effect` and wakes early.
    let t0 = *now.lock().unwrap();
    let lifted_grant_effect: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let capture = Arc::clone(&lifted_grant_effect);
    let slice_journal = journal.clone();
    let slice_run = run_id.clone();
    let slice_old = old_effect.clone();
    let rnow = Arc::new(Mutex::new(t0));
    let mut after_retry = resume_run(dir.path(), compiled, &run_id, host_file);
    let (clock, _slices) = clock_on_slice(&rnow, true, move |slice| {
        if slice != 1 {
            return;
        }
        let mut s = Store::open(&slice_journal).unwrap();
        assert!(matches!(
            operator_command(
                &mut s,
                &slice_run,
                OperatorCommand::Retry,
                "op",
                "lift indet"
            )
            .unwrap(),
            FencedCommandOutcome::Accepted { .. }
        ));
        let grants = s.effect_lifts(&slice_run, &slice_old).unwrap().unconsumed;
        assert_eq!(grants.len(), 1);
        assert_eq!((grants[0].site.as_str(), grants[0].rounds), ("b", 1));
        *capture.lock().unwrap() = Some(grants[0].effect_id.clone());
    });
    after_retry.cooldown.clock = clock;
    after_retry.drive().unwrap();

    assert_eq!(
        lifted_grant_effect.lock().unwrap().as_deref(),
        Some(old_effect.as_str()),
        "the lift grant must name the indeterminate panel's old effect id"
    );
    assert!(
        *rnow.lock().unwrap() < t0 + Duration::seconds(10),
        "the lift woke the waiting driver well before the 60s until: {}",
        *rnow.lock().unwrap()
    );
    assert_eq!(
        logs(dir.path(), "b"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
    let events = after_retry.store.load(&run_id).unwrap();
    let succeeded = events
        .iter()
        .find(|e| e.event_type == EventType::EffectSucceeded)
        .expect("retried panel succeeded after lifted probe");
    assert_ne!(succeeded.payload["effect_id"], old_effect);
    let starts = start_rows(&journal);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].effect_id, old_effect);
}

/// Decision 0029 + 0106 slice 0106c3b: `advance_fence_over_lifts` advances the
/// engine's fence ONLY over per-run `lift` operator events. Any other event
/// appended during the wait (even a non-moving `release`) leaves the fence
/// untouched so decision 0029's `JournalMoved` still fires.
#[test]
fn a_non_lift_peer_append_during_wait_keeps_the_engines_fence() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, journal) = ordinary_lift_run(dir.path(), Probed::Answer, 2, 10);
    let run_id = engine.run_id.clone();
    let slice_journal = journal.clone();
    let slice_run = run_id.clone();
    let (clock, _slices) = clock_on_slice(&now, true, move |slice| {
        if slice != 1 {
            return;
        }
        let mut s = Store::open(&slice_journal).unwrap();
        let before = s.load(&slice_run).unwrap();
        s.carry(brokkr_core::summary::Account::whole(&slice_run, &before));
        s.append_next(
            &slice_run,
            EventType::OperatorCommanded,
            json!({"command_id": "rel-1", "command": "release", "args": {}, "operator": "peer"}),
            None,
            None,
        )
        .unwrap();
        s.append_next(
            &slice_run,
            EventType::OperatorAccepted,
            json!({"command_id": "rel-1", "operator": "peer", "reason": "peer release"}),
            None,
            None,
        )
        .unwrap();
    });
    engine.cooldown.clock = clock;
    let err = engine.drive().unwrap_err();
    assert!(
        matches!(err, EngineError::JournalMoved { .. }),
        "a non-lift peer append must still trip JournalMoved, got: {err}"
    );
}
