use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::envelope_builder;
use serde_json::{json, Map};

#[path = "../../../../../tests/support/seat_journal.rs"]
mod seat_journal;
use seat_journal::boxed_seat;
pub(super) use seat_journal::event;

/// Pure per-instance test counter (no globals or thread-locals; decision 0071 ruling 1)
/// ignored by equality and serialization.
#[derive(Debug, Default)]
pub(in crate::seat) struct TestCounter(AtomicUsize);

impl TestCounter {
    pub(super) fn inc(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn get(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

impl Clone for TestCounter {
    fn clone(&self) -> Self {
        Self(AtomicUsize::new(self.get()))
    }
}

impl PartialEq for TestCounter {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for TestCounter {}

/// The report as `brokkr stats costs` prints it: these tests pin the bytes.
fn seat_costs(events: &[EventEnvelope]) -> (Map<String, Value>, f64) {
    let (report, total) = super::seat_costs(events);
    let report = serde_json::to_value(report).unwrap();
    (report.as_object().unwrap().clone(), total)
}

#[test]
fn seat_costs_ignore_unjoined_and_malformed_effect_evidence() {
    let events = vec![
        event(EventType::EffectRequested, json!({"effect_id":"only-id"})),
        event(EventType::EffectRequested, json!({"seat":"only-seat"})),
        event(EventType::EffectStarted, json!({"effect_id":"unknown"})),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id":"unknown", "checkpoint":{"num_turns":2}}),
        ),
        event(EventType::RunCompleted, json!({})),
    ];
    let (costs, total) = seat_costs(&events);
    assert!(costs.is_empty());
    assert_eq!(total, 0.0);
}

/// A seat whose ONLY accounting is what it spent thinking still reports
/// it. The reasoning count is a subset of an output this harness did not
/// report, so there is no total to carry it — and a record that dropped
/// it because nothing else came with it would lose a meter the harness
/// did report (decision 0035 ruling 4).
#[test]
fn a_seat_reporting_only_reasoning_still_reports_it() {
    let events = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id":"fx", "seat":"implement"}),
        ),
        event(EventType::EffectStarted, json!({"effect_id":"fx"})),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id":"fx", "checkpoint":{
                "step":"turn-completed", "turn":1,
                "reasoning_output_tokens":9}}),
        ),
    ];
    let (costs, _) = seat_costs(&events);
    assert_eq!(costs["implement"]["reasoning_output_tokens"], 9);
    assert_eq!(costs["implement"]["output_tokens"], "not reported");
    // No model and no effort were reported, so both say so with the
    // sentinel rather than borrowing an answer from the plan.
    assert_eq!(costs["implement"]["model"], "not reported");
    assert_eq!(costs["implement"]["effort"], "not reported");
}

#[test]
fn seat_costs_sum_capture_carrying_lanetally_checkpoints_unchanged() {
    // The lanetally driver's session-finished checkpoint carries an
    // extra constant `capture` field; the aggregation keys off
    // num_turns/total_cost_usd only, so the cost flows through with
    // zero production changes here, in `brokkr stats costs`, or in the UI.
    let events = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id":"fx", "seat":"implement"}),
        ),
        event(EventType::EffectStarted, json!({"effect_id":"fx"})),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id":"fx", "checkpoint":{
                "step":"claude-lanetally-session-finished",
                "capture":"lanetally",
                "model":"claude-fable-5-1",
                "num_turns":2, "total_cost_usd":0.125,
                "input_tokens":28, "output_tokens":5,
                "cache_read_tokens":13, "cache_write_tokens":4}}),
        ),
        event(
            EventType::EffectRequested,
            json!({"effect_id":"fx-2", "seat":"implement"}),
        ),
        event(EventType::EffectStarted, json!({"effect_id":"fx-2"})),
        // The finishing result is where claude reports what it spent
        // thinking, and where a seat with no turn checkpoints names its
        // effort. Both are read here, and the reasoning is a subset of
        // the output it rides beside — never a second addend.
        event(
            EventType::EffectSucceeded,
            json!({"effect_id":"fx-2", "result":{
                "model":"claude-sonnet-5", "effort":"xhigh",
                "input_tokens":7, "output_tokens":3,
                "reasoning_output_tokens":2}}),
        ),
    ];
    let (costs, total) = seat_costs(&events);
    assert_eq!(
        costs["implement"],
        // One effect named an effort and the other did not, so the seat
        // reports the level it has rather than a sentinel (decision 0035
        // ruling 3, reusing 0031's sentinels rather than inventing a
        // second pair). The reasoning count is summed on its own key.
        json!({"attempts": 2, "turns": 2, "cost_usd": 0.125,
               "model": "claude-fable-5-1, claude-sonnet-5",
               // No record carries a boundary beside its model: a journal
               // written before decision 0046 reads an explicit absence.
               "boundary": "not recorded",
               "effort": "xhigh",
               "input_tokens":35, "output_tokens":8,
               "cache_read_tokens":13, "cache_write_tokens":4,
               "reasoning_output_tokens":2})
    );
    assert_eq!(total, 0.125);
}

#[test]
fn seat_costs_prefer_turn_usage_over_the_repeated_finishing_totals() {
    let events = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id":"fx", "seat":"implement"}),
        ),
        event(EventType::EffectStarted, json!({"effect_id":"fx"})),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id":"fx", "checkpoint":{
                "step":"seat-turn", "turn":1, "model":"claude-served",
                "input_tokens":13, "output_tokens":2,
                "cache_read_tokens":3, "cache_write_tokens":4}}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id":"fx", "checkpoint":{
                "step":"seat-turn", "turn":2, "model":"claude-served",
                "input_tokens":15, "output_tokens":3, "cache_read_tokens":10}}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id":"fx", "checkpoint":{
                "step":"claude-code-session-finished", "model":"claude-served",
                "num_turns":2, "input_tokens":28, "output_tokens":5,
                "cache_read_tokens":13, "cache_write_tokens":4}}),
        ),
        event(
            EventType::EffectSucceeded,
            json!({"effect_id":"fx", "result":{
                "result":"complete", "model":"claude-served",
                "input_tokens":28, "output_tokens":5,
                "cache_read_tokens":13, "cache_write_tokens":4}}),
        ),
    ];

    let (costs, _) = seat_costs(&events);
    assert_eq!(costs["implement"]["input_tokens"], 28);
    assert_eq!(costs["implement"]["output_tokens"], 5);
    assert_eq!(costs["implement"]["cache_read_tokens"], 13);
    assert_eq!(costs["implement"]["cache_write_tokens"], 4);
    assert!(costs["implement"].get("total_tokens").is_none());
}

#[test]
fn seat_costs_read_partial_usage_untracked_results_and_a_second_cost_report() {
    let events = vec![
        // Per-turn usage carrying only output: answering "is there any
        // usage here" has to look past the input count to find it.
        event(
            EventType::EffectRequested,
            json!({"effect_id":"out", "seat":"scribe"}),
        ),
        event(EventType::EffectStarted, json!({"effect_id":"out"})),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id":"out", "checkpoint":{"step":"seat-turn", "output_tokens":9}}),
        ),
        // Only a cache read: past the input and output counts both.
        event(
            EventType::EffectRequested,
            json!({"effect_id":"cache", "seat":"reader"}),
        ),
        event(EventType::EffectStarted, json!({"effect_id":"cache"})),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id":"cache", "checkpoint":{"step":"seat-turn", "cache_read_tokens":11}}),
        ),
        // A start naming no effect at all.
        event(EventType::EffectStarted, json!({})),
        // A result for an effect no request ever seated.
        event(
            EventType::EffectSucceeded,
            json!({"effect_id":"ghost", "result":{"total_cost_usd":9.5}}),
        ),
        // Cost already counted from the checkpoint: the result repeats
        // the same money and must not be charged a second time.
        event(
            EventType::EffectRequested,
            json!({"effect_id":"paid", "seat":"implement"}),
        ),
        event(EventType::EffectStarted, json!({"effect_id":"paid"})),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id":"paid", "checkpoint":{
                "model":"claude-fable-5-1", "num_turns":1, "total_cost_usd":0.5}}),
        ),
        event(
            EventType::EffectSucceeded,
            json!({"effect_id":"paid", "result":{"num_turns":7, "total_cost_usd":99.0}}),
        ),
    ];

    let (costs, total) = seat_costs(&events);
    assert_eq!(costs["scribe"]["output_tokens"], 9);
    assert_eq!(costs["scribe"]["input_tokens"], "not reported");
    assert_eq!(costs["reader"]["cache_read_tokens"], 11);
    assert_eq!(costs["implement"]["cost_usd"], 0.5);
    assert_eq!(costs["implement"]["turns"], 1);
    assert_eq!(costs["implement"]["model"], "claude-fable-5-1");
    assert!(!costs.contains_key("ghost"));
    assert_eq!(total, 0.5);
}

