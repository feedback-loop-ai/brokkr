use std::fs;
use std::io::Cursor;

use serde_json::{json, Value};
use uuid::Uuid;

use super::launch::Pin;
mod bound_words;
mod corpus;
mod host_temp;
mod kept;
mod live_tools;
mod live_wire;
mod output_refs;
mod round10;
mod round11;
mod round12;
mod round16;
mod round5;
mod round6;
mod round7;
mod round8;
mod round9;
mod synth;
mod tool_failures;

use super::*;
use crate::adapter_data::AdapterKind;
use crate::adapters::probe::ProbeAnswer;
use crate::adapters::tests::{binding, executable};
use crate::drivers::tests::helpers::{adapter_recording, launch_ctx, strings};
use crate::drivers::SeatArgv;
use synth::{synth_committed, synth_output};

pub(crate) const PIN: &str = "muse-spark-1.3";
pub(super) const LIVE_SESSION: &str = "0199bbbb-0000-7000-8000-000000000001";
pub(super) const UPDATED_SESSION: &str = "01a26cb1-1a67-74b2-a511-eeb987b4fb15";

pub(crate) fn stream_response_ids(rows: &str) -> Vec<String> {
    rows.lines()
        .filter_map(|line| {
            let row: Value = serde_json::from_str(line).ok()?;
            if row["payload"]["event"]["details"]["phase"] != "stream_succeeded" {
                return None;
            }
            row["payload"]["event"]["details"]["facets"]
                .as_array()?
                .iter()
                .find(|facet| facet["kind"] == "producer")?["detail"]["response_id"]
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

pub(crate) fn recording(name: &str) -> String {
    adapter_recording("../../docs/evidence/adapters/muse-code-1-4", name)
}

fn folded(rows: &str, pin: &str) -> Fold {
    let mut fold = Fold::default();
    for row in rows.lines() {
        fold.read(row.as_bytes(), pin)
            .unwrap_or_else(|error| panic!("{error}: {row}"));
    }
    fold
}

fn recorded_decisions(hooks: &str, allow_bash: &[&str]) -> String {
    hooks
        .lines()
        .map(|line| {
            let event: Value = serde_json::from_str(line).unwrap();
            let tool = event["tool_name"].as_str().unwrap();
            let command = event["tool_input"]
                .get("command")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let path = event["tool_input"]
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let workdir = event["tool_input"]
                .get("workdir")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let decision = match command.as_deref() {
                Some(cmd) if allow_bash.contains(&cmd) => "allow",
                Some(_) => "deny",
                None => "allow",
            };
            let mut row = json!({
                "session": event["session_id"],
                "call": event["tool_use_id"],
                "tool": tool,
                "command": command,
                "path": path,
                "decision": decision,
            });
            if let Some(dir) = workdir {
                row["workdir"] = json!(dir);
            }
            row.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn updated_seat_fixture() -> (Uuid, String, String, Fold) {
    let fold = folded(&recording("seat-hook-gate-updated.stdout"), PIN);
    let id = fold.session.unwrap();
    let log = recording("seat-hook-gate-updated.session.jsonl");
    let decisions = recorded_decisions(&recording("seat-hook-gate-updated.gate.txt"), &["ls -1"]);
    (id, log, decisions, fold)
}

fn audit_rows(
    log: &mut dyn std::io::BufRead,
    decisions: &mut dyn std::io::BufRead,
    session: Uuid,
    fold: &mut Fold,
    grants: &[gate::Grant],
) -> Result<(), Error> {
    let mut raw = String::new();
    loop {
        let mut line = String::new();
        let read = log.read_line(&mut line).map_err(|_| Error::SessionLog)?;
        if read == 0 {
            break;
        }
        raw.push_str(&line);
    }
    fold.stream_responses = raw
        .lines()
        .filter_map(|line| {
            let row: Value = serde_json::from_str(line).ok()?;
            (row["payload_type"] == "runtime.session"
                && row["payload"]["event"]["kind"] == "model_response_created")
                .then(|| {
                    row["payload"]["event"]["response_id"]
                        .as_str()
                        .map(str::to_owned)
                })
                .flatten()
        })
        .collect();
    let turn = proof::TurnAudit {
        session,
        pin: PIN,
        fold: &*fold,
        grants,
    };
    let loaded = proof::read_session_log(&mut Cursor::new(raw.as_bytes()), session, PIN)?;
    proof::audit_session_log(&loaded, decisions, &turn, None)
}

#[test]
fn muse_dispatch_receives_resume_offers() {
    use crate::drivers::Driver;
    let driver = Driver::of(AdapterKind::Muse);
    assert_eq!(driver, Driver::Muse(MuseDriver));
    assert_eq!(driver.binary_override(), Override::MuseBin);
    assert_eq!(driver.driver_name(), "muse-code");
    assert_eq!(driver.provider_name(), "muse");
    assert!(!driver.advertises_probe());
    assert!(driver.supports_resume());
    assert_eq!(
        MuseDriver.transcript_kind(),
        crate::adapter_data::TranscriptKind::None
    );
}

#[test]
fn live_turns_fold_final_text_and_tokens() {
    let ready = folded(
        &recording("live-04-model-muse-spark-1.2-low.ndjson"),
        "muse-spark-1.2",
    );
    assert_eq!(ready.answer(0, b"").unwrap(), "READY");
    assert_eq!(ready.expected_steps().unwrap().0, 1);
    let tools = folded(&recording("live-02-tools.ndjson"), PIN);
    assert_eq!(
        tools.answer(0, b"").unwrap(),
        "Created [probe.txt](/var/tmp/probe-muse/work/live-tools/probe.txt) with `hello`.\n\nOutput of `ls -1 && id -u`:\n\n```\nprobe.txt\n1000\n```\n"
    );
    assert_eq!(tools.expected_steps().unwrap().0, 3);
    let totals = tools.usage.as_ref().unwrap().record();
    assert_eq!(totals["input_tokens"], 96_175);
    assert_eq!(totals["cache_read_tokens"], 63_842);
    assert_eq!(totals["output_tokens"], 308);
    assert_eq!(totals["reasoning_output_tokens"], 97);
    assert_eq!(totals.get("total_cost_usd"), None);
}

#[test]
fn three_gate_denials_still_allow_the_completed_turn() {
    let turn = folded(&recording("seat-hook-gate-updated.stdout"), PIN);
    assert_eq!(turn.blocked.len(), 3);
    assert_eq!(turn.expected_steps().unwrap().0, 7);
    let bash_cmds = turn
        .ran
        .values()
        .filter_map(|ran| ran.command.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(bash_cmds, ["ls -1", "ls -1"]);
    assert!(turn
        .answer(0, b"")
        .unwrap()
        .starts_with("Done. Created [note.txt]"));
}

#[test]
fn last_terminal_failed_and_empty_answer_refuse_even_on_successful_exit() {
    let rows = recording("live-02-tools.ndjson");
    let mut turn = folded(&rows, PIN);
    let id = turn.session.unwrap();
    let empty = envelope(
        id,
        "run.terminal.completed",
        json!({"command_id": id.to_string(), "kind": "run_terminal", "reason": null, "run_stream": {"id": id.to_string(), "kind": "run"}, "terminal": "completed", "text": "   \n"}),
    );
    turn.read(empty.as_bytes(), PIN).unwrap();
    assert!(matches!(turn.answer(0, b""), Err(Error::EmptyAnswer)));

    let row = envelope(
        id,
        "run.terminal.failed",
        json!({"command_id": id.to_string(), "kind": "run_terminal", "reason": "lost connection", "run_stream": {"id": id.to_string(), "kind": "run"}, "terminal": "failed", "text": ""}),
    );
    turn.read(row.as_bytes(), PIN).unwrap();
    assert!(matches!(turn.answer(0, b""), Err(Error::Failed(words)) if words == "lost connection"));
    assert_eq!(
        turn.answer(1, b"").unwrap_err().to_string(),
        "muse refused with exit 1: lost connection"
    );
}

#[test]
fn absent_and_unknown_terminals_refuse() {
    let rows = recording("live-02-tools.ndjson");
    let (beginning, _) = rows.trim_end().rsplit_once('\n').unwrap();
    let mut turn = folded(beginning, PIN);
    assert!(matches!(turn.answer(0, b""), Err(Error::MissingTerminal)));
    let row = envelope(turn.session.unwrap(), "run.terminal.new", json!({}));
    turn.read(row.as_bytes(), PIN).unwrap();
    assert!(
        matches!(turn.answer(0, b""), Err(Error::UnknownTerminal(tag)) if tag == "run.terminal.new")
    );
}

#[test]
fn stream_refuses_second_model_in_usage_or_provider_status() {
    let rows = recording("live-04-model-muse-spark-1.2-low.ndjson");
    for (from, to, expected_served) in [
        (
            r#""model":"muse-spark-1.2","provider":"meta""#,
            r#""model":"muse-spark-1.2-contributor","provider":"meta""#,
            "muse-spark-1.2-contributor",
        ),
        (
            r#""models":[{"#,
            r#""models":[{"model":"muse-wonder-1.0","calls":1,"input_tokens":1,"cached_tokens":0,"output_tokens":1,"reasoning_tokens":0},{"#,
            "muse-wonder-1.0",
        ),
    ] {
        let mut fold = Fold::default();
        let err = rows
            .replace(from, to)
            .lines()
            .try_for_each(|row| fold.read(row.as_bytes(), "muse-spark-1.2"))
            .unwrap_err();
        assert!(matches!(
            err,
            Error::Model { expected, served }
                if expected == "muse-spark-1.2" && served == expected_served
        ));
    }
}

#[test]
fn recorded_usage_and_launch_errors_are_refusals() {
    for case in [
        "err-no-credential",
        "err-corrupt-credential",
        "err-corrupt-credential-2",
        "err-bad-api-key-env",
        "err-hidden-model",
        "err-bad-flag",
        "echo-prompt-empty-file",
        "echo-prompt-empty-string",
        "echo-prompt-empty",
        "echo-prompt-file-and-arg",
        "echo-prompt-stdin",
        "cap-effort-muse-spark-1.3-bogus",
        "cap-effort-muse-spark-1.3-none",
    ] {
        let code = recording(&format!("{case}.exit")).trim().parse().unwrap();
        let err = recording(&format!("{case}.stderr"));
        let turn = folded(&recording(&format!("{case}.ndjson")), PIN);
        let reason = err.lines().next().unwrap();
        let error = turn.answer(code, err.as_bytes()).unwrap_err();
        match case {
            "err-no-credential" | "err-corrupt-credential" | "err-corrupt-credential-2" => {
                assert!(matches!(error, Error::Credential), "{case}: {error:?}");
                let msg = error.to_string();
                assert!(msg.contains("run muse login"), "{case}: {msg}");
                assert!(
                    !msg.contains("auth.json") && !msg.contains("expected ident"),
                    "{case}: {msg}"
                );
            }
            _ => assert!(
                matches!(error, Error::Exit { code: actual, reason: ref text }
                if actual == code && text == reason),
                "{case}: {error:?}"
            ),
        }
    }
}

#[test]
fn recorded_http_errors_and_headless_denial_are_refusals() {
    for (name, pin, status) in [
        ("err-unknown-model", "no-such-model", 404),
        ("cap-provider-error-400", PIN, 400),
        ("live-05-spark-1.2-max", "muse-spark-1.2", 400),
    ] {
        let turn = folded(&recording(&format!("{name}.ndjson")), pin);
        let stderr = recording(&format!("{name}.stderr"));
        assert!(!turn.worked, "{name}");
        assert!(
            matches!(turn.answer(1, stderr.as_bytes()), Err(Error::Provider { status: actual, reason }) if actual == status && !reason.is_empty())
        );
    }
    let turn = folded(&recording("cap-bash-disable-sandbox.ndjson"), PIN);
    assert!(
        matches!(turn.answer(0, b""), Err(Error::ToolDenied(text)) if text.contains("this headless run"))
    );
}

#[test]
fn recorded_reminder_call_refuses_the_turn() {
    let turn = folded(&recording("live-01-default-json.ndjson"), "muse-wonder-1.0");
    assert!(matches!(turn.answer(0, b""), Err(Error::Hidden)));
}

fn envelope(id: Uuid, tag: &str, payload: Value) -> String {
    json!({
        "causation_id": null,
        "durability": "durable",
        "id": id.to_string(),
        "payload": payload,
        "payload_schema_version": 1,
        "payload_type": tag,
        "record_type": "event",
        "recorded_at": 1_700_000_000_000_000_i64,
        "schema_version": 1,
        "sequence": 1,
        "stream": {"id": id.to_string(), "kind": "session"}
    })
    .to_string()
}

pub(crate) fn first_export() -> Value {
    first_export_from("live-l2-export.json")
}

pub(super) fn first_export_from(name: &str) -> Value {
    let mut export: Value = serde_json::from_str(&recording(name)).unwrap();
    let events = export["events"].as_array_mut().unwrap();
    let end = events
        .iter()
        .map(|event| &event["envelope"])
        .position(|row| row["payload_type"] == "session.end")
        .unwrap();
    events.truncate(end + 1);
    export
}

fn assert_export_model_mismatch(doc: &Value, id: Uuid, expected_served: &str, label: &str) {
    let bytes = serde_json::to_vec(doc).unwrap();
    let err = proof::verify_export(&mut bytes.as_slice(), id, PIN, 7).unwrap_err();
    assert!(
        matches!(
            &err,
            Error::Model { expected, served } if expected == PIN && served == expected_served
        ),
        "{label}: {err}"
    );
}

fn assert_mutated_export_refused(
    updated: &Value,
    id: Uuid,
    label: &str,
    mutate: impl FnOnce(&mut Value),
) {
    let mut mutated = updated.clone();
    mutate(&mut mutated);
    let bytes = serde_json::to_vec(&mutated).unwrap();
    assert!(
        matches!(
            proof::verify_export(&mut bytes.as_slice(), id, PIN, 7),
            Err(Error::Export)
        ),
        "mutated export ({label}) was unexpectedly accepted"
    );
}

#[test]
fn export_accepts_live_only_gaps_and_tool_less_turns_and_refuses_every_other_defect() {
    let id = LIVE_SESSION.parse().unwrap();
    let export = first_export().to_string();
    assert_eq!(
        proof::verify_export(&mut export.as_bytes(), id, PIN, 1)
            .unwrap()
            .step_count()
            .unwrap(),
        1
    );
    let refused =
        proof::verify_export(&mut export.as_bytes(), id, "muse-wonder-1.0", 1).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "muse pin 'muse-wonder-1.0' differs from reported model 'muse-spark-1.3'"
    );
    let contributor = export.replace(PIN, "muse-spark-1.3-contributor");
    assert!(
        matches!(proof::verify_export(&mut contributor.as_bytes(), id, PIN, 1), Err(Error::Model { expected, served }) if expected == PIN && served == "muse-spark-1.3-contributor")
    );
    let mixed = recording("live-l2-export.json");
    assert!(
        matches!(proof::verify_export(&mut mixed.as_bytes(), id, PIN, 3), Err(Error::Model { served, .. }) if served == "muse-ember-1.1")
    );
    assert!(matches!(
        proof::verify_export(&mut (&b"{"[..]), id, PIN, 1),
        Err(Error::Export)
    ));

    // Accept fixture with live-only tool-output deltas: 4 gaps, all 7 steps kept.
    let updated_id = UPDATED_SESSION.parse().unwrap();
    let updated_raw = recording("seat-hook-gate-updated.export.json");
    assert_eq!(
        proof::verify_export(&mut updated_raw.as_bytes(), updated_id, PIN, 7)
            .unwrap()
            .step_count()
            .unwrap(),
        7
    );

    let updated: Value = serde_json::from_str(&updated_raw).unwrap();
    let gap_idx = updated["events"]
        .as_array()
        .unwrap()
        .iter()
        .position(|event| event["kind"] == "gap")
        .unwrap();

    assert_mutated_export_refused(&updated, updated_id, "marker", |doc| {
        doc["events"][gap_idx]["marker"] = json!("truncated");
    });
    assert_mutated_export_refused(&updated, updated_id, "omission_class", |doc| {
        doc["events"][gap_idx]["omitted_record"]["omission_class"] = json!("other_v1");
    });
    assert_mutated_export_refused(&updated, updated_id, "durability", |doc| {
        doc["events"][gap_idx]["omitted_record"]["durability"] = json!("durable");
    });
    assert_mutated_export_refused(&updated, updated_id, "record_type", |doc| {
        doc["events"][gap_idx]["omitted_record"]["record_type"] = json!("event");
    });
    assert_mutated_export_refused(&updated, updated_id, "omitted_live_only", |doc| {
        doc["diagnostics"]["omitted_live_only"] = json!(3);
    });
    assert_mutated_export_refused(&updated, updated_id, "duplicate_records", |doc| {
        doc["diagnostics"]["duplicate_records"] = json!(1);
    });
    assert_mutated_export_refused(&updated, updated_id, "unknown_payload_kinds", |doc| {
        doc["diagnostics"]["unknown_payload_kinds"] = json!(1);
    });
    assert_mutated_export_refused(&updated, updated_id, "unparseable_lines", |doc| {
        doc["diagnostics"]["unparseable_lines"] = json!(1);
    });
    assert_mutated_export_refused(&updated, updated_id, "saw_history_gap", |doc| {
        doc["sessions"][0]["saw_history_gap"] = json!(false);
    });
    assert_mutated_export_refused(&updated, updated_id, "missing_model_completed", |doc| {
        let events = doc["events"].as_array_mut().unwrap();
        let pos = events
            .iter()
            .position(|event| event["envelope"]["payload"]["event"]["kind"] == "model_completed")
            .unwrap();
        events.remove(pos);
    });

    assert!(matches!(
        proof::verify_export(&mut updated_raw.as_bytes(), updated_id, PIN, 8),
        Err(Error::Export)
    ));
}

#[test]
fn export_refuses_header_envelope_retained_frame_and_zero_step_defects() {
    let updated_id = UPDATED_SESSION.parse().unwrap();
    let updated: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    let record_idx = updated["events"]
        .as_array()
        .unwrap()
        .iter()
        .position(|event| event["kind"] == "record")
        .unwrap();

    assert_mutated_export_refused(&updated, updated_id, "no_sessions", |doc| {
        doc["sessions"] = json!([])
    });
    assert_mutated_export_refused(&updated, updated_id, "bad_export_schema", |doc| {
        doc["export_schema_version"] = json!(2)
    });
    assert_mutated_export_refused(&updated, updated_id, "wrong_session_id", |doc| {
        doc["sessions"][0]["session_id"] = json!(LIVE_SESSION)
    });
    assert_mutated_export_refused(&updated, updated_id, "gap_count_mismatch", |doc| {
        doc["diagnostics"]["gaps"] = json!(5);
        doc["diagnostics"]["omitted_live_only"] = json!(5);
    });
    assert_mutated_export_refused(&updated, updated_id, "bad_envelope_schema", |doc| {
        doc["events"][record_idx]["envelope"]["schema_version"] = json!(2);
    });
    assert_mutated_export_refused(&updated, updated_id, "wrong_envelope_session", |doc| {
        doc["events"][record_idx]["envelope"]["stream"]["id"] = json!(LIVE_SESSION);
    });
    assert_mutated_export_refused(&updated, updated_id, "bad_retained_frame_gap", |doc| {
        doc["events"].as_array_mut().unwrap().push(json!({
            "kind": "retained_frame",
            "envelope": {
                "schema_version": 1,
                "stream": {"id": UPDATED_SESSION},
                "retained_marker": "truncated",
                "omitted_record": {"durability": "durable", "omission_class": "other", "record_type": "event"}
            }
        }));
    });
    let mut zero_steps = updated.clone();
    zero_steps["events"]
        .as_array_mut()
        .unwrap()
        .retain(|event| event["envelope"]["payload"]["event"]["kind"] != "model_completed");
    let zero_bytes = serde_json::to_vec(&zero_steps).unwrap();
    assert!(matches!(
        proof::verify_export(&mut zero_bytes.as_slice(), updated_id, PIN, 0),
        Err(Error::Export)
    ));
}

#[test]
fn export_refuses_conflicting_or_unchecked_durable_models() {
    let updated_id = UPDATED_SESSION.parse().unwrap();
    let updated: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    // Q1: mutating a durable `runtime.session` status row's producer model refuses, naming both.
    let status_idx = status_event_index(&updated);
    let mut bad_status = updated.clone();
    for facet in bad_status["events"][status_idx]["envelope"]["payload"]["event"]["details"]
        ["facets"]
        .as_array_mut()
        .unwrap()
    {
        if facet["detail"]["model"].is_string() {
            facet["detail"]["model"] = json!("muse-wonder-1.0");
        }
    }
    let bad_status_bytes = serde_json::to_vec(&bad_status).unwrap();
    let status_err =
        proof::verify_export(&mut bad_status_bytes.as_slice(), updated_id, PIN, 7).unwrap_err();
    assert!(
        matches!(
            &status_err,
            Error::Model { expected, served } if expected == PIN && served == "muse-wonder-1.0"
        ),
        "{status_err}"
    );
    assert!(status_err.to_string().contains(PIN));
    assert!(status_err.to_string().contains("muse-wonder-1.0"));

    // Q1: mutating metadata / intake durable rows refuses naming both models.
    for (tag, ptr) in [
        ("runtime.session.metadata", "/record/model_id"),
        (
            "runtime.command_intake.received",
            "/record/command/session_metadata/model_id",
        ),
        (
            "runtime.session_start.intake_v3",
            "/payload/session_metadata/model_id",
        ),
    ] {
        let mut mutated = updated.clone();
        let ev = mutated["events"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|event| event["envelope"]["payload_type"] == tag)
            .unwrap();
        *ev["envelope"]["payload"].pointer_mut(ptr).unwrap() = json!("muse-ember-1.1");
        let bytes = serde_json::to_vec(&mutated).unwrap();
        assert!(
            matches!(
                proof::verify_export(&mut bytes.as_slice(), updated_id, PIN, 7),
                Err(Error::Model { expected, served })
                    if expected == PIN && served == "muse-ember-1.1"
            ),
            "{tag}"
        );
    }
}

#[test]
fn export_refuses_unknown_durable_rows_carrying_model_fields() {
    let updated_id = UPDATED_SESSION.parse().unwrap();
    let updated: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    // Q1: unknown durable rows carrying a `model` or `model_id` fail closed naming the row.
    for (payload_type, payload, expected_row) in [
        (
            "runtime.session",
            json!({"event": {"kind": "future_model_note", "detail": {"model": "muse-wonder-1.0"}}}),
            "runtime.session:future_model_note",
        ),
        (
            "runtime.session",
            json!({"detail": [{"model_id": "muse-wonder-1.0"}]}),
            "runtime.session",
        ),
        (
            "runtime.future_record",
            json!({"record": {"model": "muse-wonder-1.0"}}),
            "runtime.future_record",
        ),
    ] {
        let mut mutated = updated.clone();
        mutated["events"].as_array_mut().unwrap().push(json!({
            "kind": "record",
            "envelope": {
                "schema_version": 1,
                "stream": {"id": UPDATED_SESSION},
                "payload_type": payload_type,
                "payload": payload,
            }
        }));
        assert_export_model_mismatch(&mutated, updated_id, "muse-wonder-1.0", expected_row);
    }
}

#[test]
fn audit_over_recorded_session_logs_and_unadmitted_tools() {
    let grants = [gate::Grant::parse("ls").unwrap()];

    // Accept fixture: recorded seat-hook-gate-updated.session.jsonl with its decisions.
    let (updated_id, updated_log, updated_decisions, mut updated_fold) = updated_seat_fixture();
    audit_rows(
        &mut Cursor::new(&updated_log),
        &mut Cursor::new(&updated_decisions),
        updated_id,
        &mut updated_fold,
        &grants,
    )
    .unwrap();

    // Refuse: remove the first `ls -1` allow from the decision log -> names `ls -1`.
    let without_first_allow = updated_decisions
        .lines()
        .skip(1)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&updated_log),
            &mut Cursor::new(&without_first_allow),
            updated_id,
            &mut updated_fold,
            &grants,
        ),
        Err(Error::Unaudited(label))
            if label == "ls -1 (call_01a26cb139a3746bb6a143b167ebcf85)"
    ));

    // Refuse: remove the `write_file` allow -> names `write_file (<call_id>)`.
    let without_write_allow = updated_decisions
        .lines()
        .filter(|line| !line.contains("\"write_file\""))
        .collect::<Vec<_>>()
        .join(
            "
",
        );
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&updated_log),
            &mut Cursor::new(&without_write_allow),
            updated_id,
            &mut updated_fold,
            &grants,
        ),
        Err(Error::Unaudited(label))
            if label == "write_file (call_01a26cb1867b71a1bb0622e43bb938d6)"
    ));

    // Refuse: recorded seat-hook-gate.session.jsonl (bare allows, hooks failed) even with decisions.
    let mut bare_fold = folded(&recording("seat-hook-gate.ndjson"), PIN);
    let bare_id = bare_fold.session.unwrap();
    let bare_log = recording("seat-hook-gate.session.jsonl");
    let bare_decisions = recorded_decisions(&recording("seat-hook-gate.gate.txt"), &["ls -1"]);
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&bare_log),
            &mut Cursor::new(&bare_decisions),
            bare_id,
            &mut bare_fold,
            &grants,
        ),
        Err(Error::HookFailed(call))
            if call == "ls -1 (call_01a26aaf6134703193f152e2c0aeef92)"
    ));

    // Refuse: recorded seat-hook-missing.session.jsonl (missing hook binary).
    let mut missing_fold = folded(&recording("seat-hook-missing.ndjson"), PIN);
    let missing_id = missing_fold.session.unwrap();
    let missing_log = recording("seat-hook-missing.session.jsonl");
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&missing_log),
            &mut (&b""[..]),
            missing_id,
            &mut missing_fold,
            &grants,
        ),
        Err(Error::HookFailed(call))
            if call == "ls -1 (call_01a26aafb94072e7b86a18ef2dbfa315)"
    ));

    // Refuse: unreadable session log.
    assert!(matches!(
        audit_rows(
            &mut (&b"{"[..]),
            &mut Cursor::new(&updated_decisions),
            updated_id,
            &mut updated_fold,
            &grants,
        ),
        Err(Error::SessionLog)
    ));
}

