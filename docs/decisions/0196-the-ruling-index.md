# 0196 — Find the rulings in force by topic

Status: proposed
Date: 2026-12-27
Built: built

## Context

A decision-level pointer cannot tell a reader which clause survived.
Searching for words such as “amends” loses the difference between a
proposal and a ruling. Issue #1737 needs a route to the source before
framing, with no change to the product or to historical ruling text.

## Rulings

1. **Address the register in order.** Each entry in [rulings.json](rulings.json)
   belongs to the corresponding numbered decision. Its topic and list of
   one-based source lines identify the rulings. Address NNNN.R uses the
   one-based ordinal in this list, including subsequent addenda, independent
   of line movement or restarted numbering. Keep existing ordinals when
   refreshing lines. Use one start for a legacy prose ruling or a numbered
   section with subordinate steps. Account for other numbered starts and
   headings and bold dates in `other` (context, containers, examples, subordinate
   lists, repeated answers and delivery plans). Review the mapping against
   the source. Never reuse an address or rewrite an old ruling.
2. **Only accepted rulings govern.** Build state describes implementation.
   Even a built proposal cannot grant authority or erase a rule. A separate
   addendum status applies within its section. List legacy proposals
   without status markers by ordinal in `proposed`.
   Withdrawn and wholly superseded decisions contribute no live rules.
3. **Fold sources before changes, lowest ready number first.** List
   affected rulings per link. An `amend` tuple gives the earlier decision, its
   ruling, the new ruling and the change in scope. A `replace` tuple uses
   the same three numbers and states exactly what survives in the earlier
   ruling, or null if nothing survives. An accepted replacement removes the
   displaced part. Whole supersession covers every ruling. The change
   descriptions are routing aids. Decisions and code settle disagreements.
4. **Bound a chain at five decisions.** Count the longest forward path,
   including the original. At five, submit a restatement of the affected
   subject in a new decision with `snapshot` true. It names its sources
   like any partial supersession and starts at depth one. Only acceptance
   activates the restatement. Further changes use that new authority.
   The first such subject is DSH version admission (0197).
5. **Generate the map in the repository tests.** The decisions_index
   suite checks addresses, coverage of markers and links, depth, house
   architecture rules, gate bindings, one ownership card per crate, and
   byte equality of the [index](in-force.md). Reviewers judge the fidelity
   of the topics, summaries and legacy boundaries. A gate covering only
   part of a principle leaves the rest to review.

## Consequences

Update the ruling data alongside a new decision or changed header. Run
`BROKKR_WRITE_RULINGS=1 cargo test -p brokkr-cli --test it decisions_index::fold::index_is_current`
to regenerate, review the diff, then run the test without the variable.
The history table and its paired pointers still serve provenance. The map
adds no CLI verb or machine admission rule.

When a missed historical start predates an existing address, append its
line to `rulings` and list the ordinal where source order goes backwards
in `backfill`. Count indented items, bulleted bold dates and numbered
`R1 —` style bullets as starts. An inline *Amended,* or *Erratum*
paragraph can have its own address when it changes an earlier ruling.
A heading or bold date can carry a status in its opening metadata, after
an optional date. Fenced examples and later paragraphs supply no status.

For a change within one file, use that decision's own number in the tuple.
The changing ruling must follow its target in the source. This adds no
parent decision. A withdrawn decision or ruling cannot be a target. An
accepted snapshot must enact every replacement it names before a later
decision can use its new depth.

The test `historical_addresses_keep_their_source_starts` pins the
reviewed addresses through 0197 independently of index generation.
It binds each ordinal to its marker position and full text up to the
next ruling in source order or the end of the file. It also binds each
amendment and replacement tuple, including its scope, and the proposal
and snapshot fields. Header line shifts need no digest update. Before
refreshing the digest, check the existing starts, bodies and links
against the previous revision and review each difference.

A standalone bold date governs its rulings until the next peer date or
heading. A dated bullet governs its indented body after opening metadata.
At the depth limit, follow accepted local changes to every surviving
end. A draft snapshot must show its replacement to count as submitted.
