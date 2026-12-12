# 0147 — Digest-bound, single-use operator approval records

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-08
Built: built

## Context

Decision [0122](0122-what-is-judged-and-shipped-is-what-verification-passed.md)
binds what is reviewed and shipped to the exact clean Git commit and tree
that verification passed. Research note
[0014](../research/0014-progressive-risk-vesting.md) further distinguishes
sandbox exploration from capability activation across an irreversible-action
boundary, where authority must be granted sparingly and conditioned on the
exact state being activated rather than carried across mutations.

Before this decision, an operator could retry or stop a parked run, but
Brokkr had no first-class, digest-bound, single-use approval record in its
append-only journal. A manual sign-off lived only in prose, could not be
automatically invalidated when the candidate commit, tree, bundle, or policy
moved, could not enforce distinct-approver quorums, and could not be consumed
exactly once before an irreversible phase executes.

This decision introduces pure digest-bound approval records in `brokkr-core`,
an additive `event_schema: 1` journal encoding, opt-in per-phase risk-tier
approval gates in `brokkr-runtime`, local CLI verbs under `brokkr runs operator`
(and the moved alias `brokkr operator`), and one pure derivation in
`brokkr-view` painted by `brokkr runs inspect`.

## Proposed rulings

1. **Pure approval domain and fold (`brokkr-core::approval`).**
   - Strictly pure (decision [0003](0003-native-rust-runtime.md),
     decision [0071](0071-the-architectural-principles.md) ruling 1): zero I/O and
     zero wall-clock reads; callers supply `now` explicitly as RFC 3339.
   - Closed value types: `ApprovalId` (`1..=128` ASCII `[A-Za-z0-9][A-Za-z0-9._-]*`),
     `ApprovalAction` (`ship | gate-clearance | capability-activation`),
     `RiskTier` (`low | medium | high`), `ApproverIdentity` (forbidding
     leading/trailing whitespace and normalizing distinct-approver quorum
     canonically by ASCII-lowercased `approver_id`), and `ApprovalScope`
     pinning `run_id`, `action`, `candidate_commit`, `candidate_tree`,
     `bundle_digest`, `policy_digest`, and `risk_tier`.
   - Local `--approver` / `$USER` strings provide audit attribution and
     unauthenticated local distinctness; cryptographic signer verification via
     an external verification layer (for example Handfest) is a follow-up layer.
   - `ApprovalLedger` folds `ApprovalRecord` (`Grant`, `Reject`, `Revoke`,
     `Consume`) deterministically and fails closed with typed
     `ApprovalRefusal` variants on: duplicate `approval_id`, consuming an
     already-consumed `approval_id` (single-use), consuming or revoking a
     revoked/rejected/unknown `approval_id`, consuming a grant whose scope has
     been explicitly rejected, any single-field mismatch on `ApprovalScope`,
     expiry at `now >= expires_at`, explicit scope rejection, zero quorum, and
     insufficient canonically distinct `approver_id`s (never double-counting
     one approver across case variants).

   **Enforcement binding:** `crates/brokkr-core/src/approval.rs` (`types.rs`,
   `record.rs`, `ledger.rs`, `error.rs`) and mutation-killing tests in
   `crates/brokkr-core/src/approval/tests.rs`.

2. **Additive `event_schema: 1` journal seam and byte-identical non-adopters.**
   - Approval records are journaled as `operator/commanded` events with
     reserved command word `"approval"` (`APPROVAL_COMMAND`) and a tagged
     `ApprovalRecord` in `args`. `"approval"` is registered in
     `brokkr_core::fold::annotation` so the remote bridge refuses it and
     valid records on terminal runs remain lawful annotations while empty-args
     bridge attempts remain late words.
   - `event-envelope/v1`, `EventType`, `fold`'s transition relation, and
     non-adopting journals stay unchanged.
   - Under decision [0082](0082-a-contract-version-has-a-lifecycle.md) ruling 1, new schema
     files (`contracts/operator-approval.v1.schema.json` and
     `contracts/run-manifest.v16.schema.json`) are not minted while this
     decision is `proposed`; they will be minted beside existing contracts
     once the operator accepts this decision.

   **Enforcement binding:** `crates/brokkr-core/src/fold/annotation.rs` and
   `crates/brokkr-core/src/approval/record.rs`.

