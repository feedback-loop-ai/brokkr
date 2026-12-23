//! The graph's painter: it walks a [`Plan`] and writes cells through the
//! one sanitized constructor, and computes no geometry of its own.

use ratatui::buffer::Buffer;

use super::*;

/// One frame's cells. A cell holding `None` is a trailing column of a
/// multi-width glyph, already paid for by its neighbour — which is why
/// every width here is ratatui's own measurement rather than a count.
pub(super) type Cells = Vec<Vec<Option<(String, Style)>>>;

/// Turn orphaned `None` spacer slots starting at `at` back into blank cells.
fn clear_orphan_spacers(line: &mut [Option<(String, Style)>], at: usize) {
    for slot in line.iter_mut().skip(at) {
        if slot.is_some() {
            break;
        }
        *slot = Some((" ".to_string(), plain()));
    }
}

/// Attach zero-width sanitized text `shown` at column `x`, preserving the
/// hosting cell's style and updating its trailing `None` spacers whenever
/// appending a selector narrows or widens the cell. At column `0`, parks
/// `shown` ahead of a blank cell so the next write at `0` keeps it.
fn put_zero_width(line: &mut [Option<(String, Style)>], x: usize, shown: &str) {
    if x == 0 {
        for (cell, _) in line.iter_mut().take(1).flatten() {
            if let Some(prefix) = cell.strip_suffix(' ') {
                *cell = format!("{prefix}{shown} ");
            } else {
                cell.insert_str(0, shown);
            }
        }
        return;
    }
    let end = x.min(line.len());
    let Some(idx) = line[..end].iter().rposition(Option::is_some) else {
        return;
    };
    let (before, after) = line.split_at_mut(idx + 1);
    let old_w = 1 + after.iter().take_while(|c| c.is_none()).count();
    for (cell, _) in before[idx].iter_mut() {
        let candidate = format!("{cell}{shown}");
        let new_w = width_of(&candidate).max(1);
        if new_w - 1 > after.len() {
            return;
        }
        *cell = candidate;
        if new_w < old_w {
            for slot in &mut after[new_w - 1..old_w - 1] {
                *slot = Some((" ".to_string(), plain()));
            }
        } else if new_w > old_w {
            for slot in &mut after[old_w - 1..new_w - 1] {
                *slot = None;
            }
            clear_orphan_spacers(after, new_w - 1);
        }
    }
}

/// Write sanitized text at a cell position. Bounded by the grid itself:
/// each unit spends the display columns [`cells_of`] measures, zero-width
/// writes attach without corrupting spacers or style, and widths over one
/// are followed by `None` spacers for the remaining columns, so for the
/// text `tui/width_tests.rs` binds, a painted row's first `i` cells measure
/// `i` columns wherever a glyph ends there. The rest is the debt decision
/// 0129 records (#1475).
pub(super) fn put(cells: &mut Cells, x: usize, row: usize, text: &str, style: Style) {
    let (shown, units) = cells_of(text, &mut width_of);
    for line in cells.iter_mut().skip(row).take(1) {
        if units.is_empty() {
            if !shown.is_empty() {
                put_zero_width(line, x, &shown);
            }
            return;
        }
        let mut glyphs: Vec<Option<(String, Style)>> = Vec::new();
        let mut col = x;
        for unit in &units {
            if col + unit.cols > line.len() {
                break;
            }
            glyphs.push(Some((shown[unit.start..unit.end].to_string(), style)));
            glyphs.resize(glyphs.len() + unit.cols.saturating_sub(1), None);
            col += unit.cols;
        }
        if !glyphs.is_empty() && line.get(x).is_some_and(Option::is_none) {
            let head = line[..x].iter().rposition(Option::is_some).unwrap_or(0);
            for slot in &mut line[head..x] {
                *slot = Some((" ".to_string(), plain()));
            }
        }
        if x == 0 {
            for ((cell, _), (first, _)) in line
                .iter()
                .take(1)
                .flatten()
                .zip(glyphs.iter_mut().take(1).flatten())
            {
                if let Some(prefix) = cell.strip_suffix(' ') {
                    first.insert_str(0, prefix);
                }
            }
        }
        for (cell, glyph) in line.iter_mut().skip(x).zip(glyphs.iter()) {
            cell.clone_from(glyph);
        }
        clear_orphan_spacers(line, col);
    }
}

