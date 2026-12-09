//! Per-model `modelUsage` folding and pre-launch `cost-state` restoration for
//! Claude Code streams.
//!
//! `result.modelUsage` and `result.total_cost_usd` are cumulative across
//! queries inside one process AND across `--resume` visits of the same
//! session. On a resumed launch, this module reads the newest valid
//! `cost-state` record from the unique `<home>/<project>/<session>.jsonl`
//! before launch and subtracts its per-model baseline from each `result`'s
//! `modelUsage`, failing closed whenever the baseline is absent, ambiguous
//! across multiple project directories, missing a measured counter that became
//! positive, or regressed.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::adapters::plain_claude_session;
use crate::adapters::row::Row;

/// Maximum entries allowed by `seat-record.v9` (`$defs/model_usage`).
pub(super) const MAX_MODEL_USAGE_ENTRIES: usize = 16;

/// Cumulative counters for one model as reported by a Claude Code stream
/// `result.modelUsage` row.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::adapters) struct RawModelUsage {
    pub(in crate::adapters) uncached_input: u64,
    pub(in crate::adapters) output: u64,
    pub(in crate::adapters) cache_read: u64,
    pub(in crate::adapters) cache_write: u64,
    pub(in crate::adapters) thinking: u64,
    pub(in crate::adapters) cost_usd: f64,
}

fn checked_add_cost(a: f64, b: f64) -> Option<f64> {
    let sum = a + b;
    sum.is_finite().then_some(sum)
}

pub(super) fn sum_finite_costs(mut costs: impl Iterator<Item = f64>) -> Option<f64> {
    costs.try_fold(0.0f64, |acc, cost| {
        (cost.is_finite() && cost >= 0.0)
            .then_some(acc + cost)
            .filter(|sum| sum.is_finite())
    })
}

macro_rules! counter_refs_mut {
    ($self:expr) => {
        [
            &mut $self.uncached_input,
            &mut $self.output,
            &mut $self.cache_read,
            &mut $self.cache_write,
            &mut $self.thinking,
        ]
    };
}

fn insert_or_merge<T>(
    map: &mut BTreeMap<String, T>,
    model: String,
    usage: T,
    merge: impl FnOnce(&mut T, &T) -> Option<()>,
) -> Option<()> {
    match map.entry(model) {
        Entry::Occupied(mut existing) => merge(existing.get_mut(), &usage),
        Entry::Vacant(slot) => {
            slot.insert(usage);
            Some(())
        }
    }
}

impl RawModelUsage {
    pub(super) fn is_zero(&self) -> bool {
        *self == Self::default()
    }

    fn counts(&self) -> [u64; 5] {
        [
            self.uncached_input,
            self.output,
            self.cache_read,
            self.cache_write,
            self.thinking,
        ]
    }

    fn counts_mut(&mut self) -> [&mut u64; 5] {
        counter_refs_mut!(self)
    }

    fn checked_add_assign(&mut self, other: &Self) -> Option<()> {
        let cost_usd = checked_add_cost(self.cost_usd, other.cost_usd)?;
        let mut out = [0u64; 5];
        for (slot, (a, b)) in out
            .iter_mut()
            .zip(self.counts().into_iter().zip(other.counts()))
        {
            *slot = a.checked_add(b)?;
        }
        for (dst, val) in self.counts_mut().into_iter().zip(out) {
            *dst = val;
        }
        self.cost_usd = cost_usd;
        Some(())
    }

    pub(super) fn checked_sub(&self, base: &Self) -> Option<Self> {
        let cost_usd = diff_cost(self.cost_usd, Some(base.cost_usd))?;
        let mut out = Self {
            cost_usd,
            ..Self::default()
        };
        for (dst, (cur, prev)) in out
            .counts_mut()
            .into_iter()
            .zip(self.counts().into_iter().zip(base.counts()))
        {
            *dst = cur.checked_sub(prev)?;
        }
        Some(out)
    }

    fn to_journal_entry(&self) -> Result<Option<Value>, ModelUsageFormatError> {
        let mut entry = Map::new();
        let inclusive_input = self
            .uncached_input
            .checked_add(self.cache_read)
            .ok_or(ModelUsageFormatError::InputOverflow)?;
        insert_positive(&mut entry, "input_tokens", inclusive_input);
        insert_positive(&mut entry, "output_tokens", self.output);
        insert_positive(&mut entry, "cache_read_tokens", self.cache_read);
        insert_positive(&mut entry, "cache_write_tokens", self.cache_write);
        if self.thinking > 0 && self.thinking <= self.output {
            entry.insert("reasoning_output_tokens".into(), Value::from(self.thinking));
        }
        if self.cost_usd > 0.0 {
            entry.insert("cost_usd".into(), Value::from(self.cost_usd));
        }
        Ok((!entry.is_empty()).then_some(Value::Object(entry)))
    }

