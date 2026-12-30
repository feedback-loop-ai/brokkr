# 0194 — Commission specification and approval

Status: proposed
Date: 2026-12-27
Built: built

## Context

A commission carries intent and constraints. Triage sends routine classes
straight to implementation, so the operator must supply any specification
those classes need. A separate approval seat would spend another model turn
and would need its own binding to the artifacts. The existing approval gate
already binds a clean Git candidate, including the specification committed
by the chief architect.

## Rulings

1. **Depth follows the class.** Commission extends triage. Every delivery
   class starts with specify and the dialect validator. Chores can proceed
   after validation. Features also need a clear clarification verdict.
   Design and engine retain the full council, task breakdown and analysis.
   Escalation parks. The shared implementer reads the specification named
   by the run, including on the short routes.

   Enforcement binding — `recipes/commission/policy.json` and the inherited
   specify sequence, exercised by `commission_routes_every_class_through_specification_and_approval`.
   Reading the named artifacts is a charter instruction in
   `agents/charters/implementer.md`.

2. **Approval precedes every implement attempt.** One medium-risk
   gate-clearance grant under decision 0147 covers the current commit and
   tree, run, bundle and policy. The candidate includes the committed spec.
   Each retry or return requires a fresh grant. The existing seat accounting
   includes the cost of each specifying visit.

   Enforcement binding — `recipes/commission/bundle.json`, the approval
   gate in `crates/brokkr-runtime/src/engine/approval.rs` and the
   `approval_gate` integration suite. The witness suite validates the pinned
   section against `run-manifest.v16.schema.json` under decision 0147.

3. **Review checks the specification in every class.** Chores and
   features use correctness, security and spec compliance reviewers.
   Design and engine inherit their panels and chiefs.
   A clean or residual verdict carrying `spec_defect` returns to specify
   below three visits and parks at three. A security hold stops
   every class under `REVIEW-SECURITY-HOLD`.

   Enforcement binding — the review case and rule overrides in
   `recipes/commission/`, exercised by
   `commission_review_checks_the_spec_and_bounds_its_return`.

## Consequences

The operator can inspect the committed artifacts and the journal's seat costs
before authorizing implementation. The full tree binding also covers code
already present on a returned visit. Commission inherits triage's boxed
dialect requirements. Its short routes trade a separate design and task
breakdown for a smaller specification round.

## Addendum — 2026-12-28, proposed

The chore panel needs the same security gate as the feature panel.
Correctness and spec compliance each admit only `clean` and `residual`.
The `review-security` member can issue `security-hold` and the panel carries
that verdict to the inherited hard stop. The review test above checks the
member and the stop for every selected case.

The dialect supplies task and archive instructions together for implement.
On routes that skip tasks, the implementer takes the approved requirements
directly from the named change. A returned visit reopens an archived change
with `git mv` before amendments. The dialect's archive operation, where
supported, still runs last. The binding is `agents/charters/implementer.md`,
exercised by `commission_short_routes_implement_the_named_change_without_a_task_breakdown`.
