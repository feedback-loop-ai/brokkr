use super::super::calls::verify_all;
use super::super::{
    calls::{Evidence, Problem, Story},
    wire::JsonSource,
};
use super::*;

const UPDATED: &str = "seat-hook-gate-updated";
pub(super) const WRITE: &str = "call_01a26cb1867b71a1bb0622e43bb938d6";

pub(super) struct RecordedTurn {
    pub(super) stdout: String,
    pub(super) session: String,
    pub(super) export: Value,
    pub(super) decisions: String,
}

impl RecordedTurn {
    pub(super) fn read() -> Self {
        Self {
            stdout: recording(&format!("{UPDATED}.stdout")),
            session: recording(&format!("{UPDATED}.session.jsonl")),
            export: serde_json::from_str(&recording(&format!("{UPDATED}.export.json"))).unwrap(),
            decisions: recorded_decisions(&recording(&format!("{UPDATED}.gate.txt")), &["ls -1"]),
        }
    }

    fn verify_export(&self) -> Result<proof::SessionLog, Error> {
        proof::verify_export(
            &mut self.export.to_string().as_bytes(),
            UPDATED_SESSION.parse().unwrap(),
            PIN,
            7,
        )
    }

    pub(super) fn audit(&self) -> Result<(), Error> {
        let session = UPDATED_SESSION.parse().unwrap();
        let mut fold = Fold::default();
        for row in self.stdout.lines() {
            fold.read(row.as_bytes(), PIN)?;
        }
        let exported = self.verify_export()?;
        let grants = [gate::Grant::parse("ls").unwrap()];
        let turn = proof::TurnAudit {
            session,
            pin: PIN,
            fold: &fold,
            grants: &grants,
        };
        proof::audit_with_export(
            &mut self.session.as_bytes(),
            &mut self.decisions.as_bytes(),
            &turn,
            &exported,
        )
    }

    pub(super) fn events(&mut self) -> &mut Vec<Value> {
        self.export["events"].as_array_mut().unwrap()
    }

    /// Apply one edit to every row of the stream, the session log and the export.
    pub(super) fn edit_rows(&mut self, edit: impl Fn(&mut Value)) {
        for raw in [&mut self.stdout, &mut self.session] {
            *raw = raw
                .lines()
                .map(|line| {
                    let mut row = serde_json::from_str(line).unwrap();
                    edit(&mut row);
                    format!("{row}\n")
                })
                .collect();
        }
        for event in self.events() {
            if let Some(envelope) = event.get_mut("envelope") {
                edit(envelope);
            }
        }
    }
}

pub(super) fn line_with(
    rows: &mut String,
    find: impl Fn(&Value) -> bool,
    edit: impl FnOnce(&mut Value),
) {
    let line = rows
        .lines()
        .find(|line| find(&serde_json::from_str(line).unwrap()))
        .unwrap();
    let mut row = serde_json::from_str(line).unwrap();
    edit(&mut row);
    *rows = rows.replacen(line, &row.to_string(), 1);
}

pub(super) fn assert_evidence_error(
    turn: &RecordedTurn,
    source: &'static str,
    subject: &str,
    problem: Problem,
) {
    let error = turn.audit().unwrap_err();
    assert!(
        matches!(&error, Error::CallEvidence { source_name, subject: actual, problem: reason }
            if *source_name == source && actual == subject && *reason == problem),
        "{error:?}"
    );
}

fn find_intent(row: &Value) -> bool {
    let event = &row["payload"]["event"];
    event["kind"] == "side_effect_intent" && event["idempotency_key"] == format!("tool:{WRITE}")
}

#[test]
fn round6_recorded_turn_passes_closed_audit() {
    RecordedTurn::read().audit().unwrap();
}

fn assert_intent_disagrees(
    source: &'static str,
    rows: impl FnOnce(&mut RecordedTurn) -> &mut String,
) {
    let mut turn = RecordedTurn::read();
    line_with(rows(&mut turn), find_intent, |row| {
        row["payload"]["event"]["operation"] = json!("tool:monitor");
    });
    assert_evidence_error(&turn, source, WRITE, Problem::ConflictingFacts);
}