/// A seat's effects sum their starts and turns to the largest count and
/// no further: two effects each at it read as it, never a panic or a
/// wrapped count.
#[test]
fn a_seat_s_counts_saturate_where_its_effects_are_summed() {
    let largest = EffectAccounting {
        attempts: u64::MAX,
        turns: u64::MAX,
        ..EffectAccounting::default()
    };
    let (seats, _) = summed([("implement", &largest), ("implement", &largest)].into_iter());
    let seat = &seats["implement"];
    assert_eq!((seat.attempts, seat.turns), (u64::MAX, u64::MAX));
}

/// The seat-costs record carries `boundary` beside `model`, reduced the
/// same way: one word, a joined list where the seat's records disagree,
/// and `not recorded` — an explicit absence — where no record that names
/// a model carries one. A word on a record that names no model is not
/// read: the pair is read together.
#[test]
fn seat_costs_reduce_the_boundary_exactly_as_the_model() {
    let (costs, _) = seat_costs(&boxed_seat("verify", "harness"));
    assert_eq!(costs["verify"]["model"], "claude-fable-5-1");
    assert_eq!(costs["verify"]["boundary"], "harness");

    let mut events = boxed_seat("verify", "namespace");
    events[3].payload["result"]["boundary"] = json!("open");
    let (costs, _) = seat_costs(&events);
    assert_eq!(costs["verify"]["boundary"], "namespace, open");

    // The sentinel yields to a real word, as it does for the model.
    let mut events = boxed_seat("verify", "namespace");
    events[2].payload["checkpoint"]["boundary"] = json!("not applicable");
    let (costs, _) = seat_costs(&events);
    assert_eq!(costs["verify"]["boundary"], "namespace");

    // A pre-0046 seat: models named, no word beside them.
    let mut events = boxed_seat("verify", "namespace");
    events[2].payload["checkpoint"]["boundary"] = Value::Null;
    events[3].payload["result"]["boundary"] = Value::Null;
    let (costs, _) = seat_costs(&events);
    assert_eq!(costs["verify"]["model"], "claude-fable-5-1");
    assert_eq!(costs["verify"]["boundary"], "not recorded");

    // A word beside no model is no stamp.
    let mut events = boxed_seat("verify", "namespace");
    events[2].payload["checkpoint"]["model"] = Value::Null;
    events[3].payload["result"]["model"] = Value::Null;
    let (costs, _) = seat_costs(&events);
    assert_eq!(costs["verify"]["model"], "not reported");
    assert_eq!(costs["verify"]["boundary"], "not recorded");
}

fn finished_effect(effect_id: &str, checkpoint: Value) -> Vec<EventEnvelope> {
    vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id": effect_id, "seat": "implement"}),
        ),
        event(EventType::EffectStarted, json!({"effect_id": effect_id})),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id": effect_id, "checkpoint": checkpoint}),
        ),
    ]
}

#[test]
fn seat_costs_fold_cache_write_tiers_and_merge_multi_model_usage() {
    let mut events = finished_effect(
        "fx-1",
        json!({
            "step": "claude-code-session-finished",
            "model": "claude-opus-5-5",
            "effort": "high",
            "num_turns": 10,
            "total_cost_usd": 3.51,
            "input_tokens": 2_454_158,
            "output_tokens": 95_240,
            "cache_read_tokens": 2_454_100,
            "cache_write_tokens": 139_270,
            "cache_write_5m_tokens": 9_270,
            "cache_write_1h_tokens": 130_000,
            "model_usage": {
                "claude-opus-5-5": {
                    "input_tokens": 2_454_158, "output_tokens": 95_240,
                    "cache_read_tokens": 2_454_100, "cache_write_tokens": 139_270,
                    "cost_usd": 3.51
                }
            }
        }),
    );
    // Result repeats model_usage — must not double-count what checkpoint reported.
    events.push(event(
        EventType::EffectSucceeded,
        json!({
            "effect_id": "fx-1",
            "result": {
                "result": "complete",
                "model": "claude-opus-5-5",
                "model_usage": {"claude-opus-5-5": {"input_tokens": 2_454_158, "cost_usd": 3.51}}
            }
        }),
    ));
    events.extend(finished_effect(
        "fx-2",
        json!({
            "step": "claude-code-session-finished",
            "model": "claude-opus-5-5",
            "effort": "high",
            "num_turns": 16,
            "total_cost_usd": 1.7525,
            "input_tokens": 3_059_203,
            "output_tokens": 23_330,
            "cache_read_tokens": 3_059_171,
            "cache_write_tokens": 71_742,
            "cache_write_1h_tokens": 71_742,
            "model_usage": {
                "claude-opus-5-5": {
                    "input_tokens": 3_059_203, "output_tokens": 23_330,
                    "cache_read_tokens": 3_059_171, "cache_write_tokens": 71_742,
                    "cost_usd": 1.6525
                },
                "claude-haiku-4-5": {
                    "input_tokens": 50_000, "output_tokens": 1_200,
                    "cache_read_tokens": 40_000, "cost_usd": 0.10
                }
            }
        }),
    ));
    let (costs, total) = seat_costs(&events);
    let seat = &costs["implement"];
    assert_eq!(seat["cache_write_tokens"], 211_012);
    assert_eq!(seat["cache_write_5m_tokens"], 9_270);
    assert_eq!(seat["cache_write_1h_tokens"], 201_742);
    assert_eq!(
        seat["model_usage"]["claude-opus-5-5"]["input_tokens"],
        5_513_361
    );
    assert_eq!(
        seat["model_usage"]["claude-opus-5-5"]["output_tokens"],
        118_570
    );
    assert_eq!(
        seat["model_usage"]["claude-haiku-4-5"]["input_tokens"],
        50_000
    );
    assert!(
        (seat["model_usage"]["claude-opus-5-5"]["cost_usd"]
            .as_f64()
            .unwrap()
            - 5.1625)
            .abs()
            < 1e-9
    );
    assert!(
        (seat["model_usage"]["claude-haiku-4-5"]["cost_usd"]
            .as_f64()
            .unwrap()
            - 0.10)
            .abs()
            < 1e-9
    );
    assert!((total - 5.2625).abs() < 1e-9);
}

#[test]
fn seat_costs_model_usage_edge_cases() {
    // Removal-control invariant: serde_json never constructs non-finite f64 numbers.
    assert!(serde_json::Number::from_f64(f64::NAN).is_none());
    assert!(serde_json::Number::from_f64(f64::INFINITY).is_none());
    assert!(serde_json::Number::from_f64(f64::NEG_INFINITY).is_none());

    // First effect reports model_usage without cost_usd, plus a non-object entry,
    // an empty object entry, and a negative cost_usd; second effect adds cost_usd
    // to the existing model (covering `None => cost` in `ModelUsage::merge`).
    let mut events = finished_effect(
        "fx-a",
        json!({
            "step": "claude-code-session-finished",
            "model": "claude-opus-5-5",
            "model_usage": {
                "claude-opus-5-5": {"input_tokens": 100, "cost_usd": -0.5},
                "malformed-entry": "not-an-object",
                "empty-entry": {}
            }
        }),
    );
    events.extend(finished_effect(
        "fx-b",
        json!({
            "step": "claude-code-session-finished",
            "model": "claude-opus-5-5",
            "model_usage": {
                "claude-opus-5-5": {"input_tokens": 50, "cost_usd": 0.25}
            }
        }),
    ));
    events.extend(finished_effect(
        "fx-c",
        json!({
            "step": "claude-code-session-finished",
            "model": "claude-opus-5-5",
            "model_usage": {
                "claude-opus-5-5": {"output_tokens": 10}
            }
        }),
    ));
    let (costs, _) = seat_costs(&events);
    let mu = costs["implement"]["model_usage"].as_object().unwrap();
    assert_eq!(mu.len(), 1);
    assert_eq!(mu["claude-opus-5-5"]["input_tokens"], 150);
    assert_eq!(mu["claude-opus-5-5"]["output_tokens"], 10);
    assert!((mu["claude-opus-5-5"]["cost_usd"].as_f64().unwrap() - 0.25).abs() < 1e-9);
}

