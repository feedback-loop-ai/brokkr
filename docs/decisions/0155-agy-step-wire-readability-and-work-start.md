# 0155 — Agy step wire readability and unified work-start

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-10

Built: built

## Context

In #1620 (follow-up to #1269 slice 2), three findings on the Antigravity CLI
(`agy`) driver needed a settled rule:

1. `step_update` decoding read `tool_info` (and `tool_info.error`) through the
   strict map reader and registered `usage` as `Option<IgnoredAny>` on cold
   turns even though no rule consumed `tool_info` or cold-turn step `usage`.
   Meanwhile, `tool_name: Option<String>` read JSON `null` as absent instead of
   unreadable. On 2026-12-08 the operator ruled on #1620: `tool_name` stays
   strict (any non-string makes the row unreadable), and `tool_info` is no
   longer read.
2. `AgyFold::worked()` tracked only finished `agent_response` turns while
   `tool_step` emitted `seat-turn` rows without raising `turns`. On a stream
   where a tool call ran before any answer and the turn then ended refused (or
   exited 0 without a `result` after a prompt `BrokenPipe`), `concluded()` and
   `observed_outcome()` treated the seat as not having started work while the
   shared adapter's `step::begins_work` counted the `seat-turn` row.

## Rulings

1. **`step_update` wire readability.** The step readers (`ColdStep` and
   `RejoinStep`) no longer read `tool_info` at
   any depth (`ToolInfo` and `_error` are removed), so any `tool_info` shape or
   duplication leaves a step as readable as the same step without it, cold and
   rejoined. `tool_name` remains a strict JSON string whenever the key is
   present — rejecting `null`, numbers, booleans, objects, arrays, and
   duplicate keys — while omission defaults to `None`. `step_update.usage` is
   read only on a confirmed rejoin (where it is the sole source of per-turn
   usage) and is not read on a cold turn (where accounting reads `result.usage`
   alone). No step field is read that no rule consumes. Enforcement binding:
   `crates/brokkr-drivers/src/adapters/agy/fold/wire.rs` and
   `crates/brokkr-drivers/src/adapters/agy/fold/wire/tests.rs`.
2. **Unified work-start and `BrokenPipe` absorption.** `AgyFold` records work
   begun as soon as it emits any `seat-turn` row — whether an `agent_response`
   or a native tool call that ran (`DONE`) or failed after gate admission
   (`ERROR`) — through one `emit_seat_turn` helper that also builds the shared
   `(turn, model, effort)` row skeleton. A tool step the gate denied emits no
   row and does not count as work. Both `concluded()`/`judged()` (turning a
   refusal behind work into `Ended::Late` and aligning keep-for-rejoin with the
   shared adapter's `step::begins_work`) and `observed_outcome()` (absorbing
   prompt `BrokenPipe` on exit 0 under decision 0133 ruling 4 so `concluded()`
   judges the stream normally — yielding `Failure::Unended` when exit 0 ends
   with no `result` row and no refusal or fault, or classifying a present
   `result` such as a signed-out error as `Ended::Late` behind work, rather
   than `Unstarted::Prompt`) read that one `worked()` fact. Enforcement binding:
   `crates/brokkr-drivers/src/adapters/agy/fold.rs` and
   `crates/brokkr-drivers/src/adapters/agy/tests/web_search.rs`.
3. **Unchanged boundaries.** What a `seat-turn` row carries, the call
   identifier, terminal-state emission, commands `agy` itself denied whose
   `DONE` step emits a row before `result.denied_actions` fails the turn
   (#1620 item 2), all other harnesses, frozen contracts, and public APIs do
   not change.

## Consequences

- Odd or duplicated `tool_info` values and duplicated cold `step_update.usage`
  keys no longer make a step row unreadable; a confirmed rejoin still enforces
  K1 on `step_update.usage`.
- A `tool_name` of JSON `null` now makes the step row unreadable, matching
  every other non-string `tool_name`.
- A stream with a ran tool call before the first answer now receives the same
  after-work classification, keep-for-rejoin handling, and prompt `BrokenPipe`
  absorption as an answered turn, while a denied-only tool step keeps the
  before-start outcome.
