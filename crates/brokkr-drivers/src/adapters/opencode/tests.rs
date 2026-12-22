use super::*;

use crate::drivers::opencode::launch::{
    tests::boxed_input, tests::own_tempdir, tests::plan_in, Pin,
};

macro_rules! record {
    ($name:literal, $ext:literal) => {
        crate::drivers::tests::helpers::cached_adapter_recording!(
            "../../docs/evidence/adapters/opencode-cli-1-19",
            concat!($name, ".", $ext)
        )
    };
}

mod invocation;

const FLASH: &str = "deepseek/deepseek-flash";
pub(crate) const QWEN: &str = "alibaba-token-plan/qwen4-max";
const GLM: &str = "alibaba-token-plan/glm-5.4";
const SESSION: &str = "ses_d9fd5b642ffexUjTKfosNJTGQB";

pub(crate) fn stream() -> &'static str {
    record!("pin-qwen4max-high", "ndjson")
}

pub(crate) fn exported() -> &'static str {
    record!("pin-export-qwen4max", "ndjson")
}

fn record_kept_target(root: &std::path::Path, cold: &Plan, input: &mut Value) {
    std::fs::write(&cold.env["OPENCODE_DB"], "").unwrap();
    let mut export: Value = serde_json::from_str(exported()).unwrap();
    export["info"]["directory"] = json!(root);
    cold.store
        .publish(&serde_json::to_vec(&export).unwrap())
        .unwrap();
    input["resume_context"]["owned_target"] = json!({
        "provider_id": SESSION, "persistence_locator": SESSION, "persistence_home": cold.store.home
    });
}

#[test]
fn opencode_launch_scopes_git_for_boxed_kept_and_rejoined_seats() {
    use crate::hands::{ContainerProfile, CONTAINER_SERVE};
    use crate::native_controls::{SealedBoundary, SealedServing, SERVING_INPUTS};

    let Some(dir) = own_tempdir(
        "adapters::opencode::tests::opencode_launch_scopes_git_for_boxed_kept_and_rejoined_seats",
    ) else {
        return;
    };
    let root = dir.path().canonicalize().unwrap();
    let workdir = root.to_str().unwrap();
    let args = ["-m", QWEN, "--variant", "high"];
    let key = "GIT_CONFIG_PARAMETERS";
    let scoped = std::ffi::OsString::from(format!(
        "'commit.gpgsign'='false' 'safe.directory'='{workdir}'"
    ));

    for (boundary, expected) in [("namespace", None), ("container", Some(&scoped))] {
        let mut boxed = boxed_input(&root);
        let mut kept = invocation::kept_rejoin_input(&root);
        if boundary == "container" {
            let options = json!(ContainerProfile::default().sealed_serve(None));
            boxed["boundary"] = json!(boundary);
            let mut serving = SealedServing::decode(boxed.get(SERVING_INPUTS)).unwrap();
            serving.dialect.stands = Some(SealedBoundary::Container);
            boxed[SERVING_INPUTS] = serving.value();
            boxed[CONTAINER_SERVE] = options.clone();
            kept[CONTAINER_SERVE] = options;
        }

        let plan = plan_in(&root, workdir, &args, &boxed, None).unwrap();
        assert_eq!(
            (plan.boxed, plan.env.get(key)),
            (true, expected),
            "{boundary} boxed"
        );
        let cold = plan_in(&root, workdir, &args, &kept, None).unwrap();
        assert_eq!(
            (cold.transcript, cold.env.get(key)),
            (true, expected),
            "{boundary} kept"
        );
        record_kept_target(&root, &cold, &mut kept);
        drop(cold);

        let warm = plan_in(&root, workdir, &args, &kept, Some(SESSION)).unwrap();
        assert_eq!(
            (warm.offered.as_deref(), warm.env.get(key)),
            (Some(SESSION), expected),
            "{boundary} rejoined: {:?}",
            warm.decline
        );
    }
}

fn pin(model: &str, effort: &str) -> Pin {
    Pin::new(model, effort).unwrap()
}

