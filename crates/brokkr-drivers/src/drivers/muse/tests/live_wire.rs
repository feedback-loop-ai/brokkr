//! The rows the live 1.4.28 turns of 2026-12-23 were reported to emit, over
//! the recording that already holds each of them (`live-01-default-json`).

use serde_json::{json, Value};

use super::{folded, recording};
use crate::drivers::muse::Error;

const LIVE_PIN: &str = "muse-wonder-1.0";
const REMINDER_KIND: &str = "reminder.agent.goal-reminder";

/// `live-01-default-json` with the reported allowance percentages.
fn live_rows() -> Vec<Value> {
    let mut rows: Vec<Value> = recording("live-01-default-json.ndjson")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let usage = rows
        .iter_mut()
        .find(|row| row["payload_type"] == "run.usage")
        .unwrap();
    let allowance = &mut usage["payload"]["allowance"];
    assert_eq!(allowance["tier"], json!(null));
    allowance["weekly"]["used_percent"] = json!(16);
    allowance["window"]["used_percent"] = json!(50);
    rows
}

fn reminder_task(rows: &[Value]) -> Value {
    let proposal = rows
        .iter()
        .find(|row| row["payload"]["event"]["task_kind"] == REMINDER_KIND);
    proposal.unwrap()["payload"]["task_id"].clone()
}

fn text(rows: &[Value]) -> String {
    rows.iter().map(|row| format!("{row}\n")).collect()
}

#[test]
fn live_untrusted_branch_and_allowance_rows_answer_with_their_usage() {
    let mut rows = live_rows();
    let reminder = reminder_task(&rows);
    rows.retain(|row| row["payload"]["task_id"] != reminder);
    let branch = rows
        .iter()
        .find(|row| row["payload_type"] == "session.workspace_branch.observed");
    assert_eq!(
        branch.unwrap()["payload"]["record"]["probe_degraded_reason"],
        "skipped_untrusted"
    );
    let turn = folded(&text(&rows), LIVE_PIN);
    assert_eq!(turn.answer(0, b"").unwrap(), "READY");
    let (steps, usage) = turn.expected_steps().unwrap();
    assert_eq!(steps, 1);
    assert_eq!(usage.record()["input_tokens"], 32_059);
}

#[test]
fn live_reminder_task_rows_are_read_and_the_turn_is_refused_as_hidden() {
    let mut rows = live_rows();
    let reminder = reminder_task(&rows);
    let started = rows
        .iter()
        .position(|row| {
            row["payload_type"] == "task.lifecycle.started" && row["payload"]["task_id"] == reminder
        })
        .unwrap();
    // Reported live; the recording's reminder has no status row.
    let mut status = rows[started].clone();
    status["payload_type"] = json!("task.lifecycle.status");
    status["payload"]["event"] =
        json!({"kind": "status", "message": "reminder running", "task_id": reminder});
    rows.insert(started + 1, status);
    // `folded` panics on a row the schema does not hold.
    let turn = folded(&text(&rows), LIVE_PIN);
    assert!(matches!(turn.answer(0, b""), Err(Error::Hidden)));
}
