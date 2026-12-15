//! Evidence bindings for pi version 3 session files.

use brokkr_view::transcript::{project, Block, Projection, Role, Snapshot, TranscriptKind};

#[path = "../src/transcript/opencode/tests/recordings.rs"]
mod recordings;

fn recording(name: &str) -> String {
    recordings::read("../../docs/evidence/adapters/pi-cli-1-9/sessions", name)
}

fn fold(text: &str) -> Projection {
    project(
        TranscriptKind::PiSession,
        &Snapshot {
            bytes: text.as_bytes(),
            overflow: false,
            eof: true,
        },
    )
}

#[test]
fn recorded_pi_session_projects_answers_model_effort_usage_and_tool_results() {
    let session = recording("resume-session.jsonl");
    let resume = fold(&session);
    assert_eq!(
        (
            resume.unavailable,
            resume.unrecognized_records,
            resume.skipped_lines
        ),
        (None, 0, 0)
    );
    assert_eq!(resume.turns.len(), 8);
    assert_eq!(resume.turns[0].role, Role::User);
    assert_eq!(resume.turns[1].role, Role::Assistant);
    assert_eq!(resume.turns[1].ts, "2026-12-10T12:56:53.118Z");
    assert_eq!(
        resume.turns[1].blocks,
        [
            Block::text("deepseek/deepseek-flash · thinking off · stop stop · tokens in 163, out 2, cache read 256, cache write 0, reasoning 0"),
            Block::text("NOTED"),
        ],
    );
    assert_eq!(fold(session.trim_end()).turns.len(), 8);

    let l3 = fold(&recording("l3-session.jsonl"));
    assert_eq!(
        (l3.unavailable, l3.unrecognized_records, l3.skipped_lines),
        (None, 0, 0)
    );
    assert_eq!(l3.turns.len(), 8);
    let tool = "mcp__engine_hands__workspace_exec (call_00_40gtU3asq1UVd5Ab50DE8916)";
    assert_eq!(
        l3.turns[1].blocks[1],
        Block::tool(format!("{tool} {{\"command\":\"echo hi\"}}"))
    );
    assert_eq!(
        l3.turns[2].blocks,
        [
            Block::tool_result(format!("{tool}: ok")),
            Block::text("hi\n\n[exit 0]")
        ]
    );
    assert_eq!(l3.turns[7].blocks[1], Block::text("EGRET"));
}

#[test]
fn a_killed_pi_session_shows_the_aborted_call_and_assistant_message() {
    let killed = fold(&recording("killed-turn-session.jsonl"));
    assert_eq!(
        (
            killed.unavailable,
            killed.unrecognized_records,
            killed.skipped_lines
        ),
        (None, 0, 0)
    );
    assert_eq!(killed.turns.len(), 6);
    assert_eq!(
        killed.turns[1].blocks[2],
        Block::tool(
            r#"bash (call_00_4ete2Zih5PFX6VZKCUfP1190) {"command":"sleep 60 && echo finished","timeout":90}"#
        )
    );
    assert_eq!(killed.turns[2].role, Role::Tool);
    assert_eq!(
        killed.turns[2].blocks,
        [
            Block::tool_result("bash (call_00_4ete2Zih5PFX6VZKCUfP1190): error"),
            Block::text("Command aborted")
        ]
    );
    assert_eq!(killed.turns[3].role, Role::Assistant);
    assert!(killed.turns[3].blocks[0].text.contains("stop aborted"));
    assert_eq!(
        killed.turns[3].blocks[1],
        Block::text("This operation was aborted")
    );
}
