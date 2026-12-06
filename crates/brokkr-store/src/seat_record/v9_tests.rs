//! Seat-record v9: additive cache-write tier breakdown (`cache_write_5m_tokens`,
//! `cache_write_1h_tokens`) and bounded per-model `model_usage` on checkpoints
//! and results.

use super::*;
use serde_json::{json, Map, Value};

fn judged(record: &Value, version: SeatRecordVersion) -> Result<(), SeatRecordError> {
    validate_seat_record(record, 7, version)
}

fn valid_v9_checkpoint() -> Value {
    json!({
        "step": "claude-code-session-finished",
        "model": "claude-opus-5-5",
        "effort": "high",
        "num_turns": 16,
        "input_tokens": 3_059_203,
        "output_tokens": 23_330,
        "cache_read_tokens": 3_059_171,
        "cache_write_tokens": 71_742,
        "cache_write_5m_tokens": 1_742,
        "cache_write_1h_tokens": 70_000,
        "reasoning_output_tokens": 5_000,
        "total_cost_usd": 1.6525,
        "model_usage": {
            "claude-opus-5-5": {
                "input_tokens": 3_059_203,
                "output_tokens": 23_330,
                "cache_read_tokens": 3_059_171,
                "cache_write_tokens": 71_742,
                "reasoning_output_tokens": 5_000,
                "cost_usd": 1.5525
            },
            "claude-haiku-4-5": {
                "input_tokens": 50_000,
                "output_tokens": 1_200,
                "cache_read_tokens": 40_000,
                "cost_usd": 0.10
            }
        }
    })
}

fn valid_v9_result() -> Value {
    json!({
        "result": "complete",
        "inputs": {},
        "notes": "done",
        "model": "claude-opus-5-5",
        "effort": "high",
        "num_turns": 16,
        "input_tokens": 3_059_203,
        "output_tokens": 23_330,
        "cache_read_tokens": 3_059_171,
        "cache_write_tokens": 71_742,
        "cache_write_1h_tokens": 71_742,
        "total_cost_usd": 1.6525,
        "model_usage": {
            "claude-opus-5-5": {
                "input_tokens": 3_059_203,
                "output_tokens": 23_330,
                "cache_read_tokens": 3_059_171,
                "cache_write_tokens": 71_742,
                "cost_usd": 1.6525
            }
        }
    })
}

#[test]
fn v9_accepts_cache_write_tiers_and_model_usage_while_v8_refuses_them() {
    let checkpoint = valid_v9_checkpoint();
    let result = valid_v9_result();
    assert_eq!(judged(&checkpoint, SeatRecordVersion::V9), Ok(()));
    assert_eq!(judged(&result, SeatRecordVersion::V9), Ok(()));

    let refused_v8 = Err(SeatRecordError {
        seq: 7,
        path: "/".into(),
        contract: CONTRACT_V8,
        settled_member: None,
    });
    for record in [
        checkpoint,
        result,
        json!({"step": "seat-turn", "turn": 1, "cache_write_tokens": 10, "cache_write_5m_tokens": 10}),
        json!({"step": "seat-turn", "turn": 1, "cache_write_tokens": 10, "cache_write_1h_tokens": 10}),
        json!({"step": "claude-code-session-finished", "model_usage": {"claude-opus-5-5": {"cost_usd": 0.5}}}),
    ] {
        assert_eq!(judged(&record, SeatRecordVersion::V9), Ok(()), "{record}");
        assert_eq!(
            judged(&record, SeatRecordVersion::V8),
            refused_v8,
            "{record}"
        );
    }
}

