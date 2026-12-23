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
        ("0.19.9", SeatRecordVersion::V9),
        ("0.20.0", SeatRecordVersion::V10),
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

fn v9_cp(record: Value) -> Value {
    json!({"effect_id": "fx", "attempt_id": "a1", "checkpoint": record})
}

fn sealed_event(
    run_id: &str,
    seq: u64,
    event_type: brokkr_core::envelope::EventType,
    payload: Value,
    previous_hash: &str,
) -> brokkr_core::envelope::EventEnvelope {
    use brokkr_core::envelope::{EventEnvelope, EVENT_SCHEMA_VERSION};
    EventEnvelope {
        run_id: run_id.into(),
        seq,
        event_id: format!("e{seq}"),
        event_schema_version: EVENT_SCHEMA_VERSION,
        event_type,
        payload,
        causation_id: (seq > 1).then(|| format!("e{}", seq - 1)),
        correlation_id: run_id.into(),
        attempt_id: (seq > 1).then(|| "a1".into()),
        recorded_at: format!("2026-12-07T00:00:0{seq}Z"),
        previous_hash: previous_hash.into(),
        event_hash: String::new(),
    }
    .sealed()
}

/// Live SQLite `chain::fence` enforces the strict intersection of
/// `runs.manifest` `engine` and the first `run/started` event's
/// `/manifest/engine` across single, fenced, and chained appends so `Store`
/// never seals a record that `export_ndjson` later refuses.
#[test]
fn sqlite_append_fence_enforces_dual_version_intersection() {
    use crate::{Rows, StoreError};
    use brokkr_core::envelope::EventType;

    let float_rec = || v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": 5.0}));
    let v9_rec = || {
        v9_cp(json!({
            "step": "seat-turn", "turn": 1,
            "cache_write_tokens": 10, "cache_write_5m_tokens": 10
        }))
    };
    let int_rec = || v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": 5}));

    let (_dir, mut store) = crate::tests::store();
    for (run_id, manifest_engine, started_engine) in [
        ("sqlite-v8-v9", "0.16.0", "0.17.0"),
        ("sqlite-v9-v8", "0.17.0", "0.16.0"),
    ] {
        store
            .create_run(run_id, "feat", "self", &json!({"engine": manifest_engine}))
            .unwrap();
        let started = json!({"feature": "feat", "manifest": {"engine": started_engine}});
        store
            .append_next(run_id, EventType::RunStarted, started, None, None)
            .unwrap();

        let err_float = store
            .append_next(
                run_id,
                EventType::EffectCheckpointed,
                float_rec(),
                None,
                None,
            )
            .unwrap_err();
        assert!(
            matches!(err_float, StoreError::SeatRecord(ref e) if e.seq == 2 && e.path == "/output_tokens" && e.contract == CONTRACT_V9)
        );

        let err_v9 = store
            .append_next(run_id, EventType::EffectCheckpointed, v9_rec(), None, None)
            .unwrap_err();
        assert!(
            matches!(err_v9, StoreError::SeatRecord(ref e) if e.seq == 2 && e.path == "/" && e.contract == CONTRACT_V8)
        );

        let (head_seq, head_hash) = store.head_hash(run_id).unwrap();
        let err_fenced = store
            .append_next_if_head(
                run_id,
                head_seq,
                &head_hash,
                EventType::EffectCheckpointed,
                float_rec(),
                None,
                None,
            )
            .unwrap_err();
        assert!(
            matches!(err_fenced, StoreError::SeatRecord(ref e) if e.seq == 2 && e.contract == CONTRACT_V9)
        );

        let rows = [int_rec(), float_rec()];
        let chain = store
            .append_chain(
                run_id,
                EventType::EffectCheckpointed,
                Rows {
                    rows: &rows,
                    payload: &Value::clone,
                },
                None,
                None,
            )
            .unwrap();
        assert_eq!(chain.appended.len(), 1);
        assert_eq!(
            chain.refused,
            Some(SeatRecordError {
                seq: 3,
                path: "/output_tokens".into(),
                contract: CONTRACT_V9,
                settled_member: None
            })
        );
        assert_eq!(store.export_ndjson(run_id).unwrap().lines().count(), 2);
    }

    // Legacy 0.16.0 + 0.16.0 continues to admit float-encoded counts and exports cleanly.
    store
        .create_run("sqlite-v8-v8", "feat", "self", &json!({"engine": "0.16.0"}))
        .unwrap();
    let s16 = json!({"feature": "feat", "manifest": {"engine": "0.16.0"}});
    store
        .append_next("sqlite-v8-v8", EventType::RunStarted, s16, None, None)
        .unwrap();
    store
        .append_next(
            "sqlite-v8-v8",
            EventType::EffectCheckpointed,
            float_rec(),
            None,
            None,
        )
        .unwrap();
    assert_eq!(
        store.export_ndjson("sqlite-v8-v8").unwrap().lines().count(),
        2
    );
}