#[test]
fn seat_costs_drops_cache_write_tiers_when_saturation_breaks_subset_invariant() {
    let half = i64::MAX as u64;
    // 1. Within one effect across three seat-turn checkpoints (`Usage::add_record`).
    let turn = |total: u64, tier_key: &str, tier_val: u64| {
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-sat",
                "checkpoint": {
                    "step": "seat-turn",
                    "turn": 1,
                    "cache_write_tokens": total,
                    tier_key: tier_val
                }
            }),
        )
    };
    // Include a fourth 1h-only record AFTER u64::MAX saturation to prove tiers
    // stay omitted rather than repopulating a partial 1h count (matching sum_usage).
    let single_effect = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id": "fx-sat", "seat": "implement"}),
        ),
        event(EventType::EffectStarted, json!({"effect_id": "fx-sat"})),
        turn(half - 1, "cache_write_5m_tokens", half - 1),
        turn(half, "cache_write_5m_tokens", half),
        turn(3, "cache_write_1h_tokens", 3),
        turn(5, "cache_write_1h_tokens", 5),
    ];
    // 2. Across four separate effects merged into one seat (`Usage::merge`).
    let mut multi_effect = Vec::new();
    for (id, total, key, val) in [
        ("fx-1", half, "cache_write_5m_tokens", half),
        ("fx-2", half, "cache_write_5m_tokens", half),
        ("fx-3", 2, "cache_write_1h_tokens", 2),
        ("fx-4", 5, "cache_write_1h_tokens", 5),
    ] {
        multi_effect.extend(finished_effect(
            id,
            json!({
                "step": "claude-code-session-finished",
                "cache_write_tokens": total,
                key: val
            }),
        ));
    }
    for events in [&single_effect, &multi_effect] {
        let (costs, _) = seat_costs(events);
        let seat = &costs["implement"];
        assert_eq!(seat["cache_write_tokens"], u64::MAX);
        assert!(seat.get("cache_write_5m_tokens").is_none());
        assert!(seat.get("cache_write_1h_tokens").is_none());
    }
}

#[test]
fn multi_attempt_effect_falls_back_all_accounting_fields_per_attempt() {
    // Attempt A finishes with a checkpoint (turns, cost, finishing usage + 5m tier, model_usage)
    // and fails; Attempt B has no finishing checkpoint and succeeds via result fallback
    // (turns, cost, finishing usage + 1h tier, model_usage). Every field must sum A + B.
    let events = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id": "fx-retry", "seat": "implement"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-retry", "attempt_id": "att-a"}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-retry",
                "attempt_id": "att-a",
                "checkpoint": {
                    "step": "claude-code-session-finished",
                    "model": "claude-opus-5-5",
                    "num_turns": 2,
                    "total_cost_usd": 0.10,
                    "input_tokens": 100,
                    "output_tokens": 10,
                    "cache_write_tokens": 40,
                    "cache_write_5m_tokens": 40,
                    "model_usage": {
                        "claude-opus-5-5": {"output_tokens": 10, "cost_usd": 0.10}
                    }
                }
            }),
        ),
        event(
            EventType::EffectFailed,
            json!({"effect_id": "fx-retry", "attempt_id": "att-a"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-retry", "attempt_id": "att-b"}),
        ),
        event(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "fx-retry",
                "attempt_id": "att-b",
                "result": {
                    "result": "complete",
                    "model": "claude-opus-5-5",
                    "num_turns": 1,
                    "total_cost_usd": 0.05,
                    "input_tokens": 50,
                    "output_tokens": 5,
                    "cache_write_tokens": 20,
                    "cache_write_1h_tokens": 20,
                    "model_usage": {
                        "claude-opus-5-5": {"output_tokens": 5, "cost_usd": 0.05}
                    }
                }
            }),
        ),
    ];
    let (costs, total) = seat_costs(&events);
    let seat = &costs["implement"];
    assert_eq!(seat["attempts"], 2);
    assert_eq!(seat["turns"], 3);
    assert!((seat["cost_usd"].as_f64().unwrap() - 0.15).abs() < 1e-9);
    assert!((total - 0.15).abs() < 1e-9);
    assert_usage_totals(seat, (150, 15, 60, 40, 20));
    let opus = &seat["model_usage"]["claude-opus-5-5"];
    assert_eq!(opus["output_tokens"], 15);
    assert!((opus["cost_usd"].as_f64().unwrap() - 0.15).abs() < 1e-9);
}

#[test]
fn multi_attempt_finishing_checkpoints_accumulate_across_attempts() {
    // When Attempt B emits a finishing checkpoint twice, its second checkpoint
    // replaces its own first without wiping Attempt A's finishing totals.
    let two_finishing = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id": "fx-two", "seat": "implement"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-two", "attempt_id": "att-a"}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-two",
                "attempt_id": "att-a",
                "checkpoint": {
                    "step": "claude-code-session-finished",
                    "output_tokens": 10,
                    "model_usage": {"claude-opus-5-5": {"output_tokens": 10}}
                }
            }),
        ),
        event(
            EventType::EffectFailed,
            json!({"effect_id": "fx-two", "attempt_id": "att-a"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-two", "attempt_id": "att-b"}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-two",
                "attempt_id": "att-b",
                "checkpoint": {
                    "step": "claude-code-session-finished",
                    "output_tokens": 3,
                    "model_usage": {"claude-opus-5-5": {"output_tokens": 3}}
                }
            }),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-two",
                "attempt_id": "att-b",
                "checkpoint": {
                    "step": "claude-code-session-finished",
                    "output_tokens": 5,
                    "model_usage": {"claude-opus-5-5": {"output_tokens": 5}}
                }
            }),
        ),
    ];
    let (costs, _) = seat_costs(&two_finishing);
    assert_eq!(costs["implement"]["output_tokens"], 15);
    assert_eq!(
        costs["implement"]["model_usage"]["claude-opus-5-5"]["output_tokens"],
        15
    );
}

#[test]
fn non_finishing_seat_turn_model_usage_does_not_suppress_result_model_usage() {
    let events = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id": "fx-turn", "seat": "implement"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-turn", "attempt_id": "att-1"}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-turn",
                "attempt_id": "att-1",
                "checkpoint": {
                    "step": "seat-turn",
                    "turn": 1,
                    "total_cost_usd": 0.0,
                    "output_tokens": 4,
                    "model_usage": {
                        "claude-opus-5-5": {"output_tokens": 4, "cost_usd": 0.04}
                    }
                }
            }),
        ),
        event(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "fx-turn",
                "attempt_id": "att-1",
                "result": {
                    "result": "complete",
                    "model": "claude-opus-5-5",
                    "model_usage": {
                        "claude-opus-5-5": {"output_tokens": 12, "cost_usd": 0.12}
                    }
                }
            }),
        ),
    ];
    let (costs, _) = seat_costs(&events);
    let opus = &costs["implement"]["model_usage"]["claude-opus-5-5"];
    assert_eq!(opus["output_tokens"], 12);
    assert!((opus["cost_usd"].as_f64().unwrap() - 0.12).abs() < 1e-9);
}

#[test]
fn panel_members_in_one_attempt_preserve_and_sum_model_usage() {
    let events = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id": "fx-panel", "seat": "review"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-panel", "attempt_id": "att-1"}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-panel",
                "attempt_id": "att-1",
                "checkpoint": {
                    "step": "claude-code-session-finished",
                    "member": "adversarial",
                    "model": "claude-opus-5-5",
                    "output_tokens": 10,
                    "model_usage": {
                        "claude-opus-5-5": {"output_tokens": 10, "cost_usd": 0.10}
                    }
                }
            }),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-panel",
                "attempt_id": "att-1",
                "checkpoint": {
                    "step": "claude-code-session-finished",
                    "member": "correctness",
                    "model": "claude-sonnet-5",
                    "output_tokens": 20,
                    "model_usage": {
                        "claude-opus-5-5": {"output_tokens": 5, "cost_usd": 0.05},
                        "claude-sonnet-5": {"output_tokens": 20, "cost_usd": 0.04}
                    }
                }
            }),
        ),
    ];
    let (costs, _) = seat_costs(&events);
    let seat = &costs["review"];
    assert_eq!(seat["output_tokens"], 30);
    assert_eq!(seat["model_usage"]["claude-opus-5-5"]["output_tokens"], 15);
    assert!(
        (seat["model_usage"]["claude-opus-5-5"]["cost_usd"]
            .as_f64()
            .unwrap()
            - 0.15)
            .abs()
            < 1e-9
    );
    assert_eq!(seat["model_usage"]["claude-sonnet-5"]["output_tokens"], 20);
    assert!(
        (seat["model_usage"]["claude-sonnet-5"]["cost_usd"]
            .as_f64()
            .unwrap()
            - 0.04)
            .abs()
            < 1e-9
    );
}

#[test]
fn attempt_with_turns_does_not_discard_later_attempts_finishing_result_fallback() {
    // Attempt A fails after emitting turn tokens; Attempt B succeeds with ONLY
    // a result fallback (no turn checkpoints). Total tokens must equal A + B.
    let events = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id": "fx-mix", "seat": "implement"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-mix", "attempt_id": "att-a"}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-mix",
                "attempt_id": "att-a",
                "checkpoint": {
                    "step": "seat-turn",
                    "turn": 1,
                    "input_tokens": 100,
                    "output_tokens": 10,
                    "cache_write_tokens": 40,
                    "cache_write_5m_tokens": 40
                }
            }),
        ),
        event(
            EventType::EffectFailed,
            json!({"effect_id": "fx-mix", "attempt_id": "att-a"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-mix", "attempt_id": "att-b"}),
        ),
        event(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "fx-mix",
                "attempt_id": "att-b",
                "result": {
                    "result": "complete",
                    "input_tokens": 50,
                    "output_tokens": 5,
                    "cache_write_tokens": 20,
                    "cache_write_1h_tokens": 20
                }
            }),
        ),
    ];
    let (costs, _) = seat_costs(&events);
    let seat = &costs["implement"];
    assert_usage_totals(seat, (150, 15, 60, 40, 20));
}