    fn total_activity(&self) -> u128 {
        u128::from(self.uncached_input)
            + u128::from(self.cache_read)
            + u128::from(self.output)
            + u128::from(self.cache_write)
    }
}

/// Measured per-model baseline from a transcript `cost-state` record.
///
/// Each field distinguishes an explicitly measured value (`Some(n)`) from an
/// absent or `null` field (`None`). On `--resume`, a nonzero cumulative result
/// counter against an unmeasured (`None`) baseline fails closed instead of
/// treating `null` as `0`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RestoredModelUsage {
    pub(super) uncached_input: Option<u64>,
    pub(super) output: Option<u64>,
    pub(super) cache_read: Option<u64>,
    pub(super) cache_write: Option<u64>,
    pub(super) thinking: Option<u64>,
    pub(super) cost_usd: Option<f64>,
}

impl RestoredModelUsage {
    fn counts(&self) -> [Option<u64>; 5] {
        [
            self.uncached_input,
            self.output,
            self.cache_read,
            self.cache_write,
            self.thinking,
        ]
    }

    fn has_nonzero(&self) -> bool {
        self.counts().iter().any(|c| c.is_some_and(|v| v > 0))
            || self.cost_usd.is_some_and(|c| c > 0.0)
    }

    fn has_core_fields(&self) -> bool {
        [
            self.uncached_input,
            self.output,
            self.cache_read,
            self.cache_write,
        ]
        .iter()
        .all(Option::is_some)
            && self.cost_usd.is_some()
    }

    fn counts_mut(&mut self) -> [&mut Option<u64>; 5] {
        counter_refs_mut!(self)
    }

    fn checked_add_assign(&mut self, other: &Self) -> Option<()> {
        let cost_usd = match (self.cost_usd, other.cost_usd) {
            (Some(a), Some(b)) => Some(checked_add_cost(a, b)?),
            _ => None,
        };
        let mut out = [None; 5];
        for (slot, pair) in out
            .iter_mut()
            .zip(self.counts().into_iter().zip(other.counts()))
        {
            *slot = match pair {
                (Some(a), Some(b)) => Some(a.checked_add(b)?),
                _ => None,
            };
        }
        for (dst, val) in self.counts_mut().into_iter().zip(out) {
            *dst = val;
        }
        self.cost_usd = cost_usd;
        Some(())
    }

    fn delta_to(&self, cur: &RawModelUsage) -> Option<RawModelUsage> {
        let pairs = [
            (cur.uncached_input, self.uncached_input),
            (cur.output, self.output),
            (cur.cache_read, self.cache_read),
            (cur.cache_write, self.cache_write),
            (cur.thinking, self.thinking),
        ];
        let mut out = [0u64; 5];
        for (slot, (now, base)) in out.iter_mut().zip(pairs) {
            *slot = diff_count(now, base)?;
        }
        Some(RawModelUsage {
            uncached_input: out[0],
            output: out[1],
            cache_read: out[2],
            cache_write: out[3],
            thinking: out[4],
            cost_usd: diff_cost(cur.cost_usd, self.cost_usd)?,
        })
    }
}

fn diff_count(cur: u64, base: Option<u64>) -> Option<u64> {
    match base {
        Some(base) => cur.checked_sub(base),
        None if cur == 0 => Some(0),
        None => None,
    }
}

pub(in crate::adapters) fn diff_cost(cur: f64, base: Option<f64>) -> Option<f64> {
    if !cur.is_finite() || cur < 0.0 {
        return None;
    }
    match base {
        Some(base) if base.is_finite() && cur >= base => {
            let delta = cur - base;
            delta.is_finite().then_some(delta)
        }
        None if cur == 0.0 => Some(0.0),
        _ => None,
    }
}

fn insert_positive(map: &mut Map<String, Value>, key: &str, value: u64) {
    if value > 0 {
        map.insert(key.into(), Value::from(value));
    }
}

/// A restored `cost-state.modelUsage` map together with whether it accounts
/// for the whole prior session cost.
///
/// A model absent from `entries` is treated as genuinely new to this visit
/// only when `complete` holds (every baseline entry measured all core fields
/// and their costs reconcile with `totalCostUSD`). Against a partial baseline,
/// any model absent from `entries` fails closed rather than
/// attributing prior-visit cumulative totals to this visit.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::adapters) struct RestoredModelBaseline {
    pub(super) entries: BTreeMap<String, RestoredModelUsage>,
    pub(super) complete: bool,
}

