use super::*;

use crate::drivers::opencode::launch::{
    tests::boxed_input, tests::own_tempdir, tests::plan_in, Pin,
};

macro_rules! record {
    ($name:literal, $ext:literal) => {
        crate::drivers::tests::helpers::cached_adapter_recording!(
            "../../docs/evidence/adapters/opencode-cli-2-5",
            concat!($name, ".", $ext)
        )
    };
}

mod artifacts;
mod bound_words;
mod invocation;

const FLASH: &str = "deepseek/deepseek-flash";
pub(crate) const QWEN: &str = "alibaba-token-plan/qwen4-max";
const GLM: &str = "alibaba-token-plan/glm-5.4";
pub(crate) const SESSION: &str = "ses_d93c3792cffeO5ZPwhi5fL97pq";

pub(crate) fn stream() -> &'static str {
    record!("pin-qwen4max-high", "ndjson")
}

pub(crate) fn exported() -> &'static str {
    record!("pin-export-qwen4max", "json")
}

fn record_kept_target(root: &std::path::Path, cold: &Plan, input: &mut Value) {
    std::fs::write(&cold.env["OPENCODE_DB"], "data").unwrap();
    let mut export: Value = serde_json::from_str(exported()).unwrap();
    export["info"]["location"]["directory"] = json!(root);
    cold.store
        .publish(&serde_json::to_vec(&export).unwrap())
        .unwrap();
    offer_session(cold, input);
}

fn offer_session(cold: &Plan, input: &mut Value) {
    input["resume_context"]["owned_target"] = json!({
        "provider_id": SESSION, "persistence_locator": SESSION, "persistence_home": cold.store.home
    });
}

fn boxed_kept_input(root: &std::path::Path) -> Value {
    use crate::native_controls::SERVING_INPUTS;
    let mut boxed = invocation::kept_rejoin_input(root);
    let hands = boxed_input(root);
    for field in ["hands", "boundary", "artifact_root", SERVING_INPUTS] {
        boxed[field] = hands[field].clone();
    }
    let isolation = &mut boxed[SERVING_INPUTS]["isolation"];
    isolation["replacement"] = json!("measured");
    isolation["resume"] = json!({"work-site-boxed":"measured"});
    let assessment = &mut boxed["resume_context"]["assessment"];
    let mut shape = assessment["work-site"].take();
    shape["hands"] = json!("boxed");
    shape["boundaries"] = json!(["namespace"]);
    *assessment = json!({"work-site-boxed":shape});
    boxed
}

fn kept_plan(root: &Path, input: &Value, session: Option<&str>) -> Plan {
    plan_in(
        root,
        root.to_str().unwrap(),
        &["-m", QWEN, "--variant", "high"],
        input,
        session,
    )
    .unwrap()
}

#[test]
fn opencode_rejoin_requires_the_sealed_boundary_to_match_the_standing() {
    use crate::native_controls::SERVING_INPUTS;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (mut input, boundary) in [
        (boxed_kept_input(&root), "container"),
        (invocation::kept_rejoin_input(&root), "open"),
    ] {
        let cold = kept_plan(&root, &input, None);
        record_kept_target(&root, &cold, &mut input);
        drop(cold);
        let warm = kept_plan(&root, &input, Some(SESSION));
        assert_eq!(warm.offered.as_deref(), Some(SESSION));
        drop(warm);

        input[SERVING_INPUTS]["dialect"]["stands"]["kind"] = json!(boundary);
        let replacement = kept_plan(&root, &input, Some(SESSION));
        assert!(!replacement.qualify, "{boundary}");
        assert!(matches!(replacement.decline, Some(Decline::Restrictions)));
        assert_eq!(replacement.offered, None);
    }
}

#[test]
fn boxed_hands_cannot_qualify_against_native_standing() {
    use crate::native_controls::SERVING_INPUTS;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut input = invocation::kept_rejoin_input(&root);
    let boxed = boxed_input(&root);
    for field in ["artifact_root", SERVING_INPUTS] {
        input[field] = boxed[field].clone();
    }
    input[SERVING_INPUTS]["isolation"]["replacement"] = json!("measured");
    input[SERVING_INPUTS]["isolation"]["resume"] = json!({"work-site":"measured"});
    let plan = kept_plan(&root, &input, Some(SESSION));
    assert!(plan.boxed);
    assert!(!plan.qualify);
    assert!(matches!(
        plan.decline,
        Some(crate::drivers::kept_rejoin::Decline::Restrictions)
    ));
}

