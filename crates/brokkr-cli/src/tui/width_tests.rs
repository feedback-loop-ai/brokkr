//! Display-width properties: `width_of` is the one measure across
//! `put`, `clamp`, the wrapper (`fitted`) and `readout`.

use brokkr_core::policy::{Machine, TABLE_SCHEMA_V2};
use brokkr_view::{GraphQuery, GraphResolution, GraphTable, GraphView, Range};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use serde_json::json;

use super::recipe::{fitted, fitted_by, RAIL_LEAST};
use super::*;
use crate::render::Style as RenderStyle;
use crate::verbs::graph::readout;

/// The classes of text that stress display-width accounting across grapheme
/// clusters and neighbouring clusters.
const CLASSES: &[(&str, &str)] = &[
    ("ascii", "intake"),
    ("combining_one", "e\u{0301}"),
    ("combining_many", "a\u{0301}\u{0308}\u{0327}"),
    (
        "combining_ten",
        "e\u{0301}e\u{0301}e\u{0301}e\u{0301}e\u{0301}e\u{0301}e\u{0301}e\u{0301}e\u{0301}e\u{0301}",
    ),
    ("wide_combining", "界\u{0301}界\u{0301}界\u{0301}界\u{0301}"),
    ("skin_tone", "👍🏽👍🏽👍🏽👍🏽"),
    ("zwj", "👨\u{200D}👩\u{200D}👧"),
    ("fe0f", "♥\u{FE0F}"),
    ("fe0e", "⌚\u{FE0E}"),
    ("regional_indicators", "🇺🇸"),
    ("lam_alef", "\u{0644}\u{0627}\u{0644}\u{0627}\u{0644}\u{0627}\u{0644}\u{0627}"),
    ("tifinagh_trio", "\u{2D31}\u{2D7F}\u{2D31}"),
    ("lisu_tone", "\u{A4F9}\u{A4FC}"),
    ("hangul_jamo", "\u{1100}\u{1161}\u{11A8}"),
    ("leading_combining", "\u{0301}a"),
    ("khmer_coeng", "\u{17E1}\u{17D2}\u{1780}\u{17B6}"),
    ("lam_alef_skin_tone", "\u{0644}\u{0627}\u{1F3FD}"),
    ("trailing_nbsp", "intake\u{00A0}"),
];

/// Every class alone and followed by `xy`: the one list every property reads.
fn texts() -> Vec<(String, String)> {
    let mut list = Vec::with_capacity(CLASSES.len() * 2);
    for &(tag, text) in CLASSES {
        list.push((tag.to_string(), text.to_string()));
        list.push((format!("{tag}_xy"), format!("{text}xy")));
    }
    list
}

/// The painted text of a cell slice.
fn slice_text(row: &[Option<(String, Style)>]) -> String {
    row.iter()
        .flatten()
        .map(|(glyph, _)| glyph.as_str())
        .collect()
}

/// Rejoin wrapped continuation lines (`…` / `…`) while preserving non-ASCII
/// whitespace such as U+00A0 inside state names.
fn rejoined(drawing: &str) -> String {
    let mut read = String::new();
    for line in drawing.lines() {
        let line = line.trim_start_matches(' ');
        match (read.strip_suffix('…'), line.strip_prefix('…')) {
            (Some(kept), Some(rest)) => read = format!("{kept}{rest}"),
            _ => {
                read.push(' ');
                read.push_str(line);
            }
        }
    }
    read
}

/// A minimal graph view whose non-terminal row states are `states` followed by
/// terminal `done`.
fn view_with_states(states: &[&str]) -> GraphView {
    let manifest = json!({});
    let mut phases: Vec<&str> = states.to_vec();
    phases.push("done");
    let rules: Vec<serde_json::Value> = phases
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            json!({
                "id": format!("R{i}"),
                "from": pair[0],
                "result": "complete",
                "next": pair[1],
                "reason": "next",
            })
        })
        .collect();
    let machine = Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": phases,
        "initial": states[0],
        "terminal": ["done"],
        "rules": rules,
    }))
    .unwrap();
    brokkr_view::graph(&GraphQuery {
        hearths: &[],
        recipe: "r",
        realm: "w",
        table: GraphResolution::Compiled(GraphTable {
            machine: &machine,
            manifest: &manifest,
        }),
        shelved: &[],
        does_not_compile: &[],
        range: Range::Day,
        now: "2026-01-02T00:00:00Z",
    })
    .unwrap()
}