/// The newest valid `cost-state` baseline read before a resumed Claude launch.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::adapters) struct RestoredCostState {
    pub(in crate::adapters) total_cost_usd: f64,
    pub(in crate::adapters) model_usage: Option<RestoredModelBaseline>,
}

enum CostStateLine {
    /// Not a `cost-state` record for this session (prose or foreign session).
    Skip,
    /// The newest matching `cost-state` record, parsed cleanly.
    Valid(RestoredCostState),
    /// The newest matching `cost-state` record (or a truncated `cost-state`
    /// line) is corrupt: stop immediately rather than falling back to a stale
    /// older baseline.
    Corrupt,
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
/// `cost-state` and `result.modelUsage`. Any other invalid key returns
/// `None` (skipped on cold unstrict parses; fail-closed `None` on baseline
/// and strict/rejoining parses).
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

/// Read the newest valid `cost-state` record for `session` in the unique
/// `<home>/<project>/<session>.jsonl`.
///
/// If more than one project directory under `home` holds `<session>.jsonl`,
/// this fails closed (`None`) rather than subtracting a stale snapshot from an
/// earlier-sorted directory.
pub(in crate::adapters) fn restored_cost_state(
    home: &Path,
    session: &str,
) -> Option<RestoredCostState> {
    if !plain_claude_session(session) {
        return None;
    }
    let name = format!("{session}.jsonl");
    let mut matches = std::fs::read_dir(home)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join(&name))
        .filter(|path| path.is_file());
    let path = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let body = std::fs::read_to_string(path).ok()?;
    for line in body.lines().rev() {
        if line.bytes().all(super::cost_state_scan::is_json_ws) {
            continue;
        }
        match classify_cost_state_line(line, session) {
            CostStateLine::Skip => continue,
            CostStateLine::Valid(state) => return Some(state),
            CostStateLine::Corrupt => return None,
        }
    }
    None
}

fn is_complete_baseline(
    entries: &BTreeMap<String, RestoredModelUsage>,
    cost_sum: f64,
    total_cost_usd: f64,
    has_unknown_model_cost: bool,
) -> bool {
    if has_unknown_model_cost || !entries.values().all(RestoredModelUsage::has_core_fields) {
        return false;
    }
    (cost_sum - total_cost_usd).abs() <= 1e-6 * total_cost_usd.max(1.0)
}

fn classify_cost_state_line(line: &str, session: &str) -> CostStateLine {
    let Ok(record) = serde_json::from_str::<Value>(line) else {
        return if super::cost_state_scan::is_valid_js_non_cost_state_object(line) {
            CostStateLine::Skip
        } else {
            CostStateLine::Corrupt
        };
    };
    if record.get("type").and_then(Value::as_str) != Some("cost-state") {
        return CostStateLine::Skip;
    }
    match record.get("sessionId").and_then(Value::as_str) {
        Some(other) if other != session => return CostStateLine::Skip,
        None => return CostStateLine::Corrupt,
        Some(_) => {}
    }
    // `serde_json` numbers are always finite (invariant pinned by
    // `serde_json_numbers_are_always_finite`), so `as_f64()` cannot yield NaN
    // or infinity.
    let Some(total_cost_usd) = record["totalCostUSD"].as_f64().filter(|cost| *cost >= 0.0) else {
        return CostStateLine::Corrupt;
    };
    // Any `hasUnknownModelCost` other than absent or `false` marks the baseline
    // incomplete so an unlisted model's cumulative counts can never be credited
    // to the resumed visit.
    let has_unknown_model_cost = !matches!(
        record.get("hasUnknownModelCost"),
        None | Some(Value::Bool(false))
    );
    // A positive session cost with an empty or all-zero `modelUsage` baseline
    // cannot safely diff resumed `modelUsage` without double-counting Visit 1,
    // so fail closed (`None`) on `model_usage`.
    let model_usage = record
        .get("modelUsage")
        .and_then(parse_value_model_usage)
        .filter(|(usage, _)| {
            total_cost_usd == 0.0 || usage.values().any(RestoredModelUsage::has_nonzero)
        })
        .map(|(entries, cost_sum)| {
            let complete =
                is_complete_baseline(&entries, cost_sum, total_cost_usd, has_unknown_model_cost);
            RestoredModelBaseline { entries, complete }
        });
    CostStateLine::Valid(RestoredCostState {
        total_cost_usd,
        model_usage,
    })
}

fn parse_value_count(obj: &Map<String, Value>, key: &str) -> Result<Option<u64>, ()> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or(()),
    }
}

fn parse_value_cost(obj: &Map<String, Value>, key: &str) -> Result<Option<f64>, ()> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        // `serde_json` numbers are always finite (`serde_json_numbers_are_always_finite`).
        Some(value) => value.as_f64().filter(|c| *c >= 0.0).map(Some).ok_or(()),
    }
}