#[test]
fn audit_cross_check_refuses_mismatched_tool_name_between_stdout_and_session_log() {
    let grants = [gate::Grant::parse("ls").unwrap()];
    let (updated_id, updated_log, updated_decisions, mut updated_fold) = updated_seat_fixture();
    let write_call = "call_01a26cb1867b71a1bb0622e43bb938d6";
    let forged_log = updated_log.replace("\"write_file\"", "\"read_file\"");
    let forged_decisions = updated_decisions.replace("\"write_file\"", "\"read_file\"");
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&forged_log),
            &mut Cursor::new(&forged_decisions),
            updated_id,
            &mut updated_fold,
            &grants,
        ),
        Err(Error::Unaudited(call_id)) if call_id == write_call
    ));
    let mut monitor_fold = folded(&recording("seat-hook-gate-updated.stdout"), PIN);
    monitor_fold.ran.get_mut(write_call).unwrap().tool_name = Some("monitor".into());
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&forged_log),
            &mut Cursor::new(&forged_decisions),
            updated_id,
            &mut monitor_fold,
            &grants,
        ),
        Err(Error::Unaudited(call_id)) if call_id == write_call
    ));
}

#[test]
fn audit_refuses_monitor_and_workflow_calls_even_without_bash() {
    let grants = [gate::Grant::parse("ls").unwrap()];
    let mut base_fold = folded(
        &recording("live-04-model-muse-spark-1.2-low.ndjson"),
        "muse-spark-1.2",
    );
    let base_id = base_fold.session.unwrap();
    for (tool, args, expected_tool) in [
        ("monitor", r#"{"command":"date"}"#, "monitor"),
        ("workflow", r#"{"prompt":"child"}"#, "workflow"),
        ("search", r#"{"query":"needle"}"#, "search"),
        ("edit_file", r#"{"path":"a.txt"}"#, "edit_file"),
    ] {
        let call_id = format!("call_{tool}_1");
        let committed = synth_committed(base_id, &call_id, tool, Value::String(args.into()));
        let result = synth_result(base_id, &call_id, &synth_shell_result("date"));
        let end = synth_session_end(base_id);
        let log = format!("{committed}\n{result}\n{end}\n");
        assert!(matches!(
            audit_rows(
                &mut Cursor::new(&log),
                &mut (&b""[..]),
                base_id,
                &mut base_fold,
                &grants,
            ),
            Err(Error::UnauditedTool(name)) if name == expected_tool
        ));
    }
}

fn stage_muse_fixture(root: &std::path::Path) -> std::path::PathBuf {
    let auth = root.join(".config/muse/auth.json");
    fs::create_dir_all(auth.parent().unwrap()).unwrap();
    fs::write(&auth, "{}").unwrap();
    for (file, name) in [
        ("stream.ndjson", "seat-hook-gate-updated.stdout"),
        ("session.jsonl", "seat-hook-gate-updated.session.jsonl"),
        ("export.json", "seat-hook-gate-updated.export.json"),
        ("err400.ndjson", "cap-provider-error-400.ndjson"),
        ("err400.stderr", "cap-provider-error-400.stderr"),
    ] {
        fs::write(root.join(file), recording(name)).unwrap();
    }
    let decisions = recorded_decisions(&recording("seat-hook-gate-updated.gate.txt"), &["ls -1"]);
    fs::write(root.join("decisions.jsonl"), decisions).unwrap();
    executable(
        root,
        "fake-muse",
        &format!(
            r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo "muse 1.4.28"; exit 0; fi
if [ "$1" = export ]; then
    printf '%s' "${{SEAT_TURN_SECRET:-unset}}" > export-env.txt
    cp export.json "$5"; exit 0
fi
if [ -f fail400 ]; then
    cat err400.stderr >&2
    cat err400.ndjson
    exit 1
fi
printf '%s' "${{SEAT_TURN_SECRET:-unset}}" > turn-env.txt
cp decisions.jsonl "$HOME/decisions.jsonl"
d="$XDG_DATA_HOME/muse/sessions/2026/12/13/{UPDATED_SESSION}"
mkdir -p "$d"
cp session.jsonl "$d/session.jsonl"
cat stream.ndjson
"#
        ),
    )
}

#[test]
fn muse_driver_execute_delivers_masked_answer_secret_env_and_typed_400_refusal() {
    // Another test's fork holds a copy of the lock until its exec.
    if !crate::process::in_its_own_engine("drivers::muse::tests::muse_driver_execute_delivers_masked_answer_secret_env_and_typed_400_refusal") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fake = stage_muse_fixture(root);
    let extra = strings(&[MODEL_FLAG, PIN, EFFORT_FLAG, "low", gate::GRANTS_FLAG, "ls"]);
    let seat = SeatArgv::parse_for(AdapterKind::Muse, &extra);
    let input = json!({"workdir": root, "scratch_dir": root.join("scratch")});
    let bindings = [
        binding("NOTE", "note.txt"),
        binding("SEAT_TURN_SECRET", "muse-secret-value"),
    ];
    let ctx = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings.into()),
        ..launch_ctx(
            fake.to_str().unwrap(),
            &seat,
            root.to_str().unwrap(),
            &input,
        )
    };
    let exec_turn = |grants: Vec<gate::Grant>| run_muse_turn(&ctx, root, grants);
    let (inv, emitted) = exec_turn(vec![gate::Grant::parse("ls").unwrap()]);
    assert_eq!(inv.exit_code, 0);
    assert_eq!(inv.refusal, None);
    let answer = inv.answer.as_ref().unwrap()["text"].as_str().unwrap();
    assert!(
        answer.starts_with("Done. Created [[secret:NOTE]]"),
        "{answer}"
    );
    assert_eq!(emitted, [Step::TurnCompleted]);
    assert_eq!(
        fs::read_to_string(root.join("turn-env.txt")).unwrap(),
        "muse-secret-value"
    );
    assert_eq!(
        fs::read_to_string(root.join("export-env.txt")).unwrap(),
        "muse-secret-value"
    );

    // Recorded HTTP 400 before any model output becomes a typed PreSessionRefusal.
    fs::write(root.join("fail400"), "").unwrap();
    let (refused, emitted) = exec_turn(Vec::new());
    assert_pre_session_refusal(refused, emitted, Some(400), "API error 400");
}

fn assert_pre_session_refusal(
    refused: Invocation,
    emitted: Vec<Step>,
    status: Option<i64>,
    needle: &str,
) {
    assert_eq!(refused.exit_code, 1);
    assert_eq!(refused.answer, None);
    assert!(emitted.is_empty());
    let refusal = refused.refusal.unwrap();
    assert_eq!(
        (refusal.class(), refusal.status()),
        (RefusalClass::Other, status)
    );
    assert!(refusal.words().contains(needle), "{refusal:?}");
}

#[test]
fn muse_driver_execute_delivers_corrupt_credential_as_typed_refusal() {
    let (dir, input) = temp_home();
    let root = dir.path();
    fs::write(
        root.join("errcred.stderr"),
        recording("err-corrupt-credential.stderr"),
    )
    .unwrap();
    let fake = executable(
        root,
        "fake-muse-cred",
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo \"muse 1.4.28\"; exit 0; fi\ncat errcred.stderr >&2\nexit 1\n",
    );
    let seat = pinned_seat();
    let ctx = launch_ctx(
        fake.to_str().unwrap(),
        &seat,
        root.to_str().unwrap(),
        &input,
    );
    let (refused, emitted) = run_muse_turn(&ctx, root, Vec::new());
    assert_pre_session_refusal(refused, emitted, None, "run muse login");
    assert_eq!(
        super::pre_session_status(&Error::MissingTerminal, false),
        None
    );
}

pub(super) fn pinned_seat() -> SeatArgv {
    SeatArgv::parse_for(
        AdapterKind::Muse,
        &strings(&[MODEL_FLAG, PIN, EFFORT_FLAG, "low"]),
    )
}

pub(super) fn temp_home() -> (tempfile::TempDir, Value) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join(".config/muse")).unwrap();
    fs::write(root.join(".config/muse/auth.json"), "{}").unwrap();
    let input = json!({"workdir": root, "scratch_dir": root.join("scratch")});
    (dir, input)
}

