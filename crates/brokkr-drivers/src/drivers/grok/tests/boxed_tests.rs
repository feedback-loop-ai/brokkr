//! Level 3 boxed hands tests for Grok Build (decision 0184).

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, ErrorKind},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::{
    default_pin, launch_ctx, live_wire_tests, record,
    schema_tests::{
        check_outer_stream_envelopes, extract_builder_flags, feed_stream_row, matches_seat_argv,
        parse_seat_flags, tool_body_shape, with_json_args, with_result_variants, SeatArgvSpec,
        StreamObs,
    },
    shape::{fields_to_shape, Obs, Shape},
    strings, LaunchFixture, ID, MODEL, SERVED,
};
use crate::{
    adapter_data::AdapterKind,
    adapters::{self, mcp, step::Step},
    drivers::{
        grok::{
            boxed::{self, ToolSurface},
            fold::{Error as FoldError, Finished, Fold},
            launch::{self, Error as LaunchError, Hands, Plan},
            rows, session,
            wire::Object,
            workspace_tool, GrokDriver,
        },
        DriverError, HarnessDriver, SeatArgv,
    },
    hands::{HandsSpec, SERVER_NAME, TOOL_NAME},
    native_controls::{
        SealedAssessment, SealedBoundary, SealedDialect, SealedFence, SealedIsolation,
        SealedServers, SealedServing, ARTIFACT_ROOT, SERVING_INPUTS,
    },
};

fn evidence_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/evidence/adapters/grok-build-1-0")
        .join(rel)
}

const VALID_EVENTS: &str = concat!(
    r#"{"type":"mcp_config_resolved","servers":[{"name":"brokkr","transport":"stdio"}]}"#,
    "\n",
    r#"{"type":"mcp_server_connected","server_name":"brokkr","tools":["workspace"]}"#,
    "\n",
    r#"{"type":"mcp_init_completed","total_servers":1,"succeeded":1,"failed":0,"auth_required":0}"#,
    "\n",
    r#"{"type":"turn_ended","outcome":"completed"}"#,
);

fn stage_evidence_session(folder: &str, session_id: &str, files: &[&str]) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let dst = home.path().join(".grok/sessions/ws").join(session_id);
    fs::create_dir_all(&dst).unwrap();
    let src = evidence_path(folder);
    for file in files {
        fs::copy(src.join(file), dst.join(file)).unwrap();
    }
    home
}

fn boxed_surface() -> ToolSurface {
    ToolSurface::boxed_default()
}

fn fold_boxed(surface: ToolSurface, lines: &[&str]) -> (Fold, Vec<(Step, serde_json::Value)>) {
    let mut fold = Fold::new_for(default_pin(), surface);
    let mut emitted = Vec::new();
    for line in lines {
        fold.read(line.as_bytes(), &mut |event| {
            emitted.push((event.step, event.row.clone()));
        });
    }
    (fold, emitted)
}

fn finish_workspace_turn(tool_input: &str, result_json: &str) -> Result<Finished, FoldError> {
    let lines = boxed_stream_lines("brokkr__workspace", tool_input, result_json);
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (fold, _) = fold_boxed(boxed_surface(), &refs);
    fold.finish(0, b"", &[])
}

fn boxed_stream_lines(tool_name: &str, tool_input: &str, result_json: &str) -> Vec<String> {
    let args = serde_json::to_string(&json!({
        "tool_name": tool_name,
        "tool_input": serde_json::from_str::<serde_json::Value>(tool_input).unwrap(),
    }))
    .unwrap();
    let args_esc = serde_json::to_string(&args).unwrap();
    vec![
        format!(
            r#"{{"type":"system","subtype":"init","apiKeySource":"login","cwd":"/work","session_id":"{ID}","model":"{MODEL}","permissionMode":"default"}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"call-s","tool_call":{{"function":{{"name":"search_tool","arguments":"{{\"query\":\"brokkr workspace\",\"limit\":null}}"}},"startedAtMs":"1"}},"session_id":"{ID}","timestamp_ms":1}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"completed","call_id":"call-s","tool_call":{{"function":{{"name":"search_tool","arguments":"{{\"query\":\"brokkr workspace\",\"limit\":null}}","result":{{"success":{{"type":"SearchTool","result_count":1,"content":"[]"}}}}}},"startedAtMs":"1","completedAtMs":"2"}},"session_id":"{ID}","timestamp_ms":2}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"call-u","tool_call":{{"function":{{"name":"use_tool","arguments":{args_esc}}},"startedAtMs":"3"}},"session_id":"{ID}","timestamp_ms":3}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"completed","call_id":"call-u","tool_call":{{"function":{{"name":"use_tool","arguments":{args_esc},"result":{result_json}}},"startedAtMs":"3","completedAtMs":"4"}},"session_id":"{ID}","timestamp_ms":4}}"#
        ),
        format!(
            r#"{{"type":"result","subtype":"success","duration_ms":10,"duration_api_ms":10,"is_error":false,"result":"done","session_id":"{ID}","request_id":"req-1","usage":{{"inputTokens":10,"outputTokens":5,"cacheReadTokens":0,"cacheWriteTokens":0,"reasoningTokens":0}}}}"#
        ),
    ]
}

fn sealed_boxed_input(scratch: &Path, artifacts: &Path) -> serde_json::Value {
    let isolation = SealedIsolation {
        servers: SealedServers::Hands,
        cold: SealedAssessment::Measured,
        replacement: SealedAssessment::Measured,
        resume: BTreeMap::new(),
        fence: SealedFence::Standing,
        measured_versions: Vec::new(),
    };
    let sealed = SealedServing {
        dialect: SealedDialect {
            stands: Some(SealedBoundary::Namespace),
            ..Default::default()
        },
        pins: Vec::new(),
        spec: Some(HandsSpec::default()),
        isolation,
    };
    json!({
        "hands": "boxed",
        "scratch_dir": scratch,
        ARTIFACT_ROOT: artifacts,
        SERVING_INPUTS: sealed.value(),
    })
}