#[test]
fn opencode_rejects_cross_standing_offers_in_both_directions() {
    use crate::native_controls::SERVING_INPUTS;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let native = invocation::kept_rejoin_input(&root);
    let mut boxed = boxed_kept_input(&root);
    for (from, to) in [(&native, &boxed), (&boxed, &native)] {
        let first = kept_plan(&root, from, None);
        let mut offer = to.clone();
        record_kept_target(&root, &first, &mut offer);
        let home = first.store.home.clone();
        drop(first);
        let replacement = kept_plan(&root, &offer, Some(SESSION));
        assert!(replacement.qualify);
        assert!(matches!(
            replacement.decline,
            Some(crate::drivers::kept_rejoin::Decline::InstanceChanged(_))
        ));
        assert_eq!(replacement.offered, None);
        assert_ne!(replacement.store.home, home);
        assert_ne!(replacement.session, SESSION);
    }
    boxed[SERVING_INPUTS]["isolation"]["resume"] = json!({"work-site":"measured"});
    assert!(!kept_plan(&root, &boxed, None).qualify);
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
            "READY",
        ),
        (
            record!("named-model-deepseek-flash-high", "ndjson"),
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
        turn.ended(0).unwrap();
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
fn recorded_qwen_usage_keeps_cache_writes_separate_and_counts_reasoning_in_output() {
    let pin = pin(QWEN, "high");
    let turn = fold(stream(), &pin, &mut |_| {}).unwrap();
    let meta = answer(turn, &pin, &[]).session_meta;
    assert_eq!(meta["input_tokens"], 6);
    assert_eq!(meta["output_tokens"], 94);
    assert_eq!(meta["reasoning_output_tokens"], 91);
    assert_eq!(meta.get("cache_read_tokens"), None);
    assert_eq!(meta["cache_write_tokens"], 2718);
    assert_eq!(meta.get("total_cost_usd"), None);
}

#[test]
fn cache_writes_alone_omit_zero_tokens_and_cost() {
    let row = json!({
        "type": "step_finish", "sessionID": SESSION, "part": {
            "reason": "stop", "cost": 0.0,
            "tokens": {"input": 0, "output": 0, "reasoning": 0, "cache": {"read": 0, "write": 5}},
        },
    });
    let pin = pin(QWEN, "high");
    let turn = fold(&row.to_string(), &pin, &mut |_| {}).unwrap();
    let meta = answer(turn, &pin, &[]).session_meta;
    assert_eq!(meta.get("input_tokens"), None);
    assert_eq!(meta.get("output_tokens"), None);
    assert_eq!(meta.get("reasoning_output_tokens"), None);
    assert_eq!(meta["cache_write_tokens"], 5);
    assert_eq!(meta.get("total_cost_usd"), None);
}

#[test]
fn contradictory_reasoning_and_cache_read_above_totals_are_omitted() {
    let pin = pin(QWEN, "high");
    let record = |tokens: Value| {
        let row = json!({
            "type": "step_finish", "sessionID": SESSION, "part": {
                "reason": "stop", "cost": 0.0, "tokens": tokens,
            },
        });
        let turn = fold(&row.to_string(), &pin, &mut |_| {}).unwrap();
        answer(turn, &pin, &[]).session_meta
    };
    // output -1 + reasoning 2 rounds to output_tokens 1 beside reasoning 2.
    let reasoning = record(json!({
        "input": 1, "output": -1, "reasoning": 2,
        "cache": {"read": 0, "write": 0},
    }));
    assert_eq!(reasoning["input_tokens"], 1);
    assert_eq!(reasoning["output_tokens"], 1);
    assert_eq!(reasoning.get("reasoning_output_tokens"), None);

    // input -1 + cache read 2 rounds to input_tokens 1 beside cache_read 2.
    let cache = record(json!({
        "input": -1, "output": 0, "reasoning": 0,
        "cache": {"read": 2, "write": 0},
    }));
    assert_eq!(cache["input_tokens"], 1);
    assert_eq!(cache.get("cache_read_tokens"), None);
}

#[test]
fn recorded_boxed_turns_fold_hands_and_refused_native_calls() {
    let hands = ["brokkr-hands_workspace_exec"];
    let refused = ["shell", "write", "webfetch", "execute"];
    for (rows, model, effort, calls, text) in [
        (
            record!("l3-scripted-hands-call", "ndjson"), FLASH, "high", hands.as_slice(),
            "TOOL RESULTS: exit=0\nstdout:\n/var/tmp/probe-opencode2/work/l3-scripted-hands-call\n\nstderr:\n".to_owned(),
        ),
        (
            record!("l3-scripted-native-slip", "ndjson"), FLASH, "high", refused.as_slice(),
            format!("TOOL RESULTS: {}", ["shell", "write", "webfetch", "execute"]
                .map(|tool| json!({"error":{"type":"tool.execution","message":format!("No tool named \"{tool}\" is currently available. Please use a tool from the available tool list.")},"content":[]}))
                .map(|value| {
                    let message = value["error"]["message"].to_string();
                    format!(r#"{{"error":{{"type":"tool.execution","message":{message}}},"content":[]}}"#)
                }).join(" | ")),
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
        turn.ended(0).unwrap();
        let expected: Vec<_> = calls.iter().map(|tool| {
            json!({"step": "seat-turn", "turn": 1, "tool": tool})
        }).collect();
        assert_eq!(tools, expected);
        assert_eq!(answer(turn, pin, &[]).answer, Some(json!(text)));
    }
}

#[test]
fn an_invalid_tool_name_refuses_even_on_an_error_row() {
    let pin = pin(FLASH, "high");
    let over_long = "a".repeat(81);
    for tool in ["", "bad name", "-bad", over_long.as_str()] {
        let malformed: Vec<String> = record!("l3-scripted-hands-call", "ndjson")
            .lines()
            .map(|line| {
                let mut row: Value = serde_json::from_str(line).unwrap();
                if row["type"] == "tool_use" {
                    row["part"]["tool"] = json!(tool);
                    row["part"]["state"]["status"] = json!("error");
                }
                row.to_string()
            })
            .collect();
        let mut fold = Fold {
            boxed: true,
            ..Fold::default()
        };
        let mut turns = Vec::new();
        let mut error = None;
        for line in malformed {
            match fold.read(line.as_bytes(), &pin, &mut |event| {
                if event.step == Step::SeatTurn {
                    turns.push(event.row.clone());
                }
            }) {
                Ok(()) => {}
                Err(err) => {
                    error = Some(err);
                    break;
                }
            }
        }
        assert!(matches!(error, Some(TurnError::Row)), "{tool:?}: {error:?}");
        assert!(turns.is_empty(), "{tool:?}: {turns:?}");
    }
}

#[test]
fn recorded_tool_turns_emit_one_positive_seat_turn_per_call() {
    for (rows, expected) in [
        (record!("tools-turn", "ndjson"), &["write", "shell"][..]),
        (
            record!("pin-l1-seat-shape", "ndjson"),
            &["shell", "read", "shell"][..],
        ),
    ] {
        let mut tools = Vec::new();
        let pin = pin(FLASH, "high");
        let turn = fold(rows, &pin, &mut |event| {
            if event.step == Step::SeatTurn {
                tools.push(event.row.clone());
            }
        })
        .unwrap();
        assert_eq!(
            tools,
            expected
                .iter()
                .map(|tool| json!({"step": "seat-turn", "turn": 1, "tool": tool}))
                .collect::<Vec<_>>()
        );
        assert!(tools.iter().all(|row| row.get("status").is_none()));
        turn.ended(0).unwrap();
        if expected.len() == 3 {
            assert!(turn.answer.ends_with("**MARLIN**."));
            let record = answer(turn, &pin, &[]).session_meta;
            assert_eq!(record["input_tokens"], 5920);
            assert_eq!(record["output_tokens"], 242);
            assert_eq!(record.get("reasoning_output_tokens"), None);
            assert_eq!(record["cache_read_tokens"], 3072);
        }
    }
}

#[test]
fn final_tool_calls_and_auto_rejected_stderr_each_refuse() {
    let pin = pin(FLASH, "high");
    let rows = record!("denied-command-ask", "ndjson");
    let stderr = record!("denied-command-ask", "stderr");
    fold(rows, &pin, &mut |_| {}).unwrap().ended(0).unwrap();
    assert!(matches!(
        check_logs(stderr.as_bytes(), false),
        Err(TurnError::SoftDenial)
    ));
    let last_tool = rows
        .lines()
        .find(|row| row.contains(r#""reason":"tool-calls""#))
        .unwrap();
    let turn = fold(last_tool, &pin, &mut |_| {}).unwrap();
    assert!(matches!(turn.ended(0), Err(TurnError::SoftDenial)));
}

#[test]
fn provider_errors_omit_echoed_secrets_and_name_missing_credentials() {
    let pin = pin(FLASH, "high");
    let refusal = fold(record!("bad-key", "ndjson"), &pin, &mut |_| {})
        .err()
        .unwrap();
    assert!(
        matches!(&refusal, TurnError::Provider { name, status: Some(401) } if name == "provider.auth")
    );
    assert_eq!(
        refusal.to_string(),
        "opencode reported provider.auth (HTTP 401)"
    );
    for rows in [
        record!("unknown-model", "ndjson"),
        record!("unknown-provider", "ndjson"),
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
    assert!(matches!(
        fold(record!("bad-flag", "txt"), &pin, &mut |_| {}),
        Err(TurnError::Row)
    ));
    assert!(
        matches!(fold(record!("empty-prompt", "ndjson"), &pin, &mut |_| {}), Err(TurnError::Provider { name, status: None }) if name == "unknown")
    );
    assert!(matches!(Fold::default().ended(1), Err(TurnError::Exit(1))));
    let turn = fold(record!("killed-turn", "ndjson"), &pin, &mut |_| {}).unwrap();
    assert!(matches!(turn.ended(0), Err(TurnError::Incomplete)));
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
    edited["messages"][1]["model"]["variant"] = json!("low");
    assert!(
        matches!(verify_export(&serde_json::to_vec(&edited).unwrap(), SESSION, &high),
        Err(TurnError::Substitution { expected, served }) if expected == format!("{QWEN} (high)") && served == format!("{QWEN} (low)"))
    );
}

#[test]
fn stream_rows_bind_their_identity_and_only_a_last_stop_settles() {
    let rows = record!("tool-less-turn", "ndjson");
    let pin = pin(FLASH, "high");
    let id = "ses_d94cafc0fffe002WeJU16XXHeG";
    let unknown = format!("{rows}{{\"type\":\"future\",\"sessionID\":\"{id}\"}}");
    let turn = fold(&unknown, &pin, &mut |_| {}).unwrap();
    assert!(matches!(turn.ended(0), Err(TurnError::Incomplete)));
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
    edited["messages"][1]["model"]["providerID"] = json!("deepseek");
    assert!(matches!(
        verify_export(&serde_json::to_vec(&edited).unwrap(), SESSION, &high),
        Err(TurnError::Substitution { expected, served })
            if expected == format!("{QWEN} (high)") && served == "deepseek/qwen4-max (high)"
    ));
    edited["messages"][1]["model"]["providerID"] = json!("bad/provider");
    assert!(matches!(
        verify_export(&serde_json::to_vec(&edited).unwrap(), SESSION, &high),
        Err(TurnError::Export)
    ));
    let mut switched: Value = serde_json::from_str(exported()).unwrap();
    let mut other_model = switched["messages"][1]["model"].clone();
    other_model["variant"] = json!("low");
    switched["messages"].as_array_mut().unwrap().push(json!({
        "id": "msg_switched", "type": "model-switched", "model": other_model
    }));
    assert!(matches!(
        verify_export(&serde_json::to_vec(&switched).unwrap(), SESSION, &high),
        Err(TurnError::Substitution { served, .. }) if served == format!("{QWEN} (low)")
    ));
    edited["messages"].as_array_mut().unwrap().truncate(1);
    assert!(matches!(
        verify_export(&serde_json::to_vec(&edited).unwrap(), SESSION, &high),
        Err(TurnError::Export)
    ));

    // Recorded no-model export deserializes cleanly and refuses with ExportModel at verify_pin.
    let no_model_raw = record!("export-key-no-model", "json");
    let no_model_val: Value = serde_json::from_str(no_model_raw).unwrap();
    assert!(no_model_val["info"].get("model").is_none());
    assert!(no_model_val["info"].get("directory").is_none());
    let no_model_id = no_model_val["info"]["id"].as_str().unwrap();
    assert!(matches!(
        verify_export(no_model_raw.as_bytes(), no_model_id, &high),
        Err(TurnError::ExportModel)
    ));
    let mut missing_variant: Value = serde_json::from_str(exported()).unwrap();
    missing_variant["info"]["model"]
        .as_object_mut()
        .unwrap()
        .remove("variant");
    assert!(matches!(
        verify_export(
            &serde_json::to_vec(&missing_variant).unwrap(),
            SESSION,
            &high
        ),
        Err(TurnError::ExportModel)
    ));
    let mut missing_msg_model: Value = serde_json::from_str(exported()).unwrap();
    missing_msg_model["messages"][1]
        .as_object_mut()
        .unwrap()
        .remove("model");
    assert!(matches!(
        verify_export(
            &serde_json::to_vec(&missing_msg_model).unwrap(),
            SESSION,
            &high
        ),
        Err(TurnError::ExportModel)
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
            "error": {"type": name, "message": "a different error"}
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
            "tokens": {"input": 0.0, "output": 0.0, "reasoning": 0.0,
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
fn staged_model_drivers_report_their_unmodelled_serving_shape() {
    use crate::adapter_data::ServingShape;
    use crate::native_controls::{Composed, RebuildRefusal, Serving};

    let composed = Composed {
        extra: Vec::new(),
        managed: Vec::new(),
    };
    for (shape, refusal) in [
        (ServingShape::Opencode, RebuildRefusal::UnmodelledOpencode),
        (ServingShape::Muse, RebuildRefusal::UnmodelledMuse),
        (ServingShape::Vibe, RebuildRefusal::UnmodelledVibe),
    ] {
        assert_eq!(
            crate::adapters::serving_command(shape, &Serving::default(), &composed, None),
            Err(refusal)
        );
    }
}

pub(super) const RESUME_ID: &str = "ses_d93c7d09dffeMItcDPT6eIL1Pc";
pub(super) fn history_export(count: usize) -> Value {
    let mut export: Value =
        serde_json::from_str(record!("session-export-resumed", "json")).unwrap();
    export["info"]["model"] = export["messages"][1]["model"].clone();
    export["messages"].as_array_mut().unwrap().truncate(count);
    export
}

fn read_history(value: &Value) -> Result<export::Export, TurnError> {
    export::Export::read(&serde_json::to_vec(value).unwrap(), RESUME_ID)
}

#[test]
fn recorded_opencode_cold_requires_stable_session_and_export() {
    let default = pin(FLASH, "low");
    let rows = record!("resume-cold", "ndjson");
    let cold = fold(rows, &default, &mut |_| {}).unwrap();
    cold.ended(0).unwrap();
    assert_eq!(cold.session, RESUME_ID);
    let mut bytes = history_export(3);
    let export = read_history(&bytes).unwrap();
    export.verify_pin(&default).unwrap();
    export
        .verify_turn(
            export.directory().unwrap(),
            None,
            cold.finished_message.as_deref(),
        )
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
    let default = pin(FLASH, "low");
    let warm = fold(record!("resume-warm", "ndjson"), &default, &mut |_| {}).unwrap();
    let exit: i32 = record!("resume-warm", "exit").trim().parse().unwrap();
    warm.ended(exit).unwrap();
    assert_eq!(warm.session, RESUME_ID);
    assert_eq!(warm.answer, "PELICAN");
    let before = read_history(&history_export(3)).unwrap();
    let mut bytes = history_export(6);
    let after = read_history(&bytes).unwrap();
    after.verify_pin(&default).unwrap();
    let verify = |export: &export::Export| {
        export.verify_turn(
            before.directory().unwrap(),
            Some(&before),
            warm.finished_message.as_deref(),
        )
    };
    verify(&after).unwrap();
    let empty = read_history(&history_export(0)).unwrap();
    assert!(matches!(
        after.require_history(&empty),
        Err(TurnError::ExportHistory)
    ));
    assert!(matches!(verify(&before), Err(TurnError::ExportTurn)));
    assert!(matches!(
        verify(&read_history(&history_export(2)).unwrap()),
        Err(TurnError::ExportHistory)
    ));
    assert!(matches!(
        after.verify_turn(
            before.directory().unwrap(),
            Some(&after),
            warm.finished_message.as_deref()
        ),
        Err(TurnError::ExportTurn)
    ));
    bytes["info"]["location"]["directory"] = json!("/elsewhere");
    assert!(matches!(
        verify(&read_history(&bytes).unwrap()),
        Err(TurnError::ExportDirectory)
    ));
    bytes["messages"][4]["model"]["variant"] = json!("high");
    assert!(matches!(
        read_history(&bytes).unwrap().verify_pin(&default),
        Err(TurnError::Substitution { expected, served })
            if expected == "deepseek/deepseek-flash (low)" && served == "deepseek/deepseek-flash (high)"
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
            Decline::instance_changed(TurnError::ExportHistory),
            "instance-changed",
        ),
    ] {
        let diagnostic = decline_diagnostic(&decline, &[]);
        let diagnostic = diagnostic
            .strip_prefix("opencode rejoin declined: ")
            .unwrap();
        let mut rows = Vec::new();
        crate::drivers::kept_rejoin::publish_decline(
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
    let mut history = history_export(3);
    let before = read_history(&history).unwrap();
    let mut bytes = history_export(6);
    let verify = |bytes: &Value, before: &export::Export| {
        read_history(bytes).unwrap().verify_turn(
            before.directory().unwrap(),
            Some(before),
            warm.finished_message.as_deref(),
        )
    };

    bytes["messages"][0]["text"] = json!("rewritten");
    assert!(matches!(
        verify(&bytes, &before),
        Err(TurnError::ExportHistory)
    ));

    history["messages"][0]["id"] = bytes["messages"][4]["id"].clone();
    bytes["messages"][0] = history["messages"][0].clone();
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
    let before = read_history(&history_export(3)).unwrap();
    let bytes = history_export(6);
    let verify = |bytes: &Value| {
        read_history(bytes).unwrap().verify_turn(
            before.directory().unwrap(),
            Some(&before),
            warm.finished_message.as_deref(),
        )
    };
    verify(&bytes).unwrap();

    let mut another_user = bytes.clone();
    another_user["messages"]
        .as_array_mut()
        .unwrap()
        .insert(4, bytes["messages"][3].clone());
    assert!(matches!(verify(&another_user), Err(TurnError::ExportTurn)));

    let mut wrong_finish = bytes.clone();
    wrong_finish["messages"][4]["id"] = json!("not-the-streamed-message");
    assert!(matches!(verify(&wrong_finish), Err(TurnError::ExportTurn)));

    for finish in [Value::Null, json!("length")] {
        let mut unfinished = bytes.clone();
        unfinished["messages"][4]["finish"] = finish;
        assert!(matches!(verify(&unfinished), Err(TurnError::ExportTurn)));
    }

    let mut last_user = bytes.clone();
    last_user["messages"][4]["type"] = json!("user");
    assert!(matches!(verify(&last_user), Err(TurnError::ExportTurn)));
    last_user["messages"][4] = bytes["messages"][4].clone();
    last_user["messages"][5]["outcome"] = json!("interrupted");
    assert!(matches!(verify(&last_user), Err(TurnError::ExportTurn)));
    assert!(matches!(
        read_history(&bytes)
            .unwrap()
            .verify_turn(before.directory().unwrap(), Some(&before), None),
        Err(TurnError::ExportTurn)
    ));
}

const ULTRA_NEON: &str = "google-ai-plan/gemini-4-neon";
const ULTRA_CARBON: &str = "google-ai-plan/gemini-4-carbon";
const ULTRA_HELIUM: &str = "google-ai-plan/gemini-helium";

#[test]
fn recorded_ultra_turn_and_export_confirm_pin_and_omit_cost() {
    let carbon_pin = pin(ULTRA_CARBON, "medium");
    let rows = record!("ultra-pin-with-google-carbon-turn", "ndjson");
    let turn = fold(rows, &carbon_pin, &mut |_| {}).unwrap();
    turn.ended(0).unwrap();
    let invocation = answer(turn, &carbon_pin, &[]);
    assert_eq!(invocation.answer, Some(json!("READY")));
    assert_eq!(invocation.session_meta["model"], ULTRA_CARBON);
    assert_eq!(invocation.session_meta["effort"], "medium");
    assert_eq!(invocation.session_meta["input_tokens"], 4592);
    assert_eq!(invocation.session_meta["output_tokens"], 2);
    assert_eq!(invocation.session_meta.get("total_cost_usd"), None);

    // Recorded Neon xhigh export confirms the pin.
    let neon_pin = pin(ULTRA_NEON, "xhigh");
    let export_bytes = record!("export-ultra-neon-xhigh", "json").as_bytes();
    let export = export::Export::read(export_bytes, "ses_d94bfe46dffe2OLYanWm2fw6iD").unwrap();
    export.verify_pin(&neon_pin).unwrap();
}

#[test]
fn ultra_cost_is_omitted_even_when_zero_tokens_or_positive_cost_is_reported() {
    for (cost, tokens) in [
        (
            0.0,
            json!({"input": 0, "output": 0, "reasoning": 0, "cache": {"read": 0, "write": 0}}),
        ),
        (
            1.25,
            json!({"input": 10, "output": 5, "reasoning": 0, "cache": {"read": 0, "write": 0}}),
        ),
    ] {
        let row = json!({
            "type": "step_finish",
            "sessionID": SESSION,
            "part": { "reason": "stop", "cost": cost, "tokens": tokens },
        });
        let pin = pin(ULTRA_HELIUM, "high");
        let turn = fold(&row.to_string(), &pin, &mut |_| {}).unwrap();
        let meta = answer(turn, &pin, &[]).session_meta;
        assert_eq!(meta.get("total_cost_usd"), None);
    }
}

#[test]
fn ultra_quota_and_plan_limit_errors_classify_without_echoing_message_bytes() {
    let helium = pin(ULTRA_HELIUM, "xhigh");
    let secret = "leaked-ultra-token-xyz12345";

    for (status, message, expected_status) in [
        (
            None,
            format!("Google is limiting requests right now. Retrying shortly. {secret}"),
            None,
        ),
        (
            Some(429),
            format!("This model or feature isn't available on the Google AI Ultra plan. {secret}"),
            Some(429),
        ),
        (
            Some(403),
            format!("This model or feature isn't available on the Google AI Ultra plan. {secret}"),
            Some(403),
        ),
        (Some(429), format!("Rate limited {secret}"), Some(429)),
    ] {
        let row = json!({
            "type": "error",
            "sessionID": SESSION,
            "error": { "type": "provider.api", "status": status, "message": message },
        });
        let Err(err) = fold(&row.to_string(), &helium, &mut |_| {}) else {
            panic!("expected quota error");
        };
        assert!(matches!(err, TurnError::UltraQuota { .. }), "{err:?}");
        assert!(!err.to_string().contains(secret));
        let refused = refused_row(err, false, &[]).unwrap();
        let refusal = refused.refusal.unwrap();
        assert_eq!(refusal.class(), RefusalClass::RateLimit);
        assert_eq!(refusal.status(), expected_status);
        assert!(refusal.words().starts_with("quota_exhausted:"));
        assert!(!refusal.words().contains(secret));

        // Same quota error after work started is a lost attempt, not a pre-session refusal.
        assert!(matches!(
            refused_row(TurnError::UltraQuota { status }, true, &[]),
            Err(TurnError::UltraQuota { .. })
        ));
    }
}

#[test]
fn ultra_no_route_and_other_provider_errors_keep_their_classification() {
    let helium = pin(ULTRA_HELIUM, "xhigh");
    let secret = "leaked-ultra-token-xyz12345";

    // The measured plan-limit signature inside provider.no-route is a quota
    // refusal, not a sign-in/no-route refusal.
    let plan_limit_no_route = json!({
        "type": "error",
        "sessionID": SESSION,
        "error": {
            "type": "provider.no-route",
            "message": format!("This model or feature isn't available on the Google AI Ultra plan. {secret}")
        },
    });
    let Err(err) = fold(&plan_limit_no_route.to_string(), &helium, &mut |_| {}) else {
        panic!("expected plan-limit quota refusal");
    };
    assert!(
        matches!(err, TurnError::UltraQuota { status: None }),
        "{err:?}"
    );
    assert!(!err.to_string().contains(secret));
    let refusal = refused_row(err, false, &[]).unwrap().refusal.unwrap();
    assert_eq!(
        (refusal.class(), refusal.status()),
        (RefusalClass::RateLimit, None)
    );
    assert!(refusal.words().starts_with("quota_exhausted:"));
    assert!(!refusal.words().contains(secret));

    // provider.no-route on Ultra names the sign-in command and has no env API key.
    let no_route = json!({
        "type": "error",
        "sessionID": SESSION,
        "error": { "type": "provider.no-route", "message": format!("Model unavailable {secret}") },
    });
    let Err(err) = fold(&no_route.to_string(), &helium, &mut |_| {}) else {
        panic!("expected UltraUnavailable");
    };
    assert!(matches!(err, TurnError::UltraUnavailable { .. }), "{err:?}");
    assert!(err
        .to_string()
        .contains(crate::drivers::opencode::auth::SIGN_IN));
    assert!(!err.to_string().contains(secret));
    let refused = refused_row(err, false, &[]).unwrap();
    assert_eq!(
        refused.refusal.as_ref().unwrap().class(),
        RefusalClass::Other
    );
    assert_eq!(refused.refusal.as_ref().unwrap().status(), None);
    assert!(matches!(
        refused_row(
            TurnError::UltraUnavailable {
                model: ULTRA_HELIUM.into()
            },
            true,
            &[]
        ),
        Err(TurnError::UltraUnavailable { .. })
    ));

    // Non-quota Ultra error (e.g. HTTP 500) remains TurnError::Provider in RefusalClass::Other.
    let other = json!({
        "type": "error",
        "sessionID": SESSION,
        "error": { "type": "provider.api", "status": 500, "message": format!("boom {secret}") },
    });
    let Err(err) = fold(&other.to_string(), &helium, &mut |_| {}) else {
        panic!("expected Provider error");
    };
    assert!(matches!(
        err,
        TurnError::Provider {
            status: Some(500),
            ..
        }
    ));
    assert!(!err.to_string().contains(secret));
}

#[test]
fn provider_message_shaped_as_an_object_still_classifies_from_type_and_status() {
    let helium = pin(ULTRA_HELIUM, "xhigh");
    let structured = json!({
        "type": "error",
        "sessionID": SESSION,
        "error": {"type": "provider.api", "status": 429, "message": {"text": "busy"}},
    });
    let Err(err) = fold(&structured.to_string(), &helium, &mut |_| {}) else {
        panic!("object-shaped message must still decode and classify");
    };
    assert!(matches!(err, TurnError::UltraQuota { status: Some(429) }));

    let qwen = pin(QWEN, "high");
    let Err(err) = fold(&structured.to_string(), &qwen, &mut |_| {}) else {
        panic!("generic provider rate limit must classify");
    };
    assert!(matches!(
        err,
        TurnError::Provider {
            ref name,
            status: Some(429)
        } if name == "provider.api"
    ));
    let refused = refused_row(err, false, &[]).unwrap();
    let refusal = refused.refusal.unwrap();
    assert_eq!(
        (refusal.class(), refusal.status()),
        (RefusalClass::RateLimit, Some(429))
    );
}

#[test]
fn ultra_provider_error_without_a_message_is_not_a_quota_refusal() {
    let helium = pin(ULTRA_HELIUM, "xhigh");
    let bare = json!({
        "type": "error",
        "sessionID": SESSION,
        "error": { "type": "provider.api", "status": 500 },
    });
    let Err(err) = fold(&bare.to_string(), &helium, &mut |_| {}) else {
        panic!("expected Provider error without message");
    };
    assert!(matches!(
        err,
        TurnError::Provider {
            status: Some(500),
            ..
        }
    ));
}
