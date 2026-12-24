//! Round 5 unit tests: unified model sweep (B1), per-call story consistency
//! across all sources (B2), missing-credential typed refusal (B5), and strict
//! admitted-tools audit (B6).

use std::io::Cursor;

use serde_json::{json, Value};
use uuid::Uuid;

use super::*;

fn synth_allowed_log(
    id: Uuid,
    call_id: &str,
    tool: &str,
    args: Value,
    result: Option<&str>,
    rejected: bool,
) -> String {
    let mut rows = vec![
        synth_committed(id, call_id, tool, args),
        synth_hook_start(id, "r1", "PreToolUse", call_id),
        synth_hook_end(
            id,
            "r1",
            "PreToolUse",
            "completed",
            &["rewrite_selected"],
            None,
        ),
    ];
    if rejected {
        rows.push(synth_rejected(id, json!({"tool_call_id": call_id})));
    }
    if let Some(text) = result {
        rows.push(synth_result(id, call_id, text));
    }
    rows.push(synth_session_end(id));
    rows.join("\n")
}

fn synth_path_decision(
    call: &str,
    tool: &str,
    command: Option<&str>,
    path: Option<&str>,
    decision: &str,
) -> String {
    json!({
        "session": UPDATED_SESSION,
        "call": call,
        "tool": tool,
        "command": command,
        "path": path,
        "decision": decision,
    })
    .to_string()
}

fn model_completed_indices(doc: &Value) -> Vec<usize> {
    doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter_map(|(i, ev)| {
            (ev["envelope"]["payload"]["event"]["kind"] == "model_completed").then_some(i)
        })
        .collect()
}

