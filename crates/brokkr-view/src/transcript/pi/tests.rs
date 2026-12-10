use super::*;
use crate::transcript::{project, Snapshot, TranscriptKind};

const RESUME_SESSION: &str =
    "../../docs/evidence/adapters/pi-cli-1-9/sessions/resume-session.jsonl";

fn recorded_session(path: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

fn fold(text: &str, overflow: bool) -> Projection {
    project(
        TranscriptKind::PiSession,
        &Snapshot {
            bytes: text.as_bytes(),
            overflow,
            eof: !overflow,
        },
    )
}

#[test]
fn recorded_pi_session_projects_answers_model_effort_usage_and_tool_results() {
    let resume = fold(&recorded_session(RESUME_SESSION), false);
    assert_eq!(
        (
            resume.unavailable,
            resume.unrecognized_records,
            resume.skipped_lines
        ),
        (None, 0, 0)
    );
    assert_eq!(resume.turns.len(), 8);
    assert_eq!(resume.turns[0].role, "user");
    assert_eq!(resume.turns[1].role, "assistant");
    assert_eq!(resume.turns[1].ts, "2026-12-10T12:56:53.118Z");
    assert_eq!(
        resume.turns[1].blocks,
        [
            Block::text("deepseek/deepseek-flash · thinking off · stop stop · tokens in 163, out 2, cache read 256, cache write 0, reasoning 0"),
            Block::text("NOTED"),
        ],
    );
    let l3 = fold(
        &recorded_session("../../docs/evidence/adapters/pi-cli-1-9/sessions/l3-session.jsonl"),
        false,
    );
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
    let killed = fold(
        &recorded_session(
            "../../docs/evidence/adapters/pi-cli-1-9/sessions/killed-turn-session.jsonl",
        ),
        false,
    );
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
    assert_eq!(killed.turns[2].role, "tool");
    assert_eq!(
        killed.turns[2].blocks,
        [
            Block::tool_result("bash (call_00_4ete2Zih5PFX6VZKCUfP1190): error"),
            Block::text("Command aborted")
        ]
    );
    assert_eq!(killed.turns[3].role, "assistant");
    assert!(killed.turns[3].blocks[0].text.contains("stop aborted"));
    assert_eq!(
        killed.turns[3].blocks[1],
        Block::text("This operation was aborted")
    );
}

#[test]
fn unknown_pi_entries_and_branches_are_visible_and_bad_rows_are_skipped() {
    let resume = recorded_session(RESUME_SESSION);
    let text = format!("{}\n{}", resume.trim_end(), concat!(
        "{\"type\":\"future\",\"id\":\"branch\",\"parentId\":\"bfac456a\"}\n",
        "{\"type\":\"message\",\"id\":\"extra\",\"parentId\":\"branch\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"future\"},{\"type\":\"thinking\",\"thinking\":\"reason\"}]}}\n",
        "{\"type\":\"message\",\"message\":{\"role\":\"other\"}}\n",
        "junk\n",
        "partial",
    ));
    assert_eq!(fold(resume.trim_end(), false).turns.len(), 8);
    let projection = fold(&text, true);
    assert_eq!(
        (
            projection.unavailable,
            projection.unrecognized_records,
            projection.skipped_lines
        ),
        (None, 2, 1)
    );
    assert!(projection.truncated);
    assert_eq!(
        projection.turns[8].blocks,
        [Block::omitted("session branch")]
    );
    assert_eq!(projection.turns[9].role, "unknown");
    assert_eq!(
        projection.turns[9].blocks,
        [Block::omitted("unknown pi entry")]
    );
    assert_eq!(
        projection.turns[10].blocks,
        [
            Block::omitted("unknown pi content"),
            Block::reasoning("reason")
        ]
    );
    assert_eq!(projection.turns[11].role, "unknown");
    assert_eq!(
        fold("{\"type\":\"session\",\"version\":2}\n", false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
}
