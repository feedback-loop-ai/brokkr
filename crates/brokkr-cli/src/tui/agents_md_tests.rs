//! Decision 0187: TUI participant view paints `brokkr-view`'s `agents_md` cell.

use brokkr_core::canonical::sha256_bytes;
use serde_json::json;

use super::participant::head_lines_text_for_test;
use crate::render::agents_md_tests::seat_journal;

#[test]
fn tui_participant_head_paints_agents_md_when_recorded() {
    let digest = sha256_bytes(b"repo rules");
    let events = seat_journal(&[(
        "e1",
        "work",
        "a1",
        "claude",
        Some(json!({"status": "present", "sha256": digest, "bytes": 10})),
    )]);
    let view = brokkr_view::run_view(&events, None);
    let lines = head_lines_text_for_test(&view.participants[0]);
    assert!(
        lines
            .iter()
            .any(|l| l == &format!("agents.md  AGENTS.md {} (10 B)", &digest[..12])),
        "TUI head lines missed agents.md: {lines:?}"
    );
}