#[test]
fn non_finishing_transcript_checkpoint_does_not_suppress_result_model_usage_fallback() {
    let events = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id": "fx-tr", "seat": "implement"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-tr", "attempt_id": "att-1"}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-tr",
                "attempt_id": "att-1",
                "checkpoint": {
                    "step": "transcript",
                    "output_tokens": 4,
                    "model_usage": {
                        "claude-opus-5-5": {"output_tokens": 4, "cost_usd": 0.04}
                    }
                }
            }),
        ),
        event(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "fx-tr",
                "attempt_id": "att-1",
                "result": {
                    "result": "complete",
                    "output_tokens": 12,
                    "model_usage": {
                        "claude-opus-5-5": {"output_tokens": 12, "cost_usd": 0.12}
                    }
                }
            }),
        ),
    ];
    let (costs, _) = seat_costs(&events);
    let seat = &costs["implement"];
    // Legacy non-finishing checkpoint preserves its own tokens against result
    // fallback, while non-finishing model_usage never suppresses result model_usage.
    assert_eq!(seat["output_tokens"], 4);
    assert_eq!(seat["model_usage"]["claude-opus-5-5"]["output_tokens"], 12);
    assert!(
        (seat["model_usage"]["claude-opus-5-5"]["cost_usd"]
            .as_f64()
            .unwrap()
            - 0.12)
            .abs()
            < 1e-9
    );
}

#[test]
fn non_claude_finishing_step_does_not_settle_cache_write_tiers() {
    let events = vec![
        event(
            EventType::EffectRequested,
            json!({"effect_id": "fx-codex", "seat": "implement"}),
        ),
        event(
            EventType::EffectStarted,
            json!({"effect_id": "fx-codex", "attempt_id": "att-1"}),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-codex",
                "attempt_id": "att-1",
                "checkpoint": {
                    "step": "turn-completed",
                    "input_tokens": 100,
                    "output_tokens": 10,
                    "cache_write_tokens": 40
                }
            }),
        ),
        event(
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "fx-codex",
                "attempt_id": "att-1",
                "checkpoint": {
                    "step": "codex-session-finished",
                    "output_tokens": 20,
                    "cache_write_tokens": 40,
                    "cache_write_5m_tokens": 40
                }
            }),
        ),
    ];
    let (costs, _) = seat_costs(&events);
    let seat = &costs["implement"];
    assert_eq!(seat["cache_write_tokens"], 40);
    assert!(seat.get("cache_write_5m_tokens").is_none());
    assert!(seat.get("cache_write_1h_tokens").is_none());
}

fn assert_usage_totals(seat: &Value, expected: (u64, u64, u64, u64, u64)) {
    let (input, output, write, write_5m, write_1h) = expected;
    assert_eq!(seat["input_tokens"], input);
    assert_eq!(seat["output_tokens"], output);
    assert_eq!(seat["cache_write_tokens"], write);
    assert_eq!(seat["cache_write_5m_tokens"], write_5m);
    assert_eq!(seat["cache_write_1h_tokens"], write_1h);
}

fn implement_seq(steps: Vec<EventEnvelope>) -> Value {
    let mut events = vec![event(
        EventType::EffectRequested,
        json!({"effect_id": "fx", "seat": "implement"}),
    )];
    events.extend(steps);
    seat_costs(&events).0.remove("implement").unwrap()
}

fn att_start(attempt_id: &str) -> EventEnvelope {
    event(
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": attempt_id}),
    )
}

fn att_cp(attempt_id: &str, checkpoint: Value) -> EventEnvelope {
    event(
        EventType::EffectCheckpointed,
        json!({"effect_id": "fx", "attempt_id": attempt_id, "checkpoint": checkpoint}),
    )
}

#[test]
fn legacy_usage_reported_checkpoint_survives_result_usage_and_yields_to_finishing_step() {
    let run = |checkpoints: Vec<Value>, result: Value| {
        let mut steps = vec![att_start("a1")];
        steps.extend(checkpoints.into_iter().map(|cp| att_cp("a1", cp)));
        steps.push(event(
            EventType::EffectSucceeded,
            json!({"effect_id": "fx", "attempt_id": "a1", "result": result}),
        ));
        implement_seq(steps)
    };

    // 1. Legacy usage-reported survives result carrying input_tokens or output_tokens.
    for result in [
        json!({"result": "complete", "input_tokens": 120}),
        json!({"result": "complete", "output_tokens": 7}),
    ] {
        let seat = run(
            vec![json!({"step": "usage-reported", "input_tokens": 100})],
            result,
        );
        assert_eq!(seat["input_tokens"], 100);
        assert_eq!(seat["output_tokens"], "not reported");
    }

    // 2. Later usage-reported replaces earlier usage-reported and still resists result.
    let seat = run(
        vec![
            json!({"step": "usage-reported", "input_tokens": 100}),
            json!({"step": "usage-reported", "input_tokens": 110}),
        ],
        json!({"result": "complete", "input_tokens": 120}),
    );
    assert_eq!(seat["input_tokens"], 110);

    // 3. Real finishing step supersedes legacy usage-reported, and a stray
    // usage-reported after the finishing step does not overwrite it.
    let seat = run(
        vec![
            json!({"step": "usage-reported", "input_tokens": 100}),
            json!({"step": "claude-code-session-finished", "input_tokens": 100, "output_tokens": 10}),
            json!({"step": "usage-reported", "input_tokens": 5}),
        ],
        json!({"result": "complete", "input_tokens": 999}),
    );
    assert_eq!(seat["input_tokens"], 100);
    assert_eq!(seat["output_tokens"], 10);

    // 4. session-started remains ignored so result fallback applies.
    let seat = run(
        vec![json!({"step": "session-started", "session_id": "s-1", "input_tokens": 10})],
        json!({"result": "complete", "output_tokens": 7}),
    );
    assert_eq!(seat["input_tokens"], "not reported");
    assert_eq!(seat["output_tokens"], 7);

    // 5. Float-encoded or orphan-tier-only checkpoints that decode to empty
    // usage do not fence off `add_result`'s integer fallback.
    for undecodable in [
        json!({"step": "usage-reported", "input_tokens": 100.0}),
        json!({"step": "claude-code-session-finished", "input_tokens": 100.0}),
        json!({"step": "usage-reported", "cache_write_5m_tokens": 10}),
    ] {
        let seat = run(
            vec![undecodable],
            json!({"result": "complete", "output_tokens": 7}),
        );
        assert_eq!(seat["input_tokens"], "not reported");
        assert_eq!(seat["output_tokens"], 7);
    }
}

#[test]
fn repeated_turn_dedup_and_interleaved_late_finish_stay_attributed_per_attempt() {
    let turn_cp = |input: u64, write: u64| {
        json!({"step": "seat-turn", "turn": 1, "input_tokens": input,
               "output_tokens": 1, "cache_write_tokens": write})
    };
    let turn40 = turn_cp(100, 40);
    let finish40 = json!({
        "step": "claude-code-session-finished", "input_tokens": 100, "output_tokens": 10,
        "cache_write_tokens": 40, "cache_write_5m_tokens": 40
    });

    // Repeated Claude assistant content-block rows (plus a tokenless tool block)
    // deduplicate before `settles_cache_tiers`.
    let seat = implement_seq(vec![
        att_start("a1"),
        att_cp("a1", turn40.clone()),
        att_cp(
            "a1",
            json!({"step": "seat-turn", "turn": 1, "tool": "Edit"}),
        ),
        att_cp("a1", turn40.clone()),
        att_cp("a1", finish40.clone()),
    ]);
    assert_eq!(seat["cache_write_tokens"], 40);
    assert_eq!(seat["cache_write_5m_tokens"], 40);
    assert!(seat.get("cache_write_1h_tokens").is_none());

    // Interleaved late finish for `a1` after `a2` starts stays on `a1`.
    let seat = implement_seq(vec![
        att_start("a1"),
        att_cp("a1", turn40),
        att_start("a2"),
        att_cp(
            "a2",
            json!({
                "step": "seat-turn", "turn": 1, "input_tokens": 120, "output_tokens": 1,
                "cache_write_tokens": 15, "cache_write_1h_tokens": 15
            }),
        ),
        att_cp("a1", finish40),
        att_cp(
            "a2",
            json!({"step": "claude-code-session-finished", "input_tokens": 120, "output_tokens": 20}),
        ),
    ]);
    assert_eq!(seat["cache_write_tokens"], 55);
    assert_eq!(seat["cache_write_5m_tokens"], 40);
    assert_eq!(seat["cache_write_1h_tokens"], 15);

    // Reopening the same attempt_id starts a fresh generation so identical
    // turns across openings are not deduplicated together.
    let seat = implement_seq(vec![
        att_start("a1"),
        att_cp("a1", turn_cp(100, 40)),
        event(
            EventType::EffectFailed,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
        ),
        att_start("a1"),
        att_cp("a1", turn_cp(100, 40)),
        att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished", "input_tokens": 100, "output_tokens": 10,
                "cache_write_tokens": 40, "cache_write_5m_tokens": 40
            }),
        ),
    ]);
    assert_eq!(seat["cache_write_tokens"], 80);
    assert_eq!(seat["cache_write_5m_tokens"], 40);
    assert!(seat.get("cache_write_1h_tokens").is_none());
    // Settling finish also supplies final output/reasoning (not streamed turn output).
    assert_eq!(seat["output_tokens"], 11);
}