fn with_driver_run<R>(f: impl FnOnce(&mut DriverRun<'_>) -> R) -> R {
    let mut probe = ProbeAnswer::new(false);
    let mut emit = |_: &Emitted| {};
    let mut stage = |_: &str| unreachable!();
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
    f(&mut run)
}

pub(super) fn stage_test_plan(
    ctx: &LaunchContext<'_>,
    root: &std::path::Path,
    grants: Vec<gate::Grant>,
) -> Plan {
    Plan::stage_with(
        ctx,
        Pin::read(ctx).unwrap(),
        grants,
        None,
        root,
        std::path::Path::new("/engine/brokkr"),
        &|_| None,
    )
    .unwrap()
}

pub(super) fn synth_shell_result(command: &str) -> String {
    json!({
        "chunk_id": "ch1",
        "command": command,
        "description": "list",
        "exit_code": 0,
        "original_output_bytes": 0,
        "original_output_tokens": 0,
        "output": "",
        "terminal_status": "completed",
        "truncated": false
    })
    .to_string()
}

fn ran_fold(call_id: &str, tool: &str, command: &str) -> Fold {
    let mut fold = Fold::default();
    fold.ran.insert(
        call_id.into(),
        fold::RanTool {
            tool_name: Some(tool.into()),
            command: Some(command.into()),
            path: None,
            text: synth_shell_result(command),
        },
    );
    fold
}

fn run_muse_turn(
    ctx: &LaunchContext<'_>,
    root: &std::path::Path,
    grants: Vec<gate::Grant>,
) -> (Invocation, Vec<Step>) {
    let plan = stage_test_plan(ctx, root, grants);
    let mut probe = ProbeAnswer::new(false);
    let mut emitted = Vec::new();
    let mut emit = |row: &Emitted| emitted.push(row.step);
    let mut stage = |_: &str| unreachable!();
    let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
    (
        MuseDriver
            .execute(Launch::Ready(Box::new(plan)), ctx, &mut run)
            .unwrap(),
        emitted,
    )
}

#[test]
fn fold_refuses_bad_sessions_environment_denials_step_mismatches_and_missing_init() {
    let id: Uuid = UPDATED_SESSION.parse().unwrap();
    let other: Uuid = LIVE_SESSION.parse().unwrap();

    // Schema version != 1 and session change mid-stream -> Error::Session.
    let mut f = Fold::default();
    let bad_ver = json!({
        "schema_version": 2,
        "stream": {"id": UPDATED_SESSION},
        "payload_type": "run.model.configured",
        "payload": {"model_id": PIN}
    })
    .to_string();
    assert!(matches!(
        f.read(bad_ver.as_bytes(), PIN),
        Err(Error::Session)
    ));
    let init = envelope(
        id,
        "run.model.configured",
        json!({"command_id": id.to_string(), "display_label": PIN, "kind": "run_model_configured", "model_id": PIN, "profile_id": "tbh", "provider_id": "meta", "run_stream": {"id": id.to_string(), "kind": "run"}, "source": "startup"}),
    );
    f.read(init.as_bytes(), PIN).unwrap();
    let wrong_id = envelope(
        other,
        "run.terminal.completed",
        json!({"command_id": other.to_string(), "kind": "run_terminal", "reason": null, "run_stream": {"id": other.to_string(), "kind": "run"}, "terminal": "completed", "text": "ok"}),
    );
    assert!(matches!(
        f.read(wrong_id.as_bytes(), PIN),
        Err(Error::Session)
    ));

    // Recorded environment failure (T10) refuses with ToolDenied; non-headless `tool denied:` does not.
    let env_fail = folded(&recording("cap-bash-default.ndjson"), PIN);
    assert!(matches!(
        env_fail.answer(0, b""),
        Err(Error::ToolDenied(msg)) if msg.starts_with("tool failed: environment failure:")
    ));
    let mut non_headless = Fold::default();
    let denied_other = envelope(
        id,
        "tool.result",
        json!({"call_id": "c2", "command_id": id.to_string(), "kind": "tool_result", "run_stream": {"id": id.to_string(), "kind": "run"}, "text": "tool denied: custom policy"}),
    );
    non_headless.read(init.as_bytes(), PIN).unwrap();
    // F2: non-headless `tool denied:` is not a recorded tool.result form, so
    // evidence refuses it as Error::Row (while fold still exercises the
    // non-headless branch of the denial check without setting ToolDenied).
    assert!(matches!(
        non_headless.read(denied_other.as_bytes(), PIN),
        Err(Error::Row(_))
    ));
    let done = envelope(
        id,
        "run.terminal.completed",
        json!({"command_id": id.to_string(), "kind": "run_terminal", "reason": null, "run_stream": {"id": id.to_string(), "kind": "run"}, "terminal": "completed", "text": "ok"}),
    );
    non_headless.read(done.as_bytes(), PIN).unwrap();
    assert_eq!(non_headless.answer(0, b"").unwrap(), "ok");

    // Completed without run.model.configured -> Error::MissingInit.
    let mut no_init = Fold::default();
    no_init.read(done.as_bytes(), PIN).unwrap();
    assert!(matches!(no_init.answer(0, b""), Err(Error::MissingInit)));

    // expected_steps refusals: 0 completed calls, mismatch with stream_steps, mismatch with model_calls.
    for (completed_calls, model_calls, with_stream_step) in
        [(0u64, 0u64, false), (2u64, 2u64, true), (1u64, 0u64, true)]
    {
        let mut step_fold = Fold::default();
        if with_stream_step {
            let status = synth_status(
                id,
                "stream_succeeded",
                json!({"kind": "producer", "detail": {"kind": "provider_response", "provider": "meta", "response_id": "resp_synth_1"}}),
            );
            step_fold.read(status.as_bytes(), PIN).unwrap();
        }
        let usage = envelope(
            id,
            "run.usage",
            json!({
                "allowance": null,
                "calls": completed_calls,
                "cancelled_calls": 0,
                "children_included": false,
                "command_id": id.to_string(),
                "completed_calls": completed_calls,
                "failed_calls": 0,
                "kind": "run_usage",
                "run_stream": {"id": id.to_string(), "kind": "run"},
                "models": [{
                    "model": PIN,
                    "calls": model_calls,
                    "input_tokens": 1,
                    "cached_tokens": 0,
                    "output_tokens": 1,
                    "reasoning_tokens": 0
                }]
            }),
        );
        step_fold.read(usage.as_bytes(), PIN).unwrap();
        assert!(matches!(step_fold.expected_steps(), Err(Error::Export)));
    }
}

#[test]
fn fold_returns_provider_error_after_work_and_omits_detail_on_other_exits() {
    let id: Uuid = UPDATED_SESSION.parse().unwrap();
    let no_init = Fold::default();
    // Provider 400 after work began is returned as Err(Error::Provider), not PreSessionRefusal.
    let mut worked_400 = Fold::default();
    let step_ok = synth_status(
        id,
        "stream_succeeded",
        json!({"kind": "producer", "detail": {"kind": "provider_response", "provider": "meta", "response_id": "resp_synth_1"}}),
    );
    let err_400 = synth_status(
        id,
        "stream_failed",
        json!({"kind": "external_attempt", "http_status": 400}),
    );
    worked_400.read(step_ok.as_bytes(), PIN).unwrap();
    worked_400.read(err_400.as_bytes(), PIN).unwrap();
    assert!(worked_400.worked);
    assert!(matches!(
        worked_400.answer(1, b"HTTP 400"),
        Err(Error::Provider { status: 400, .. })
    ));

    // Exit code outside 1/2 omits stderr detail in Error::Exit.
    assert!(matches!(
        no_init.answer(3, b"ignored detail"),
        Err(Error::Exit { code: 3, ref reason }) if reason.is_empty()
    ));
}

#[test]
fn turn_and_driver_refuse_launch_version_spawn_stream_conclude_and_late_400() {
    use crate::adapters::stderr::{capture_reader, capture_reader_ready, WaitReady};
    use std::io::empty;

    // complete_stream checks both unread stdout and incomplete stderr.
    let mut turn = Turn {
        exit_code: 0,
        clean: true,
        unread: true,
        captured: capture_reader(empty()).take(false),
    };
    assert!(matches!(complete_stream(&turn), Err(Error::Row(_))));
    turn.unread = false;
    turn.captured = capture_reader_ready(empty(), || {
        WaitReady::Error(std::io::Error::other("stderr failed"))
    })
    .take(false);
    assert!(matches!(complete_stream(&turn), Err(Error::Stderr)));

    // export_complete checks read failure, non-zero exit, and stderr end.
    assert!(matches!(
        proof::export_complete(true, true, &StderrEnd::Eof),
        Err(Error::Export)
    ));
    assert!(matches!(
        proof::export_complete(false, false, &StderrEnd::Eof),
        Err(Error::Export)
    ));
    let bad_stderr = capture_reader_ready(empty(), || {
        WaitReady::Error(std::io::Error::other("export stderr failed"))
    })
    .take(false);
    assert!(matches!(
        proof::export_complete(false, true, bad_stderr.end()),
        Err(Error::Export)
    ));

    // plan_launch error path masks via DriverError::MaskedMuse.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bad_seat = SeatArgv::parse_for(AdapterKind::Muse, &[]);
    let empty_input = json!({});
    let bad_ctx = launch_ctx("muse", &bad_seat, root.to_str().unwrap(), &empty_input);
    assert!(matches!(
        MuseDriver.plan_launch(&bad_ctx, false),
        Err(DriverError::MaskedMuse(msg)) if msg.contains("pinned model")
    ));

    let (home_dir, input) = temp_home();
    let hroot = home_dir.path();
    let seat = pinned_seat();
    let bad_ver_bin = executable(hroot, "muse-v2", "#!/bin/sh\necho 'muse 2.0.0'\n");
    let mut v2_sealed = crate::native_controls::SealedServing::default();
    v2_sealed.isolation.servers = crate::native_controls::SealedServers::Empty;
    v2_sealed.isolation.cold = crate::native_controls::SealedAssessment::Measured;
    v2_sealed.isolation.measured_versions = vec!["1.4.28".into()];
    let v2_input = json!({
        "workdir": hroot,
        "scratch_dir": hroot.join("scratch"),
        crate::native_controls::SERVING_INPUTS: v2_sealed.value(),
    });
    let ctx_v2 = launch_ctx(
        bad_ver_bin.to_str().unwrap(),
        &seat,
        hroot.to_str().unwrap(),
        &v2_input,
    );
    let plan_v2 = stage_test_plan(
        &launch_ctx(
            bad_ver_bin.to_str().unwrap(),
            &seat,
            hroot.to_str().unwrap(),
            &input,
        ),
        hroot,
        Vec::new(),
    );
    assert!(matches!(
        with_driver_run(|run| MuseDriver.execute(Launch::Ready(Box::new(plan_v2)), &ctx_v2, run)),
        Err(DriverError::IncompatibleHarnessVersion {
            harness: "muse",
            observed,
            measured,
        }) if observed == "2.0.0" && measured == "1.4.28"
    ));
}

#[test]
fn turn_refuses_missing_binary_bad_row_late_400_conclude_and_export_spawn() {
    let (dir, input) = temp_home();
    let root = dir.path();
    let seat = pinned_seat();
    let make_plan = |bin: &std::path::Path| {
        stage_test_plan(
            &launch_ctx(bin.to_str().unwrap(), &seat, root.to_str().unwrap(), &input),
            root,
            Vec::new(),
        )
    };
    with_driver_run(|run| {
        // Missing binary fails spawn_fed_clean inside turn().
        let missing_plan = make_plan(&root.join("no-such-muse"));
        let login = missing_plan.lock().unwrap();
        let mut launch =
            |plan: &Plan| super::turn(&keep::Prepared::plain(plan), run, &[], login.as_fd());
        assert!(matches!(
            launch(&missing_plan),
            Err(Error::Spawn(Unstarted::Spawn(_)))
        ));

        // Unreadable stdout row hits fold fault inside streamed_lines.
        let bad_row_bin = executable(root, "muse-bad-row", "#!/bin/sh\nprintf '{not-json\\n'\n");
        let bad_row_plan = make_plan(&bad_row_bin);
        assert!(matches!(launch(&bad_row_plan), Err(Error::Row(_))));

        // HTTP 400 after stream_succeeded (worked == true) returns Err(Error::Provider), not Ok(refusal).
        let id: Uuid = UPDATED_SESSION.parse().unwrap();
        let late400_rows = format!(
            "{}\n{}\n",
            synth_status(
                id,
                "stream_succeeded",
                json!({"kind": "producer", "detail": {"kind": "provider_response", "provider": "meta", "response_id": "resp_synth_1"}})
            ),
            synth_status(
                id,
                "stream_failed",
                json!({"kind": "external_attempt", "http_status": 400})
            ),
        );
        fs::write(root.join("late400.ndjson"), late400_rows).unwrap();
        let late400_bin = executable(
            root,
            "muse-late400",
            "#!/bin/sh\ncat late400.ndjson\nprintf 'API error 400\\n' >&2\nexit 1\n",
        );
        let late400_plan = make_plan(&late400_bin);
        assert!(matches!(
            launch(&late400_plan),
            Err(Error::Provider { status: 400, .. })
        ));

        // Reaped child causes streamed_lines inside turn_on to return Err(Error::Conclude).
        let quick_bin = executable(root, "muse-quick", "#!/bin/sh\nexit 0\n");
        let quick_plan = make_plan(&quick_bin);
        let child = spawn_fed_clean(
            &quick_plan.argv,
            "",
            &quick_plan.workdir,
            &quick_plan.env,
            &[],
            Hints::Omit,
            Some(login.as_fd()),
        )
        .unwrap();
        let pid =
            rustix::process::Pid::from_raw(i32::try_from(child.child().id()).unwrap()).unwrap();
        let _ = rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::empty());
        assert!(matches!(
            super::turn_on(
                child,
                &keep::Prepared::plain(&quick_plan),
                run,
                &[],
                login.as_fd()
            ),
            Err(Error::Conclude(ConcludeError::Unconcluded(_)))
        ));

        // MuseDriver::execute refuses with MaskedMuse when login lock is already held.
        let busy_plan = make_plan(&quick_bin);
        let busy_ctx = launch_ctx(
            quick_bin.to_str().unwrap(),
            &seat,
            root.to_str().unwrap(),
            &input,
        );
        assert!(matches!(
            MuseDriver.execute(Launch::Ready(Box::new(busy_plan)), &busy_ctx, run),
            Err(DriverError::MaskedMuse(msg)) if msg.contains("held by another Muse seat")
        ));
        drop(login);
    });
}