#[test]
fn property_1_put_spends_width_of_cells_and_keeps_neighbours_aligned() {
    let label = "Z!";
    let label_w = width_of(label);
    for (tag, text) in texts() {
        let shown = safe(&text);
        let w = width_of(&text);
        for x in [0, 1, 4, 9] {
            let row_width = x + w + label_w + 6;
            let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); row_width]; 1];
            put(&mut cells, x, 0, &text, plain());
            assert_eq!(
                slice_text(&cells[0][..x]),
                " ".repeat(x),
                "{tag} at {x}: touched cells before x"
            );
            assert_eq!(
                slice_text(&cells[0][x..x + w]),
                shown,
                "{tag} at {x}: cells spent != width_of ({w})"
            );
            assert_eq!(
                slice_text(&cells[0][x + w..]),
                " ".repeat(row_width - (x + w)),
                "{tag} at {x}: overwrote past x + width_of ({w})"
            );

            put(&mut cells, x + w, 0, label, plain());
            assert_eq!(
                slice_text(&cells[0][x..x + w]),
                shown,
                "{tag} at {x}: label overwrote text"
            );
            assert_eq!(
                slice_text(&cells[0][x + w..x + w + label_w]),
                label,
                "{tag} at {x}: label misaligned"
            );
            for i in 0..=row_width {
                if i == row_width || cells[0][i].is_some() {
                    let prefix = slice_text(&cells[0][..i]);
                    assert_eq!(
                        width_of(&prefix),
                        i,
                        "{tag} at {x}: prefix ..{i} ({prefix:?}) measured {}",
                        width_of(&prefix)
                    );
                }
            }
            let rendered = [row_line(&cells[0])];
            let mut buf = Buffer::empty(Rect::new(0, 0, row_width as u16, 1));
            render_lines(&rendered, buf.area, &mut buf);
            let buf_row: String = (0..row_width as u16)
                .filter(|&col| cells[0][usize::from(col)].is_some())
                .map(|col| buf[(col, 0)].symbol())
                .collect();
            assert_eq!(
                buf_row,
                slice_text(&cells[0]),
                "{tag} at {x}: buffer lost or altered row text"
            );
            assert_eq!(
                buf[((x + w) as u16, 0)].symbol(),
                "Z",
                "{tag} at {x}: label shifted in buffer"
            );
            assert_eq!(
                buf[((x + w + 1) as u16, 0)].symbol(),
                "!",
                "{tag} at {x}: label tail shifted in buffer"
            );
            if x == 0 {
                let tight_w = (w + label_w) as u16;
                let mut tight = Buffer::empty(Rect::new(0, 0, tight_w, 1));
                render_lines(&rendered, tight.area, &mut tight);
                assert_eq!(
                    tight[(w as u16, 0)].symbol(),
                    "Z",
                    "{tag}: label clipped or shifted in tight {tight_w}-col buffer"
                );
                assert_eq!(
                    tight[((w + 1) as u16, 0)].symbol(),
                    "!",
                    "{tag}: label tail clipped in tight {tight_w}-col buffer"
                );
            }
        }
    }
    // A lone zero-width combining mark spends zero cells — including at column 0 —
    // and keeps the next label intact; an empty write leaves every cell untouched.
    for x in [0, 1, 4] {
        let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 12]; 1];
        put(&mut cells, x, 0, "", plain());
        put(&mut cells, x, 0, "\u{0301}", plain());
        put(&mut cells, x, 0, label, plain());
        let row = slice_text(&cells[0]);
        assert!(row.contains("\u{0301}"), "lone mark lost at {x}: {row:?}");
        assert!(row.contains(label), "label lost at {x}: {row:?}");
        assert_eq!(width_of(&row), 12, "row width at {x}: {row:?}");
    }
}

