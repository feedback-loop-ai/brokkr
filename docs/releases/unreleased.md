# Unreleased

Changes merged since v0.17.0 that the next release's notes carry.

## Added

- **Seat-record v9 cache-write tiers and bounded per-model `model_usage`
  accounting** ([#1557](https://github.com/feedback-loop-ai/brokkr/issues/1557)):
  `contracts/seat-record.v9.schema.json` (dispatched for the `0.17` engine
  line and later; integer-encoded `v8` records remain valid while strict `u64`
  count decoding on `0.17`+ deliberately refuses JSON float-encoded integer
  counts, including hypothetical tagged `v0.17.0` custom `exec`-script float
  counts such as `5.0`, per Decision `0035`'s accepted `2026-12-05` addendum;
  pre-`0.17` lines stay on non-strict `v1`..`v8`) adds optional
  `cache_write_5m_tokens` and `cache_write_1h_tokens` subsets of
  `cache_write_tokens` (enforcing
  `cache_write_5m_tokens + cache_write_1h_tokens <= cache_write_tokens` and
  refusing orphan tiers) and bounded per-model `model_usage` (1..=16 valid
  model entries with per-model tokens and `cost_usd`). The Claude stream
  fold now records 5m/1h cache-write tiers, preserves multi-model subagent
  `modelUsage`, diffs resumed `total_cost_usd` and `modelUsage` against
  pre-launch `cost-state` once across queued results, and fails closed
  (omitting unattributable cumulative `total_cost_usd` / `model_usage`
  while keeping incremental `result.usage`) when a resumed launch has no
  valid `cost-state` baseline or a regressed counter. `brokkr stats costs`,
  `brokkr runs compare`, and SQLite `seat_summary` carry both
  the cache-write tiers and the full per-model `model_usage` token and cost
  breakdown when present; `brokkr-view` seat checkpoint rows render cache-write
  tiers and append the model names (`models ...`) when `model_usage` records
  more than one model (omitting the suffix for a single-model map); SQLite
  `event_index`, the bridge allowlists (`safe_checkpoint`, `observed_usage`),
  and `brokkr-view` usage totals carry the cache-write tier fields.

## Changed

- **The journal-only queue commands accept `--store` and fail closed on a
  storage backend** (#1531, decision 0131 R5): `brokkr queue judge`, `move`,
  `hold`, `release`, `repin`, `drop` and `merged` now accept `--store <TARGET>`
  (conflicting with `--db`, with the same precedence over `BROKKR_STORE_URL` as
  `queue list`). Passing `--store sqlite:<path>` acts on that SQLite journal;
  passing `--store fs:<dir>` or `--store postgres://<user>@<host>/<db>` exits
  non-zero before opening any journal or backend, naming the redacted backend
  and whether `--store` or `BROKKR_STORE_URL` named it and citing decision 0131
  R5. The `queue add --store` stderr notice also cites decision 0131 R5.
- **The reserved secret names grow to the loader and start-up classes**
  (#1461, decision 0012 R1): a name is never bindable if it is `PATH`, `IFS`,
  `BASH_ENV`, `ENV` or `NODE_OPTIONS`, or starts with `LD_`, `DYLD_` or
  `BROKKR_`. An operator whose bundle or adapter already declares such a name,
  for example `LD_AUDIT` or `NODE_OPTIONS`, sees it refused at compile or load,
  and `brokkr system secrets set` refuses to store one. No shipped adapter or
  agent declares one.

## Fixed

- Antigravity CLI (`brokkr driver agy`) keeper and restorer cleanup on two
  failure paths now reports errors and leaves no empty staging file
  ([#1432](https://github.com/feedback-loop-ai/brokkr/issues/1432)): when
  opening a newly created kept directory fails and removing it through
  `unlink_if_same` also fails, the keep notice now reports both the open and
  cleanup errors instead of discarding the removal result; and when `fchmod`
  fails on the temporary staging file created while replacing a kept
  `transcript.jsonl` after a confirmed rejoin, the empty staging sibling is
  removed through the same inode-checked cleanup while the previous transcript
  stays intact and persistence still declines. Clarifying the v0.17.0 notes: a
  declined offer records `resume_refusal` when its cold turn is not refused
  before work (a cold turn refused before work, such as when cold `init` names
  a substitute model, emits no `harness-started` checkpoint).
- A built-in driver now runs only under the one spelling the engine's
  reader reads as that same driver (`{brokkr} driver <kind>`, with an
  optional `--` directly behind `<kind>`, and the same tail on both
  sides); any other spelling of the `driver` verb — such as
  `{brokkr} driver -- <kind>`, two leading `--` escapes on an adapter
  whose payload drops the second, or a dialect or tail beginning with
  `--` behind the escape — is refused on standard error with a non-zero
  exit when the seat starts, before any harness process is launched,
  file is written, or protocol line is emitted
  ([#1481](https://github.com/feedback-loop-ai/brokkr/issues/1481)).
  An adapter author must also declare the driver kind directly in the
  adapter's `driver` array rather than supplying or altering it during
  composition (such as via `model_flag`, placeholder expansion, or hands
  transport expansion): `library compile` refuses a bundle in which an
  adapter's declared `driver` and a seat's composed command read as
  different dispatches, naming the adapter, the seat, both readings, and
  the step that changed it, and likewise refuses an inline seat
  dispatching a built-in driver when a loaded library adapter of that
  kind's name declares a `driver` that reads differently. A two-token
  custom adapter whose second token is the literal `driver` (reading as
  a raw command on its own, then as a built-in dispatch once composition
  appends token 2) now meets that compile refusal unless its `driver`
  array carries an additional token or wrapper so declaration and
  composition read the same. The adapter loader is unchanged: there is no
  load-time check for alternate `driver` spellings because the engine
  token is never matched on.
