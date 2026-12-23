use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use serde_json::{json, Value};

use crate::driver_dispatch::{adapter_recording, start_message};
use crate::qoder_driver::{root, write_mode};

fn recording(name: &str) -> String {
    adapter_recording(&Path::new("../../docs/evidence/adapters/pi-cli-1-9").join(name))
}

#[test]
fn pi_driver_uses_the_binary_override_and_refuses_exit_zero_provider_errors() {
    let (_temp, root) = root();
    let fake = fake_pi(&root);
    let ready = recording("tool-less-turn.ndjson");
    let refused = recording("bad-key.ndjson");
    let ready_exit = recording("tool-less-turn.exit");
    let refused_exit = recording("bad-key.exit");
    for (recording, exit, expected) in [
        (ready, ready_exit, "succeeded"),
        (refused, refused_exit, "failed"),
    ] {
        std::fs::write(root.join("recording.ndjson"), recording).unwrap();
        std::fs::write(root.join("recording.exit"), exit).unwrap();
        let messages = drive(&fake, &start_message(&root, "pi"));
        let result = messages
            .iter()
            .find(|msg| msg["type"] == "result")
            .unwrap_or_else(|| panic!("{messages:?}"));
        assert_eq!(result["status"], expected, "{result}");
        assert!(std::fs::read_to_string(root.join("prompt"))
            .unwrap()
            .contains("# role"));
        if expected == "failed" {
            assert!(result["error"]
                .as_str()
                .unwrap()
                .contains("Authentication Fails"));
            assert_eq!(result["result"], Value::Null);
        } else {
            assert_eq!(result["result"]["model"], "deepseek/deepseek-flash");
            assert_eq!(result["result"]["input_tokens"], 431);
            assert_eq!(result["result"].get("total_cost_usd"), None);
            assert_eq!(
                result["result"]["transcript"],
                json!({"kind":"none","locator":"","home":""})
            );
        }
    }
}

