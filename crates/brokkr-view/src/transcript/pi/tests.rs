use super::*;
use crate::transcript::{project, Role, Snapshot, TranscriptKind};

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
fn unknown_pi_entries_and_branches_are_visible_and_bad_rows_are_skipped() {
    let text = concat!(
        r#"{"type":"session","version":3}"#, "\n",
        r#"{"type":"message","id":"first","message":{"role":"user","content":[{"type":"text","text":"First"}]}}"#, "\n",
        "{\"type\":\"future\",\"id\":\"branch\",\"parentId\":\"earlier\"}\n",
        "{\"type\":\"message\",\"id\":\"extra\",\"parentId\":\"branch\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"future\"},{\"type\":\"thinking\",\"thinking\":\"reason\"}]}}\n",
        "{\"type\":\"message\",\"message\":{\"role\":\"other\"}}\n",
        "junk\n",
        "partial",
    );
    let projection = fold(text, true);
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
        projection.turns[1].blocks,
        [Block::omitted("session branch")]
    );
    assert_eq!(projection.turns[2].role, Role::InvalidRecorded);
    assert_eq!(
        projection.turns[2].blocks,
        [Block::omitted("unknown pi entry")]
    );
    assert_eq!(
        projection.turns[3].blocks,
        [
            Block::omitted("unknown pi content"),
            Block::reasoning("reason")
        ]
    );
    assert_eq!(projection.turns[4].role, Role::InvalidRecorded);
    assert_eq!(
        fold("{\"type\":\"session\",\"version\":2}\n", false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
}
