use serde_json::{json, Value};

use super::*;
use crate::seat::row::tests::journals::{self, journal};
use crate::seat::row::Datum;
use crate::seat::seat_costs;
use crate::summary::Account;

/// Every hand-built and committed journal's rows, and the rows read back
/// from their data, cost as `seat_costs` gives the journal, a cost by its
/// bits: the seats compared.
#[test]
fn every_journal_s_rows_cost_as_its_journal() {
    let committed = crate::committed_journals::committed_journals();
    let committed = committed.into_iter().map(|(_, events)| events);
    let hand_built = journals::journals().into_iter().map(|(_, events)| events);
    let mut compared = 0;
    for events in hand_built.chain(committed) {
        let rows = Account::whole("run", &events).seats().to_vec();
        let data = rows.iter().map(SeatRow::data);
        let read: Vec<SeatRow> = data.map(|data| SeatRow::of_data(data).unwrap()).collect();
        let (seats, total) = seat_costs(&events);
        for kept in [costs(&rows), costs(&read)] {
            assert_eq!(kept.0, seats);
            assert_eq!(kept.1.to_bits(), total.to_bits());
        }
        compared += seats.len();
    }
    assert_eq!(compared, 76);
}

/// Each row's start count, as its `costs_attempts` column keeps it.
fn attempts(rows: &[SeatRow]) -> Vec<Datum> {
    let at = SeatRow::COLUMNS
        .iter()
        .position(|(name, _)| *name == "costs_attempts");
    rows.iter()
        .map(|row| row.data()[at.unwrap()].clone())
        .collect()
}

/// An effect asked with no seat is not seated, and its start is not
/// counted; asked by a seat it is, and asked again naming none its
/// accounting so far is taken onto the new request's own row, and asked
/// by another seat it is that seat's, all of it. Only a request's own row
/// keeps it, and an earlier one keeps what it had.
#[test]
fn an_effect_asked_again_is_counted_whole_under_the_last_seat_named() {
    let asked = |seat: Value| {
        let payload = json!({"effect_id": "e", "seat": seat});
        (EventType::EffectRequested, payload)
    };
    let started = (
        EventType::EffectStarted,
        json!({"effect_id": "e", "attempt_id": "a"}),
    );
    let priced = journals::checkpoint("e", "a", json!({"num_turns": 2, "total_cost_usd": 0.5}));
    let events = journal(vec![
        asked(Value::Null),
        started.clone(),
        asked(json!("first")),
        started.clone(),
        priced.clone(),
        asked(Value::Null),
        started,
        asked(json!("last")),
        priced,
    ]);
    let rows = Account::whole("run", &events).seats().to_vec();
    let (seats, total) = costs(&rows);
    assert_eq!(
        serde_json::to_value(&seats).unwrap(),
        json!({"last": {"attempts": 2, "turns": 4, "cost_usd": 1.0, "model": "not reported",
                        "boundary": "not recorded", "effort": "not reported",
                        "input_tokens": "not reported", "output_tokens": "not reported"}})
    );
    assert_eq!(total, 1.0);
    assert_eq!((seats, total), seat_costs(&events));
    let (none, one, two) = (Datum::Null, Datum::Integer(1), Datum::Integer(2));
    let counted = [&none, &none, &one, &none, &two, &none, &two, &none].map(Datum::clone);
    assert_eq!(attempts(&rows), counted);
}

/// The seat-record contract bounds a turn count below and never above, so
/// an effect's checkpoints may report turns past `u64::MAX`: the writer
/// folds them to the saturated count, its row keeps it, and the rows and
/// the journal read it alike, never a panic or a wrapped count.
#[test]
fn turns_past_the_largest_count_saturate_where_the_writer_folds_them() {
    let asked = (
        EventType::EffectRequested,
        json!({"effect_id": "e", "seat": "implement"}),
    );
    let started = (
        EventType::EffectStarted,
        json!({"effect_id": "e", "attempt_id": "a"}),
    );
    let turns = |turns: u64| journals::checkpoint("e", "a", json!({"num_turns": turns}));
    let events = journal(vec![asked, started, turns(u64::MAX), turns(1)]);
    let rows = Account::whole("run", &events).seats().to_vec();
    let read = SeatRow::of_data(rows[0].data()).unwrap();
    let (seats, total) = costs(&[read]);
    assert_eq!(
        serde_json::to_value(&seats).unwrap(),
        json!({"implement": {"attempts": 1, "turns": u64::MAX,
                             "cost_usd": "not reported", "input_tokens": "not reported",
                             "output_tokens": "not reported", "model": "not reported",
                             "boundary": "not recorded", "effort": "not reported"}})
    );
    assert_eq!((seats, total), seat_costs(&events));
}

/// A result pricing at -0.0 an effect its records priced nothing moves
/// the request's own row, whose cost was 0.0, so the writer writes it
/// again: a cost is the same by its bits alone.
#[test]
fn a_result_priced_at_negative_zero_moves_its_own_row() {
    let asked = (
        EventType::EffectRequested,
        json!({"effect_id": "z", "seat": "verify"}),
    );
    let started = (
        EventType::EffectStarted,
        json!({"effect_id": "z", "attempt_id": "a"}),
    );
    let result = json!({"effect_id": "z", "attempt_id": "a", "result": {"total_cost_usd": -0.0}});
    let events = journal(vec![asked, started, (EventType::EffectSucceeded, result)]);
    let before = Account::whole("run", &events[..2]);
    let after = Account::whole("run", &events);
    assert_ne!(before.seats()[0], after.seats()[0]);
    let data = |account: &Account| account.seats()[0].data();
    let cost = SeatRow::COLUMNS
        .iter()
        .position(|(name, _)| *name == "costs_cost");
    let cost = cost.unwrap();
    let bits = |cost: f64| Datum::Integer(cost.to_bits() as i64);
    assert_eq!(
        [data(&before)[cost].clone(), data(&after)[cost].clone()],
        [bits(0.0), bits(-0.0)]
    );
}