#[test]
fn property_2_clamp_keeps_fitting_text_whole_and_bounds_cuts_to_width_of() {
    for (tag, text) in texts() {
        let shown = safe(&text);
        let w = width_of(&text);
        for n in 0..=w + 1 {
            let out = clamp(&text, n);
            if w <= n {
                assert_eq!(out, shown, "{tag} at {n}: fitting text was cut");
            } else if n == 0 {
                assert_eq!(out, "", "{tag} at 0");
            } else {
                assert!(
                    out.ends_with('…'),
                    "{tag} at {n}: missing ellipsis: {out:?}"
                );
                assert!(
                    width_of(&out) <= n,
                    "{tag} at {n}: clamped width {} > {n} ({out:?})",
                    width_of(&out)
                );
                let kept = out.strip_suffix('…').unwrap();
                assert!(
                    shown.starts_with(kept),
                    "{tag} at {n}: {kept:?} is not a prefix of {shown:?}"
                );
            }
        }
    }
}

/// Whether any non-empty grapheme prefix of `rest` fits within `width`.
fn has_fitting_prefix(rest: &str, width: usize) -> bool {
    let mut end = 0usize;
    for grapheme in span(rest, plain()).styled_graphemes(plain()) {
        end += grapheme.symbol.len();
        if width_of(&rest[..end]) <= width {
            return true;
        }
    }
    false
}

/// Assert the three wrapper invariants for `shown` wrapped to `lines` at `width`.
fn check_wrapped_word(tag: &str, shown: &str, lines: &[String], width: usize) {
    for line in lines {
        assert!(
            width_of(line) <= width,
            "{tag} at width {width}: {line:?} measured {}",
            width_of(line)
        );
    }
    let last = lines.len() - 1;
    let mut cursor = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        let mut piece = line.trim_start_matches(' ');
        if width >= 3 {
            piece = piece.strip_prefix('…').filter(|_| idx > 0).unwrap_or(piece);
            piece = piece
                .strip_suffix('…')
                .filter(|_| idx < last)
                .unwrap_or(piece);
            assert!(
                shown[cursor..].starts_with(piece),
                "{tag} at width {width}: piece {piece:?} did not match {:?}",
                &shown[cursor..]
            );
            cursor += piece.len();
            continue;
        }
        if piece == "…" {
            let rest = &shown[cursor..];
            assert!(
                !has_fitting_prefix(rest, width),
                "{tag} at width {width}: turned fitting prefix of {rest:?} into ellipsis (lines: {lines:?})"
            );
            let first = span(rest, plain())
                .styled_graphemes(plain())
                .next()
                .unwrap()
                .symbol
                .len();
            cursor += first;
            continue;
        }
        assert!(
            !piece.contains('…'),
            "{tag} at width {width}: unexpected ellipsis in {piece:?}"
        );
        assert!(
            shown[cursor..].starts_with(piece),
            "{tag} at width {width}: piece {piece:?} did not match {:?}",
            &shown[cursor..]
        );
        cursor += piece.len();
    }
    assert_eq!(
        cursor,
        shown.len(),
        "{tag} at width {width}: did not consume whole word (lines: {lines:?})"
    );
}

#[test]
fn property_3_wrapper_holds_width_minimal_ellipsis_and_roundtrip() {
    for (tag, text) in texts() {
        let shown = safe(&text);
        let w = width_of(&text);
        let input = format!("  {text}");
        for width in 1..=w + 1 {
            let lines = fitted(&input, width);
            check_wrapped_word(&tag, &shown, &lines, width);
        }
    }
}

#[test]
fn property_4_readout_holds_width_and_prints_fitting_names_whole() {
    let narrow = RAIL_LEAST - 2;
    for (tag, text) in texts() {
        let shown = safe(&text);
        let w = width_of(&text);
        let view = view_with_states(&[&text, "ship"]);
        for (drawing_width, table_width) in [(16usize, 80usize), (100, 100), (narrow, 80)] {
            let out = readout(&view, drawing_width, &RenderStyle::plain(table_width));
            let split = out.find("\nw / r ").expect("drawing above header");
            let (drawing, tables) = (&out[..split], &out[split + 1..]);
            for line in drawing.lines() {
                assert!(
                    width_of(line) <= drawing_width,
                    "{tag} at drawing {drawing_width}: {line:?} measured {}\n{drawing}",
                    width_of(line)
                );
            }
            for line in tables.lines() {
                assert!(
                    width_of(line) <= table_width,
                    "{tag} at table {table_width}: {line:?} measured {}\n{tables}",
                    width_of(line)
                );
            }
            let budget = drawing_width.saturating_sub(2 * (1 + BOX_PAD));
            if drawing_width < RAIL_LEAST {
                if 2 + w <= drawing_width {
                    assert!(
                        drawing.contains(&shown),
                        "{tag} at {drawing_width}: fitting name {shown:?} clipped:\n{drawing}"
                    );
                } else {
                    assert!(
                        rejoined(drawing).contains(&shown),
                        "{tag} at {drawing_width}: wrapped name {shown:?} lost:\n{drawing}"
                    );
                }
            } else if w <= budget {
                assert!(
                    drawing.contains(&shown),
                    "{tag} at {drawing_width}: fitting name {shown:?} clipped:\n{drawing}"
                );
            } else {
                let expected = clamp(&text, budget);
                assert!(
                    drawing.contains(&expected),
                    "{tag} at {drawing_width}: expected clamped {expected:?}:\n{drawing}"
                );
            }
            assert!(
                tables.contains(&shown),
                "{tag} at table {table_width}: name {shown:?} missing from tables:\n{tables}"
            );
        }
    }
}