#[test]
fn round6_stdout_tool_intent_cannot_name_another_tool() {
    assert_intent_disagrees("stdout", |turn| &mut turn.stdout);
}

#[test]
fn round6_session_tool_intent_cannot_name_another_tool() {
    assert_intent_disagrees("session log", |turn| &mut turn.session);
}

#[test]
fn round6_export_tool_intent_cannot_name_another_tool() {
    let mut turn = RecordedTurn::read();
    let row = turn
        .events()
        .iter_mut()
        .find(|row| find_intent(&row["envelope"]))
        .unwrap();
    row["envelope"]["payload"]["event"]["operation"] = json!("tool:monitor");
    assert_evidence_error(&turn, "export", WRITE, Problem::ConflictingFacts);
}

#[test]
fn round6_effect_started_must_name_the_committed_tool() {
    let is_write = |row: &Value| {
        row["payload_type"] == "tool_batch.effect.started"
            && row["payload"]["record"]["call_id"] == WRITE
    };
    let mut turn = RecordedTurn::read();
    line_with(&mut turn.session, is_write, |row| {
        row["payload"]["record"]["tool_name"] = json!("read_file");
    });
    assert_evidence_error(&turn, "session log", WRITE, Problem::ConflictingFacts);

    let mut turn = RecordedTurn::read();
    line_with(&mut turn.session, is_write, |row| {
        row["payload"]["record"]["parallel_profile"]["subject"] = json!("tool:read_file");
    });
    assert_evidence_error(&turn, "session log", WRITE, Problem::ConflictingFacts);
}

#[test]
fn round6_failure_cannot_accompany_exit_zero() {
    let mut turn = RecordedTurn::read();
    let mut id = String::new();
    line_with(
        &mut turn.stdout,
        |row| {
            row["payload_type"] == "tool.result"
                && row["payload"]["correlation_facts"]["tool_name"] == "bash"
        },
        |row| {
            id = row["payload"]["call_id"].as_str().unwrap().into();
            row["payload"]["correlation_facts"]["outcome"] = json!("failure");
        },
    );
    assert_evidence_error(&turn, "stdout", &id, Problem::ConflictingFacts);
}

#[test]
fn round6_export_result_must_name_the_committed_path() {
    fn write_result(turn: &mut RecordedTurn) -> &mut Value {
        turn.events()
            .iter_mut()
            .filter_map(|row| {
                row.pointer_mut("/envelope/payload/event/results")
                    .and_then(Value::as_array_mut)
            })
            .flatten()
            .find(|result| result["tool_call_id"] == WRITE)
            .unwrap()
    }
    let mut turn = RecordedTurn::read();
    write_result(&mut turn)["path"] = json!("other.txt");
    assert_evidence_error(&turn, "export", "path", Problem::UnknownMember);

    let mut text_turn = RecordedTurn::read();
    write_result(&mut text_turn)["text"] = json!("wrote 2 bytes to other.txt");
    assert!(matches!(text_turn.audit(), Err(Error::SessionLog)));
}

fn artifact(turn: &mut RecordedTurn) -> &mut Value {
    turn.events()
        .iter_mut()
        .find_map(|row| row.pointer_mut("/envelope/payload/event/output_ref"))
        .unwrap()
}

#[test]
fn round6_export_artifact_id_and_uri_must_name_the_same_call() {
    let mut turn = RecordedTurn::read();
    let output = artifact(&mut turn);
    let id = output["id"].as_str().unwrap();
    output["id"] = json!(id.replace(WRITE, "call_wrong"));
    assert_evidence_error(&turn, "export", WRITE, Problem::ConflictingIds);
}

#[test]
fn round6_artifact_path_must_match_its_local_uri() {
    fn change_path(rows: &mut String) {
        line_with(
            rows,
            |row| row["payload"]["event"]["kind"] == "tool_output_ref",
            |row| {
                row["payload"]["event"]["output_ref"]["path"] = json!("other.txt");
            },
        );
    }
    let mut turn = RecordedTurn::read();
    change_path(&mut turn.stdout);
    change_path(&mut turn.session);
    artifact(&mut turn)["path"] = json!("other.txt");
    assert_evidence_error(&turn, "stdout", "other.txt", Problem::ArtifactPath);
}

