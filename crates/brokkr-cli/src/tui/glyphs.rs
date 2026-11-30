//! The graph's vocabulary: node classes and their glyphs, the pulse,
//! the one width measurement, label clamping, and the degradation modes.

use super::*;

// --------------------------------------------------------------- the graph
//
// The console's grammar (`ui.html::renderLoops`), drawn in characters:
// ONE horizontal rail; sequential steps joined by arrowed edges that
// read as *then*; a panel FORKING into vertically symmetric lanes that
// REJOIN the rail before the next step — the rejoin *is* the join
// dependency, and it is the one thing the 0013 tree could not say;
// phase names on one shared baseline with `×N` revisit markers; and the
// active node pulsing while the run is live.
//
// **A character grid, and deliberately not ratatui's plotting surface.**
// Colour on that surface is stored per cell, last writer wins, so a node
// circle drawn over a rail recolours the rail's cells — which makes a
// fixed per-node colour vocabulary structurally unsatisfiable wherever a
// node shares a cell with an edge, and at terminal densities that is
// most nodes. Its own text call is a third path into a buffer whose
// apparent safety is borrowed from ratatui's undocumented filtering
// rather than from `Safe`'s enumerated table. And at five inner rows
// there is no sub-cell resolution to win: a `●` at one-cell scale is a
// truer circle than any dot-matrix approximation of one. What is
// conceded is stroke fidelity; the grammar being matched is topological
// — rail, arrow, fork, rejoin, baseline — and every element of it
// survives at cell resolution. The ruling is held by a test over this
// file's own source, not by memory.
//
// **Two functions, one boundary.** [`plan`] is pure owned integer
// geometry over the models and the rect; [`paint`] walks that plan and
// emits spans through the one sanitized constructor. The plan fits by
// construction, so the painter has no clipping branch — a painter that
// clips is a painter whose failure mode is invisible.

/// The arrowed edge between two steps: `──→`, the console's *then*.
pub(super) const ARROW_WIDTH: usize = 3;

/// How the selection box breathes: this many columns from a wall to the
/// nearest glyph of the phase it holds, on EVERY side. Two, because one
/// is not breathing room and because a wall two columns out can never
/// land on the arrowhead that flies into the node — the head sits one
/// column off the rail content, inside the boundary where it belongs.
pub(super) const BOX_PAD: usize = 2;

/// A label clamps here before anything structural gives way.
pub(super) const LABEL_MAX: usize = 14;

/// A corrupt fold must not put twenty digits on the name baseline.
pub(super) const VISITS_MAX: u64 = 99;

/// The node vocabulary, its classification and its colour choice live
/// in `render::graph`, the one home the plain frame reads too (#1168).
pub(super) use crate::render::graph::{class_for_node, class_for_phase, Class, LIVE_RAMP};
use crate::render::graph::{Hue, Paint, Weight};

