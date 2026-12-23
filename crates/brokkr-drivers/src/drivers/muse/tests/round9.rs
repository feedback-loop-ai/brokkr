use std::io::Cursor;

use serde_json::{json, Value};
use uuid::Uuid;

use super::super::calls::{Evidence, Problem};
use super::super::gate;
use super::super::wire::JsonSource;
use super::super::Error;
use super::round6::{assert_evidence_error, line_with, RecordedTurn};
use super::round8::{first_allowed_hook, rewrite_ls1_result_in_turn};
use super::{recording, PIN, UPDATED_SESSION};

const LS1_CALL: &str = "call_01a26cb139a3746bb6a143b167ebcf85";
const LS1_TASK: &str = "01a26cb1-3e0b-79e3-8f50-a143f9ae3a2a";
const WRITE_CALL: &str = "call_01a26cb1867b71a1bb0622e43bb938d6";

fn first_hook() -> Value {
    let raw = recording("seat-hook-gate-updated.gate.txt");
    serde_json::from_str(raw.lines().next().unwrap()).unwrap()
}

fn write_hook() -> Value {
    let raw = recording("seat-hook-gate-updated.gate.txt");
    raw.lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|v| v["tool_name"] == "write_file")
        .unwrap()
}

fn run_hook(hook: &Value) -> Value {
    let temp = tempfile::NamedTempFile::new().unwrap();
    let grants = vec!["ls".to_string()];
    let mut out = Vec::new();
    let encoded = hook.to_string();
    gate::run(
        temp.path(),
        &grants,
        &mut Cursor::new(encoded.as_bytes()),
        &mut out,
    )
    .unwrap();
    serde_json::from_slice(&out).unwrap()
}

#[test]
fn round9_c1_deleting_exit_code_from_every_source_refuses() {
    let mut turn = RecordedTurn::read();
    rewrite_ls1_result_in_turn(&mut turn, None, |parsed| {
        parsed.as_object_mut().unwrap().remove("exit_code");
    });
    assert!(
        matches!(turn.audit(), Err(Error::Row)),
        "deleting required exit_code from every source must refuse in production"
    );

    // Deleting required exit_code from hook_run_terminal also refuses.
    let mut hook_missing_exit = RecordedTurn::read();
    line_with(&mut hook_missing_exit.session, first_allowed_hook, |row| {
        row["payload"]["event"]
            .as_object_mut()
            .unwrap()
            .remove("exit_code");
    });
    assert!(matches!(hook_missing_exit.audit(), Err(Error::SessionLog)));
}

#[test]
fn round9_c1_profile_id_boolean_refuses_in_every_source() {
    // 1. stdout run.model.configured
    let mut stdout_bad = RecordedTurn::read();
    line_with(
        &mut stdout_bad.stdout,
        |row| row["payload_type"] == "run.model.configured",
        |row| row["payload"]["profile_id"] = json!(true),
    );
    assert!(matches!(stdout_bad.audit(), Err(Error::Row)));

    // 2. session log run.model.configured
    let mut session_bad = RecordedTurn::read();
    line_with(
        &mut session_bad.session,
        |row| row["payload_type"] == "run.model.configured",
        |row| row["payload"]["record"]["profile_id"] = json!(true),
    );
    assert!(matches!(session_bad.audit(), Err(Error::SessionLog)));

    // 3. export run.model.configured
    let mut export_bad = RecordedTurn::read();
    let row = export_bad
        .events()
        .iter_mut()
        .find(|ev| ev["envelope"]["payload_type"] == "run.model.configured")
        .unwrap();
    row["envelope"]["payload"]["record"]["profile_id"] = json!(true);
    assert!(matches!(export_bad.audit(), Err(Error::Export)));
}