#[test]
fn muse_driver_execute_masks_export_spawn_failure() {
    let (dir, input) = temp_home();
    let root = dir.path();
    // MuseDriver::execute masks turn() error when `muse export` cannot be spawned.
    fs::write(
        root.join("live-stream.ndjson"),
        recording("live-04-model-muse-spark-1.2-low.ndjson"),
    )
    .unwrap();
    let vanish_bin = executable(
        root,
        "muse-vanish",
        r#"#!/bin/sh
if [ "$1" = --version ]; then echo "muse 1.4.28"; exit 0; fi
cat live-stream.ndjson
rm -f "$0"
"#,
    );
    let spark12_extra = strings(&[MODEL_FLAG, "muse-spark-1.2", EFFORT_FLAG, "low"]);
    let spark12_seat = SeatArgv::parse_for(AdapterKind::Muse, &spark12_extra);
    let vanish_ctx = launch_ctx(
        vanish_bin.to_str().unwrap(),
        &spark12_seat,
        root.to_str().unwrap(),
        &input,
    );
    let vanish_plan = stage_test_plan(&vanish_ctx, root, Vec::new());
    assert!(matches!(
        with_driver_run(|run| MuseDriver.execute(
            Launch::Ready(Box::new(vanish_plan)),
            &vanish_ctx,
            run
        )),
        Err(DriverError::MaskedMuse(_))
    ));
}