#[test]
fn b1_unified_model_sweep_covers_derived_beside_stdout_and_session() {
    let updated_id: Uuid = UPDATED_SESSION.parse().unwrap();
    let export_raw = recording("seat-hook-gate-updated.export.json");
    let session_raw = recording("seat-hook-gate-updated.session.jsonl");
    let stdout_raw = recording("seat-hook-gate-updated.stdout");
    let decisions_raw =
        recorded_decisions(&recording("seat-hook-gate-updated.gate.txt"), &["ls -1"]);
    let grants = [gate::Grant::parse("ls").unwrap()];

    // Recorded turn passes export verification and full audit_with_export.
    let exported = proof::verify_export(&mut export_raw.as_bytes(), updated_id, PIN, 7).unwrap();
    assert_eq!(exported.step_count().unwrap(), 7);
    let fold = folded(&stdout_raw, PIN);
    let turn = proof::TurnAudit {
        session: updated_id,
        pin: PIN,
        fold: &fold,
        grants: &grants,
    };
    proof::audit_with_export(
        &mut Cursor::new(&session_raw),
        &mut Cursor::new(&decisions_raw),
        &turn,
        &exported,
    )
    .unwrap();

    let updated: Value = serde_json::from_str(&export_raw).unwrap();

    // 1. derived.model.model_id set to muse-ember-1.1 refuses naming both.
    let mut bad_derived = updated.clone();
    let derived_idx = bad_derived["events"]
        .as_array()
        .unwrap()
        .iter()
        .position(|ev| ev["derived"]["model"]["model_id"] == PIN)
        .unwrap();
    bad_derived["events"][derived_idx]["derived"]["model"]["model_id"] = json!("muse-ember-1.1");
    assert_export_model_mismatch(&bad_derived, updated_id, "muse-ember-1.1", "derived");

    // 2. model_id beside model in a model_completed refuses naming both.
    let mc_indices = model_completed_indices(&updated);
    assert_eq!(mc_indices.len(), 7);
    let mut beside = updated.clone();
    beside["events"][mc_indices[0]]["envelope"]["payload"]["event"]["model_id"] =
        json!("muse-ember-1.1");
    assert_export_model_mismatch(&beside, updated_id, "muse-ember-1.1", "beside");

    // 3. Live status facet on stdout with detail.model_id naming another model refuses.
    let status_line = stdout_raw
        .lines()
        .find(|line| line.contains("task.lifecycle.status") && line.contains("\"producer\""))
        .unwrap();
    let mut status_row: Value = serde_json::from_str(status_line).unwrap();
    status_row["payload"]["event"]["details"]["facets"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind": "producer", "detail": {"model_id": "muse-ember-1.1"}}));
    let mut f = Fold::default();
    assert!(matches!(
        f.read(status_row.to_string().as_bytes(), PIN),
        Err(Error::Model { expected, served }) if expected == PIN && served == "muse-ember-1.1"
    ));

    // 4. Session-log model_completed naming another model refuses.
    let bad_session = session_raw.replacen(
        &format!(r#""kind":"model_completed","model":"{PIN}""#),
        r#""kind":"model_completed","model":"muse-ember-1.1""#,
        1,
    );
    assert_ne!(bad_session, session_raw);
    assert!(matches!(
        proof::read_session_log(&mut Cursor::new(&bad_session), updated_id, PIN),
        Err(Error::Model { expected, served }) if expected == PIN && served == "muse-ember-1.1"
    ));
}

#[test]
fn b1_unified_model_sweep_refuses_duplicate_keys_array_claims_and_children() {
    let updated_id: Uuid = UPDATED_SESSION.parse().unwrap();
    let export_raw = recording("seat-hook-gate-updated.export.json");
    let session_raw = recording("seat-hook-gate-updated.session.jsonl");
    let stdout_raw = recording("seat-hook-gate-updated.stdout");
    let updated: Value = serde_json::from_str(&export_raw).unwrap();
    let mc_indices = model_completed_indices(&updated);

    // Duplicate `model` keys (first another model, second pin) refuse in all three sources.
    let dup_stdout = stdout_raw.replacen(
        &format!(r#""model":"{PIN}""#),
        &format!(r#""model":"muse-ember-1.1","model":"{PIN}""#),
        1,
    );
    assert_ne!(dup_stdout, stdout_raw);
    let mut dup_fold = Fold::default();
    let dup_err = dup_stdout
        .lines()
        .find_map(|line| dup_fold.read(line.as_bytes(), PIN).err())
        .unwrap();
    assert!(
        matches!(&dup_err, Error::DuplicateKey(k) if k == "model"),
        "{dup_err}"
    );
    assert!(dup_err.to_string().contains("duplicate key 'model'"));

    let dup_session = session_raw.replacen(
        &format!(r#""model":"{PIN}""#),
        &format!(r#""model":"muse-ember-1.1","model":"{PIN}""#),
        1,
    );
    assert!(matches!(
        proof::read_session_log(&mut Cursor::new(&dup_session), updated_id, PIN),
        Err(Error::DuplicateKey(k)) if k == "model"
    ));

    let dup_export = export_raw.replacen(
        &format!(r#""model": "{PIN}""#),
        &format!(r#""model": "muse-ember-1.1", "model": "{PIN}""#),
        1,
    );
    assert_ne!(dup_export, export_raw);
    assert!(matches!(
        proof::verify_export(&mut dup_export.as_bytes(), updated_id, PIN, 7),
        Err(Error::DuplicateKey(k)) if k == "model"
    ));

    // Non-string array claim refuses as UncheckedModel.
    let mut array_claim = updated.clone();
    array_claim["events"][mc_indices[0]]["envelope"]["payload"]["event"]["model"] = json!([PIN]);
    let bytes = serde_json::to_vec(&array_claim).unwrap();
    assert!(matches!(
        proof::verify_export(&mut bytes.as_slice(), updated_id, PIN, 7),
        Err(Error::UncheckedModel(k)) if k == "model"
    ));

    // Retained-frame child record_json with a wrong model refuses.
    let mut bad_child = updated;
    let frame_idx = bad_child["events"]
        .as_array()
        .unwrap()
        .iter()
        .position(|ev| ev["envelope"]["children"].is_array())
        .unwrap();
    let mut child_obj: Value = serde_json::from_str(
        bad_child["events"][frame_idx]["envelope"]["children"][0]["record_json"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    child_obj["payload"]["model"] = json!("muse-ember-1.1");
    bad_child["events"][frame_idx]["envelope"]["children"][0]["record_json"] =
        json!(child_obj.to_string());
    assert_export_model_mismatch(&bad_child, updated_id, "muse-ember-1.1", "child");
}

#[test]
fn b1_step_count_refuses_duplicate_or_missing_step_identities() {
    let updated_id: Uuid = UPDATED_SESSION.parse().unwrap();
    let updated: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    let mc = model_completed_indices(&updated);
    assert_eq!(mc.len(), 7);

    // Second model_completed replaced by a copy of the first refuses.
    assert_mutated_export_refused(&updated, updated_id, "copy_first_mc", |doc| {
        doc["events"][mc[1]] = doc["events"][mc[0]].clone();
    });

    // Fresh envelope.id but duplicated source_run_record_id refuses.
    assert_mutated_export_refused(&updated, updated_id, "dup_source_id", |doc| {
        let src = doc["events"][mc[0]]["envelope"]["payload"]["source_run_record_id"].clone();
        doc["events"][mc[1]]["envelope"]["payload"]["source_run_record_id"] = src;
    });

    // Missing envelope.id or missing source_run_record_id refuses.
    assert_mutated_export_refused(&updated, updated_id, "missing_envelope_id", |doc| {
        doc["events"][mc[0]]["envelope"]
            .as_object_mut()
            .unwrap()
            .remove("id");
    });
    assert_mutated_export_refused(&updated, updated_id, "missing_source_id", |doc| {
        doc["events"][mc[0]]["envelope"]["payload"]
            .as_object_mut()
            .unwrap()
            .remove("source_run_record_id");
    });
}

#[test]
fn e2_v2_assistant_message_response_id_must_match_its_step_in_every_source() {
    let updated_id: Uuid = UPDATED_SESSION.parse().unwrap();
    let updated: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    let assistant_indices: Vec<usize> = updated["events"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, event)| {
            event["envelope"]["payload_type"] == "runtime.session"
                && event["envelope"]["payload"]["event"]["kind"] == "assistant_message_committed"
        })
        .map(|(index, _)| index)
        .collect();
    assert_eq!(assistant_indices.len(), 7);
    let first_id = updated["events"][assistant_indices[0]]["envelope"]["payload"]["event"]
        ["response_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let second_id = updated["events"][assistant_indices[1]]["envelope"]["payload"]["event"]
        ["response_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(first_id, second_id);

    // Mutating only step 2's assistant_message_committed to reuse step 1's
    // response ID refuses in the export.
    let mut reused_export = updated.clone();
    reused_export["events"][assistant_indices[1]]["envelope"]["payload"]["event"]["response_id"] =
        json!(first_id);
    let export_bytes = serde_json::to_vec(&reused_export).unwrap();
    assert!(matches!(
        proof::verify_export(&mut export_bytes.as_slice(), updated_id, PIN, 7),
        Err(Error::Export)
    ));

    // The same reuse in the session log refuses there too.
    let session_raw = recording("seat-hook-gate-updated.session.jsonl");
    let mut seen = 0usize;
    let mutated_session = session_raw
        .lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            if row["payload_type"] == "runtime.session"
                && row["payload"]["event"]["kind"] == "assistant_message_committed"
            {
                if seen == 1 {
                    row["payload"]["event"]["response_id"] = json!(first_id);
                    seen += 1;
                    return row.to_string();
                }
                seen += 1;
            }
            line.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(seen, 7);
    assert!(matches!(
        proof::read_session_log(
            &mut std::io::Cursor::new(&mutated_session.as_bytes()),
            updated_id,
            PIN,
        ),
        Err(Error::SessionLog)
    ));

    // An assistant_message_committed with no open response refuses as well.
    let orphan = serde_json::from_str(&envelope(
        updated_id,
        "runtime.session",
        json!({
            "kind": "run",
            "run_id": UPDATED_SESSION,
            "source_run_record_id": "s1",
            "source_run_record_sequence": 1,
            "event": {"kind": "assistant_message_committed", "response_id": first_id}
        }),
    ))
    .unwrap();
    let mut steps = super::super::steps::Steps::default();
    assert!(matches!(
        steps.observe(&orphan, PIN, super::super::wire::JsonSource::SessionLog),
        Err(Error::SessionLog)
    ));
}

#[test]
fn b2_write_file_command_mismatch_and_export_divergence_refuse() {
    let grants = [gate::Grant::parse("ls").unwrap()];
    let id: Uuid = UPDATED_SESSION.parse().unwrap();

    // Case 1 (B2): write_file whose committed args and gate allow name `ls -1`,
    // while stdout tool.result names command `date`, refuses.
    let date_result_text = json!({"chunk_id": "ch1", "command": "date", "description": "d", "exit_code": 0, "original_output_bytes": 0, "original_output_tokens": 0, "output": "", "terminal_status": "completed", "truncated": false}).to_string();
    let write_stdout = envelope(
        id,
        "tool.result",
        json!({
            "call_id": "c_wf",
            "command_id": id.to_string(),
            "kind": "tool_result",
            "run_stream": {"id": id.to_string(), "kind": "run"},
            "text": date_result_text,
            "correlation_facts": {"outcome": "success", "tool_name": "write_file"}
        }),
    );
    let mut wf_fold = folded(&write_stdout, PIN);
    assert_eq!(
        wf_fold.ran["c_wf"].command.as_deref(),
        Some("date"),
        "non-shell tool result naming command must parse it"
    );
    let wf_log = synth_allowed_log(
        id,
        "c_wf",
        "write_file",
        json!({"path": "note.txt", "command": "ls -1"}),
        Some(&date_result_text),
        false,
    );
    let wf_dec = synth_path_decision(
        "c_wf",
        "write_file",
        Some("ls -1"),
        Some("note.txt"),
        "allow",
    );
    assert!(matches!(
        audit_rows(&mut Cursor::new(&wf_log), &mut Cursor::new(&wf_dec), id, &mut wf_fold, &grants),
        Err(Error::Unaudited(cid)) if cid == "c_wf"
    ));

    // Divergent export log vs session log refuses in audit_with_export.
    let exported = proof::verify_export(
        &mut recording("seat-hook-gate-updated.export.json").as_bytes(),
        id,
        PIN,
        7,
    )
    .unwrap();
    let updated_fold = folded(&recording("seat-hook-gate-updated.stdout"), PIN);
    let turn = proof::TurnAudit {
        session: id,
        pin: PIN,
        fold: &updated_fold,
        grants: &grants,
    };
    assert!(matches!(
        proof::audit_with_export(
            &mut Cursor::new(&wf_log),
            &mut Cursor::new(&wf_dec),
            &turn,
            &exported,
        ),
        Err(Error::SessionLog)
    ));
}

#[test]
fn b2_duplicate_durable_result_refuses_in_session_and_export() {
    let grants = [gate::Grant::parse("ls").unwrap()];
    let id: Uuid = UPDATED_SESSION.parse().unwrap();

    // Case 2 (B2): a successful durable result inserted before the hook-blocked
    // result of the same call refuses in both session.jsonl and export.json.
    let updated_log = recording("seat-hook-gate-updated.session.jsonl");
    let updated_decisions =
        recorded_decisions(&recording("seat-hook-gate-updated.gate.txt"), &["ls -1"]);
    let mut updated_fold = folded(&recording("seat-hook-gate-updated.stdout"), PIN);
    let blocked_call = "call_01a26cb146f975bd863c04e6b72251e9";
    let prior_success = synth_result(id, blocked_call, "ran date before block");
    let mut poisoned_lines: Vec<String> = Vec::new();
    let mut inserted = false;
    for line in updated_log.lines() {
        if !inserted && line.contains("tool_result_batch_committed") && line.contains(blocked_call)
        {
            poisoned_lines.push(prior_success.clone());
            inserted = true;
        }
        poisoned_lines.push(line.to_owned());
    }
    assert!(inserted);
    let poisoned_log = poisoned_lines.join("\n");
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&poisoned_log),
            &mut Cursor::new(&updated_decisions),
            id,
            &mut updated_fold,
            &grants,
        ),
        Err(Error::SessionLog)
    ));

    // Same duplicate result in export.json refuses as Error::Export.
    let updated_export: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    assert_mutated_export_refused(&updated_export, id, "dup_durable_result", |doc| {
        let events = doc["events"].as_array_mut().unwrap();
        let pos = events
            .iter()
            .position(|ev| {
                ev["envelope"]["payload"]["event"]["kind"] == "tool_result_batch_committed"
            })
            .unwrap();
        let dup = events[pos].clone();
        events.insert(pos, dup);
    });
}

#[test]
fn b2_edit_facts_missing_result_and_rejected_conflicts_refuse() {
    let (grants, id, end) = synth_audit_fixture();

    // edit_facts.tool_name disagreeing with correlation_facts.tool_name refuses in Fold::read.
    let write_result = |call_id: &str, edit_tool: &str, path: &str| {
        envelope(
            id,
            "tool.result",
            json!({
                "call_id": call_id,
                "command_id": id.to_string(),
                "kind": "tool_result",
                "run_stream": {"id": id.to_string(), "kind": "run"},
                "text": format!("wrote 2 bytes to {path}"),
                "correlation_facts": {"outcome": "success", "tool_name": "write_file"},
                "edit_facts": {"added": 1, "tool_name": edit_tool, "path": path}
            }),
        )
    };
    let bad_edit_tool = write_result("c_mismatch", "read_file", "note.txt");
    let mut f = Fold::default();
    assert!(matches!(
        f.read(bad_edit_tool.as_bytes(), PIN),
        Err(Error::ShellResult)
    ));

    // edit_facts.path differing from committed args.path refuses.
    let wrong_path_stdout = write_result("c_path", "write_file", "other.txt");
    let mut wrong_path_fold = folded(&wrong_path_stdout, PIN);
    let path_log = synth_allowed_log(
        id,
        "c_path",
        "write_file",
        json!({"content": "hi", "path": "note.txt"}),
        Some("wrote 2 bytes to other.txt"),
        false,
    );
    let path_dec = synth_path_decision("c_path", "write_file", None, Some("note.txt"), "allow");
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&path_log),
            &mut Cursor::new(&path_dec),
            id,
            &mut wrong_path_fold,
            &grants,
        ),
        Err(Error::Unaudited(cid)) if cid == "c_path"
    ));

    // Missing session-log result and rejected call paired with HookStatus::Allowed refuse.
    let dec = synth_decision(UPDATED_SESSION, "c1", "bash", Some("ls -1"), "allow");
    let no_result_log =
        synth_allowed_log(id, "c1", "bash", json!({"command": "ls -1"}), None, false);
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&no_result_log),
            &mut Cursor::new(&dec),
            id,
            &mut ran_fold("c1", "bash", "ls -1"),
            &grants,
        ),
        Err(Error::Unaudited(_))
    ));
    let rejected_ran_log = synth_allowed_log(
        id,
        "c1",
        "bash",
        json!({"command": "ls -1"}),
        Some(&synth_shell_result("ls -1")),
        true,
    );
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&rejected_ran_log),
            &mut Cursor::new(&dec),
            id,
            &mut ran_fold("c1", "bash", "ls -1"),
            &grants,
        ),
        Err(Error::Unaudited(cid)) if cid == "c1"
    ));

    // Duplicate rejected row for the same call refuses as SessionLog.
    let dup_rejected_log = [
        synth_committed(id, "c1", "bash", json!({"command": "ls -1"})),
        synth_rejected(id, json!({"tool_call_id": "c1"})),
        synth_rejected(id, json!({"tool_call_id": "c1"})),
        end,
    ]
    .join("\n");
    assert!(matches!(
        proof::read_session_log(&mut Cursor::new(&dup_rejected_log), id, PIN),
        Err(Error::SessionLog)
    ));
}