#[test]
fn round9_c1_transcript_path_removed_and_write_file_path_removed_refuse() {
    // 1. Removing required `transcript_path` from hook input denies at the gate.
    let mut missing_tp = first_hook();
    missing_tp
        .as_object_mut()
        .unwrap()
        .remove("transcript_path");
    let reply = run_hook(&missing_tp);
    assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny");

    let mut wrong_tp = first_hook();
    wrong_tp["transcript_path"] = json!("/tmp/t");
    let reply = run_hook(&wrong_tp);
    assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny");

    // 2. Removing required `path` from write_file denies at the gate.
    let mut wf_no_path = write_hook();
    wf_no_path["tool_input"]
        .as_object_mut()
        .unwrap()
        .remove("path");
    let reply = run_hook(&wf_no_path);
    assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny");

    // 3. Removing required `path` from committed write_file args refuses in audit.
    let mut turn = RecordedTurn::read();
    let strip_wf_committed_path = |row: &mut Value| {
        for call in row["payload"]["event"]["tool_calls"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            if call["call_id"] == WRITE_CALL {
                let mut args: Value = serde_json::from_str(call["args"].as_str().unwrap()).unwrap();
                args.as_object_mut().unwrap().remove("path");
                call["args"] = json!(args.to_string());
            }
        }
    };
    let is_wf_committed = |row: &Value| {
        row["payload_type"] == "runtime.session"
            && row["payload"]["event"]["kind"] == "assistant_tool_calls_committed"
            && row["payload"]["event"]["tool_calls"]
                .as_array()
                .is_some_and(|calls| calls.iter().any(|c| c["call_id"] == WRITE_CALL))
    };
    line_with(&mut turn.session, is_wf_committed, strip_wf_committed_path);
    let export_committed = turn
        .events()
        .iter_mut()
        .find(|ev| is_wf_committed(&ev["envelope"]))
        .unwrap();
    strip_wf_committed_path(&mut export_committed["envelope"]);
    assert!(
        matches!(turn.audit(), Err(Error::Unaudited(ref label)) if label.contains(WRITE_CALL)),
        "write_file with required `path` removed must refuse in audit"
    );
}

#[test]
fn round9_c1_export_doc_session_end_and_gap_wrappers_enforced_in_production() {
    // 1. Bad type on session.end refuses in session log.
    let mut bad_end = RecordedTurn::read();
    line_with(
        &mut bad_end.session,
        |row| row["payload_type"] == "session.end",
        |row| row["payload"]["record"]["uptime_ms"] = json!("fast"),
    );
    assert!(matches!(bad_end.audit(), Err(Error::SessionLog)));

    // 2. Non-empty EmptyList in export session.accepted_spawns refuses.
    let mut non_empty = RecordedTurn::read();
    non_empty.export["sessions"][0]["accepted_spawns"] = json!(["unexpected"]);
    assert!(matches!(non_empty.audit(), Err(Error::Export)));

    // 3. Unknown non-envelope line in session log refuses.
    let mut ev = Evidence::default();
    assert!(matches!(
        ev.record(&json!({"mystery": 1}), JsonSource::SessionLog),
        Err(Error::SessionLog)
    ));

    // 4. Unknown export event kind refuses in Evidence::exported.
    assert!(matches!(
        Evidence::exported(&json!({"kind": "mystery"})),
        Err(Error::Export)
    ));

    // 5. Ignored row carrying a call_id refuses with Problem::UnknownRow.
    let mut bad_ignored = RecordedTurn::read();
    line_with(
        &mut bad_ignored.stdout,
        |row| row["payload_type"] == "run.model.configured",
        |row| row["payload"]["call_id"] = json!(LS1_CALL),
    );
    assert_evidence_error(
        &bad_ignored,
        "stdout",
        "run.model.configured",
        Problem::UnknownRow,
    );

    // 6. Decision log missing required `path` field refuses in production.
    let mut dec_ev = Evidence::default();
    let no_path = json!({
        "session": UPDATED_SESSION,
        "call": LS1_CALL,
        "tool": "bash",
        "command": "ls -1",
        "decision": "allow"
    })
    .to_string();
    assert!(matches!(
        dec_ev.decision(no_path.as_bytes(), PIN),
        Err(Error::DecisionLog)
    ));
}

