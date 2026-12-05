//! Per-model `modelUsage` folding and pre-launch `cost-state` restoration for
//! Claude Code streams.
//!
//! `result.modelUsage` and `result.total_cost_usd` are cumulative across
//! queries inside one process AND across `--resume` visits of the same
//! session. On a resumed launch, this module reads the newest valid
//! `cost-state` record from `<home>/<project>/<session>.jsonl` before launch
//! and subtracts its per-model baseline from the latest `result.modelUsage`,
//! failing closed whenever the baseline is absent or any counter regressed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::adapters::plain_claude_session;
use crate::adapters::row::Row;

/// Maximum entries allowed by `seat-record.v9` (`$defs/model_usage`).
pub(super) const MAX_MODEL_USAGE_ENTRIES: usize = 16;

/// Cumulative counters for one model as reported by Claude Code's `modelUsage`
/// in either a stream `result` or a transcript `cost-state` record.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RawModelUsage {
    pub(super) uncached_input: u64,
    pub(super) output: u64,
    pub(super) cache_read: u64,
    pub(super) cache_write: u64,
    pub(super) thinking: u64,
    pub(super) cost_usd: f64,
}

impl RawModelUsage {
    fn is_zero(&self) -> bool {
        *self == Self::default()
    }

    fn add_assign(&mut self, other: &Self) {
        self.uncached_input = self.uncached_input.saturating_add(other.uncached_input);
        self.output = self.output.saturating_add(other.output);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.thinking = self.thinking.saturating_add(other.thinking);
        self.cost_usd += other.cost_usd;
    }

    fn checked_sub(&self, base: &Self) -> Option<Self> {
        if self.cost_usd < base.cost_usd {
            return None;
        }
        Some(Self {
            uncached_input: self.uncached_input.checked_sub(base.uncached_input)?,
            output: self.output.checked_sub(base.output)?,
            cache_read: self.cache_read.checked_sub(base.cache_read)?,
            cache_write: self.cache_write.checked_sub(base.cache_write)?,
            thinking: self.thinking.checked_sub(base.thinking)?,
            cost_usd: self.cost_usd - base.cost_usd,
        })
    }

    fn to_journal_entry(&self) -> Option<Value> {
        let mut entry = Map::new();
        let inclusive_input = self.uncached_input.saturating_add(self.cache_read);
        insert_positive(&mut entry, "input_tokens", inclusive_input);
        insert_positive(&mut entry, "output_tokens", self.output);
        insert_positive(&mut entry, "cache_read_tokens", self.cache_read);
        insert_positive(&mut entry, "cache_write_tokens", self.cache_write);
        if self.thinking > 0 && self.thinking <= self.output {
            entry.insert("reasoning_output_tokens".into(), Value::from(self.thinking));
        }
        if self.cost_usd.is_finite() && self.cost_usd > 0.0 {
            entry.insert("cost_usd".into(), Value::from(self.cost_usd));
        }
        (!entry.is_empty()).then_some(Value::Object(entry))
    }

    fn total_activity(&self) -> u64 {
        self.uncached_input
            .saturating_add(self.cache_read)
            .saturating_add(self.output)
            .saturating_add(self.cache_write)
    }
}

fn insert_positive(map: &mut Map<String, Value>, key: &str, value: u64) {
    if value > 0 {
        map.insert(key.into(), Value::from(value));
    }
}

/// The newest valid `cost-state` baseline read before a resumed Claude launch.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RestoredCostState {
    pub(super) total_cost_usd: f64,
    pub(super) model_usage: Option<BTreeMap<String, RawModelUsage>>,
}

/// Whether `s` satisfies `seat-record`'s `$defs/model` pattern
/// `^[A-Za-z0-9][A-Za-z0-9._:/-]*$` and 80-character bound.
fn is_valid_model_id(s: &str) -> bool {
    !s.is_empty()
        && s.chars().count() <= 80
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
}