#[test]
fn settled_tiers_output_invalid_split_and_reopen_two_finishings() {
    let turn_cp = |input: u64, write: u64| {
        json!({"step": "seat-turn", "turn": 1, "input_tokens": input,
               "output_tokens": 1, "cache_write_tokens": write})
    };
    // SettledTiers replaces streamed turn output and carries reasoning from the finish.
    let seat = implement_seq(vec![
        att_start("a1"),
        att_cp("a1", turn_cp(100, 40)),
        att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished", "input_tokens": 100,
                "output_tokens": 10, "reasoning_output_tokens": 2,
                "cache_write_tokens": 40, "cache_write_5m_tokens": 40
            }),
        ),
    ]);
    assert_eq!(seat["output_tokens"], 10);
    assert_eq!(seat["reasoning_output_tokens"], 2);
    assert_eq!(seat["cache_write_tokens"], 40);
    assert_eq!(seat["cache_write_5m_tokens"], 40);

    // Invalid per-turn tier split (5m > cache_write) is discarded per record,
    // never validated only after summing with a later valid turn.
    let seat = implement_seq(vec![
        att_start("a1"),
        att_cp(
            "a1",
            json!({
                "step": "seat-turn", "turn": 1, "input_tokens": 100,
                "output_tokens": 1, "cache_write_tokens": 10, "cache_write_5m_tokens": 20
            }),
        ),
        att_cp("a1", turn_cp(120, 20)),
    ]);
    assert_eq!(seat["cache_write_tokens"], 30);
    assert!(seat.get("cache_write_5m_tokens").is_none());
    assert!(seat.get("cache_write_1h_tokens").is_none());

    // Reopened attempt with two finishing records moves the finishing session
    // flag off opening 1, matching sites and SeatRow.
    let seat = implement_seq(vec![
        att_start("a1"),
        att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished", "input_tokens": 100,
                "output_tokens": 10, "cache_write_tokens": 40, "cache_write_5m_tokens": 40
            }),
        ),
        event(
            EventType::EffectFailed,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
        ),
        att_start("a1"),
        att_cp(
            "a1",
            json!({
                "step": "seat-turn", "turn": 1, "input_tokens": 120, "output_tokens": 2,
                "cache_write_tokens": 15, "cache_write_1h_tokens": 15
            }),
        ),
        att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished", "input_tokens": 120,
                "output_tokens": 20, "reasoning_output_tokens": 3
            }),
        ),
    ]);
    assert_eq!(seat["input_tokens"], 120);
    assert_eq!(seat["output_tokens"], 20);
    assert_eq!(seat["reasoning_output_tokens"], 3);
    assert_eq!(seat["cache_write_tokens"], 15);
    assert!(seat.get("cache_write_5m_tokens").is_none());
    assert_eq!(seat["cache_write_1h_tokens"], 15);
}

/// Number events sequentially from 1 so `Account::whole` and `SeatRow` round-trips work.
fn numbered(mut events: Vec<EventEnvelope>) -> Vec<EventEnvelope> {
    for (idx, ev) in events.iter_mut().enumerate() {
        ev.seq = (idx + 1) as u64;
    }
    events
}

fn implement_req() -> EventEnvelope {
    event(
        EventType::EffectRequested,
        json!({"effect_id": "fx", "seat": "implement"}),
    )
}

/// Fold `events` through both `seat_costs` and persisted `SeatRow` round-trip,
/// asserting exact parity and returning the JSON for `"implement"` plus rows.
fn verify_row_parity(events: &[EventEnvelope]) -> (Value, Vec<crate::seat::row::SeatRow>) {
    use crate::seat::row::{costs as row_costs, SeatRow};
    use crate::summary::Account;

    let acct = Account::whole("r", events);
    let rows: Vec<SeatRow> = acct
        .seats()
        .iter()
        .map(|r| SeatRow::of_data(r.data()).unwrap())
        .collect();
    let (jc, _) = super::seat_costs(events);
    assert_eq!(jc, row_costs(&rows).0);
    (serde_json::to_value(&jc["implement"]).unwrap(), rows)
}

/// A second usage-less finishing checkpoint in the same opening clears the
/// earlier finishing checkpoint's usage and settling state so `seat_costs`
/// matches `SeatRow` participant facts.
#[test]
fn usage_less_second_finishing_checkpoint_clears_stale_finishing_counters() {
    use crate::seat::row::facts;

    let finish_with_usage = json!({
        "step": "claude-code-session-finished", "input_tokens": 100, "output_tokens": 50,
        "cache_write_tokens": 40, "cache_write_5m_tokens": 40
    });
    let finish_empty = json!({"step": "claude-code-session-finished"});
    let turn = json!({
        "step": "seat-turn", "turn": 1, "input_tokens": 100, "output_tokens": 1,
        "cache_write_tokens": 40
    });

    let no_turns = numbered(vec![
        implement_req(),
        att_start("a1"),
        att_cp("a1", finish_with_usage.clone()),
        att_cp("a1", finish_empty.clone()),
        att_cp("a1", finish_empty.clone()),
    ]);
    let (v_a, rows_a) = verify_row_parity(&no_turns);
    assert_eq!(facts(&rows_a)[0].usage, None);
    assert_eq!(v_a["output_tokens"], "not reported");
    assert!(v_a.get("cache_write_tokens").is_none());

    let with_turn = numbered(vec![
        implement_req(),
        att_start("a1"),
        att_cp("a1", turn),
        att_cp("a1", finish_with_usage),
        att_cp("a1", finish_empty),
    ]);
    let (v_b, rows_b) = verify_row_parity(&with_turn);
    let part_b = facts(&rows_b)[0].usage.clone().unwrap();
    assert_eq!(
        (
            part_b.output_tokens,
            part_b.cache_write_tokens,
            part_b.cache_write_5m_tokens,
        ),
        (Some(1), Some(40), None)
    );
    assert_eq!(v_b["output_tokens"], 1);
    assert_eq!(v_b["cache_write_tokens"], 40);
    assert!(v_b.get("cache_write_5m_tokens").is_none());
}

/// Cross-attempt `model_usage` cost overflow (`1e308 + 1e308 -> +inf`) fails
/// closed by omitting `cost_usd` (never serializing `null` or resurrecting a
/// later finite attempt's cost) and pruning entries that carried cost alone.
#[test]
fn cross_attempt_model_cost_overflow_omits_cost_usd_fail_closed() {
    let attempt = |id: &str, toks: u64, cost: f64| {
        vec![
            att_start(id),
            att_cp(
                id,
                json!({
                    "step": "claude-code-session-finished",
                    "model_usage": {
                        "tok": {"input_tokens": toks, "cost_usd": cost},
                        "cost_only": {"cost_usd": cost}
                    }
                }),
            ),
        ]
    };
    let mut steps = vec![implement_req()];
    steps.extend(attempt("a1", 10, 1.0e308));
    steps.extend(attempt("a2", 20, 1.0e308));
    steps.extend(attempt("a3", 5, 0.5));
    let (v, _) = verify_row_parity(&numbered(steps));
    assert_eq!(v["model_usage"]["tok"]["input_tokens"], 35);
    assert!(v["model_usage"]["tok"].get("cost_usd").is_none());
    assert!(v["model_usage"].get("cost_only").is_none());
}

