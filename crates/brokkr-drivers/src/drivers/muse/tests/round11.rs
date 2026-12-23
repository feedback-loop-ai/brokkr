use serde_json::{json, Value};

use super::super::calls::Problem;
use super::super::gate::{ToolSpec, ADMITTED_TOOLS};
use super::super::{pre_session_status, Error};
use super::round6::{line_with, RecordedTurn};
use super::round8::{check_tools_table_equals_recorded_schema, rewrite_ls1_result_in_turn};
use super::{envelope, folded, recording, PIN};

const LS1_TASK: &str = "01a26cb1-3e0b-79e3-8f50-a143f9ae3a2a";

fn is_ls1_output(row: &Value) -> bool {
    let ev = &row["payload"]["event"];
    ev["kind"] == "output" && ev["task_id"] == LS1_TASK
}

fn splice_after_model_proposal_in_400(injected: &Value) -> (super::super::fold::Fold, Error) {
    let base: Vec<Value> = recording("cap-provider-error-400.ndjson")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let stream_id = base[0]["stream"]["id"].clone();
    let mut row = injected.clone();
    row["stream"]["id"] = stream_id;
    let mut lines = Vec::with_capacity(base.len() + 1);
    for item in base {
        let after = item["payload_type"] == "task.lifecycle.proposed";
        lines.push(item.to_string());
        if after {
            lines.push(row.to_string());
        }
    }
    let fold = folded(&lines.join("\n"), PIN);
    let err = fold
        .answer(1, recording("cap-provider-error-400.stderr").as_bytes())
        .unwrap_err();
    (fold, err)
}

fn splice_before_400(prefix_rows: &[Value]) -> (super::super::fold::Fold, Error) {
    let base = recording("cap-provider-error-400.ndjson");
    let first: Value = serde_json::from_str(base.lines().next().unwrap()).unwrap();
    let stream_id = first["stream"]["id"].clone();
    let mut lines: Vec<String> = prefix_rows
        .iter()
        .cloned()
        .map(|mut row| {
            row["stream"]["id"] = stream_id.clone();
            row.to_string()
        })
        .collect();
    lines.push(base);
    let fold = folded(&lines.join("\n"), PIN);
    let err = fold
        .answer(1, recording("cap-provider-error-400.stderr").as_bytes())
        .unwrap_err();
    (fold, err)
}

fn assert_recorded_pre_work_refusals_stay_pre_session() {
    for (file, stderr_file, pin, expected_status) in [
        (
            "cap-provider-error-400.ndjson",
            "cap-provider-error-400.stderr",
            PIN,
            400,
        ),
        (
            "err-unknown-model.ndjson",
            "err-unknown-model.stderr",
            "no-such-model",
            404,
        ),
        (
            "live-05-spark-1.2-max.ndjson",
            "live-05-spark-1.2-max.stderr",
            "muse-spark-1.2",
            400,
        ),
    ] {
        let fold = folded(&recording(file), pin);
        assert!(!fold.worked, "{file} must leave worked false");
        let err = fold
            .answer(1, recording(stderr_file).as_bytes())
            .unwrap_err();
        assert!(matches!(err, Error::Provider { status, .. } if status == expected_status));
        assert_eq!(
            pre_session_status(&err, fold.worked),
            Some(Some(expected_status)),
            "{file} must stay a typed pre-session refusal"
        );
    }
}

