use std::path::Path;

use super::*;
use crate::transcript::{project as project_snapshot, BlockKind, Snapshot, TranscriptKind};

#[expect(
    clippy::disallowed_methods,
    reason = "decision 0089 slice 4, #753: a test reads the repository recording it names"
)]
fn recording(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/evidence/adapters/opencode-cli-1-19")
            .join(name),
    )
    .expect("an OpenCode recording")
}

fn project_bytes(bytes: &[u8]) -> Projection {
    project_snapshot(
        TranscriptKind::OpencodeSession,
        &Snapshot {
            bytes,
            overflow: false,
            eof: true,
        },
    )
}

#[test]
fn recorded_opencode_export_projects_roles_reasoning_and_tools() {
    assert_eq!(TranscriptKind::OpencodeSession.as_str(), "opencode-session");
    let resumed = project_bytes(recording("session-export-resumed.ndjson").as_bytes());
    assert_eq!(resumed.unavailable, None);
    assert_eq!(resumed.turns.len(), 10);
    assert_eq!(resumed.turns[0].role, "user");
    let warm = &resumed.turns[3];
    assert_eq!(warm.role, "assistant");
    assert_eq!(
        warm.blocks[0],
        Block::text("Model: deepseek/deepseek-flash (default)\nTokens: 7416 total, 221 input, 5 output, 22 reasoning, 7168 cache read, 0 cache write\nCost: 0.000070854\nFinish: stop")
    );
    assert_eq!(warm.blocks[1].kind, BlockKind::Reasoning);
    assert_eq!(warm.blocks[2], Block::text("PELICAN"));
    let tools = project_bytes(recording("session-export-tools-turn.ndjson").as_bytes());
    let blocks = &tools.turns[1].blocks;
    assert!(blocks
        .iter()
        .any(|block| block.kind == BlockKind::Tool
            && block.text.starts_with("bash (completed)\nInput:")));
    assert!(blocks
        .iter()
        .any(|block| block.kind == BlockKind::ToolResult && block.text.contains("probe.txt")));
}

#[test]
fn opencode_export_projects_interrupted_tools_without_a_result() {
    let mut export: Value =
        serde_json::from_str(&recording("session-export-tools-turn.ndjson")).unwrap();
    let killed: Value = serde_json::from_str(recording("killed-turn.ndjson").trim()).unwrap();
    // The recording describes the unfinished database state, but contains no
    // export of that session. Build the described message around its recorded
    // step-start using the shape of the recorded tools export.
    let assistant = &mut export["messages"][1];
    let parts = assistant["parts"].as_array_mut().unwrap();
    parts.clear();
    parts.extend([
        killed["part"].clone(),
        serde_json::json!({"type":"tool","tool":"bash","state":{"status":"running","input":{"command":"sleep 45 && echo slept > slept.txt"},"output":"must not render"}}),
        serde_json::json!({"type":"tool","tool":"read","state":{"status":"error","input":{},"error":"denied"}}),
        serde_json::json!({"type":"tool","tool":"bash","state":{"status":"pending","input":{}}}),
        serde_json::json!({"type":"tool","tool":"bash","state":{"status":"future"}}),
        serde_json::json!({"type":"future-part"}),
    ]);
    assistant["info"].as_object_mut().unwrap().remove("finish");
    assistant["info"]["error"] = serde_json::json!({"name":"interrupted"});
    let projected = project_bytes(&serde_json::to_vec(&export).unwrap());
    assert_eq!(projected.unavailable, None);
    assert_eq!(projected.unrecognized_records, 1);
    let blocks = &projected.turns[1].blocks;
    assert!(blocks[0].text.ends_with("Finish: unfinished"));
    assert_eq!(
        blocks[1..],
        [
            Block::text("Error: {\"name\":\"interrupted\"}"),
            Block::tool("bash (running, unfinished)\nInput: {\"command\":\"sleep 45 && echo slept > slept.txt\"}"),
            Block::tool("read (error)\nInput: {}"),
            Block::tool_result("denied"),
            Block::tool("bash (pending, unfinished)\nInput: {}"),
            Block::omitted("unknown OpenCode tool status"),
            Block::omitted("unknown OpenCode part"),
        ]
    );
    assert_eq!(
        project_bytes(b"{").unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
}

#[test]
fn derived_opencode_export_keeps_other_messages_when_the_last_turn_is_unfinished() {
    let mut export: Value =
        serde_json::from_str(&recording("session-export-tools-turn.ndjson")).unwrap();
    let recorded = project_bytes(&serde_json::to_vec(&export).unwrap());
    // Derive an interrupted final message by deleting fields from a recorded
    // export and changing the tool's status to the one measured after a kill.
    let messages = export["messages"].as_array_mut().unwrap();
    let mut tool = messages[1]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["type"] == "tool")
        .unwrap()
        .clone();
    let assistant = messages.last_mut().unwrap();
    let info = assistant["info"].as_object_mut().unwrap();
    for field in ["finish", "tokens", "cost", "providerID", "modelID"] {
        assert!(info.remove(field).is_some(), "{field}");
    }
    tool["state"]["status"] = serde_json::json!("running");
    let state = tool["state"].as_object_mut().unwrap();
    assert!(state.remove("output").is_some());
    assert!(state.remove("input").is_some());
    assistant["parts"] = serde_json::json!([tool]);

    let interrupted = project_bytes(&serde_json::to_vec(&export).unwrap());
    assert_eq!(interrupted.unavailable, None);
    let last = recorded.turns.len() - 1;
    assert_eq!(interrupted.turns[..last], recorded.turns[..last]);
    assert_eq!(
        interrupted.turns[last].blocks,
        [
            Block::text("Finish: unfinished"),
            Block::tool("write (running, unfinished)")
        ]
    );
}

