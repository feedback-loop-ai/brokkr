//! Decision 0106 ruling 3 (slice 0106c3b): per-run operator lift refusals,
//! grant planning, pending-grant filtering, bridge and member doors.

use brokkr_core::envelope::EventType;
use brokkr_core::fold::{fold, Cursor, OperatorCommand, Refusal, Run};
use brokkr_core::park::{FailureClass, Park, ParkCause, ProviderLimitRefusal};
use brokkr_store::{CooldownRound, ProbeStart, Store};
use serde_json::{json, Value};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::engine::operator::{
    apply_fenced_operator_command, operator_command, operator_command_racing, CommandWord,
    FencedCommand, FencedCommandOutcome, MemberRetryOutcome,
};
use crate::engine::{Engine, EngineError};

pub(in crate::engine) fn accepted_retry(
    store: &mut Store,
    run: &str,
    operator: &str,
    reason: &str,
) {
    let outcome = operator_command(store, run, OperatorCommand::Retry, operator, reason).unwrap();
    assert!(matches!(outcome, FencedCommandOutcome::Accepted { .. }));
}

pub(in crate::engine) fn last_commanded(
    events: &[brokkr_core::EventEnvelope],
) -> &brokkr_core::EventEnvelope {
    events
        .iter()
        .rev()
        .find(|event| event.event_type == EventType::OperatorCommanded)
        .unwrap()
}

fn stamp(text: &str) -> OffsetDateTime {
    OffsetDateTime::parse(text, &Rfc3339).unwrap()
}

fn wait_json(site: Option<&str>, provider: &str, route: &str, until: &str, rounds: u64) -> Value {
    let mut obj = json!({
        "provider": provider,
        "route": route,
        "words": "429 rate limited",
        "seconds": 60,
        "until": until,
        "rounds": rounds,
    });
    if let Some(site) = site {
        obj["site"] = json!(site);
    }
    obj
}