#[test]
fn round11_f1_tool_task_rows_and_unknown_kinds_before_400_are_not_pre_session() {
    assert_recorded_pre_work_refusals_stay_pre_session();

    let updated: Vec<Value> = recording("seat-hook-gate-updated.stdout")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let ls1_linked = updated
        .iter()
        .find(|r| r["payload_type"] == "task.stream.linked" && r["payload"]["task_id"] == LS1_TASK)
        .unwrap()
        .clone();
    let ls1_proposed = updated
        .iter()
        .find(|r| {
            r["payload_type"] == "task.lifecycle.proposed" && r["payload"]["task_id"] == LS1_TASK
        })
        .unwrap()
        .clone();
    let ls1_accepted = updated
        .iter()
        .find(|r| {
            r["payload_type"] == "task.lifecycle.accepted" && r["payload"]["task_id"] == LS1_TASK
        })
        .unwrap()
        .clone();
    let tool_failed: Value = recording("cap-bash-default.ndjson")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["payload_type"] == "task.lifecycle.failed")
        .unwrap();
    let ls1_intent = updated
        .iter()
        .find(|r| {
            r["payload_type"] == "task.lifecycle.side_effect_intent"
                && r["payload"]["task_id"] == LS1_TASK
        })
        .unwrap()
        .clone();
    let ls1_started = updated
        .iter()
        .find(|r| {
            r["payload_type"] == "task.lifecycle.started" && r["payload"]["task_id"] == LS1_TASK
        })
        .unwrap()
        .clone();
    // write_file started row has span_id without background_target.
    let write_started = updated
        .iter()
        .find(|r| {
            r["payload_type"] == "task.lifecycle.started"
                && r["payload"]["event"]["background_target"].is_null()
                && !r["payload"]["event"]["span_id"].is_null()
        })
        .unwrap()
        .clone();

    // 2. Splicing tool task proposed, accepted, side_effect_intent, started (scheduled omitted)
    //    before the recorded 400 sets worked and suppresses pre-session refusal.
    let (fold, err) = splice_before_400(&[
        ls1_proposed.clone(),
        ls1_accepted.clone(),
        ls1_intent.clone(),
        ls1_started.clone(),
    ]);
    assert!(fold.worked);
    assert!(matches!(err, Error::Provider { status: 400, .. }));
    assert_eq!(pre_session_status(&err, fold.worked), None);

    // 3. Each tool-specific row alone — including stream.linked, accepted and failed —
    //    sets worked both before the 400 stream and when spliced after the initial model
    //    task has been proposed inside the 400 stream.
    for (label, row) in [
        ("tool stream.linked", ls1_linked.clone()),
        ("tool accepted", ls1_accepted.clone()),
        ("tool failed", tool_failed.clone()),
        ("bash started", ls1_started),
        ("write_file started", write_started),
        ("tool proposed", ls1_proposed),
        ("tool side_effect_intent", ls1_intent),
    ] {
        let (fold, err) = splice_before_400(std::slice::from_ref(&row));
        assert!(fold.worked, "{label} alone before 400 must set worked");
        assert!(matches!(err, Error::Provider { status: 400, .. }));
        assert_eq!(pre_session_status(&err, fold.worked), None);

        let (fold, err) = splice_after_model_proposal_in_400(&row);
        assert!(
            fold.worked,
            "{label} spliced after model proposal in 400 must set worked"
        );
        assert!(matches!(err, Error::Provider { status: 400, .. }));
        assert_eq!(pre_session_status(&err, fold.worked), None);
    }

    assert_unrecorded_row_and_subtype_edges_set_worked(&updated);
}

