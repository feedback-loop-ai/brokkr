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