fn requested_run(id: &str, file: &str) -> (tempfile::TempDir, Store, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join(file)).unwrap();
    let run_id = id.to_string();
    store
        .create_run(&run_id, "feat", "test", &json!({}))
        .unwrap();
    store
        .append_next(
            &run_id,
            EventType::RunStarted,
            json!({"feature": "feat"}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            &run_id,
            EventType::PhaseEntered,
            json!({"phase": "work"}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            &run_id,
            EventType::EffectRequested,
            json!({"effect_id": "eff-1", "seat": "work"}),
            None,
            None,
        )
        .unwrap();
    (dir, store, run_id)
}

fn open_waiting_run(waits: Value) -> (tempfile::TempDir, Store, String) {
    let (dir, mut store, run_id) = requested_run("wait-run", "lift.db");
    store
        .append_next(
            &run_id,
            EventType::EffectStarted,
            json!({"effect_id": "eff-1", "attempt_id": "att-1"}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            &run_id,
            EventType::EffectFailed,
            json!({"effect_id": "eff-1", "attempt_id": "att-1", "waits": waits}),
            None,
            None,
        )
        .unwrap();
    (dir, store, run_id)
}

fn open_parked_run(payload: Value) -> (tempfile::TempDir, Store, String) {
    let (dir, mut store, run_id) = requested_run("parked-run", "parked.db");
    store
        .append_next(&run_id, EventType::RunParked, payload, None, None)
        .unwrap();
    (dir, store, run_id)
}

#[test]
fn a_lift_on_a_parked_run_refuses_run_not_waiting() {
    let (_dir, mut store, run_id) = open_parked_run(Park::ruled("ruled park").payload(json!({})));
    let outcome =
        operator_command(&mut store, &run_id, OperatorCommand::Lift, "op", "why").unwrap();
    assert!(
        matches!(outcome, FencedCommandOutcome::Rejected { ref reason, .. } if reason == Refusal::RunNotWaiting.word()),
        "{outcome:?}"
    );
    let events = store.load(&run_id).unwrap();
    assert!(matches!(
        fold(&events).unwrap().run,
        Run::AwaitingOperator { .. }
    ));
    assert!(store
        .effect_lifts(&run_id, "eff-1")
        .unwrap()
        .unconsumed
        .is_empty());
}

#[test]
fn a_lift_with_no_waiting_effect_refuses_run_not_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("running.db")).unwrap();
    let run_id = "run-nowait";
    store
        .create_run(run_id, "feat", "test", &json!({}))
        .unwrap();
    store
        .append_next(
            run_id,
            EventType::RunStarted,
            json!({"feature": "feat"}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            run_id,
            EventType::PhaseEntered,
            json!({"phase": "work"}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            run_id,
            EventType::EffectRequested,
            json!({"effect_id": "eff-1", "seat": "work"}),
            None,
            None,
        )
        .unwrap();
    let lift = operator_command(&mut store, run_id, OperatorCommand::Lift, "op", "why").unwrap();
    assert!(
        matches!(lift, FencedCommandOutcome::Rejected { ref reason, .. } if reason == "run_not_waiting"),
        "{lift:?}"
    );
    let retry = operator_command(&mut store, run_id, OperatorCommand::Retry, "op", "why").unwrap();
    assert!(
        matches!(retry, FencedCommandOutcome::Rejected { ref reason, .. } if reason == "run_not_awaiting_operator"),
        "{retry:?}"
    );
}

#[test]
fn a_ruled_park_is_never_lifted() {
    let causes = [
        ("ruled", Park::ruled("ruled park").payload(json!({}))),
        (
            "attempt-cap",
            Park::new(
                "attempt limit reached",
                ParkCause::AttemptCap {
                    failure_class: FailureClass::ProviderRefusal,
                    detail: "attempt limit reached".into(),
                },
            )
            .payload(json!({})),
        ),
        (
            "infrastructure",
            Park::new(
                "host failed",
                ParkCause::Infrastructure {
                    retryable: true,
                    detail: "host failed".into(),
                },
            )
            .payload(json!({})),
        ),
        (
            "provider-limit",
            Park::new(
                "quota exhausted",
                ParkCause::ProviderLimit {
                    provider: "claude".into(),
                    detail: "quota exhausted".into(),
                    refusal: ProviderLimitRefusal::RouteUnresolved,
                },
            )
            .payload(json!({})),
        ),
        ("unknown", json!({"reason": "unknown park"})),
    ];
    for (label, payload) in causes {
        let (_dir, mut store, run_id) = open_parked_run(payload);
        let lift =
            operator_command(&mut store, &run_id, OperatorCommand::Lift, "op", "why").unwrap();
        assert!(
            matches!(lift, FencedCommandOutcome::Rejected { ref reason, .. } if reason == "run_not_waiting"),
            "{label}: {lift:?}"
        );
        let retry =
            operator_command(&mut store, &run_id, OperatorCommand::Retry, "op", "why").unwrap();
        assert!(
            matches!(retry, FencedCommandOutcome::Accepted { .. }),
            "{label}: {retry:?}"
        );
        let events = store.load(&run_id).unwrap();
        assert_eq!(
            fold(&events).unwrap().run,
            Run::Running(Cursor::RequestEffect),
            "{label}"
        );
    }
}

#[test]
fn a_lift_journals_the_operators_reason_and_its_grants_carry_it() {
    let until = "2026-11-01T01:00:00Z";
    let waits = json!([
        wait_json(Some("a"), "claude", "first", until, 1),
        wait_json(Some("b"), "openai", "second", until, 1),
    ]);
    let (_dir, mut store, run_id) = open_waiting_run(waits);
    accepted_retry(
        &mut store,
        &run_id,
        "alice",
        "quota raised on both providers",
    );

    let events = store.load(&run_id).unwrap();
    let commanded = last_commanded(&events);
    let accepted = events
        .iter()
        .rev()
        .find(|e| e.event_type == EventType::OperatorAccepted)
        .unwrap();
    let cmd_id = commanded.payload["command_id"].as_str().unwrap();
    assert_eq!(commanded.payload["command"], "lift");
    assert_eq!(accepted.payload["command_id"], cmd_id);
    assert_eq!(accepted.payload["operator"], "alice");
    assert_eq!(accepted.payload["reason"], "quota raised on both providers");

    let grants = store.effect_lifts(&run_id, "eff-1").unwrap().unconsumed;
    assert_eq!(grants.len(), 2);
    for (grant, (site, provider, route)) in grants
        .iter()
        .zip([("a", "claude", "first"), ("b", "openai", "second")])
    {
        assert_eq!(grant.command_id, cmd_id);
        assert_eq!(grant.run_id, run_id);
        assert_eq!(grant.effect_id, "eff-1");
        assert_eq!(grant.site, site);
        assert_eq!(grant.rounds, 1);
        assert_eq!(grant.provider, provider);
        assert_eq!(grant.route, route);
        assert_eq!(grant.until_at, stamp(until));
        assert_eq!(grant.operator, "alice");
        assert_eq!(grant.reason, "quota raised on both providers");
        assert!(!grant.probe.is_empty());
    }
    assert_ne!(grants[0].probe, grants[1].probe);
}

#[test]
fn a_second_retry_while_a_grant_stands_writes_no_second_grant_for_that_round() {
    let until = "2026-11-01T01:00:00Z";
    let (_dir, mut store, run_id) =
        open_waiting_run(json!([wait_json(None, "claude", "first", until, 1)]));

    let first = operator_command(
        &mut store,
        &run_id,
        OperatorCommand::Retry,
        "op",
        "first lift",
    )
    .unwrap();
    assert!(matches!(first, FencedCommandOutcome::Accepted { .. }));
    let first_grant = store
        .effect_lifts(&run_id, "eff-1")
        .unwrap()
        .unconsumed
        .pop()
        .unwrap();

    // While an unconsumed grant stands, a second retry lands acceptance with no new grant.
    let second = operator_command(
        &mut store,
        &run_id,
        OperatorCommand::Retry,
        "op",
        "second lift",
    )
    .unwrap();
    assert!(matches!(second, FencedCommandOutcome::Accepted { .. }));
    assert_eq!(
        store.effect_lifts(&run_id, "eff-1").unwrap().unconsumed,
        vec![first_grant.clone()]
    );

    // After the grant is consumed with no answer, a retry writes a fresh grant.
    let started = store
        .start_probe(
            &ProbeStart {
                probe: &first_grant.probe,
                lift: Some(first_grant.id),
                run_id: &run_id,
                effect_id: "eff-1",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
            },
            stamp("2026-11-01T00:05:00Z"),
        )
        .unwrap();
    let third = operator_command(
        &mut store,
        &run_id,
        OperatorCommand::Retry,
        "op",
        "fresh lift after unanswered start",
    )
    .unwrap();
    assert!(matches!(third, FencedCommandOutcome::Accepted { .. }));
    let after_third = store.effect_lifts(&run_id, "eff-1").unwrap().unconsumed;
    assert_eq!(after_third.len(), 1);
    assert_ne!(after_third[0].id, first_grant.id);
    assert_ne!(after_third[0].probe, first_grant.probe);

    // Once a grant is answered (and the fresh one consumed), a retry writes no new grant.
    let second_grant = after_third[0].clone();
    store
        .start_probe(
            &ProbeStart {
                probe: &second_grant.probe,
                lift: Some(second_grant.id),
                run_id: &run_id,
                effect_id: "eff-1",
                site: "",
                rounds: 1,
                provider: "claude",
                route: "first",
            },
            stamp("2026-11-01T00:06:00Z"),
        )
        .unwrap();
    store
        .answer_probe(started.id, stamp("2026-11-01T00:07:00Z"))
        .unwrap();
    let fourth = operator_command(
        &mut store,
        &run_id,
        OperatorCommand::Retry,
        "op",
        "after answered",
    )
    .unwrap();
    assert!(matches!(fourth, FencedCommandOutcome::Accepted { .. }));
    assert!(store
        .effect_lifts(&run_id, "eff-1")
        .unwrap()
        .unconsumed
        .is_empty());
}

#[test]
fn the_bridge_refuses_lift_and_keeps_retry_on_a_waiting_run_refused() {
    let until = "2026-11-01T01:00:00Z";
    let (_dir, mut store, run_id) =
        open_waiting_run(json!([wait_json(None, "claude", "first", until, 1)]));
    let head = store.load(&run_id).unwrap().pop().unwrap();

    let lift = apply_fenced_operator_command(
        &mut store,
        &run_id,
        &FencedCommand {
            command_id: "bridge-lift",
            command: CommandWord::Known(OperatorCommand::Lift),
            operator: "looper",
            reason: "try lift",
            expected_seq: head.seq,
            expected_hash: &head.event_hash,
        },
    )
    .unwrap();
    assert!(
        matches!(lift, FencedCommandOutcome::Rejected { ref reason, .. } if reason == "command_not_allowed"),
        "{lift:?}"
    );

    let head = store.load(&run_id).unwrap().pop().unwrap();
    let retry = apply_fenced_operator_command(
        &mut store,
        &run_id,
        &FencedCommand {
            command_id: "bridge-retry",
            command: CommandWord::Known(OperatorCommand::Retry),
            operator: "looper",
            reason: "try retry",
            expected_seq: head.seq,
            expected_hash: &head.event_hash,
        },
    )
    .unwrap();
    assert!(
        matches!(retry, FencedCommandOutcome::Rejected { ref reason, .. } if reason == "run_not_awaiting_operator"),
        "{retry:?}"
    );
    assert!(store
        .effect_lifts(&run_id, "eff-1")
        .unwrap()
        .unconsumed
        .is_empty());
}

#[test]
fn a_member_retry_on_a_waiting_run_refuses_and_journals_nothing() {
    let until = "2026-11-01T01:00:00Z";
    let (_dir, store, run_id) =
        open_waiting_run(json!([wait_json(Some("a"), "claude", "first", until, 1)]));
    let mut store = crate::engine::EngineStore::sqlite(store);
    let before = store.load(&run_id).unwrap().len();
    let outcome = Engine::read_member_retry(&mut store, &run_id).unwrap();
    assert!(matches!(
        outcome,
        Err(MemberRetryOutcome::FoldRefused(
            Refusal::RunNotAwaitingOperator
        ))
    ));
    assert_eq!(store.load(&run_id).unwrap().len(), before);
}

#[test]
fn parked_and_waiting_retries_refuse_blank_input_without_journaling() {
    let (_dir, waiting, waiting_run) = open_waiting_run(json!([wait_json(
        None,
        "claude",
        "first",
        "2026-11-01T01:00:00Z",
        1
    )]));
    let (_park_dir, parked, parked_run) =
        open_parked_run(Park::ruled("ruled park").payload(json!({})));
    for (mut store, run) in [(parked, parked_run), (waiting, waiting_run)] {
        let (seq, hash) = store.head_hash(&run).unwrap();
        for (operator, reason, expected) in [
            ("", "quota raised", Refusal::EmptyOperator),
            (" ", "quota raised", Refusal::EmptyOperator),
            ("op", "", Refusal::EmptyReason),
            ("op", " ", Refusal::EmptyReason),
        ] {
            let outcome =
                operator_command(&mut store, &run, OperatorCommand::Retry, operator, reason)
                    .unwrap();
            let FencedCommandOutcome::Rejected {
                reason,
                head_seq,
                head_hash,
            } = outcome
            else {
                panic!("expected {expected:?}, got {outcome:?}");
            };
            assert_eq!(Refusal::parse(&reason), Some(expected));
            assert_eq!((head_seq, &head_hash), (seq, &hash));
            assert_eq!(store.head_hash(&run).unwrap(), (seq, hash.clone()));
        }
    }
}

#[test]
fn lift_preflight_refuses_unreadable_waits_with_nothing_written() {
    let until = "2026-11-01T01:00:00Z";
    let (_dir2, mut bad_store, bad_run) = open_waiting_run(json!([{"bad": 1}]));
    let bad_before = bad_store.load(&bad_run).unwrap().len();
    let err = operator_command(
        &mut bad_store,
        &bad_run,
        OperatorCommand::Retry,
        "op",
        "why",
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::Invariant("lift", _)), "{err:?}");
    assert_eq!(bad_store.load(&bad_run).unwrap().len(), bad_before);

    let two_inline = json!([
        wait_json(None, "claude", "first", until, 1),
        wait_json(None, "claude", "first", until, 1),
    ]);
    let (_dir3, mut two_store, two_run) = open_waiting_run(two_inline);
    let two_before = two_store.load(&two_run).unwrap().len();
    let err = operator_command(
        &mut two_store,
        &two_run,
        OperatorCommand::Retry,
        "op",
        "why",
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::Invariant("lift", _)), "{err:?}");
    assert_eq!(two_store.load(&two_run).unwrap().len(), two_before);
}

