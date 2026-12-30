//! Headless keys and frames through the console's own handlers and layout.

use super::*;
use ratatui::{backend::TestBackend, Terminal};

pub(super) fn test_terminal(width: u16, height: u16) -> Terminal<TestBackend> {
    Terminal::new(TestBackend::new(width, height)).unwrap()
}

/// The real paging keys, for the run readers' key/read/draw proofs (#753):
/// the console's own key handler, not a second movement path.
pub(crate) fn page_key(tui: &mut Tui, views: &Views, down: bool) {
    let key = match down {
        true => Key::PageDown,
        false => Key::PageUp,
    };
    let _ = apply(tui, views, key);
}

/// The real `g` and Down keys, for the endpoints and within-row proofs.
pub(crate) fn top_key(tui: &mut Tui, views: &Views) {
    let _ = apply(tui, views, Key::Char('g'));
}

pub(crate) fn bottom_key(tui: &mut Tui, views: &Views) {
    let _ = apply(tui, views, Key::Char('G'));
}

pub(crate) fn tab_key(tui: &mut Tui, views: &Views) {
    let _ = apply(tui, views, Key::Tab);
}

pub(crate) fn down_key(tui: &mut Tui, views: &Views) {
    let _ = apply(tui, views, Key::Down);
}

pub(crate) fn up_key(tui: &mut Tui, views: &Views) {
    let _ = apply(tui, views, Key::Up);
}

/// A real character key, for the hearth and other bound keys (#753).
pub(crate) fn char_key(tui: &mut Tui, views: &Views, character: char) {
    let _ = apply(tui, views, Key::Char(character));
}

/// The real `Esc`, for the ladder and the held movement it drops.
pub(crate) fn escape_key(tui: &mut Tui, views: &Views) {
    let _ = apply(tui, views, Key::Escape);
}

/// A frame drawn by the console's own draw path, as the key/read/draw
/// proofs compare it with the whole read's.
pub(crate) fn frame_for_test(tui: &Tui, views: &Views, width: u16, height: u16) -> String {
    self::tests::frame_of(tui, views, width, height)
}

/// The live column alone, drawn at the width the real layout gives it, so
/// a wrapped live line is measured where the console draws it (R1).
pub(crate) fn live_frame_for_test(
    tui: &Tui,
    views: &Views,
    run: &str,
    width: u16,
    height: u16,
) -> String {
    let Some((_, live)) = layout(tui.toggles, width)
        .into_iter()
        .find(|(column, _)| *column == FleetColumn::Live)
    else {
        return String::new();
    };
    let Some(row) = views.runs.runs.iter().find(|row| key_of(row) == run) else {
        return String::new();
    };
    let mut terminal = test_terminal(live, height);
    terminal
        .draw(|frame| {
            let area = frame.area();
            draw_live(frame, area, tui, views, row);
        })
        .unwrap();
    terminal.backend().to_string()
}

/// The console at a participant's level, by the real state machine's own
/// shape, for the continuation proof (R2).
pub(crate) fn participant_level(tui: &mut Tui, key: &str) {
    tui.level = Level::Participant;
    tui.seat = Some(key.to_string());
    tui.pane = 0;
}