/// Assert that `events`'s `SeatRow` projection (both live and round-tripped
/// through `SeatRow::data` / `SeatRow::of_data`) matches `seat_costs` identically
/// and return the serialized seat map for field assertions.
fn assert_projected_costs(events: &[EventEnvelope]) -> Value {
    let rows = Account::whole("run", events).seats().to_vec();
    let read: Vec<SeatRow> = rows
        .iter()
        .map(|row| SeatRow::of_data(row.data()).unwrap())
        .collect();
    let expected = seat_costs(events);
    assert_eq!(costs(&rows), expected);
    assert_eq!(costs(&read), expected);
    serde_json::to_value(&expected.0).unwrap()
}

/// Across two attempts of one effect, a finishing checkpoint with `model_usage`
/// on Attempt A must not suppress Attempt B's fallback `result.model_usage`,
/// and the persisted `SeatRow` projection must match `seat_costs` identically.
#[test]
fn multi_attempt_model_usage_fallback_matches_between_seat_costs_and_seat_rows() {
    let events = journal(vec![
        (
            EventType::EffectRequested,
            json!({"effect_id": "e", "seat": "implement"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e", "attempt_id": "a1"}),
        ),
        journals::checkpoint(
            "e",
            "a1",
            json!({
                "step": "claude-code-session-finished",
                "model": "claude-opus-5-5",
                "num_turns": 2,
                "total_cost_usd": 0.10,
                "cache_write_tokens": 40,
                "cache_write_5m_tokens": 40,
                "model_usage": {"claude-opus-5-5": {"output_tokens": 10, "cost_usd": 0.10}}
            }),
        ),
        (
            EventType::EffectFailed,
            json!({"effect_id": "e", "attempt_id": "a1"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e", "attempt_id": "a2"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({
                "effect_id": "e",
                "attempt_id": "a2",
                "result": {
                    "result": "complete",
                    "model": "claude-opus-5-5",
                    "num_turns": 1,
                    "total_cost_usd": 0.05,
                    "cache_write_tokens": 20,
                    "cache_write_1h_tokens": 20,
                    "model_usage": {"claude-opus-5-5": {"output_tokens": 5, "cost_usd": 0.05}}
                }
            }),
        ),
    ]);
    let projected = assert_projected_costs(&events);
    assert_eq!(
        projected["implement"]["model_usage"]["claude-opus-5-5"]["output_tokens"],
        15
    );
}

/// Panel members sharing one effect and attempt keep both members' `model_usage`
/// and finishing tokens in `seat_costs` and in persisted `SeatRow` projections.
#[test]
fn panel_member_model_usage_matches_between_seat_costs_and_seat_rows() {
    let events = journal(vec![
        (
            EventType::EffectRequested,
            json!({"effect_id": "p", "seat": "review"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "p", "attempt_id": "p1"}),
        ),
        journals::checkpoint(
            "p",
            "p1",
            json!({
                "step": "claude-code-session-finished",
                "member": "adversarial",
                "output_tokens": 10,
                "model_usage": {"claude-opus-5-5": {"output_tokens": 10, "cost_usd": 0.10}}
            }),
        ),
        journals::checkpoint(
            "p",
            "p1",
            json!({
                "step": "claude-code-session-finished",
                "member": "correctness",
                "output_tokens": 20,
                "model_usage": {"claude-sonnet-5": {"output_tokens": 20, "cost_usd": 0.05}}
            }),
        ),
    ]);
    let projected = assert_projected_costs(&events);
    assert_eq!(
        projected["review"]["model_usage"]["claude-opus-5-5"]["output_tokens"],
        10
    );
    assert_eq!(
        projected["review"]["model_usage"]["claude-sonnet-5"]["output_tokens"],
        20
    );
}

/// Attempt A emitting turns and Attempt B succeeding via result fallback only
/// sums both attempts identically in `seat_costs` and persisted `SeatRow`s.
#[test]
fn turns_attempt_plus_result_fallback_attempt_matches_between_seat_costs_and_seat_rows() {
    let events = journal(vec![
        (
            EventType::EffectRequested,
            json!({"effect_id": "m", "seat": "implement"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "m", "attempt_id": "m1"}),
        ),
        journals::checkpoint(
            "m",
            "m1",
            json!({
                "step": "seat-turn",
                "turn": 1,
                "input_tokens": 100,
                "output_tokens": 10,
                "cache_write_tokens": 40,
                "cache_write_5m_tokens": 40
            }),
        ),
        (
            EventType::EffectFailed,
            json!({"effect_id": "m", "attempt_id": "m1"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "m", "attempt_id": "m2"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({
                "effect_id": "m",
                "attempt_id": "m2",
                "result": {
                    "result": "complete",
                    "input_tokens": 50,
                    "output_tokens": 5,
                    "cache_write_tokens": 20,
                    "cache_write_1h_tokens": 20
                }
            }),
        ),
    ]);
    let projected = assert_projected_costs(&events);
    assert_eq!(projected["implement"]["input_tokens"], 150);
    assert_eq!(projected["implement"]["output_tokens"], 15);
    assert_eq!(projected["implement"]["cache_write_5m_tokens"], 40);
    assert_eq!(projected["implement"]["cache_write_1h_tokens"], 20);
}
