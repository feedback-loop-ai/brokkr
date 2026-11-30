# 0129 — `brokkr stats graph` draws the recipe in the run rail's grammar, at the terminal's width, above the aligned tables

Status: accepted — operator ruled in chat 2026-11-28, "reopen 1180, I accept the decision" (https://github.com/feedback-loop-ai/brokkr/pull/1180#issuecomment-7247358252)
Date: 2026-11-19

Built: built

## Context

Issue #1145: the operator expected the recipe graph command (then spelled
`brokkr graph`, now `brokkr stats graph`) to show the recipe's delivery
graph in the terminal rather than only text rows. The operator ruled on
2026-11-18 that the drawing is in the terminal and left the rest open to the
pull request. While the decision awaited acceptance, main landed #1167,
moving the verb to `brokkr stats graph` and painting its states and rules as
two aligned tables sized through `Width::Stdout`. Decision 0014 holds (the
verb is read-only), as does 0071 ruling 5 (one renderer, not a copy) and
ruling 7 (the figures come from `brokkr_view::GraphView` and are derived
nowhere else). `--json` and `GRAPH_VIEW_VERSION` do not move.

The run rail in `brokkr tui` already draws phases as nodes, arrows between
them and return arcs on one reserved row (`tui/layout.rs`, `tui/painter.rs`).
That geometry had limits: one row of arcs, arcs between states on one rail
only, and nothing below the row. The drawing extends that shared geometry
rather than copying it, and the run rail's snapshots stand byte for byte; the
shared painter clamps a label by display width alone. Each figure the
rail still cannot place is listed in the rail's glyphs, never dropped.

## The operator's rulings

The operator settled this decision's asks for #1145:

- **Re-export** (2026-11-18, "yes, rule the brokkr-view re-export for
  #1145"): `brokkr-view` re-exports `Place`, `State`, `Link` and `RuleKind`
  from its graph module, and `quality/public-api/brokkr-view.txt` grows by
  exactly those four. The drawing matches them as types, exhaustively. No
  other type is exported under this ruling. The view model,
  `GRAPH_VIEW_VERSION` and `--json` do not move.
- **Back arcs** (2026-11-19, "Draw all of it now"): every taken back rule is
  drawn as a return arc: nested arcs, arcs whose states a fold puts on two
  rails, and the road down to the terminals beneath the row. The listing
  `next ᐸ── from  ×n` stays only as the never-drop guard.
- **Narrow terminals** (2026-11-19, "Fit any width"): a known positive
  terminal width is fitted, whatever it is, down to one state per rail, with
  every line under the rails wrapped to it. Nothing is drawn wider than the
  width it was given, within the context-width ruling below. A size of 0 or one that cannot be read draws at the
  piped 100 columns.
- **Glyphs three columns wide** (2026-11-19, "accept it as debt, file the
  follow-up and land it"): the painter the drawing shares with the TUI pays
  any glyph wider than one column exactly two cells. So a glyph `width_of`
  measures at three columns (U+17D8) prints one column more than its cells
  hold, and a full rail that names one runs past the width. That predates
  this decision. It is accepted as debt for #1145's landing and tracked
  as #1177. One- and two-column glyphs hold every width ruling 6 states,
  save the text the next ruling leaves to debt.
- **Text whose width depends on its neighbours** (2026-11-29, "Accept as
  debt, land it"): for text whose display width depends on the characters
  around it, the drawing can place a label one or more columns off its plan,
  write a row past its width, write `…` for a piece that fits, or drop a
  zero-width character beside a `…`. That is accepted as debt for #1145's
  landing, as the three-column glyphs were, and is tracked as #1475, which
  holds the known cases. What this decision still claims for width is what
  `tui/width_tests.rs` binds: for the classes of text in its one list, on the
  properties it checks, the cells the painter spends equal `width_of`,
  `clamp` holds its bound, no wrapped line passes the width, and a name that
  fits is printed whole. Every width sentence of this decision, and of the
  guide and release entry that cite it, is read within that.
- **Acceptance** (2026-11-28, "reopen 1180, I accept the decision"): this
  decision is accepted.
- **Drawing above the tables** (2026-11-28): without `--json`, `brokkr stats
  graph` prints the drawing first, then the header, notes, aligned states and
  rules tables, and lines under them as main prints them (#1167). Nothing
  main's plain output carries is taken away, and `--json` prints the view
  model verbatim as before.

## Rulings

1. **One renderer.** The drawing lays the recipe's states on `plan` and
   paints them with `paint_cells`, the painter the run rail uses
   (`tui/recipe.rs`). The view's counts are then written over those cells.
   Enforcement: the TUI's snapshots stand byte-identical, and
   `tui/source_tests.rs` reads `recipe.rs` into the TUI's source checks.
2. **Arrows are taken links.** A rule's arrow is drawn between two
   neighbours only when the range took a link between them, with the link's
   count above its head. Two neighbours that no taken link joins stand apart
   with no road between them. A self link is `↻n` above its node. A link
   across a fold runs out to the one rail's `›` and in from the next one's `‹`
   to its arrow, with its count above. Rules that never fired are listed, not
   drawn. The drawing matches the view's `Place` and `RuleKind` as types,
   exhaustively. Enforcement: the `graph_no_runs`, `graph_parked` and
   `graph_long_80` snapshots.
3. **Return arcs.** Every taken back link is a return arc with `×n`, under
   the names where the run rail draws its arcs. `layout.rs`'s `nest` deals
   each arc the shallowest arc row where it keeps a blank column from every
   other arc, the narrowest first. A nested or crossing arc rides a further
   row as deep as it needs, and has no limit. Its ends rise to the first arc
   row, as `│`, or as a junction (`┼ ├ ┤`) where they pass a road. A back
   link whose states a fold put on two rails is drawn in two halves: it
   lands on its earlier rail from that rail's `›` (`╰ᐸ── ×n ──›`), and leaves
   its later rail toward that rail's `‹` (`‹── ×n ──╯`), and passes under
   each rail between them from its `‹` to its `›` (`‹── ×n ──›`). Each such
   link holds one lane, the same arc row on every rail it spans: the links
   the fold cut are dealt lanes the narrowest first, each the shallowest no
   link sharing a rail with it holds, and `nest` keeps a cut piece on its
   lane. A rail keeps every arc row down to the deepest lane its links hold,
   a blank one too, so a link passing under a rail where a shallower lane
   holds nothing keeps its row. A reader follows a link from a rail's `›` to
   the `‹` on the same row of the next, so two links one fold cut, nested or
   crossed, are never read as each other. `plan` lays only whole arcs on the
   first row, so the run rail lays its arcs as before; its snapshots stand,
   and the shared painter clamps a label by display width alone. Only a count that no stretch
   of its arc has room for leaves its link listed as `next ᐸ── from  ×n`,
   under the never-drop guard. Enforcement: the `graph_nested`,
   `graph_delivery`, `graph_wide_80`, `graph_nested_30` and
   `graph_crossed_30` snapshots (the last two must differ, and pair each
   link's halves by row), the TUI's snapshots standing byte-identical, every
   drawing test asserting each taken link is drawn or listed with its count,
   never both and never neither,
   `a_link_passing_under_a_rail_keeps_its_row_where_a_shallower_one_has_ended`
   pairing every fold's `›` rows with the next rail's `‹` rows, and
   `a_road_down_rides_under_return_arcs_and_disjoint_arcs_share_one_row`.
4. **Nodes and terminals.** Every state is a node labelled with its runs
   entered and its median stay. A terminal's name is marked `⊗`. A live run
   lights its state's node. The row's states are followed by the state that
   ends the row. The terminals beneath the row are drawn as nodes on a rail
   under it. A taken rule into one of them is a road down from the state it
   leaves, `╰─ n ─ᐳ ⊗ stop`, on an arc row under every return arc. A park is
   listed as `from ⊙ park n · id`. Enforcement: the `graph_parked` snapshot
   and `a_road_down_rides_under_return_arcs_and_disjoint_arcs_share_one_row`.
5. **Counts apart.** Every count over the rail keeps a blank column from
   every other on its row. A self loop's `↻n` that would meet a forward
   count moves to a second counts row. A count with no room on either row
   leaves its link listed whole. Enforcement: the `graph_counts_apart`
   snapshot (entered `1 · 0m`, self 10000, forward 10000) and the narrow
   self-loop overflow check in
   `a_self_loops_count_and_a_forward_links_count_never_share_a_column`.
6. **Width.** Both the drawing and the tables below it read the terminal's
   width once through `Width::Stdout` (`render/style.rs`, #1167): a whole,
   nonzero `COLUMNS`, else the stdout's own columns where stdout is a
   terminal, else absent. When a positive width is found, the drawing fits it
   however narrow down to one column (capped only at the style ceiling of
   1000 columns against unbounded `COLUMNS`), while the tables keep their
   `[20, 1000]` clamp. When no positive width is found — a pty that reports
   0, an unreadable size, or a pipe with no valid nonzero `COLUMNS` — the
   drawing draws plain text at 100 columns (`PIPED_WIDTH`) with no colour,
   while the tables keep `Width::Stdout`'s 80-column default. A row that
   does not fit folds whole states onto the next rail, marked `›` and `‹`,
   down to one state per rail. A name wider than its rail is clamped with
   `…`, as the run rail clamps it, and so is a node's label where the width
   leaves it no room. The tables that follow the drawing are printed as
   #1167 prints them: a text column that does not fit is clamped with `…`,
   and every number stays whole. Under 12 columns (`RAIL_LEAST`), where a node's name would
   clamp to nothing, a rail's states are written as lines instead. Every
   line under the rails, the legend included, breaks before a word that
   would pass the width, with each further line indented three columns. A
   word wider than a line is continued: the piece that fits ends `…`, and
   the next line starts `…`. The indents yield to the width, keeping the
   three columns a continued piece (`…x…`) needs; under three columns a word
   is continued with no marks. Every width is counted in display columns, a
   double-width glyph as two: where a glyph is too wide for a piece's room,
   the line's blanks yield first and then the mark it carries on from; a
   glyph that fits the width only without the mark it carries on with stands
   alone on its line, that mark yielding too, and the last glyph of a word
   reserves no mark after it. Only a glyph wider than the whole width cannot
   be drawn by any rule (a two-column glyph at one column); it is written as
   `…`, the mark a clamp leaves for what it cut, one to each glyph, so the
   line keeps to its column and says a glyph stood there. Nothing is drawn
   wider than the width, save a glyph three columns wide, which the
   operator's ruling above leaves to #1177, and save text whose width depends
   on its neighbours, which the ruling of 2026-11-29 leaves to #1475: the
   width rules here hold for the text `tui/width_tests.rs` binds. Enforcement: every drawing test
   holds every line within its width in display columns, at 100, 80, 39, 30,
   24, 12 and 8 columns (`graph_delivery_24`, `graph_delivery_12`,
   `graph_name_wider_30`, `graph_no_runs_8`) and at every width from 1 to 12
   (`graph_reforged_3`, and a state named `界界界`, whose pieces `fitted`'s
   test pins from 1 to 6 columns), and
   `the_terminals_width_is_the_drawings_and_a_pipe_draws_at_the_stated_width`
   pins `Style::measure_in` and `graph_with` across narrow, piped, 0-column,
   unreadable and `COLUMNS` widths.
7. **What does not compile.** A recipe that does not compile and that no run
   carries has no state to draw. Its refusal and empty tables are printed as
   before, with no drawing above them. A refused recipe whose runs carry
   states is drawn from those states. Enforcement:
   `a_recipe_that_does_not_compile_is_drawn_with_its_refusal_and_named_among_the_realms`.

## Asks

All asks this decision carried — the `brokkr-view` re-export, drawing every
back arc and road down, fitting any narrow width, accepting the three-column
glyph debt (#1177), placing the drawing above main's aligned tables (#1167),
and accepting the decision itself — are settled by the operator's rulings
above. None stays open.

## Consequences

`brokkr stats graph` without `--json` prints the drawing, then the header,
notes, aligned states and rules tables, and footer lines main prints (#1167)
unchanged. Both parts share one width read through `Width::Stdout`. `--json`,
the view model, `GRAPH_VIEW_VERSION` and the TUI's snapshots do not change;
the shared painter clamps a run-rail label by display width alone.