#[test]
fn round6_gate_allow_for_an_orphan_refuses() {
    let mut turn = RecordedTurn::read();
    turn.decisions.push('\n');
    turn.decisions.push_str(&synth_decision(
        UPDATED_SESSION,
        "call_orphan",
        "bash",
        Some("ls -1"),
        "allow",
    ));
    assert_evidence_error(&turn, "decision log", "call_orphan", Problem::Uncommitted);
}

pub(super) fn edit_committed_call(
    turn: &mut RecordedTurn,
    call_id: &str,
    edit: impl Fn(&mut Value),
) {
    let apply = |row: &mut Value| {
        if let Some(calls) = row
            .pointer_mut("/payload/event/tool_calls")
            .and_then(Value::as_array_mut)
        {
            for call in calls.iter_mut().filter(|call| call["call_id"] == call_id) {
                edit(call);
            }
        }
    };
    line_with(
        &mut turn.session,
        |row| {
            row["payload"]["event"]["tool_calls"]
                .as_array()
                .is_some_and(|calls| calls.iter().any(|call| call["call_id"] == call_id))
        },
        apply,
    );
    for envelope in turn
        .events()
        .iter_mut()
        .filter_map(|row| row.get_mut("envelope"))
    {
        apply(envelope);
    }
}

fn rename_blocked_call_to_monitor(turn: &mut RecordedTurn) -> (&'static str, &'static str) {
    rename_blocked_call(turn, "monitor")
}

/// Give the recorded blocked `date` call another tool's name in every source.
pub(super) fn rename_blocked_call(
    turn: &mut RecordedTurn,
    tool: &str,
) -> (&'static str, &'static str) {
    const DATE_CALL: &str = "call_01a26cb146f975bd863c04e6b72251e9";
    const DATE_TASK: &str = "01a26cb1-4c69-73c0-becb-bd27526922fc";
    let rename_proposed = |row: &mut Value| {
        if row["payload"]["event"]["kind"] == "proposed"
            && row["payload"]["event"]["task_id"] == DATE_TASK
        {
            row["payload"]["event"]["task_kind"] = json!(format!("tool.{tool}"));
        }
    };
    edit_committed_call(turn, DATE_CALL, |call| call["name"] = json!(tool));
    turn.edit_rows(rename_proposed);
    line_with(
        &mut turn.decisions,
        |row| row["call"] == DATE_CALL,
        |row| row["tool"] = json!(tool),
    );
    (DATE_CALL, DATE_TASK)
}

#[test]
fn round7_denied_unadmitted_tool_without_ran_rows_allows_turn() {
    let mut turn = RecordedTurn::read();
    rename_blocked_call_to_monitor(&mut turn);
    turn.audit().unwrap();
}