#[test]
fn a_lift_on_a_later_probe_round_names_that_round_and_redecides_on_head_moved() {
    let t1 = "2026-11-01T01:00:00Z";
    let t2 = "2026-11-01T02:00:00Z";
    let (_dir, mut store, run_id) =
        open_waiting_run(json!([wait_json(None, "claude", "first", t1, 1)]));
    let waiting_seq = store.load(&run_id).unwrap().last().unwrap().seq;
    store
        .append_cooldown_round(CooldownRound {
            run_id: &run_id,
            event_seq: waiting_seq,
            site: "",
            provider: "claude",
            route: "first",
            until_at: stamp(t1),
            reason: "initial wait",
            retry_after_seconds: Some(60),
            rounds: 1,
            seconds: 60,
            ends: None,
        })
        .unwrap();
    store
        .append_cooldown_round(CooldownRound {
            run_id: &run_id,
            event_seq: waiting_seq,
            site: "",
            provider: "claude",
            route: "first",
            until_at: stamp(t2),
            reason: "probe refused",
            retry_after_seconds: Some(3600),
            rounds: 2,
            seconds: 3600,
            ends: None,
        })
        .unwrap();

    // Lifting after a later probe round writes round 2 and round 2's until_at.
    let accepted =
        operator_command(&mut store, &run_id, OperatorCommand::Retry, "op", "lift r2").unwrap();
    assert!(matches!(accepted, FencedCommandOutcome::Accepted { .. }));
    let grants = store.effect_lifts(&run_id, "eff-1").unwrap().unconsumed;
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].rounds, 2);
    assert_eq!(grants[0].until_at, stamp(t2));

    // A peer moving the head into EffectStarted causes HeadMoved -> LostFence.
    let (_dir2, mut store2, run_id2) =
        open_waiting_run(json!([wait_json(None, "claude", "first", t1, 1)]));
    let mut moved = false;
    let lost = operator_command_racing(
        &mut store2,
        &run_id2,
        OperatorCommand::Retry,
        "op",
        "racing",
        |peer| {
            if !moved {
                moved = true;
                peer.append_next(
                    &run_id2,
                    EventType::EffectStarted,
                    json!({"effect_id": "eff-1", "attempt_id": "att-2"}),
                    None,
                    None,
                )
                .unwrap();
            }
        },
    )
    .unwrap();
    assert!(
        matches!(lost, FencedCommandOutcome::Rejected { ref reason, .. } if reason == "lost_fence"),
        "{lost:?}"
    );
    assert!(store2
        .effect_lifts(&run_id2, "eff-1")
        .unwrap()
        .unconsumed
        .is_empty());
}