#[test]
fn v9_refuses_cache_write_tiers_without_total_or_exceeding_total() {
    let orphan_5m = json!({"step": "seat-turn", "turn": 1, "cache_write_5m_tokens": 10});
    assert_eq!(
        judged(&orphan_5m, SeatRecordVersion::V9),
        Err(SeatRecordError {
            seq: 7,
            path: "/cache_write_5m_tokens".into(),
            contract: CONTRACT_V9,
            settled_member: None,
        })
    );

    let orphan_1h = json!({"result": "complete", "cache_write_1h_tokens": 10});
    assert_eq!(
        judged(&orphan_1h, SeatRecordVersion::V9),
        Err(SeatRecordError {
            seq: 7,
            path: "/cache_write_1h_tokens".into(),
            contract: CONTRACT_V9,
            settled_member: None,
        })
    );

    let exceeds = json!({
        "step": "claude-code-session-finished",
        "cache_write_tokens": 100,
        "cache_write_5m_tokens": 60,
        "cache_write_1h_tokens": 41
    });
    assert_eq!(
        judged(&exceeds, SeatRecordVersion::V9),
        Err(SeatRecordError {
            seq: 7,
            path: "/cache_write_tokens".into(),
            contract: CONTRACT_V9,
            settled_member: None,
        })
    );

    let overflow = json!({
        "step": "claude-code-session-finished",
        "cache_write_tokens": u64::MAX,
        "cache_write_5m_tokens": u64::MAX,
        "cache_write_1h_tokens": 1
    });
    assert_eq!(
        judged(&overflow, SeatRecordVersion::V9),
        Err(SeatRecordError {
            seq: 7,
            path: "/cache_write_tokens".into(),
            contract: CONTRACT_V9,
            settled_member: None,
        })
    );

    // Zero is forbidden by positive_count (absent when zero).
    let zero_tier = json!({
        "step": "seat-turn",
        "turn": 1,
        "cache_write_tokens": 10,
        "cache_write_1h_tokens": 0
    });
    assert_eq!(
        judged(&zero_tier, SeatRecordVersion::V9),
        Err(SeatRecordError {
            seq: 7,
            path: "/".into(),
            contract: CONTRACT_V9,
            settled_member: None,
        })
    );
}

#[test]
fn v9_refuses_invalid_model_usage_shapes_bounds_and_subsets() {
    let schema_refused = Err(SeatRecordError {
        seq: 7,
        path: "/".into(),
        contract: CONTRACT_V9,
        settled_member: None,
    });

    // Empty model_usage object.
    assert_eq!(
        judged(
            &json!({"step": "claude-code-session-finished", "model_usage": {}}),
            SeatRecordVersion::V9
        ),
        schema_refused
    );

    // Empty entry object.
    assert_eq!(
        judged(
            &json!({"step": "claude-code-session-finished", "model_usage": {"claude-opus-5-5": {}}}),
            SeatRecordVersion::V9
        ),
        schema_refused
    );

    // Invalid model name (spaces, leading dash, >80 chars).
    for bad_name in ["not a valid model", "-leading-dash", &"m".repeat(81)] {
        let mut map = Map::new();
        map.insert(bad_name.to_string(), json!({"input_tokens": 10}));
        let record = json!({"step": "claude-code-session-finished", "model_usage": map});
        assert_eq!(
            judged(&record, SeatRecordVersion::V9),
            schema_refused,
            "bad model name {bad_name:?} must be refused"
        );
    }

    // Unknown property inside entry and negative cost_usd.
    for bad_entry in [
        json!({"input_tokens": 10, "extra": 1}),
        json!({"cost_usd": -0.01}),
        json!({"input_tokens": 0}),
    ] {
        let record = json!({
            "step": "claude-code-session-finished",
            "model_usage": {"claude-opus-5-5": bad_entry}
        });
        assert_eq!(
            judged(&record, SeatRecordVersion::V9),
            schema_refused,
            "{record}"
        );
    }

    // 16 entries accepted; 17 entries refused (maxProperties: 16).
    let mut sixteen = Map::new();
    for i in 0..16 {
        sixteen.insert(format!("model-{i}"), json!({"input_tokens": 1}));
    }
    assert_eq!(
        judged(
            &json!({"step": "claude-code-session-finished", "model_usage": sixteen}),
            SeatRecordVersion::V9
        ),
        Ok(())
    );
    let mut seventeen = Map::new();
    for i in 0..17 {
        seventeen.insert(format!("model-{i}"), json!({"input_tokens": 1}));
    }
    assert_eq!(
        judged(
            &json!({"step": "claude-code-session-finished", "model_usage": seventeen}),
            SeatRecordVersion::V9
        ),
        schema_refused
    );

    // Subset rule inside model_usage entry: cache_read > input, reasoning > output.
    let bad_read = json!({
        "step": "claude-code-session-finished",
        "model_usage": {
            "claude-opus-5-5": {"input_tokens": 10, "cache_read_tokens": 11}
        }
    });
    assert_eq!(
        judged(&bad_read, SeatRecordVersion::V9),
        Err(SeatRecordError {
            seq: 7,
            path: "/model_usage/cache_read_tokens".into(),
            contract: CONTRACT_V9,
            settled_member: None,
        })
    );

    let bad_reason = json!({
        "result": "complete",
        "model_usage": {
            "claude-opus-5-5": {"output_tokens": 5, "reasoning_output_tokens": 6}
        }
    });
    assert_eq!(
        judged(&bad_reason, SeatRecordVersion::V9),
        Err(SeatRecordError {
            seq: 7,
            path: "/model_usage/reasoning_output_tokens".into(),
            contract: CONTRACT_V9,
            settled_member: None,
        })
    );
}

