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
use crate::engine::operator::lift::tests::{accepted_retry, last_commanded};
use crate::engine::operator::{operator_command, operator_command_racing, FencedCommandOutcome};
use crate::engine::EngineError;

struct HeldInline {
    dir: tempfile::TempDir,
    compiled: crate::bundle::Bundle,
    journal: PathBuf,
    run_id: String,
    effect_id: String,
    t0: OffsetDateTime,
}

fn held_inline() -> HeldInline {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, _) = ordinary_lift_run(dir.path(), Probed::Answer, 60, 2);
    let compiled = engine.bundle.clone();
    let (journal, run_id, effect_id, t0) = drive_to_held(&mut engine, &now);
    HeldInline {
        dir,
        compiled,
        journal,
        run_id,
        effect_id,
        t0,
    }
}

/// Decision 0106 ruling 3: `retry` on a waiting run journals `lift`, keeps the
/// same open effect and writes one grant per cooled site; `retry` on a parked
/// run accepts `retry`, moves to `RequestEffect` and requests a new effect.
#[test]
fn retry_on_a_waiting_run_lifts_it_and_retry_on_a_parked_run_requests_a_new_effect() {
    own_engine!();
    // Waiting run: held wait -> operator retry -> lift grant -> resume probes same effect.
    let HeldInline {
        dir,
        compiled,
        journal,
        run_id,
        effect_id,
        t0,
    } = held_inline();

    let mut store = Store::open(&journal).unwrap();
    accepted_retry(&mut store, &run_id, "operator", "quota raised");

    let events = store.load(&run_id).unwrap();
    let commanded = last_commanded(&events);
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
    accepted_retry(&mut store2, &run_id2, "operator", "retry parked");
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
    let HeldInline {
        dir,
        compiled,
        journal,
        run_id,
        effect_id,
        t0,
    } = held_inline();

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
    let (_dir, _, err) = drive_with_peer_tail(|store, run| {
        append_peer_command(store, run, "rel-1", "release", json!({}));
        store
            .append_next(
                run,
                EventType::OperatorAccepted,
                json!({"command_id": "rel-1", "operator": "peer", "reason": "peer release"}),
                None,
                None,
            )
            .unwrap();
    });
    assert!(
        matches!(err, EngineError::JournalMoved { .. }),
        "a non-lift peer append must still trip JournalMoved, got: {err}"
    );
}

#[test]
fn a_lift_and_an_annotation_during_a_live_wait_keep_the_engines_fence() {
    own_engine!();
    mixed_wait_tail_keeps_fence(
        "classify",
        json!({"cause": "withdrawn", "reason": "peer annotation"}),
    );
}

#[test]
fn a_commanded_retry_in_a_lift_tail_keeps_the_engines_fence() {
    own_engine!();
    mixed_wait_tail_keeps_fence(OperatorCommand::Retry.as_str(), json!({}));
}

fn mixed_wait_tail_keeps_fence(command: &'static str, args: serde_json::Value) {
    let (_dir, engine, error) = drive_with_peer_tail(move |store, run| {
        append_peer_command(store, run, "lift-1", "lift", json!({}));
        append_peer_command(store, run, "peer-1", command, args.clone());
    });
    let EngineError::JournalMoved {
        run_id,
        expected_seq,
        found_seq,
    } = error
    else {
        panic!("a mixed tail must refuse JournalMoved, got {error}");
    };
    let events = engine.store.load(&run_id).unwrap();
    let (before, tail) = events.split_at(events.len() - 2);
    assert_eq!(
        (expected_seq, found_seq),
        (before.last().unwrap().seq, tail[1].seq)
    );
    assert_eq!(engine.fence.head, crate::engine::fence::tip_of(before).1);
}