/// What is already painted at a cell — bounded by the grid the same way
/// `put` is, by iteration rather than by a branch, so an off-grid read
/// answers with the empty string instead of a panic or an `Option` the
/// caller would have to unwrap.
pub(super) fn under(cells: &Cells, x: usize, row: usize) -> String {
    cells
        .iter()
        .skip(row)
        .take(1)
        .flat_map(|line| line.iter().skip(x).take(1))
        .flatten()
        .map(|(glyph, _)| glyph.as_str())
        .collect()
}

/// The spine at the fork and at the rejoin, drawn top to bottom in one
/// pass so no glyph can overwrite another's arms: a corner at the
/// outermost lane, the tee the rail wears at the trunk, and a tee for
/// every lane in between.
pub(super) fn spine(cells: &mut Cells, join: &Join, rail_row: usize) {
    let up = join
        .rows
        .iter()
        .copied()
        .min()
        .unwrap_or(rail_row)
        .min(rail_row);
    let down = join
        .rows
        .iter()
        .copied()
        .max()
        .unwrap_or(rail_row)
        .max(rail_row);
    for row in up..=down {
        let (left, right) = match (row == up, row == down, row == rail_row, join.on_rail) {
            (true, _, _, _) => ("┌", "┐"),
            (_, true, _, _) => ("└", "┘"),
            (_, _, true, true) => ("┼", "┼"),
            (_, _, true, false) => ("┤", "├"),
            _ => ("├", "┤"),
        };
        put(cells, join.x0, row, left, plain());
        put(cells, join.x1, row, right, plain());
    }
}

/// The SOLID box around the selected phase — the terminal's answer to
/// the console's selection ring. The vocabulary is `─ │ ╭ ╮ ╰ ╯ ┼` and
/// nothing else: the dashed set `╌ ┆` left the graph by the operator's
/// ruling of 2026-08-31, because those glyphs are drawn with a gap at
/// every cell boundary BY DESIGN, so no amount of correct geometry can
/// make their edges touch the corners in any font. The geometry was
/// never the fault; the vocabulary was.
///
/// Lower edge on the reserved box row, walls on EVERY row between the
/// corners — and where a wall crosses the rail, the cell is `┼`, a true
/// junction, so the wall and the rail both read continuous through it.
/// That satisfies the unbroken-rail ruling rather than fighting it. A
/// pane too short to reserve the box row draws none: half a box is two
/// floating lines, which is what this replaced.
pub(super) fn selection_box(cells: &mut Cells, seg: &Seg, plan: &Plan) {
    let Some(bottom) = plan.box_row else {
        return;
    };
    // The box spans the lane envelope OF THIS PHASE — one row above the
    // topmost row the phase actually occupies. A plain phase gets a
    // snug box with no empty `│    │` air rows; a fork's grows to hold
    // its own lanes. The shape is a function of the selected phase,
    // never of the pane, so moving the selection between two plain
    // phases cannot change it (operator's ruling, superseding the fixed
    // full-envelope box that made every plain phase wear a fork's).
    let top = seg
        .marks
        .iter()
        .map(|mark| mark.row)
        .chain(seg.joins.iter().flat_map(|join| join.rows.iter().copied()))
        .min()
        .unwrap_or(plan.rail_row)
        .saturating_sub(1);
    // `x0`/`x1` are already everything the segment draws, so padding
    // them by the same `BOX_PAD` is even breathing BY CONSTRUCTION: a
    // name can never sit flush against one wall while the other floats.
    // Two columns out also puts every wall clear of the arrowheads —
    // the head that lands on this phase's node is one column off its
    // rail content, and so stays inside the boundary it points into.
    // A wall does still CROSS the rail's dashes at the rail row, and
    // deliberately: the rail is one unbroken line by an earlier ruling,
    // so the only alternative is a hole in the track at every
    // selection. Crossing a line is a boundary; standing on an arrow's
    // point was the accident.
    let (left, right) = (seg.x0.saturating_sub(BOX_PAD), seg.x1 + BOX_PAD);
    for x in left..=right {
        put(cells, x, top, "─", plain());
        put(cells, x, bottom, "─", plain());
    }
    for row in top + 1..bottom {
        for column in [left, right] {
            // A junction may only replace a DASH: where the wall crosses
            // live rail the cell becomes `┼` and both lines read through
            // it, but a wall standing where there is no rail — the outer
            // side of the first or the last phase — is a plain wall.
            // Reading the cell rather than trusting `plan.rail` is what
            // keeps the junction honest about what is actually painted.
            let wall = match (row == plan.rail_row, under(cells, column, row) == "─") {
                (true, true) => "┼",
                _ => "│",
            };
            put(cells, column, row, wall, plain());
        }
    }
    put(cells, left, top, "╭", plain());
    put(cells, right, top, "╮", plain());
    put(cells, left, bottom, "╰", plain());
    put(cells, right, bottom, "╯", plain());
}

