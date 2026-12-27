use std::io::Cursor;

use serde_json::{json, Value};
use uuid::Uuid;

use super::super::fold::Fold;
use super::super::{pre_session_status, proof, Error};
use super::round6::{line_with, RecordedTurn};
use super::{folded, recording, PIN, UPDATED_SESSION};

const LS1_TASK: &str = "01a26cb1-3e0b-79e3-8f50-a143f9ae3a2a";

fn is_durable_run_terminal(row: &Value) -> bool {
    row["payload_type"] == "runtime.session"
        && row["payload"]["kind"] == "run"
        && row["payload"]["event"]["kind"] == "terminal"
}

fn is_ls1_intent(row: &Value) -> bool {
    let ev = &row["payload"]["event"];
    ev["kind"] == "side_effect_intent" && ev["task_id"] == LS1_TASK
}

fn is_ls1_output(row: &Value) -> bool {
    let ev = &row["payload"]["event"];
    ev["kind"] == "output" && ev["task_id"] == LS1_TASK
}

#[test]
fn round10_d1_run_outcome_disagreement_refuses_in_every_source() {
    // Recorded turn passes cleanly.
    RecordedTurn::read().audit().unwrap();

    // 1. Inner label on stdout AND both durable terminals set to "failed",
    //    outer payload_type unchanged ("run.terminal.completed"): refuses.
    let mut all_failed = RecordedTurn::read();
    line_with(
        &mut all_failed.stdout,
        |row| row["payload_type"] == "run.terminal.completed",
        |row| row["payload"]["terminal"] = json!("failed"),
    );
    line_with(&mut all_failed.session, is_durable_run_terminal, |row| {
        row["payload"]["event"]["terminal"] = json!("failed");
    });
    let exp_term = all_failed
        .events()
        .iter_mut()
        .find(|ev| is_durable_run_terminal(&ev["envelope"]))
        .unwrap();
    exp_term["envelope"]["payload"]["event"]["terminal"] = json!("failed");
    assert!(matches!(
        all_failed.audit(),
        Err(Error::RunOutcome {
            source_name: "stdout",
            reported,
        }) if reported == "failed"
    ));

    // 2. Session log durable terminal set to "failed" alone refuses.
    let mut session_failed = RecordedTurn::read();
    line_with(
        &mut session_failed.session,
        is_durable_run_terminal,
        |row| {
            row["payload"]["event"]["terminal"] = json!("failed");
        },
    );
    assert!(matches!(
        session_failed.audit(),
        Err(Error::RunOutcome {
            source_name: "session log",
            reported,
        }) if reported == "failed"
    ));

    // 3. Export durable terminal set to "failed" alone refuses.
    let mut export_failed = RecordedTurn::read();
    let exp_row = export_failed
        .events()
        .iter_mut()
        .find(|ev| is_durable_run_terminal(&ev["envelope"]))
        .unwrap();
    exp_row["envelope"]["payload"]["event"]["terminal"] = json!("failed");
    assert!(matches!(
        export_failed.audit(),
        Err(Error::RunOutcome {
            source_name: "export",
            reported,
        }) if reported == "failed"
    ));

    assert_missing_and_mismatched_failed_terminals();
}