#[test]
fn round7_unadmitted_tool_with_output_success_or_ran_row_refuses() {
    let session = UPDATED_SESSION.parse().unwrap();

    // (a) Denied unadmitted tool with a task.lifecycle.output row refuses.
    let mut with_output = RecordedTurn::read();
    let (call_id, task_id) = rename_blocked_call_to_monitor(&mut with_output);
    with_output.stdout.push_str(&envelope(
        session,
        "task.lifecycle.output",
        json!({
            "kind": "task_lifecycle",
            "command_id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0",
            "task_id": task_id,
            "run_stream": {"id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0", "kind": "run"},
            "task_stream": {"id": task_id, "kind": "task"},
            "event": {
                "kind": "output",
                "task_id": task_id,
                "final_result": true,
                "chunk": json!({"chunk_id": "ch1", "command": "date", "description": "d", "exit_code": 0, "original_output_bytes": 0, "original_output_tokens": 0, "output": "", "terminal_status": "completed", "truncated": false}).to_string(),
            }
        }),
    ));
    assert_evidence_error(&with_output, "stdout", call_id, Problem::ConflictingFacts);

    // (b) Denied unadmitted tool with a task.lifecycle.completed (success) row refuses.
    let mut with_completed = RecordedTurn::read();
    let (call_id, task_id) = rename_blocked_call_to_monitor(&mut with_completed);
    with_completed.stdout.push_str(&envelope(
        session,
        "task.lifecycle.completed",
        json!({
            "kind": "task_lifecycle",
            "command_id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0",
            "task_id": task_id,
            "run_stream": {"id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0", "kind": "run"},
            "task_stream": {"id": task_id, "kind": "task"},
            "event": {"kind": "completed", "task_id": task_id}
        }),
    ));
    assert_evidence_error(
        &with_completed,
        "stdout",
        call_id,
        Problem::ConflictingFacts,
    );

    // (c) Denied unadmitted tool with a ran-shaped task.lifecycle.started row refuses.
    let mut with_started = RecordedTurn::read();
    let (call_id, task_id) = rename_blocked_call_to_monitor(&mut with_started);
    with_started.stdout.push_str(&envelope(
        session,
        "task.lifecycle.started",
        json!({
            "kind": "task_lifecycle",
            "command_id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0",
            "task_id": task_id,
            "run_stream": {"id": "01a26cb1-21b6-7303-bd90-5c52e82ef4a0", "kind": "run"},
            "task_stream": {"id": task_id, "kind": "task"},
            "event": {"kind": "started", "task_id": task_id, "span_id": "abcd"}
        }),
    ));
    assert_evidence_error(&with_started, "stdout", call_id, Problem::ConflictingFacts);
}

#[test]
fn round6_unknown_call_member_refuses() {
    let mut turn = RecordedTurn::read();
    line_with(&mut turn.stdout, find_intent, |row| {
        row["payload"]["event"]["extra"] = json!("unexpected");
    });
    assert_evidence_error(&turn, "stdout", "extra", Problem::UnknownMember);
}

#[test]
fn round6_unknown_row_with_nested_call_id_refuses() {
    let mut turn = RecordedTurn::read();
    turn.stdout.push_str(&envelope(
        UPDATED_SESSION.parse().unwrap(),
        "tool.future",
        json!({
            "extra": [{"tool_use_id": WRITE}]
        }),
    ));
    assert_evidence_error(&turn, "stdout", "tool.future", Problem::UnknownRow);
}

#[test]
fn round6_missing_effect_call_id_refuses() {
    let mut turn = RecordedTurn::read();
    line_with(
        &mut turn.session,
        |row| row["payload_type"] == "tool_batch.effect.started",
        |row| {
            row["payload"]["record"]
                .as_object_mut()
                .unwrap()
                .remove("call_id");
        },
    );
    assert_evidence_error(
        &turn,
        "session log",
        "tool_batch.effect.started",
        Problem::MissingId,
    );
}

#[test]
fn round6_null_optional_result_facts_refuse_and_empty_workspace_row_refuses() {
    let mut turn = RecordedTurn::read();
    turn.stdout.push_str(&envelope(
        UPDATED_SESSION.parse().unwrap(),
        "session.workspace_branch.observed",
        json!({"record": {}}),
    ));
    assert_evidence_error(
        &turn,
        "stdout",
        "session.workspace_branch.observed",
        Problem::UnknownRow,
    );

    let mut null_facts = RecordedTurn::read();
    line_with(
        &mut null_facts.stdout,
        |row| row["payload_type"] == "tool.result" && row["payload"]["correlation_facts"].is_null(),
        |row| row["payload"]["correlation_facts"] = Value::Null,
    );
    assert!(matches!(null_facts.audit(), Err(Error::Row(_))));
}

#[test]
fn round6_call_ids_cannot_be_hidden_in_metadata() {
    let mut turn = RecordedTurn::read();
    line_with(
        &mut turn.stdout,
        |row| row["payload"]["call_id"] == WRITE,
        |row| {
            row["id"] = json!("tool_patch-task-call_hidden");
        },
    );
    assert_evidence_error(&turn, "stdout", "id", Problem::UnknownMember);

    let mut turn = RecordedTurn::read();
    line_with(
        &mut turn.stdout,
        |row| row["payload"]["call_id"] == WRITE,
        |row| {
            row["sequence"] = json!({"tool_use_id": WRITE});
        },
    );
    assert_evidence_error(&turn, "stdout", "sequence", Problem::UnknownMember);
}