fn synth_status(id: Uuid, phase: &str, facet: Value) -> String {
    envelope(
        id,
        "task.lifecycle.status",
        json!({"command_id": id.to_string(), "kind": "task_lifecycle", "run_stream": {"id": id.to_string(), "kind": "run"}, "task_id": id.to_string(), "task_stream": {"id": id.to_string(), "kind": "task"}, "event": {"kind": "status", "message": phase, "task_id": id.to_string(), "details": {"phase": phase, "facets": [facet]}}}),
    )
}

fn durable_run_env(id: Uuid, event: Value) -> String {
    envelope(
        id,
        "runtime.session",
        json!({"kind": "run", "run_id": id.to_string(), "source_run_record_id": id.to_string(), "source_run_record_sequence": 1, "event": event}),
    )
}

fn synth_session_end(id: Uuid) -> String {
    let raw = recording("seat-hook-gate-updated.session.jsonl");
    let mut terminal: Value = serde_json::from_str(
        raw.lines()
            .rev()
            .find(|l| l.contains(r#""kind":"terminal""#))
            .unwrap(),
    )
    .unwrap();
    terminal["stream"]["id"] = json!(id.to_string());
    let mut row: Value = serde_json::from_str(
        raw.lines()
            .rev()
            .find(|l| l.contains("session.end"))
            .unwrap(),
    )
    .unwrap();
    row["stream"]["id"] = json!(id.to_string());
    format!("{terminal}\n{row}")
}

fn synth_hook_start(id: Uuid, run_id: &str, event: &str, call_id: &str) -> String {
    durable_run_env(
        id,
        json!({"display_order": 0, "event": event, "held_call": {"task_id": format!("t_{call_id}"), "tool_call_id": call_id}, "hook_key": "k", "kind": "hook_run_started", "run_id": run_id}),
    )
}

fn synth_hook_end(
    id: Uuid,
    run_id: &str,
    event: &str,
    status: &str,
    effects: &[&str],
    err: Option<&str>,
) -> String {
    durable_run_env(
        id,
        json!({"display_order": 0, "duration_ms": 1, "effects": effects, "error": err, "event": event, "exit_code": 0, "hook_key": "k", "kind": "hook_run_terminal", "run_id": run_id, "status": status, "stderr": "", "stdout": ""}),
    )
}

fn synth_result(id: Uuid, call_id: &str, text: &str) -> String {
    durable_run_env(
        id,
        json!({"batch_id": "b1", "kind": "tool_result_batch_committed", "last_primary": {"causation_id": null, "id": "p1", "recorded_at": 1, "sequence": 1, "tool_call_index": 0}, "results": [{"estimated_prompt_tokens": 1, "text": text, "tool_call_id": call_id, "tool_call_index": 0}]}),
    )
}

fn synth_rejected(id: Uuid, origin: Value) -> String {
    envelope(
        id,
        "runtime.session",
        json!({"kind": "task", "run_id": id.to_string(), "task_id": "t1", "event": {"kind": "rejected", "origin": origin, "reason": "denied", "task_id": "t1"}}),
    )
}

fn synth_decision(sess: &str, call: &str, tool: &str, cmd: Option<&str>, decision: &str) -> String {
    json!({"session": sess, "call": call, "tool": tool, "command": cmd, "path": null, "decision": decision}).to_string()
}

#[test]
fn audit_locate_and_decision_log_defects_refuse() {
    let grants = [gate::Grant::parse("ls").unwrap()];
    let id: Uuid = UPDATED_SESSION.parse().unwrap();
    let other: Uuid = LIVE_SESSION.parse().unwrap();

    // proof::audit locate() edge cases: non-dir file, non-digit dir, sibling UUID, missing session.
    let (dir, input) = temp_home();
    let root = dir.path();
    let seat = pinned_seat();
    let ctx = launch_ctx("muse", &seat, root.to_str().unwrap(), &input);
    let plan = stage_test_plan(&ctx, root, Vec::new());
    let sessions_root = std::path::Path::new(&plan.env["XDG_DATA_HOME"]).join("muse/sessions");
    fs::create_dir_all(sessions_root.join("tmp")).unwrap();
    fs::write(sessions_root.join("session-index.db"), "").unwrap();
    fs::create_dir_all(sessions_root.join(format!("2026/12/13/{other}"))).unwrap();
    assert!(matches!(
        proof::audit(
            &keep::Prepared::plain(&plan),
            id,
            &Fold::default(),
            &proof::SessionLog::default()
        ),
        Err(Error::SessionLog)
    ));

    // PostToolUse hooks (ignored) pass beside a valid PreToolUse-allowed call.
    let end = synth_session_end(id);
    let valid_log = [
        synth_committed(
            id,
            "c1",
            "bash",
            json!({"command": "ls -1", "description": "list"}),
        ),
        synth_hook_start(id, "r1", "PreToolUse", "c1"),
        synth_hook_end(
            id,
            "r1",
            "PreToolUse",
            "completed",
            &["rewrite_selected"],
            None,
        ),
        synth_hook_start(id, "r_post", "PostToolUse", "c1"),
        synth_hook_end(id, "r_post", "PostToolUse", "completed", &[], None),
        synth_output(id, "c1", &synth_shell_result("ls -1")),
        synth_result(id, "c1", &synth_shell_result("ls -1")),
        end,
    ]
    .join("\n");
    let valid_dec = synth_decision(UPDATED_SESSION, "c1", "bash", Some("ls -1"), "allow");
    let mut valid_fold = ran_fold("c1", "bash", "ls -1");
    audit_rows(
        &mut Cursor::new(&valid_log),
        &mut Cursor::new(&valid_dec),
        id,
        &mut valid_fold,
        &grants,
    )
    .unwrap();

    let mut ghost_fold = ran_fold("c1", "bash", "ls -1");
    ghost_fold
        .ran
        .extend(ran_fold("c_ghost", "bash", "ls -1").ran);
    for (mut fold, expected_id) in [
        (ghost_fold, "c_ghost"),
        (ran_fold("c1", "bash", "date"), "c1"),
    ] {
        assert!(matches!(
            audit_rows(
                &mut Cursor::new(&valid_log),
                &mut Cursor::new(&valid_dec),
                id,
                &mut fold,
                &grants,
            ),
            Err(Error::Unaudited(cid)) if cid == expected_id
        ));
    }

    for bad_dec in [
        synth_decision(LIVE_SESSION, "c1", "bash", Some("ls -1"), "allow"),
        format!("{valid_dec}\n{valid_dec}"),
    ] {
        assert!(matches!(
            audit_rows(
                &mut Cursor::new(&valid_log),
                &mut Cursor::new(bad_dec),
                id,
                &mut valid_fold,
                &grants,
            ),
            Err(Error::DecisionLog)
        ));
    }

    for wrong_dec in [
        synth_decision(UPDATED_SESSION, "c1", "bash", Some("ls -1"), "deny"),
        synth_decision(UPDATED_SESSION, "c1", "write_file", Some("ls -1"), "allow"),
    ] {
        let mut log = Cursor::new(&valid_log);
        let mut dec = Cursor::new(wrong_dec);
        assert!(matches!(
            audit_rows(&mut log, &mut dec, id, &mut valid_fold, &grants),
            Err(Error::Unaudited(_))
        ));
    }
}

fn synth_audit_fixture() -> ([gate::Grant; 1], Uuid, String) {
    let id: Uuid = UPDATED_SESSION.parse().unwrap();
    (
        [gate::Grant::parse("ls").unwrap()],
        id,
        synth_session_end(id),
    )
}

#[test]
fn audit_refuses_sneaky_commands_and_non_plain_shells() {
    let (grants, id, end) = synth_audit_fixture();

    // Command-bearing File tool with ungranted command and non-plain bash (`login: true`) refuse.
    for (call_id, tool, args, cmd, expected) in [
        (
            "c2",
            "write_file",
            json!({"path": "a", "command": "date"}),
            "date",
            "date (c2)",
        ),
        (
            "c4",
            "bash",
            json!({"command": "ls -1", "login": true}),
            "ls -1",
            "ls -1 (c4)",
        ),
    ] {
        let log = [
            synth_committed(id, call_id, tool, args.clone()),
            synth_hook_start(id, "r1", "PreToolUse", call_id),
            synth_hook_end(
                id,
                "r1",
                "PreToolUse",
                "completed",
                &["rewrite_selected"],
                None,
            ),
            synth_result(id, call_id, &synth_shell_result(cmd)),
            end.clone(),
        ]
        .join("\n");
        let decision = json!({
            "session": UPDATED_SESSION,
            "call": call_id,
            "tool": tool,
            "command": cmd,
            "path": args.get("path").and_then(Value::as_str),
            "decision": "allow",
        })
        .to_string();
        let mut ran = Fold::default();
        ran.ran.insert(
            call_id.into(),
            fold::RanTool {
                tool_name: Some(tool.into()),
                command: (tool == "bash").then(|| cmd.into()),
                path: args.get("path").and_then(Value::as_str).map(str::to_owned),
                text: synth_shell_result(cmd),
            },
        );
        assert_unaudited(&log, &decision, id, &mut ran, &grants, expected);
    }
}

fn assert_unaudited(
    log: &str,
    decision: &str,
    id: Uuid,
    fold: &mut Fold,
    grants: &[gate::Grant],
    expected: &str,
) {
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(log),
            &mut Cursor::new(decision),
            id,
            fold,
            grants,
        ),
        Err(Error::Unaudited(label)) if label == expected
    ));
}

