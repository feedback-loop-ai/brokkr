# Unreleased

Changes merged since v0.18.0 that the next release's notes carry.

## Added

- **Seat-record v9 cache-write tiers and bounded per-model `model_usage`
  accounting** ([#1557](https://github.com/feedback-loop-ai/brokkr/issues/1557)):
  Tagged `v0.17.0` and `v0.18.0` both wrote `seat-record/v8`. Under the
  operator's `2026-12-06` ruling, engine-line dispatch selects
  `contracts/seat-record.v9.schema.json` for `0.17` and later, with `0.16`
  listed as the last whole line to write `v8` and its reader kept through
  `0.19`. Integer-encoded `v8` records remain valid. Strict `u64` count
  decoding on `0.17`+ refuses JSON float-encoded integer counts such as
  `5.0` from custom `exec` scripts. Pre-`0.17` lines use non-strict
  `v1`..`v8`. The new schema adds optional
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
  `event_index` and `brokkr-view` usage totals carry the cache-write tier
  fields.

## Changed

## Fixed