fn drive_with_peer_tail(
    append: impl Fn(&mut Store, &str) + Send + Sync + 'static,
) -> (tempfile::TempDir, Engine, EngineError) {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, now, journal) = ordinary_lift_run(dir.path(), Probed::Answer, 2, 10);
    let run = engine.run_id.clone();
    let (clock, _) = clock_on_slice(&now, true, move |slice| {
        if slice == 1 {
            let mut store = Store::open(&journal).unwrap();
            let events = store.load(&run).unwrap();
            store.carry(brokkr_core::summary::Account::whole(&run, &events));
            append(&mut store, &run);
        }
    });
    engine.cooldown.clock = clock;
    let error = engine.drive().unwrap_err();
    // The test reads the journal after the refusal.
    (dir, engine, error)
}

fn append_peer_command(
    store: &mut Store,
    run_id: &str,
    id: &str,
    command: &str,
    args: serde_json::Value,
) {
    store
        .append_next(
            run_id,
            EventType::OperatorCommanded,
            json!({"command_id": id, "command": command, "args": args, "operator": "peer"}),
            None,
            None,
        )
        .unwrap();
}

fn plant_held_b_round_and_lift(
    store: &mut Store,
    (run_id, effect_id, event_seq): (&str, &str, u64),
    t_after: OffsetDateTime,
    b_until: OffsetDateTime,
) {
    store
        .append_held_round(
            brokkr_store::CooldownRound {
                run_id,
                event_seq,
                site: "b",
                provider: "codex",
                route: "second",
                until_at: b_until,
                reason: "rate_limit: slow down",
                retry_after_seconds: Some(30),
                rounds: 2,
                seconds: 30,
                ends: None,
            },
            brokkr_core::Held { max_seconds: 2 },
        )
        .unwrap();
    store
        .grant_lifts(
            &[brokkr_store::NewLiftGrant {
                command_id: "cmd-lift-b",
                run_id,
                effect_id,
                site: "b",
                rounds: 2,
                probe: "probe-b-r2",
                provider: "codex",
                route: "second",
                until_at: b_until,
                operator: "op",
                reason: "lift b only",
            }],
            t_after,
        )
        .unwrap();
}

/// Decision 0106 slice 0106c3b (LOW `held-probe-round-collapse-hides-sibling`):
/// two sites each have a held probe round in `provider_cooldowns`; when the
/// later-ending site answers through a lift, a subsequent resume before the
/// sibling's held end still refuses `HeldWait` naming the sibling's route.
#[test]
fn a_siblings_held_probe_round_is_not_hidden_when_the_later_held_site_answers() {
    own_engine!();
    let dir = tempfile::tempdir().unwrap();
    let verdicts = ["refuse", "succeed"];
    let a_raw = driver(
        dir.path(),
        "a",
        &verdicts,
        Probed::RefuseThenAnswer,
        Some(1),
        "claude",
        "first",
    );
    let a = super::held_panel::probe_states(a_raw, 1, 10);
    let b = driver(
        dir.path(),
        "b",
        &verdicts,
        Probed::Answer,
        Some(1),
        "codex",
        "second",
    );
    let host_file = route_host(dir.path(), (1, 2), (1, 2));
    let body = super::panel::two_candidate_panel(a, b);
    let (mut engine, now) = with_clock(panel_engine(dir.path(), body, 2, host_file.clone()));
    let compiled = engine.bundle.clone();
    let journal = engine.store.path().to_path_buf();
    let run_id = engine.run_id.clone();
    engine.drive().unwrap();
    assert_eq!(standing(&engine), (Status::Running, 0));

    let failed_event = last_terminal(&engine);
    let effect_id = failed_event.payload["effect_id"]
        .as_str()
        .unwrap()
        .to_string();
    let t_after = *now.lock().unwrap();
    let mut store = Store::open(&journal).unwrap();
    plant_held_b_round_and_lift(
        &mut store,
        (&run_id, &effect_id, failed_event.seq),
        t_after,
        t_after + Duration::seconds(30),
    );

    let (mut r1, r1_now) = with_clock(resume_run(
        dir.path(),
        compiled.clone(),
        &run_id,
        host_file.clone(),
    ));
    *r1_now.lock().unwrap() = t_after + Duration::seconds(1);
    r1.drive().unwrap();
    assert_eq!(standing(&r1), (Status::Running, 0));
    assert_eq!(
        store
            .effect_lifts(&run_id, &effect_id)
            .unwrap()
            .answered
            .len(),
        1
    );

    let (mut r2, r2_now) = with_clock(resume_run(dir.path(), compiled, &run_id, host_file));
    *r2_now.lock().unwrap() = t_after + Duration::seconds(2);
    match r2.drive().unwrap_err() {
        EngineError::HeldWait(held) => {
            assert_eq!(
                (held.provider.as_str(), held.route.as_str()),
                ("claude", "first")
            );
        }
        other => panic!("expected HeldWait naming sibling claude/first, got: {other}"),
    }
}