#[test]
fn audit_refuses_blocked_call_mismatches() {
    let (grants, id, end) = synth_audit_fixture();

    let blocked_with_result = |text: &str| {
        [
            synth_committed(id, "c3", "bash", json!({"command": "date"})),
            synth_hook_start(id, "r1", "PreToolUse", "c3"),
            synth_hook_end(
                id,
                "r1",
                "PreToolUse",
                "blocked",
                &["blocked", "permission_denied"],
                None,
            ),
            synth_rejected(id, json!({"tool_call_id": "c3"})),
            synth_result(id, "c3", text),
            end.clone(),
        ]
        .join("\n")
    };
    let blocked_log = blocked_with_result("tool blocked by hook: denied");
    let make_blocked_fold = || {
        let mut fold = Fold::default();
        fold.blocked
            .insert("c3".into(), "tool blocked by hook: denied".into());
        fold
    };
    let mut blocked_fold = make_blocked_fold();
    for (log, mut fold) in [
        (
            blocked_with_result(&synth_shell_result("date")),
            make_blocked_fold(),
        ),
        (blocked_log.clone(), ran_fold("c3", "bash", "date")),
        (blocked_log.clone(), Fold::default()),
    ] {
        assert!(matches!(
            audit_rows(
                &mut Cursor::new(&log),
                &mut Cursor::new(synth_decision(
                    UPDATED_SESSION,
                    "c3",
                    "bash",
                    Some("date"),
                    "deny"
                )),
                id,
                &mut fold,
                &grants,
            ),
            Err(Error::HookFailed(_))
        ));
    }
    for bad_blocked_dec in [
        String::new(),
        synth_decision(UPDATED_SESSION, "c3", "bash", Some("date"), "allow"),
        synth_decision(UPDATED_SESSION, "c3", "write_file", Some("date"), "deny"),
        synth_decision(UPDATED_SESSION, "c3", "bash", Some("ls -1"), "deny"),
        json!({
            "session": UPDATED_SESSION,
            "call": "c3",
            "tool": "bash",
            "command": "date",
            "path": "other.txt",
            "decision": "deny",
        })
        .to_string(),
        json!({
            "session": UPDATED_SESSION,
            "call": "c3",
            "tool": "bash",
            "command": "date",
            "path": null,
            "workdir": "/wrong",
            "decision": "deny",
        })
        .to_string(),
    ] {
        assert_unaudited(
            &blocked_log,
            &bad_blocked_dec,
            id,
            &mut blocked_fold,
            &grants,
            "bash (c3)",
        );
    }
}