#[test]
fn opencode_preserves_readable_parts_with_incomplete_or_unrecognized_records() {
    let mut export: Value =
        serde_json::from_str(&recording("session-export-tools-turn.ndjson")).unwrap();
    let recorded = project_bytes(&serde_json::to_vec(&export).unwrap());
    let messages = export["messages"].as_array_mut().unwrap();
    messages[0]["info"].as_object_mut().unwrap().remove("model");
    messages.extend([
        Value::Null,
        serde_json::json!({"info":{"role":"future"},"parts":[
            null, {"type":"tool"}, {"type":"tool","tool":"read","state":{}}
        ]}),
    ]);
    let projection = project_bytes(&serde_json::to_vec(&export).unwrap());
    assert_eq!(projection.unavailable, None);
    assert_eq!(projection.unrecognized_records, 2);
    assert_eq!(projection.turns[0].role, "user");
    assert_eq!(projection.turns[0].blocks, recorded.turns[0].blocks[1..]);
    let last = projection.turns.last().unwrap();
    assert_eq!(last.role, "unknown");
    assert_eq!(
        last.blocks,
        [
            Block::omitted("unknown OpenCode message"),
            Block::omitted("unknown OpenCode part"),
            Block::tool("OpenCode tool (unfinished)"),
            Block::tool("read (tool status unavailable, unfinished)"),
        ]
    );
    assert_eq!(
        project_bytes(br#"{"messages":[]}"#).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
}

#[test]
fn derived_opencode_export_preserves_messages_with_partial_tokens() {
    let mut export: Value =
        serde_json::from_str(&recording("session-export-tools-turn.ndjson")).unwrap();
    let recorded = project_bytes(&serde_json::to_vec(&export).unwrap());
    // Derive two incomplete token summaries from the recorded assistants.
    let tokens = export["messages"][1]["info"]["tokens"]
        .as_object_mut()
        .unwrap();
    let input = tokens["input"].clone();
    tokens.retain(|name, _| name == "input" || name == "cache");
    let cache = tokens["cache"].as_object_mut().unwrap();
    let reads = cache["read"].clone();
    assert!(cache.remove("write").is_some());
    export["messages"][2]["info"]["tokens"]
        .as_object_mut()
        .unwrap()
        .clear();

    let projected = project_bytes(&serde_json::to_vec(&export).unwrap());
    assert_eq!(projected.unavailable, None);
    assert_eq!(projected.unrecognized_records, 0);
    assert_eq!(projected.turns.len(), recorded.turns.len());
    let partial = &projected.turns[1];
    let detail = &partial.blocks[0].text;
    assert!(
        detail.contains(&format!("\nTokens: {input} input, {reads} cache read\n")),
        "{detail}"
    );
    assert!(detail.ends_with("Finish: unfinished"), "{detail}");
    assert_eq!(partial.blocks[1..], recorded.turns[1].blocks[1..]);
    let empty = &projected.turns[2];
    let detail = &empty.blocks[0].text;
    assert!(!detail.contains("Tokens: "), "{detail}");
    assert!(detail.ends_with("Finish: unfinished"), "{detail}");
    assert_eq!(empty.blocks[1..], recorded.turns[2].blocks[1..]);
}

#[test]
fn a_kept_export_must_name_the_session_in_the_reference() {
    let source = recording("session-export-resumed.ndjson");
    let snapshot = Snapshot {
        bytes: source.as_bytes(),
        overflow: false,
        eof: true,
    };
    let reference = crate::transcript::ValidReference {
        kind: TranscriptKind::OpencodeSession,
        locator: "ses_anotherSession".into(),
        home: "/engine-kept".into(),
    };
    let projected = crate::transcript::project_reference(&reference, &snapshot);
    assert_eq!(projected.unavailable, Some(Unavailable::InvalidReference));
    assert_eq!(projected.turns, []);
}
