//! Synthetic Muse step rows for call-audit tests: each committed call carries
//! its own model step and response id.

use serde_json::{json, Value};
use uuid::Uuid;

use super::{durable_run_env, envelope, PIN, UPDATED_SESSION};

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

/// One stdout `task.lifecycle` row of the recorded session.
pub(super) fn synth_task_row(task: &str, event: Value) -> String {
    let kind = event["kind"].as_str().unwrap().to_owned();
    envelope(
        UPDATED_SESSION.parse().unwrap(),
        &format!("task.lifecycle.{kind}"),
        json!({
            "command_id": UPDATED_SESSION,
            "kind": "task_lifecycle",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "task_id": task,
            "task_stream": {"id": task, "kind": "task"},
            "event": event,
        }),
    )
}

/// The stdout rows that bind `task` to `call` and report its output.
pub(super) fn synth_ran_task(call: &str, task: &str, chunk: &str) -> [String; 2] {
    [
        json!({"kind": "scheduled", "task_id": task, "idempotency_key": format!("tool:{call}")}),
        json!({"kind": "output", "task_id": task, "final_result": true, "chunk": chunk}),
    ]
    .map(|event| synth_task_row(task, event))
}

/// The session log's output row of the task a synthetic hook binds to `call`.
pub(super) fn synth_output(id: Uuid, call: &str, chunk: &str) -> String {
    let task = format!("t_{call}");
    let event = json!({"kind": "output", "task_id": task, "final_result": true, "chunk": chunk});
    envelope(
        id,
        "runtime.session",
        json!({"kind": "task", "run_id": id.to_string(), "task_id": task, "event": event}),
    )
}
