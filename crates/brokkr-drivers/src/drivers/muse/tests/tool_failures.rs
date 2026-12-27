//! A failed tool call is a result the model reads. A failed model step or run
//! is the turn's own failure. The live 1.4.28 report of 2026-12-23 kept no
//! recording, so these turns rewrite the recorded ones to its rows.

use std::io::Cursor;

use serde_json::{json, Value};

use super::super::calls::Problem;
use super::super::gate;
use super::super::Error;
use super::round6::{
    assert_evidence_error, edit_committed_call, line_with, rename_blocked_call, RecordedTurn, WRITE,
};
use super::{folded, recording, PIN};

const REASON: &str = "Not a directory (os error 20)";
const BASH_CALL: (&str, &str) = (
    "call_01a26cb139a3746bb6a143b167ebcf85",
    "01a26cb1-3e0b-79e3-8f50-a143f9ae3a2a",
);
const WRITE_CALL: (&str, &str) = (WRITE, "01a26cb1-90ed-7403-92bc-682e35be4619");

fn failure_text() -> String {
    format!("tool failed: {REASON}")
}

/// The two places an effect that settled in failure could say so.
fn failed_task_completion() -> Value {
    json!({
        "kind": "completed",
        "output_ref_count": 0,
        "task_completion": {
            "kind": "terminal",
            "terminal": {"kind": "failed", "reason": REASON},
        },
    })
}

fn failed_effect() -> Value {
    json!({"kind": "failed", "reason": REASON})
}

/// Turn a task's `completed` row into its `failed` row.
fn fail_task(row: &mut Value, task: &str, reason: &str) {
    let Some(event) = row.pointer_mut("/payload/event") else {
        return;
    };
    if event["kind"] == "completed" && event["task_id"] == task {
        *event = json!({"kind": "failed", "reason": reason, "task_id": task});
        if row["payload_type"] == "task.lifecycle.completed" {
            row["payload_type"] = json!("task.lifecycle.failed");
        }
    }
}

fn fail_call(row: &mut Value, (call, task): (&str, &str), effect: &Value) {
    fail_task(row, task, REASON);
    let tag = row["payload_type"].clone();
    let Some(payload) = row.get_mut("payload") else {
        return;
    };
    if tag == "tool.result" && payload["call_id"] == call {
        payload["text"] = json!(failure_text());
        payload["correlation_facts"]["outcome"] = json!("failure");
    } else if tag == "tool_batch.effect.terminal" && payload["record"]["call_id"] == call {
        payload["record"]["outcome"] = effect.clone();
    } else if payload["event"]["kind"] == "tool_result_batch_committed" {
        for item in payload["event"]["results"].as_array_mut().unwrap() {
            if item["tool_call_id"] == call {
                item["text"] = json!(failure_text());
            }
        }
    } else if payload["event"]["kind"] == "output" && payload["event"]["task_id"] == task {
        payload["event"]["chunk"] = json!(failure_text());
    }
}

fn failed_turn(ids: (&str, &str), effect: &Value) -> RecordedTurn {
    let mut turn = RecordedTurn::read();
    turn.edit_rows(|row| fail_call(row, ids, effect));
    turn
}

fn model_task(rows: &str) -> String {
    rows.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["payload"]["event"]["operation"] == "model.meta.response")
        .unwrap()["payload"]["task_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_failed_tool_call_is_audited_and_the_turn_answers() {
    let recorded = folded(&RecordedTurn::read().stdout, PIN);
    let answer = recorded.answer(0, b"").unwrap();
    for ids in [BASH_CALL, WRITE_CALL] {
        for effect in [failed_task_completion(), failed_effect()] {
            let turn = failed_turn(ids, &effect);
            turn.audit()
                .unwrap_or_else(|err| panic!("{ids:?} {effect}: {err:?}"));
            let fold = folded(&turn.stdout, PIN);
            assert_eq!(fold.answer(0, b"").unwrap(), answer);
            assert_eq!(fold.ran[ids.0].text, failure_text());
            assert_eq!(fold.ran[ids.0].command, None);
            // The exit code still decides, whatever the rows say.
            assert!(fold.answer(1, b"").is_err());
        }
    }
}

#[test]
fn a_recorded_tool_failure_is_read_as_that_calls_result() {
    let fold = folded(&recording("cap-perm-readonly.ndjson"), PIN);
    let ran = &fold.ran["call_96a0753641dd"];
    assert_eq!(ran.text, "tool failed: tool policy denied filesystem write");
    assert_eq!(ran.path.as_deref(), Some("w.txt"));
    // The same turn's bash calls met a broken environment, which does end it.
    assert!(matches!(fold.answer(0, b""), Err(Error::ToolDenied(_))));
}