#[test]
fn pi_driver_masks_tool_checkpoints_and_bounds_the_masked_target() {
    let (_temp, root) = root();
    let fake = fake_pi(&root);
    let token = format!("bound-{}-end", "abcdefghij".repeat(9));
    let store = root.join("bindings.env");
    write_mode(
        &store,
        format!(
            "PLACEHOLDER_WORD=secret\nTOOL_TOKEN={token}\nQUOTED=escaped\"value\nFIELD=target\n"
        )
        .as_bytes(),
        0o600,
    );
    let mut start: Value = serde_json::from_slice(&start_message(&root, "pi")).unwrap();
    start["input"]["secrets"] = json!(["PLACEHOLDER_WORD", "TOOL_TOKEN", "QUOTED"]);
    start["input"]["secrets_file"] = json!(store);

    let recording = recording("tool-less-turn.ndjson");
    let (session, rest) = recording.split_once('\n').unwrap();
    let tool_start = json!({
        "type": "tool_execution_start", "toolCallId": token, "toolName": "write",
        "args": {"path": format!(r#"/work/{token}/escaped\"value/{}"#, "x".repeat(80))}
    });
    let tool_end = json!({
        "type": "tool_execution_end", "toolCallId": token, "toolName": "write",
        "isError": false
    });
    let multiline = json!({
        "type": "tool_execution_start", "toolCallId": "read-2", "toolName": "read",
        "args": {"path": "/work/file\nsecond line"}
    });
    std::fs::write(
        root.join("recording.ndjson"),
        format!("{session}\n{tool_start}\n{tool_end}\n{multiline}\n{rest}"),
    )
    .unwrap();
    std::fs::write(root.join("recording.exit"), "0\n").unwrap();

    let messages = drive(&fake, format!("{start}\n").as_bytes());
    let checkpoints: Vec<_> = messages
        .iter()
        .filter(|message| message["type"] == "checkpoint")
        .map(|message| &message["data"])
        .filter(|row| {
            matches!(
                row["step"].as_str(),
                Some("item-started" | "item-completed")
            )
        })
        .collect();
    let projected =
        json!("/work/[[secret:PLACEHOLDER_WORD]:TOOL_TOKEN]/[[secret:PLACEHOLDER_WORD]:QUOTED]/");
    assert_eq!(
        checkpoints,
        [
            &json!({
                "step": "item-started", "turn": 1, "tool": "write",
                "target": projected,
                "model": "deepseek/deepseek-flash", "effort": "high"
            }),
            &json!({
                "step": "item-completed", "turn": 1, "tool": "write",
                "model": "deepseek/deepseek-flash", "effort": "high"
            }),
            &json!({
                "step": "item-started", "turn": 1, "tool": "read",
                "target": "/work/file", "model": "deepseek/deepseek-flash", "effort": "high"
            }),
        ]
    );
    for checkpoint in &checkpoints {
        crate::driver_dispatch::assert_v10_checkpoint(checkpoint);
    }

    start["input"]["secrets"]
        .as_array_mut()
        .unwrap()
        .push(json!("FIELD"));
    let messages = drive(&fake, format!("{start}\n").as_bytes());
    let row = &messages
        .iter()
        .find(|message| message["data"]["step"] == "item-started")
        .unwrap()["data"];
    assert_eq!(row.get("target"), None);
    assert_eq!(row["[secret:FIELD]"], projected);
}

/// The boxed namespace start both boxed pi driver tests build on.
fn boxed_start(root: &Path) -> Value {
    use brokkr_protocol::native_controls::{
        SealedAssessment, SealedBoundary, SealedDialect, SealedIsolation, SealedServers,
        SealedServing, ARTIFACT_ROOT, SERVING_INPUTS,
    };
    let sealed = SealedServing {
        spec: Some(Default::default()),
        dialect: SealedDialect {
            stands: Some(SealedBoundary::Namespace),
            ..SealedDialect::default()
        },
        isolation: SealedIsolation {
            servers: SealedServers::Hands,
            cold: SealedAssessment::Measured,
            ..SealedIsolation::default()
        },
        pins: Vec::new(),
    };
    let mut start: Value = serde_json::from_slice(&start_message(root, "pi")).unwrap();
    start["input"][SERVING_INPUTS] = sealed.value();
    start["input"][ARTIFACT_ROOT] = json!(root);
    start["input"]["hands"] = json!("boxed");
    start["input"]["boundary"] = json!("namespace");
    start
}

fn fake_pi(root: &Path) -> std::path::PathBuf {
    let fake = root.join("fake-pi");
    write_mode(
        &fake,
        br#"#!/bin/sh
set -eu
cat > prompt
[ "$4" = "--no-session" ]
[ "$PI_CODING_AGENT_DIR" = "$6" ]
[ -r "${21}" ]
printf '{"result":"complete","total_cost_usd":0}' > result-pi.json
cat recording.ndjson
exit "$(cat recording.exit)"
"#,
        0o755,
    );
    fake
}

fn drive(fake: &Path, start: &[u8]) -> Vec<Value> {
    drive_with_effort(fake, start, "high")
}

fn drive_with_effort(fake: &Path, start: &[u8], effort: &str) -> Vec<Value> {
    drive_pin(fake, start, "deepseek/deepseek-flash", effort)
}

fn drive_pin(fake: &Path, start: &[u8], pin: &str, effort: &str) -> Vec<Value> {
    let mut driver =
        crate::built::brokkr(["driver", "pi", "--", "--model", pin, "--thinking", effort])
            .env("BROKKR_PI_BIN", fake)
            .env("PI_CODING_AGENT_DIR", fake.parent().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
    driver.stdin.take().unwrap().write_all(start).unwrap();
    let out = driver.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::str::from_utf8(&out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn assert_ultra_v9_turn(messages: &[Value], path: &str, expected_target: Option<&str>) {
    let result = messages.iter().find(|msg| msg["type"] == "result").unwrap();
    assert_eq!(result["status"], "succeeded", "{result}");
    let record = &result["result"];
    assert_eq!(record["result"], "complete");
    assert_eq!(record["model"], "google-ai-ultra/gemini-4-neon");
    // input_tokens includes the cache-read subset (1302 + 2944).
    assert_eq!(record["input_tokens"], 1302 + 2944);
    assert_eq!(record["output_tokens"], 19);
    assert_eq!(record["cache_read_tokens"], 2944);
    assert_eq!(record.get("cache_write_tokens"), None);
    assert_eq!(record.get("reasoning_output_tokens"), None);
    let checkpoints: Vec<&Value> = messages
        .iter()
        .filter(|msg| msg["type"] == "checkpoint")
        .map(|msg| &msg["data"])
        .collect();
    assert_eq!(checkpoints.len(), 3, "{checkpoints:?}");
    assert_eq!(checkpoints[0]["step"], "item-started");
    assert_eq!(checkpoints[0]["turn"], 1);
    assert_eq!(checkpoints[0]["tool"], "mcp__brokkr__workspace");
    assert_eq!(
        checkpoints[0].get("target"),
        None,
        "{path:?}: {checkpoints:?}"
    );
    assert_eq!(
        checkpoints[0].get("[secret:FIELD]").and_then(Value::as_str),
        expected_target,
        "{path:?}: {checkpoints:?}"
    );
    assert_eq!(checkpoints[1]["step"], "item-completed");
    assert_eq!(checkpoints[1]["turn"], 1);
    assert_eq!(checkpoints[1]["tool"], "mcp__brokkr__workspace");
    assert_eq!(checkpoints[2]["step"], "pi-session-finished");
    for checkpoint in &checkpoints {
        // The frozen v9 schema admits no masked key; the engine refuses a
        // checkpoint whose key carries a marker as Unattributable before
        // journaling (decision 0114 D3 invariant 3).
        if checkpoint.get("[secret:FIELD]").is_none() {
            crate::driver_dispatch::assert_v10_checkpoint(checkpoint);
        }
    }
    crate::driver_dispatch::assert_v10_result(record);
}

#[test]
fn pi_ultra_turn_omits_zero_counters_and_validates_under_v9() {
    let (_temp, root) = root();
    let fake = root.join("fake-pi");
    write_mode(
        &fake,
        br#"#!/bin/sh
set -eu
cat > prompt
[ "$4" = "--no-session" ]
[ "$PI_CODING_AGENT_DIR" = "$6" ]
[ -r "${6}/mcp.json" ]
printf '{"result":"complete","total_cost_usd":0}' > result-pi.json
cat recording.ndjson
"#,
        0o755,
    );
    write_mode(
        &root.join("auth.json"),
        br#"{"google-ai-ultra":{"type":"oauth","refresh":"fixture-refresh-token","access":"fixture-access-token","expires":1720000000000,"dpopKey":{"kty":"EC","crv":"P-256","x":"fixture-dpop-x-coord","y":"fixture-dpop-y-coord","d":"fixture-private-key"},"dpopNonce":"fixture-dpop-nonce"}}"#,
        0o600,
    );
    let store = root.join("bindings.env");
    write_mode(&store, b"FIELD=target\n", 0o600);
    let mut start = boxed_start(&root);
    start["input"]["secrets"] = json!(["FIELD"]);
    start["input"]["secrets_file"] = json!(store);
    let start = format!("{start}\n");
    let session = recording("ultra-l1-neon.ndjson")
        .lines()
        .next()
        .unwrap()
        .to_owned();
    let declared = json!({
        "type": "message_end",
        "message": {
            "role": "system",
            "toolsAdded": [{"name": "mcp__brokkr__workspace"}]
        }
    });
    let answer = json!({
        "type": "message_end",
        "message": {
            "role": "assistant", "provider": "google-ai-ultra", "model": "gemini-4-neon",
            "thinkingLevel": "high", "stopReason": "stop",
            "usage": {"input": 1302, "output": 19, "cacheRead": 2944, "cacheWrite": 0, "reasoning": 0},
            "content": [{"type": "text", "text": "READY"}]
        }
    });
    let tool_end = json!({
        "type": "tool_execution_end", "toolCallId": "call-ultra-1",
        "toolName": "mcp__brokkr__workspace", "isError": false
    });
    let settled = json!({"type": "agent_settled", "aborted": false});
    for (path, expected_target) in [
        ("note.txt", Some("note.txt")),
        ("", None),
        ("\nnote.txt", None),
    ] {
        let tool_start = json!({
            "type": "tool_execution_start", "toolCallId": "call-ultra-1",
            "toolName": "mcp__brokkr__workspace", "args": {"path": path}
        });
        std::fs::write(
            root.join("recording.ndjson"),
            format!("{session}\n{declared}\n{tool_start}\n{tool_end}\n{answer}\n{settled}\n"),
        )
        .unwrap();

        let messages = drive_pin(
            &fake,
            start.as_bytes(),
            "google-ai-ultra/gemini-4-neon",
            "high",
        );
        assert_ultra_v9_turn(&messages, path, expected_target);
    }
}

#[test]
fn pi_driver_requires_the_boxed_workspace_tool_before_answering() {
    use brokkr_protocol::adapter_data::KEPT_SESSION_HOME;

    let (_temp, root) = root();
    let fake = root.join("fake-pi");
    write_mode(
        &fake,
        br#"#!/bin/sh
set -eu
[ "$4" = "--no-session" ]
[ "$PI_CODING_AGENT_DIR" = "$6" ]
[ -r "${6}/mcp.json" ]
cat > prompt
printf '{"result":"complete","total_cost_usd":0}' > result-pi.json
cat recording.ndjson
"#,
        0o755,
    );
    let mut start = boxed_start(&root);
    let store = root.join("kept");
    start["input"][KEPT_SESSION_HOME] = json!(store);
    start["input"]["resume_context"] = json!({
        "declared_transcript_kind": "pi-session",
        "declared_root_session_kind": "pi-session",
    });

    // Rebind the recorded sentinel names to the production server's
    // declaration. The fold tests read the original lab streams in place.
    let boxed = recording("iso-20-l3-engine-mcp-proxy.ndjson");
    let stdout: String = boxed
        .lines()
        .map(|line| {
            let line = line.replace(
                "mcp__engine_hands__workspace_exec",
                "mcp__brokkr__workspace",
            );
            let mut row: Value = serde_json::from_str(&line).unwrap();
            if let Some(tools) = row["message"]["toolsAdded"].as_array_mut() {
                tools.retain(|tool| tool["name"] != "mcp__engine_hands__engine_ping");
            }
            format!("{row}\n")
        })
        .collect();
    std::fs::write(root.join("recording.ndjson"), stdout).unwrap();
    let start = format!("{start}\n");
    let messages = drive_with_effort(&fake, start.as_bytes(), "off");
    let result = messages.iter().find(|msg| msg["type"] == "result").unwrap();
    assert_eq!(result["status"], "succeeded", "{result}");
    assert_eq!(result["result"]["model"], "deepseek/deepseek-flash");
    assert!(!store.exists());
    let retained = messages
        .iter()
        .filter_map(|msg| msg["data"]["step"].as_str())
        .filter(|step| matches!(*step, "transcript" | "harness-started"))
        .collect::<Vec<_>>();
    assert_eq!(retained, Vec::<&str>::new());
    let tool = messages
        .iter()
        .find(|message| message["data"]["step"] == "item-completed")
        .unwrap();
    assert_eq!(tool["data"]["tool"], "mcp__brokkr__workspace");
    assert_eq!(tool["data"]["turn"], 1);
    assert_eq!(tool["data"].get("tool_use_id"), None);
    assert_eq!(tool["data"].get("is_error"), None);
    let prompt = std::fs::read_to_string(root.join("prompt")).unwrap();
    assert!(prompt.contains("Your hands are boxed:"));
    assert!(prompt.contains("through the `mcp__brokkr__workspace` tool"));

    let stdout = recording("l3-server-fails-to-start.ndjson");
    std::fs::write(root.join("recording.ndjson"), stdout).unwrap();
    let messages = drive_with_effort(&fake, start.as_bytes(), "off");
    let result = messages.iter().find(|msg| msg["type"] == "result").unwrap();
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["result"], Value::Null);
    assert_eq!(
        result["refusal"]["words"],
        "hands_unconfirmed: pi declared tools [], expected [mcp__brokkr__workspace]"
    );
}