fn assert_unrecorded_row_and_subtype_edges_set_worked(updated: &[Value]) {
    // 4. An unrecorded row kind not in PRE_WORK_ROWS sets worked.
    let err_raw = recording("cap-provider-error-400.ndjson");
    let err_session: uuid::Uuid = serde_json::from_str::<Value>(err_raw.lines().next().unwrap())
        .unwrap()["stream"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let unknown: Value =
        serde_json::from_str(&envelope(err_session, "future.unrecorded.event", json!({}))).unwrap();
    let (fold, err) = splice_before_400(&[unknown]);
    assert!(
        fold.worked,
        "row kind absent from PRE_WORK_ROWS must set worked"
    );
    assert!(matches!(err, Error::Provider { status: 400, .. }));
    assert_eq!(pre_session_status(&err, fold.worked), None);

    // 5. Subtype edge cases: model side_effect_intent with non-not_applicable policy and
    //    run.usage with completed_calls == 0 but non-empty models each set worked.
    let mut non_na_intent: Value = serde_json::from_str(
        err_raw
            .lines()
            .find(|l| l.contains(r#""payload_type":"task.lifecycle.side_effect_intent""#))
            .unwrap(),
    )
    .unwrap();
    non_na_intent["payload"]["event"]["policy_decision"] = json!("allow:policy");
    let (fold, err) = splice_before_400(&[non_na_intent]);
    assert!(fold.worked);
    assert_eq!(pre_session_status(&err, fold.worked), None);

    let mut nonempty_zero_usage: Value = updated
        .iter()
        .find(|r| r["payload_type"] == "run.usage")
        .unwrap()
        .clone();
    nonempty_zero_usage["payload"]["completed_calls"] = json!(0);
    let (fold, err) = splice_before_400(&[nonempty_zero_usage]);
    assert!(fold.worked);
    assert_eq!(pre_session_status(&err, fold.worked), None);

    assert_pre_work_state_edges();
}

fn assert_pre_work_state_edges() {
    let mut state = super::super::wire::PreWorkState::default();
    assert!(
        super::super::wire::pre_work_match("run.lifecycle.started", &json!({}), &mut state)
            .is_some()
    );
    assert!(
        super::super::wire::pre_work_match("run.lifecycle.started", &json!({}), &mut state)
            .is_none()
    );
    assert!(
        super::super::wire::pre_work_match("task.stream.linked", &json!({}), &mut state).is_none()
    );
    assert!(super::super::wire::pre_work_match(
        "task.stream.linked",
        &json!({"task_id": ""}),
        &mut state
    )
    .is_none());
    assert!(super::super::wire::pre_work_match(
        "task.stream.linked",
        &json!({"task_id": "t0"}),
        &mut state
    )
    .is_some());
    assert!(super::super::wire::pre_work_match(
        "task.lifecycle.proposed",
        &json!({"task_id": "other", "event": {"task_kind": "model.meta.response"}}),
        &mut state,
    )
    .is_none());
    assert!(super::super::wire::pre_work_match(
        "task.lifecycle.proposed",
        &json!({"task_id": "t0", "event": {"task_kind": "tool.bash"}}),
        &mut state,
    )
    .is_none());
    assert!(super::super::wire::pre_work_match(
        "task.lifecycle.proposed",
        &json!({"task_id": "t0", "event": {"task_kind": "model.meta.response"}}),
        &mut state,
    )
    .is_some());
    assert!(
        super::super::wire::pre_work_match(
            "task.lifecycle.side_effect_intent",
            &json!({"task_id": "t0", "event": {"operation": "tool:bash", "policy_decision": "not_applicable"}}),
            &mut state,
        )
        .is_none()
    );
    assert!(
        super::super::wire::pre_work_match(
            "task.lifecycle.side_effect_intent",
            &json!({"task_id": "t0", "event": {"operation": "model.meta.response", "policy_decision": "allow:policy"}}),
            &mut state,
        )
        .is_none()
    );
    assert!(
        super::super::wire::pre_work_match(
            "task.lifecycle.started",
            &json!({"task_id": "t0", "event": {"background_target": {"tool_call_id": "c1"}, "span_id": null}}),
            &mut state,
        )
        .is_none()
    );
    assert!(super::super::wire::pre_work_match(
        "task.lifecycle.started",
        &json!({"task_id": "t0", "event": {"background_target": null, "span_id": "span1"}}),
        &mut state,
    )
    .is_none());
    assert!(super::super::wire::pre_work_match(
        "run.usage",
        &json!({"completed_calls": 0}),
        &mut state,
    )
    .is_none());
}

#[test]
fn round11_f2_honest_failure_chunk_refuses_tool_failed_or_non_json_plain_text() {
    let honest_failure = || {
        let mut turn = RecordedTurn::read();
        rewrite_ls1_result_in_turn(&mut turn, Some("failure"), |parsed| {
            parsed["exit_code"] = json!(1);
        });
        turn
    };
    honest_failure().audit().unwrap();

    let with_stdout_chunk = |chunk: &str| {
        let mut bad = honest_failure();
        line_with(&mut bad.stdout, is_ls1_output, |row| {
            row["payload"]["event"]["chunk"] = json!(chunk);
        });
        bad.audit()
    };

    // 1. Replacing stdout task.lifecycle.output chunk with unrecorded plain-text forms
    //    (`tool failed: missing tool output`, `tool blocked by hook:`, `tool denied:`) refuses.
    for chunk in [
        "tool failed: missing tool output",
        "tool blocked by hook: brokkr gate: fake",
        "tool denied: this action needs approval in this headless run",
    ] {
        assert!(
            matches!(with_stdout_chunk(chunk), Err(Error::Row)),
            "chunk={chunk}"
        );
    }

    // 2. Same replacement in session log refuses as Error::SessionLog.
    let mut session_fake_fail = honest_failure();
    line_with(&mut session_fake_fail.session, is_ls1_output, |row| {
        row["payload"]["event"]["chunk"] = json!("tool failed: missing tool output");
    });
    assert!(matches!(session_fake_fail.audit(), Err(Error::SessionLog)));

    // 3. Same replacement in export refuses as Error::Export.
    let mut export_fake_fail = honest_failure();
    let exp_row = export_fake_fail
        .events()
        .iter_mut()
        .find(|ev| is_ls1_output(&ev["envelope"]))
        .unwrap();
    exp_row["envelope"]["payload"]["event"]["chunk"] = json!("tool failed: missing tool output");
    assert!(matches!(export_fake_fail.audit(), Err(Error::Export)));

    // 4. Recorded plain-text forms for other outcomes/tools (`environment failure:` or
    //    `wrote ...` on a completed bash honest-failure call) conflict on facts and refuse.
    for chunk in [
        "tool failed: environment failure: forged",
        "wrote 2 bytes to /tmp/forged.txt",
    ] {
        assert!(
            matches!(
                with_stdout_chunk(chunk),
                Err(Error::CallEvidence {
                    problem: Problem::ConflictingFacts,
                    ..
                })
            ),
            "chunk={chunk}"
        );
    }
}

#[test]
fn round11_f3_removing_read_file_from_admitted_tools_fails_equality() {
    check_tools_table_equals_recorded_schema(&ADMITTED_TOOLS).unwrap();
    for removed in ["read_file", "muse.bash"] {
        let subset: Vec<ToolSpec> = ADMITTED_TOOLS
            .iter()
            .copied()
            .filter(|spec| spec.name != removed)
            .collect();
        let err = check_tools_table_equals_recorded_schema(&subset).unwrap_err();
        assert!(
            err.contains(removed),
            "expected {removed} mismatch error, got: {err}"
        );
    }
}

#[test]
fn round11_f2_write_file_byte_count_must_match_recorded_form_and_committed_content() {
    const WRITE_CALL: &str = "call_01a26cb1867b71a1bb0622e43bb938d6";
    const WRITE_TASK: &str = "01a26cb1-90ed-7403-92bc-682e35be4619";
    let recorded_path = "/var/tmp/probe-muse/work/seat-hook-gate-updated/note.txt";
    let is_write_chunk = |row: &Value| {
        row["payload"]["event"]["kind"] == "output"
            && row["payload"]["event"]["task_id"] == WRITE_TASK
    };

    // 1. Non-numeric, leading-zero, signed, or empty-path write_file output text refuses
    //    on stdout, session log, and export.
    for bad_text in [
        format!("wrote bogus bytes to {recorded_path}"),
        format!("wrote 02 bytes to {recorded_path}"),
        format!("wrote +2 bytes to {recorded_path}"),
        "wrote nothing".to_string(),
        "wrote 2 bytes to ".to_string(),
        "Read text file `unterminated".to_string(),
        "Read text file ``.\n1|ripper".to_string(),
    ] {
        let mut stdout_bad = RecordedTurn::read();
        line_with(&mut stdout_bad.stdout, is_write_chunk, |row| {
            row["payload"]["event"]["chunk"] = json!(bad_text);
        });
        assert!(
            matches!(stdout_bad.audit(), Err(Error::Row)),
            "stdout chunk={bad_text}"
        );
    }

    let mut session_bad = RecordedTurn::read();
    line_with(&mut session_bad.session, is_write_chunk, |row| {
        row["payload"]["event"]["chunk"] = json!(format!("wrote bogus bytes to {recorded_path}"));
    });
    assert!(matches!(session_bad.audit(), Err(Error::SessionLog)));

    let mut export_bad = RecordedTurn::read();
    let exp_row = export_bad
        .events()
        .iter_mut()
        .find(|ev| is_write_chunk(&ev["envelope"]))
        .unwrap();
    exp_row["envelope"]["payload"]["event"]["chunk"] =
        json!(format!("wrote bogus bytes to {recorded_path}"));
    assert!(matches!(export_bad.audit(), Err(Error::Export)));

    assert_write_file_byte_count_conflicts(WRITE_CALL, recorded_path, &is_write_chunk);
}

fn assert_write_file_byte_count_conflicts(
    write_call: &str,
    recorded_path: &str,
    is_write_chunk: &dyn Fn(&Value) -> bool,
) {
    let mut stdout_wrong_count = RecordedTurn::read();
    line_with(&mut stdout_wrong_count.stdout, is_write_chunk, |row| {
        row["payload"]["event"]["chunk"] = json!(format!("wrote 99 bytes to {recorded_path}"));
    });
    assert!(matches!(
        stdout_wrong_count.audit(),
        Err(Error::CallEvidence {
            problem: Problem::ConflictingFacts,
            subject,
            ..
        }) if subject == write_call
    ));

    let mut all_wrong_count = RecordedTurn::read();
    let forged = format!("wrote 99 bytes to {recorded_path}");
    line_with(&mut all_wrong_count.stdout, is_write_chunk, |row| {
        row["payload"]["event"]["chunk"] = json!(forged);
    });
    line_with(
        &mut all_wrong_count.stdout,
        |row| row["payload_type"] == "tool.result" && row["payload"]["call_id"] == write_call,
        |row| {
            row["payload"]["text"] = json!(forged);
        },
    );
    line_with(&mut all_wrong_count.session, is_write_chunk, |row| {
        row["payload"]["event"]["chunk"] = json!(forged);
    });
    line_with(
        &mut all_wrong_count.session,
        |row| {
            row["payload"]["event"]["kind"] == "tool_result_batch_committed"
                && row["payload"]["event"]["results"][0]["tool_call_id"] == write_call
        },
        |row| {
            row["payload"]["event"]["results"][0]["text"] = json!(forged);
        },
    );
    for ev in all_wrong_count.events().iter_mut() {
        let Some(env) = ev.get_mut("envelope") else {
            continue;
        };
        if is_write_chunk(env) {
            env["payload"]["event"]["chunk"] = json!(forged);
        } else if env["payload"]["event"]["kind"] == "tool_result_batch_committed"
            && env["payload"]["event"]["results"][0]["tool_call_id"] == write_call
        {
            env["payload"]["event"]["results"][0]["text"] = json!(forged);
        }
    }
    let res = all_wrong_count.audit();
    assert!(
        matches!(
            &res,
            Err(Error::CallEvidence {
                problem: Problem::ConflictingFacts,
                subject,
                ..
            }) if subject == write_call
        ),
        "unexpected result: {res:?}"
    );

    // 3. Committed write_file arguments without `content` cannot satisfy WrittenBytes.
    let turn = RecordedTurn::read();
    let fold = folded(&turn.stdout, PIN);
    let mut story = super::super::calls::Story::in_workspace(fold.evidence.workspace.as_deref());
    let input: super::super::gate::ShellInput =
        serde_json::from_value(json!({"path": "note.txt"})).unwrap();
    story.commit(write_call, "write_file", Some(input));
    let sources = [(super::super::wire::JsonSource::Stream, &fold.evidence)];
    let no_content = super::super::calls::verify_all(
        &sources,
        &|id| fold.ran.contains_key(id) || fold.blocked.contains_key(id),
        &|id| fold.blocked.contains_key(id),
        &mut story,
    );
    assert!(matches!(
        no_content,
        Err(Error::CallEvidence {
            problem: Problem::ConflictingFacts,
            subject,
            ..
        }) if subject == write_call
    ));
}