/// Normalize a Claude `modelUsage` key into a valid `$defs/model` identifier.
///
/// Claude Code tags long-context models with a bracketed suffix such as
/// `claude-opus-5-5[1m]`. When the suffix is purely ASCII alphanumeric and the
/// prefix is a valid model id, the suffix is stripped symmetrically for both
/// `cost-state` and `result.modelUsage`. Any other invalid key is dropped.
pub(super) fn normalize_model_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if is_valid_model_id(trimmed) {
        return Some(trimmed.to_string());
    }
    let without_end = trimmed.strip_suffix(']')?;
    let (prefix, suffix) = without_end.rsplit_once('[')?;
    if !suffix.is_empty()
        && suffix.chars().all(|c| c.is_ascii_alphanumeric())
        && is_valid_model_id(prefix)
    {
        Some(prefix.to_string())
    } else {
        None
    }
}

/// Read the newest valid `cost-state` record for `session` in
/// `<home>/<project>/<session>.jsonl`.
pub(super) fn restored_cost_state(home: &Path, session: &str) -> Option<RestoredCostState> {
    if !plain_claude_session(session) {
        return None;
    }
    let name = format!("{session}.jsonl");
    let entries = std::fs::read_dir(home).ok()?.flatten();
    let mut projects: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    projects.sort();
    let body = projects
        .iter()
        .find_map(|project| std::fs::read_to_string(project.join(&name)).ok())?;
    body.lines()
        .rev()
        .filter(|line| line.contains("cost-state"))
        .find_map(|line| parse_cost_state_line(line, session))
}

fn parse_cost_state_line(line: &str, session: &str) -> Option<RestoredCostState> {
    let record = serde_json::from_str::<Value>(line).ok()?;
    let ours = record["type"] == "cost-state" && record["sessionId"] == session;
    // `serde_json` numbers are always finite (invariant pinned by
    // `serde_json_numbers_are_always_finite`), so `as_f64()` cannot yield NaN
    // or infinity.
    let total_cost_usd = record["totalCostUSD"]
        .as_f64()
        .filter(|cost| ours && *cost >= 0.0)?;
    // A positive session cost with an empty or all-zero `modelUsage` baseline
    // cannot safely diff resumed `modelUsage` without double-counting Visit 1,
    // so fail closed (`None`) on `model_usage`.
    let model_usage = record
        .get("modelUsage")
        .and_then(parse_value_model_usage)
        .filter(|usage| total_cost_usd == 0.0 || usage.values().any(|entry| !entry.is_zero()));
    Some(RestoredCostState {
        total_cost_usd,
        model_usage,
    })
}

fn parse_value_count(obj: &Map<String, Value>, key: &str) -> Option<u64> {
    match obj.get(key) {
        None | Some(Value::Null) => Some(0),
        Some(value) => value.as_u64(),
    }
}

fn parse_value_cost(obj: &Map<String, Value>, key: &str) -> Option<f64> {
    match obj.get(key) {
        None | Some(Value::Null) => Some(0.0),
        // `serde_json` numbers are always finite (`serde_json_numbers_are_always_finite`).
        Some(value) => value.as_f64().filter(|c| *c >= 0.0),
    }
}

fn parse_value_model_usage(value: &Value) -> Option<BTreeMap<String, RawModelUsage>> {
    let entries = value.as_object()?;
    let mut parsed = BTreeMap::new();
    for (raw_key, raw_entry) in entries {
        let model = normalize_model_key(raw_key)?;
        let obj = raw_entry.as_object()?;
        let usage = RawModelUsage {
            uncached_input: parse_value_count(obj, "inputTokens")?,
            output: parse_value_count(obj, "outputTokens")?,
            cache_read: parse_value_count(obj, "cacheReadInputTokens")?,
            cache_write: parse_value_count(obj, "cacheCreationInputTokens")?,
            thinking: parse_value_count(obj, "thinkingTokens")?,
            cost_usd: parse_value_cost(obj, "costUSD")?,
        };
        parsed
            .entry(model)
            .and_modify(|existing: &mut RawModelUsage| existing.add_assign(&usage))
            .or_insert(usage);
    }
    Some(parsed)
}