/// The road back. A reforging is a road, and a road is drawn: without
/// this the rail says `review` finished and `implement` lit up again,
/// and an operator watching a live run reads teleportation instead of a
/// loop.
///
/// The vocabulary is the SOLID set — `╰ ─ ╯` from the same rounded
/// corners the selection box uses, plus the mirror head `ᐸ` (U+1438),
/// the sibling of the rail's own operator-calibrated `ᐳ`. Never the
/// dashed set `╌ ┆`: those glyphs are drawn with a gap at every cell
/// boundary BY DESIGN, so no amount of correct geometry makes them
/// touch a corner — the operator's ruling of 2026-08-31, learned once
/// on the box and applied here from the start rather than after.
///
/// The corners rise toward the phases they belong to, so the arc reads
/// as one road leaving the rail and returning to it. Only the LANDING
/// wears a head, matching the rail's own asymmetry: `ᐳ` marks arrival,
/// never departure. The head sits inside the landing corner, pointing
/// into it.
///
/// An arc [`nest`] dealt a deeper row rides `level` rows under `row`, and
/// its ends rise to `row` through the rows between ([`stem`]). An arc a
/// fold cut ends at the fold's own marks, `›` and `‹` (#1145).
pub(super) fn arc(cells: &mut Cells, arc: &Arc, row: usize) {
    let at = row + arc.level;
    for x in arc.to..=arc.from {
        put(cells, x, at, "─", plain());
    }
    let (left, right, head) = match arc.reach {
        Reach::Whole => ("╰", "╯", true),
        Reach::FromLater => ("╰", "›", true),
        Reach::ToEarlier => ("‹", "╯", false),
        Reach::Through => ("‹", "›", false),
        Reach::Down => ("╰", "─", false),
    };
    put(cells, arc.to, at, left, plain());
    put(cells, arc.from, at, right, plain());
    if head {
        put(cells, arc.to + 1, at, "ᐸ", plain());
    }
    for x in arc.stems() {
        for above in row..at {
            stem(cells, x, above);
        }
    }
}

/// A deeper arc's end passing a shallower row: a junction where it meets
/// a road already drawn there, so both read through it, else `│`.
fn stem(cells: &mut Cells, x: usize, row: usize) {
    let glyph = match under(cells, x, row).as_str() {
        "─" | "┼" => "┼",
        "╰" | "├" => "├",
        "╯" | "┤" => "┤",
        _ => "│",
    };
    put(cells, x, row, glyph, plain());
}

/// A fork and its rejoin. **The rejoin is drawn always** — it is the
/// join dependency, and the whole reason a fork is not two steps.
pub(super) fn fork(cells: &mut Cells, join: &Join, rail_row: usize) {
    // Between the fork and its rejoin the rail gives way to the lanes,
    // unless the member count is odd and one member rides the rail row.
    // A labelled fork parts the rail to make room for its name; an
    // UNLABELLED one (a panel with no step name) must not leave a
    // gap — a rail that stops for eighteen columns reads as broken
    // track, not as parallelism.
    let filler = match join.label {
        Some(_) => " ",
        None => "─",
    };
    for x in join.x0 + 1..join.x1 {
        put(cells, x, rail_row, filler, plain());
    }
    for row in &join.rows {
        for x in join.x0 + 1..join.x1 {
            put(cells, x, *row, "─", plain());
        }
    }
    spine(cells, join, rail_row);
    if let Some(label) = &join.label {
        let inner = join.x1 - join.x0 - 3;
        let x = join.x0 + 2 + inner.saturating_sub(width_of(label)) / 2;
        put(cells, x, rail_row, label, plain());
    }
}