/// Incremental prefix folding stays exact across many sequential attempts,
/// interleaved late checkpoints on an earlier frozen attempt, and reopened
/// finishing clears.
#[test]
fn incremental_attempt_prefix_handles_many_attempts_and_interleaved_mutations() {
    let mut steps = vec![implement_req()];
    for i in 0..100u64 {
        let id = format!("a{i}");
        steps.push(att_start(&id));
        steps.push(att_cp(
            &id,
            json!({"step": "seat-turn", "turn": 1, "input_tokens": 10, "output_tokens": 2}),
        ));
    }
    steps.push(att_cp(
        "a0",
        json!({"step": "seat-turn", "turn": 2, "input_tokens": 7, "output_tokens": 3}),
    ));
    steps.push(att_cp(
        "a0",
        json!({"step": "claude-code-session-finished", "input_tokens": 17, "output_tokens": 50}),
    ));
    steps.push(att_start("a0"));
    steps.push(att_cp(
        "a0",
        json!({"step": "claude-code-session-finished", "input_tokens": 4, "output_tokens": 9}),
    ));
    let (v, _) = verify_row_parity(&numbered(steps));
    // 100 * 10 + 7 (late turn) + 4 (reopened finish-only opening) = 1011
    assert_eq!(v["input_tokens"], 1011);
    // 99 * 2 + (2 + 3 on a0 opening 0, finish cleared!) + 9 (a0 opening 1) = 212
    assert_eq!(v["output_tokens"], 212);
}

/// A second finishing checkpoint with no usage and no `model_usage` clears the
/// earlier finishing checkpoint's `model_usage` and `MODEL_USAGE` / `FINISHING_USAGE`
/// marks so a terminal result's newer `model_usage` and counters are not suppressed.
#[test]
fn empty_second_finishing_clears_stale_model_usage_and_allows_result_fallback() {
    let finish_old = json!({
        "step": "claude-code-session-finished",
        "output_tokens": 50,
        "model_usage": {"old": {"output_tokens": 10}}
    });
    let finish_empty = json!({"step": "claude-code-session-finished"});
    let result_new = event(
        EventType::EffectSucceeded,
        json!({
            "effect_id": "fx",
            "attempt_id": "a1",
            "result": {
                "result": "complete",
                "output_tokens": 12,
                "model_usage": {"new": {"output_tokens": 12}}
            }
        }),
    );

    let cleared_only = numbered(vec![
        implement_req(),
        att_start("a1"),
        att_cp("a1", finish_old.clone()),
        att_cp("a1", finish_empty.clone()),
    ]);
    let (v_cleared, _) = verify_row_parity(&cleared_only);
    assert_eq!(v_cleared["output_tokens"], "not reported");
    assert!(v_cleared.get("model_usage").is_none());

    let with_result = numbered(vec![
        implement_req(),
        att_start("a1"),
        att_cp("a1", finish_old),
        att_cp("a1", finish_empty),
        result_new,
    ]);
    let (v_res, _) = verify_row_parity(&with_result);
    assert_eq!(v_res["output_tokens"], 12);
    assert_eq!(v_res["model_usage"], json!({"new": {"output_tokens": 12}}));
}

/// 1,000 sequential attempts with distinct models fold incrementally in
/// `AttemptState::sync` without cloning the frozen prefix map per finish, and
/// stay exact after a late interleaved mutation and reopened finish clear.
#[test]
fn many_distinct_model_attempts_sync_incrementally_with_interleaved_mutation() {
    let mut steps = vec![implement_req()];
    for i in 0..1_000u64 {
        let id = format!("a{i}");
        let model = format!("m{i}");
        steps.push(att_start(&id));
        steps.push(att_cp(
            &id,
            json!({
                "step": "claude-code-session-finished",
                "output_tokens": 2,
                "model_usage": {model: {"output_tokens": 2}}
            }),
        ));
    }
    // Late replacement on frozen attempt a0 + reopened finish clear on a1.
    steps.push(att_cp(
        "a0",
        json!({
            "step": "claude-code-session-finished",
            "output_tokens": 5,
            "model_usage": {"m0": {"output_tokens": 5}}
        }),
    ));
    steps.push(att_start("a1"));
    steps.push(att_cp(
        "a1",
        json!({
            "step": "claude-code-session-finished",
            "output_tokens": 7,
            "model_usage": {"m1-reopen": {"output_tokens": 7}}
        }),
    ));
    let (v, _) = verify_row_parity(&numbered(steps));
    // 998 * 2 + 5 (a0) + 7 (a1 reopen, earlier finish cleared) = 2008
    assert_eq!(v["output_tokens"], 2008);
    let mu = v["model_usage"].as_object().unwrap();
    assert_eq!(mu.len(), 1_000);
    assert_eq!(mu.get("m1"), None);
    assert_eq!(
        mu.values()
            .map(|usage| usage["output_tokens"].as_u64().unwrap())
            .sum::<u64>(),
        2008
    );
    assert_eq!(mu["m0"]["output_tokens"], 5);
    assert_eq!(mu["m1-reopen"]["output_tokens"], 7);
    assert_eq!(mu["m999"]["output_tokens"], 2);
}

/// An agent-resolved sequence step (provenance `member = Some(step)`, no
/// seat-level provenance entry) shares its attempt opening bucket between
/// member-tagged checkpoints and the terminal result, preventing double
/// counting both with and without `"step"` on `EffectSucceeded`, while still
/// falling back to the result when no checkpoint reported usage/turns/cost.
#[test]
fn agent_resolved_sequence_step_dedups_result_and_falls_back_when_silent() {
    let sited_step_start = || {
        event(
            EventType::EffectStarted,
            json!({
                "effect_id": "fx",
                "attempt_id": "a1",
                "provenance": [{"member": "build", "provider": "anthropic"}]
            }),
        )
    };
    let finish = json!({
        "step": "claude-code-session-finished",
        "member": "build",
        "input_tokens": 100,
        "output_tokens": 50,
        "num_turns": 3,
        "total_cost_usd": 0.25,
        "model_usage": {"claude": {"output_tokens": 50, "cost_usd": 0.25}}
    });
    let result_body = json!({
        "result": "complete",
        "input_tokens": 100,
        "output_tokens": 50,
        "num_turns": 3,
        "total_cost_usd": 0.25,
        "model_usage": {"claude": {"output_tokens": 50, "cost_usd": 0.25}}
    });

    for with_step in [true, false] {
        let mut payload = json!({"effect_id": "fx", "attempt_id": "a1", "result": result_body});
        if with_step {
            payload["step"] = json!("build");
        }
        let events = numbered(vec![
            implement_req(),
            sited_step_start(),
            att_cp("a1", finish.clone()),
            event(EventType::EffectSucceeded, payload),
        ]);
        let (v, _) = verify_row_parity(&events);
        assert_eq!(v["input_tokens"], 100);
        assert_eq!(v["output_tokens"], 50);
        assert_eq!(v["turns"], 3);
        assert_eq!(v["cost_usd"], 0.25);
        assert_eq!(
            v["model_usage"],
            json!({"claude": {"output_tokens": 50, "cost_usd": 0.25}})
        );
    }

    // Without checkpoints reporting accounting, result fallback still populates it.
    let silent = numbered(vec![
        implement_req(),
        sited_step_start(),
        event(
            EventType::EffectSucceeded,
            json!({"effect_id": "fx", "attempt_id": "a1", "step": "build", "result": result_body}),
        ),
    ]);
    let (v_silent, _) = verify_row_parity(&silent);
    assert_eq!(v_silent["input_tokens"], 100);
    assert_eq!(v_silent["output_tokens"], 50);
    assert_eq!(v_silent["turns"], 3);
    assert_eq!(v_silent["cost_usd"], 0.25);
    assert_eq!(
        v_silent["model_usage"],
        json!({"claude": {"output_tokens": 50, "cost_usd": 0.25}})
    );
}

/// Clearing legacy `usage-reported` via a finishing step and an empty finish
/// (or directly via an empty finish) leaves no stale bit blocking
/// `add_result`'s token fallback.
#[test]
fn legacy_usage_cleared_by_empty_finishing_allows_result_fallback() {
    let legacy = json!({"step": "usage-reported", "input_tokens": 100});
    let finish_full = json!({
        "step": "claude-code-session-finished",
        "input_tokens": 100,
        "output_tokens": 50
    });
    let finish_empty = json!({"step": "claude-code-session-finished"});
    let succeeded = || {
        event(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "fx",
                "attempt_id": "a1",
                "result": {"result": "complete", "output_tokens": 12}
            }),
        )
    };

    for checkpoints in [
        vec![legacy.clone(), finish_full, finish_empty.clone()],
        vec![legacy, finish_empty],
    ] {
        let mut steps = vec![implement_req(), att_start("a1")];
        steps.extend(checkpoints.into_iter().map(|cp| att_cp("a1", cp)));
        steps.push(succeeded());
        let (v, _) = verify_row_parity(&numbered(steps));
        assert_eq!(v["input_tokens"], "not reported");
        assert_eq!(v["output_tokens"], 12);
    }
}

