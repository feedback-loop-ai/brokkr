use super::super::calls::verify_all;
use super::super::{
    calls::Problem,
    gate::{self, ADMITTED_TOOLS},
};
use super::round6::{assert_evidence_error, edit_committed_call, line_with, RecordedTurn, WRITE};
use super::*;

const LS1_CALL: &str = "call_01a26cb139a3746bb6a143b167ebcf85";
const LS1_TASK: &str = "01a26cb1-3e0b-79e3-8f50-a143f9ae3a2a";
const UPDATED_WORKSPACE: &str = "/var/tmp/probe-muse/work/seat-hook-gate-updated";

fn edit_output_chunk(
    rows: &mut String,
    find: impl Fn(&Value) -> bool,
    edit: impl FnOnce(&mut Value),
) {
    line_with(rows, find, |row| {
        let mut chunk: Value =
            serde_json::from_str(row["payload"]["event"]["chunk"].as_str().unwrap()).unwrap();
        edit(&mut chunk);
        row["payload"]["event"]["chunk"] = json!(chunk.to_string());
    });
}

#[test]
fn round7_v1a_stdout_task_output_chunk_disagreeing_with_result_refuses() {
    let mut turn = RecordedTurn::read();
    edit_output_chunk(
        &mut turn.stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.output" && row["payload"]["task_id"] == LS1_TASK
        },
        |chunk| {
            chunk["command"] = json!("date");
            chunk["exit_code"] = json!(1);
        },
    );
    assert_evidence_error(&turn, "stdout", LS1_CALL, Problem::ConflictingFacts);
}

#[test]
fn round7_v1b_stdout_task_proposed_tool_monitor_refuses() {
    let mut turn = RecordedTurn::read();
    line_with(
        &mut turn.stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.proposed"
                && row["payload"]["task_id"] == LS1_TASK
        },
        |row| {
            row["payload"]["event"]["task_kind"] = json!("tool.monitor");
        },
    );
    assert_evidence_error(&turn, "stdout", LS1_CALL, Problem::ConflictingFacts);
}

#[test]
fn round7_v1c_task_completed_replaced_by_failed_beside_exit_zero_refuses() {
    let mut turn = RecordedTurn::read();
    line_with(
        &mut turn.stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.completed"
                && row["payload"]["task_id"] == LS1_TASK
        },
        |row| {
            row["payload_type"] = json!("task.lifecycle.failed");
            row["payload"]["event"] = json!({
                "kind": "failed",
                "task_id": LS1_TASK,
                "reason": "command failed",
            });
        },
    );
    assert_evidence_error(&turn, "stdout", LS1_CALL, Problem::ConflictingFacts);
}

#[test]
fn round7_v1d_session_and_export_proposed_tool_monitor_refuse() {
    let is_proposed = |row: &Value| {
        row["payload_type"] == "runtime.session"
            && row["payload"]["event"]["kind"] == "proposed"
            && row["payload"]["event"]["task_id"] == LS1_TASK
    };

    let mut session_turn = RecordedTurn::read();
    line_with(&mut session_turn.session, is_proposed, |row| {
        row["payload"]["event"]["task_kind"] = json!("tool.monitor");
    });
    assert_evidence_error(
        &session_turn,
        "session log",
        LS1_CALL,
        Problem::ConflictingFacts,
    );

    let mut export_turn = RecordedTurn::read();
    let row = export_turn
        .events()
        .iter_mut()
        .find(|row| is_proposed(&row["envelope"]))
        .unwrap();
    row["envelope"]["payload"]["event"]["task_kind"] = json!("tool.monitor");
    assert_evidence_error(&export_turn, "export", LS1_CALL, Problem::ConflictingFacts);
}

#[test]
fn round7_v1e_session_output_chunk_naming_date_refuses() {
    let mut turn = RecordedTurn::read();
    edit_output_chunk(
        &mut turn.session,
        |row| {
            row["payload_type"] == "runtime.session"
                && row["payload"]["event"]["kind"] == "output"
                && row["payload"]["event"]["task_id"] == LS1_TASK
        },
        |chunk| chunk["command"] = json!("date"),
    );
    assert_evidence_error(&turn, "session log", LS1_CALL, Problem::ConflictingFacts);
}