/// Adjacent cells sharing a style become one span, and a span is the
/// ONE sanitized constructor — so the graph opens no third path into a
/// buffer and the discipline test stays unamended.
pub(super) fn row_line(row: &[Option<(String, Style)>]) -> Line<'static> {
    let mut runs: Vec<(String, Style)> = Vec::new();
    for (glyph, style) in row.iter().flatten() {
        match runs.last_mut() {
            Some((text, last)) if last == style => text.push_str(glyph),
            _ => runs.push((glyph.clone(), *style)),
        }
    }
    Line::from(
        runs.iter()
            .map(|(text, style)| span(text, *style))
            .collect::<Vec<Span<'static>>>(),
    )
}

/// One phase's nodes, their labels, its selection box and its name, in
/// that order, so the box and the name are drawn over the rail.
fn paint_seg(cells: &mut Cells, seg: &Seg, plan: &Plan, tick: usize, animate: bool) {
    for mark in &seg.marks {
        let (style, ramp) = look(mark.class);
        let glyph = ramp[pulse(tick, mark.live, animate)];
        put(cells, mark.x, mark.row, glyph, style);
        if !mark.label.is_empty() {
            // One clear cell between a node and its own text, so the
            // rail does not read as part of the word.
            put(cells, mark.x + 1, mark.row, " ", plain());
            put(
                cells,
                mark.x + 2,
                mark.row,
                &mark.label,
                selected_style(mark.selected),
            );
        }
    }
    // The selected phase sits in a solid box — the terminal's
    // answer to the console's selection ring. It hugs the rows THIS
    // phase occupies and pads what it draws evenly on both sides,
    // and where a wall crosses the rail it wears the junction `┼`,
    // so the rail is SEEN to pass through the boundary rather than
    // stopping at it — an arrow head is never overwritten.
    if seg.selected {
        selection_box(cells, seg, plan);
    }
    let current = match seg.class {
        Some(class) => look(class).0,
        None => plain(),
    };
    put(
        cells,
        seg.name_x,
        plan.name_row,
        &seg.name,
        current.patch(selected_style(seg.selected)),
    );
}

/// The painter: it walks the plan and writes cells, and computes no
/// geometry of its own. Selection is `REVERSED` on the name or the node
/// label — the TUI's existing selection idiom, identical to the runs
/// table and the trail; current is the filled, coloured rail glyph.
/// Different attribute, different cell, different axis.
pub(super) fn paint(plan: &Plan, tick: usize, animate: bool) -> Vec<Line<'static>> {
    let cells = paint_cells(plan, tick, animate);
    cells.iter().map(|row| row_line(row)).collect()
}

/// The plan painted into cells, before they become lines: the run rail's
/// frame, and the grid `brokkr stats graph` writes a recipe's counts over
/// (#1145), so the one painter draws both.
pub(super) fn paint_cells(plan: &Plan, tick: usize, animate: bool) -> Cells {
    let blank = Some((" ".to_string(), plain()));
    let mut cells: Cells = vec![vec![blank; plan.width]; plan.rows];
    // One rail, from the first segment's first node to the last one's.
    if let Some((from, to)) = plan.rail {
        for x in from..=to {
            put(&mut cells, x, plan.rail_row, "─", plain());
        }
    }
    for seg in &plan.segments {
        for join in &seg.joins {
            fork(&mut cells, join, plan.rail_row);
        }
    }
    for head in &plan.edges {
        // `ᐳ` (U+1433), chosen BY THE OPERATOR'S EYE from a rendered
        // specimen of seven candidates: `→`'s stem falls short of the
        // box-drawing stroke, `►` and `>` sit a pixel below the cell
        // midline in the operator's font, and the syllabics glyph is
        // the one whose point sits dead-centre on the dash axis.
        // Runners-up, recorded for the next font that disagrees: `⟩`
        // (close second), and box-drawing `╼`, which cannot misalign
        // by construction but reads as a heavy tip, not a point.
        put(&mut cells, *head, plan.rail_row, "ᐳ", plain());
    }
    for seg in &plan.segments {
        paint_seg(&mut cells, seg, plan, tick, animate);
    }
    // The roads back run on their own reserved row, under the names and
    // under the box's lower edge: nothing else is drawn there, so the
    // arcs overwrite nothing and are overwritten by nothing. The shallow
    // rows first, so a deeper arc's ends find the roads they pass.
    if let Some(row) = plan.arc_row {
        let mut roads: Vec<&Arc> = plan.arcs.iter().collect();
        roads.sort_by_key(|road| road.level);
        for road in roads {
            arc(&mut cells, road, row);
        }
    }
    if plan.left_elided {
        put(&mut cells, 0, plan.rail_row, "‹", plain());
    }
    if plan.right_elided {
        let x = plan.width.saturating_sub(1);
        put(&mut cells, x, plan.rail_row, "›", plain());
    }
    cells
}

