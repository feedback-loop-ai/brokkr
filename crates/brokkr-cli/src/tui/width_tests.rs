//! Display-width properties: `width_of` is the one measure across
//! `put`, `clamp`, the wrapper (`fitted`) and `readout`.

use brokkr_core::policy::{Machine, TABLE_SCHEMA_V2};
use brokkr_view::{GraphQuery, GraphResolution, GraphTable, GraphView, Range};
use serde_json::json;

use super::recipe::{fitted, fitted_by, RAIL_LEAST};
use super::*;
use crate::render::Style as RenderStyle;
use crate::verbs::graph::readout;
use crate::verbs::graph::tests::unbroken;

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

/// A minimal two-state view whose initial state is named `name`.
fn view_with_state(name: &str) -> GraphView {
    let manifest = json!({});
    let machine = Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": [name, "ship", "done"],
        "initial": name,
        "terminal": ["done"],
        "rules": [
            {"id": "NEXT", "from": name, "result": "complete", "next": "ship", "reason": "next"},
            {"id": "SHIP", "from": "ship", "result": "complete", "next": "done", "reason": "done"},
        ],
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
        }
    }
    // A lone zero-width combining mark spends zero cells and keeps the next label intact;
    // an empty write leaves every cell untouched.
    for x in [1, 4] {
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
        let view = view_with_state(&text);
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
                        unbroken(drawing).contains(&shown),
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