#[test]
fn b6_muse_prefixed_file_tools_refuse_in_audit() {
    let (grants, id, _) = synth_audit_fixture();
    for tool in ["muse.read_file", "muse.write_file"] {
        let log = synth_allowed_log(
            id,
            "c_ns",
            tool,
            json!({"path": "note.txt"}),
            Some("wrote 2 bytes to note.txt"),
            false,
        );
        let dec = synth_decision(UPDATED_SESSION, "c_ns", tool, None, "allow");
        assert!(matches!(
            audit_rows(
                &mut Cursor::new(&log),
                &mut Cursor::new(&dec),
                id,
                &mut ran_fold("c_ns", tool, "ls -1"),
                &grants,
            ),
            Err(Error::UnauditedTool(name)) if name == tool
        ));
    }
}

#[test]
fn b5_missing_credential_returns_typed_pre_session_refusal() {
    let mut env = crate::env_guard::EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().join("scratch");
    let input = json!({
        "scratch_dir": scratch,
        "workdir": dir.path(),
    });
    let extra = strings(&[MODEL_FLAG, PIN, EFFORT_FLAG, "low"]);
    let seat = SeatArgv::parse_for(AdapterKind::Muse, &extra);
    let ctx = launch_ctx(
        "/nonexistent/muse",
        &seat,
        dir.path().to_str().unwrap(),
        &input,
    );
    env.set("HOME", dir.path());
    let launch = MuseDriver.plan_launch(&ctx, false).unwrap();
    assert!(matches!(launch, Launch::MissingCredential));
    let invocation = with_driver_run(|run| MuseDriver.execute(launch, &ctx, run)).unwrap();
    assert_eq!(invocation.exit_code, 1);
    let refusal = invocation.refusal.expect("typed refusal");
    assert_eq!(refusal.class(), RefusalClass::Other);
    assert_eq!(refusal.status(), None);
    assert!(refusal.words().contains("run muse login"), "{refusal}");
    assert!(!refusal.words().contains("auth.json"), "{refusal}");
}