#[test]
fn wrapping_a_10000_letter_id_at_width_one_is_linear_in_measure_calls() {
    let n = 10_000usize;
    let id = "a".repeat(n);
    let mut calls = 0usize;
    let mut scalars = 0usize;
    let lines = fitted_by(&id, 1, &mut |text| {
        calls += 1;
        scalars += text.chars().count();
        width_of(text)
    });
    assert_eq!(lines.len(), n);
    assert!(lines.iter().all(|line| line == "a"));
    // Whole-word check (1) + two calls per grapheme in walk_by (2*n).
    assert!(calls <= 3 * n, "expected linear measure calls, got {calls}");
    assert!(
        scalars <= 5 * n,
        "expected linear scalars measured, got {scalars}"
    );
}

#[test]
fn a_line_breaks_before_a_word_and_a_word_wider_than_a_line_continues() {
    assert_eq!(
        fitted("  alpha beta  gamma", 12),
        ["  alpha beta", "     gamma"]
    );
    assert_eq!(
        fitted("  abcdefghijklmnop", 10),
        ["  abcdefg…", "     …hij…", "     …klm…", "     …nop"]
    );
    assert_eq!(fitted("", 10), [""]);
    // The indents yield to the width: a piece keeps its three columns,
    // and under three a word goes on unmarked.
    assert_eq!(fitted("  abcd ef", 4), [" ab…", " …cd", " ef"]);
    assert_eq!(fitted("  abcd", 3), ["ab…", "…cd"]);
    assert_eq!(fitted("  ab c", 1), ["a", "b", "c"]);
    // A double-width glyph is held to its room: the blanks yield, then
    // the mark it carries on from, and at one column it is `…`.
    let wide = [
        vec!["…", "…", "…"],
        vec!["界", "界", "界"],
        vec!["界…", "界…", "…界"],
        vec![" 界…", "…界…", " …界"],
        vec!["  界…", " …界…", "  …界"],
        vec!["  界…", "  …界…", "   …界"],
    ];
    for (width, lines) in (1..).zip(wide) {
        assert_eq!(fitted("  界界界", width), lines, "{width}");
    }
    // A three-column glyph as wide as the line stands alone on it, the
    // mark it would carry on with yielding; a column more, it returns.
    assert_eq!(fitted("  ៘៘៘", 3), ["៘", "៘", "៘"]);
    assert_eq!(fitted("  ៘៘៘", 4), ["៘…", "៘…", "…៘"]);
    // Format chars rewrite first; grapheme clusters stay whole at width 1.
    assert_eq!(
        fitted("  \u{202e}", 5),
        ["  <U…", "  …+…", "  …2…", "  …0…", "  …2…", "  …E>"]
    );
    assert_eq!(fitted("  \u{231a}\u{fe0e}a", 1), ["\u{231a}\u{fe0e}", "a"]);
    assert_eq!(fitted("  \u{2764}\u{fe0f}a", 1), ["…", "a"]);
    assert_eq!(fitted("  👍🏽a", 1), ["…", "a"]);
}