fn assert_missing_and_mismatched_failed_terminals() {
    // 4. Missing durable run terminal refuses in both session log and export.
    let mut session_missing = RecordedTurn::read();
    session_missing.session = session_missing
        .session
        .lines()
        .filter(|line| !is_durable_run_terminal(&serde_json::from_str(line).unwrap()))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(matches!(
        session_missing.audit(),
        Err(Error::RunOutcome {
            source_name: "session log",
            reported,
        }) if reported == "missing"
    ));

    let mut export_missing = RecordedTurn::read();
    export_missing
        .events()
        .retain(|ev| !is_durable_run_terminal(&ev["envelope"]));
    assert!(matches!(
        export_missing.audit(),
        Err(Error::RunOutcome {
            source_name: "export",
            reported,
        }) if reported == "missing"
    ));

    // 4b. Session log without session.end refuses as SessionLog.
    let mut session_no_end = RecordedTurn::read();
    session_no_end.session = session_no_end
        .session
        .lines()
        .filter(|line| {
            serde_json::from_str::<Value>(line).unwrap()["payload_type"] != "session.end"
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(matches!(session_no_end.audit(), Err(Error::SessionLog)));

    // 5. Outer run.terminal.failed with inner terminal "completed" refuses.
    let mut bad_failed = recording("cap-provider-error-400.ndjson");
    line_with(
        &mut bad_failed,
        |row| row["payload_type"] == "run.terminal.failed",
        |row| row["payload"]["terminal"] = json!("completed"),
    );
    let mut fold = Fold::default();
    let result = bad_failed
        .lines()
        .try_for_each(|line| fold.read(line.as_bytes(), PIN));
    assert!(matches!(
        result,
        Err(Error::RunOutcome {
            source_name: "stdout",
            reported,
        }) if reported == "completed"
    ));
}

#[test]
fn round10_d2_hidden_call_check_reads_every_source_and_refuses_unknown_policy() {
    // 1. Recorded cap-bash-nosandbox-judge-approve refuses as Hidden on stdout.
    let judge_fold = folded(&recording("cap-bash-nosandbox-judge-approve.ndjson"), PIN);
    assert!(matches!(judge_fold.answer(0, b""), Err(Error::Hidden)));

    // 2. allow:llm_judge in session log's side_effect_intent (stdout unchanged) refuses.
    let mut session_judge = RecordedTurn::read();
    line_with(&mut session_judge.session, is_ls1_intent, |row| {
        row["payload"]["event"]["policy_decision"] = json!("allow:llm_judge");
    });
    assert!(matches!(session_judge.audit(), Err(Error::Hidden)));

    // 3. allow:llm_judge in export's side_effect_intent (stdout unchanged) refuses.
    let mut export_judge = RecordedTurn::read();
    let exp_row = export_judge
        .events()
        .iter_mut()
        .find(|ev| is_ls1_intent(&ev["envelope"]))
        .unwrap();
    exp_row["envelope"]["payload"]["event"]["policy_decision"] = json!("allow:llm_judge");
    assert!(matches!(export_judge.audit(), Err(Error::Hidden)));

    // 4. reminder_child auto-approval in session log refuses as Hidden.
    let mut session_reminder = RecordedTurn::read();
    line_with(&mut session_reminder.session, is_ls1_intent, |row| {
        row["payload"]["event"]["policy_decision"] =
            json!("reminder_child:read_only:subagent_tool_auto_approval");
    });
    assert!(matches!(session_reminder.audit(), Err(Error::Hidden)));

    // 5. Unknown policy_decision value refuses fail-closed in stdout, session log, and export.
    let mut bad_stdout = RecordedTurn::read();
    line_with(&mut bad_stdout.stdout, is_ls1_intent, |row| {
        row["payload"]["event"]["policy_decision"] = json!("allow:custom");
    });
    assert!(matches!(bad_stdout.audit(), Err(Error::Row(_))));

    let mut bad_session = RecordedTurn::read();
    line_with(&mut bad_session.session, is_ls1_intent, |row| {
        row["payload"]["event"]["policy_decision"] = json!("allow:custom");
    });
    assert!(matches!(bad_session.audit(), Err(Error::SessionLog)));

    let mut bad_export = RecordedTurn::read();
    let exp_bad = bad_export
        .events()
        .iter_mut()
        .find(|ev| is_ls1_intent(&ev["envelope"]))
        .unwrap();
    exp_bad["envelope"]["payload"]["event"]["policy_decision"] = json!("allow:custom");
    assert!(matches!(bad_export.audit(), Err(Error::Export)));
}

#[test]
fn round10_d4_streamed_output_marks_worked_so_later_400_is_not_pre_session() {
    let err_raw = recording("cap-provider-error-400.ndjson");
    let err_stderr = recording("cap-provider-error-400.stderr");
    let err_session = serde_json::from_str::<Value>(err_raw.lines().next().unwrap()).unwrap()
        ["stream"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Baseline: recorded 400 without streamed output is pre-session (worked == false).
    let pre_work = folded(&err_raw, PIN);
    assert!(!pre_work.worked);
    let pre_err = pre_work.answer(1, err_stderr.as_bytes()).unwrap_err();
    assert!(matches!(pre_err, Error::Provider { status: 400, .. }));
    assert_eq!(
        pre_session_status(&pre_err, pre_work.worked),
        Some(Some(400))
    );

    // Take a real recorded run.output.delta row and inject it before the 400 stream.
    let updated_stdout = recording("seat-hook-gate-updated.stdout");
    let mut delta: Value = updated_stdout
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|row| row["payload_type"] == "run.output.delta")
        .unwrap();
    delta["stream"]["id"] = json!(err_session);
    let combined = format!("{delta}\n{err_raw}");
    let after_delta = folded(&combined, PIN);
    assert!(
        after_delta.worked,
        "run.output.delta must mark the turn as having begun work"
    );
    let late_err = after_delta.answer(1, err_stderr.as_bytes()).unwrap_err();
    assert!(matches!(late_err, Error::Provider { status: 400, .. }));
    assert_eq!(
        pre_session_status(&late_err, after_delta.worked),
        None,
        "HTTP 400 after streamed output must not be classified as a pre-session refusal"
    );
}

#[test]
fn round10_d5_non_json_task_output_chunk_refuses_without_brace_heuristic() {
    // 1. Replacing the first ls -1 stdout task.lifecycle.output chunk with plain text refuses.
    let mut stdout_plain = RecordedTurn::read();
    line_with(&mut stdout_plain.stdout, is_ls1_output, |row| {
        row["payload"]["event"]["chunk"] = json!("missing tool output");
    });
    assert!(matches!(stdout_plain.audit(), Err(Error::Row(_))));

    // 2. Replacing the first ls -1 session log output chunk with plain text refuses.
    let mut session_plain = RecordedTurn::read();
    line_with(&mut session_plain.session, is_ls1_output, |row| {
        row["payload"]["event"]["chunk"] = json!("missing tool output");
    });
    assert!(matches!(session_plain.audit(), Err(Error::SessionLog)));

    // 3. Replacing the first ls -1 export output chunk with plain text refuses.
    let mut export_plain = RecordedTurn::read();
    let exp_row = export_plain
        .events()
        .iter_mut()
        .find(|ev| is_ls1_output(&ev["envelope"]))
        .unwrap();
    exp_row["envelope"]["payload"]["event"]["chunk"] = json!("missing tool output");
    assert!(matches!(export_plain.audit(), Err(Error::Export)));

    // Also confirm direct read_session_log refuses non-JSON task output chunk.
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    assert!(matches!(
        proof::read_session_log(&mut Cursor::new(&session_plain.session), session, PIN),
        Err(Error::SessionLog)
    ));
}