fn fold(rows: &str, pin: &Pin, emit: &mut dyn FnMut(&Emitted)) -> Result<Fold, TurnError> {
    let mut fold = Fold::default();
    for line in rows.lines() {
        fold.read(line.as_bytes(), pin, emit)?;
    }
    Ok(fold)
}

fn verify_export(bytes: &[u8], session: &str, pin: &Pin) -> Result<(), TurnError> {
    export::Export::read(bytes, session)?.verify_pin(pin)
}

#[test]
fn recorded_ready_turns_end_on_stop() {
    for (rows, model, effort, response) in [
        (record!("tool-less-turn", "ndjson"), FLASH, "high", "READY"),
        (
            record!("stdin-prompt-turn", "ndjson"),
            FLASH,
            "high",
            "STDIN-OK",
        ),
        (
            record!("pin-deepseek-flash-high", "ndjson"),
            FLASH,
            "high",
            "READY",
        ),
        (
            record!("pin-qwen4max-high", "ndjson"),
            QWEN,
            "high",
            "READY",
        ),
        (record!("pin-glm54-max", "ndjson"), GLM, "max", "READY"),
    ] {
        let pin = pin(model, effort);
        let turn = fold(rows, &pin, &mut |_| {}).unwrap();
        turn.ended(0, b"").unwrap();
        let invocation = answer(turn, &pin, &[]);
        assert_eq!(invocation.answer, Some(json!(response)));
        if model == FLASH {
            assert!(invocation.session_meta["total_cost_usd"].as_f64().unwrap() > 0.0);
        } else {
            assert_eq!(invocation.session_meta.get("total_cost_usd"), None);
        }
    }
}