fn parse_row_count(row: &Row<'_>, path: &str) -> Option<u64> {
    if !row.present(path) {
        return Some(0);
    }
    row.unsigned_count(path)
}

fn parse_row_cost(row: &Row<'_>, path: &str) -> Option<f64> {
    if !row.present(path) {
        return Some(0.0);
    }
    // `serde_json` numbers are always finite (`serde_json_numbers_are_always_finite`).
    row.number(path).filter(|c| *c >= 0.0)
}

fn parse_row_entry(row: &Row<'_>) -> Option<RawModelUsage> {
    if !row.is_object("") {
        return None;
    }
    Some(RawModelUsage {
        uncached_input: parse_row_count(row, "/inputTokens")?,
        output: parse_row_count(row, "/outputTokens")?,
        cache_read: parse_row_count(row, "/cacheReadInputTokens")?,
        cache_write: parse_row_count(row, "/cacheCreationInputTokens")?,
        thinking: parse_row_count(row, "/thinkingTokens")?,
        cost_usd: parse_row_cost(row, "/costUSD")?,
    })
}

fn read_stream_model_usage(
    event: &Row<'_>,
    strict: bool,
) -> Option<BTreeMap<String, RawModelUsage>> {
    let entries = event.entries("/modelUsage")?;
    let mut current = BTreeMap::new();
    for (raw_key, entry) in entries {
        let Some(model) = normalize_model_key(&raw_key) else {
            continue;
        };
        let Some(usage) = parse_row_entry(&entry) else {
            if strict {
                return None;
            }
            continue;
        };
        current
            .entry(model)
            .and_modify(|existing: &mut RawModelUsage| existing.add_assign(&usage))
            .or_insert(usage);
    }
    Some(current)
}

fn diff_against_baseline(
    current: BTreeMap<String, RawModelUsage>,
    baseline: &BTreeMap<String, RawModelUsage>,
) -> Option<BTreeMap<String, RawModelUsage>> {
    for (model, base) in baseline {
        if !base.is_zero() && !current.contains_key(model) {
            return None;
        }
    }
    let mut deltas = BTreeMap::new();
    for (model, cur) in current {
        let base = baseline.get(&model).cloned().unwrap_or_default();
        let delta = cur.checked_sub(&base)?;
        deltas.insert(model, delta);
    }
    Some(deltas)
}

/// Fold `result.modelUsage` into a bounded `seat-record.v9` `model_usage` map.
///
/// On a resumed launch (`rejoining == true`), every model's cumulative counts
/// are diffed against `restored`; if `restored` is `None` or any counter
/// regressed below `restored`, this returns `None` (fail closed) so Visit 1 is
/// never double-counted.
pub(super) fn fold_model_usage(
    event: &Row<'_>,
    rejoining: bool,
    restored: Option<&BTreeMap<String, RawModelUsage>>,
) -> Option<Value> {
    let baseline = if rejoining { Some(restored?) } else { None };
    let current = read_stream_model_usage(event, rejoining)?;
    let deltas = match baseline {
        Some(base) => diff_against_baseline(current, base)?,
        None => current,
    };
    let mut non_empty: Vec<(String, RawModelUsage, Value)> = deltas
        .into_iter()
        .filter_map(|(model, usage)| {
            let entry = usage.to_journal_entry()?;
            Some((model, usage, entry))
        })
        .collect();
    if non_empty.is_empty() {
        return None;
    }
    if non_empty.len() > MAX_MODEL_USAGE_ENTRIES {
        non_empty.sort_by(|a, b| {
            b.1.cost_usd
                .total_cmp(&a.1.cost_usd)
                .then_with(|| b.1.total_activity().cmp(&a.1.total_activity()))
                .then_with(|| a.0.cmp(&b.0))
        });
        non_empty.truncate(MAX_MODEL_USAGE_ENTRIES);
    }
    let out: Map<String, Value> = non_empty
        .into_iter()
        .map(|(model, _, entry)| (model, entry))
        .collect();
    Some(Value::Object(out))
}