/// Within one attempt bucket, earlier step accounting (`step-1`) never
/// suppresses a later step's (`step-2`) terminal result fallback, while
/// `step-1`'s own result (including pre-start unsited checkpoint -> post-start
/// sited result), a duplicate `step-2` result, and a whole-attempt
/// (`step: None`) result all deduplicate cleanly.
#[test]
fn per_step_result_fallback_not_suppressed_by_earlier_step_accounting() {
    let sited_both = || {
        event(
            EventType::EffectStarted,
            json!({
                "effect_id": "fx", "attempt_id": "a1",
                "provenance": [
                    {"member": "step-1", "provider": "anthropic"},
                    {"member": "step-2", "provider": "anthropic"}
                ]
            }),
        )
    };
    let succeeded = |step: Option<&str>, result: &Value| {
        let mut payload = json!({"effect_id": "fx", "attempt_id": "a1", "result": result});
        if let Some(name) = step {
            payload["step"] = json!(name);
        }
        event(EventType::EffectSucceeded, payload)
    };
    let step1_turn = json!({
        "step": "seat-turn", "member": "step-1", "turn": 1,
        "input_tokens": 100, "output_tokens": 5, "cache_write_tokens": 40
    });
    let step1_finish = json!({
        "step": "claude-code-session-finished", "member": "step-1",
        "input_tokens": 100, "output_tokens": 50,
        "cache_write_tokens": 40, "cache_write_5m_tokens": 40,
        "num_turns": 3, "total_cost_usd": 0.25,
        "model_usage": {"m1": {"output_tokens": 50, "cost_usd": 0.25}}
    });
    let step2_result = json!({
        "result": "complete", "input_tokens": 200, "output_tokens": 70,
        "cache_write_tokens": 30, "cache_write_5m_tokens": 10, "cache_write_1h_tokens": 20,
        "num_turns": 4, "total_cost_usd": 0.40,
        "model_usage": {"m2": {"output_tokens": 70, "cost_usd": 0.40}}
    });
    let step1_dup = json!({
        "result": "complete", "input_tokens": 999, "output_tokens": 999,
        "num_turns": 99, "total_cost_usd": 99.0,
        "model_usage": {"m1-dup": {"output_tokens": 999, "cost_usd": 99.0}}
    });

    let events = numbered(vec![
        implement_req(),
        sited_both(),
        att_cp("a1", step1_turn),
        att_cp("a1", step1_finish),
        succeeded(Some("step-1"), &step1_dup),
        succeeded(Some("step-2"), &step2_result),
        succeeded(Some("step-2"), &step2_result),
        succeeded(None, &step1_dup),
    ]);
    let (v, _) = verify_row_parity(&events);
    assert_eq!(v["input_tokens"], 300);
    assert_eq!(v["output_tokens"], 120);
    assert_eq!(v["cache_write_tokens"], 70);
    assert_eq!(v["cache_write_5m_tokens"], 50);
    assert_eq!(v["cache_write_1h_tokens"], 20);
    assert_eq!(v["turns"], 7);
    assert_eq!(v["cost_usd"], 0.65);
    assert_eq!(
        v["model_usage"],
        json!({
            "m1": {"output_tokens": 50, "cost_usd": 0.25},
            "m2": {"output_tokens": 70, "cost_usd": 0.40}
        })
    );

    // Pre-start unsited checkpoint alone on step-1 still deduplicates a later
    // post-start sited step-1 result.
    let unsited_to_sited = numbered(vec![
        implement_req(),
        att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished", "member": "step-1",
                "output_tokens": 11, "num_turns": 2, "total_cost_usd": 0.15,
                "model_usage": {"m1": {"output_tokens": 11, "cost_usd": 0.15}}
            }),
        ),
        sited_both(),
        succeeded(Some("step-1"), &step1_dup),
    ]);
    let (v_pre, _) = verify_row_parity(&unsited_to_sited);
    assert_eq!(v_pre["output_tokens"], 11);
    assert_eq!(v_pre["turns"], 2);
    assert_eq!(v_pre["cost_usd"], 0.15);
    assert_eq!(
        v_pre["model_usage"],
        json!({"m1": {"output_tokens": 11, "cost_usd": 0.15}})
    );
}

/// Many sequential reopenings of the same attempt with finishing checkpoints
/// clear every earlier opening via `AttemptState::finishing_sites` in `O(log n)`
/// per finish, leaving only the final opening's finishing usage.
#[test]
fn many_sequential_reopenings_clear_all_earlier_finishing_usage() {
    let mut steps = vec![implement_req()];
    for i in 0..300u64 {
        steps.push(if i % 2 == 0 {
            event(
                EventType::EffectStarted,
                json!({
                    "effect_id": "fx",
                    "attempt_id": "a1",
                    "provenance": [{"member": null, "provider": "anthropic"}]
                }),
            )
        } else {
            att_start("a1")
        });
        steps.push(att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished",
                "input_tokens": 10 + i,
                "output_tokens": 20 + i
            }),
        ));
    }
    let (v, _) = verify_row_parity(&numbered(steps));
    assert_eq!(v["input_tokens"], 309);
    assert_eq!(v["output_tokens"], 319);
}

/// Finishing checkpoints clear earlier `finishing_usage` written by any path:
/// legacy `usage-reported` checkpoints, `add_result` fallbacks, and pre-start
/// unsited legacy / result records on the same opening.
#[test]
fn finishing_checkpoint_clears_earlier_legacy_and_result_finishing() {
    let sited_start = || {
        event(
            EventType::EffectStarted,
            json!({
                "effect_id": "fx",
                "attempt_id": "a1",
                "provenance": [{"member": null, "provider": "anthropic"}]
            }),
        )
    };
    let legacy_cp = json!({"step": "usage-reported", "output_tokens": 100});
    let result_ev = || {
        event(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "fx",
                "attempt_id": "a1",
                "result": {"result": "complete", "output_tokens": 100}
            }),
        )
    };
    let finish_cp = json!({"step": "claude-code-session-finished", "output_tokens": 40});

    // 1. Earlier opening legacy `usage-reported` cleared by reopened finish.
    let (v1, _) = verify_row_parity(&numbered(vec![
        implement_req(),
        att_start("a1"),
        att_cp("a1", legacy_cp.clone()),
        att_start("a1"),
        att_cp("a1", finish_cp.clone()),
    ]));
    assert_eq!(v1["output_tokens"], 40);

    // 2. Earlier opening `add_result` fallback cleared by reopened finish.
    let (v2, _) = verify_row_parity(&numbered(vec![
        implement_req(),
        att_start("a1"),
        result_ev(),
        att_start("a1"),
        att_cp("a1", finish_cp.clone()),
    ]));
    assert_eq!(v2["output_tokens"], 40);

    // 3. Pre-start unsited legacy `usage-reported` cleared by same-opening sited finish.
    let (v3, _) = verify_row_parity(&numbered(vec![
        implement_req(),
        att_cp("a1", legacy_cp),
        sited_start(),
        att_cp("a1", finish_cp.clone()),
    ]));
    assert_eq!(v3["output_tokens"], 40);

    // 4. Pre-start unsited `add_result` cleared by same-opening sited finish.
    let (v4, _) = verify_row_parity(&numbered(vec![
        implement_req(),
        result_ev(),
        sited_start(),
        att_cp("a1", finish_cp.clone()),
    ]));
    assert_eq!(v4["output_tokens"], 40);

    // 5. Attempt-less `usage-reported` routed into sited `a1` is cleared by named sited finish.
    let (v5, _) = verify_row_parity(&numbered(vec![
        implement_req(),
        sited_start(),
        event(
            EventType::EffectCheckpointed,
            json!({"effect_id": "fx", "checkpoint": {"step": "usage-reported", "output_tokens": 100}}),
        ),
        att_cp("a1", finish_cp.clone()),
    ]));
    assert_eq!(v5["output_tokens"], 40);

    // 6. Attempt-less `add_result` routed into sited `a1` is cleared by named sited finish.
    let (v6, _) = verify_row_parity(&numbered(vec![
        implement_req(),
        sited_start(),
        event(
            EventType::EffectSucceeded,
            json!({"effect_id": "fx", "result": {"result": "complete", "output_tokens": 100}}),
        ),
        att_cp("a1", finish_cp),
    ]));
    assert_eq!(v6["output_tokens"], 40);
}