#[test]
fn separate_zero_width_writes_update_spacers_keep_style_and_survive_column_zero() {
    let bold = header_style();

    // Narrowing: U+FE0E after a 2-column watch clears its spacer so Z! stays at column 2.
    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 0, 0, "⌚", bold);
    put(&mut cells, 2, 0, "\u{FE0E}", plain());
    put(&mut cells, 2, 0, "Z!", plain());
    assert_eq!(cells[0][0], Some(("⌚\u{FE0E}".to_string(), bold)));
    assert_eq!(cells[0][1], Some((" ".to_string(), plain())));
    assert_eq!(slice_text(&cells[0]), "⌚\u{FE0E} Z!  ");
    assert_eq!(width_of(&slice_text(&cells[0])), 6);

    // Widening: U+FE0F after a 1-column heart occupies column 1 as a spacer, keeping width 6.
    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 0, 0, "♥", bold);
    put(&mut cells, 1, 0, "\u{FE0F}", plain());
    assert_eq!(cells[0][0], Some(("♥\u{FE0F}".to_string(), bold)));
    assert_eq!(cells[0][1], None);
    assert_eq!(width_of(&slice_text(&cells[0])), 6);

    // Widening over a following wide glyph clears that glyph's orphaned spacer.
    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 0, 0, "♥", bold);
    put(&mut cells, 1, 0, "界", plain());
    put(&mut cells, 1, 0, "\u{FE0F}", plain());
    assert_eq!(cells[0][0], Some(("♥\u{FE0F}".to_string(), bold)));
    assert_eq!(cells[0][1], None);
    assert_eq!(cells[0][2], Some((" ".to_string(), plain())));
    assert_eq!(width_of(&slice_text(&cells[0])), 6);

    // Widening at the final column refuses to overflow the row.
    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 5, 0, "♥", bold);
    put(&mut cells, 6, 0, "\u{FE0F}", plain());
    assert_eq!(cells[0][5], Some(("♥".to_string(), bold)));
    assert_eq!(width_of(&slice_text(&cells[0])), 6);

    // Same-width combining mark preserves the preceding cell's style.
    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 0, 0, "a", bold);
    put(&mut cells, 1, 0, "\u{0301}", plain());
    assert_eq!(cells[0][0], Some(("a\u{0301}".to_string(), bold)));

    // Column-zero zero-width writes stack before a blank and prepend to a non-blank cell.
    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 0, 0, "\u{0301}", plain());
    put(&mut cells, 0, 0, "\u{0308}", plain());
    put(&mut cells, 0, 0, "Z!", bold);
    assert_eq!(cells[0][0], Some(("\u{0301}\u{0308}Z".to_string(), bold)));
    assert_eq!(cells[0][1], Some(("!".to_string(), bold)));

    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 0, 0, "a", bold);
    put(&mut cells, 0, 0, "\u{0301}", plain());
    assert_eq!(cells[0][0], Some(("\u{0301}a".to_string(), bold)));

    // Overwriting a wide glyph's spacer or head restores clean blanks; off-edge writes clip safely.
    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 0, 0, "界", plain());
    put(&mut cells, 1, 0, "Z", plain());
    assert_eq!(cells[0][0], Some((" ".to_string(), plain())));
    assert_eq!(cells[0][1], Some(("Z".to_string(), plain())));
    assert_eq!(width_of(&slice_text(&cells[0])), 6);

    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 1, 0, "界", plain());
    put(&mut cells, 1, 0, "Z", plain());
    assert_eq!(cells[0][2], Some((" ".to_string(), plain())));
    assert_eq!(width_of(&slice_text(&cells[0])), 6);

    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 5, 0, "界", plain());
    assert_eq!(width_of(&slice_text(&cells[0])), 6);

    let mut one: Cells = vec![vec![Some((" ".to_string(), plain())); 1]; 1];
    put(&mut one, 0, 0, "界", plain());
    assert_eq!(one[0][0], Some((" ".to_string(), plain())));

    // Empty row and off-grid row are safe no-ops.
    let mut empty: Cells = vec![vec![]];
    put(&mut empty, 0, 0, "\u{0301}", plain());
    put(&mut empty, 1, 0, "\u{0301}", plain());
    put(&mut empty, 0, 0, "a", plain());
    put(&mut empty, 0, 5, "a", plain());
}