#[test]
fn recorded_boxed_turns_fold_hands_and_refused_native_calls() {
    let hands = [("brokkr-hands_workspace_exec", "completed")];
    let refused = [("bash", "error"), ("write", "error"), ("webfetch", "error")];
    for (rows, model, effort, calls, text) in [
        (
            record!("l3-hands-call", "ndjson"), FLASH, "high", hands.as_slice(),
            "hello-from-hands\n/var/tmp/probe-opencode/work/l3-ws".to_owned(),
        ),
        (
            record!("l3-hands-qwen4max", "ndjson"), QWEN, "low", hands.as_slice(), "2".into(),
        ),
        (
            record!("l3-scripted-native-slip", "ndjson"), FLASH, "high", refused.as_slice(),
            format!("TOOL RESULTS: {}", ["Model tried to call unavailable tool 'invalid'. Available tools: brokkr-hands_workspace_exec."; 3].join(" | ")),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let plan = plan_in(
            root,
            root.to_str().unwrap(),
            &["-m", model, "--variant", effort],
            &boxed_input(root),
            None,
        )
        .unwrap();
        let pin = &plan.pin;
        let mut tools = Vec::new();
        let turn = fold(rows, pin, &mut |event| {
            if event.step == Step::SeatTurn {
                tools.push(event.row.clone());
            }
        }).unwrap();
        turn.ended(0, b"").unwrap();
        let expected: Vec<_> = calls.iter().map(|(tool, status)| {
            json!({"step":"seat-turn", "tool": tool, "status": status})
        }).collect();
        assert_eq!(tools, expected);
        assert_eq!(answer(turn, pin, &[]).answer, Some(json!(text)));
    }
}

#[test]
fn recorded_tool_turns_keep_completed_and_denied_calls() {
    for (rows, expected) in [
        (
            record!("tools-turn", "ndjson"),
            &[("write", "completed"), ("bash", "completed")][..],
        ),
        (
            record!("pin-l1-seat-shape", "ndjson"),
            &[("bash", "completed"), ("bash", "error"), ("read", "error")][..],
        ),
    ] {
        let mut tools = Vec::new();
        let pin = pin(FLASH, "high");
        let turn = fold(rows, &pin, &mut |event| {
            if event.step == Step::SeatTurn {
                tools.push((event.row["tool"].clone(), event.row["status"].clone()));
            }
        })
        .unwrap();
        assert_eq!(
            tools,
            expected
                .iter()
                .map(|(tool, status)| (json!(tool), json!(status)))
                .collect::<Vec<_>>()
        );
        turn.ended(0, b"").unwrap();
        if expected.len() == 3 {
            assert!(turn.answer.starts_with("House word: MARLIN."));
            let record = answer(turn, &pin, &[]).session_meta;
            assert_eq!(record["input_tokens"], 30918);
            assert_eq!(record["output_tokens"], 161);
            assert_eq!(record["reasoning_output_tokens"], 212);
            assert_eq!(record["cache_read_tokens"], 29952);
        }
    }
}

#[test]
fn final_tool_calls_and_auto_rejected_stderr_each_refuse() {
    for (rows, stderr) in [
        (
            record!("denied-command-ask", "ndjson"),
            record!("denied-command-ask", "stderr"),
        ),
        (
            record!("ext-read-default", "ndjson"),
            record!("ext-read-default", "stderr"),
        ),
    ] {
        let pin = pin(FLASH, "high");
        let turn = fold(rows, &pin, &mut |_| {}).unwrap();
        for evidence in [stderr.as_bytes(), b""] {
            assert!(matches!(
                turn.ended(0, evidence),
                Err(TurnError::SoftDenial)
            ));
        }
        let stopped = fold(record!("tool-less-turn", "ndjson"), &pin, &mut |_| {}).unwrap();
        assert!(matches!(
            stopped.ended(0, stderr.as_bytes()),
            Err(TurnError::SoftDenial)
        ));
    }
}

#[test]
fn provider_errors_omit_echoed_secrets_and_name_missing_credentials() {
    let pin = pin(FLASH, "high");
    let refusal = fold(record!("bad-key", "ndjson"), &pin, &mut |_| {})
        .err()
        .unwrap();
    assert!(
        matches!(&refusal, TurnError::Provider { name, status: Some(401) } if name == "APIError")
    );
    assert_eq!(refusal.to_string(), "opencode reported APIError (HTTP 401)");
    for rows in [
        record!("unknown-model", "ndjson"),
        record!("no-key-named", "ndjson"),
    ] {
        let refusal = fold(rows, &pin, &mut |_| {}).err().unwrap();
        assert!(matches!(refusal, TurnError::Unavailable { model, key }
            if model == FLASH && key == "DEEPSEEK_API_KEY"));
    }
}

#[test]
fn launch_exits_and_interrupted_streams_never_answer() {
    let pin = pin(FLASH, "high");
    for (rows, stderr) in [
        (record!("bad-flag", "ndjson"), record!("bad-flag", "stderr")),
        (
            record!("invalid-config-content", "ndjson"),
            record!("invalid-config-content", "stderr"),
        ),
        (
            record!("empty-prompt", "ndjson"),
            record!("empty-prompt", "stderr"),
        ),
    ] {
        let turn = fold(rows, &pin, &mut |_| {}).unwrap();
        assert!(matches!(
            turn.ended(1, stderr.as_bytes()),
            Err(TurnError::Exit(1))
        ));
    }
    let turn = fold(record!("killed-turn", "ndjson"), &pin, &mut |_| {}).unwrap();
    assert!(matches!(turn.ended(0, b""), Err(TurnError::Incomplete)));
}

#[test]
fn export_confirms_the_session_model_and_every_assistant_effort() {
    let high = pin(QWEN, "high");
    verify_export(exported().as_bytes(), SESSION, &high).unwrap();
    for (model, effort) in [(GLM, "high"), (QWEN, "low")] {
        let other = pin(model, effort);
        assert!(matches!(
            verify_export(exported().as_bytes(), SESSION, &other),
            Err(TurnError::Substitution { expected, served })
            if expected == format!("{model} ({effort})") && served == format!("{QWEN} (high)")
        ));
    }
    assert!(matches!(
        verify_export(b"unreadable", SESSION, &high),
        Err(TurnError::Export)
    ));
    assert!(matches!(
        verify_export(exported().as_bytes(), "ses_other", &high),
        Err(TurnError::ExportSession)
    ));
    let mut edited: Value = serde_json::from_str(exported()).unwrap();
    edited["messages"][1]["info"]["variant"] = json!("low");
    assert!(
        matches!(verify_export(&serde_json::to_vec(&edited).unwrap(), SESSION, &high),
        Err(TurnError::Substitution { expected, served }) if expected == format!("{QWEN} (high)") && served == format!("{QWEN} (low)"))
    );
}

#[test]
fn stream_rows_bind_their_identity_and_only_a_last_stop_settles() {
    let rows = record!("tool-less-turn", "ndjson");
    let pin = pin(FLASH, "high");
    let id = "ses_d9ffcbc67ffe72EBkTVJ6Imp7z";
    let unknown = format!("{rows}{{\"type\":\"future\",\"sessionID\":\"{id}\"}}");
    let turn = fold(&unknown, &pin, &mut |_| {}).unwrap();
    assert!(matches!(turn.ended(0, b""), Err(TurnError::Incomplete)));
    let flag_like = r#"{"type":"step_start","sessionID":"--version"}"#;
    assert!(matches!(
        fold(flag_like, &pin, &mut |_| {}),
        Err(TurnError::Session)
    ));
    let mismatch = format!("{rows}{{\"type\":\"future\",\"sessionID\":\"ses_other\"}}");
    assert!(matches!(
        fold(&mismatch, &pin, &mut |_| {}),
        Err(TurnError::Session)
    ));
    assert!(matches!(
        fold("not JSON", &pin, &mut |_| {}),
        Err(TurnError::Row)
    ));
}

#[test]
fn export_refuses_a_substituted_provider_invalid_identity_and_no_assistant() {
    let high = pin(QWEN, "high");
    let mut edited: Value = serde_json::from_str(exported()).unwrap();
    edited["messages"][1]["info"]["providerID"] = json!("deepseek");
    assert!(matches!(
        verify_export(&serde_json::to_vec(&edited).unwrap(), SESSION, &high),
        Err(TurnError::Substitution { expected, served })
            if expected == format!("{QWEN} (high)") && served == "deepseek/qwen4-max (high)"
    ));
    edited["messages"][1]["info"]["providerID"] = json!("bad/provider");
    assert!(matches!(
        verify_export(&serde_json::to_vec(&edited).unwrap(), SESSION, &high),
        Err(TurnError::Export)
    ));
    edited["messages"].as_array_mut().unwrap().truncate(1);
    assert!(matches!(
        verify_export(&serde_json::to_vec(&edited).unwrap(), SESSION, &high),
        Err(TurnError::Export)
    ));
}

#[test]
fn provider_errors_with_unrecognised_messages_or_unsafe_names_still_refuse() {
    let pin = pin(FLASH, "high");
    for (name, expected) in [
        ("UnknownError", "UnknownError"),
        ("bad/name", "unnamed error"),
    ] {
        let row = json!({
            "type": "error",
            "sessionID": SESSION,
            "error": {"name": name, "data": {"message": "a different error"}}
        });
        assert!(matches!(
            fold(&row.to_string(), &pin, &mut |_| {}),
            Err(TurnError::Provider { name, status: None }) if name == expected
        ));
    }
}

#[test]
fn an_overflowing_cost_sum_is_unreported() {
    let pin = pin(FLASH, "high");
    let row = json!({
        "type": "step_finish", "sessionID": SESSION, "part": {
            "reason": "stop", "cost": 1.0e308,
            "tokens": {"total": 0.0, "input": 0.0, "output": 0.0, "reasoning": 0.0,
                       "cache": {"read": 0.0, "write": 0.0}}
        }
    });
    let rows = format!("{row}\n{row}");
    let turn = fold(&rows, &pin, &mut |_| {}).unwrap();
    assert_eq!(
        answer(turn, &pin, &[]).session_meta.get("total_cost_usd"),
        None
    );
}

#[test]
fn opencode_has_no_reconstructed_serving_command() {
    use crate::adapter_data::ServingShape;
    use crate::native_controls::{Composed, RebuildRefusal, Serving};

    let composed = Composed {
        extra: Vec::new(),
        managed: Vec::new(),
    };
    assert_eq!(
        crate::adapters::serving_command(
            ServingShape::Opencode,
            &Serving::default(),
            &composed,
            None
        ),
        Err(RebuildRefusal::UnmodelledOpencode)
    );
}

const RESUME_ID: &str = "ses_d9fec988dffegkFyftU7NRmQvj";
fn history_export(count: usize) -> Value {
    let mut export: Value =
        serde_json::from_str(record!("session-export-resumed", "ndjson")).unwrap();
    export["messages"].as_array_mut().unwrap().truncate(count);
    export
}

fn read_history(value: &Value) -> Result<export::Export, TurnError> {
    export::Export::read(&serde_json::to_vec(value).unwrap(), RESUME_ID)
}

#[test]
fn recorded_opencode_cold_requires_stable_session_and_export() {
    let mut default = pin(FLASH, "high");
    default.effort = "default".into();
    let rows = record!("resume-cold", "ndjson");
    let cold = fold(rows, &default, &mut |_| {}).unwrap();
    cold.ended(0, b"").unwrap();
    assert_eq!(cold.session, RESUME_ID);
    let mut bytes = history_export(2);
    let export = read_history(&bytes).unwrap();
    export.verify_pin(&default).unwrap();
    export
        .verify_turn(export.directory(), None, cold.finished_part.as_ref())
        .unwrap();

    let different = rows.replacen(RESUME_ID, "ses_other", 1);
    assert!(matches!(
        fold(&different, &default, &mut |_| {}),
        Err(TurnError::Session)
    ));
    bytes["info"]["id"] = json!("ses_other");
    assert!(matches!(
        read_history(&bytes),
        Err(TurnError::ExportSession)
    ));
}

#[test]
fn recorded_opencode_warm_requires_appended_turn_and_served_pin() {
    let mut default = pin(FLASH, "high");
    default.effort = "default".into();
    let warm = fold(record!("resume-warm", "ndjson"), &default, &mut |_| {}).unwrap();
    let exit: i32 = record!("resume-warm", "exit").trim().parse().unwrap();
    warm.ended(exit, b"").unwrap();
    assert_eq!(warm.session, RESUME_ID);
    assert_eq!(warm.answer, "PELICAN");
    let before = read_history(&history_export(2)).unwrap();
    let mut bytes = history_export(4);
    let after = read_history(&bytes).unwrap();
    after.verify_pin(&default).unwrap();
    let verify = |export: &export::Export| {
        export.verify_turn(
            before.directory(),
            Some(&before),
            warm.finished_part.as_ref(),
        )
    };
    verify(&after).unwrap();
    assert!(matches!(verify(&before), Err(TurnError::ExportTurn)));
    assert!(matches!(
        verify(&read_history(&history_export(1)).unwrap()),
        Err(TurnError::ExportTurn)
    ));
    assert!(matches!(
        after.verify_turn(
            before.directory(),
            Some(&after),
            warm.finished_part.as_ref()
        ),
        Err(TurnError::ExportTurn)
    ));
    bytes["info"]["directory"] = json!("/elsewhere");
    assert!(matches!(
        verify(&read_history(&bytes).unwrap()),
        Err(TurnError::ExportDirectory)
    ));
    bytes["messages"][3]["info"]["variant"] = json!("low");
    assert!(matches!(
        read_history(&bytes).unwrap().verify_pin(&default),
        Err(TurnError::Substitution { expected, served })
            if expected == "deepseek/deepseek-flash (default)" && served == "deepseek/deepseek-flash (low)"
    ));
}

#[test]
fn recorded_opencode_fork_refuses_the_offered_root() {
    let pin = pin(FLASH, "high");
    let mut fold = Fold {
        offered: Some(RESUME_ID.to_owned()),
        ..Fold::default()
    };
    let read = record!("resume-fork", "ndjson")
        .lines()
        .try_for_each(|row| fold.read(row.as_bytes(), &pin, &mut |_| {}));
    assert!(matches!(read, Err(TurnError::OfferedSession)));
}

#[test]
fn recorded_export_refuses_another_session_in_one_message() {
    let mut export = history_export(2);
    export["messages"][1]["info"]["sessionID"] = json!("ses_other");
    assert!(matches!(
        read_history(&export),
        Err(TurnError::ExportSession)
    ));
}

#[test]
fn refusal_diagnostic_names_the_journaled_token_for_every_decline() {
    use crate::drivers::opencode::launch::LaunchError;

    for (decline, token) in [
        (Decline::Unsupported, "unsupported-resume"),
        (Decline::Restrictions, "restrictions-unavailable"),
        (Decline::Version, "unverified-harness"),
        (Decline::MissingHome, "instance-changed"),
        (Decline::Gate("unverified-harness"), "unverified-harness"),
        (
            Decline::instance_changed(LaunchError::Target),
            "instance-changed",
        ),
        (
            Decline::Directory {
                kept: "/old".into(),
                attempt: "/new".into(),
            },
            "instance-changed",
        ),
        (
            Decline::instance_changed(TurnError::UnknownSession(RESUME_ID.into())),
            "instance-changed",
        ),
    ] {
        let diagnostic = decline_diagnostic(&decline, &[]);
        let diagnostic = diagnostic
            .strip_prefix("opencode rejoin declined: ")
            .unwrap();
        let mut rows = Vec::new();
        publish_decline(
            AdapterKind::Opencode,
            OPENCODE_TRANSCRIPT_KIND,
            Some(&decline),
            &[],
            |event| rows.push(event.row.clone()),
            TurnError::MaskedAddress,
        )
        .unwrap();
        let [row] = rows.as_slice() else {
            panic!("expected one launch row: {rows:?}")
        };
        assert_eq!(row["resume_refusal"], token);
        assert_eq!(
            diagnostic
                .split_once(": ")
                .map_or(diagnostic, |(kind, _)| kind),
            token
        );
    }
}

#[test]
fn opencode_export_refuses_rewritten_history_and_recycled_finish_ids() {
    let warm = fold(
        record!("resume-warm", "ndjson"),
        &pin(FLASH, "high"),
        &mut |_| {},
    )
    .unwrap();
    let mut history = history_export(2);
    let before = read_history(&history).unwrap();
    let mut bytes = history_export(4);
    let verify = |bytes: &Value, before: &export::Export| {
        read_history(bytes).unwrap().verify_turn(
            before.directory(),
            Some(before),
            warm.finished_part.as_ref(),
        )
    };

    bytes["messages"][0]["info"]["id"] = json!("rewritten");
    assert!(matches!(
        verify(&bytes, &before),
        Err(TurnError::ExportTurn)
    ));

    history["messages"][0]["info"]["id"] = bytes["messages"][3]["info"]["id"].clone();
    bytes["messages"][0]["info"]["id"] = history["messages"][0]["info"]["id"].clone();
    assert!(matches!(
        verify(&bytes, &read_history(&history).unwrap()),
        Err(TurnError::ExportTurn)
    ));
}

#[test]
fn opencode_export_requires_appended_assistant_rows_and_the_streamed_finish() {
    let warm = fold(
        record!("resume-warm", "ndjson"),
        &pin(FLASH, "high"),
        &mut |_| {},
    )
    .unwrap();
    let before = read_history(&history_export(2)).unwrap();
    let bytes = history_export(4);
    let verify = |bytes: &Value| {
        read_history(bytes).unwrap().verify_turn(
            before.directory(),
            Some(&before),
            warm.finished_part.as_ref(),
        )
    };
    verify(&bytes).unwrap();

    let mut another_user = bytes.clone();
    another_user["messages"]
        .as_array_mut()
        .unwrap()
        .insert(3, bytes["messages"][2].clone());
    assert!(matches!(verify(&another_user), Err(TurnError::ExportTurn)));

    let mut wrong_finish = bytes.clone();
    wrong_finish["messages"][3]["info"]["id"] = json!("not-the-streamed-message");
    assert!(matches!(verify(&wrong_finish), Err(TurnError::ExportTurn)));

    for finish in [Value::Null, json!("length")] {
        let mut unfinished = bytes.clone();
        unfinished["messages"][3]["info"]["finish"] = finish;
        assert!(matches!(verify(&unfinished), Err(TurnError::ExportTurn)));
    }

    let mut last_user = bytes.clone();
    last_user["messages"][3]["info"]["role"] = json!("user");
    assert!(matches!(verify(&last_user), Err(TurnError::ExportTurn)));
}
