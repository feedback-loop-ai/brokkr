# Unreleased

Changes merged since v0.18.0 that the next release's notes carry.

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
  `event_index` and `brokkr-view` usage totals carry the cache-write tier
  fields.

## Changed

## Fixed