#[test]
fn wrapping_discounted_clusters_recomputes_width_at_line_start() {
    assert_eq!(
        fitted("\u{17E1}\u{17D2}\u{1780}\u{17B6}", 1),
        ["\u{17E1}\u{17D2}", "…"]
    );
    for (tag, word) in [
        (
            "khmer_at_10",
            "aaaaaaaaa\u{17E1}\u{17D2}\u{1780}\u{17B6}xxx",
        ),
        (
            "lam_alef_skin_at_10",
            "aaaaaaaaa\u{0644}\u{0627}\u{1F3FD}xxx",
        ),
    ] {
        let lines = fitted(word, 10);
        check_wrapped_word(tag, &safe(word), &lines, 10);
    }
}

#[test]
fn draw_graph_and_dashboard_preserve_lam_alef_width_in_tui_buffer() {
    let name = "\u{0644}\u{0627}\u{0644}\u{0627}\u{0644}\u{0627}\u{0644}\u{0627}Z!";
    assert_eq!(width_of(name), 6);

    // Direct buffer clip check (covers truncating a multi-column unit at area.right()).
    let mut clipped = Buffer::empty(Rect::new(0, 0, 3, 1));
    render_lines(&[line("界的", plain())], clipped.area, &mut clipped);
    assert_eq!(clipped[(0, 0)].symbol(), "界");
    assert_eq!(clipped[(2, 0)].symbol(), " ");

    // Direct 6-column interior buffer: four Lam-Alef pairs + Z! fit unclipped.
    let mut cells: Cells = vec![vec![Some((" ".to_string(), plain())); 6]; 1];
    put(&mut cells, 0, 0, name, plain());
    let mut six = Buffer::empty(Rect::new(0, 0, 6, 1));
    render_lines(&[row_line(&cells[0])], six.area, &mut six);
    assert_eq!(super::tests::lines_of(&six)[0], name);

    // Run-level graph pane in a 14-column box (12-column interior, budget 6):
    // Paragraph would resegment Lam+Alef to 8+2 columns from x=3 and clip '!'.
    let mut views = super::tests::views();
    let view = views.run.as_mut().unwrap();
    view.entry = None;
    view.boundary.text.clear();
    view.notices.clear();
    view.phases.truncate(1);
    view.phases[0].name = name.to_string();
    view.phases[0].strategy = None;
    view.phases[0].visits = 1;
    view.phases[0].plain = true;
    view.phases[0].columns.clear();
    let tui = super::tests::at_run();
    let mut terminal = Terminal::new(TestBackend::new(14, 7)).unwrap();
    terminal
        .draw(|frame| {
            draw_graph(
                frame,
                frame.area(),
                &tui,
                &views,
                views.run.as_ref().unwrap(),
                None,
            );
        })
        .unwrap();
    let screen = super::tests::lines_of(terminal.backend().buffer()).join("\n");
    assert!(
        screen.contains(name),
        "draw_graph clipped {name:?} in 12-column interior:\n{screen}"
    );

    // Fleet dashboard column with the same 12-column interior holds the graph row unclipped too.
    let run_id = views
        .run
        .as_ref()
        .unwrap()
        .summary
        .as_ref()
        .unwrap()
        .run_id
        .clone();
    let row = views
        .runs
        .runs
        .iter()
        .find(|r| r.run_id == run_id)
        .unwrap()
        .clone();
    let mut dash_tui = Tui::new(None);
    dash_tui.height = 40;
    let mut dash_term = Terminal::new(TestBackend::new(14, 40)).unwrap();
    dash_term
        .draw(|frame| {
            draw_dashboard(frame, frame.area(), &dash_tui, &views, &row);
        })
        .unwrap();
    let dash = super::tests::lines_of(dash_term.backend().buffer()).join("\n");
    assert!(
        dash.contains(name),
        "draw_dashboard clipped {name:?} in 12-column interior:\n{dash}"
    );
}

#[test]
fn rail_keeps_trailing_non_ascii_whitespace_on_fitting_state_name() {
    let name = "intake\u{00A0}";
    let view = view_with_states(&[name]);
    let out = readout(&view, 16, &RenderStyle::plain(80));
    let split = out.find("\nw / r ").expect("drawing above header");
    let drawing = &out[..split];
    assert!(
        drawing.contains(name),
        "rail trimmed trailing U+00A0 from fitting state name {name:?}:\n{drawing}"
    );
    for line in drawing.lines() {
        assert!(width_of(line) <= 16, "{line:?} wider than 16");
    }
}