/// A present `run/started` carrying an empty manifest (`V1`) intersects with
/// `runs.manifest` (`V9`), refusing both v2+ fields under `V1` and
/// float-encoded counts under `V9`.
#[test]
fn sqlite_append_fence_intersects_empty_started_manifest_with_runs_manifest() {
    use crate::StoreError;
    use brokkr_core::envelope::EventType;

    let (_dir, mut store) = crate::tests::store();
    let run_id = "sqlite-v9-empty-started";
    store
        .create_run(run_id, "feat", "self", &json!({"engine": "0.17.0"}))
        .unwrap();
    store
        .append_next(
            run_id,
            EventType::RunStarted,
            json!({"feature": "feat", "manifest": {}}),
            None,
            None,
        )
        .unwrap();
    let v9_rec = v9_cp(json!({
        "step": "seat-turn", "turn": 1,
        "cache_write_tokens": 10, "cache_write_5m_tokens": 10
    }));
    let err_v9 = store
        .append_next(run_id, EventType::EffectCheckpointed, v9_rec, None, None)
        .unwrap_err();
    assert!(
        matches!(err_v9, StoreError::SeatRecord(ref e) if e.seq == 2 && e.contract == SeatRecordVersion::V1.contract())
    );
    let float_rec = v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": 5.0}));
    let err_float = store
        .append_next(run_id, EventType::EffectCheckpointed, float_rec, None, None)
        .unwrap_err();
    assert!(
        matches!(err_float, StoreError::SeatRecord(ref e) if e.seq == 2 && e.path == "/output_tokens" && e.contract == CONTRACT_V9)
    );
}

/// Late `RunStarted (0.17.0)` at `seq > 1` validates earlier sealed seat records
/// under v9, and same-batch `RunStarted (0.17.0)` + float checkpoint via
/// `SqlitePorts::append_envelopes` is refused atomically.
#[test]
fn sqlite_append_fence_handles_late_run_started_and_batch_appends() {
    use crate::ports::{EventLog, SqlitePorts};
    use crate::StoreError;
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::EventType;

    let float_rec = || v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": 5.0}));
    let int_rec = || v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": 5}));
    let started_v9 = || json!({"feature": "feat", "manifest": {"engine": "0.17.0"}});
    let m16 = json!({"engine": "0.16.0"});

    let (_dir, mut store) = crate::tests::store();
    store
        .create_run("sqlite-late-bad", "feat", "self", &m16)
        .unwrap();
    store
        .append_next(
            "sqlite-late-bad",
            EventType::EffectCheckpointed,
            float_rec(),
            None,
            None,
        )
        .unwrap();
    let late_refused = store
        .append_next(
            "sqlite-late-bad",
            EventType::RunStarted,
            started_v9(),
            None,
            None,
        )
        .unwrap_err();
    assert!(
        matches!(late_refused, StoreError::SeatRecord(ref e) if e.seq == 1 && e.path == "/output_tokens" && e.contract == CONTRACT_V9)
    );

    store
        .create_run("sqlite-late-ok", "feat", "self", &m16)
        .unwrap();
    store
        .append_next(
            "sqlite-late-ok",
            EventType::EffectCheckpointed,
            int_rec(),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            "sqlite-late-ok",
            EventType::RunStarted,
            started_v9(),
            None,
            None,
        )
        .unwrap();
    assert_eq!(
        store
            .export_ndjson("sqlite-late-ok")
            .unwrap()
            .lines()
            .count(),
        2
    );

    let (_pdir, ports_store) = crate::tests::store();
    let ports = SqlitePorts::new(&ports_store);
    ports.create_run("sqlite-batch", &m16).unwrap();
    let started = sealed_event(
        "sqlite-batch",
        1,
        EventType::RunStarted,
        started_v9(),
        ZERO_HASH,
    );
    let bad_cp = sealed_event(
        "sqlite-batch",
        2,
        EventType::EffectCheckpointed,
        float_rec(),
        &started.event_hash,
    );
    let batch_err = ports
        .append_envelopes("sqlite-batch", (0, ZERO_HASH), &[started, bad_cp])
        .unwrap_err();
    assert!(
        matches!(batch_err, StoreError::SeatRecord(ref e) if e.seq == 2 && e.path == "/output_tokens" && e.contract == CONTRACT_V9)
    );
}

