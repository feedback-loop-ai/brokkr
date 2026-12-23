//! Synthetic Muse step rows for call-audit tests: each committed call carries
//! its own model step and response id.

use serde_json::{json, Value};
use uuid::Uuid;

use super::{durable_run_env, PIN};

fn durable_step_env(
    session: Uuid,
    envelope_id: Uuid,
    source_id: Uuid,
    sequence: u64,
    event: Value,
) -> String {
    json!({
        "causation_id": null,
        "durability": "durable",
        "id": envelope_id.to_string(),
        "payload": {
            "kind": "run",
            "run_id": session.to_string(),
            "source_run_record_id": source_id.to_string(),
            "source_run_record_sequence": sequence,
            "event": event,
        },
        "payload_schema_version": 1,
        "payload_type": "runtime.session",
        "record_type": "event",
        "recorded_at": 1_700_000_000_000_000_i64,
        "schema_version": 1,
        "sequence": 1,
        "stream": {"id": session.to_string(), "kind": "session"}
    })
    .to_string()
}

pub(super) fn synth_committed(id: Uuid, call_id: &str, name: &str, args: Value) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_STEP: AtomicU64 = AtomicU64::new(1);
    let encoded = match args {
        Value::String(raw) => Value::String(raw),
        other => Value::String(other.to_string()),
    };
    let n = NEXT_STEP.fetch_add(1, Ordering::Relaxed);
    let response_id = format!("resp_synth_step_{n}");
    let open = durable_step_env(
        id,
        Uuid::from_u128(0x1000_0000_0000_0000_0000_0000_0000_0000 + u128::from(n) * 2),
        Uuid::from_u128(0x2000_0000_0000_0000_0000_0000_0000_0000 + u128::from(n) * 2),
        n * 2,
        json!({"kind": "model_response_created", "response_id": response_id}),
    );
    let close = durable_step_env(
        id,
        Uuid::from_u128(0x1000_0000_0000_0000_0000_0000_0000_0000 + u128::from(n) * 2 + 1),
        Uuid::from_u128(0x2000_0000_0000_0000_0000_0000_0000_0000 + u128::from(n) * 2 + 1),
        n * 2 + 1,
        json!({
            "duration_ms": 1,
            "estimated_prompt_tokens": 1,
            "kind": "model_completed",
            "model": PIN,
            "usage": {
                "cache_read_tokens": 0,
                "cache_write_tokens": 0,
                "cached_tokens": 0,
                "input_tokens": 1,
                "output_tokens": 1,
                "reasoning_tokens": 0
            }
        }),
    );
    let committed = durable_run_env(
        id,
        json!({"kind": "assistant_tool_calls_committed", "message_id": "m1", "response_id": response_id, "tool_calls": [{"id": "t1", "call_id": call_id, "name": name, "args": encoded}]}),
    );
    format!("{open}\n{close}\n{committed}")
}
