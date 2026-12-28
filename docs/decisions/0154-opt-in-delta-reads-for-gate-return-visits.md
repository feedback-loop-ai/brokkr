# 0154 — Opt-in delta reads for gate return visits (Slice 1)

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-08

Built: built
Amends: 0109

## Context

Decision 0109 established the finding key, covered head record, and
architectural design for opt-in delta gate reads. For issue #1088, after a gate
phase has settled a clean full read of a delivery, a later return visit reads
only the exact commit-to-commit delta since the last settled read head plus
standing findings, unless an explicit whole-read trigger fires. Slice 1
delivers an incremental opt-in slice on top of 0109a: seat-level opt-in policy,
pure `brokkr-core` planning and `gate-read/v1` journal provenance, hardened
runtime Git diff observation and complete non-truncated symlink-refusing patch
delivery, multi-stage chain scoping (#1585), and separated `full` vs `delta`
analytics and `runs inspect` readouts.

### Amendments and remaining departures relative to 0109

This proposal amends accepted decision 0109 for Slice 1 in the following
explicit ways (enumerated by ruling number) while preserving 0109's core safety
invariants:

- **Ruling 5 (carry / follow-up semantics):** 0109 ruling 5 defines hunk-level
  inside/outside delta placement, hunk locator translation, and engine-carried
  `follow_ups`. Slice 1 delivers prior `standing_findings` to the delta
  reviewer without hunk-level reclassification, locator translation, or
  automatic `follow_ups` carrying, deferring Ruling 5 carry semantics to a
  follow-up slice (built in Slice 2 (#1088)).
- **Ruling 6 (prior-visit rule):** 0109 ruling 6 requires `clean_prior` to
  force a whole read when `findings` and `follow_ups` are both empty, and
  `unkeyed_result` for prior verdicts without `covered`. Slice 1 keys return
  visits on any prior settled gate verdict for the phase carrying a valid
  commit head (`missing_prior_head` when absent), deferring `clean_prior` and
  `unkeyed_result` split enforcement to a follow-up slice (built in Slice 2 (#1088)).
- **Ruling 7 (`covered` and prior `worktree_dirty`):** 0109 ruling 7 requires
  `covered.dirty` on every code gate and `artifacts` covering on spec gates,
  forcing `worktree_dirty` whenever either the prior visit or current visit saw
  a dirty tree. Slice 1 measures actual worktree cleanliness on every opting
  gate visit (including `first_visit`), records `worktree_dirty` on
  `gate_read` (`full`) and stamps true measured `covered.dirty` on opting gate
  verdicts, forcing `full(worktree_dirty)` when either the prior visit or
  current visit observed a dirty tree. Non-opting seats retain the legacy
  `covered.dirty: true` stamp until full tree-check rollout, and spec-gate
  `artifacts` covering is deferred to a follow-up slice.
- **Ruling 8 (`gate-read/v1` journal provenance, `read_digest`, and patch
  materialization):** 0109 ruling 8 placed an inline journaled `read` payload
  pinned by `read_digest` alongside separate `taken` and `shadow` fields.
  Slice 1 journals the compact `gate_read` provenance record under
  `contracts/gate-read.v1.schema.json` (omitting `read_digest`, `shadow`, and
  inline diff text from the journal) and materializes the complete
  non-truncated (`<= 256 KiB`) text patch at
  `<run_local>/gate-reads/<effect_id>.patch` for the first request and
  `<run_local>/gate-reads/<effect_id>-<request_seq>.patch` for a deduplicated
  retry. Both names rebuild from the request journal. Dispatch opens every
  directory component inside the repository root, or below an external
  `run_local`'s parent, without following symlinks; the host-owned ancestors
  above that anchor (such as macOS `/tmp`) are followed. Whether the patch
  lies inside the repository is decided by directory identity, not by how
  the root is spelled. Dispatch then writes and syncs a unique
  staging file, and atomically renames it without replacing the destination.
  It only reuses a regular single-link file with matching bytes. Dispatch
  and resume check the planned HEAD and clean worktree against the armed
  effect span, post-snapshot re-arm, and sequence gate steps.
- **Ruling 9 (Git observation, ancestry depth, and worktree vs verified-object
  scratch isolation):** Slice 1 strictly preserves 0109 ruling 9's refusal to
  filter diffs against mutable branch refs (`origin/HEAD`, `origin/main`,
  `refs/heads/main`, `master`), enforces complete non-truncated text diffs
  (`delta_bytes_gt` over 256 KiB and `delta_incomplete` on binary or
  `.gitattributes` `-diff` non-text files), detects `assume-unchanged` and
  `skip-worktree` index flags, and forces submodule gitlink visibility
  (`diff.ignoreSubmodules=none`). Remaining Slice 1 departures from ruling 9
  deferred to a follow-up slice:
  1. Ancestry is checked via `git merge-base --is-ancestor` rather than a
     1,000-commit verified parent walk over hashed commit objects
     (built in Slice 2 (#1088)).
  2. Git diffs and cleanliness checks run directly in the operated worktree
     with hardened configuration (`core.hooksPath=/dev/null`,
     `core.fsmonitor=false`, `core.useBuiltinFSMonitor=false`,
     `core.useReplaceRefs=false`, `core.attributesFile=/dev/null`,
     `diff.ignoreSubmodules=none`, `diff.submodule=short`, `--no-ext-diff`,
     `--no-textconv`, `--no-renames`, `--literal-pathspecs`) rather than in
     isolated verified-object scratches with per-object SHA-1dc verification
     and full clean-filter worktree isolation.
- **Ruling 10 (opt-in policy home, glob grammar, first-trigger vs all-triggers,
  and trigger names):** 0109 ruling 10 placed per-site `reads` policies in a
  new `forge.phase-machine/v3` table with `*`, `**`, and `?` globs and an
  all-triggers list. Slice 1 introduces opt-in seat-level
  `seats.<phase>.gate_read` (`mode`, `delta_files_gt`, `delta_touches`) without
  minting `forge.phase-machine/v3`, extends `DeltaGlob` with closed `[...]`
  character classes, records the single highest-precedence whole-read `trigger`
  rather than all firing triggers, and uses Slice 1 trigger names
  (`missing_prior_head` and `unreadable_git` instead of 0109's `unkeyed_result`
  and `read_failed`, alongside shared `first_visit`, `ancestor_lost`,
  `worktree_dirty`, `delta_files_gt`, `delta_touches`, `delta_bytes_gt`, and
  `delta_incomplete`).
- **Ruling 11 (security-class seats always whole-read):** Slice 1 refuses
  delta on any seat, sequence step, or panel member whose declared `results`
  admits `security-hold`, and any sole `review` gate seat. Ruling 11's first
  criterion, an agent declaring `security: true`, is deferred. The agent
  schema rejects `security` as an unknown field, so an agent cannot use it to
  declare its class in this slice (built in Slice 2 (#1088)).
- **Snapshot ordering:** With `snapshot: true` and `gate_read: { "mode": "delta" }`,
  the engine plans the read at `effect/requested`. The dispatch-time
  `snapshot::run` happens later. When implementers leave changes uncommitted,
  planning sees a dirty tree and the visit stays a full read after snapshot
  commits those changes.

## Rulings

1. **Opt-in `gate_read` seat policy (`brokkr-core` + `brokkr-runtime`).**
   An all-gate seat (`GateAssessment::AllGate`) may declare `"gate_read"` as a
   closed object (`deny_unknown_fields`) with `"mode": "delta"` or
   `"mode": "full"`. Declaring `gate_read` on any work seat (or any seat
   containing a work site) is refused at bundle compile time with typed
   `CompileError::GateRead(GateReadCompileError::NotGateSeat { .. })`.
   Declaring `"mode": "delta"` on any security-class seat (any seat, step, or
   panel member admitting `security-hold`, or a sole `review` gate seat; 0109
   ruling 11) is refused at compile time with
   `CompileError::GateRead(GateReadCompileError::SecurityClassSeat { .. })`.
   Under `"mode": "delta"`, the seat may declare `"delta_files_gt"` (integer
   `>= 1`) and `"delta_touches"` (array of repository-relative globs validated
   at compile time by `brokkr_core::gate_read::DeltaGlob`; invalid syntax,
   absolute paths, `..` traversal, backslashes, NUL bytes, malformed `**`, and
   unclosed/empty/reversed `[...]` character classes fail closed at compile
   time). Under `"mode": "full"`, declaring `delta_files_gt` or
   `delta_touches` (including an empty `delta_touches: []` or explicit `null`)
   is refused. Non-adopting recipes omit `"gate_read"` and keep 100%
   byte-identical compiled manifests and digests.

2. **Pure `brokkr-core` decision, shared `GateReadInput`, and `gate-read/v1` journal provenance.**
   `brokkr_core::gate_read::plan_gate_read` computes a deterministic
   `GateReadPlan` (`Full { trigger, since_head, current_head, worktree_dirty }`
   vs `Delta { since_head, current_head, changed_files, changed_files_total,
   standing_findings }`) purely from the stage-scoped prior settled verdict
   folded from the journal (`prior_verdict`, carrying prior `worktree_dirty`
   from both `gate_read` and `covered.dirty`) and the `GitDiffObservation`
   supplied by `brokkr-runtime` (decision 0071 ruling 1). Whole-read triggers
   follow the closed fail-closed precedence order: `first_visit`,
   `missing_prior_head`, `unreadable_git`, `ancestor_lost`, `worktree_dirty`
   (current or prior visit dirty), `delta_touches`, `delta_files_gt` (`>`
   strictly greater than `N`), `delta_incomplete` (binary or `-diff` non-text
   files), `delta_bytes_gt` (generated diff exceeds 256 KiB). At
   `effect/requested`, the engine records the compact `GateReadRecord` in the
   optional additive `gate_read` payload field under
   `contracts/gate-read.v1.schema.json` (minted under accepted decision 0109
   ruling 8, legal at `event_schema: 1`, absent on non-adopting runs, never
   read by `fold`; explicit JSON `null` on optional fields is rejected).
   Execution, carry, and recovery reconstruct `GateReadPlan` purely from the
   latest `effect/requested` for `effect_id` without re-running Git so
   `input_digest` always matches, failing closed if the journaled record is
   malformed. `brokkr-core` owns the single typed `GateReadInput` struct shared
   by `brokkr-runtime` and `brokkr-drivers` (decision 0071 rulings 3 and 5).

3. **Hardened runtime Git observation, symlink-refusing complete patches, dispatch freshness, and stage scoping.**
   `brokkr-runtime` runs hardened Git commands (reusing `apply_git_hardening`:
   `-c core.hooksPath=/dev/null`, `-c core.fsmonitor=false`,
   `-c core.useBuiltinFSMonitor=false`, `-c core.useReplaceRefs=false`, plus
   `-c core.attributesFile=/dev/null`, `-c diff.ignoreSubmodules=none`,
   `-c diff.submodule=short`, `--ignore-submodules=none`, `--literal-pathspecs`,
   `--no-ext-diff`, `--no-textconv`, `--no-renames`) to read `HEAD` and
   measure worktree cleanliness on every gate visit, including `first_visit`.
   `status --porcelain=v1 -z --untracked-files=no` reports tracked changes,
   `ls-files -v --stage -z` exposes `assume-unchanged` and `skip-worktree`,
   and `ls-files --others --exclude-per-directory=.gitignore` reports
   untracked paths. Only the operated worktree's root `.forge/` gets the
   engine's untracked-path exemption. Worktree inspection uses snapshot's
   filter preflight before status, including for populated submodules.
   The observer verifies ancestry (`merge-base --is-ancestor`), reads
   NUL-delimited `--numstat` entries, and streams at most 256 KiB plus one byte
   of `--stat --patch` output for the exact range `since_head..HEAD` with no
   mutable-ref base filtering. Any diff over 256 KiB (`delta_bytes_gt`) or
   containing binary/`-diff` non-text differences (`delta_incomplete`) forces a
   full read rather than truncating a delta patch. In multi-stage chains
   (#1585), prior verdicts are keyed strictly by the stage-scoped flattened
   phase name so stage A's reviewed head never leaks into stage B. At dispatch
   time (including resume), a `Delta` plan enforces `plan.current_head == live
   HEAD` and a clean worktree for the armed effect span, post-snapshot
   `verify` re-arm, and sequence gate steps. A moved HEAD or dirty worktree
   stops dispatch with `EffectIndeterminate`. On `Delta`, the engine
   materializes the complete patch at the request-scoped path described in
   the Ruling 8 amendment and projects typed `GateReadInput` into the seat,
   panel member, and sequence step inputs. `brokkr-drivers`
   renders a `## Gate read` prompt section with newlines and control characters
   escaped (adding zero bytes when absent, failing closed with
   `StartRefusal::InvalidGateRead` if malformed).

4. **Separated `full` vs `delta` readouts (`brokkr-view` + `brokkr-cli`).**
   `brokkr_view::gate_reads` derives per-participant `GateReadCell` and
   separated `full` vs `delta` counts, typed `WholeReadTrigger` counts, reported
   USD costs, and metered token totals once, attributed to the request that
   started each attempt, by reusing `brokkr_core::summary::sites`
   (decision 0071 ruling 7), exposed on `RunView` (`brokkr runs inspect`) and
   `Analytics` (`brokkr stats analytics`, across both whole-read and migrated
   SQLite row sources via window-scoped `Store::gate_read_run_ids`). Both fields
   omit serialization when absent so non-adopting runs and existing goldens
   remain byte-identical.

## Consequences

- Existing non-adopting recipes, manifests, prompts, journals, and view goldens
  stay 100% byte-identical.
- Opting non-security gate phases bound return-visit reads to complete,
  non-truncated `since_head..HEAD` text diffs plus standing findings while
  failing closed to a full read whenever history is rewritten, the prior or
  current worktree is dirty (including `assume-unchanged`/`skip-worktree`), Git
  is unreadable, a protected glob is touched (including via `git mv` or
  submodule gitlink edits), the changed file count exceeds `delta_files_gt`,
  the diff contains binary/`-diff` non-text files (`delta_incomplete`), or the
  diff exceeds 256 KiB (`delta_bytes_gt`), and failing closed on dispatch if
  `HEAD` moved, the worktree dirtied, or a patch symlink was planted.
- Operators can measure full-vs-delta read counts, trigger reasons, token usage,
  and reported cost directly from `brokkr runs inspect` and
  `brokkr stats analytics`.