#[test]
fn round6_export_annotations_cannot_carry_call_ids() {
    let mut turn = RecordedTurn::read();
    turn.export["call_id"] = json!(WRITE);
    assert_evidence_error(&turn, "export", "call_id", Problem::OutsideEnvelope);

    let mut turn = RecordedTurn::read();
    turn.events()[0]["derived"]["tool_use_id"] = json!(WRITE);
    assert_evidence_error(&turn, "export", "derived", Problem::OutsideEnvelope);
}

#[test]
fn round6_read_result_path_is_compared_to_the_committed_path() {
    let (id, evidence) = recorded_tool(&recording("cap-perm-nosandbox-never.ndjson"), "read_file");
    compare_tool_input(
        &evidence,
        &id,
        "read_file",
        json!({"path": "/etc/hostname"}),
    )
    .unwrap();
    assert!(matches!(
        compare_tool_input(&evidence, &id, "read_file", json!({"path": "/etc/hosts"})),
        Err(Error::CallEvidence { problem: Problem::ConflictingFacts, subject, .. }) if subject == id
    ));
}

#[test]
fn round6_stdout_edit_path_must_match_the_committed_path() {
    let mut turn = RecordedTurn::read();
    let mut committed = String::new();
    line_with(
        &mut turn.stdout,
        |row| row["payload"]["call_id"] == WRITE,
        |row| {
            let written = row["payload"]["text"].as_str().unwrap();
            committed = written.split_once(" bytes to ").unwrap().1.into();
            row["payload"]["edit_facts"]["path"] = json!("other.txt");
        },
    );
    let (id, evidence) = recorded_tool(&turn.stdout, "write_file");
    assert!(matches!(
        compare_tool_input(&evidence, &id, "write_file", json!({"content": "hi", "path": committed})),
        Err(Error::CallEvidence { problem: Problem::ConflictingFacts, subject, .. }) if subject == id
    ));
}

#[test]
fn round6_shell_command_must_match_arguments_and_gate_allow() {
    let mut turn = RecordedTurn::read();
    let (id, evidence) = recorded_tool(&turn.stdout, "bash");
    assert!(matches!(
        compare_tool_input(&evidence, &id, "bash", json!({"command": "date"})),
        Err(Error::CallEvidence { problem: Problem::ConflictingFacts, subject, .. }) if subject == id
    ));

    line_with(
        &mut turn.decisions,
        |row| row["call"] == id,
        |row| {
            row["command"] = json!("date");
        },
    );
    let label = format!("ls -1 ({id})");
    assert!(matches!(turn.audit(), Err(Error::Unaudited(actual)) if actual == label));
}

fn recorded_tool(rows: &str, name: &str) -> (String, Evidence) {
    let rows: Vec<Value> = rows
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let result = rows
        .iter()
        .find(|row| row["payload"]["correlation_facts"]["tool_name"] == name)
        .unwrap();
    let id = result["payload"]["call_id"].as_str().unwrap();
    let scheduled = rows
        .iter()
        .find(|row| row["payload"]["event"]["idempotency_key"] == format!("tool:{id}"))
        .unwrap();
    let mut evidence = Evidence::default();
    for row in rows.iter().filter(|row| {
        std::ptr::eq(*row, result) || row["payload"]["task_id"] == scheduled["payload"]["task_id"]
    }) {
        evidence.record(row, JsonSource::Stream).unwrap();
    }
    (id.into(), evidence)
}

fn compare_tool_input(
    evidence: &Evidence,
    id: &str,
    name: &str,
    input: Value,
) -> Result<(), Error> {
    let mut story = Story::in_workspace(None);
    story.commit(id, name, Some(serde_json::from_value(input).unwrap()));
    verify_all(
        &[(JsonSource::Stream, evidence)],
        &|seen| seen == id,
        &|_| false,
        &mut story,
    )
}

