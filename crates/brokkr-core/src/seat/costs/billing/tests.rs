//! Credits, billed requests and the context usage ratio folded per seat, per
//! model and over a run (decision 0179), from the journal and from the
//! writer's seat rows alike.

use serde_json::{json, Value};

use crate::envelope::{EventEnvelope, EventType};
use crate::seat::costs::tests::event;
use crate::seat::row::{self, SeatRow};
use crate::seat::{priced, reported, run_credits, seat_costs, RunCredits};
use crate::summary::Account;

/// The printed seats of `events`, once the rows a writer keeps, read back
/// from their columns, are shown to give the same.
fn printed(events: &[EventEnvelope]) -> Value {
    let whole = seat_costs(events);
    let rows = Account::whole("run", events).seats().to_vec();
    let kept: Option<Vec<SeatRow>> = rows
        .iter()
        .map(|row| SeatRow::of_data(row.data()))
        .collect();
    assert_eq!(kept.as_ref(), Some(&rows));
    assert_eq!(row::costs(&rows), whole);
    json!(whole.0)
}

/// An effect of `seat` asked and started once per attempt in `attempts`,
/// each attempt's records its checkpoints and then, where one is given, its
/// result.
fn effect(id: &str, seat: &str, attempts: &[(&str, &[Value], Option<Value>)]) -> Vec<Said> {
    let mut said = vec![(
        EventType::EffectRequested,
        json!({"effect_id": id, "seat": seat}),
    )];
    for (attempt, checkpoints, result) in attempts {
        let of = |key: &str, value: &Value| {
            let mut payload = json!({"effect_id": id, "attempt_id": attempt});
            payload[key] = value.clone();
            payload
        };
        said.push((EventType::EffectStarted, of("adapter", &json!("qoder"))));
        for checkpoint in *checkpoints {
            said.push((EventType::EffectCheckpointed, of("checkpoint", checkpoint)));
        }
        if let Some(result) = result {
            said.push((EventType::EffectSucceeded, of("result", result)));
        }
    }
    said
}

type Said = (EventType, Value);

/// `said` in order, each event at its own seq from 1.
fn journal(said: Vec<Said>) -> Vec<EventEnvelope> {
    let events = (1..).zip(said).map(|(seq, (kind, payload))| EventEnvelope {
        seq,
        ..event(kind, payload)
    });
    events.collect()
}

fn turn(turn: u64, credits: f64, ratio: f64) -> Value {
    json!({"step": "seat-turn", "turn": turn, "credits": credits, "billed_requests": 1,
           "context_usage_ratio": ratio})
}

fn finished(credits: f64, requests: u64, ratio: f64) -> Value {
    json!({"step": "qoder-cli-session-finished", "total_credits": credits,
           "billed_requests": requests, "context_usage_ratio": ratio,
           "model_usage": {"fast": {"credits": credits}}})
}

/// A session's total settles its turns: it is not added to them, and the
/// result that repeats it is not added to either.
#[test]
fn a_session_total_settles_its_turns_and_its_result() {
    let checkpoints = [turn(1, 0.25, 0.1), turn(2, 0.5, 0.2), finished(1.0, 3, 0.2)];
    let mut result = finished(1.0, 3, 0.2);
    result.as_object_mut().unwrap().remove("step");
    let seats = printed(&journal(effect(
        "e",
        "work",
        &[("a", &checkpoints, Some(result))],
    )));
    assert_eq!(
        seats["work"],
        json!({"attempts": 1, "turns": 0, "cost_usd": "not reported",
               "credits": 1.0, "billed_requests": 3, "context_usage_ratio": 0.2,
               "input_tokens": "not reported", "output_tokens": "not reported",
               "model": "not reported", "boundary": "not recorded",
               "effort": "not reported", "model_usage": {"fast": {"credits": 1.0}}})
    );
}

/// An attempt that died before its session record keeps its turns' credits,
/// and each attempt's are summed; the ratio is the last reported.
#[test]
fn an_attempt_without_a_session_total_keeps_its_turns_and_attempts_sum() {
    let seats = printed(&journal(effect(
        "e",
        "work",
        &[
            ("a", &[turn(1, 0.25, 0.4), turn(2, 0.5, 0.5)], None),
            ("b", &[turn(1, 0.125, 0.1), finished(2.0, 2, 0.15)], None),
        ],
    )));
    assert_eq!(seats["work"]["credits"], 2.75);
    assert_eq!(seats["work"]["billed_requests"], 4);
    assert_eq!(seats["work"]["context_usage_ratio"], 0.15);
}

