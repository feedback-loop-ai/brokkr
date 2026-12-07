# 0140 — Effect replay safety, worktree-reach retry gating, and deduplicated identity delivery

Status: accepted — operator ruled in chat 2026-12-06
Date: 2026-12-06

Built: built
Amends: 0006, 0034

## Context

Decision 0006 originally treated a deadline kill and any non-zero exit as
determinately retryable ("because the engine killed it before any result").
Its 2026-09-27 addendum (#403) proved that the attempt's local process tree
has ended before a retry begins, and its 2026-10-11 addendum (accepted
2026-10-12, #434) separated four distinct facts — process termination,
executor receipt, pre-execution refusal, and effect certainty — establishing
that process termination alone never proves what external side effects an
attempt committed.

Slice 1 of #434 (`951750ab83`) landed the transport and built-in driver
changes for timeout and lost-result outcomes. What remained unbuilt were the
partial-side-effect reach gate, the closed operator-pinned replay declaration,
delivery and echo of the stable effect identity across attempts, typed
replay-safety journal evidence, operator-retry identity preservation, and
settled-cleanup ordering before replay authority. This decision specifies the
complete replay-safety architecture that finishes #434 and amends decisions
0006 and 0034 (ruling 6).

## Rulings

1. **Process termination is never proof of rollback or non-execution.**
   `Cleanup::Settled` (#403) proves only that the attempt's local process tree
   ended. It proves nothing about what the attempt changed locally or remotely,
   and no journal event, readout, or guide may represent local cleanup as
   rollback of any side effect.

2. **The ruled retry matrix.** Every attempt end is classified into a closed
   vocabulary and governed as follows:

   | End | What the engine knows | Ruled |
   |---|---|---|
   | **Known pre-session / pre-acceptance refusal** (spawn failure, handshake failure before `start`, classified pre-session provider refusal, or driver refusal sent before `accepted` and before any checkpoint) | No executor began work | Bounded automatic retry and model-chain fallback permitted within `max_attempts` (decisions 0006, 0016, 0053). Journaled as `effect/failed` with `replay.basis = "pre_session_refusal"`. |
   | **Process timeout / deadline kill** | Local descendants were terminated, but side-effect commit status is unknown | `effect/indeterminate` and parks by default (`replay.basis = "uncertain_outcome_undeclared"`). Retries automatically ONLY under ruling 4 (pinned `deduplicates` declaration + byte-exact `accepted` identity echo + `Cleanup::Settled`). |
   | **Lost result after acceptance** (driver exit with no result, protocol violation / unreadable line / stdout read error after `start`, built-in driver command exiting 0 without a result file or killed by signal or post-spawn invocation error, or engine restart in flight) | No executor receipt was read; commit status is unknown | Same as process timeout. Panels and sequence steps ending `Indeterminate` attach their computed `replay` basis (`cleanup_unresolved`, `transport_limit_exceeded`, or `uncertain_outcome_undeclared`). An engine restart in flight parks whenever no `Settled` settlement proof exists for every driver, no verified brokered `Closed` failure exists, or calls were stranded; when every driver is sealed `Settled` and a brokered session has a verified `Closed` failure, it passes through the worktree-only reach gate across every spawned driver site (`effect/failed` with `worktree_only_failure` when proven worktree-only; `effect/indeterminate` with `partial_side_effect_beyond_worktree` otherwise). |
   | **Transport limit exceeded** (frame, line, or checkpoint limit of decision 0079) | The driver broke its transport bounds; nothing it sent is trusted | Always `effect/indeterminate` and parks (`replay.basis = "transport_limit_exceeded"`), even on a site declared `deduplicates` whose `accepted` echoed the identity (decision 0079 ruling 3 stands over replay authority). |
   | **Partial side effect** (executor's own `failed` report after `accepted`, including a built-in driver command returning a non-zero exit status, even beside a refused checkpoint) | The executor began work and reported failure; partial changes may exist | Retries automatically within `max_attempts` (`effect/failed`, `replay.basis = "worktree_only_failure"`) ONLY when the pinned run manifest proves worktree-only reach for every executed site: boxed hands (`namespace`, `seatbelt`, or `container`), `hands.network == false`, no writable host binds (`binds` empty or every bind `ro`/`overlay`, never `rw`), and no held capability of class `writes` (decision 0065). Every other seat — unboxed, `open`/`harness` boundary, `network: true`, any `rw` bind, any held `writes` capability, or any unreadable/missing manifest fact — parks as `effect/indeterminate` with `replay.basis = "partial_side_effect_beyond_worktree"`, even on a single-body `exec` site declared `deduplicates` (decision 0006 ruling 2; distinct from an engine-refused succeeded result below). |
   | **Mixed panel outcome** (one or more panel members ran past acceptance — succeeded, failed, or refused — while a sibling failed to start / was refused before session) | At least one panel member began work; side effects may exist across executed members | Checks pinned worktree-only reach across EVERY member that ran past acceptance (never skipping succeeded or refused members and never classifying the attempt as `pre_session_refusal` beside settled members). Applies identically to seat-level panels and sequence panel steps (whose executed members — along with executed single and dialect steps — are carried forward into later sequence steps' reach checks). Retries automatically (`effect/failed`, `replay.basis = "worktree_only_failure"`) ONLY when every executed site is proven worktree-only; if ANY executed site is beyond worktree, parks as `effect/indeterminate` with `replay.basis = "partial_side_effect_beyond_worktree"`. If the panel joins to `Indeterminate`, attaches the computed `replay` basis (`cleanup_unresolved`, `transport_limit_exceeded`, or `uncertain_outcome_undeclared`). |
   | **Engine-refused result or checkpoint** (amending decision 0034 ruling 6: seat-record fence refusal — including a held result refused after lock contention — findings admission refusal, undeclared kind refusal, capability-call refusal, or sequence vocabulary refusal when the driver reported `succeeded`) | The attempt ran past acceptance, succeeded, and produced a nonconforming checkpoint or result refused by the engine | Runs the same reach gate across every executed site (single seat, executed panel members, and all earlier plus current single, dialect, and panel steps of a sequence — including when landing a held outcome after lock contention) and always journals `replay`. Preserves decision 0034 ruling 6 bounded automatic retry (`effect/failed`, `replay.basis = "worktree_only_failure"`) when every executed site is proven worktree-only, and allows deduplicated single-exec retry (`effect/failed`, `replay.basis = "deduplicated_replay"`, `received.status = "refused"`) on a pinned `deduplicates` single `exec` whose driver succeeded with `Cleanup::Settled`, no transport-limit violation, and byte-exact `accepted` identity echo (when no `idempotency_key` is present, parks `partial_side_effect_beyond_worktree`). Every other refusal parks as `effect/indeterminate` with `replay` evidence (`partial_side_effect_beyond_worktree`, `identity_not_delivered`, or `cleanup_unresolved`) instead of re-executing an unboxed session. (A failed-executor attempt carrying a refused checkpoint falls in the partial-side-effect row above.) |
   | **Cleanup failure** (`Cleanup::Unresolved`, #403) | Local descendants or pipes are not proven gone | Always `effect/indeterminate` and parks (`replay.basis = "cleanup_unresolved"`), checked BEFORE any replay declaration so a retry can never overlap live descendants. |

3. **Closed, operator-pinned replay authority — never wire or payload strings.**
   Automatic retry of an uncertain end is authorized exclusively by the
   operator's closed `replay` declaration compiled into the bundle and pinned
   in `run-manifest/v15` (`contracts/run-manifest.v15.schema.json`):
   - Closed vocabulary: `none` (default, omitted from manifest so existing
     bundle digests stay byte-identical) and `deduplicates`.
   - Any unknown `replay` value refuses the compile.
   - `deduplicates` is permitted ONLY on an `exec` single-body site (a `Single`
     seat or a `Select` arm that is `Single`) whose command template contains
     the `{idempotency_key}` placeholder.
   - `deduplicates` refuses the compile on any agent reference, any model
     harness (`claude`, `codex`, `dsh`, `lanetally`, `agy`, `qoder`), any
     non-exec driver, any `Panel`, `Sequence`, or `Select` container, and any
     panel member or sequence step (because the identity belongs to the whole
     effect). Explicit `none` refuses nowhere.
   - No string on the wire or in any payload — `capabilities.supports`,
     checkpoint fields, result objects, or stderr — ever confers replay
     authority.

4. **Stable effect identity vs distinct attempt ids, delivery proof, and
   typed journal evidence.**
   - Every attempt of an effect carries the effect's stable `effect_id` and
     `idempotency_key` (`{run_id}:{seq}` from `effect/requested`) while
     minting a distinct `attempt_id` per attempt.
   - `driver-replay/v1` (`contracts/driver-replay.v1.schema.json`), an
     additive extension of `forge-driver/v1`, delivers optional
     `idempotency_key` on `start` and `resume` and allows the driver to echo
     it on `accepted`. The built-in `exec` driver echoes the `idempotency_key`
     it received in `accepted` before spawning and substitutes
     `{idempotency_key}` into its command template.
   - An uncertain end or an engine-refused succeeded result on a `deduplicates`
     single-exec site converts to a retryable `effect/failed` ONLY when:
     1. `Cleanup::Settled` holds (ruling 2 / #403);
     2. No decision 0079 transport limit was exceeded;
     3. The attempt's `accepted` message echoed the effect's exact
        `idempotency_key` byte for byte;
     4. The end was a deadline kill, lost result (`received.status = "indeterminate"`),
        or engine-refused succeeded result (`received.status = "refused"`) —
        never an executor-reported `failed` receipt or an unrecovered engine
        restart.
   - If delivery echo is absent or mismatched, the attempt parks as
     `effect/indeterminate` with `replay.basis = "identity_not_delivered"`.
   - Every retry conversion and replay-safety park records its typed basis in
     the optional `replay` field (`contracts/effect-replay.v1.schema.json`,
     additive at `event_schema: 1`, ignored by `fold`). For a deduplicated
     retry, `replay` carries `basis: "deduplicated_replay"`,
     `declaration: "deduplicates"`, `idempotency_key`, `delivering_attempt_id`,
     and `received`.
   - **Operator `retry` of a parked `deduplicates` effect** preserves the
     parked effect's own `effect_id` and `idempotency_key` on the re-issued
     `effect/requested`, rather than minting a new effect identity, so the
     executor's deduplication still holds across operator-triggered retries.
     Readers (`brokkr-core::seat::row`, `brokkr-view`) key effects by
     `effect_id` so the re-request continues the same effect record without
     duplicating it. An operator `retry` of a non-deduplicating effect opens a
     new effect with a new identity as before.

5. **Explicit limits — no general exactly-once guarantee.**
   Brokkr does NOT promise general exactly-once execution. Arbitrary remote
   actions inside an agent session (HTTP API calls, git pushes from inside a
   networked session, external mutations via a `writes` capability), provider
   token usage already billed, and whether an operator-declared `deduplicates`
   exec script honestly honours `{idempotency_key}` all lie outside Brokkr's
   control. Brokkr promises only:
   - a known pre-execution refusal may be retried within `max_attempts`;
   - a post-acceptance executor failure, mixed-panel failure with any executed
     member, restarted brokered `Closed` failure, or engine-refused
     result/checkpoint retries automatically when the pinned manifest proves
     worktree-only reach for every executed site (or, for an engine-refused
     succeeded result on a single-body `exec`, under a pinned `deduplicates`
     declaration with settled cleanup and byte-exact `accepted` identity echo);
   - an uncertain end (timeout or lost result) retries automatically only on a
     pinned `deduplicates` exec site with settled cleanup, no transport-limit
     violation, and byte-exact `accepted` identity echo;
   - every other uncertain or beyond-worktree failure parks for operator
     judgment.

6. **Compatibility.**
   - Frozen v1 contracts (`driver-protocol.v1`, `event-envelope.v1`,
     `run-manifest.v1`..`v14`) are untouched. New contracts land beside them:
     `contracts/driver-replay.v1.schema.json`,
     `contracts/effect-replay.v1.schema.json`, and
     `contracts/run-manifest.v15.schema.json`.
   - `fold` does not change; every historical journal replays identically.
   - A bundle with no `replay` key compiles to `none`, omits `replay` from its
     manifest, and keeps its manifest digest byte-identical.
   - A v1 driver that ignores `idempotency_key` and omits it from `accepted`
     never earns replay authority.