#[test]
fn muse_pre_spawn_refuses_seat_secret_bindings_that_replace_engine_configuration() {
    let (dir, input) = temp_home();
    let root = dir.path();
    let seat = pinned_seat();
    let ctx = launch_ctx("fake-muse", &seat, root.to_str().unwrap(), &input);
    let plan = stage_test_plan(&ctx, root, Vec::new());
    let ready = Launch::Ready(Box::new(plan));
    for name in [
        "HOME",
        "MUSE_PERMISSION_PROFILE_FAIL_OPEN",
        "TBH_MANAGED_HOOKS_PATH",
        "XDG_CONFIG_HOME",
        "META_API_KEY",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "OTEL_EXPORTER_OTLP_ENDPOINT",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
    ] {
        let bad = LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(vec![binding(
                name,
                "bound-value",
            )]),
            ..ctx.clone()
        };
        assert!(
            matches!(
                MuseDriver.pre_spawn_check(&ready, &bad),
                Err(DriverError::MaskedMuse(ref words))
                    if words == &format!("muse cannot bind the configuration variable {name}")
            ),
            "{name}"
        );
    }
    let allowed = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(vec![binding(
            "SEAT_TURN_SECRET",
            "muse-secret-value",
        )]),
        ..ctx
    };
    MuseDriver.pre_spawn_check(&ready, &allowed).unwrap();
    MuseDriver
        .pre_spawn_check(&Launch::MissingCredential, &allowed)
        .unwrap();
}

