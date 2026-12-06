# Decision 0050 against `main`: the audit (#429)

[Decision 0050](../decisions/0050-the-machine-proves-what-it-promises.md) was
**proposed** when this audit was taken. The operator accepted it on
2026-09-29 on this audit, taking every recommendation below, and the
decision's addendum records the readings. The audit was taken against
`main` at `e12f24f1` on 2026-09-29, under the operator's ruling of
2026-09-28 for #429: audit first, then rule. The change that carries this
file builds only checks that add no refusal and no transition to a table
that loads today. Every check below that would refuse such a table is
listed under [The operator's ruling](#the-operators-ruling).

The decision's first enactment slice (#429) followed the ruling. It
refuses order, liveness and v2 presence in `Machine::from_table`. The
second slice (#429) moves `recipes/verify` and `recipes/preflight` to v2,
names the `residual` verdict at severity `none` with
`REVIEW-RESIDUAL-NONE` in every table that left it unruled, and refuses
an unruled valuation, and a table past the sweep's budget, at compile.
The third slice (#429) writes the fold's transition relation as one
table and enumerates every pair of it. Ruling 7 (compiled sequence
endings and hard-word stops) and ruling 5's sequence leg landed on
2026-10-30 (#961), and commissions 429a1/429a2 audited all seven rulings
on `main` (`cba2d38045`), swept ruling 5's `(review, clean)` and
`(review, residual)` properties over every axis of each group and added
compile-path refusal tests in `table_lints.rs`, and reconciled this
record. The table below, the gaps under rulings 1 through 7 and the
measured counts record the completed enactment on `main` (20 shipped
tables); the rest of this file — including the 2026-09-29 notes and
[The operator's ruling](#the-operators-ruling) — remains the audit as it
was taken on 19 tables at `e12f24f1`. All seven rulings are built; none
remains.

## The seven rulings

| Ruling | Status | Where it is built | Gap |
|---|---|---|---|
| 1. Presence | built: refused at load | `Machine::from_table` through `Machine::refuse_findings`, `Finding::Unread`, in a `forge.phase-machine/v2` table; every shipped table but the frozen heritage table is v2 | none: the heritage table stays v1 and keeps its shape by design |
| 2. Order | built: refused at load, and past the budget at compile | `Machine::from_table` through `Machine::refuse_findings`, `Finding::Shadowed`, `Finding::Covered` and `Finding::Unsatisfiable`; a table past `SWEEP_BUDGET` is refused at compile (`Refusal::Unswept`) | none |
| 3. Liveness | built: refused at load | `Machine::from_table` through `Machine::refuse_findings`, `Finding::Unreachable` and `Finding::DeadEnd` | none |
| 4. Totality | built: refused at compile | `Machine::refuse_unruled`, called by the compiler in `crates/brokkr-runtime/src/bundle.rs`; `Refusal::Totality` and `Refusal::Unswept`; the named park `REVIEW-RESIDUAL-NONE` | none |
| 5. Stated properties | built: swept `(review, clean)` and `(review, residual)` (minimal plain inputs, absent seat-declarable axes, full group sweeps, and the exact third-visit `spec_defect` exhaustion boundary), plus `security-hold` (table and sequence legs), held across every shipped table and sequence | `crates/brokkr-runtime/tests/table_lints.rs` (`the_stated_properties_hold_on_every_shipped_table`, `security_hold_rules_a_hard_stop_from_every_step_of_every_shipped_sequence`) | none (`brokkr-core` cannot depend on the runtime composer, so the properties live in `table_lints.rs` beside `resolve`) |
| 6. Fold arms total | built: one table, enumerated under test | `crates/brokkr-core/src/fold/relation.rs` (`row`, `arm`), which `apply` in `fold.rs` reads first; `the_relation_answers_every_pair_and_the_fold_answers_by_it` in `crates/brokkr-core/src/fold/tests.rs` | none |
| 7. Sequence endings compiled | built: compiled `ends_on` and hard-word stop, unreachable-arm refusal | `crates/brokkr-runtime/src/bundle/sequence.rs` (`stamp_endings`, `hard_results`, `stops_run`, `refuse_unreachable`), `crates/brokkr-runtime/src/engine/sequence.rs` (`ends_sequence`), `sequence_tests.rs`, `crucible_review_sequence.rs`, `table_lints.rs` | none |

### Ruling 1: presence

- **Built, as a diagnostic.** `Machine::unread` in
  `crates/brokkr-core/src/policy/audit.rs` reports every rule that advances
  without reading a seat input that a hard rule of its group reads. The
  caller names the engine-owned inputs: `brokkr compile` and the runtime
  tests pass `brokkr_runtime::bundle::is_engine_owned`.
- **Tests.**
  `presence_names_an_advancing_rule_that_skips_a_hard_input` in
  `crates/brokkr-core/src/policy/audit/tests.rs` covers the negative case
  and five valid counterparts: the rule reads the input, returns to the
  phase, re-enters it directly, stops or parks, or the engine owns the
  input. In `table_lints.rs`,
  `presence_refuses_exactly_the_three_v1_tables` pinned the three
  findings (since the second slice,
  `presence_is_reported_for_the_heritage_table_alone` pins the one
  left), and `the_0022_era_permissive_arms_are_refused` reproduces
  seq 335.
- **Reading taken.** A rule whose next phase is its own phase *returns*.
  The ruling says a returning rule is one whose "every road onward
  re-enters the phase"; a self-loop re-enters it at once. The prototype
  sweep counted a self-loop as advancing. No pinned finding moves, because
  every self-loop in a shipped table sits in a group whose hard rules read
  only engine-owned inputs, or none: `IMPL-BROKEN-RETRY`, `ARCH-RETRY`,
  `SPECIFY-RETRY`, `DESIGN-RETRY` and `TASKS-RETRY` beside
  `consecutive_failures`, `SHIP-READY` beside `dirty_worktrees`, and
  `ARCH-COUNCIL-FAILED` in a group with no hard rule.
- **Built: refused at load.** `Machine::from_table` refuses
  `Finding::Unread` in a `forge.phase-machine/v2` table, exempting the
  engine-owned inputs (`brokkr_core::policy::is_engine_owned`).
  `crates/brokkr-core/tests/policy_lint.rs`,
  `a_v2_table_with_an_unread_hard_input_is_refused_and_the_same_v1_table_loads`,
  covers the refusal and the v1 table that loads;
  `the_0022_era_permissive_arms_are_refused` in `table_lints.rs` refuses
  seq 335's shape.
- **Built: the two v1 tables move to v2 (second slice).**
  `recipes/verify` and `recipes/preflight` are
  `forge.phase-machine/v2`, and their `REVIEW-RESIDUAL-OK` reads
  `has_security_residual: false` and `max_residual_severity_above: none`,
  so a residual that omits its severity or its flag is ruled by no rule
  and parks with the notes instead of passing flagged.
  `presence_is_reported_for_the_heritage_table_alone` in
  `table_lints.rs` pins the one table that keeps the finding.
- **Gap.** None. The frozen heritage table carries the shape in
  `REVIEW-CLEAN-UNVERIFIED` and `REVIEW-RESIDUAL-OK`, is read under v1 as
  its corpus records, and keeps it by design.

### Ruling 2: order

- **Built.** `Machine::from_table` in `crates/brokkr-core/src/policy.rs`
  refuses a rule preceded in its group by an unconditional rule
  (`ruled_unconditionally`). `crates/brokkr-core/tests/policy_lint.rs`
  covers it in `loader_rejects_structural_defects`.
- **Built, as a diagnostic.** `Machine::sweep` and `dead` in `audit.rs`
  read deadness from the totality sweep: a rule that rules no swept
  valuation of its group is dead. The sweep samples every threshold at and
  around it, so this is exact for the five guard forms over the present,
  well-typed valuations of a group's inputs, with every counter integral
  (every shipped counter is engine-owned and integral). An absent input
  satisfies no condition, so a rule reported dead behind `skip_verify:
  true` and `skip_verify: false` still fires when a seat omits the flag.
  Absence belongs to presence (ruling 1). Each dead rule is
  reported one of three ways. `Finding::Shadowed` names the first earlier
  rule that holds wherever it holds. `Finding::Covered` names the earlier
  rules that together hold wherever it holds, when no one of them does.
  `Finding::Unsatisfiable` is a guard that holds on no valuation.
- **Found in review, and fixed.** The first cut compared guards condition
  by condition (`Condition::implies`), as decision 0050 words ruling 2,
  and held that two condition forms never imply each other. So a vacuous
  guard of another form ahead of a hard rule left the hard rule dead and
  unreported. Examples are `max_residual_severity_at_most: critical` ahead
  of a hard `max_residual_severity_above: medium`, `visits_work_gte: 0`,
  and a `strategy_in` over the whole vocabulary. So did earlier arms that
  together partition an axis, such as `skip_verify: true` and
  `skip_verify: false`. Presence was satisfied because the permissive arm
  read the input, and totality because it ruled everything. The audit
  reported nothing. No shipped table had the shape: the semantic sweep
  found no dead rule in any of the 19 tables audited at `e12f24f1`, nor
  in any of the 20 shipped tables on `main`
  (`every_shipped_table_is_ordered_and_live`).
- **Tests.** In `audit/tests.rs`,
  `a_rule_is_dead_where_it_rules_no_swept_valuation` covers the three
  vacuous guards, the partitioned axis and two unsatisfiable guards, each
  with its valid order where one exists, and pins the report text of
  `Covered` and `Unsatisfiable`.
  `a_guard_is_shadowed_only_by_an_earlier_guard_it_implies` has 17 pairs,
  both directions of each form, across inputs and across forms.
  `a_shadowed_rule_names_the_first_rule_that_subsumes_it` pins the
  report text.
  `the_swapped_self_arms_are_refused_and_the_audit_names_both_rules`
  exchanges `REVIEW-REFORGE-EXHAUSTED-ABOVE-MEDIUM` and
  `REVIEW-REFORGE-EXHAUSTED-MEDIUM` in `bundles/self`. The audit's loader
  admitted the table, and it parks a high residual at the bound where the
  ordered table stops. The audit names both rules.
  `the_ordered_self_table_leaves_only_the_severity_none_hole`, since
  the second slice `the_ordered_self_table_names_its_severity_none_valuation`,
  is the valid counterpart. For composed tables,
  `an_overlay_that_shadows_is_refused_and_one_that_opens_a_hole_is_reported_on_the_flat_table`
  in `crates/brokkr-runtime/src/bundle/compose_tests.rs` shows a derived
  rule prepended ahead of the base rule it subsumes.
- **Measured on 2026-09-29.** `brokkr compile --bundle` on a copy of
  `bundles/self` with the two rules exchanged exits 0 and prints
  `REVIEW-REFORGE-EXHAUSTED-ABOVE-MEDIUM is dead behind
  REVIEW-REFORGE-EXHAUSTED-MEDIUM`.
- **Built: refused at load.** `Machine::from_table` refuses every dead
  rule on the semantic definition the addendum ruled, and says it fires
  on no present valuation. `policy_lint.rs` covers a vacuous ceiling
  ahead of a hard floor, two flag arms that partition an axis ahead of a
  hard rule, and a fallback behind complementary flag arms, each beside
  the order that loads.
  `the_swapped_self_arms_are_refused_and_the_audit_names_both_rules`
  refuses the exchanged `bundles/self`, and
  `an_overlay_that_shadows_is_refused_and_one_that_opens_a_hole_is_reported_on_the_flat_table`
  refuses the composed overlay.
- **Gap.** None. A table past `SWEEP_BUDGET` is not swept at load, and
  since the second slice the compiler refuses it (item 6 below), so no
  compiled table goes unswept.

### Ruling 3: liveness

- **Built, as a diagnostic.** `Machine::liveness` in `audit.rs` reports a
  phase unreachable from `initial`. It also reports a phase whose every
  road reaches neither a terminal phase nor a phase with a parking rule.
- **Tests.** `liveness_names_the_unreachable_phase_and_the_dead_end` in
  `audit/tests.rs` covers an unreachable phase, a spinning dead end and
  the same spin made live by a parking rule.
  `every_shipped_table_is_ordered_and_live` in `table_lints.rs` admits
  every shipped table.
- **Built: refused at load.** `Machine::from_table` refuses both
  findings, past the sweep budget too. `an_unreachable_phase_is_refused`
  and `a_dead_end_is_refused` in `policy_lint.rs` each carry the table
  that loads.

### Ruling 4: totality, and every ending named

- **Built, as a diagnostic.** `Machine::sweep` in `audit.rs` enumerates
  each group's axes and evaluates every valuation with the real
  `Machine::evaluate`. The axes are both flags; a counter at zero and at
  one below, at and one above each threshold; the six severities; and the
  closed `strategy` and `drift_in` vocabularies. The sweep is measured
  before it runs. A table past `SWEEP_BUDGET` (65,536 valuations) returns
  `AuditError::Budget`, which names the group where the budget was
  crossed, and nothing is evaluated. `brokkr compile` prints the sweep's
  size and every finding on stderr (`print_compiled` in
  `crates/brokkr-cli/src/verbs/setup.rs`); since the second slice the
  compiler has refused a hole and a table past the budget first.
- **Tests.** `the_sweep_walks_each_axis_at_and_around_its_thresholds`
  pins the domain size of every axis and the exact holes, and has a total
  counterpart.
  `the_sweep_is_measured_before_it_runs_and_refuses_past_its_budget`
  checks that a budget of exactly 47 passes `bundles/self` and 46 does
  not. A group of 92,160 valuations is refused before any is evaluated.
  `compile_and_show_print_the_resolved_result_and_its_provenance` in
  `recipes.rs` pins the sweep `brokkr compile` prints.
  `the_unruled_valuations_are_pinned_per_table` in `table_lints.rs` pins
  the counts below.
- **Built: the named ending (second slice).** `REVIEW-RESIDUAL-NONE`
  rules `review`/`residual` at `max_residual_severity_at_most: none`. It
  is written once in `recipes/fast`, as a park, and composition carries
  it to the 13 recipes that extend fast, directly or through `triage` and
  `panel-review`. `recipes/verify` and `recipes/preflight` carry their
  own parks, each with its own reason; preflight's is the one park
  `preflight_shape.rs` admits, since a preflight already parks a residual
  that omits its severity. The journal records that rule id where it
  recorded no ruling.
  `a_residual_rated_none_is_ruled_by_its_named_rule` in `table_lints.rs`
  checks every table.
- **Built: refused at compile (second slice).** `Machine::refuse_unruled`
  in `audit.rs` refuses the first unruled valuation
  (`Refusal::Totality`) and a table whose sweep would pass
  `SWEEP_BUDGET` (`Refusal::Unswept`), as `PolicyError::Refused`. The
  compiler in `crates/brokkr-runtime/src/bundle.rs` calls it after the
  seat lints, so a table that also breaks one of those is refused by the
  more specific lint first. It is not refused at load: the load also
  reads tables no run compiles, and a hole is a compile finding by the
  ruling. The two texts:
  - `bundle policy: malformed phase machine table: no rule rules (review,
    residual) at max_residual_severity=none, visits_implement=0; name it
    with a rule that parks it and says why (decision 0050, ruling 4)`,
    for `recipes/self` with the park narrowed to `visits_implement_gte:
    1` (`brokkr compile` exits 1; a composed recipe appends its chain,
    `(composed: self -> panel-review -> fast)`, and the refusal stays
    typed as `CompileError::ComposedPolicy`);
  - `malformed phase machine table: the policy sweep reaches 92160
    valuations at (review, residual), over its budget of 65536; the table
    was not swept, so it cannot be shown total (decision 0050, ruling 4)`.
  `NoRule`'s `Unmatched` and `Refused` stay for what a table cannot
  foresee: an absent or unreadable input, an unknown phase.
- **Tests.** `the_ordered_self_table_names_its_severity_none_valuation`
  and `the_sweep_is_measured_before_it_runs_and_refuses_past_its_budget`
  in `audit/tests.rs`; `recipes_self_without_its_named_park_is_refused`
  and `the_unruled_valuations_are_pinned_per_table` (every table at zero)
  in `table_lints.rs`;
  `an_overlay_that_shadows_is_refused_and_one_that_opens_a_hole_is_reported_on_the_flat_table`
  in `compose_tests.rs`, where the compiler refuses the composed hole.
- **Gap.** None.

### Ruling 5: stated properties

- **Built, under test.** `the_stated_properties_hold_on_every_shipped_table`
  and `security_hold_rules_a_hard_stop_from_every_step_of_every_shipped_sequence`
  in `crates/brokkr-runtime/tests/table_lints.rs` walk every bundle and
  every composed recipe.
  - **`clean` (group sweep):** per the 2026-09-29 addendum (item 9 below),
    both minimal plain valuations (`fixes_applied` absent/`false`/`true`)
    and every swept valuation of `(review, clean)` across all axes the group
    reads (including an absent setting for every seat-declarable axis such
    as `spec_defect` and `fixes_applied`) where `spec_defect` is absent or
    `false` rule to a phase from which a non-stop terminal is reachable.
    Only `spec_defect: true` valuations may park, and only under
    `REVIEW-CLEAN-SPEC-DEFECT-EXHAUSTED` in `recipes/gpt-flash`,
    `recipes/night-shift` and `recipes/triage`; the exact third-visit
    exhaustion boundary (`visits_specify: 3` parks under
    `REVIEW-CLEAN-SPEC-DEFECT-EXHAUSTED` on those three tables,
    `visits_specify: 2` advances) is pinned alongside the sweep.
  - **Non-security residual at or below `low` (group sweep):** across both
    minimal plain valuations (`max_residual_severity` in `{none, info, low}`,
    `has_security_residual: false`, `visits_implement: 1`, `fixes_applied`
    absent/`false`/`true`, with `strategy`, `spec_defect` and
    `visits_specify` absent) and every swept valuation of `(review, residual)`
    over all other axes the group reads (including an absent setting for
    every seat-declarable axis such as `spec_defect` and `fixes_applied`),
    no valuation stops: `info`/`low` with `spec_defect` absent or `false`
    rules a non-stop transition; `spec_defect: true` (for any of
    `none`/`info`/`low`) rules a non-stop transition (returning to `specify`
    under `REVIEW-SPEC-DEFECT` on `design`/`engine` when `visits_specify < 3`)
    or parks under `REVIEW-SPEC-DEFECT-EXHAUSTED` (on `design`/`engine` when
    `visits_specify >= 3`, with the exact `visits_specify: 3` vs `2`
    boundary pinned on `recipes/gpt-flash`, `recipes/night-shift` and
    `recipes/triage`); and `none` without an active `design`/`engine`
    `spec_defect: true` rule parks under `REVIEW-RESIDUAL-NONE` on v2 tables
    (also pinned for plain `none` in
    `a_residual_rated_none_is_ruled_by_its_named_rule`, while the v1
    heritage table routes `none` to `regression`). The local per-group axis
    mirror (`group_axes`) is held to core's `axes()` in
    `the_unruled_valuations_are_pinned_per_table` by summing its group sizes
    across every group of every shipped table against the pinned
    `audit.valuations`.
  - **`security-hold`:** every rule of `security-hold` in every table is
    `hard` to terminal `stop` with zero unruled valuations, and every step
    of every shipped sequence that can report `security-hold` compiles it
    in `ends_on` as a hard stop (landed with ruling 7). The heritage
    table's constitutional lint in
    `crates/brokkr-core/tests/differential.rs` stays unchanged.
- **Gap.** None. The properties live in `crates/brokkr-runtime/tests/table_lints.rs`
  beside the runtime composer (`brokkr-core` cannot depend on `brokkr-runtime`).

### Ruling 6: the fold's arms are total

- **Today.** `apply` in `crates/brokkr-core/src/fold.rs` matches on the
  event type, and within each arm on the cursor. There are 15 event types
  and 9 cursor states. Six wildcard arms (`fold.rs` lines 351, 369, 406,
  416, 438 and 462) refuse as `OutOfPlace` or `AfterTerminal`. They fail
  closed, but no table states them. `the_mid_flight_arm_refuses_everything_it_is_not`
  and `open_effect_guards_refuse_foreign_effects_in_the_same_cursor_shape`
  in `crates/brokkr-core/src/fold/tests.rs` cover parts of the relation.
  The recorded journal
  `fixtures/journals/tui-graph-the-selection-box-gets-80f98deb.ndjson`
  exists.
- **Gap, as audited.** There is no transition table and no test that
  enumerates all 135 pairs. Writing the table so that it restates today's
  arms adds no refusal, so it needs no ruling. It moves `fold.rs`, which
  is outside this story's files, and is a follow-up.
- **Built (third slice).** `row` in `crates/brokkr-core/src/fold/relation.rs`
  is the relation: one row per event type, one column per position, and
  each cell names the transition the event takes there
  (`Arm::Moves(Transition)`), `Arm::OutOfPlace`, `Arm::Annotates` or
  `Arm::AfterTerminal`. The match names every event type and each row is
  typed by the position count, so a new event type or cursor state does
  not compile until its row and column are written. `apply` reads the
  cell before anything else, and has no arm that places an event by a
  wildcard; an arm it admits still checks the phase or effect the event
  names against the one the cursor holds, as before. The table restates
  the arms as they were: it adds no refusal and admits nothing new.
- **Re-measured.** The fold reads a terminal status before the cursor, so
  the relation has ten positions: the nine cursor states, with `Idle`
  read as parked, and `Terminal`. That is 15 × 10 = 150 pairs: 57
  transitions, 78 out of place, 2 annotations (`operator/commanded` and
  `operator/rejected` on a terminal run) and 13 after terminal.
- **Tests.** `the_relation_answers_every_pair_and_the_fold_answers_by_it`
  in `crates/brokkr-core/src/fold/tests.rs` states the transitions and
  where each is taken, checks every one of the 150 cells against them,
  applies a well-formed event at every pair and checks the exact answer,
  and pins the tally. `a_malformed_event_out_of_place_is_refused_for_its_payload_first`
  pins that an event both malformed and out of place is refused for the
  field it names its target by, as the arms always read it.
  `the_committed_fixture_journal_folds_exactly_as_it_did` in
  `crates/brokkr-core/tests/fold_test.rs` still folds the recorded
  journal, and every prefix of each journal under `fixtures/journals/`
  folds to the same `format!("{:?}")` bytes before and after the change.
- **Gap.** None.

### Ruling 7: the sequence's endings are compiled

- **Built (2026-10-30, #429).** The compiler derives every non-final
  step's `ends_on` — the seat's words no later step can emit, plus the
  words whose every arm in the phase's composed table is `hard` and goes
  to a phase that stops the run (`stops_run`: the terminal `stop`, the
  engine's own test; a `stop` that is not terminal ends nothing) — and
  holds it on the compiled `SequenceStep`. The executor in
  `crates/brokkr-runtime/src/engine/sequence.rs` reads that set and
  compares no vocabularies at run time; a hard word ends the sequence
  wherever a step reports it, so a panel's `security-hold` no longer
  waits on the chief. Compile refuses a table arm for the sequence's
  phase whose word no reachable step can emit, naming the rule and the
  word; the reachable set is the final step's results plus every non-final
  step's compiled `ends_on`, walked only until a step every result of
  which ends the sequence, so a dead step's word and a middle step's
  checkpoint-only word do not smuggle an arm past it. Every shipped recipe
  still compiles, so no
  exemption was needed. An early ending is appended under the same
  seat-record fence as a final step's result: a hard word whose object the
  fence refuses fails the attempt naming its step and parks the exhausted
  run, rather than escaping as an engine error. `ends_on`
  is derived, never serialized: `Bundle::compile` is the resume path, so
  a manifest written before the ruling recompiles to the same set.
  `run-manifest.v14`'s sequence `step` gained nothing.
- **Enforcement binding.** `crates/brokkr-runtime/src/bundle/sequence.rs`
  (`stamp_endings`, `hard_results`, `refuse_unreachable` over the final
  results plus the compiled endings of the steps the sequence can reach)
  and
  `crates/brokkr-runtime/src/engine/sequence.rs` (`ends_sequence`,
  `end_sequence_on`);
  `crates/brokkr-runtime/src/bundle/sequence_tests.rs` (parity with the
  old run-time rule plus the hard words over every shipped sequence, the
  derived-not-serialized recompile, the unreachable arm with a valid
  counterpart, a middle step's checkpoint-only word still refused, a hard
  arm that does not stop, and a dead later step's word);
  `crates/brokkr-runtime/tests/crucible_review_sequence.rs`
  (the panel's `security-hold` ends the effect at `security-hold` and the
  run stops; a non-hard `residual` the chief can also emit does not; a
  hard arm that advances does not skip the final step; an ordinary
  compiled ending names its step and why; a
  refused early ending fails and parks; a stored manifest without endings
  resumes to the derived set);
  `crates/brokkr-runtime/tests/table_lints.rs` (ruling 5's sequence leg
  over every composed recipe). The chief's charter floor remains as
  prose, no longer the only defence.

## Measured valuation counts

Measured on `main` (`cba2d38045`) by `brokkr library compile --bundle <table>`
and pinned in `crates/brokkr-runtime/tests/table_lints.rs` through
`Machine::audit_with`. The frozen heritage table is not a bundle; its
count comes from `table_lints.rs`. Compared to the 2026-10-10 second
slice (19 tables, 3,825 valuations), `recipes/brokkr-fast` joined the
library and decision 0092's `IMPL-BLOCKED-ENVIRONMENT` added one
valuation to each `fast`-shaped table. Before the second slice, the
Unruled column read 4 for each `fast`-shaped table, 128 for `gpt-flash`,
`night-shift` and `triage`, and 428 in all.

| Table | Groups | Valuations | Unruled | Other findings |
|---|---|---|---|---|
| `policy/phase-machine.json` | — | 57 | 0 | presence: `REVIEW-CLEAN-UNVERIFIED`, `REVIEW-RESIDUAL-OK` |
| `recipes/brokkr-fast` | 10 | 47 | 0 | — |
| `recipes/fast` | 10 | 47 | 0 | — |
| `recipes/gpt-flash` | 29 | 1,073 | 0 | — |
| `recipes/landing` | 12 | 49 | 0 | — |
| `recipes/night-shift` | 29 | 1,073 | 0 | — |
| `recipes/node` | 10 | 47 | 0 | — |
| `recipes/panel-review` | 11 | 48 | 0 | — |
| `recipes/preflight` | 5 | 16 | 0 | — |
| `recipes/release` | 10 | 47 | 0 | — |
| `recipes/research` | 5 | 5 | 0 | — |
| `recipes/research-dsh` | 5 | 5 | 0 | — |
| `recipes/review-first` | 10 | 47 | 0 | — |
| `recipes/self` | 11 | 48 | 0 | — |
| `recipes/standby` | 10 | 47 | 0 | — |
| `recipes/triage` | 29 | 1,073 | 0 | — |
| `recipes/verify` | 5 | 16 | 0 | — |
| `recipes/wager-harness` | 10 | 47 | 0 | — |
| `recipes/wager-harness-dsh` | 10 | 47 | 0 | — |
| `recipes/wager-harness-muse` | 10 | 47 | 0 | — |
| **20 tables** | | **3,886** | **0** | |

Every unruled valuation the first audit found had one shape: a
`residual` verdict at `max_residual_severity` `none`. The largest table
sweeps 1,073 valuations, 1.6% of the budget. No shipped table has an
order or liveness finding.

## The operator's ruling

On 2026-09-29 the operator accepted decision 0050 whole and took every
recommendation below: item 2's semantic definition with absence outside
the domain, item 5's named park before the totality refusal, and item
9's plain verdict. The list stays as it was put to the operator.

1. **Accept decision 0050**, whole or by ruling. The rest of this list
   assumes the ruling it names is accepted.
2. **Order (ruling 2): refuse a dead rule in `Machine::from_table`.**
   The rule is any of `Finding::Shadowed`, `Finding::Covered` or
   `Finding::Unsatisfiable`, raised as a `PolicyError` that names the dead
   rule and the rules it sits behind. Today it refuses no shipped table.
   It would refuse the exchanged `bundles/self`, any overlay that
   prepends a subsuming rule, and a vacuous or partitioning arm ahead of
   a hard rule. The decision words ruling 2 condition by condition, and
   that wording misses the last shape. *Recommendation: enable on the
   semantic definition (a rule that rules no valuation of its group's
   domain is dead), and amend the decision's wording to match.* Enabling
   the condition-wise wording alone would ship a refusal with a known
   fail-open shape. Nothing shipped moves either way. The semantic
   definition must also say whether an absent input is in the domain.
   Today's sweep leaves it out, so a fallback behind arms that partition
   a flag is reported dead although it fires when a seat omits the flag.
   Refusing it would refuse a valid defensive park. *Recommendation:
   absence is outside the domain, because presence (item 4) covers it;
   the refusal says the rule fires on no present valuation.*
3. **Liveness (ruling 3): refuse an unreachable phase or a dead end in
   `Machine::from_table`.** Today it refuses no shipped table.
   *Recommendation: enable.*
4. **Presence (ruling 1): refuse `Finding::Unread` in a v2 table.** Today
   it refuses no v2 table. The v1 tables (the frozen heritage table,
   `bundles/verify`, `recipes/preflight`) load as before.
   *Recommendation: enable for v2 now.* Then, in their own slice, move
   `bundles/verify` and `recipes/preflight` to v2 with `REVIEW-RESIDUAL-OK`
   reading `has_security_residual: false` and
   `max_residual_severity_above: none`. Their policy digests and witness
   pins move with that slice.
5. **Totality (ruling 4): refuse an unruled valuation at compile.**
   Today it would refuse 14 of the 19 tables (428 valuations), every one
   of them the `residual`/`none` shape. *Recommendation: first rule the
   named park for that valuation* (its id, reason and position), add it
   to each delivery table and re-pin the witnesses the digests move.
   Then enable the refusal.
6. **The budget.** Today a table over `SWEEP_BUDGET` is reported and
   compiles. *Recommendation: refuse it once totality is enabled.* A
   table that cannot be swept cannot be shown total.
7. **The sequence (ruling 7): end a sequence on a hard word from any
   step, compile `ends_on`, and refuse an unreachable arm.** This is new
   transition semantics in the engine. *Recommendation: accept, and
   build it after #288 slice B, with the `bundle.rs` parser change after
   #226 and #349.*
8. **The self-loop reading under ruling 1.** A rule whose next phase is
   its own phase returns. *Recommendation: confirm.*
9. **The clean property's domain (ruling 5).** The ruling says "a clean
   verdict rules to a phase from which a non-stop terminal is reachable".
   If that ranges over every valuation of the `review`/`clean` group,
   `recipes/triage`, `recipes/gpt-flash` and `recipes/night-shift` break
   it today: `REVIEW-CLEAN-SPEC-DEFECT-EXHAUSTED` parks a clean verdict
   whose specification stayed defective after three visits. If it ranges
   over the plain verdict, every shipped table holds it.
   *Recommendation: the plain verdict, and amend the ruling to say so.*
   The park is the operator's to take by design, and a clean verdict that
   carries a spec defect is a return, not a clean result.