fn answer_panel_a(maximums: (u64, u64), token: &str) -> super::lift::HeldPanel {
    let panel =
        super::lift::held_panel_with_grant((600, 120), maximums, ("a", "claude", "first", token));
    let (mut first, _) = resume_panel(&panel, panel.t0);
    first.drive().unwrap();
    assert_eq!(standing(&first), (Status::Running, 0));
    assert_eq!(logs(panel.dir.path(), "a"), ["attempt:refuse", "probe"]);
    panel
}

fn resume_panel(
    panel: &super::lift::HeldPanel,
    at: OffsetDateTime,
) -> (Engine, Arc<Mutex<OffsetDateTime>>) {
    super::lift::resumed_panel_at(
        panel.dir.path(),
        &panel.compiled,
        &panel.run_id,
        &panel.host_file,
        at,
    )
}

/// Decision 0106 slice 0106c3b (LOW `probe-each-skip-misses-store-answered`):
/// after a lifted probe for site `a` answers on an earlier drive, a resumed
/// drive at sibling `b`'s `until` skips probing `a` a second time and still
/// journals `a`'s stored answer in the retry's `effect/started` `probes`.
#[test]
fn a_resumed_round_skips_a_site_whose_lifted_probe_answered_and_journals_its_answer() {
    own_engine!();
    let p = answer_panel_a((2, 2), "tok-resumed-a");
    assert_eq!(logs(p.dir.path(), "b"), ["attempt:refuse"]);

    let after_b = p.t0 + Duration::seconds(125);
    let (mut r2, r2_now) = resume_panel(&p, after_b);
    r2.drive().unwrap();
    assert_eq!(*r2_now.lock().unwrap(), after_b);
    super::lift::assert_panel_retried_once(p.dir.path());

    let started = starts(&r2);
    assert_eq!(started.len(), 2, "{started:?}");
    let probes = started[1]["probes"]
        .as_array()
        .expect("retry carries probes");
    assert_eq!(probes.len(), 2, "{probes:?}");
    let a_probe = probes.iter().find(|entry| entry["site"] == "a").unwrap();
    let b_probe = probes.iter().find(|entry| entry["site"] == "b").unwrap();
    assert_eq!(a_probe["provider"], "claude");
    assert_eq!(a_probe["route"], "first");
    assert_eq!(a_probe["answered_at"], p.t0.format(&Rfc3339).unwrap());
    assert_eq!(b_probe["provider"], "codex");
    assert_eq!(b_probe["route"], "second");
    assert_eq!(b_probe["answered_at"], after_b.format(&Rfc3339).unwrap());
}

/// Decision 0106 slice 0106c3b (resumed variant of `a_lifted_answer_is_evicted`):
/// when site `a`'s lifted probe answered on an earlier drive and another run
/// re-cools `a`'s route before the next resume, the seeded answer is evicted
/// and `a` re-probes once the new aggregate passes (without waiting to `a`'s
/// old `+600s` held end).
#[test]
fn a_resumed_lifted_answer_is_evicted_if_its_route_is_recooled_before_its_sibling() {
    own_engine!();
    let p = answer_panel_a((60, 60), "tok-resumed-recool-a");

    let peer = super::probe_rounds::second_run_with_attempt(p.dir.path(), Some("peer-resumed"));
    let peer_end = p.t0 + Duration::seconds(150);
    super::probe_rounds::append_second_row_with(
        &p.journal,
        &peer,
        ("claude", "first"),
        peer_end,
        super::probe_rows::FOLDABLE_PEER,
    );

    let after_b = p.t0 + Duration::seconds(125);
    let (mut r2, r2_now) = resume_panel(&p, after_b);
    r2.drive().unwrap();
    let ended_at = *r2_now.lock().unwrap();
    assert!(
        ended_at >= peer_end && ended_at < p.t0 + Duration::seconds(200),
        "must wait for peer's +150s row, not a's +600s; ended_at={ended_at}"
    );
    assert_eq!(
        logs(p.dir.path(), "a"),
        ["attempt:refuse", "probe", "probe", "attempt:succeed"],
        "evicted site a must re-probe after the peer row passes"
    );
    assert_eq!(
        logs(p.dir.path(), "b"),
        ["attempt:refuse", "probe", "attempt:succeed"]
    );
}