#[test]
fn round7_v1f_unbound_task_rows_refuse() {
    const UNBOUND: &str = "01a26cb1-ffff-7fff-8fff-ffffffffffff";
    let session: Uuid = UPDATED_SESSION.parse().unwrap();

    for (tag, event) in [
        (
            "task.lifecycle.proposed",
            json!({"kind": "proposed", "task_id": UNBOUND, "task_kind": "tool.bash"}),
        ),
        (
            "task.lifecycle.output",
            json!({
                "kind": "output",
                "task_id": UNBOUND,
                "final_result": true,
                "chunk": json!({"chunk_id": "ch1", "command": "ls -1", "description": "list", "exit_code": 0, "original_output_bytes": 0, "original_output_tokens": 0, "output": "", "terminal_status": "completed", "truncated": false}).to_string(),
            }),
        ),
        (
            "task.lifecycle.completed",
            json!({"kind": "completed", "task_id": UNBOUND}),
        ),
    ] {
        let mut turn = RecordedTurn::read();
        turn.stdout.push_str(&envelope(
            session,
            tag,
            json!({
                "kind": "task_lifecycle",
                "command_id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0",
                "task_id": UNBOUND,
                "run_stream": {"id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0", "kind": "run"},
                "task_stream": {"id": UNBOUND, "kind": "task"},
                "event": event,
            }),
        ));
        assert_evidence_error(&turn, "stdout", UNBOUND, Problem::UnboundTask);
    }
}

#[test]
fn round7_v1_task_binding_conflicts_and_bad_task_kinds_refuse() {
    let mut conflict = RecordedTurn::read();
    line_with(
        &mut conflict.stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.scheduled"
                && row["payload"]["task_id"] == LS1_TASK
        },
        |row| {
            row["payload"]["event"]["idempotency_key"] = json!(format!("tool:{WRITE}"));
        },
    );
    assert_evidence_error(&conflict, "stdout", LS1_TASK, Problem::ConflictingIds);

    let mut wrapper_conflict = RecordedTurn::read();
    line_with(
        &mut wrapper_conflict.stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.completed"
                && row["payload"]["task_id"] == LS1_TASK
        },
        |row| {
            row["payload"]["task_id"] = json!("01a26cb1-0000-7000-8000-000000000000");
        },
    );
    assert_evidence_error(
        &wrapper_conflict,
        "stdout",
        LS1_TASK,
        Problem::ConflictingIds,
    );

    let mut non_tool_bound = RecordedTurn::read();
    line_with(
        &mut non_tool_bound.stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.proposed"
                && row["payload"]["task_id"] == LS1_TASK
        },
        |row| {
            row["payload"]["event"]["task_kind"] = json!("model.meta.response");
        },
    );
    assert_evidence_error(
        &non_tool_bound,
        "stdout",
        LS1_CALL,
        Problem::ConflictingFacts,
    );

    let mut bad_kind = RecordedTurn::read();
    line_with(
        &mut bad_kind.stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.proposed"
                && row["payload"]["task_id"] == LS1_TASK
        },
        |row| {
            row["payload"]["event"]["task_kind"] = json!("mystery.kind");
        },
    );
    assert!(matches!(bad_kind.audit(), Err(Error::Row(_))));
}

#[test]
fn round7_v1_duplicate_output_unknown_task_row_and_missing_terminal_refuse() {
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    let mut dup_out = RecordedTurn::read();
    let out_line = dup_out
        .stdout
        .lines()
        .find(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            row["payload_type"] == "task.lifecycle.output" && row["payload"]["task_id"] == LS1_TASK
        })
        .unwrap()
        .to_owned();
    dup_out.stdout.push_str(&out_line);
    dup_out.stdout.push('\n');
    assert!(matches!(dup_out.audit(), Err(Error::Row(_))));

    let mut unknown_row = RecordedTurn::read();
    unknown_row.stdout.push_str(&envelope(
        session,
        "task.lifecycle.future",
        json!({
            "kind": "task_lifecycle",
            "command_id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0",
            "task_id": LS1_TASK,
            "run_stream": {"id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0", "kind": "run"},
            "task_stream": {"id": LS1_TASK, "kind": "task"},
            "event": {"kind": "future", "task_id": LS1_TASK},
        }),
    ));
    assert_evidence_error(
        &unknown_row,
        "stdout",
        "task.lifecycle.future",
        Problem::UnknownRow,
    );

    let mut missing_terminal = RecordedTurn::read();
    line_with(
        &mut missing_terminal.session,
        |row| {
            row["payload_type"] == "tool_batch.effect.terminal"
                && row["payload"]["record"]["call_id"] == LS1_CALL
        },
        |row| {
            row["payload"]["record"]["outcome"]["task_completion"] = json!({"kind": "terminal"});
        },
    );
    assert!(matches!(missing_terminal.audit(), Err(Error::SessionLog)));
}

