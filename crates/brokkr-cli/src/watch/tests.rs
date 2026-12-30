use super::*;
use crate::tests::running_store;

#[test]
fn redraw_skips_writing_when_head_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    running_store(&db, "r1");
    let source = run_view::Watching::Sqlite(db);
    let style = render::Style::plain(80);
    let mut out = Vec::new();
    let mut clock = || "2026-01-01T00:00:00Z".to_string();
    let mut frames = WatchFrames::new(false, &style, &mut out, &mut clock);

    let (head, reader) = source.poll("r1").unwrap();
    assert_eq!(frames.redraw("r1", head.clone(), reader).unwrap(), None);

    let (same_head, reader) = source.poll("r1").unwrap();
    assert_eq!(same_head, head);
    assert_eq!(frames.redraw("r1", same_head, reader).unwrap(), None);
    drop(frames);
    let rendered = String::from_utf8(out).unwrap();
    assert_eq!(rendered.matches("── 2026-01-01T00:00:00Z ──").count(), 1);
}