#[test]
fn audit_refuses_malformed_hook_outcomes_and_session_log_duplicates() {
    let id: Uuid = UPDATED_SESSION.parse().unwrap();
    let end = synth_session_end(id);
    let grants = [gate::Grant::parse("ls").unwrap()];
    let valid_dec = synth_decision(UPDATED_SESSION, "c1", "bash", Some("ls -1"), "allow");

    for (effects, err) in [
        (&["rewrite_selected"][..], Some("hook error")),
        (&[][..], None),
    ] {
        let log = [
            synth_committed(
                id,
                "c1",
                "bash",
                json!({"command": "ls -1", "description": "list"}),
            ),
            synth_hook_start(id, "r1", "PreToolUse", "c1"),
            synth_hook_end(id, "r1", "PreToolUse", "completed", effects, err),
            synth_result(id, "c1", &synth_shell_result("ls -1")),
            end.clone(),
        ]
        .join("\n");
        assert!(matches!(
            audit_rows(
                &mut Cursor::new(&log),
                &mut Cursor::new(&valid_dec),
                id,
                &mut Fold::default(),
                &grants,
            ),
            Err(Error::HookFailed(_))
        ));
    }
}

#[test]
fn audit_refuses_session_log_schema_mismatch_and_hook_duplicates() {
    let id: Uuid = UPDATED_SESSION.parse().unwrap();
    let end = synth_session_end(id);
    let grants = [gate::Grant::parse("ls").unwrap()];
    let other: Uuid = LIVE_SESSION.parse().unwrap();
    let bad_schema_row = json!({
        "schema_version": 2,
        "stream": {"id": UPDATED_SESSION},
        "payload_type": "session.end",
        "payload": {}
    })
    .to_string();
    for bad_log in [
        bad_schema_row,
        synth_session_end(other),
        [
            synth_committed(
                id,
                "c1",
                "bash",
                json!({"command": "ls -1", "description": "list"}),
            ),
            synth_committed(
                id,
                "c1",
                "bash",
                json!({"command": "ls -1", "description": "list"}),
            ),
            end.clone(),
        ]
        .join("\n"),
        [
            synth_hook_start(id, "r1", "PreToolUse", "c1"),
            synth_hook_start(id, "r1", "PreToolUse", "c2"),
            end.clone(),
        ]
        .join("\n"),
        [
            synth_hook_end(
                id,
                "r1",
                "PreToolUse",
                "completed",
                &["rewrite_selected"],
                None,
            ),
            synth_hook_end(
                id,
                "r1",
                "PreToolUse",
                "completed",
                &["rewrite_selected"],
                None,
            ),
            end.clone(),
        ]
        .join("\n"),
        [
            synth_hook_start(id, "r1", "PreToolUse", "c1"),
            synth_hook_start(id, "r2", "PreToolUse", "c1"),
            end,
        ]
        .join("\n"),
    ] {
        assert!(matches!(
            audit_rows(
                &mut Cursor::new(&bad_log),
                &mut (&b""[..]),
                id,
                &mut Fold::default(),
                &grants,
            ),
            Err(Error::SessionLog)
        ));
    }
}

