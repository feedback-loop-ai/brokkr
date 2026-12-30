use super::*;
use crate::transcript::{project_reference, Snapshot, TranscriptKind, ValidReference};

const ID: &str = "01a26cb1-1a67-74b2-a511-eeb987b4fb15";
const LOG: &[u8] = include_bytes!(
    "../../../../../docs/evidence/adapters/muse-code-1-4/seat-hook-gate-updated.session.jsonl"
);

fn read(id: &str, bytes: &[u8], overflow: bool) -> Projection {
    project_reference(
        &ValidReference {
            kind: TranscriptKind::MuseSession,
            locator: format!("muse/sessions/2026/12/13/{id}/session.jsonl"),
            home: "/kept".into(),
        },
        &Snapshot {
            bytes,
            overflow,
            eof: !overflow,
        },
    )
}

#[test]
fn committed_messages_and_tool_exchanges_are_read_once() {
    let output = read(ID, LOG, false);
    assert_eq!((output.unavailable, output.skipped_lines), (None, 0));
    let turns = output.turns;
    assert_eq!(turns[0].role, Role::User);
    assert!(turns[0].blocks[0]
        .text
        .starts_with("Run these shell commands"));
    assert_eq!(
        turns[1].blocks[0].kind,
        crate::transcript::BlockKind::Reasoning
    );
    assert_eq!(turns[2].role, Role::Assistant);
    assert_eq!(
        turns[3].blocks,
        [Block::tool(
            r#"bash (call_01a26cb139a3746bb6a143b167ebcf85) {"command":"ls -1","description":"List files one per line"}"#
        )]
    );
    assert_eq!(turns[4].role, Role::Tool);
    assert!(turns[4].blocks[0].text.contains("seed.txt"));
    assert_eq!(
        turns.iter().filter(|turn| turn.role == Role::User).count(),
        1
    );
    assert_eq!(
        turns.iter().filter(|turn| turn.role == Role::Tool).count(),
        6
    );
}

#[test]
fn muse_reader_checks_identity_version_and_snapshot_boundary() {
    let input = format!("{{}}\n{{\"schema_version\":1,\"stream\":{{\"id\":\"{ID}\"}},\"payload_type\":\"runtime.session\",\"payload\":{{\"kind\":\"run\",\"event\":{{\"kind\":\"assistant_message_committed\",\"text\":\"done\"}}}}}}");
    let full = read(ID, input.as_bytes(), false);
    assert_eq!(full.skipped_lines, 1);
    assert_eq!(full.turns[0].blocks, [Block::text("done")]);
    let generic = crate::transcript::project(
        TranscriptKind::MuseSession,
        &Snapshot {
            bytes: input.as_bytes(),
            overflow: false,
            eof: true,
        },
    );
    assert_eq!(generic, full);
    assert_eq!(read(ID, input.as_bytes(), true).turns, []);
    assert_eq!(
        read(
            "0199bbbb-0000-7000-8000-000000000001",
            input.as_bytes(),
            false
        )
        .unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
    let wrong = input.replace("version\":1", "version\":2");
    assert_eq!(
        read(ID, wrong.as_bytes(), false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
}