#[test]
fn round9_c3_stdout_task_facts_resolve_through_unified_binding_graph() {
    // Strip all stdout binding rows for LS1_TASK (started with background_target,
    // scheduled and side_effect_intent with tool: idempotency_key) while keeping
    // stdout's task.lifecycle.proposed, output, and completed rows.
    let strip_stdout_bindings = |stdout: &str| -> String {
        stdout
            .lines()
            .filter(|line| {
                let row: Value = serde_json::from_str(line).unwrap();
                let tag = row["payload_type"].as_str().unwrap_or_default();
                let tid = row["payload"]["task_id"].as_str();
                !(tid == Some(LS1_TASK)
                    && matches!(
                        tag,
                        "task.lifecycle.started"
                            | "task.lifecycle.scheduled"
                            | "task.lifecycle.side_effect_intent"
                    ))
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 1. Session log and export bind LS1_TASK -> LS1_CALL; stdout's task facts agree -> answers.
    let mut agreeing = RecordedTurn::read();
    agreeing.stdout = strip_stdout_bindings(&agreeing.stdout);
    agreeing
        .audit()
        .expect("task bound in durable sources must resolve stdout task rows and pass");

    // 2. Same stripped stdout, but stdout's task.lifecycle.output chunk disagrees -> refuses!
    let mut disagreeing = RecordedTurn::read();
    disagreeing.stdout = strip_stdout_bindings(&disagreeing.stdout);
    line_with(
        &mut disagreeing.stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.output" && row["payload"]["task_id"] == LS1_TASK
        },
        |row| {
            let mut chunk: Value =
                serde_json::from_str(row["payload"]["event"]["chunk"].as_str().unwrap()).unwrap();
            chunk["command"] = json!("date");
            row["payload"]["event"]["chunk"] = json!(chunk.to_string());
        },
    );
    assert_evidence_error(&disagreeing, "stdout", LS1_CALL, Problem::ConflictingFacts);
}

fn verify_with_failed_task(first_row: String, call_id: &str, reason: &str) -> Result<(), Error> {
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    let mut ev = Evidence::default();
    let failed_row = super::envelope(
        session,
        "task.lifecycle.failed",
        json!({
            "command_id": UPDATED_SESSION,
            "kind": "task_lifecycle",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "task_id": LS1_TASK,
            "task_stream": {"id": LS1_TASK, "kind": "task"},
            "event": {"kind": "failed", "reason": reason, "task_id": LS1_TASK}
        }),
    );
    let sched_row = super::envelope(
        session,
        "task.lifecycle.scheduled",
        json!({
            "command_id": UPDATED_SESSION,
            "kind": "task_lifecycle",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "task_id": LS1_TASK,
            "task_stream": {"id": LS1_TASK, "kind": "task"},
            "event": {"kind": "scheduled", "task_id": LS1_TASK, "idempotency_key": format!("tool:{call_id}")}
        }),
    );
    for raw in [first_row, failed_row, sched_row] {
        let v: Value = serde_json::from_str(&raw).unwrap();
        ev.record(&v, JsonSource::Stream).unwrap();
    }
    let mut story = super::super::calls::Story::default();
    super::super::calls::verify_all(
        &[(JsonSource::Stream, &ev)],
        &|_| true,
        &|_| false,
        &mut story,
    )
}

#[test]
fn round9_c2_task_failed_beside_exit_zero_or_completed_refuses() {
    // Standalone task.lifecycle.failed with exit 0 refuses even without a correlation outcome.
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    let output_row = super::envelope(
        session,
        "task.lifecycle.output",
        json!({
            "command_id": UPDATED_SESSION,
            "kind": "task_lifecycle",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "task_id": LS1_TASK,
            "task_stream": {"id": LS1_TASK, "kind": "task"},
            "event": {
                "kind": "output",
                "task_id": LS1_TASK,
                "final_result": true,
                "chunk": json!({
                    "chunk_id": "ch1",
                    "command": "ls -1",
                    "description": "list",
                    "exit_code": 0,
                    "original_output_bytes": 0,
                    "original_output_tokens": 0,
                    "output": "",
                    "terminal_status": "completed",
                    "truncated": false
                }).to_string()
            }
        }),
    );
    assert!(matches!(
        verify_with_failed_task(output_row, LS1_CALL, "failed"),
        Err(Error::CallEvidence {
            problem: Problem::ConflictingFacts,
            ..
        })
    ));
}

#[test]
fn round9_c1_wrapper_body_and_call_id_invariants_hold() {
    use super::super::calls::schema::{self, Field, Shape};

    fn check_shape(shape: &Shape, has_req_id: bool, has_req_task: bool) {
        let req_id = has_req_id
            || shape
                .members
                .iter()
                .any(|m| m.required && matches!(m.role, Field::Id));
        let req_task = has_req_task
            || shape
                .members
                .iter()
                .any(|m| m.required && matches!(m.role, Field::TaskId));
        for m in shape.members {
            match m.role {
                Field::Args | Field::ResultText => {
                    assert!(req_id, "shape with {} must require Field::Id", m.key);
                }
                Field::OutputChunk
                | Field::TaskKind
                | Field::IdempotencyKey
                | Field::Phase
                | Field::FailureReason => {
                    assert!(req_task, "shape with {} must require Field::TaskId", m.key);
                }
                Field::Object(child) | Field::Settled(child) | Field::List(child) => {
                    check_shape(child, req_id, req_task);
                }
                Field::ObjectOrList(a, b) => {
                    check_shape(a, req_id, req_task);
                    check_shape(b, req_id, req_task);
                }
                _ => {}
            }
        }
    }

    for spec in schema::all_rows() {
        check_shape(spec.shape, false, false);
    }
    for (shape, body) in [
        (&schema::ENVELOPE, "payload"),
        (&schema::DURABLE_RUN, "event"),
        (&schema::DURABLE_TASK, "event"),
        (&schema::DURABLE_EVENT, "event"),
        (&schema::DURABLE_RECORD, "record"),
        (&schema::SESSION_TASK, "event"),
        (&schema::EXPORT_DOC, "events"),
        (&schema::EXPORT_RECORD, "envelope"),
        (&schema::EXPORT_RETAINED, "envelope"),
    ] {
        assert!(
            shape.members.iter().any(|m| m.key == body),
            "wrapper must declare body member {body}"
        );
    }
}

#[test]
fn round9_c1_wrapper_body_and_step_edge_cases_refuse() {
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    let mut bad_body: Value =
        serde_json::from_str(&super::envelope(session, "run.model.configured", json!({}))).unwrap();
    bad_body["payload"] = json!("not-an-object");
    let mut ev = Evidence::default();
    assert!(matches!(
        ev.record(&bad_body, JsonSource::Stream),
        Err(Error::Row)
    ));

    let mut task_on_ignored = RecordedTurn::read();
    line_with(
        &mut task_on_ignored.stdout,
        |row| row["payload_type"] == "run.model.configured",
        |row| {
            row["payload"]["task_id"] = json!(LS1_TASK);
        },
    );
    assert!(matches!(
        task_on_ignored.audit(),
        Err(Error::CallEvidence {
            problem: Problem::UnknownRow,
            ..
        })
    ));

    let mut bad_uuid = RecordedTurn::read();
    line_with(
        &mut bad_uuid.session,
        |row| row.get("payload_type").and_then(Value::as_str).is_some(),
        |row| {
            row["stream"]["id"] = json!("not-a-uuid");
        },
    );
    assert!(matches!(bad_uuid.audit(), Err(Error::SessionLog)));

    let mut bad_gap = RecordedTurn::read();
    line_with(
        &mut bad_gap.session,
        |row| row.get("retained_marker").is_some(),
        |row| {
            row["retained_marker"] = json!("truncated");
        },
    );
    assert!(matches!(bad_gap.audit(), Err(Error::SessionLog)));

    let mut steps = super::super::steps::Steps::default();
    let open: Value = serde_json::from_str(&super::envelope(
        session,
        "runtime.session",
        json!({
            "kind": "run",
            "run_id": UPDATED_SESSION,
            "source_run_record_id": "s1",
            "source_run_record_sequence": 1,
            "event": {"kind": "model_response_created", "response_id": "resp_1"}
        }),
    ))
    .unwrap();
    let close: Value = serde_json::from_str(&super::envelope(
        session,
        "runtime.session",
        json!({
            "kind": "run",
            "run_id": UPDATED_SESSION,
            "source_run_record_id": "s2",
            "source_run_record_sequence": 2,
            "event": {"kind": "model_completed"}
        }),
    ))
    .unwrap();
    steps.observe(&open, PIN, JsonSource::SessionLog).unwrap();
    assert!(matches!(
        steps.observe(&close, PIN, JsonSource::SessionLog),
        Err(Error::SessionLog)
    ));
}

#[test]
fn round9_c2_task_terminal_invariants_hold() {
    use super::super::calls::schema::{self, Field, OutcomeSite, Shape};

    fn collect_roles(shape: &Shape, out: &mut Vec<Field>) {
        for m in shape.members {
            out.push(m.role);
            match m.role {
                Field::Object(c) | Field::Settled(c) | Field::List(c) => collect_roles(c, out),
                Field::ObjectOrList(a, b) => {
                    collect_roles(a, out);
                    collect_roles(b, out);
                }
                _ => {}
            }
        }
    }

    for spec in schema::all_rows() {
        let mut roles = Vec::new();
        collect_roles(spec.shape, &mut roles);
        let has_terminal = roles.iter().any(|r| {
            matches!(
                r,
                Field::FixedTask(_) | Field::Settled(_) | Field::Outcome(OutcomeSite::Completed)
            )
        });
        assert!(
            !roles.iter().any(|r| matches!(r, Field::ExitCode)),
            "ExitCode must only live in RESULT_TEXT, not {}",
            spec.tag
        );
        if has_terminal {
            assert!(
                schema::is_ran_row(spec.tag, spec.event_kind),
                "TaskTerminal producer {}/{} must satisfy is_ran_row",
                spec.tag,
                spec.event_kind
            );
        }
    }
    assert!(schema::RESULT_TEXT
        .members
        .iter()
        .any(|m| m.required && matches!(m.role, Field::ExitCode)));
    assert!(schema::RESULT_TEXT
        .members
        .iter()
        .any(|m| m.required && matches!(m.role, Field::Outcome(OutcomeSite::Completed))));

    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    for (call_id, tool_name, correlation, text, should_pass) in [
        (
            WRITE_CALL,
            "write_file",
            "success",
            "wrote 1 bytes to a.txt",
            false,
        ),
        (
            LS1_CALL,
            "bash",
            "failure",
            "tool failed: environment failure: bubblewrap setup failed",
            true,
        ),
    ] {
        let result_row = super::envelope(
            session,
            "tool.result",
            json!({
                "call_id": call_id,
                "command_id": UPDATED_SESSION,
                "kind": "tool_result",
                "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
                "correlation_facts": {"tool_name": tool_name, "outcome": correlation},
                "text": text
            }),
        );
        let res = verify_with_failed_task(result_row, call_id, "environment failure");
        assert_eq!(
            res.is_ok(),
            should_pass,
            "correlation={correlation}: {res:?}"
        );
    }
}
