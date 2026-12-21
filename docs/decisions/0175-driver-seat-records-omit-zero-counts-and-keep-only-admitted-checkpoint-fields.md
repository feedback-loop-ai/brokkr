# 0175 — Driver seat records omit zero counts and keep only admitted checkpoint fields

Status: proposed
Date: 2026-12-20
Built: built

## Context

`contracts/seat-record.v9.schema.json` admits a closed checkpoint vocabulary
where `turn` and the token counters are `positive_count` values with
`minimum: 1`, and a checkpoint carrying `tool` requires a positive `turn`.
Some built-in folds still emitted zero counters into results, and pi, grok and
opencode emitted tool checkpoints carrying `tool_use_id`, `is_error` or
`status` without a `turn`, so the journal fence refused otherwise finished
turns. The contract already states the rule; this decision records the driver
conventions that enforce it, including the asymmetric first-turn convention
for work observed before any turn start.

## Rulings

1. Every built-in driver inserts a `positive_count` field into a result or
   checkpoint only when its value is above zero, and omits a
   `total_cost_usd` that is not strictly positive. Zero is absence, never a
   measurement.
2. Tool checkpoints carry only fields the seat-record checkpoint admits:
   `tool`, an optional file `target`, and a positive `turn`. Driver-supplied
   `tool_use_id`, `is_error` and `status` are not journaled. Pi derives the
   turn from its counted assistant messages, clamped to 1 before the first
   message; grok and opencode name turn 1 for their single invocation; codex
   clamps an item checkpoint before any `turn.started` to turn 1. Completion
   and result rows carry no tool and omit `turn` and `num_turns` when their
   measured count is zero.
3. The committed schema and the store's v9 validation fence remain the
   authority. Driver regressions validate emitted checkpoints and results
   against `contracts/seat-record.v9.schema.json` and the v9 fence, with
   zero-injection removal controls proving that zero counters and a zero turn
   are refused.

## Consequences

Tool-call fault detail previously carried outside the contract (`tool_use_id`,
`is_error`, `status`) is no longer journaled; refusal diagnostics and results
continue to carry their typed errors. No contract bytes, dependencies or
public API move. The frozen schema already refused the old rows fail-closed,
so no valid historical journal changes meaning.