#[test]
fn grok_boxed_launch_stages_agent_file_without_hook_and_drops_always_approve() {
    let fixture = LaunchFixture::new();
    let workdir = fixture.workdir.to_str().unwrap();
    let input = json!({"scratch_dir": fixture.root.path().join("scratch")});
    let seat = LaunchFixture::pin_seat();
    fs::write(fixture.workdir.join("AGENTS.md"), "Stay inside the box.").unwrap();
    let ctx = launch_ctx("fake-grok", &seat, workdir, &input);
    let hands = Hands::Boxed {
        command: "/engine/brokkr".into(),
        args: vec![
            "hands".into(),
            "serve".into(),
            "--workdir".into(),
            "/ws".into(),
        ],
    };
    let plan = Plan::stage_with_hands(
        &ctx,
        Some(fixture.operator.as_os_str()),
        Path::new("relative-ignored-when-boxed"),
        hands,
    )
    .unwrap();

    assert_eq!(plan.surface, boxed_surface());
    assert!(plan.home.join(".grok/auth.json").is_symlink());
    assert!(!plan.home.join(".grok/config.toml").exists());
    assert!(!plan.argv.iter().any(|arg| arg == "--always-approve"));
    assert!(plan
        .argv
        .windows(2)
        .any(|w| w == ["--tools", "search_tool,use_tool"]));
    assert!(plan
        .argv
        .windows(2)
        .any(|w| w == ["--allow", "MCPTool(brokkr__*)"]));
    assert!(plan
        .argv
        .iter()
        .any(|arg| arg == "--rules=Stay inside the box."));

    let agent_idx = plan.argv.iter().position(|arg| arg == "--agent").unwrap();
    let agent_path = Path::new(&plan.argv[agent_idx + 1]);
    let agent_text = fs::read_to_string(agent_path).unwrap();
    assert!(agent_text.contains("mcpServers:\n  - name: brokkr\n"));
    assert!(agent_text.contains("    command: \"/engine/brokkr\"\n"));
    assert!(agent_text.contains("    args: [\"hands\",\"serve\",\"--workdir\",\"/ws\"]\n"));
    assert!(agent_text.contains("    env: []\n"));

    let with_bash = SeatArgv::parse_for(
        AdapterKind::Grok,
        &strings(&[
            "-m",
            MODEL,
            "--reasoning-effort",
            "high",
            "--allow-bash",
            "ls",
        ]),
    );
    let bash_ctx = launch_ctx(
        "fake-grok",
        &with_bash,
        fixture.workdir.to_str().unwrap(),
        &input,
    );
    let bash_hands = Hands::Boxed {
        command: "/engine/brokkr".into(),
        args: vec!["hands".into(), "serve".into()],
    };
    assert!(matches!(
        Plan::stage_with_hands(
            &bash_ctx,
            Some(fixture.operator.as_os_str()),
            Path::new("/x"),
            bash_hands,
        ),
        Err(LaunchError::BoxedBash)
    ));
}

#[test]
fn grok_boxed_plan_build_binds_sealed_hands_and_renders_grok_hands_prompt() {
    let fixture = LaunchFixture::new();
    let artifacts = fixture.root.path().join("artifacts");
    fs::create_dir(&artifacts).unwrap();
    let seat = LaunchFixture::pin_seat();
    let input = sealed_boxed_input(&fixture.root.path().join("scratch"), &artifacts);

    let charter = fixture.root.path().join("charter.md");
    fs::write(&charter, "Charter.").unwrap();
    let mut prompt_input = input.clone();
    prompt_input["role_path"] = json!(charter);
    prompt_input["feature"] = json!("Feature.");
    prompt_input["phase"] = json!("work");
    prompt_input["result_path"] = json!("/work/result.json");
    prompt_input["allowed_results"] = json!(["complete"]);
    let prompt = adapters::render_prompt(&prompt_input, AdapterKind::Grok).unwrap();
    assert_eq!(workspace_tool(), "brokkr__workspace");
    assert!(prompt.contains("through the `brokkr__workspace` tool."));
    assert!(prompt.contains(
        "Use `search_tool` to find it and `use_tool` with `tool_name` set to `brokkr__workspace`"
    ));

    let mut _home = crate::env_guard::EnvGuard::lock();
    _home.set("HOME", fixture.operator.as_os_str());
    let ctx = launch_ctx(
        "fake-grok",
        &seat,
        fixture.workdir.to_str().unwrap(),
        &input,
    );
    let plan = GrokDriver.plan_launch(&ctx, false).unwrap();
    assert_eq!(plan.surface, boxed_surface());
    let agent_idx = plan.argv.iter().position(|arg| arg == "--agent").unwrap();
    let agent_text = fs::read_to_string(&plan.argv[agent_idx + 1]).unwrap();
    assert!(agent_text.contains("- name: brokkr"));
    assert!(agent_text.contains("\"hands\",\"serve\""));
}