#[test]
fn a_failed_call_must_fail_in_every_source() {
    let recorded = RecordedTurn::read();
    let failed = || failed_turn(BASH_CALL, &failed_task_completion());

    let mut stream_only = RecordedTurn::read();
    stream_only.stdout = failed().stdout;
    assert!(stream_only.audit().is_err());

    let mut session_disagrees = failed();
    session_disagrees.session = recorded.session;
    assert!(session_disagrees.audit().is_err());

    let mut export_disagrees = failed();
    export_disagrees.export = recorded.export;
    assert!(export_disagrees.audit().is_err());

    // A task that failed cannot report that its call succeeded.
    let mut succeeded = failed();
    line_with(
        &mut succeeded.stdout,
        |row| row["payload_type"] == "tool.result" && row["payload"]["call_id"] == BASH_CALL.0,
        |row| row["payload"]["correlation_facts"]["outcome"] = json!("success"),
    );
    assert_evidence_error(&succeeded, "stdout", BASH_CALL.0, Problem::ConflictingFacts);

    // An effect that completed is not the effect of a failed task.
    let mut completed = failed_task_completion();
    completed["task_completion"]["terminal"] = json!({"kind": "completed"});
    assert!(failed_turn(BASH_CALL, &completed).audit().is_err());

    // Nor is a failed effect, in either place, that of a call that succeeded.
    for effect in [failed_task_completion(), failed_effect()] {
        let mut succeeded = RecordedTurn::read();
        succeeded.edit_rows(|row| {
            if row["payload_type"] == "tool_batch.effect.terminal"
                && row["payload"]["record"]["call_id"] == BASH_CALL.0
            {
                row["payload"]["record"]["outcome"] = effect.clone();
            }
        });
        let refused = succeeded.audit().unwrap_err();
        assert!(
            matches!(
                refused,
                Error::CallEvidence {
                    problem: Problem::ConflictingFacts,
                    ..
                }
            ),
            "{refused:?}"
        );
    }
}

#[test]
fn a_failed_task_without_its_result_refuses() {
    let mut turn = failed_turn(BASH_CALL, &failed_task_completion());
    turn.stdout = turn
        .stdout
        .lines()
        .filter(|line| !(line.contains("\"tool.result\"") && line.contains(BASH_CALL.0)))
        .map(|line| format!("{line}\n"))
        .collect();
    assert!(turn.audit().is_err());
}

#[test]
fn an_unread_failed_effect_may_name_no_call_or_task() {
    for (key, id) in [("call_id", BASH_CALL.0), ("task_id", BASH_CALL.1)] {
        let mut outer = failed_effect();
        outer[key] = json!(id);
        let mut inner = failed_task_completion();
        inner["task_completion"]["terminal"][key] = json!(id);
        for effect in [outer, inner] {
            assert_evidence_error(
                &failed_turn(BASH_CALL, &effect),
                "export",
                "failed",
                Problem::UnknownMember,
            );
        }
    }
    // Only `failed` is read this way.
    let unknown = json!({"kind": "cancelled", "reason": REASON});
    assert!(failed_turn(BASH_CALL, &unknown).audit().is_err());
}

#[test]
fn a_failed_model_step_or_run_ends_the_turn() {
    let mut turn = RecordedTurn::read();
    let task = model_task(&turn.stdout);
    turn.edit_rows(|row| fail_task(row, &task, "model stream broke"));
    // The run still ends in run.terminal.completed.
    let refused = folded(&turn.stdout, PIN);
    assert!(
        matches!(refused.answer(0, b""), Err(Error::Failed(reason)) if reason == "model stream broke")
    );

    // The session log alone is enough.
    let mut durable = RecordedTurn::read();
    durable.session = turn.session;
    let refused = durable.audit().unwrap_err();
    assert!(matches!(refused, Error::Failed(_)), "{refused:?}");

    // A failed tool call does not soften a failed run.
    let mut run = failed_turn(BASH_CALL, &failed_task_completion());
    line_with(
        &mut run.stdout,
        |row| row["payload_type"] == "run.terminal.completed",
        |row| {
            row["payload_type"] = json!("run.terminal.failed");
            row["payload"]["terminal"] = json!("failed");
            row["payload"]["reason"] = json!("provider gave up");
            row["payload"]["text"] = json!("");
        },
    );
    let refused = folded(&run.stdout, PIN);
    assert!(
        matches!(refused.answer(0, b""), Err(Error::Failed(reason)) if reason == "provider gave up")
    );
}

/// `search` stays outside the admitted table: no recording shows it running.
/// Its denial is a result the model reads, so a seat that asks for it goes on.
#[test]
fn a_denied_search_costs_the_call_and_not_the_turn() {
    let arguments = json!({
        "pattern": "live_wire", "paths": ["crates"], "mode": "literal",
        "output_mode": "files_with_matches", "max_matches": 20,
    });
    let mut turn = RecordedTurn::read();
    let (call, _) = rename_blocked_call(&mut turn, "search");
    edit_committed_call(&mut turn, call, |row| {
        row["args"] = json!(arguments.to_string());
    });

    let mut hook = recording("seat-hook-gate-updated.gate.txt")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|hook| hook["tool_use_id"] == call)
        .unwrap();
    hook["tool_name"] = json!("search");
    hook["tool_input"] = arguments;
    let log = tempfile::NamedTempFile::new().unwrap();
    let mut reply = Vec::new();
    let mut input = Cursor::new(hook.to_string());
    gate::run(log.path(), &["ls".to_owned()], &mut input, &mut reply).unwrap();
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny");
    let entry = std::fs::read_to_string(log.path()).unwrap();
    line_with(
        &mut turn.decisions,
        |row| row["call"] == call,
        |row| *row = serde_json::from_str(&entry).unwrap(),
    );

    turn.audit().unwrap();
    assert!(folded(&turn.stdout, PIN).answer(0, b"").is_ok());
}
