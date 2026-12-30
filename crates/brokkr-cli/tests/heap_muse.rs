//! Measure the largest admitted Muse session under dhat.

#[path = "heap/support.rs"]
mod heap_support;

#[test]
fn muse_session_projects_committed_messages_within_budget() {
    heap_support::assert_within(brokkr_view::transcript::TranscriptKind::MuseSession);
}