#[test]
fn sqlite_ports_append_envelopes_handles_late_run_started() {
    use crate::ports::{EventLog, SqlitePorts};
    use crate::StoreError;
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::EventType;

    let (_dir, backing) = crate::tests::store();
    let ports = SqlitePorts::new(&backing);
    let started_v9 = json!({"feature": "feat", "manifest": {"engine": "0.17.0"}});
    let append_one = |run: &str, seq: u64, kind: EventType, payload: Value, prev: &str| {
        let ev = sealed_event(run, seq, kind, payload, prev);
        let hash = ev.event_hash.clone();
        ports
            .append_envelopes(run, (seq - 1, prev), &[ev])
            .map(|()| hash)
    };

    ports
        .create_run("ports-late-bad", &json!({"engine": "0.16.0"}))
        .unwrap();
    let h1 = append_one(
        "ports-late-bad",
        1,
        EventType::EffectCheckpointed,
        v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": 5.0})),
        ZERO_HASH,
    )
    .unwrap();
    let refused = append_one(
        "ports-late-bad",
        2,
        EventType::RunStarted,
        started_v9.clone(),
        &h1,
    )
    .unwrap_err();
    assert!(
        matches!(refused, StoreError::SeatRecord(ref e) if e.seq == 1 && e.path == "/output_tokens" && e.contract == CONTRACT_V9)
    );

    ports
        .create_run("ports-late-ok", &json!({"engine": "0.16.0"}))
        .unwrap();
    let ok1 = append_one(
        "ports-late-ok",
        1,
        EventType::EffectCheckpointed,
        v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": 5})),
        ZERO_HASH,
    )
    .unwrap();
    let ok2 = append_one(
        "ports-late-ok",
        2,
        EventType::RunStarted,
        started_v9.clone(),
        &ok1,
    )
    .unwrap();
    append_one("ports-late-ok", 3, EventType::RunStarted, started_v9, &ok2).unwrap();
}