fn rewrite_status_response_id(stdout: &mut String, from: &str, to: &str) {
    line_with(
        stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.status"
                && row["payload"]["event"]["details"]["phase"] == "stream_succeeded"
                && row["payload"]["event"]["details"]["facets"]
                    .as_array()
                    .is_some_and(|facets| facets.iter().any(|f| f["detail"]["response_id"] == from))
        },
        |row| {
            for facet in row["payload"]["event"]["details"]["facets"]
                .as_array_mut()
                .unwrap()
            {
                if facet["kind"] == "producer" {
                    facet["detail"]["response_id"] = json!(to);
                }
            }
        },
    );
}

#[test]
fn round7_v2_stdout_producer_response_ids_identify_steps() {
    let is_succeeded = |row: &Value| {
        row["payload_type"] == "task.lifecycle.status"
            && row["payload"]["event"]["details"]["phase"] == "stream_succeeded"
    };

    let mut dup = RecordedTurn::read();
    let ids = stream_response_ids(&dup.stdout);
    assert_eq!(ids.len(), 7);
    rewrite_status_response_id(&mut dup.stdout, &ids[1], &ids[0]);
    assert!(matches!(dup.audit(), Err(Error::Row(_))));

    let mut bogus = RecordedTurn::read();
    rewrite_status_response_id(&mut bogus.stdout, &ids[1], "resp_bogus_stdout_step");
    assert!(matches!(bogus.audit(), Err(Error::SessionLog)));

    let mut missing = RecordedTurn::read();
    line_with(&mut missing.stdout, is_succeeded, |row| {
        row["payload"]["event"]["details"]["facets"] = json!([]);
    });
    assert!(matches!(missing.audit(), Err(Error::Row(_))));

    let mut conflict = RecordedTurn::read();
    line_with(&mut conflict.stdout, is_succeeded, |row| {
        row["payload"]["event"]["details"]["facets"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind": "producer", "detail": {"response_id": "resp_conflict"}}));
    });
    assert!(matches!(conflict.audit(), Err(Error::Row(_))));
}

#[test]
fn round7_v3_outcome_word_terminal_is_valid_only_at_task_completion() {
    let mut corr = RecordedTurn::read();
    line_with(
        &mut corr.stdout,
        |row| row["payload_type"] == "tool.result" && row["payload"]["call_id"] == WRITE,
        |row| {
            row["payload"]["correlation_facts"]["outcome"] = json!("terminal");
        },
    );
    assert!(matches!(corr.audit(), Err(Error::Row(_))));

    let mut result_status = RecordedTurn::read();
    line_with(
        &mut result_status.stdout,
        |row| row["payload_type"] == "tool.result" && row["payload"]["call_id"] == LS1_CALL,
        |row| {
            let mut body: Value =
                serde_json::from_str(row["payload"]["text"].as_str().unwrap()).unwrap();
            body["terminal_status"] = json!("terminal");
            row["payload"]["text"] = json!(body.to_string());
        },
    );
    assert!(matches!(result_status.audit(), Err(Error::Row(_))));

    let mut effect_kind = RecordedTurn::read();
    line_with(
        &mut effect_kind.session,
        |row| {
            row["payload_type"] == "tool_batch.effect.terminal"
                && row["payload"]["record"]["call_id"] == LS1_CALL
        },
        |row| {
            row["payload"]["record"]["outcome"]["kind"] = json!("terminal");
        },
    );
    assert!(matches!(effect_kind.audit(), Err(Error::SessionLog)));
}

#[test]
fn round7_v4_hook_terminal_with_conflicting_effects_refuses() {
    let is_ls1_hook = |row: &Value| {
        row["payload_type"] == "runtime.session"
            && row["payload"]["event"]["kind"] == "hook_run_terminal"
            && row["payload"]["event"]["status"] == "completed"
    };
    let ls1_run_id: String = {
        let turn = RecordedTurn::read();
        let line = turn
            .session
            .lines()
            .find(|line| {
                let row: Value = serde_json::from_str(line).unwrap();
                row["payload_type"] == "runtime.session"
                    && row["payload"]["event"]["kind"] == "hook_run_started"
                    && row["payload"]["event"]["held_call"]["tool_call_id"] == LS1_CALL
            })
            .unwrap();
        let row: Value = serde_json::from_str(line).unwrap();
        row["payload"]["event"]["run_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    let mut turn = RecordedTurn::read();
    line_with(
        &mut turn.session,
        |row| is_ls1_hook(row) && row["payload"]["event"]["run_id"] == ls1_run_id,
        |row| {
            row["payload"]["event"]["effects"] = json!(["rewrite_selected", "permission_denied"]);
        },
    );
    let exp_row = turn
        .events()
        .iter_mut()
        .find(|row| {
            is_ls1_hook(&row["envelope"])
                && row["envelope"]["payload"]["event"]["run_id"] == ls1_run_id
        })
        .unwrap();
    exp_row["envelope"]["payload"]["event"]["effects"] =
        json!(["rewrite_selected", "permission_denied"]);
    assert!(matches!(turn.audit(), Err(Error::HookFailed(_))));

    let mut blocked_conflict = RecordedTurn::read();
    let is_blocked_hook = |row: &Value| {
        row["payload_type"] == "runtime.session"
            && row["payload"]["event"]["kind"] == "hook_run_terminal"
            && row["payload"]["event"]["status"] == "blocked"
    };
    let blocked_run_id: String = {
        let line = blocked_conflict
            .session
            .lines()
            .find(|line| is_blocked_hook(&serde_json::from_str(line).unwrap()))
            .unwrap();
        serde_json::from_str::<Value>(line).unwrap()["payload"]["event"]["run_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    line_with(
        &mut blocked_conflict.session,
        |row| is_blocked_hook(row) && row["payload"]["event"]["run_id"] == blocked_run_id,
        |row| {
            row["payload"]["event"]["effects"] =
                json!(["blocked", "permission_denied", "rewrite_selected"]);
        },
    );
    let exp_blk = blocked_conflict
        .events()
        .iter_mut()
        .find(|row| {
            is_blocked_hook(&row["envelope"])
                && row["envelope"]["payload"]["event"]["run_id"] == blocked_run_id
        })
        .unwrap();
    exp_blk["envelope"]["payload"]["event"]["effects"] =
        json!(["blocked", "permission_denied", "rewrite_selected"]);
    assert!(matches!(
        blocked_conflict.audit(),
        Err(Error::HookFailed(_))
    ));
}

fn set_ls1_committed_arg(turn: &mut RecordedTurn, key: &str, value: Value) {
    edit_committed_call(turn, LS1_CALL, |call| {
        let mut args: Value = serde_json::from_str(call["args"].as_str().unwrap()).unwrap();
        args[key] = value.clone();
        call["args"] = json!(args.to_string());
    });
}

#[test]
fn round7_v6_shared_argument_table_admits_matching_workdir_and_refuses_mismatch() {
    let mut matching = RecordedTurn::read();
    set_ls1_committed_arg(&mut matching, "workdir", json!(UPDATED_WORKSPACE));
    matching.audit().unwrap();

    let mut custom = RecordedTurn::read();
    set_ls1_committed_arg(&mut custom, "workdir", json!("/tmp/custom-dir"));
    line_with(
        &mut custom.decisions,
        |row| row["call"] == LS1_CALL,
        |row| row["workdir"] = json!("/tmp/custom-dir"),
    );
    custom.audit().unwrap();

    let mut mismatch = RecordedTurn::read();
    set_ls1_committed_arg(&mut mismatch, "workdir", json!("/tmp/dir-a"));
    line_with(
        &mut mismatch.decisions,
        |row| row["call"] == LS1_CALL,
        |row| row["workdir"] = json!("/tmp/dir-b"),
    );
    assert!(matches!(mismatch.audit(), Err(Error::Unaudited(_))));

    let mut missing_in_gate = RecordedTurn::read();
    set_ls1_committed_arg(&mut missing_in_gate, "workdir", json!("/tmp/dir-a"));
    line_with(
        &mut missing_in_gate.decisions,
        |row| row["call"] == LS1_CALL,
        |row| {
            row.as_object_mut().unwrap().remove("workdir");
        },
    );
    assert!(matches!(missing_in_gate.audit(), Err(Error::Unaudited(_))));

    let mut wrong_default = RecordedTurn::read();
    line_with(
        &mut wrong_default.decisions,
        |row| row["call"] == LS1_CALL,
        |row| row["workdir"] = json!("/tmp/other-workspace"),
    );
    assert!(matches!(wrong_default.audit(), Err(Error::Unaudited(_))));

    let mut unknown_arg = RecordedTurn::read();
    set_ls1_committed_arg(&mut unknown_arg, "bogus_option", json!(true));
    assert_evidence_error(
        &unknown_arg,
        "session log",
        "bogus_option",
        Problem::UnknownMember,
    );

    assert_eq!(ADMITTED_TOOLS.len(), 5);
    let has_workdir = |tool| {
        gate::tool_arguments(tool)
            .unwrap()
            .iter()
            .any(|spec| spec.name == "workdir")
    };
    assert!(has_workdir("bash"));
    assert!(has_workdir("muse.bash"));
    assert!(!has_workdir("write_file"));
}

#[test]
fn round7_edge_branches_bind_every_guard() {
    use super::super::{
        calls::{Evidence, Story},
        wire::JsonSource,
    };

    // 1. Decision entry with unrecorded `"workdir": null` refuses (A1).
    let mut null_workdir = RecordedTurn::read();
    line_with(
        &mut null_workdir.decisions,
        |row| row["call"] == WRITE,
        |row| row["workdir"] = Value::Null,
    );
    assert!(matches!(null_workdir.audit(), Err(Error::DecisionLog)));

    // 2. Story / Call::matches_input refuses a Fact::Workdir mismatch directly.
    let mut ev = Evidence::default();
    let dec = json!({
        "session": UPDATED_SESSION,
        "call": LS1_CALL,
        "tool": "bash",
        "command": "ls -1",
        "path": null,
        "workdir": "/tmp/other",
        "decision": "allow",
    })
    .to_string();
    ev.decision(dec.as_bytes(), PIN).unwrap();
    let committed: gate::ShellInput =
        serde_json::from_value(json!({"command": "ls -1", "workdir": "/tmp/real"})).unwrap();
    let mut story = Story::in_workspace(Some(UPDATED_WORKSPACE));
    story.commit(LS1_CALL, "bash", Some(committed));
    assert!(matches!(
        verify_all(
            &[(JsonSource::Decision, &ev)],
            &|id| id == LS1_CALL,
            &|_| false,
            &mut story,
        ),
        Err(Error::CallEvidence {
            source_name: "decision log",
            problem: Problem::ConflictingFacts,
            ..
        })
    ));

    // 3. Committed args cannot hide a call_id directly or nested.
    for (bad_args, bad_key) in [
        (
            json!({"command": "ls -1", "call_id": "call_hidden"}),
            "call_id",
        ),
        (
            json!({"command": "ls -1", "description": {"call_id": "call_hidden"}}),
            "description",
        ),
    ] {
        let mut hidden = RecordedTurn::read();
        line_with(
            &mut hidden.session,
            |row| {
                row["payload"]["event"]["tool_calls"]
                    .as_array()
                    .is_some_and(|calls| calls.iter().any(|call| call["call_id"] == LS1_CALL))
            },
            |row| {
                for call in row["payload"]["event"]["tool_calls"]
                    .as_array_mut()
                    .unwrap()
                {
                    if call["call_id"] == LS1_CALL {
                        call["args"] = json!(bad_args.to_string());
                    }
                }
            },
        );
        assert_evidence_error(&hidden, "session log", bad_key, Problem::UnknownMember);
    }
}

#[test]
fn round7_missing_scope_ids_and_unclosed_step_refuse() {
    use super::super::{
        calls::{Evidence, Story},
        wire::JsonSource,
    };
    let session: Uuid = UPDATED_SESSION.parse().unwrap();

    // 4. Task bound to a call_id not in committed calls refuses as Uncommitted.
    let mut ghost_ev = Evidence::default();
    let ghost_row: Value = serde_json::from_str(&envelope(
        session,
        "task.lifecycle.scheduled",
        json!({
            "kind": "task_lifecycle",
            "command_id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0",
            "task_id": "01a26cb1-eeee-7eee-8eee-eeeeeeeeeeee",
            "run_stream": {"id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0", "kind": "run"},
            "task_stream": {"id": "01a26cb1-eeee-7eee-8eee-eeeeeeeeeeee", "kind": "task"},
            "event": {
                "kind": "scheduled",
                "task_id": "01a26cb1-eeee-7eee-8eee-eeeeeeeeeeee",
                "idempotency_key": "tool:call_ghost",
            }
        }),
    ))
    .unwrap();
    ghost_ev.record(&ghost_row, JsonSource::Stream).unwrap();
    let mut story = Story::in_workspace(None);
    assert!(matches!(
        verify_all(
            &[(JsonSource::Stream, &ghost_ev)],
            &|_| false,
            &|_| false,
            &mut story
        ),
        Err(Error::CallEvidence {
            source_name: "stdout",
            problem: Problem::Uncommitted,
            ..
        })
    ));

    assert_missing_scope_id_rows_refuse(session);
}

fn assert_missing_scope_id_rows_refuse(session: Uuid) {
    use super::super::{calls::Evidence, wire::JsonSource};
    // 5. Missing scope IDs on committed call, durable result, output, proposed, and non-tool status refuse.
    for (row, expect_unknown_row) in [
        (
            serde_json::from_str::<Value>(&envelope(
                session,
                "runtime.session",
                json!({"event": {"kind": "assistant_tool_calls_committed", "tool_calls": [
                    {"call_id": LS1_CALL, "name": "bash", "args": r#"{"command":"ls -1"}"#},
                    {"name": "bash", "args": "{}"}
                ]}}),
            ))
            .unwrap(),
            true,
        ),
        (
            serde_json::from_str::<Value>(&envelope(
                session,
                "runtime.session",
                json!({"event": {"kind": "tool_result_batch_committed", "results": [
                    {"tool_call_id": LS1_CALL, "text": "ok"},
                    {"text": "ok"}
                ]}}),
            ))
            .unwrap(),
            true,
        ),
        (
            serde_json::from_str::<Value>(&envelope(
                session,
                "task.lifecycle.output",
                json!({
                    "kind": "task_lifecycle",
                    "task_stream": {"kind": "task"},
                    "event": {"kind": "output", "chunk": "ok", "final_result": true}
                }),
            ))
            .unwrap(),
            false,
        ),
        (
            serde_json::from_str::<Value>(&envelope(
                session,
                "task.lifecycle.proposed",
                json!({
                    "kind": "task_lifecycle",
                    "task_stream": {"kind": "task"},
                    "event": {"kind": "proposed", "task_kind": "tool.bash"}
                }),
            ))
            .unwrap(),
            false,
        ),
        (
            serde_json::from_str::<Value>(&envelope(
                session,
                "task.lifecycle.status",
                json!({
                    "kind": "task_lifecycle",
                    "event": {"kind": "status", "details": {"phase": "opening_stream", "nested": {"task_id": LS1_TASK}}}
                }),
            ))
            .unwrap(),
            false,
        ),
    ] {
        let mut bad = Evidence::default();
        let err = bad.record(&row, JsonSource::Stream).unwrap_err();
        if expect_unknown_row {
            assert!(
                matches!(
                    err,
                    Error::CallEvidence {
                        source_name: "stdout",
                        problem: Problem::UnknownRow,
                        ..
                    }
                ),
                "{row}: {err:?}"
            );
        } else {
            assert!(matches!(err, Error::Row(_)), "{row}: {err:?}");
        }
    }
}

#[test]
fn round7_unclosed_response_in_session_log_fails_stream_step_match() {
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    // 6. Session log with an unfinished model_response_created fails matches_stream.
    let pending = RecordedTurn::read();
    let end_line = pending.session.lines().last().unwrap().to_owned();
    let open_row = envelope(
        session,
        "runtime.session",
        json!({
            "kind": "run",
            "run_id": UPDATED_SESSION,
            "source_run_record_id": UPDATED_SESSION,
            "source_run_record_sequence": 9999,
            "event": {"kind": "model_response_created", "response_id": "resp_unclosed"}
        }),
    );
    let body = pending
        .session
        .strip_suffix(&format!("{end_line}\n"))
        .unwrap();
    let pending_log = format!("{body}{open_row}\n{end_line}\n");
    let mut fold = folded(&pending.stdout, PIN);
    let grants = [gate::Grant::parse("ls").unwrap()];
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&pending_log),
            &mut Cursor::new(&pending.decisions),
            session,
            &mut fold,
            &grants,
        ),
        Err(Error::SessionLog)
    ));
}