#[test]
fn v9_admits_integer_v8_records_and_dispatches_at_0_17() {
    for (engine, want) in [
        ("0.13.9", SeatRecordVersion::V6),
        ("0.14.0", SeatRecordVersion::V8),
        ("0.16.0", SeatRecordVersion::V8),
        ("0.16.9", SeatRecordVersion::V8),
        ("0.17.0-rc.1", SeatRecordVersion::V9),
        ("0.17.0", SeatRecordVersion::V9),
        ("1.0.0", SeatRecordVersion::V9),
    ] {
        assert_eq!(SeatRecordVersion::of_engine(engine), want, "{engine}");
    }

    // Integer-encoded v1..v8 records without any v9 fields remain valid under v9.
    for legacy in [
        json!({"step": "seat-turn", "turn": 1, "inner_checkpoints": 1, "model": "claude-opus-5-5", "input_tokens": 100, "cache_read_tokens": 80, "cache_write_tokens": 20}),
        json!({"step": "transcript", "model": "not reported", "transcript": {"kind": "fixture-trail", "locator": "t-1", "home": "/h"}}),
        json!({"result": "complete", "inputs": {}, "notes": "ok", "model": "claude-opus-5-5", "effort": "high", "output_tokens": 50, "reasoning_output_tokens": 20}),
    ] {
        assert_eq!(judged(&legacy, SeatRecordVersion::V8), Ok(()), "{legacy}");
        assert_eq!(judged(&legacy, SeatRecordVersion::V9), Ok(()), "{legacy}");
    }
}

#[test]
fn v9_refuses_float_encoded_integers_on_v9_fields() {
    let cases = [
        (
            r#"{"step": "seat-turn", "turn": 1, "cache_write_5m_tokens": 1.0}"#,
            "/cache_write_5m_tokens",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "cache_write_tokens": 5, "cache_write_5m_tokens": 6.0}"#,
            "/cache_write_5m_tokens",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "cache_write_tokens": 5, "cache_write_1h_tokens": 6.0}"#,
            "/cache_write_1h_tokens",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "cache_write_tokens": 5.0, "cache_write_5m_tokens": 1}"#,
            "/cache_write_tokens",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "cache_write_tokens": 5, "cache_write_5m_tokens": 1, "input_tokens": 5, "cache_read_tokens": 10.0}"#,
            "/cache_read_tokens",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "cache_write_tokens": 5, "cache_write_1h_tokens": 1, "output_tokens": 5, "reasoning_output_tokens": 6.0}"#,
            "/reasoning_output_tokens",
        ),
        (
            r#"{"step": "claude-code-session-finished", "model_usage": {"claude-opus-5-5": {"input_tokens": 5, "cache_read_tokens": 10.0}}}"#,
            "/model_usage/cache_read_tokens",
        ),
        (
            r#"{"step": "claude-code-session-finished", "model_usage": {"claude-opus-5-5": {"cache_write_tokens": 1.0}}}"#,
            "/model_usage/cache_write_tokens",
        ),
    ];
    for (raw, expected_path) in cases {
        let record: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(
            judged(&record, SeatRecordVersion::V9),
            Err(SeatRecordError {
                seq: 7,
                path: expected_path.into(),
                contract: CONTRACT_V9,
                settled_member: None,
            }),
            "v9 must refuse float-encoded count in {raw}"
        );
    }
}

#[test]
fn v9_refuses_float_encoded_v8_shared_and_inner_checkpoint_counts_while_v8_stays_non_strict() {
    // Under v9, strict `u64` integer decoding applies to ALL integer count
    // fields even when no v9-only accounting fields are present, while v8
    // legacy validation remains untouched.
    let v8_shared_floats = [
        (
            r#"{"step": "seat-turn", "turn": 1, "input_tokens": 5, "cache_read_tokens": 10.0}"#,
            "/cache_read_tokens",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "cache_read_tokens": 1.0}"#,
            "/cache_read_tokens",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "output_tokens": 5, "reasoning_output_tokens": 6.0}"#,
            "/reasoning_output_tokens",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "input_tokens": 1.0}"#,
            "/input_tokens",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "cache_write_tokens": 5.0}"#,
            "/cache_write_tokens",
        ),
        (
            r#"{"result": "complete", "output_tokens": 5.0, "reasoning_output_tokens": 6.0}"#,
            "/reasoning_output_tokens",
        ),
        (
            r#"{"result": "complete", "output_tokens": 5.0}"#,
            "/output_tokens",
        ),
        (r#"{"step": "seat-turn", "turn": 1.0}"#, "/turn"),
        (
            r#"{"step": "claude-code-session-finished", "num_turns": 2.0}"#,
            "/num_turns",
        ),
        (
            r#"{"step": "seat-turn", "turn": 1, "inner_checkpoints": 1.0}"#,
            "/inner_checkpoints",
        ),
    ];
    for (raw, expected_path) in v8_shared_floats {
        let legacy_float: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(
            judged(&legacy_float, SeatRecordVersion::V8),
            Ok(()),
            "v8 must remain unchanged for {raw}"
        );
        assert_eq!(
            judged(&legacy_float, SeatRecordVersion::V9),
            Err(SeatRecordError {
                seq: 7,
                path: expected_path.into(),
                contract: CONTRACT_V9,
                settled_member: None,
            }),
            "v9 must refuse float-encoded v8-shared count in {raw}"
        );
    }
}