#[test]
fn late_start_checks_only_seat_candidates_in_both_sqlite_append_paths() {
    use crate::ports::sqlite_probes::take_seat_candidate_reads;
    use crate::ports::{EventLog, SqlitePorts};
    use crate::StoreError;
    use brokkr_core::envelope::EventType;

    let (_dir, mut store) = crate::tests::store();
    // The EventLog port leaves successful writes for its projection port.
    crate::test_support::lags(&mut store, &["ports-empty", "ports-valid"]);
    let earlier = json!({"engine": "0.16.0"});
    let started = json!({"manifest": {"engine": "0.17.0"}});
    for (run, via_ports, count) in [
        ("direct-empty", false, None),
        ("direct-valid", false, Some(json!(5))),
        ("direct-invalid", false, Some(json!(5.0))),
        ("ports-empty", true, None),
        ("ports-valid", true, Some(json!(5))),
        ("ports-invalid", true, Some(json!(5.0))),
    ] {
        store.create_run(run, "feat", "self", &earlier).unwrap();
        let phase = [(); 256];
        let phase_rows = crate::Rows {
            rows: &phase,
            payload: &|()| json!({"phase": "implement"}),
        };
        let seeded = store
            .append_chain(run, EventType::PhaseEntered, phase_rows, None, None)
            .unwrap();
        assert_eq!(seeded.appended.len(), 256);
        let invalid = count.as_ref().is_some_and(Value::is_f64);
        let expected_reads = usize::from(count.is_some());
        if let Some(count) = count {
            store
                .append_next(
                    run,
                    EventType::EffectCheckpointed,
                    v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": count})),
                    None,
                    None,
                )
                .unwrap();
        }
        let (seq, hash) = store.head_hash(run).unwrap();
        take_seat_candidate_reads();
        let appended = if via_ports {
            let start = sealed_event(run, seq + 1, EventType::RunStarted, started.clone(), &hash);
            SqlitePorts::new(&store).append_envelopes(run, (seq, &hash), &[start])
        } else {
            store
                .append_next(run, EventType::RunStarted, started.clone(), None, None)
                .map(|_| ())
        };
        assert_eq!(take_seat_candidate_reads(), expected_reads, "{run}");
        if invalid {
            assert!(matches!(appended, Err(StoreError::SeatRecord(e))
                if e.seq == seq && e.path == "/output_tokens" && e.contract == CONTRACT_V9));
            assert_eq!(store.head_hash(run).unwrap(), (seq, hash));
        } else {
            appended.unwrap();
            assert_eq!(store.head_hash(run).unwrap().0, seq + 1);
        }
    }
}

/// When a run has no `run/started` event yet, `chain::fence` judges incoming
/// records against the intersection of `runs.manifest` and `V1` — matching
/// `ports::validate_seat_records` and never looser than `export_ndjson`
/// (`version_of_events`, which uses `V1` alone) — so a post-v1 record cannot
/// be sealed at append only to poison export.
#[test]
fn sqlite_append_fence_absent_run_started_matches_export_and_ports() {
    use crate::ports::{EventLog, SqlitePorts};
    use crate::StoreError;
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::EventType;

    let m17 = json!({"engine": "0.17.0"});
    let refused = [
        (
            v9_cp(json!({
                "step": "seat-turn", "turn": 1,
                "cache_write_tokens": 10, "cache_write_5m_tokens": 10
            })),
            SeatRecordVersion::V1.contract(),
            "/",
        ),
        (
            v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": 5.0})),
            CONTRACT_V9,
            "/output_tokens",
        ),
    ];

    let (_dir, mut store) = crate::tests::store();
    store.create_run("adv-s1", "feat", "self", &m17).unwrap();
    let (_pdir, ports_store) = crate::tests::store();
    let ports = SqlitePorts::new(&ports_store);
    ports.create_run("adv-s1-ports", &m17).unwrap();

    for (rec, contract, path) in refused {
        let store_err = store
            .append_next(
                "adv-s1",
                EventType::EffectCheckpointed,
                rec.clone(),
                None,
                None,
            )
            .unwrap_err();
        let ev = sealed_event(
            "adv-s1-ports",
            1,
            EventType::EffectCheckpointed,
            rec,
            ZERO_HASH,
        );
        let ports_err = ports
            .append_envelopes("adv-s1-ports", (0, ZERO_HASH), &[ev])
            .unwrap_err();
        for err in [store_err, ports_err] {
            assert!(
                matches!(err, StoreError::SeatRecord(ref e) if e.seq == 1 && e.contract == contract && e.path == path),
                "{err:?}"
            );
        }
    }

    let ok_v1 = v9_cp(json!({"step": "seat-turn", "turn": 1, "output_tokens": 5}));
    assert_eq!(
        store
            .append_next("adv-s1", EventType::EffectCheckpointed, ok_v1, None, None)
            .unwrap()
            .seq,
        1
    );
    assert_eq!(store.export_ndjson("adv-s1").unwrap().lines().count(), 1);
}