#[test]
fn b1_non_object_json_and_bad_record_types_refuse() {
    let (_, id, _) = synth_audit_fixture();
    let mut f = Fold::default();
    assert!(matches!(f.read(b"[]", PIN), Err(Error::Row(_))));
    assert!(matches!(
        f.read(br#"{"schema_version":"bad"}"#, PIN),
        Err(Error::Row(_))
    ));
    assert!(matches!(
        proof::read_session_log(&mut (&b"[]"[..]), id, PIN),
        Err(Error::SessionLog)
    ));
    assert!(matches!(
        proof::read_session_log(&mut (&br#"{"schema_version":"bad"}"#[..]), id, PIN),
        Err(Error::SessionLog)
    ));
    assert!(matches!(
        proof::verify_export(&mut (&b"{}"[..]), id, PIN, 1),
        Err(Error::Export)
    ));
}

#[test]
fn b2_blocked_text_and_decision_mismatches_refuse() {
    let (grants, id, end) = synth_audit_fixture();

    let blocked_log = [
        synth_committed(
            id,
            "c_blk",
            "write_file",
            json!({"path": "note.txt", "command": "date"}),
        ),
        synth_hook_start(id, "r1", "PreToolUse", "c_blk"),
        synth_hook_end(
            id,
            "r1",
            "PreToolUse",
            "blocked",
            &["blocked", "permission_denied"],
            None,
        ),
        synth_rejected(id, json!({"tool_call_id": "c_blk"})),
        synth_result(id, "c_blk", "tool blocked by hook: denied"),
        end,
    ]
    .join("\n");
    let mut mismatch_blocked_fold = Fold::default();
    mismatch_blocked_fold
        .blocked
        .insert("c_blk".into(), "tool blocked by hook: different".into());
    let good_blocked_dec = synth_path_decision(
        "c_blk",
        "write_file",
        Some("date"),
        Some("note.txt"),
        "deny",
    );
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&blocked_log),
            &mut Cursor::new(&good_blocked_dec),
            id,
            &mut mismatch_blocked_fold,
            &grants,
        ),
        Err(Error::HookFailed(_))
    ));
    let mut matching_blocked_fold = Fold::default();
    matching_blocked_fold
        .blocked
        .insert("c_blk".into(), "tool blocked by hook: denied".into());
    for bad_dec in [
        synth_path_decision(
            "c_blk",
            "write_file",
            Some("ls -1"),
            Some("note.txt"),
            "deny",
        ),
        synth_path_decision(
            "c_blk",
            "write_file",
            Some("date"),
            Some("other.txt"),
            "deny",
        ),
    ] {
        assert!(matches!(
            audit_rows(
                &mut Cursor::new(&blocked_log),
                &mut Cursor::new(&bad_dec),
                id,
                &mut matching_blocked_fold,
                &grants,
            ),
            Err(Error::Unaudited(_))
        ));
    }
}