/// An attempt that died with only its turns' credits, then one that finished:
/// the first's turns are added once, the second's total settles its own turns
/// and its result, and the models are billed what a session record named.
#[test]
fn a_finished_attempt_adds_its_total_once_to_a_dead_attempts_turns() {
    let mut last = finished(2.0, 2, 0.15);
    last["model_usage"] = json!({"fast": {"input_tokens": 40, "credits": 1.5},
                                 "qmodel_latest": {"input_tokens": 8, "credits": 0.5}});
    let mut result = last.clone();
    result.as_object_mut().unwrap().remove("step");
    let dead = [turn(1, 0.5, 0.3), turn(2, 0.125, 0.6)];
    let events = journal(effect(
        "e",
        "work",
        &[
            ("a", &dead, None),
            ("b", &[turn(1, 1.25, 0.1), last.clone()], Some(result)),
        ],
    ));
    let seat = &printed(&events)["work"];
    assert_eq!(seat["attempts"], 2);
    assert_eq!(seat["credits"], 2.625);
    assert_eq!(seat["billed_requests"], 4);
    assert_eq!(seat["model_usage"], last["model_usage"]);
    let run = run_credits(&seat_costs(&events).0);
    assert_eq!(run.total, Some(2.625));
    assert_eq!(
        json!(run.by_model),
        json!({"fast": 1.5, "qmodel_latest": 0.5})
    );
}

/// A result alone is the fallback, for its own step's member where it names
/// one, and only while no record of the opening told a total.
#[test]
fn a_result_is_the_fallback_of_its_own_member() {
    let result = |credits: f64| Some(json!({"result": "done", "total_credits": credits}));
    let member = |name: &str, mut checkpoint: Value| {
        checkpoint["member"] = json!(name);
        checkpoint
    };
    let alone = effect("e", "work", &[("a", &[turn(1, 0.25, 0.1)], result(1.5))]);
    assert_eq!(printed(&journal(alone))["work"]["credits"], 1.5);

    let settled = [member("draft", finished(1.0, 1, 0.1))];
    let whole = effect("e", "work", &[("a", &settled, result(9.0))]);
    assert_eq!(printed(&journal(whole))["work"]["credits"], 1.0);

    for (step, credits) in [("draft", 1.0), ("check", 1.5)] {
        let mut said = effect("e", "work", &[("a", &settled, result(0.5))]);
        said.last_mut().unwrap().1["step"] = json!(step);
        assert_eq!(
            printed(&journal(said))["work"]["credits"],
            credits,
            "{step}"
        );
    }
}

/// The run's credits are its seats', and its models' over every seat; the
/// latest ratio of a seat is its journal's, whichever effect's id sorts last.
#[test]
fn a_run_sums_its_seats_and_its_models() {
    let mut last = finished(0.5, 1, 0.3);
    last["model_usage"] = json!({"fast": {"credits": 0.25}, "qmodel_latest": {"credits": 0.25}});
    let mut said = effect("z", "work", &[("a", &[finished(1.0, 1, 0.9)], None)]);
    said.extend(effect("y", "work", &[("b", &[last], None)]));
    said.extend(effect(
        "x",
        "gate",
        &[("c", &[finished(2.0, 1, 0.1)], None)],
    ));
    let events = journal(said);
    assert_eq!(printed(&events)["work"]["context_usage_ratio"], 0.3);
    let run = run_credits(&seat_costs(&events).0);
    assert_eq!(run.total, Some(3.5));
    assert_eq!(
        json!(run.by_model),
        json!({"fast": 3.25, "qmodel_latest": 0.25})
    );
}

/// A seat no record billed prints no credit field, and the run none: an
/// unknown is absent, and a zero or a word is no report.
#[test]
fn credits_nobody_reported_are_absent() {
    let silent = json!({"step": "qoder-cli-session-finished", "total_credits": 0,
                        "context_usage_ratio": 0, "billed_requests": "2",
                        "model_usage": {"fast": {"credits": 0}}});
    let events = journal(effect("e", "work", &[("a", &[silent], None)]));
    let seats = printed(&events);
    for key in [
        "credits",
        "billed_requests",
        "context_usage_ratio",
        "model_usage",
    ] {
        assert!(seats["work"].get(key).is_none(), "{key}: {seats}");
    }
    assert_eq!(run_credits(&seat_costs(&events).0), RunCredits::default());
}

/// Two finite totals can overflow: the seat's credits and the model's are
/// then unknown, never `null`.
#[test]
fn an_overflowed_sum_is_absent() {
    let huge = |attempt| -> (&str, &[Value], Option<Value>) {
        (
            attempt,
            &[],
            Some(json!({"result": "done", "total_credits": 1e308,
                        "model_usage": {"fast": {"credits": 1e308}}})),
        )
    };
    let seats = printed(&journal(effect("e", "work", &[huge("a"), huge("b")])));
    assert!(seats["work"].get("credits").is_none(), "{seats}");
    assert!(seats["work"].get("model_usage").is_none(), "{seats}");
}

#[test]
fn a_figure_nobody_reported_prints_as_not_reported() {
    #[derive(serde::Serialize)]
    struct Line(#[serde(serialize_with = "reported")] Option<f64>);
    assert_eq!(json!(Line(priced(1.5))), json!(1.5));
    for unpriced in [0.0, -0.0] {
        assert_eq!(json!(Line(priced(unpriced))), json!("not reported"));
    }
}