#[test]
fn v9_engine_0_17_0_refuses_script_float_count_while_0_16_admits_it() {
    // Models a tagged 0.17.0 custom `exec`-script result carrying a JSON
    // float-encoded count (`output_tokens: 5.0`) with no v9-only fields.
    // Per the 2026-12-06 operator ruling on Decision 0035's 2026-12-05
    // addendum, pre-0.17 stays on non-strict v8 while 0.17.0 dispatches to v9
    // and refuses the float-encoded count; integer `output_tokens: 5` passes.
    let script_float: Value =
        serde_json::from_str(r#"{"result": "complete", "output_tokens": 5.0}"#).unwrap();
    let script_int: Value =
        serde_json::from_str(r#"{"result": "complete", "output_tokens": 5}"#).unwrap();

    let v8 = SeatRecordVersion::of_engine("0.16.1");
    let v9 = SeatRecordVersion::of_engine("0.17.0");
    assert_eq!(v8, SeatRecordVersion::V8);
    assert_eq!(v9, SeatRecordVersion::V9);

    assert_eq!(judged(&script_float, v8), Ok(()));
    assert_eq!(
        judged(&script_float, v9),
        Err(SeatRecordError {
            seq: 7,
            path: "/output_tokens".into(),
            contract: CONTRACT_V9,
            settled_member: None,
        })
    );
    assert_eq!(judged(&script_int, v9), Ok(()));
}

#[test]
fn v9_multi_attempt_model_usage_fallback_agrees_between_seat_summary_and_seat_costs() {
    use brokkr_core::EventType;
    let (_dir, mut store) = crate::tests::store();
    store
        .create_run("r", "feature", "self", &json!({"engine": "0.17.0"}))
        .unwrap();
    let mut emit = |kind, payload| {
        store.append_next("r", kind, payload, None, None).unwrap();
    };
    emit(
        EventType::RunStarted,
        json!({"feature": "feature", "manifest": {"engine": "0.17.0"}}),
    );
    emit(EventType::PhaseEntered, json!({"phase": "work"}));
    emit(
        EventType::EffectRequested,
        json!({"effect_id": "fx", "seat": "implement", "phase": "work"}),
    );
    emit(
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "att-a"}),
    );
    emit(
        EventType::EffectCheckpointed,
        json!({
            "effect_id": "fx",
            "attempt_id": "att-a",
            "checkpoint": {
                "step": "claude-code-session-finished",
                "model": "claude-opus-5-5",
                "num_turns": 2,
                "total_cost_usd": 0.10,
                "cache_write_tokens": 40,
                "cache_write_5m_tokens": 40,
                "model_usage": {"claude-opus-5-5": {"output_tokens": 10, "cost_usd": 0.10}}
            }
        }),
    );
    emit(
        EventType::EffectFailed,
        json!({"effect_id": "fx", "attempt_id": "att-a"}),
    );
    emit(
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "att-b"}),
    );
    emit(
        EventType::EffectSucceeded,
        json!({
            "effect_id": "fx",
            "attempt_id": "att-b",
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
    );
    let crate::SeatRows::Current(rows) = store.seat_rows("r").unwrap() else {
        panic!("expected current seat_summary rows");
    };
    let events = store.load("r").unwrap();
    let expected = brokkr_core::seat::seat_costs(&events);
    assert_eq!(brokkr_core::seat::row::costs(&rows), expected);
    let json_costs = serde_json::to_value(&expected.0).unwrap();
    assert_eq!(json_costs["implement"]["turns"], 3);
    assert_eq!(json_costs["implement"]["cache_write_5m_tokens"], 40);
    assert_eq!(json_costs["implement"]["cache_write_1h_tokens"], 20);
    assert_eq!(
        json_costs["implement"]["model_usage"]["claude-opus-5-5"]["output_tokens"],
        15
    );
}