fn status_event_index(doc: &Value) -> usize {
    doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .position(|event| {
            event["envelope"]["payload"]["event"]["kind"] == "status"
                && event["envelope"]["payload"]["event"]["details"]["facets"]
                    .as_array()
                    .is_some_and(|facets| {
                        facets
                            .iter()
                            .any(|facet| facet["detail"]["model"].is_string())
                    })
        })
        .unwrap()
}

#[test]
fn export_refuses_models_in_unknown_facets_model_id_external_attempt_and_non_strings() {
    let updated_id = UPDATED_SESSION.parse().unwrap();
    let updated: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    let status_idx = status_event_index(&updated);

    // T1: unknown facet `detail.model`, `model_id`, and `external_attempt` `model` each refuse naming both.
    for (label, facet) in [
        (
            "unknown_facet_model",
            json!({"kind": "future_producer", "detail": {"model": "muse-ember-1.1"}}),
        ),
        (
            "status_model_id",
            json!({"kind": "future_producer", "detail": {"model_id": "muse-ember-1.1"}}),
        ),
        (
            "external_attempt_model",
            json!({"kind": "external_attempt", "model": "muse-ember-1.1"}),
        ),
    ] {
        let mut mutated = updated.clone();
        mutated["events"][status_idx]["envelope"]["payload"]["event"]["details"]["facets"]
            .as_array_mut()
            .unwrap()
            .push(facet);
        assert_export_model_mismatch(&mutated, updated_id, "muse-ember-1.1", label);
    }

    // T1: non-string model values in a durable status row refuse fail-closed.
    for (label, value) in [("number", json!(42)), ("null", Value::Null)] {
        let mut mutated = updated.clone();
        mutated["events"][status_idx]["envelope"]["payload"]["event"]["details"]["facets"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind": "future_producer", "detail": {"model": value}}));
        let bytes = serde_json::to_vec(&mutated).unwrap();
        assert!(
            matches!(
                proof::verify_export(&mut bytes.as_slice(), updated_id, PIN, 7),
                Err(Error::UncheckedModel(row)) if row == "model"
            ),
            "{label}"
        );
    }

    // T11: a matching `runtime.model_reconfigure.completed` row passes `Event::Models`.
    let mut matched_reconfig = updated;
    matched_reconfig["events"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "kind": "record",
            "recorded_at": 1_700_000_000_000_000_i64,
            "derived": {"decoded": true, "session_id": UPDATED_SESSION, "step_id": 7, "trajectory_id": UPDATED_SESSION, "turn_count": 1},
            "envelope": serde_json::from_str::<Value>(&envelope(updated_id, "runtime.model_reconfigure.completed", json!({
                "kind": "model_reconfigure",
                "record": {
                    "apply_outcome": "applied",
                    "command_id": UPDATED_SESSION,
                    "previous": {"display_label": PIN, "last_command_id": null, "model_id": PIN, "profile_id": "tbh", "provider_id": "meta", "source": "startup"},
                    "effective": {"display_label": PIN, "last_command_id": UPDATED_SESSION, "model_id": PIN, "profile_id": "tbh", "provider_id": "meta", "source": "command"},
                    "selection_origin_recorded": true
                }
            }))).unwrap()
        }));
    let bytes = serde_json::to_vec(&matched_reconfig).unwrap();
    assert_eq!(
        proof::verify_export(&mut bytes.as_slice(), updated_id, PIN, 7)
            .unwrap()
            .step_count()
            .unwrap(),
        7
    );
}

#[test]
fn audit_matches_both_ways_and_refuses_duplicate_stdout_call_ids() {
    let grants = [gate::Grant::parse("ls").unwrap()];
    let updated_log = recording("seat-hook-gate-updated.session.jsonl");
    let updated_decisions =
        recorded_decisions(&recording("seat-hook-gate-updated.gate.txt"), &["ls -1"]);
    let stdout = recording("seat-hook-gate-updated.stdout");
    let id: Uuid = UPDATED_SESSION.parse().unwrap();

    // T2: removing one ran `ls -1` `tool.result` from stdout refuses with both logs unchanged.
    let missing_ran = stdout
        .lines()
        .filter(|line| {
            !(line.contains("tool.result")
                && line.contains("call_01a26cb139a3746bb6a143b167ebcf85"))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut fold_missing_ran = folded(&missing_ran, PIN);
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&updated_log),
            &mut Cursor::new(&updated_decisions),
            id,
            &mut fold_missing_ran,
            &grants,
        ),
        Err(Error::Unaudited(label))
            if label == "ls -1 (call_01a26cb139a3746bb6a143b167ebcf85)"
    ));

    // T2: a ghost blocked call on stdout absent from the session log refuses.
    let mut ghost_blocked = folded(&stdout, PIN);
    ghost_blocked.blocked.insert(
        "call_ghost_blocked".into(),
        "tool blocked by hook: ghost".into(),
    );
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&updated_log),
            &mut Cursor::new(&updated_decisions),
            id,
            &mut ghost_blocked,
            &grants,
        ),
        Err(Error::Unaudited(cid)) if cid == "call_ghost_blocked"
    ));

    // T2: duplicating a stdout `tool.result` call_id (ran or blocked) refuses in Fold::read.
    for target in [
        "call_01a26cb139a3746bb6a143b167ebcf85",
        "call_01a26cb146f975bd863c04e6b72251e9",
    ] {
        let row = stdout
            .lines()
            .find(|line| line.contains("tool.result") && line.contains(target))
            .unwrap();
        let mut f = Fold::default();
        f.read(row.as_bytes(), PIN).unwrap();
        assert!(matches!(
            f.read(row.as_bytes(), PIN),
            Err(Error::ShellResult)
        ));
    }
}

#[test]
fn audit_admits_blocked_call_with_unparseable_shell_args() {
    // T6: Q7 blocked `{"command":"ls -1","login":"yes"}` call in an otherwise good turn answers.
    let grants = [gate::Grant::parse("ls").unwrap()];
    let id: Uuid = UPDATED_SESSION.parse().unwrap();
    let mut fold = folded(&recording("seat-hook-gate-updated.stdout"), PIN);
    let blocked_id = "call_01a26cb146f975bd863c04e6b72251e9";
    let log = recording("seat-hook-gate-updated.session.jsonl")
        .lines()
        .map(|line| {
            if line.contains("assistant_tool_calls_committed") && line.contains(blocked_id) {
                let mut row: Value = serde_json::from_str(line).unwrap();
                for call in row["payload"]["event"]["tool_calls"]
                    .as_array_mut()
                    .unwrap()
                {
                    if call["call_id"] == blocked_id {
                        call["args"] = json!(r#"{"command":"ls -1","login":"yes"}"#);
                    }
                }
                row.to_string()
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let decisions = recorded_decisions(&recording("seat-hook-gate-updated.gate.txt"), &["ls -1"])
        .lines()
        .map(|line| {
            if line.contains(blocked_id) {
                let mut entry: Value = serde_json::from_str(line).unwrap();
                entry["command"] = Value::Null;
                entry.to_string()
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    audit_rows(
        &mut Cursor::new(&log),
        &mut Cursor::new(&decisions),
        id,
        &mut fold,
        &grants,
    )
    .unwrap();

    // A ran call whose object args fail ShellInput decoding still refuses as ShellResult.
    let bad_ran_log = [
        synth_committed(
            id,
            "c_bad",
            "bash",
            json!({"command": "ls -1", "login": "yes"}),
        ),
        synth_hook_start(id, "r1", "PreToolUse", "c_bad"),
        synth_hook_end(
            id,
            "r1",
            "PreToolUse",
            "completed",
            &["rewrite_selected"],
            None,
        ),
        synth_result(id, "c_bad", &synth_shell_result("ls -1")),
        synth_session_end(id),
    ]
    .join("\n");
    assert!(matches!(
        audit_rows(
            &mut Cursor::new(&bad_ran_log),
            &mut Cursor::new(synth_decision(
                UPDATED_SESSION,
                "c_bad",
                "bash",
                Some("ls -1"),
                "allow"
            )),
            id,
            &mut ran_fold("c_bad", "bash", "ls -1"),
            &grants,
        ),
        Err(Error::ShellResult)
    ));
}