fn parse_value_model_usage(value: &Value) -> Option<(BTreeMap<String, RestoredModelUsage>, f64)> {
    let entries = value.as_object()?;
    let mut parsed: BTreeMap<String, RestoredModelUsage> = BTreeMap::new();
    for (raw_key, raw_entry) in entries {
        let model = normalize_model_key(raw_key)?;
        let obj = raw_entry.as_object()?;
        let keys = [
            "inputTokens",
            "outputTokens",
            "cacheReadInputTokens",
            "cacheCreationInputTokens",
            "thinkingTokens",
        ];
        let mut counts = [None; 5];
        for (slot, key) in counts.iter_mut().zip(keys) {
            *slot = parse_value_count(obj, key).ok()?;
        }
        let usage = RestoredModelUsage {
            uncached_input: counts[0],
            output: counts[1],
            cache_read: counts[2],
            cache_write: counts[3],
            thinking: counts[4],
            cost_usd: parse_value_cost(obj, "costUSD").ok()?,
        };
        insert_or_merge(
            &mut parsed,
            model,
            usage,
            RestoredModelUsage::checked_add_assign,
        )?;
    }
    let cost_sum = sum_finite_costs(parsed.values().filter_map(|u| u.cost_usd))?;
    Some((parsed, cost_sum))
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

pub(super) fn read_stream_model_usage(
    event: &Row<'_>,
    strict: bool,
) -> Option<BTreeMap<String, RawModelUsage>> {
    let entries = event.entries("/modelUsage")?;
    let mut current: BTreeMap<String, RawModelUsage> = BTreeMap::new();
    for (raw_key, entry) in entries {
        let Some(model) = normalize_model_key(&raw_key) else {
            if strict {
                return None;
            }
            continue;
        };
        let Some(usage) = parse_row_entry(&entry) else {
            if strict {
                return None;
            }
            continue;
        };
        insert_or_merge(
            &mut current,
            model,
            usage,
            RawModelUsage::checked_add_assign,
        )?;
    }
    sum_finite_costs(current.values().map(|u| u.cost_usd))?;
    Some(current)
}

/// Whether `current` is monotonically non-decreasing from `prev`: every
/// nonzero model reported in `prev` remains present with every counter and
/// cost greater than or equal to its prior value.
pub(super) fn is_monotonic_from(
    current: &BTreeMap<String, RawModelUsage>,
    prev: &BTreeMap<String, RawModelUsage>,
) -> bool {
    prev.iter().all(|(model, prior)| {
        current
            .get(model)
            .is_some_and(|cur| cur.checked_sub(prior).is_some())
    })
}

pub(super) fn diff_against_baseline(
    current: &BTreeMap<String, RawModelUsage>,
    baseline: &RestoredModelBaseline,
) -> Option<BTreeMap<String, RawModelUsage>> {
    for (model, base) in &baseline.entries {
        if base.has_nonzero() && !current.contains_key(model) {
            return None;
        }
    }
    let mut deltas = BTreeMap::new();
    for (model, cur) in current {
        let delta = match baseline.entries.get(model) {
            Some(base) => base.delta_to(cur)?,
            None if baseline.complete => cur.clone(),
            None => return None,
        };
        deltas.insert(model.clone(), delta);
    }
    Some(deltas)
}

/// Why [`format_model_usage`] rejected a per-model usage map fail-closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::adapters) enum ModelUsageFormatError {
    /// An entry carried a negative or non-finite cost, or the cross-model cost sum overflowed.
    InvalidCost,
    /// Inclusive `input_tokens = uncached_input + cache_read` overflowed `u64`.
    InputOverflow,
}

/// Format per-model deltas into a bounded `seat-record.v9` `model_usage` map.
///
/// Fails closed with [`ModelUsageFormatError`] if any entry has a negative or
/// non-finite cost, if the cross-model cost sum overflows to non-finite, or if
/// inclusive `input_tokens = uncached_input + cache_read` overflows `u64`.
pub(in crate::adapters) fn format_model_usage(
    deltas: BTreeMap<String, RawModelUsage>,
) -> Result<Option<Value>, ModelUsageFormatError> {
    sum_finite_costs(deltas.values().map(|u| u.cost_usd))
        .ok_or(ModelUsageFormatError::InvalidCost)?;
    let mut non_empty: Vec<(String, RawModelUsage, Value)> = Vec::new();
    for (model, usage) in deltas {
        if let Some(entry) = usage.to_journal_entry()? {
            non_empty.push((model, usage, entry));
        }
    }
    if non_empty.is_empty() {
        return Ok(None);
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
    Ok(Some(Value::Object(out)))
}