/// The console's rendering of the shared class table: the class's paint
/// in ratatui, and its marker ramp. The ramp is the pulse's four frames;
/// classes that do not pulse repeat one glyph, so the frame index is
/// inert for them and costs no branch. `Active`'s still glyph differs
/// from `Finished`'s in the GLYPH channel, so the distinction survives a
/// terminal with no colour and an operator with no animation.
pub(super) fn look(class: Class) -> (Style, [&'static str; 4]) {
    let (paint, ramp) = crate::render::graph::mark(class);
    (paint_style(paint), ramp)
}

/// The shared colour vocabulary in ratatui's terms.
fn paint_style(paint: Paint) -> Style {
    let style = match paint.hue {
        Some(Hue::Magenta) => Style::new().fg(Color::Magenta),
        Some(Hue::Green) => Style::new().fg(Color::Green),
        Some(Hue::Yellow) => Style::new().fg(Color::Yellow),
        Some(Hue::Red) => Style::new().fg(Color::Red),
        None => Style::new(),
    };
    match paint.weight {
        Weight::Normal => style,
        Weight::Dim => style.add_modifier(Modifier::DIM),
        Weight::Bold => style.add_modifier(Modifier::BOLD),
    }
}

/// The pulse: a pure, total function of a tick counter and two model
/// facts. It reads no store — there is nothing here to read *from* — and
/// it moves the GLYPH, never the colour and never a position, so a live
/// node can never look briefly parked and geometry never varies with
/// `tick`. `!live` or `!animate` is frame 0, the still frame, at every
/// tick, so an idle console costs exactly nothing extra.
pub(super) fn pulse(tick: usize, live: bool, animate: bool) -> usize {
    match live && animate {
        true => (tick / PULSE_TICKS) % PULSE_FRAMES,
        false => 0,
    }
}

/// ratatui's own measurement of the sanitized text — which is what the
/// buffer will actually draw. `Safe::width()` is a `char` count and
/// reports 6 for `設計フェーズ` where the terminal draws 12; the rail is
/// the first pane here that places its own x positions, so it is the
/// first that can be lied to. **Every width in the graph comes from
/// here**, so there is no second measurement to disagree with the first;
/// `brokkr stats graph`'s tables measure their cells here too (#1167).
pub(crate) fn width_of(text: &str) -> usize {
    span(text, plain()).width()
}

/// Walk sanitized `text` by grapheme cluster, reporting each cluster, the
/// signed display-column delta `measure(previous + cluster) - measure(previous)`
/// it adds to what came before, and its standalone width `measure(cluster)`,
/// until `visit` returns `false` or `text` ends.
///
/// A width can hang on its own sequence (`♥` then U+FE0F draws two cells), on
/// the grapheme before it (a Lisu tone letter after another draws none, an
/// Arabic Lam-Alef pair draws one, a Khmer consonant after coeng costs one
/// column less), or fall where a joiner joins a pair (Tifinagh `ⵏ⵿` draws
/// two cells, `ⵏ⵿ⴾ` one). The walk sums to `width_of(text)` wherever a width
/// hangs on no more than the grapheme before; where joins overlap across more
/// than two graphemes, the walk is off by that much.
fn walk_each(
    text: &str,
    measure: &mut impl FnMut(&str) -> usize,
    mut before: impl FnMut(&str, isize) -> bool,
    mut after: impl FnMut(&str, isize, usize),
) {
    let sanitized = span(text, plain());
    let (mut previous, mut alone, mut pair) = ("", 0isize, String::new());
    for grapheme in sanitized.styled_graphemes(plain()) {
        pair.clear();
        pair.push_str(previous);
        pair.push_str(grapheme.symbol);
        let delta = measure(&pair) as isize - alone;
        if !before(grapheme.symbol, delta) {
            break;
        }
        let own = measure(grapheme.symbol);
        after(grapheme.symbol, delta, own);
        (previous, alone) = (grapheme.symbol, own as isize);
    }
}

pub(crate) fn walk_by(
    text: &str,
    measure: &mut impl FnMut(&str) -> usize,
    visit: impl FnMut(&str, isize) -> bool,
) {
    walk_each(text, measure, visit, |_, _, _| {});
}

/// One cell unit of sanitized text from [`walk_by`]: byte range `start..end`,
/// display columns `cols` following its predecessor, and standalone display
/// columns `solo` when starting a fresh line.
#[derive(Clone, Copy)]
pub(super) struct Unit {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) cols: usize,
    pub(super) solo: usize,
}

fn units_of(
    text: &str,
    merge_discounted: bool,
    measure: &mut impl FnMut(&str) -> usize,
) -> (String, Vec<Unit>) {
    let text = safe(text);
    let mut units: Vec<Unit> = Vec::new();
    let mut pos = 0usize;
    walk_each(
        &text,
        measure,
        |_, _| true,
        |cluster, delta, own| {
            let next = pos + cluster.len();
            let starts_new = delta > 0 && (!merge_discounted || delta as usize >= own);
            if starts_new {
                let start = if units.is_empty() { 0 } else { pos };
                units.push(Unit {
                    start,
                    end: next,
                    cols: delta as usize,
                    solo: own,
                });
            } else if let Some(last) = units.last_mut() {
                last.end = next;
                last.cols = (last.cols as isize + delta).max(0) as usize;
                last.solo = (last.solo as isize + delta).max(0) as usize;
            }
            pos = next;
        },
    );
    (text, units)
}

/// Sanitized `text` grouped into self-contained paint [`Unit`]s by [`walk_by`]:
/// zero-, negative- and discounted-delta clusters join the unit before them so
/// each cell's standalone width matches `cols`.
pub(super) fn cells_of(text: &str, measure: &mut impl FnMut(&str) -> usize) -> (String, Vec<Unit>) {
    units_of(text, true, measure)
}

/// Sanitized `text` grouped into wrappable [`Unit`]s by [`walk_by`]: positive
/// discounted clusters stay splittable across line breaks and carry their
/// standalone `solo` width for the start of a new line.
pub(super) fn wrap_units(
    text: &str,
    measure: &mut impl FnMut(&str) -> usize,
) -> (String, Vec<Unit>) {
    units_of(text, false, measure)
}

/// Pack as many units from `units[at..]` as fit in `room` columns starting at
/// a line break (`units[at]` pays `solo`; following units pay `cols`).
pub(super) fn pack_units(units: &[Unit], at: usize, room: usize) -> (usize, usize, usize) {
    let (mut end, mut used, mut spent_cols) = (at, 0usize, 0usize);
    // Remaining width exceeds `room`, so the loop stops before `units.len()`
    // (omission held by `property_3_wrapper_holds_width_minimal_ellipsis_and_roundtrip`).
    loop {
        let step = if end == at {
            units[end].solo
        } else {
            units[end].cols
        };
        if used + step > room {
            return (end, used, spent_cols);
        }
        used += step;
        spent_cols += units[end].cols;
        end += 1;
    }
}