mod agreement;

#[test]
fn the_probe_gate_takes_each_grant_the_operator_plans_for_its_wait() {
    for (site, rounds) in [(None, 1), (Some("member"), 1), (Some("member"), 2)] {
        let dir = tempfile::tempdir().unwrap();
        let (mut engine, _) = with_clock_at(bare_engine(dir.path(), 3), base());
        let run = engine.run_id.clone();
        let effect = "effect";
        let mut waits = agreement::held_wait(60);
        if let Some(site) = site {
            waits[0]["site"] = json!(site);
        }
        let terminal = (
            EventType::EffectFailed,
            json!({"effect_id": effect, "waits": waits}),
        );
        agreement::plant(
            &mut engine.store,
            &run,
            &[
                agreement::requested(effect),
                agreement::entered_attempt(effect),
                terminal,
            ],
        );
        let events = engine.store.load(&run).unwrap();
        let terminal = events.last().unwrap();
        let waits = brokkr_core::provider_waits(terminal).unwrap().unwrap();
        let wait = &waits[0];
        if rounds == 2 {
            plant_probe_rounds(&mut engine.store, &run, terminal.seq, wait);
        }

        let accepted = operator_command(
            &mut engine.store,
            &run,
            OperatorCommand::Retry,
            "op",
            "lift the site",
        )
        .unwrap();
        assert!(matches!(accepted, FencedCommandOutcome::Accepted { .. }));
        let planned = engine.store.effect_lifts(&run, effect).unwrap().unconsumed;
        let [planned] = planned.as_slice() else {
            panic!("expected one planned grant: {planned:?}")
        };
        let super::super::lift::ProbeGate::Clear(active) =
            engine.probe_gate(&events, effect, &waits, &[], wait)
        else {
            panic!("the planned lift must clear {site:?} in round {rounds}")
        };
        assert_eq!(active.for_wait(wait), Some(planned));
        assert_eq!(
            (planned.site.as_str(), planned.rounds),
            (site.unwrap_or(""), rounds)
        );
    }
}

fn plant_probe_rounds(store: &mut Store, run: &str, seq: u64, wait: &brokkr_core::ProviderWait) {
    for rounds in 1..=2 {
        store
            .append_held_round(
                brokkr_store::CooldownRound {
                    run_id: run,
                    event_seq: seq,
                    site: wait.site.as_deref().unwrap(),
                    provider: &wait.provider,
                    route: &wait.route,
                    until_at: wait.until
                        + Duration::seconds(i64::try_from(rounds - 1).unwrap() * 60),
                    reason: "cool-down",
                    retry_after_seconds: Some(60),
                    rounds,
                    seconds: 60,
                    ends: None,
                },
                brokkr_core::Held { max_seconds: 2 },
            )
            .unwrap();
    }
}