3. **Opt-in recipe approval gates and pre-execution consumption.**
   - A recipe bundle may declare an optional top-level `"approvals"` map in
     `bundle.json` from non-terminal phase name to `{ action, risk_tier,
     required_approvals }` (`required_approvals >= 1`). The compiler applies
     the consumption record's phase-name rules to standalone and flattened
     names, including the byte limit, edge whitespace and control characters.
     Flattening a multi-stage chain carries every stage's gates under their
     stage-prefixed phase names (`<stage>__<phase>`) and pins them in the
     flattened manifest. Non-adopting bundles and chains omit `"approvals"`
     from `manifest` completely and keep their manifest digest 100%
     byte-identical. Adopting bundles pin
     `manifest["approvals"] = { policy_digest, gates }`.
   - Before starting any driver attempt for a gated phase — including retries
     following a provider cooldown (`Engine::execute_effect` ->
     `Engine::run_gated_attempt` -> `Engine::enforce_approval_gate`) — the
     engine reads the live clean Git candidate, derives the exact
     `ApprovalScope`, folds `ApprovalLedger`, and evaluates quorum at the
     engine clock. It parses the approval policy once from the opening
     `run/started` manifest and refuses dispatch if that section is malformed,
     including when a different phase's gate is malformed. Ship and protected
     phases reuse decision 0122's verified-candidate check, including docs-only
     deltas, when their sibling `verify` ran. A gated `verify` binds the
     current clean candidate before snapshotting. With `snapshot: true`,
     commit the candidate before asking for approval. If snapshotting changes
     the commit or tree, the handoff check refuses the launch.
   - If the candidate or quorum check fails, the engine starts no driver
     and parks
     (`Status::AwaitingOperator`) with `ParkCause::Ruled` and structured
     `evidence.approval_gate` (or typed `evidence.approval_gate_problem` for
     pre-quorum worktree/witness failures) citing the exact expected digests.
     If quorum succeeds, the engine appends all selected `Consume` records
     atomically in one fenced transaction (`Store::append_envelopes_if_head`)
     before launching the seat attempt; every attempt of a gated phase consumes
     its quorum, so any retry requires a fresh approval.
   - After worktree admission and provisioning, before spawning the driver
     subprocess (`Engine::verify_approved_target_before_launch`), the engine
     re-verifies that the worktree is still clean and at the consumed target
     commit/tree OID, reading both before and after Git status. If a
     concurrent writer moved HEAD or dirtied the checkout in that window,
     the engine refuses launch and settles the attempt as
     `effect/indeterminate` and parks with typed `handoff-candidate-drift`
     evidence naming the verified commit/tree OIDs. On a mutable local Git
     checkout, an external host process writing to the worktree *after* the
     driver process has already spawned lies outside the engine's OS process
     boundary; isolating that post-spawn window requires an immutable/read-only
     checkout or external VCS signing enforcement.

   **Enforcement binding:** `crates/brokkr-runtime/src/bundle/approval.rs`,
   `crates/brokkr-runtime/src/bundle/chain/flatten.rs`,
   `crates/brokkr-runtime/src/bundle/compose.rs` (`ROOT_KEYS`),
   `crates/brokkr-runtime/src/engine/approval.rs`,
   `crates/brokkr-runtime/src/engine/cursor.rs`,
   `crates/brokkr-runtime/src/engine/dispatch.rs`, and
   `crates/brokkr-runtime/tests/approval_gate.rs`.

4. **Local CLI verbs and unified view surfacing.**
   - `brokkr runs operator approve` and `brokkr runs operator reject` (and
     their moved alias `brokkr operator approve|reject`) perform fenced writes
     (decision [0029](0029-fenced-append.md)) after
     reading the run's pinned manifest and latest journaled candidate,
     failing closed without writing if the asserted digests disagree with
     the journal or if `--expires-at` is already expired. Before a gate's
     first park, omitted `--action` or `--risk-tier` consult the pinned
     manifest gates and refuse ambiguity. `reject` without `--approval-id`
     records a scope rejection and refuses explicit `--action` or
     `--risk-tier` that disagree with the parked scope. With
     `--approval-id`, it revokes that grant after checking supplied scope
     assertions against the grant. It checks supplied `--commit` and
     `--tree` against the current candidate as well when the journal has one.
   - `brokkr-view` derives `RunView.approvals` (`ApprovalsView`, containing
     `entries` and any typed ledger fold `error`, omitted when empty) and
     approval trail rows once at an explicit caller-supplied clock; `brokkr
     runs inspect` paints the derived lines and any ledger error without
     re-deriving approval state.

   **Enforcement binding:** `crates/brokkr-runtime/src/engine/operator/approval.rs`,
   `crates/brokkr-cli/src/cli_args/approval.rs`,
   `crates/brokkr-cli/src/verbs/approval.rs`,
   `crates/brokkr-view/src/approvals.rs`,
   `crates/brokkr-view/src/operator_trail.rs`,
   `crates/brokkr-cli/src/render/inspect.rs`, and
   `crates/brokkr-cli/tests/approvals.rs`.

## Consequences

- Recipes that do not declare `"approvals"` keep byte-identical manifests,
  digests, journals, and view output.
- Recipes that opt into `"approvals"` cannot execute gated phases (such as
  `ship`) over unapproved, revoked, expired, already-consumed, dirty, or
  mutated candidates.
- Once accepted, `contracts/operator-approval.v1.schema.json` and
  `contracts/run-manifest.v16.schema.json` can be minted beside existing
  contracts and pinned in `frozen_contracts/digests.rs`.

## Alternatives

- **Check approval only at `Engine::decide` after the seat runs.** Rejected:
  `ship`'s side effects execute during `ExecuteEffect`, so a post-seat gate
  would allow unapproved irreversible actions.
- **Mint new `EventType` variants for approvals.** Rejected: `EventType` is
  frozen at `event_schema: 1`; additive `operator/commanded` annotations match
  decisions 0047, 0064, and 0108 with zero breaking fold change.