#[test]
fn round6_nonzero_shell_exit_contradicts_success() {
    fn change_exit(result: &mut Value) {
        let mut text: Value = serde_json::from_str(result["text"].as_str().unwrap()).unwrap();
        assert_eq!(text["exit_code"], 0);
        text["exit_code"] = json!(7);
        result["text"] = json!(text.to_string());
    }

    let mut turn = RecordedTurn::read();
    let mut id = String::new();
    line_with(
        &mut turn.stdout,
        |row| row["payload"]["correlation_facts"]["tool_name"] == "bash",
        |row| {
            id = row["payload"]["call_id"].as_str().unwrap().into();
            change_exit(&mut row["payload"]);
        },
    );
    fn matching_result<'a>(row: &'a mut Value, id: &str) -> Option<&'a mut Value> {
        row.pointer_mut("/payload/event/results")
            .and_then(Value::as_array_mut)
            .and_then(|results| {
                results
                    .iter_mut()
                    .find(|result| result["tool_call_id"] == id)
            })
    }
    line_with(
        &mut turn.session,
        |row| {
            row["payload"]["event"]["results"]
                .as_array()
                .is_some_and(|results| results.iter().any(|result| result["tool_call_id"] == id))
        },
        |row| change_exit(matching_result(row, &id).unwrap()),
    );
    let result = turn
        .events()
        .iter_mut()
        .filter_map(|row| row.get_mut("envelope"))
        .find_map(|row| matching_result(row, &id))
        .unwrap();
    change_exit(result);
    assert_evidence_error(&turn, "stdout", &id, Problem::ConflictingFacts);
}

#[test]
fn round6_unknown_result_outcome_refuses() {
    let mut turn = RecordedTurn::read();
    line_with(
        &mut turn.stdout,
        |row| row["payload"]["call_id"] == WRITE,
        |row| {
            row["payload"]["correlation_facts"]["outcome"] = json!("unknown");
        },
    );
    assert!(matches!(turn.audit(), Err(Error::Row(_))));
}

fn response_indices(turn: &mut RecordedTurn) -> Vec<usize> {
    turn.events()
        .iter()
        .enumerate()
        .filter_map(|(i, row)| {
            (row["envelope"]["payload"]["event"]["kind"] == "model_response_created").then_some(i)
        })
        .collect()
}

#[test]
fn round6_response_id_cannot_identify_two_steps() {
    let mut turn = RecordedTurn::read();
    let ids = response_indices(&mut turn);
    let response_path = "/envelope/payload/event/response_id";
    let first = turn.events()[ids[0]]
        .pointer(response_path)
        .unwrap()
        .to_string();
    let second = turn.events()[ids[1]]
        .pointer(response_path)
        .unwrap()
        .to_string();
    // Update the second step's created, committed and producer rows together.
    turn.export = serde_json::from_str(&turn.export.to_string().replace(&second, &first)).unwrap();
    assert!(matches!(turn.verify_export(), Err(Error::Export)));
}

#[test]
fn round6_fresh_ids_cannot_put_a_copied_completion_in_another_step() {
    let mut turn = RecordedTurn::read();
    let indices = turn
        .events()
        .iter()
        .enumerate()
        .filter_map(|(i, row)| {
            (row["envelope"]["payload"]["event"]["kind"] == "model_completed").then_some(i)
        })
        .collect::<Vec<_>>();
    let mut copy = turn.events()[indices[0]].clone();
    copy["envelope"]["id"] = json!(Uuid::nil().to_string());
    copy["envelope"]["payload"]["source_run_record_id"] = json!(Uuid::nil().to_string());
    turn.events()[indices[1]] = copy;
    assert!(matches!(turn.verify_export(), Err(Error::Export)));
}