#[test]
fn a_racing_unreadable_wait_gets_a_fenced_rejection() {
    let (_dir, mut store, run) = open_waiting_run(json!([wait_json(
        None,
        "claude",
        "first",
        "2026-11-01T01:00:00Z",
        1
    )]));
    let before = store.head_hash(&run).unwrap().0;
    let mut moved = false;
    let error = operator_command_racing(
        &mut store,
        &run,
        OperatorCommand::Retry,
        "op",
        "lift after move",
        |peer| {
            if std::mem::replace(&mut moved, true) {
                return;
            }
            peer.append_next(
                &run,
                EventType::EffectStarted,
                json!({"effect_id": "eff-1", "attempt_id": "att-2"}),
                None,
                None,
            )
            .unwrap();
            peer.append_next(
                &run,
                EventType::EffectFailed,
                json!({"effect_id": "eff-1", "waits": [{}]}),
                None,
                None,
            )
            .unwrap();
        },
    )
    .unwrap_err();
    assert!(
        matches!(error, EngineError::Invariant("lift", _)),
        "{error:?}"
    );
    let events = store.load(&run).unwrap();
    let tail = &events[before as usize..];
    assert_eq!(
        tail.iter()
            .map(|event| event.event_type)
            .collect::<Vec<_>>(),
        [
            EventType::OperatorCommanded,
            EventType::EffectStarted,
            EventType::EffectFailed,
            EventType::OperatorRejected
        ],
    );
    let (commanded, rejected) = (&tail[0], &tail[3]);
    assert_eq!(
        rejected.causation_id.as_deref(),
        Some(commanded.event_id.as_str())
    );
    assert_eq!(
        rejected.payload["command_id"],
        commanded.payload["command_id"]
    );
    assert_eq!(rejected.payload["reason"], error.to_string());
    assert_eq!(fold(&events).unwrap().pending_command, None);
    assert_eq!(
        store.effect_lifts(&run, "eff-1").unwrap().unconsumed.len(),
        0
    );
}