#[test]
fn grok_boxed_fold_accepts_recorded_l3_hands_only_and_verifies_session_store() {
    let raw = record("l3-hands-only.ndjson");
    let text = std::str::from_utf8(&raw).unwrap();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let lab_surface = ToolSurface::Boxed {
        server: "engine_sentinel",
        tool: "sentinel_ping",
    };
    let (fold, emitted) = fold_boxed(lab_surface, &lines);
    let finished = fold.finish(0, b"", &[]).unwrap();
    assert!(finished.answer.contains("PONG-engine"));
    assert_eq!(
        emitted,
        vec![
            (
                Step::ItemStarted,
                json!({"step": "item-started", "turn": 1, "tool": "search_tool"})
            ),
            (
                Step::ItemCompleted,
                json!({"step": "item-completed", "turn": 1, "tool": "search_tool"})
            ),
            (
                Step::ItemStarted,
                json!({"step": "item-started", "turn": 1, "tool": "use_tool"})
            ),
            (
                Step::ItemCompleted,
                json!({"step": "item-completed", "turn": 1, "tool": "use_tool"})
            ),
        ]
    );

    let home = stage_evidence_session(
        "session-store-l3-hands-only",
        &finished.session,
        &[
            "chat_history.jsonl",
            "events.jsonl",
            "tool_definitions.json",
        ],
    );
    finished.verify(home.path(), default_pin()).unwrap();

    // Under the production brokkr/workspace surface, engine_sentinel__sentinel_ping is refused
    // before emitting any use_tool checkpoint.
    let (prod_fold, prod_emitted) = fold_boxed(boxed_surface(), &lines);
    assert!(matches!(
        prod_fold.finish(0, b"", &[]),
        Err(FoldError::UnadmittedTool(name)) if name == "engine_sentinel__sentinel_ping"
    ));
    assert!(!prod_emitted
        .iter()
        .any(|(_, row)| row["tool"] == "use_tool"));
}

#[test]
fn grok_boxed_fold_refuses_recorded_native_via_use_tool_and_native_tools() {
    for recording in [
        "l3-native-via-use-tool.ndjson",
        "l3-native-via-use-tool-always-approve.ndjson",
    ] {
        let raw = record(recording);
        let text = std::str::from_utf8(&raw).unwrap();
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let (fold, _) = fold_boxed(boxed_surface(), &lines);
        assert!(
            matches!(
                fold.finish(0, b"", &[]),
                Err(FoldError::UnadmittedTool(name)) if name == "run_terminal_command"
            ),
            "{recording}"
        );
    }

    let native_fn = format!(
        r#"{{"type":"tool_call","subtype":"started","call_id":"c1","tool_call":{{"function":{{"name":"write","arguments":"{{\"file_path\":\"a\",\"content\":\"b\"}}"}},"startedAtMs":"1"}},"session_id":"{ID}","timestamp_ms":1}}"#
    );
    let (fold, emitted) = fold_boxed(boxed_surface(), &[&native_fn]);
    assert!(matches!(
        fold.finish(0, b"", &[]),
        Err(FoldError::UnadmittedTool(name)) if name == "write"
    ));
    assert!(emitted.is_empty());

    let dedicated = format!(
        r#"{{"type":"tool_call","subtype":"started","call_id":"c1","tool_call":{{"shellToolCall":{{"args":{{"command":"ls","description":"ls"}}}},"startedAtMs":"1"}},"session_id":"{ID}","timestamp_ms":1}}"#
    );
    let (fold, emitted) = fold_boxed(boxed_surface(), &[&dedicated]);
    assert!(matches!(
        fold.finish(0, b"", &[]),
        Err(FoldError::InvalidToolObject { .. })
    ));
    assert!(emitted.is_empty());

    let search = format!(
        r#"{{"type":"tool_call","subtype":"started","call_id":"c1","tool_call":{{"function":{{"name":"search_tool","arguments":"{{\"query\":\"ws\"}}"}},"startedAtMs":"1"}},"session_id":"{ID}","timestamp_ms":1}}"#
    );
    let (fold, _) = fold_boxed(ToolSurface::Native, &[&search]);
    assert!(matches!(
        fold.finish(0, b"", &[]),
        Err(FoldError::UnadmittedTool(name)) if name == "search_tool"
    ));
}