#[test]
fn b2_ran_text_path_and_orphan_mismatches_refuse() {
    let (grants, id, end) = synth_audit_fixture();
    let ran_log = synth_allowed_log(
        id,
        "c_txt",
        "write_file",
        json!({"path": "note.txt"}),
        Some("wrote 2 bytes to note.txt"),
        false,
    );
    let make_wf_fold = |text: &str| {
        let mut fold = Fold::default();
        fold.ran.insert(
            "c_txt".into(),
            fold::RanTool {
                tool_name: Some("write_file".into()),
                command: None,
                path: Some("note.txt".into()),
                text: text.into(),
            },
        );
        fold
    };
    let ok_dec = synth_path_decision("c_txt", "write_file", None, Some("note.txt"), "allow");
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&ran_log),
            &mut Cursor::new(&ok_dec),
            id,
            &mut make_wf_fold("wrote 3 bytes to note.txt"),
            &grants,
        ),
        Err(Error::Unaudited(cid)) if cid == "c_txt"
    ));
    let wrong_path_dec =
        synth_path_decision("c_txt", "write_file", None, Some("other.txt"), "allow");
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&ran_log),
            &mut Cursor::new(&wrong_path_dec),
            id,
            &mut make_wf_fold("wrote 2 bytes to note.txt"),
            &grants,
        ),
        Err(Error::Unaudited(_))
    ));
    let orphan_log = [
        synth_result(id, "c_orphan", &synth_shell_result("ls -1")),
        end,
    ]
    .join("\n");
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&orphan_log),
            &mut (&b""[..]),
            id,
            &mut Fold::default(),
            &grants,
        ),
        Err(Error::Unaudited(cid)) if cid == "c_orphan"
    ));
}