#[test]
fn round6_a_response_without_its_own_model_does_not_count() {
    fn remove_models(value: &mut Value) {
        match value {
            Value::Object(object) => {
                object.remove("model");
                object.remove("model_id");
                object.values_mut().for_each(remove_models);
            }
            Value::Array(values) => values.iter_mut().for_each(remove_models),
            _ => {}
        }
    }
    let mut turn = RecordedTurn::read();
    let ids = response_indices(&mut turn);
    let mut completion_only = RecordedTurn::read();
    for row in &mut completion_only.events()[ids[0]..ids[1]] {
        if row["envelope"]["payload"]["event"]["kind"] != "model_completed" {
            remove_models(row);
        }
    }
    assert_eq!(
        completion_only
            .verify_export()
            .unwrap()
            .step_count()
            .unwrap(),
        7
    );

    turn.events()[ids[0]..ids[1]]
        .iter_mut()
        .for_each(remove_models);
    assert!(matches!(turn.verify_export(), Err(Error::Export)));
}

#[test]
fn round6_completed_step_requires_a_response_id() {
    let mut turn = RecordedTurn::read();
    let ids = response_indices(&mut turn);
    turn.events()[ids[0]]["envelope"]["payload"]["event"]
        .as_object_mut()
        .unwrap()
        .remove("response_id");
    assert!(matches!(turn.verify_export(), Err(Error::Export)));
}

#[test]
fn round6_producer_status_must_name_the_open_response() {
    let mut turn = RecordedTurn::read();
    let facet = turn
        .events()
        .iter_mut()
        .filter_map(|row| {
            row.pointer_mut("/envelope/payload/event/details/facets")
                .and_then(Value::as_array_mut)
        })
        .flatten()
        .find(|facet| facet["kind"] == "producer" && facet["detail"]["response_id"].is_string())
        .unwrap();
    facet["detail"]["response_id"] = json!("different-response");
    assert!(matches!(turn.verify_export(), Err(Error::Export)));
}

#[test]
fn round6_unfinished_response_cannot_disappear_from_the_count() {
    let mut turn = RecordedTurn::read();
    let last = turn
        .events()
        .iter()
        .rposition(|row| row["envelope"]["payload"]["event"]["kind"] == "model_completed")
        .unwrap();
    turn.events().remove(last);
    assert!(matches!(
        proof::verify_export(
            &mut turn.export.to_string().as_bytes(),
            UPDATED_SESSION.parse().unwrap(),
            PIN,
            6
        ),
        Err(Error::Export)
    ));
}

#[test]
fn round6_session_and_export_must_name_the_same_responses() {
    let mut turn = RecordedTurn::read();
    let first = response_indices(&mut turn)[0];
    let id = turn.events()[first]["envelope"]["payload"]["event"]["response_id"]
        .as_str()
        .unwrap()
        .to_owned();
    turn.export =
        serde_json::from_str(&turn.export.to_string().replace(&id, "resp_replacement")).unwrap();
    assert_eq!(turn.verify_export().unwrap().step_count().unwrap(), 7);
    assert!(matches!(turn.audit(), Err(Error::SessionLog)));
}

#[test]
fn round6_a_tool_only_export_cannot_prove_a_turn() {
    let mut turn = RecordedTurn::read();
    turn.events().retain(|row| {
        let event = &row["envelope"]["payload"]["event"];
        !matches!(
            event["kind"].as_str(),
            Some("model_response_created" | "model_completed")
        ) && event["details"]["phase"] != "stream_succeeded"
    });
    let session = UPDATED_SESSION.parse().unwrap();
    assert!(matches!(
        proof::verify_export(&mut turn.export.to_string().as_bytes(), session, PIN, 0),
        Err(Error::Export)
    ));
}

#[test]
fn round6_display_label_is_a_model_claim() {
    let mut invalid = RecordedTurn::read();
    line_with(
        &mut invalid.stdout,
        |row| row["payload_type"] == "run.model.configured",
        |row| row["payload"]["display_label"] = Value::Null,
    );
    assert!(matches!(invalid.audit(), Err(Error::UncheckedModel(key)) if key == "display_label"));

    let mut turn = RecordedTurn::read();
    line_with(
        &mut turn.stdout,
        |row| row["payload_type"] == "run.model.configured",
        |row| {
            row["payload"]["display_label"] = json!("muse-ember-1.1");
        },
    );
    assert!(matches!(
        turn.audit(),
        Err(Error::Label { expected, served }) if expected == PIN && served == "muse-ember-1.1"
    ));
}
