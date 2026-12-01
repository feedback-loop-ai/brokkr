use brokkr_core::EventEnvelope;

use super::*;

type Entry = (EventType, Value);

#[test]
fn the_fold_and_the_engine_agree_on_the_wait_at_every_execute_effect() {
    own_engine!();
    let mut inherited = vec![
        requested("e1"),
        entered_attempt("e1"),
        indeterminate("e1", Some(held_wait(60))),
    ];
    inherited.extend(parked_retry("e2"));
    let mut started = inherited.clone();
    inherited.extend(parked_retry("e3"));

    // The fold requires a close before an in-flight effect can park.
    started.extend([entered_attempt("e2"), indeterminate("e2", None)]);
    started.extend(parked_retry("e3"));

    let mut failed = vec![
        requested("e1"),
        entered_attempt("e1"),
        failed_with_wait(60),
        entered_attempt("e1"),
        failed_with_wait(90),
    ];
    failed.extend(parked_retry("e2"));

    let success = [
        requested("e1"),
        entered_attempt("e1"),
        failed_with_wait(60),
        entered_attempt("e1"),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "e1", "result": {"result": "pass"}}),
        ),
    ];
    check_journal("no terminal before the second park", &inherited);
    check_journal("started and closed before the second park", &started);
    check_journal("determinate retries and attempt cap", &failed);
    check_journal("success after a wait", &success);
}

pub(super) fn requested(effect: &str) -> Entry {
    (
        EventType::EffectRequested,
        json!({"effect_id": effect, "seat": "work"}),
    )
}

pub(super) fn entered_attempt(effect: &str) -> Entry {
    (
        EventType::EffectStarted,
        json!({"effect_id": effect, "attempt_id": "attempt"}),
    )
}

pub(super) fn held_wait(seconds: i64) -> Value {
    let until = (base() + Duration::seconds(seconds))
        .format(&Rfc3339)
        .unwrap();
    json!([{
        "provider": "claude", "route": "first", "words": "429", "seconds": seconds,
        "until": until, "rounds": 1, "retry_after_seconds": seconds, "held": true,
        "max_seconds": 2
    }])
}

fn indeterminate(effect: &str, waits: Option<Value>) -> Entry {
    let mut payload = json!({"effect_id": effect, "reason": "interrupted"});
    if let Some(waits) = waits {
        payload["waits"] = waits;
    }
    (EventType::EffectIndeterminate, payload)
}

fn failed_with_wait(seconds: i64) -> Entry {
    (
        EventType::EffectFailed,
        json!({"effect_id": "e1", "waits": held_wait(seconds)}),
    )
}

fn parked_retry(next: &str) -> [Entry; 4] {
    [
        (EventType::RunParked, json!({"reason": "operator needed"})),
        (
            EventType::OperatorCommanded,
            json!({"command_id": next, "operator": "op", "command": "retry", "args": {}}),
        ),
        (
            EventType::OperatorAccepted,
            json!({"command_id": next, "operator": "op", "reason": "resume"}),
        ),
        requested(next),
    ]
}

fn check_journal(name: &str, journal: &[Entry]) {
    for (index, (kind, _)) in journal.iter().enumerate() {
        let checkpoint = match kind {
            EventType::EffectRequested | EventType::EffectFailed | EventType::EffectSucceeded => {
                &journal[..=index]
            }
            _ => continue,
        };
        let dir = tempfile::tempdir().unwrap();
        let (mut engine, clock) = agreement_engine(dir.path());
        *clock.lock().unwrap() = base();
        let run = engine.run_id.clone();
        plant(&mut engine.store, &run, checkpoint);
        let events = engine.store.load(&run).unwrap();
        let state = fold(&events).unwrap();
        let found = match &state.run {
            Run::Running(cursor @ Cursor::ExecuteEffect { .. }) => {
                engine_wait(&mut engine, &events, cursor.clone(), state.clone())
            }
            Run::Running(Cursor::Decide { .. }) => None,
            other => panic!("unexpected cursor at {name}, {index}: {other:?}"),
        };
        assert_eq!(state.waiting, found, "{name}, journal entry {index}");
    }
}

fn agreement_engine(dir: &Path) -> (Engine, Arc<Mutex<OffsetDateTime>>) {
    let command = driver(
        dir,
        "work",
        &["succeed"],
        Probed::Answer,
        None,
        "claude",
        "first",
    );
    with_clock(started(dir, single_body(command), work(3)))
}

pub(super) fn plant(store: &mut Store, run: &str, checkpoint: &[Entry]) {
    let phase = (EventType::PhaseEntered, json!({"phase": "work"}));
    for (kind, payload) in std::iter::once(&phase).chain(checkpoint) {
        store
            .append_next(run, *kind, payload.clone(), None, None)
            .unwrap();
    }
}

fn engine_wait(
    engine: &mut Engine,
    events: &[EventEnvelope],
    cursor: Cursor,
    state: brokkr_core::fold::RunState,
) -> Option<u64> {
    // The ExecuteEffect turn invokes both production readers. A held end
    // identifies its unique source event here. With no wait the turn
    // reaches dispatch, where this fixture's omitted input digest refuses.
    engine
        .store
        .carry(brokkr_core::summary::Account::whole(&engine.run_id, events));
    (engine.current_cause, engine.fence) = crate::engine::fence::tip_of(events);
    match engine.advance_running(events, cursor, state) {
        Err(EngineError::HeldWait(held)) => {
            let source = events
                .iter()
                .find(|event| {
                    brokkr_core::provider_waits(event)
                        .unwrap_or(None)
                        .is_some_and(|waits| {
                            waits
                                .iter()
                                .any(|wait| wait.until_stamp().unwrap() == held.until)
                        })
                })
                .expect("held end names a terminal event in this journal");
            Some(source.seq)
        }
        Err(EngineError::Invariant("effect requested", _)) => None,
        Ok(()) => panic!("execute must reach a held wait or the request-digest check"),
        Err(other) => panic!("unexpected execute error: {other}"),
    }
}