/// `CHECKPOINTS_OF_ATTEMPT` normalizes missing, `null`, and non-string
/// `payload.attempt_id` to `""` exactly like `serde_json::Value::as_str().unwrap_or_default()`
/// in `marked_members` and `export_ndjson`, refusing float-encoded settled
/// results under v9 regardless of how empty/non-string `attempt_id` is encoded.
fn with_optional_attempt(mut base: Value, attempt: &Option<Value>) -> Value {
    if let Some(val) = attempt {
        base["attempt_id"] = val.clone();
    }
    base
}

fn seed_settled_v9_run(store: &mut crate::Store, run_id: &str, marker_attempt: &Option<Value>) {
    use brokkr_core::envelope::EventType;

    let marker = json!({
        "effect_id": "fx",
        "checkpoint": {
            "step": "panel-member-finished",
            "member": "a",
            "outcome": "succeeded",
            "model": "m",
            "authored": "engine"
        }
    });
    store
        .create_run(run_id, "feat", "self", &json!({"engine": "0.16.0"}))
        .unwrap();
    store
        .append_next(
            run_id,
            EventType::RunStarted,
            json!({"feature": "feat", "manifest": {"engine": "0.17.0"}}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            run_id,
            EventType::EffectCheckpointed,
            with_optional_attempt(marker, marker_attempt),
            None,
            None,
        )
        .unwrap();
}

fn assert_settled_v9_refusal(label: &str, site: &str, err: crate::StoreError) {
    assert!(
        matches!(
            err,
            crate::StoreError::SeatRecord(ref e)
                if e.seq == 3
                    && e.path == "/settled_members/a/output_tokens"
                    && e.contract == CONTRACT_V9
                    && e.settled_member.as_deref().map(String::as_str) == Some("a")
        ),
        "{label} ({site}): {err:?}"
    );
}

#[test]
fn sqlite_append_fence_settled_members_matches_empty_and_non_string_attempt_id() {
    use brokkr_core::envelope::EventType;

    let cases: [(&str, Option<Value>, Option<Value>); 5] = [
        ("absent-both", None, None),
        ("null-both", Some(Value::Null), Some(Value::Null)),
        ("int-both", Some(json!(123)), Some(json!(123))),
        ("empty-both", Some(json!("")), Some(json!(""))),
        ("absent-vs-empty", None, Some(json!(""))),
    ];
    let failed_body = |tokens: Value| {
        json!({
            "effect_id": "fx",
            "error": "b failed",
            "tree": {},
            "settled_members": {
                "a": {"result": "complete", "output_tokens": tokens}
            }
        })
    };

    for (label, marker_attempt, failed_attempt) in cases {
        let (_dir, mut store) = crate::tests::store();
        let run_id = format!("settled-{label}");
        seed_settled_v9_run(&mut store, &run_id, &marker_attempt);
        let float_payload = with_optional_attempt(failed_body(json!(5.0)), &failed_attempt);
        let bad_err = store
            .append_next(
                &run_id,
                EventType::EffectFailed,
                float_payload.clone(),
                None,
                None,
            )
            .unwrap_err();
        assert_settled_v9_refusal(label, "append", bad_err);

        // Plant the same float record unfenced into a twin run and confirm
        // `export_ndjson` refuses it identically under v9.
        let (_export_dir, mut export_store) = crate::tests::store();
        let export_run_id = format!("settled-export-{label}");
        seed_settled_v9_run(&mut export_store, &export_run_id, &marker_attempt);
        crate::tests::plant_unfenced(
            &mut export_store,
            &export_run_id,
            EventType::EffectFailed,
            float_payload,
        );
        let export_err = export_store.export_ndjson(&export_run_id).unwrap_err();
        assert_settled_v9_refusal(label, "export", export_err);

        // Integer count lands and exports cleanly, confirming append and export agree.
        store
            .append_next(
                &run_id,
                EventType::EffectFailed,
                with_optional_attempt(failed_body(json!(5)), &failed_attempt),
                None,
                None,
            )
            .unwrap();
        assert_eq!(
            store.export_ndjson(&run_id).unwrap().lines().count(),
            3,
            "{label}"
        );
    }
}