/// Where the rail's cursor stands on a graph: the selected phase, and
/// the lane node inside it.
pub(super) struct Rail<'a> {
    pub(super) phase: Option<&'a str>,
    pub(super) node: Option<&'a str>,
}

/// The graph of `view` in `cells`, columns by rows: the run-level
/// notices, then the rail planned into whatever rows remain. The run
/// level's graph pane and the fleet's dashboard (#508) both draw these
/// lines, so one picture is drawn at two widths by one renderer
/// (decision 0013).
pub(super) fn graph_lines(
    tui: &Tui,
    view: &RunView,
    lens: Option<&brokkr_view::Lens>,
    rail: &Rail,
    (width, height): (usize, usize),
) -> Vec<Line<'static>> {
    // Run-level notices first — a fallback selection or an optional
    // capability gap is a fact an operator must SEE, not find (decision
    // 0016) — then the graph, planned into whatever rows remain.
    let mut lines: Vec<Line<'static>> = Vec::new();
    // The run header's boundary line (decision 0046 ruling 3): the
    // model's rendered text, adjective included, printed and never
    // composed. A run that boxes nothing carries no line at all.
    if let Some(entry) = &view.entry {
        let (brokkr_view::EntryView::Entered { text, .. }
        | brokkr_view::EntryView::Unreadable { text, .. }) = entry;
        lines.push(line(text, plain()));
    }
    if !view.boundary.text.is_empty() {
        lines.push(line(&format!("boundary  {}", view.boundary.text), plain()));
    }
    for notice in &view.notices {
        lines.push(line(
            &format!("note  {} — {}", notice.kind.as_str(), notice.text),
            tone_style(brokkr_view::StatusClass::Running),
        ));
    }
    // The pulse gate reads the shared standing's word, never the fold's raw
    // status: an accepted stop with no ending stands as stopping, and a
    // stopping run has nothing live to pulse (decision 0071 ruling 7).
    let status = view
        .summary
        .as_ref()
        .map_or("", |summary| summary.status_word());
    let plan = plan(
        &view.phases,
        lens,
        status,
        rail.phase,
        rail.node,
        width,
        height.saturating_sub(lines.len()),
    );
    lines.extend(paint(&plan, tui.ticks, tui.animate));
    lines
}

/// Write sanitized lines into `buf` inside `area` using [`cells_of`], so each
/// cell unit keeps its measured column width instead of letting `Paragraph`
/// re-segment multi-grapheme clusters (such as Lam-Alef) and clip the row.
pub(super) fn render_lines(lines: &[Line<'_>], area: Rect, buf: &mut Buffer) {
    let right = usize::from(area.right());
    for (dy, line) in lines.iter().take(usize::from(area.height)).enumerate() {
        let y = area.y + dy as u16;
        let mut x = usize::from(area.x);
        'spans: for span in &line.spans {
            let style = line.style.patch(span.style);
            let (shown, units) = cells_of(&span.content, &mut width_of);
            for unit in units {
                if x + unit.cols > right {
                    break 'spans;
                }
                buf[(x as u16, y)]
                    .set_symbol(&shown[unit.start..unit.end])
                    .set_style(style);
                for offset in 1..unit.cols {
                    buf[((x + offset) as u16, y)].reset();
                }
                x += unit.cols;
            }
        }
    }
}

pub(super) fn draw_graph(
    frame: &mut Frame,
    area: Rect,
    tui: &Tui,
    views: &Views,
    view: &RunView,
    lens: Option<&brokkr_view::Lens>,
) {
    let rail = Rail {
        phase: tui.cursor[0].as_deref(),
        node: tui.node.as_deref(),
    };
    let block = pane("graph", tui.pane == 0)
        .title_top(brand(fleet_live(views), tui.ticks, tui.animate).right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = graph_lines(
        tui,
        view,
        lens,
        &rail,
        (usize::from(inner.width), usize::from(inner.height)),
    );
    render_lines(&lines, inner, frame.buffer_mut());
}