/// Clamp to a display width, marking the cut with `…`. Text is what
/// gives way when a segment is tight; the rail, the arrows, the fork
/// corners and the rejoin never are.
///
/// A display-width bound alone is structural: for the classes of text
/// `tui/width_tests.rs` binds, the painter spends `width_of` cells per text
/// (attaching zero-width and joining graphemes to their neighbour's cell),
/// so a scalar-count bound is unnecessary and would cut combining
/// sequences that fit. Text whose width depends on more than the grapheme
/// before it is the debt decision 0129 records (#1475).
pub(super) fn clamp(text: &str, max: usize) -> String {
    let text = safe(text);
    if width_of(&text) <= max {
        return text;
    }
    if max == 0 {
        return String::new();
    }
    let budget = (max - 1) as isize;
    let (mut spent, mut end) = (0isize, 0usize);
    walk_by(&text, &mut width_of, |grapheme, delta| {
        spent += delta;
        if spent > budget {
            return false;
        }
        end += grapheme.len();
        true
    });
    format!("{}…", &text[..end])
}

/// `×N` only when the phase was revisited — the console's rule, not
/// today's unconditional `×1` — and clamped, because `visits` is a `u64`
/// crossing `VIEW_VERSION` rather than a promise.
pub(super) fn visits_text(visits: u64) -> Option<String> {
    match visits {
        0 | 1 => None,
        2..=VISITS_MAX => Some(format!("×{visits}")),
        _ => Some(format!("×{VISITS_MAX}+")),
    }
}

/// The name baseline's text: the scope marker the crate's ONE phase
/// predicate decides — called, never reimplemented — then the name,
/// then the revisit marker.
pub(super) fn name_text(phase: &Phase, lens: Option<&brokkr_view::Lens>) -> String {
    let mut text = String::new();
    if lens.is_some() && brokkr_view::keeps_phase(lens, phase) {
        text.push('▸');
    }
    text.push_str(&phase.name);
    if let Some(strategy) = &phase.strategy {
        text.push_str(" · ");
        text.push_str(strategy);
    }
    if let Some(visits) = visits_text(phase.visits) {
        text.push(' ');
        text.push_str(&visits);
    }
    text
}

/// What a column drawn as one node is called: the step's own name when
/// the model gave it one, otherwise the node's, and nothing at all for a
/// column the derivation left empty.
pub(super) fn column_label(column: &Column) -> &str {
    match (&column.label, column.nodes.first()) {
        (Some(label), _) => label,
        (None, Some(node)) => &node.label,
        (None, None) => "",
    }
}

/// A label's footprint beside its node: one space and the text, or
/// nothing at all when there is no text.
pub(super) fn label_span(label: &str) -> usize {
    match label.is_empty() {
        true => 0,
        false => 1 + width_of(label),
    }
}

/// Which member speaks for a column drawn as a single node: the worst
/// state wins, so a compacted fork never reads healthier than its
/// members do, and a still-working member outranks a finished one.
pub(super) fn worst(nodes: &[Node]) -> usize {
    let rank = |node: &Node| match node.state_class.as_str() {
        "on-halt" => 0,
        "on-park" => 1,
        "in-active" => 3,
        "on-phosphor" => 4,
        _ => 2,
    };
    nodes
        .iter()
        .enumerate()
        .min_by_key(|(_, node)| rank(node))
        .map_or(0, |(index, _)| index)
}

/// Where member `k` of `n` sits, as a row offset from the rail:
/// symmetric about it, and for an even count the rail row itself is left
/// to the rail. The lane span a fork needs is therefore `n / 2`.
pub(super) fn lane_offset(k: usize, n: usize) -> isize {
    let half = (n / 2) as isize;
    let raw = k as isize - half;
    match n % 2 == 1 || raw < 0 {
        true => raw,
        false => raw + 1,
    }
}

/// Degradation's vertical axis. Lanes are vertical, and at `MIN_HEIGHT`
/// the graph pane's inner rect is about one row — no fork fits at any
/// terminal `refuse()` admits. Three named modes and one predicate;
/// every mode that cannot draw lanes still says `⑂n`, so the small forms
/// are compact rather than a lie about the shape of the run.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Mode {
    /// Rail, arrows, symmetric lanes, rejoin and the name baseline.
    Full,
    /// Rail, arrows and names; every fork collapses to one rail node
    /// bearing `⑂n` and the worst member's state.
    Rail,
    /// One row: one node per phase, its name and its `⑂n`, arrowed.
    Compressed,
}

pub(super) fn mode_for(rows: usize, lane_span: usize) -> Mode {
    if rows < 2 {
        return Mode::Compressed;
    }
    if rows < 4 || lane_span == 0 {
        return Mode::Rail;
    }
    Mode::Full
}