#[test]
fn a_live_wait_probes_on_a_fresh_lift_after_its_answered_route_recools() {
    own_engine!();
    let (dir, mut engine, now, (journal, run)) = super::lift::late_a_early_b();
    let peer = super::probe_rounds::second_run_with_attempt(dir.path(), Some("peer-recools"));
    let peer_end = *now.lock().unwrap() + Duration::seconds(90);
    let fresh = Arc::new(Mutex::new(None));
    let observed = Arc::clone(&fresh);
    let db = journal.clone();
    let slice_run = run.clone();
    let (clock, _) = clock_on_slice(&now, true, move |slice| {
        if slice > 2 {
            return;
        }
        let (effect, until) = super::lift::failed_effect_and_until(&db, &slice_run);
        if slice == 1 {
            super::lift::plant_grant_for(
                &db,
                (&slice_run, &effect, "a"),
                ("claude", "first"),
                (1, "first-lift-a", until),
            );
            return;
        }
        let mut store = Store::open(&db).unwrap();
        let answered = store.effect_lifts(&slice_run, &effect).unwrap().answered;
        assert_eq!(answered.len(), 1);
        assert_eq!(
            (answered[0].grant.site.as_str(), answered[0].grant.rounds),
            ("a", 1)
        );
        super::probe_rounds::append_second_row_with(
            &db,
            &peer,
            ("claude", "first"),
            peer_end,
            super::probe_rows::FOLDABLE_PEER,
        );
        let outcome = operator_command(
            &mut store,
            &slice_run,
            OperatorCommand::Retry,
            "op",
            "route cooled again",
        )
        .unwrap();
        assert!(matches!(outcome, FencedCommandOutcome::Accepted { .. }));
        let planned = store.effect_lifts(&slice_run, &effect).unwrap().unconsumed;
        let grant = planned
            .iter()
            .find(|grant| grant.site == "a")
            .expect("a re-cooled answered site must get a fresh grant");
        assert_eq!(grant.rounds, 1);
        assert_ne!(grant.id, answered[0].grant.id);
        *observed.lock().unwrap() = Some(grant.id.0);
    });
    engine.cooldown.clock = clock;
    engine.drive().unwrap();
    let started: Vec<_> = start_rows(&journal)
        .into_iter()
        .filter(|row| row.run_id == run && row.site == "a")
        .collect();
    assert_eq!(started.len(), 2);
    assert_eq!(started[1].lift, Some(fresh.lock().unwrap().unwrap()));
    assert_eq!(
        logs(dir.path(), "a"),
        ["attempt:refuse", "probe", "probe", "attempt:succeed"]
    );
    assert!(
        *now.lock().unwrap() < peer_end,
        "the fresh grant probes before the peer row ends"
    );
}

#[test]
fn a_peer_park_in_a_lift_tail_keeps_the_armed_fence() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = bare_engine(dir.path(), 2);
    let run = engine.run_id.clone();
    agreement::plant(&mut engine.store, &run, &[agreement::requested("effect")]);
    let events = engine.store.load(&run).unwrap();
    let (cause, fence) = crate::engine::fence::tip_of(&events);
    engine.fence.current_cause = cause;
    engine.fence.head = fence.clone();
    append_peer_command(&mut engine.store, &run, "lift-1", "lift", json!({}));
    engine
        .store
        .append_next(
            &run,
            EventType::RunParked,
            json!({"reason": "peer park"}),
            None,
            None,
        )
        .unwrap();

    engine.advance_fence_over_lifts().unwrap();

    assert_eq!(
        engine.fence.head, fence,
        "a peer park must keep the original fence"
    );
}

#[test]
fn a_standing_peer_probe_recools_an_answered_route_for_lift_planning() {
    own_engine!();
    let p = answer_panel_a((2, 2), "tok-standing-peer");
    let (effect, until) = super::lift::failed_effect_and_until(&p.journal, &p.run_id);
    let peer = super::probe_rounds::second_run(p.dir.path());
    super::lift::plant_peer_lifted_hold(&p.journal, &peer, p.t0 + Duration::seconds(1), until);
    let mut store = Store::open(&p.journal).unwrap();
    accepted_retry(&mut store, &p.run_id, "op", "route held again");
    let grants = store.effect_lifts(&p.run_id, &effect).unwrap().unconsumed;
    assert_eq!(
        grants
            .iter()
            .map(|grant| (grant.site.as_str(), grant.rounds))
            .collect::<Vec<_>>(),
        [("a", 1), ("b", 1)],
        "the standing probe makes site a eligible for a fresh grant",
    );
}