#[test]
fn grok_boxed_fold_validates_use_tool_arguments_and_results() {
    const OK_RESULT: &str = r#"{"success":{"type":"MCP","tool_name":"workspace","server_name":"brokkr","output":{"OkayOutput":"ok"}}}"#;
    assert!(finish_workspace_turn(r#"{"command":"ls","timeoutMs":5000}"#, OK_RESULT).is_ok());
    assert!(finish_workspace_turn(
        r#"{"command":"ls"}"#,
        r#"{"error":{"error":"tool_execution_failed","message":"timeout"}}"#,
    )
    .is_ok());

    for bad_result in [
        "123",
        r#"{"success":{"type":"Other","tool_name":"workspace","server_name":"brokkr","output":{"OkayOutput":"ok"}}}"#,
        r#"{"success":{"type":"MCP","tool_name":"workspace","server_name":"other","output":{"OkayOutput":"ok"}}}"#,
        r#"{"success":{"type":"MCP","tool_name":"other","server_name":"brokkr","output":{"OkayOutput":"ok"}}}"#,
        r#"{"success":{"type":"MCP","tool_name":"workspace","server_name":"brokkr","output":{"ErrorOutput":"exit 1"}}}"#,
        r#"{"success":{"type":"MCP","tool_name":"workspace","server_name":"brokkr","output":{"OkayOutput":1}}}"#,
    ] {
        assert!(
            matches!(
                finish_workspace_turn(r#"{"command":"ls"}"#, bad_result),
                Err(FoldError::MalformedRow { .. })
            ),
            "expected MalformedRow for {bad_result}"
        );
    }

    for bad_search_result in [
        r#"{"success":{"type":"Wrong","result_count":0,"content":""}}"#,
        r#"{"error":{"error":"tool_execution_failed","message":"uncaptured"}}"#,
    ] {
        let bad_search = format!(
            r#"{{"type":"tool_call","subtype":"completed","call_id":"call-s","tool_call":{{"function":{{"name":"search_tool","arguments":"{{\"query\":\"x\"}}","result":{bad_search_result}}},"startedAtMs":"1","completedAtMs":"2"}},"session_id":"{ID}","timestamp_ms":2}}"#
        );
        let (fold, _) = fold_boxed(boxed_surface(), &[&bad_search]);
        assert!(
            matches!(
                fold.finish(0, b"", &[]),
                Err(FoldError::MalformedRow { .. })
            ),
            "{bad_search_result}"
        );
    }

    for bad_args in [
        r#"{"tool_name":"brokkr__workspace","tool_input_file":"/etc/passwd"}"#,
        r#"{"file":"/etc/passwd"}"#,
        r#"{"tool_name":"brokkr__workspace","tool_input":{"command":"ls","nested":{}}}"#,
        r#"{"tool_name":"brokkr__workspace","tool_input":{"command":true}}"#,
    ] {
        let esc = serde_json::to_string(bad_args).unwrap();
        let line = format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","tool_call":{{"function":{{"name":"use_tool","arguments":{esc}}},"startedAtMs":"1"}},"session_id":"{ID}","timestamp_ms":1}}"#
        );
        let (fold, _) = fold_boxed(boxed_surface(), &[&line]);
        assert!(
            matches!(
                fold.finish(0, b"", &[]),
                Err(FoldError::MalformedRow { .. })
            ),
            "{bad_args}"
        );
    }
}

#[test]
fn grok_boxed_verify_refuses_recorded_mcp_start_failure() {
    let raw = record("l3-mcp-start-failure.ndjson");
    let text = std::str::from_utf8(&raw).unwrap();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let (fold, _) = fold_boxed(
        ToolSurface::Boxed {
            server: "engine_sentinel",
            tool: "sentinel_ping",
        },
        &lines,
    );
    let finished = fold.finish(0, b"", &[]).unwrap();

    let home = stage_evidence_session(
        "session-store-l3-mcp-start-failure",
        &finished.session,
        &["events.jsonl", "tool_definitions.json"],
    );
    assert!(matches!(
        finished.verify(home.path(), default_pin()),
        Err(FoldError::Session(session::Error::Boxed(
            boxed::Error::McpServerFailed { server }
        ))) if server == "engine_sentinel"
    ));
}

#[test]
fn grok_boxed_events_cover_every_refusal_branch() {
    boxed::check_events(&mut Cursor::new(VALID_EVENTS), SERVER_NAME, TOOL_NAME).unwrap();

    for (row, expected_server) in [
        (
            r#"{"type":"mcp_server_failed","server_name":"brokkr"}"#,
            "brokkr",
        ),
        (r#"{"type":"mcp_server_failed"}"#, "unknown"),
        (
            r#"{"type":"mcp_init_completed","total_servers":1,"succeeded":0,"failed":1,"auth_required":0,"failed_servers":["brokkr"]}"#,
            "brokkr",
        ),
        (
            r#"{"type":"mcp_init_completed","total_servers":1,"succeeded":0,"failed":1,"auth_required":0}"#,
            "brokkr",
        ),
    ] {
        assert!(
            matches!(
                boxed::check_events(&mut Cursor::new(row), SERVER_NAME, TOOL_NAME),
                Err(boxed::Error::McpServerFailed { server }) if server == expected_server
            ),
            "{row}"
        );
    }

    for bad_isolation in [
        r#"{"type":"mcp_config_resolved","servers":[]}"#,
        r#"{"type":"mcp_config_resolved","servers":[{"name":"brokkr"},{"name":"other"}]}"#,
        r#"{"type":"mcp_config_resolved","servers":[{"name":"other"}]}"#,
        r#"{"type":"mcp_server_connected","server_name":"other","tools":["workspace"]}"#,
        r#"{"type":"mcp_server_connected","server_name":"brokkr","tools":["other"]}"#,
        r#"{"type":"mcp_init_completed","total_servers":2,"succeeded":1,"failed":0,"auth_required":0}"#,
        r#"{"type":"mcp_init_completed","total_servers":1,"succeeded":0,"failed":0,"auth_required":0}"#,
        r#"{"type":"mcp_init_completed","total_servers":1,"succeeded":1,"failed":0,"auth_required":1}"#,
    ] {
        assert!(
            matches!(
                boxed::check_events(&mut Cursor::new(bad_isolation), SERVER_NAME, TOOL_NAME),
                Err(boxed::Error::McpIsolation { .. })
            ),
            "{bad_isolation}"
        );
    }

    for incomplete in [
        "",
        r#"{"type":"mcp_server_connected","server_name":"brokkr","tools":["workspace"]}"#,
        r#"{"type":"mcp_init_completed","total_servers":1,"succeeded":1,"failed":0,"auth_required":0}"#,
    ] {
        assert!(
            matches!(
                boxed::check_events(&mut Cursor::new(incomplete), SERVER_NAME, TOOL_NAME),
                Err(boxed::Error::McpNotConnected { expected: "brokkr" })
            ),
            "{incomplete}"
        );
    }

    assert!(matches!(
        boxed::check_events(&mut Cursor::new(&b"\xff\n"[..]), SERVER_NAME, TOOL_NAME),
        Err(boxed::Error::Events(_))
    ));
    for malformed in [
        "not-json",
        "{}",
        r#"{"type":"mcp_config_resolved"}"#,
        r#"{"type":"mcp_config_resolved","servers":"bad"}"#,
        r#"{"type":"mcp_config_resolved","servers":[1]}"#,
        r#"{"type":"mcp_config_resolved","servers":[{}]}"#,
        r#"{"type":"mcp_server_connected"}"#,
        r#"{"type":"mcp_server_connected","server_name":"brokkr"}"#,
        r#"{"type":"mcp_init_completed"}"#,
        r#"{"type":"mcp_init_completed","failed":0}"#,
        r#"{"type":"mcp_init_completed","failed":0,"total_servers":1}"#,
        r#"{"type":"mcp_init_completed","failed":0,"total_servers":1,"succeeded":1}"#,
    ] {
        assert!(
            matches!(
                boxed::check_events(&mut Cursor::new(malformed), SERVER_NAME, TOOL_NAME),
                Err(boxed::Error::Events(_))
            ),
            "{malformed}"
        );
    }
}

#[test]
fn grok_boxed_tool_definitions_and_session_files_cover_every_refusal() {
    boxed::check_tool_definitions(&mut Cursor::new(
        r#"[{"type":"function","function":{"name":"use_tool"}},{"type":"function","function":{"name":"search_tool"}}]"#,
    ))
    .unwrap();

    for wrong in [
        "[]",
        r#"[{"type":"function","function":{"name":"search_tool"}}]"#,
        r#"[{"type":"function","function":{"name":"search_tool"}},{"type":"function","function":{"name":"search_tool"}}]"#,
        r#"[{"type":"function","function":{"name":"search_tool"}},{"type":"function","function":{"name":"use_tool"}},{"type":"function","function":{"name":"read_file"}}]"#,
    ] {
        assert!(
            matches!(
                boxed::check_tool_definitions(&mut Cursor::new(wrong)),
                Err(boxed::Error::OfferedTools { .. })
            ),
            "{wrong}"
        );
    }

    assert!(matches!(
        boxed::check_tool_definitions(&mut Cursor::new(&b"\xff"[..])),
        Err(boxed::Error::ToolDefinitions(_))
    ));
    for bad_defs in [
        "not-json",
        "[1]",
        "[{}]",
        r#"[{"type":"other","function":{"name":"search_tool"}}]"#,
        r#"[{"type":"function"}]"#,
        r#"[{"type":"function","function":{}}]"#,
    ] {
        assert!(
            matches!(
                boxed::check_tool_definitions(&mut Cursor::new(bad_defs)),
                Err(boxed::Error::ToolDefinitions(_))
            ),
            "{bad_defs}"
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("session");
    fs::create_dir(&session_dir).unwrap();
    assert!(matches!(
        boxed::verify_session(&session_dir, SERVER_NAME, TOOL_NAME),
        Err(boxed::Error::Events(_))
    ));
    let outside = dir.path().join("outside-events");
    fs::write(&outside, VALID_EVENTS).unwrap();
    symlink(&outside, session_dir.join(boxed::EVENTS_FILE)).unwrap();
    assert!(matches!(
        boxed::verify_session(&session_dir, SERVER_NAME, TOOL_NAME),
        Err(boxed::Error::Events(_))
    ));
    fs::remove_file(session_dir.join(boxed::EVENTS_FILE)).unwrap();
    fs::write(session_dir.join(boxed::EVENTS_FILE), VALID_EVENTS).unwrap();
    assert!(matches!(
        boxed::verify_session(&session_dir, SERVER_NAME, TOOL_NAME),
        Err(boxed::Error::ToolDefinitions(_))
    ));
}

#[test]
fn grok_boxed_history_refuses_native_tool_and_mismatched_use_tool_args() {
    const OK_RESULT: &str = r#"{"success":{"type":"MCP","tool_name":"workspace","server_name":"brokkr","output":{"OkayOutput":"ok"}}}"#;
    let finished = finish_workspace_turn(r#"{"command":"ls"}"#, OK_RESULT).unwrap();

    let native_hist = format!(
        "{{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\",\"tool_calls\":[{{\"id\":\"call-u\",\"name\":\"read_file\",\"arguments\":\"{{\\\"target_file\\\":\\\"a\\\"}}\"}}]}}\n"
    );
    assert!(matches!(
        session::check_history_for(
            &mut Cursor::new(native_hist),
            SERVED,
            &finished.calls,
            boxed_surface(),
        ),
        Err(session::Error::History(_))
    ));

    let mismatched_hist = format!(
        "{{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\",\"tool_calls\":[{{\"id\":\"call-u\",\"name\":\"use_tool\",\"arguments\":\"{{\\\"tool_name\\\":\\\"brokkr__workspace\\\",\\\"tool_input\\\":{{\\\"command\\\":\\\"pwd\\\"}}}}\"}}]}}\n"
    );
    assert!(matches!(
        session::check_history_for(
            &mut Cursor::new(mismatched_hist),
            SERVED,
            &finished.calls,
            boxed_surface(),
        ),
        Err(session::Error::ToolCallMismatch { id, tool }) if id == "call-u" && tool == "use_tool"
    ));

    let mut finished =
        finish_workspace_turn(r#"{"timeoutMs":1000,"command":"ls"}"#, OK_RESULT).unwrap();
    let use_call = BTreeMap::from([(
        "call-u".to_owned(),
        finished.calls.remove("call-u").unwrap(),
    )]);
    let matching_hist = format!(
        "{{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\",\"tool_calls\":[{{\"id\":\"call-u\",\"name\":\"use_tool\",\"arguments\":\"{{\\\"tool_name\\\":\\\"brokkr__workspace\\\",\\\"tool_input\\\":{{\\\"command\\\":\\\"ls\\\",\\\"timeoutMs\\\":1000}}}}\"}}]}}\n"
    );
    session::check_history_for(
        &mut Cursor::new(matching_hist),
        SERVED,
        &use_call,
        boxed_surface(),
    )
    .unwrap();
}

#[test]
fn grok_session_dir_refuses_symlink_redirect_and_symlink_loop() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join(".grok/sessions/ws");
    fs::create_dir_all(&ws).unwrap();
    assert!(matches!(
        session::verify(dir.path(), ID, SERVED, &BTreeMap::new()),
        Err(session::Error::HistoryMissing)
    ));
    let real_session = dir.path().join("elsewhere");
    fs::create_dir(&real_session).unwrap();
    let other_ws = dir.path().join(".grok/sessions/other-ws");
    fs::create_dir_all(&other_ws).unwrap();
    let link = ws.join(ID);
    for target in [&real_session, &link] {
        symlink(target, &link).unwrap();
        assert!(matches!(
            session::verify(dir.path(), ID, SERVED, &BTreeMap::new()),
            Err(session::Error::History(error)) if error.kind() != std::io::ErrorKind::NotFound
        ));
        fs::remove_file(&link).unwrap();
    }
}

/// Level 3 boxed `stream-json` recordings whose flags match `launch::boxed_command`
/// (with lab `--cwd` / `--reasoning-effort` omissions and lab server name in `--allow`).
pub(super) const BOXED_STREAM_RECORDINGS: &[(&str, &str)] = &[
    (
        "l3-hands-only",
        "level 3 boxed --agent/--tools/--allow turn calling search_tool and use_tool (OkayOutput)",
    ),
    (
        "l3-mcp-start-failure",
        "level 3 boxed --agent/--tools/--allow MCP start-failure turn calling search_tool",
    ),
    (
        "l3-native-via-use-tool",
        "level 3 boxed --agent/--tools/--allow turn calling search_tool and denied use_tool",
    ),
];

pub(super) fn boxed_probe_argv_spec() -> SeatArgvSpec {
    let without_rules = launch::boxed_command(
        "grok",
        "/work",
        Path::new("/prompt"),
        Path::new("/agent.md"),
        default_pin(),
        "high",
        None,
    );
    let with_rules = launch::boxed_command(
        "grok",
        "/work",
        Path::new("/prompt"),
        Path::new("/agent.md"),
        default_pin(),
        "high",
        Some("rules"),
    );
    let (mut required_value_flags, required_bool_flags, mut fixed_values) =
        extract_builder_flags(&without_rules);
    let (all_value_flags, all_bool_flags, _) = extract_builder_flags(&with_rules);
    assert_eq!(required_bool_flags, all_bool_flags);
    let mut optional_value_flags: BTreeSet<String> = all_value_flags
        .difference(&required_value_flags)
        .cloned()
        .collect();
    for lab_omitted in ["--cwd", "--reasoning-effort"] {
        assert!(required_value_flags.remove(lab_omitted));
        optional_value_flags.insert(lab_omitted.into());
    }
    for dynamic in ["--agent", "--allow", "--reasoning-effort"] {
        fixed_values.remove(dynamic);
    }
    SeatArgvSpec {
        required_value_flags,
        optional_value_flags,
        required_bool_flags,
        fixed_values,
    }
}

pub(super) fn matches_boxed_probe_argv(argv: &[String], spec: &SeatArgvSpec) -> Result<(), String> {
    matches_seat_argv(argv, spec)?;
    let flags = parse_seat_flags(&argv[1..], spec)?;
    let allow = flags
        .get("--allow")
        .and_then(Option::as_deref)
        .unwrap_or_default();
    if allow.starts_with("MCPTool(") && allow.ends_with("__*)") {
        Ok(())
    } else {
        Err(format!(
            "--allow value '{allow}' is not MCPTool(<server>__*)"
        ))
    }
}

fn defined_search_tool_arguments() -> [Value; 3] {
    let defs: Vec<Value> =
        serde_json::from_slice(&record("session-store-l3-hands-only/tool_definitions.json"))
            .unwrap();
    let search = defs
        .iter()
        .find(|def| def["function"]["name"] == boxed::SEARCH_TOOL)
        .unwrap();
    let params = &search["function"]["parameters"];
    assert_eq!(params["required"], json!(["query"]));
    assert_eq!(
        params["properties"]["limit"]["type"],
        json!(["integer", "null"])
    );
    [
        json!({"query": "a", "limit": 5}),
        json!({"query": "a", "limit": null}),
        json!({"query": "a"}),
    ]
}

fn defined_workspace_tool_input() -> Value {
    let def = brokkr_hands::hands::tool_definition();
    let props = def["inputSchema"]["properties"].as_object().unwrap();
    let mut map = serde_json::Map::new();
    for (name, spec) in props {
        let value = match spec["type"].as_str() {
            Some("string") => json!("ls"),
            Some("integer") => json!(5000),
            other => panic!("unexpected workspace parameter {name}: {other:?}"),
        };
        map.insert(name.clone(), value);
    }
    Value::Object(map)
}

fn boxed_always_approve_use_tool_rows() -> Vec<Value> {
    let text = String::from_utf8(record("l3-native-via-use-tool-always-approve.ndjson")).unwrap();
    let rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &Value| row["tool_call"]["function"]["name"] == boxed::USE_TOOL)
        .collect();
    assert_eq!(rows.len(), 2);
    rows
}

fn ruled_boxed_tool_rows(row: &Value) -> Vec<Value> {
    let mut ruled = Vec::new();
    let name = row["tool_call"]["function"]["name"].as_str();
    if name == Some(boxed::SEARCH_TOOL) {
        for arguments in defined_search_tool_arguments() {
            let mut copy = row.clone();
            copy["tool_call"]["function"]["arguments"] = json!(arguments.to_string());
            ruled.push(copy);
        }
    }
    if name == Some(boxed::USE_TOOL) {
        let mut copy = row.clone();
        let args = json!({
            "tool_name": "brokkr__workspace",
            "tool_input": defined_workspace_tool_input(),
        });
        copy["tool_call"]["function"]["arguments"] = json!(args.to_string());
        ruled.push(copy);
    }
    if row["type"] == "tool_call" && row["subtype"] == "completed" {
        ruled.extend(live_wire_tests::ruled_results(row));
    }
    ruled
}

fn normalize_use_tool_args(args_shape: Shape) -> Shape {
    let Shape::JsonStr(inner) = args_shape else {
        panic!("expected json_str args for use_tool");
    };
    let Shape::Object(mut fields) = *inner else {
        panic!("expected object args for use_tool");
    };
    let (req, Shape::Object(input_map)) = fields.remove("tool_input").unwrap() else {
        panic!("expected object tool_input for use_tool");
    };
    let mut value_shapes = BTreeSet::new();
    for (_, val_shape) in input_map.values() {
        value_shapes.insert(val_shape.clone());
    }
    let mapped = if value_shapes.len() == 1 {
        value_shapes.into_iter().next().unwrap()
    } else {
        Shape::OneOf(value_shapes)
    };
    fields.insert("tool_input".into(), (req, Shape::Map(Box::new(mapped))));
    Shape::JsonStr(Box::new(Shape::Object(fields)))
}

pub(super) fn assert_function_tool_spec(
    obs: &StreamObs,
    tool: &rows::AdmittedTool,
    map_args: fn(Shape) -> Shape,
    map_completed: fn(Shape) -> Shape,
) {
    let args_shape = map_args(obs.fn_args[tool.name].to_shape());
    let obs_started = with_json_args(
        obs.fn_wrap[&(tool.name.to_owned(), "started".into())].to_shape(),
        args_shape.clone(),
    );
    assert_eq!(
        tool_body_shape(tool, rows::ToolSubtype::Started),
        obs_started,
        "{}",
        tool.name
    );
    let res_refs: Vec<&Obs> = obs
        .fn_results
        .iter()
        .filter(|((n, _), _)| n == tool.name)
        .map(|(_, o)| o)
        .collect();
    let obs_completed = map_completed(with_json_args(
        with_result_variants(
            obs.fn_wrap[&(tool.name.to_owned(), "completed".into())].to_shape(),
            &res_refs,
        ),
        args_shape,
    ));
    assert_eq!(
        tool_body_shape(tool, rows::ToolSubtype::Completed),
        obs_completed,
        "{}",
        tool.name
    );
}

pub(super) fn check_boxed_recordings(dir: &Path, boxed_files: &[&str]) {
    let lab_surface = ToolSurface::Boxed {
        server: "engine_sentinel",
        tool: "sentinel_ping",
    };
    let mut obs = StreamObs::default();
    let mut visit_line = |label: &str, line: &str| {
        let obj = Object::read(line).unwrap();
        let kind_str: String = obj.field("type").unwrap();
        let kind = rows::Kind::from_wire(&kind_str).unwrap();
        kind.decode_for(line, &obj, lab_surface)
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        let val: Value = serde_json::from_str(line).unwrap();
        for ruled in ruled_boxed_tool_rows(&val) {
            feed_stream_row(&mut obs, kind_str.clone(), ruled);
        }
        feed_stream_row(&mut obs, kind_str, val);
    };
    for name in boxed_files {
        let text = fs::read_to_string(dir.join(format!("{name}.ndjson"))).unwrap();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            visit_line(name, line);
        }
    }
    for row in boxed_always_approve_use_tool_rows() {
        let line = serde_json::to_string(&row).unwrap();
        visit_line("l3-native-via-use-tool-always-approve", &line);
    }

    check_outer_stream_envelopes(&obs);
    assert_eq!(
        obs.tc_wrappers,
        BTreeSet::from([rows::FUNCTION_WRAPPER.into()])
    );
    let expected_names: BTreeSet<&str> = boxed::BOXED_TOOLS.iter().map(|t| t.name).collect();
    let obs_names: BTreeSet<&str> = obs.fn_args.keys().map(String::as_str).collect();
    assert_eq!(expected_names, obs_names);

    for tool in boxed::BOXED_TOOLS {
        assert_eq!(
            fields_to_shape(tool.hook_args),
            fields_to_shape(tool.stream_args)
        );
        let map_args = if tool.name == boxed::USE_TOOL {
            normalize_use_tool_args
        } else {
            std::convert::identity
        };
        assert_function_tool_spec(&obs, tool, map_args, std::convert::identity);
    }
}

#[test]
fn grok_boxed_staging_never_places_home_inside_workdir_or_mounted_box() {
    let fixture = LaunchFixture::new();
    let canonical_workdir = fixture.workdir.canonicalize().unwrap();
    let artifacts = fixture.root.path().join("artifacts");
    fs::create_dir(&artifacts).unwrap();
    let seat = LaunchFixture::pin_seat();

    // Container workspace_scratch places scratch_dir inside <workdir>/.brokkr/work/scratch.
    // Both absent and pre-existing in-workdir scratch_dir must fall back outside workdir.
    let in_workdir_scratch = fixture.workdir.join(".brokkr/work/scratch");
    let host_root = mcp::host_config_root(fixture.workdir.to_str().unwrap(), &json!({})).unwrap();
    for create_first in [false, true] {
        if create_first {
            fs::create_dir_all(&in_workdir_scratch).unwrap();
        }
        let input = sealed_boxed_input(&in_workdir_scratch, &artifacts);
        let ctx = launch_ctx(
            "fake-grok",
            &seat,
            fixture.workdir.to_str().unwrap(),
            &input,
        );
        let hands = Hands::Boxed {
            command: "/engine/brokkr".into(),
            args: vec!["hands".into(), "serve".into()],
        };
        let plan = Plan::stage_with_hands(
            &ctx,
            Some(fixture.operator.as_os_str()),
            Path::new("/engine/brokkr"),
            hands,
        )
        .unwrap();
        let agent_idx = plan.argv.iter().position(|arg| arg == "--agent").unwrap();
        let agent = PathBuf::from(&plan.argv[agent_idx + 1]);
        let prompt = PathBuf::from(&plan.argv[2]);
        let tmpdir = PathBuf::from(plan.env.get("TMPDIR").unwrap());
        for staged in [&plan.home, &agent, &prompt, &tmpdir] {
            assert!(
                !staged.starts_with(&canonical_workdir),
                "staged path {} must not lie inside workdir {}",
                staged.display(),
                canonical_workdir.display()
            );
            assert!(
                staged.starts_with(&host_root),
                "staged path {} must fall back under host root {}",
                staged.display(),
                host_root.display()
            );
        }
        if !create_first {
            assert!(
                !in_workdir_scratch.exists(),
                "must not create in-workdir scratch_dir"
            );
        }
    }

    // scratch_dir inside a mounted seat data path (ARTIFACT_ROOT) must be refused closed.
    let mounted_scratch = artifacts.join("scratch");
    let bad_input = sealed_boxed_input(&mounted_scratch, &artifacts);
    let bad_ctx = launch_ctx(
        "fake-grok",
        &seat,
        fixture.workdir.to_str().unwrap(),
        &bad_input,
    );
    let err = Plan::stage_with_hands(
        &bad_ctx,
        Some(fixture.operator.as_os_str()),
        Path::new("/engine/brokkr"),
        Hands::Boxed {
            command: "/engine/brokkr".into(),
            args: vec!["hands".into(), "serve".into()],
        },
    )
    .err()
    .expect("mounted scratch_dir must fail closed");
    assert!(matches!(
        err,
        LaunchError::StageRoot(mcp::StageRootError::InsideMount { .. })
    ));

    let mut _home = crate::env_guard::EnvGuard::lock();
    _home.set("HOME", fixture.operator.as_os_str());
    let driver_err = GrokDriver.plan_launch(&bad_ctx, false).err().unwrap();
    assert!(
        matches!(driver_err, DriverError::MaskedGrok(ref msg) if msg.contains("lies inside mounted box path")),
        "{driver_err:?}"
    );
}

#[test]
fn grok_boxed_canonical_session_file_handles_symlink_ancestors_and_refuses_symlink_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let real_parent = dir.path().join("real");
    let session_dir = real_parent.join("session");
    fs::create_dir_all(&session_dir).unwrap();
    fs::write(session_dir.join(boxed::EVENTS_FILE), VALID_EVENTS).unwrap();
    fs::write(
        session_dir.join(boxed::TOOL_DEFS_FILE),
        r#"[{"type":"function","function":{"name":"search_tool"}},{"type":"function","function":{"name":"use_tool"}}]"#,
    )
    .unwrap();

    // Symlinked ancestor (as /var -> /private/var on macOS) must verify cleanly.
    let link_parent = dir.path().join("link");
    symlink(&real_parent, &link_parent).unwrap();
    let aliased_session = link_parent.join("session");
    boxed::verify_session(&aliased_session, SERVER_NAME, TOOL_NAME).unwrap();

    // Missing session_dir refuses with NotFound.
    assert_eq!(
        boxed::canonical_session_file(&dir.path().join("missing"), boxed::EVENTS_FILE)
            .unwrap_err()
            .kind(),
        ErrorKind::NotFound
    );

    // Non-normal names (traversal, multi-component, absolute, empty) refuse with Other.
    let outside = dir.path().join("outside");
    fs::write(&outside, VALID_EVENTS).unwrap();
    for bad_name in [
        "../outside",
        "sub/events.jsonl",
        outside.to_str().unwrap(),
        "",
        ".",
        "..",
    ] {
        assert_eq!(
            boxed::canonical_session_file(&aliased_session, bad_name)
                .unwrap_err()
                .kind(),
            ErrorKind::Other,
            "{bad_name}"
        );
    }

    // Symlink leaf pointing either outside or to a sibling file refuses with Other (O_NOFOLLOW).
    let sibling = session_dir.join("sibling.jsonl");
    fs::write(&sibling, VALID_EVENTS).unwrap();
    for target in [&outside, &sibling] {
        let leaf = session_dir.join("redirected.jsonl");
        let _ = fs::remove_file(&leaf);
        symlink(target, &leaf).unwrap();
        assert_eq!(
            boxed::canonical_session_file(&aliased_session, "redirected.jsonl")
                .unwrap_err()
                .kind(),
            ErrorKind::Other,
            "{}",
            target.display()
        );
    }

    // Non-regular file (directory) refuses with Other.
    fs::create_dir(session_dir.join("as-dir")).unwrap();
    assert_eq!(
        boxed::canonical_session_file(&aliased_session, "as-dir")
            .unwrap_err()
            .kind(),
        ErrorKind::Other
    );
}