#[test]
fn replay_lift_rejects_malformed_attribution_and_timestamp() {
    use super::{accepted_lifts_after, ReplayLiftScope};

    let (_dir, mut store, run_id) = open_waiting_run(json!([wait_json(
        None,
        "claude",
        "first",
        "2026-11-01T01:00:00Z",
        1,
    )]));
    let waiting_seq = store.load(&run_id).unwrap().last().unwrap().seq;
    let commanded = store
        .append_next(
            &run_id,
            EventType::OperatorCommanded,
            json!({"command_id": "lift-1", "command": "lift", "operator": "alice", "args": null}),
            None,
            None,
        )
        .unwrap();
    let accepted = store
        .append_next(
            &run_id,
            EventType::OperatorAccepted,
            json!({"command_id": "lift-1", "operator": "alice", "reason": "quota raised"}),
            Some(commanded.event_id.clone()),
            None,
        )
        .unwrap();
    let events = [commanded, accepted];
    let lifts = accepted_lifts_after(&events, waiting_seq).unwrap();
    assert_eq!(lifts.len(), 1);
    assert_eq!(lifts[0].operator, "alice");
    assert_eq!(lifts[0].reason, "quota raised");
    assert!(matches!(lifts[0].scope, ReplayLiftScope::Legacy));

    for (index, field, value, message) in [
        (0, "operator", json!("  "), "names an empty operator"),
        (
            1,
            "reason",
            json!(false),
            "malformed operator/accepted payload",
        ),
        (1, "reason", json!("  "), "names an empty reason"),
        (1, "recorded_at", json!("yesterday"), "has bad ts"),
    ] {
        let mut malformed = events.clone();
        if field == "recorded_at" {
            malformed[index].recorded_at = value.as_str().unwrap().to_owned();
        } else {
            malformed[index].payload[field] = value;
        }
        let result = accepted_lifts_after(&malformed, waiting_seq);
        assert!(
            matches!(result, Err(EngineError::Invariant("lift", detail))
            if detail.contains(message) && detail.contains(&malformed[index].seq.to_string())),
            "{field} must fail with {message}"
        );
    }
}