#[test]
fn reopened_finish_clears_model_only_checkpoint_and_result() {
    let stale = json!({"stale": {"output_tokens": 100}});
    let checkpoint = att_cp(
        "a1",
        json!({"step": "claude-code-session-finished", "model_usage": stale}),
    );
    let result = event(
        EventType::EffectSucceeded,
        json!({"effect_id": "fx", "attempt_id": "a1", "result": {"model_usage": stale}}),
    );
    for earlier in [checkpoint, result] {
        let source = earlier.event_type;
        let (v, _) = verify_row_parity(&numbered(vec![
            implement_req(),
            att_start("a1"),
            earlier,
            att_start("a1"),
            att_cp(
                "a1",
                json!({
                    "step": "claude-code-session-finished",
                    "output_tokens": 40,
                    "model_usage": {"current": {"output_tokens": 40}}
                }),
            ),
        ]));
        assert_eq!(v["output_tokens"], 40);
        assert_eq!(
            v["model_usage"],
            json!({"current": {"output_tokens": 40}}),
            "{source:?}"
        );
    }
}

/// Legacy `usage-reported` suppression after a finishing checkpoint is scoped
/// per member: step-1's finishing checkpoint suppresses step-1's own later
/// `usage-reported` checkpoint without suppressing step-2's `usage-reported`.
#[test]
fn legacy_usage_reported_gate_is_scoped_per_member() {
    let start = event(
        EventType::EffectStarted,
        json!({
            "effect_id": "fx",
            "attempt_id": "a1",
            "provenance": [
                {"member": "step-1", "provider": "anthropic"},
                {"member": "step-2", "provider": "anthropic"}
            ]
        }),
    );
    let step1_finish = att_cp(
        "a1",
        json!({"step": "claude-code-session-finished", "member": "step-1", "output_tokens": 17}),
    );
    let step1_legacy = att_cp(
        "a1",
        json!({"step": "usage-reported", "member": "step-1", "output_tokens": 99}),
    );
    let step2_legacy = att_cp(
        "a1",
        json!({"step": "usage-reported", "member": "step-2", "output_tokens": 11}),
    );

    // Both post-start sited and pre-start unsited finishing checkpoints on
    // step-1 suppress step-1's later `usage-reported` while admitting step-2.
    for prefix in [
        vec![start.clone(), step1_finish.clone()],
        vec![step1_finish.clone(), start.clone()],
    ] {
        let mut seq = vec![implement_req()];
        seq.extend(prefix);
        seq.push(step1_legacy.clone());
        seq.push(step2_legacy.clone());
        let (v, _) = verify_row_parity(&numbered(seq));
        assert_eq!(v["output_tokens"], 28);
    }

    // Sticky per-member gate: an empty second finish clears step-1's finishing
    // usage without lifting step-1's suppression of later legacy `usage-reported`,
    // while leaving step-3's legacy checkpoint and step-1's terminal fallback intact.
    let step2_finish = att_cp(
        "a1",
        json!({"step": "claude-code-session-finished", "member": "step-2", "output_tokens": 11}),
    );
    let step1_empty_finish = att_cp(
        "a1",
        json!({"step": "claude-code-session-finished", "member": "step-1"}),
    );
    let (v_sticky, _) = verify_row_parity(&numbered(vec![
        implement_req(),
        start.clone(),
        step1_finish.clone(),
        step2_finish.clone(),
        step1_empty_finish.clone(),
        step1_legacy.clone(),
    ]));
    assert_eq!(v_sticky["output_tokens"], 11);

    let (v_fresh_and_result, _) = verify_row_parity(&numbered(vec![
        implement_req(),
        start,
        step1_finish,
        step2_finish,
        step1_empty_finish,
        step1_legacy,
        att_cp(
            "a1",
            json!({"step": "usage-reported", "member": "step-3", "output_tokens": 7}),
        ),
        event(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "fx",
                "attempt_id": "a1",
                "step": "step-1",
                "result": {"result": "complete", "output_tokens": 23}
            }),
        ),
    ]));
    assert_eq!(v_fresh_and_result["output_tokens"], 41);
}

mod scale;

/// `UsageTree` keeps token-usage updates `O(N log N)` across distinct
/// finished attempts, legacy-usage openings cleared at
/// the end, and multi-member sequential reopenings, verified bit-exact against
/// an independent from-scratch reference fold.
#[test]
fn usage_tree_keeps_distinct_attempts_legacy_openings_and_reopens_n_log_n() {
    let run_fold = |events: &[EventEnvelope]| -> (super::AttemptState, Value) {
        let (attempt, _, v) = scale::fold_and_check(events);
        (attempt, v)
    };

    // 1. 500 distinct attempt IDs each recording 1 finishing checkpoint.
    let mut distinct = vec![implement_req()];
    for i in 0..500u64 {
        let id = format!("att-{i}");
        distinct.push(att_start(&id));
        distinct.push(att_cp(
            &id,
            json!({"step": "claude-code-session-finished", "output_tokens": 3}),
        ));
    }
    let (att_distinct, v_distinct) = run_fold(&numbered(distinct));
    assert_eq!(v_distinct["output_tokens"], 1500);
    assert!(
        att_distinct.usage_tree_updates() < 10_000,
        "expected O(N log N) updates for distinct attempts, got {}",
        att_distinct.usage_tree_updates()
    );

    // 2. 500 openings of one attempt ID writing legacy `usage-reported`, cleared by 1 finish.
    let mut legacy = vec![implement_req()];
    for i in 0..500u64 {
        legacy.push(att_start("a1"));
        legacy.push(att_cp(
            "a1",
            json!({"step": "usage-reported", "output_tokens": 10 + i}),
        ));
    }
    legacy.push(att_cp(
        "a1",
        json!({"step": "claude-code-session-finished", "output_tokens": 77}),
    ));
    let (att_legacy, v_legacy) = run_fold(&numbered(legacy));
    assert_eq!(v_legacy["output_tokens"], 77);
    assert!(
        att_legacy.usage_tree_updates() < 15_000,
        "expected O(N log N) updates for legacy openings, got {}",
        att_legacy.usage_tree_updates()
    );

    // 3. 500 sequential reopens with 2 finishing members + model_usage in insertion order.
    let mut reopens = vec![implement_req()];
    for i in 0..500u64 {
        reopens.push(event(
            EventType::EffectStarted,
            json!({
                "effect_id": "fx",
                "attempt_id": "a1",
                "provenance": [
                    {"member": "alpha", "provider": "anthropic"},
                    {"member": "beta", "provider": "anthropic"}
                ]
            }),
        ));
        reopens.push(att_cp(
            "a1",
            json!({"step": "seat-turn", "member": "alpha", "turn": 1, "input_tokens": 10}),
        ));
        reopens.push(att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished",
                "member": "alpha",
                "output_tokens": 100 + i,
                "model_usage": {"m-a": {"output_tokens": 100 + i, "cost_usd": 0.01}}
            }),
        ));
        reopens.push(att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished",
                "member": "beta",
                "input_tokens": 5,
                "output_tokens": 200 + i,
                "model_usage": {"m-b": {"output_tokens": 200 + i, "cost_usd": 0.02}}
            }),
        ));
    }
    let (att_reopens, v_reopens) = run_fold(&numbered(reopens));
    assert_eq!(v_reopens["input_tokens"], 5005);
    assert_eq!(v_reopens["output_tokens"], 1298);
    assert_eq!(v_reopens["model_usage"]["m-a"]["output_tokens"], 599);
    assert_eq!(v_reopens["model_usage"]["m-b"]["output_tokens"], 699);
    assert!(
        att_reopens.usage_tree_updates() < 30_000,
        "expected O(N log N) updates for multi-member reopens, got {}",
        att_reopens.usage_tree_updates()
    );
}

#[test]
fn zero_checkpoint_turns_leave_the_result_fallback_available() {
    let mut accounting = EffectAccounting::default();
    let mut attempts = AttemptState::default();
    accounting.add_checkpoint(None, &json!({"num_turns": 0}), &mut attempts);
    let (opening, _) = attempts.opening_for(None, None);
    assert!(!attempts.bucket_at_mut(opening).has_turns_count_for(None));

    accounting.add_result(None, None, &json!({"num_turns": 3}), &mut attempts);
    assert_eq!(accounting.turns, 3);
}

#[test]
fn zero_result_turns_leave_the_next_result_fallback_available() {
    let mut accounting = EffectAccounting::default();
    let mut attempts = AttemptState::default();
    accounting.add_result(None, None, &json!({"num_turns": 0}), &mut attempts);
    let (opening, _) = attempts.opening_for(None, None);
    assert!(!attempts.bucket_at_mut(opening).has_turns_count_for(None));

    accounting.add_result(None, None, &json!({"num_turns": 4}), &mut attempts);
    assert_eq!(accounting.turns, 4);
}

#[test]
fn unnamed_attempts_keep_separate_result_usage() {
    let mut accounting = EffectAccounting::default();
    let mut attempts = AttemptState::default();
    let start = event(EventType::EffectStarted, json!({"effect_id": "fx"}));
    for input in [7, 11] {
        attempts.start_attempt(None, &start);
        accounting.add_result(None, None, &json!({"input_tokens": input}), &mut attempts);
    }
    assert_eq!(accounting.finishing_usage.input, Some(18));
}
