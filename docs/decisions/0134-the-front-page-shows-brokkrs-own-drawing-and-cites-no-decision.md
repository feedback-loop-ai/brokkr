# 0134 — The front page shows Brokkr's own drawing, cites no decision, and carries no acknowledgment

Status: accepted — operator ruled in chat 2026-12-04, "accepted, go ahead" (https://github.com/feedback-loop-ai/brokkr/issues/1552#issuecomment-7411402966)
Date: 2026-12-04

Built: built
Amends: 0037
Supersedes in part: 0019

## Context

On 2026-12-03 the operator read the README as a person arriving would and
ruled it "not clean and not modern and quite chaotic for a human being".
The page was redrafted with the operator in one session and validated on a
rendered preview. These words settled what it may carry:

- "I don't want to be quoting decisions in the landing page and in the
  documentation, it is cognitive noise imo."
- "I believe we can remove acknowledgments - standing overseer concept has
  drifted so far apart brokkr, that it is totally different product and
  concept."
- "I want to see the drawn graph", and of its place: "do not put it before
  the hero, the graph should be next to quickstart."

The drawn graph is the print of `brokkr stats graph`. A fenced block cannot
carry it. A browser sets the block in whatever monospace font the reader
has, the arrow and node glyphs fall back to other fonts, and the return
arcs land beside the states they join. On the preview the print lined up
only once every character was placed on its own cell. No committed picture
but a brand mark was admitted, so showing the product's own drawing needed
a ruling. The operator gave it on 2026-12-03 in the session's question
dialog: "Allow the drawing", "Remove it" for the sample readout of
September, and "Publish, hide recipe name" for the figures.

Alternatives weighed: the same traffic as a mermaid diagram, which is text
and admitted today, and is a redrawing rather than what the product draws;
the print in a fenced block, out of line for most readers; a screenshot, a
raster no test can hold to its source.

## Rulings

1. **The front page may show one product print as a picture.**
   `assets/delivery-graph.svg` is the drawing `brokkr stats graph` prints,
   rendered on a character grid from `assets/delivery-graph.txt`, the print
   kept beside it. The text stays the source: the SVG is derived from it
   and never edited by hand. The front page's picture is a mermaid block or
   this drawing. This amends 0037's ruling 1, whose only committed pictures
   were the brand marks, and the binding of its ruling 2, which read the
   front page for a mermaid block.

   **Enforcement binding:** `crates/brokkr-cli/tests/diagrams.rs` renders
   the print and refuses a committed SVG that differs from it by a byte,
   refuses a front page with neither picture, and holds the counts the
   page states to the ones the print draws.

2. **The front page carries no acknowledgment section.** This supersedes
   the one sentence of 0019's ruling 7 that has the README state the
   SwarmForge credit. The rest of that ruling stands: nothing of SwarmForge
   is copied, and nothing of it may enter this tree. The credit stays
   where it is recorded, in that decision and in the research registry.

   **Enforcement binding:** `crates/brokkr-cli/tests/rename_guard.rs`
   refuses a front page with an acknowledgment heading (at any level, either
   spelling).

3. **The front page cites no decision by number.** It states the fact and
   links the decision record once, as a place to read. The operator's
   words name the documentation too. This decision rules the front page
   only, and the guides keep their citations until a decision of their own.

   **Enforcement binding:** the same test refuses any decision number or
   decision-file link on the front page and holds the decision record to one
   link.

4. **The front page's proof is a month of the product's own traffic.** The
   print is of the workflow that ships Brokkr, over the 30 days to
   2026-12-03: 108 runs. The sample readout of one stub run, on the page
   since 2026-09-03, is gone. The figures are published as the journal
   gives them, and the internal recipe's name is not.

   This ruling records what was chosen. Its determinable part is ruling
   1's binding.

## Consequences

- The print is a snapshot. Refreshing it is one change: a new print, the
  SVG rendered again (`BROKKR_REGENERATE_DRAWING=1`), and the page's
  figures moved with it. The test fails a print changed without its SVG,
  an SVG changed without its print, and a page whose counts are not the
  ones the print draws. Some figures the drawing does not draw are held
  by no test: the tables' P90, cost and cache cells, how a count is split
  among rules that share one arrow, and the dates are as the journal gave
  them.
- The 108 runs sit in one journal per lane. The print was taken from a
  scratch journal those runs were exported from and imported into. It
  leaves out the line that counts never-fired rules, which that scratch
  realm could not answer, and the tables' header line, which names the
  recipe.
- `## 60-second bootstrap` is `## Quickstart`, and the front-page test's
  proofs are the drawing and its tables.
- The Homebrew command leads the install section in a fence of its own, so
  it joins the lines the fenced-command check accepts as naming the
  package, never running it. The page sends a WSL2 reader to the Linux
  channels without naming the host that is not one, because naming it
  takes a citation the page no longer carries.
- The front page drops from eight badges to five and no longer carries the
  release paragraph: the release is one link in the header and one row of
  the documentation map, which the release round moves.