#[test]
fn replay_does_not_authorize_an_unrecorded_later_round_for_a_legacy_lift() {
    use brokkr_store::ports::{
        DynJournal, FsEventLog, SqliteCoordinationStore, SqliteProjectionStore,
    };

    let now = stamp("2026-11-01T00:00:00Z");
    let (dir, mut store, run_id) = open_waiting_run(json!([wait_json(
        None,
        "claude",
        "first",
        "2026-11-01T01:00:00Z",
        2,
    )]));
    let waiting = fold(&store.load(&run_id).unwrap())
        .unwrap()
        .waiting
        .unwrap();
    let commanded = store
        .append_next(
            &run_id,
            EventType::OperatorCommanded,
            json!({"command_id": "legacy-lift", "command": "lift", "operator": "alice"}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            &run_id,
            EventType::OperatorAccepted,
            json!({"command_id": "legacy-lift", "operator": "alice", "reason": "quota raised"}),
            Some(commanded.event_id),
            None,
        )
        .unwrap();
    let events = store.load(&run_id).unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let project = SqliteProjectionStore::open(dir.path().join("index.db")).unwrap();
    let coord = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let journal: DynJournal =
        DynJournal::new(Box::new(log), Box::new(project), Box::new(coord)).unwrap();
    journal
        .event_log()
        .import_run_stream(&run_id, &json!({}), &events)
        .unwrap();
    let (effect, waits) = super::read_waits(&events, waiting).unwrap();

    let empty = super::sync_port_lifts(&journal, &run_id, &[], &effect, &waits, now);
    assert!(matches!(
        empty,
        Err(EngineError::Fold(brokkr_core::FoldError::Empty))
    ));
    super::sync_port_lifts(&journal, &run_id, &events, &effect, &waits, now).unwrap();
    let grants = journal
        .coordination()
        .effect_lifts(&run_id, &effect)
        .unwrap();
    assert_eq!(grants.unconsumed.len(), 0);
    assert_eq!(grants.answered.len(), 0);
    assert!(journal
        .coordination()
        .is_lift_handled(&run_id, "legacy-lift")
        .unwrap());
}

#[test]
fn a_scoped_lift_admits_only_its_own_wait_and_round_and_its_rounds_need_their_wait() {
    use std::collections::BTreeMap;

    use super::ReplayLiftScope;
    use super::{parse_lift_scope, round_admitted_for_lift, AcceptedLift, LiftScope};

    let refused = parse_lift_scope(Some(json!({"rounds": {"s": 2}})));
    assert!(
        matches!(refused, Err(EngineError::Invariant("lift", ref detail))
        if detail.starts_with("malformed lift args: missing field `waiting_seq`"))
    );

    let dir = tempfile::tempdir().unwrap();
    let journal = crate::engine::tests::fs_journal(dir.path());
    let lift = AcceptedLift {
        command_id: "lift-1".into(),
        operator: "alice".into(),
        reason: "quota raised".into(),
        scope: ReplayLiftScope::Scoped(LiftScope {
            waiting_seq: 7,
            rounds: BTreeMap::from([("s".to_string(), 2)]),
            planned_sites: None,
        }),
        accepted_at: OffsetDateTime::UNIX_EPOCH,
    };
    let ports = super::CooldownPorts::new(journal.coordination());
    let admitted = |waiting_seq, rounds| {
        round_admitted_for_lift(&ports, "run", waiting_seq, "s", rounds, &lift).unwrap()
    };
    assert!(admitted(7, 2));
    assert!(!admitted(8, 2));
    assert!(!admitted(7, 3));
}

#[test]
fn a_port_lift_sync_once_the_wait_has_ended_handles_no_earlier_lift() {
    let (dir, mut store, run_id) = open_waiting_run(json!([wait_json(
        None,
        "claude",
        "first",
        "2026-11-01T01:00:00Z",
        1,
    )]));
    let commanded = store
        .append_next(
            &run_id,
            EventType::OperatorCommanded,
            json!({"command_id": "lift-1", "command": "lift", "operator": "alice", "args": null}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            &run_id,
            EventType::OperatorAccepted,
            json!({"command_id": "lift-1", "operator": "alice", "reason": "quota raised"}),
            Some(commanded.event_id.clone()),
            None,
        )
        .unwrap();
    store
        .append_next(
            &run_id,
            EventType::EffectStarted,
            json!({"effect_id": "eff-1", "attempt_id": "att-2"}),
            None,
            Some("att-2".into()),
        )
        .unwrap();
    let events = store.load(&run_id).unwrap();
    assert_eq!(fold(&events).unwrap().waiting, None);
    let journal = crate::engine::tests::fs_journal(&dir.path().join("fs"));
    let manifest = json!({
        "engine": env!("CARGO_PKG_VERSION"),
        "feature": "feat",
        "recipe": "test",
        "bundle_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
    });
    journal
        .event_log()
        .create_run_with_events(&run_id, &manifest, &events)
        .unwrap();

    super::sync_port_lifts(
        &journal,
        &run_id,
        &events,
        "eff-1",
        &[],
        OffsetDateTime::UNIX_EPOCH,
    )
    .unwrap();
    assert!(!journal
        .coordination()
        .is_lift_handled(&run_id, "lift-1")
        .unwrap());
}

#[derive(Default)]
struct LiftsOnly {
    writes: std::cell::RefCell<Vec<String>>,
}

impl super::ProviderLifts for LiftsOnly {
    fn effect_lifts(&self, _: &str, _: &str) -> Result<super::EffectLifts, super::StoreError> {
        unreachable!()
    }

    fn lift_high_water(&self) -> Result<Option<i64>, super::StoreError> {
        unreachable!()
    }

    fn is_lift_handled(&self, _: &str, _: &str) -> Result<bool, super::StoreError> {
        unreachable!()
    }

    fn mark_lift_handled(&self, run: &str, command: &str) -> Result<(), super::StoreError> {
        assert_eq!((run, command), ("run", "covered"));
        self.writes.borrow_mut().push(command.into());
        Ok(())
    }

    fn grant_lifts(
        &self,
        grants: &[super::NewLiftGrant<'_>],
        now: OffsetDateTime,
    ) -> Result<Vec<brokkr_store::LiftId>, super::StoreError> {
        assert_eq!(now, OffsetDateTime::UNIX_EPOCH);
        let [grant] = grants else {
            panic!("expected one grant")
        };
        assert_eq!(
            (grant.run_id, grant.command_id, grant.site),
            ("run", "new", "a")
        );
        assert_eq!(
            (grant.operator, grant.reason, grant.rounds),
            ("alice", "raised", 2)
        );
        self.writes.borrow_mut().push(grant.command_id.into());
        Ok(vec![brokkr_store::LiftId(1)])
    }
}

#[test]
fn lifts_only_writer_grants_new_sites_and_marks_covered_commands() {
    let lifts = LiftsOnly::default();
    let write = |command: &str, grants: &[super::OwnedGrant]| {
        super::persist_grants(
            &lifts,
            "run",
            command,
            "alice",
            "raised",
            grants,
            OffsetDateTime::UNIX_EPOCH,
        )
    };
    let grant = super::OwnedGrant {
        effect_id: "fx".into(),
        site: "a".into(),
        rounds: 2,
        probe: "probe".into(),
        provider: "openai".into(),
        route: "responses".into(),
        until_at: OffsetDateTime::UNIX_EPOCH,
    };
    write("new", &[grant]).unwrap();
    write("covered", &[]).unwrap();
    assert_eq!(*lifts.writes.borrow(), ["new", "covered"]);
}
