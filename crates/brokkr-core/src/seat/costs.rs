//! What `brokkr stats costs` and `brokkr runs compare` print of each seat: its
//! attempts, turns, cost and token usage, and the models, efforts and
//! boundaries its records name (#351). Each effect's accounting is folded
//! here once (decision 0071 ruling 5), from the journal for
//! [`seat_costs`] and by the writer's seat projection, which keeps it on
//! its request's own row (decision 0089 slice 3), so the rows read back
//! the seats `seat_costs` gives ([`row::costs`](crate::seat::row::costs)).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;

use crate::envelope::{EventEnvelope, EventType};
use crate::residual::text as field;
use crate::seat::meter::{
    has_cache_write_tiers, is_finishing_step, is_session_started, is_settling_finishing_step,
    is_turn_step, settles_cache_tiers, Meter, Opening, OpeningTracker,
};
use crate::seat::{enforce_cache_write_tiers, reported_cost, TokenUsage};

/// The token counters one record can carry, by the seat-record names.
const USAGE_KEYS: [&str; 7] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "cache_write_5m_tokens",
    "cache_write_1h_tokens",
    "reasoning_output_tokens",
];

/// Each counter prints under its [`USAGE_KEYS`] name, and only when a
/// record reported it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Usage {
    #[serde(rename = "input_tokens", skip_serializing_if = "Option::is_none")]
    pub(crate) input: Option<u64>,
    #[serde(rename = "output_tokens", skip_serializing_if = "Option::is_none")]
    pub(crate) output: Option<u64>,
    #[serde(rename = "cache_read_tokens", skip_serializing_if = "Option::is_none")]
    pub(crate) cache_read: Option<u64>,
    #[serde(rename = "cache_write_tokens", skip_serializing_if = "Option::is_none")]
    pub(crate) cache_write: Option<u64>,
    #[serde(
        rename = "cache_write_5m_tokens",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) cache_write_5m: Option<u64>,
    #[serde(
        rename = "cache_write_1h_tokens",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) cache_write_1h: Option<u64>,
    /// A reported subset of `output`, summed on its own key and
    /// never folded into it a second time (decision 0035 ruling 4)
    /// — the same treatment `cache_read` gets inside `input`.
    #[serde(
        rename = "reasoning_output_tokens",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) reasoning: Option<u64>,
}

impl Usage {
    /// Every counter beside its seat-record name, in [`USAGE_KEYS`] order.
    fn counters(&mut self) -> [(&mut Option<u64>, &'static str); 7] {
        [
            (&mut self.input, USAGE_KEYS[0]),
            (&mut self.output, USAGE_KEYS[1]),
            (&mut self.cache_read, USAGE_KEYS[2]),
            (&mut self.cache_write, USAGE_KEYS[3]),
            (&mut self.cache_write_5m, USAGE_KEYS[4]),
            (&mut self.cache_write_1h, USAGE_KEYS[5]),
            (&mut self.reasoning, USAGE_KEYS[6]),
        ]
    }

    fn from_record(record: &Value) -> Self {
        let mut usage = Self::default();
        usage.add_record(record);
        enforce_cache_write_tiers(
            usage.cache_write,
            &mut usage.cache_write_5m,
            &mut usage.cache_write_1h,
        );
        usage
    }

    fn add_record(&mut self, record: &Value) {
        for (total, key) in self.counters() {
            if let Some(value) = record.get(key).and_then(Value::as_u64) {
                *total = Some(total.unwrap_or_default().saturating_add(value));
            }
        }
    }

    /// Every counter, in [`USAGE_KEYS`] order.
    pub(crate) fn counts(&self) -> [Option<u64>; 7] {
        [
            self.input,
            self.output,
            self.cache_read,
            self.cache_write,
            self.cache_write_5m,
            self.cache_write_1h,
            self.reasoning,
        ]
    }

    /// One list, as `add_record` and `merge` below already read one:
    /// every counter this record can hold, asked the same question.
    /// A `||` chain would make each counter its own branch and claim
    /// a harness shape nobody reports — "cache writes and nothing
    /// else" — as a case worth proving.
    fn has_any(&self) -> bool {
        self.counts().iter().any(Option::is_some)
    }

    fn merge(&mut self, other: &Self) {
        for (total, value) in [
            (&mut self.input, other.input),
            (&mut self.output, other.output),
            (&mut self.cache_read, other.cache_read),
            (&mut self.cache_write, other.cache_write),
            (&mut self.cache_write_5m, other.cache_write_5m),
            (&mut self.cache_write_1h, other.cache_write_1h),
            (&mut self.reasoning, other.reasoning),
        ] {
            if let Some(value) = value {
                *total = Some(total.unwrap_or_default().saturating_add(value));
            }
        }
    }
}

/// A cost, the same by its bits alone: a result reporting -0.0 where an
/// effect's records priced nothing replaces the 0.0 it equals as a float,
/// so the row that keeps it is not the row it was.
#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(transparent)]
pub(crate) struct Cost(pub(crate) f64);

impl PartialEq for Cost {
    fn eq(&self, other: &Cost) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

/// Per-model token and cost breakdown reported on a finishing checkpoint or result.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct ModelUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reasoning_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cost_usd: Option<Cost>,
}

impl ModelUsage {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn merge(&mut self, other: &Self) {
        for (total, value) in [
            (&mut self.input_tokens, other.input_tokens),
            (&mut self.output_tokens, other.output_tokens),
            (&mut self.cache_read_tokens, other.cache_read_tokens),
            (&mut self.cache_write_tokens, other.cache_write_tokens),
            (
                &mut self.reasoning_output_tokens,
                other.reasoning_output_tokens,
            ),
        ] {
            if let Some(value) = value {
                *total = Some(total.unwrap_or_default().saturating_add(value));
            }
        }
        if let Some(cost) = other.cost_usd {
            self.cost_usd = Some(match self.cost_usd {
                Some(existing) => Cost(existing.0 + cost.0),
                None => cost,
            });
        }
    }
}

fn read_model_usage(record: &Value) -> BTreeMap<String, ModelUsage> {
    let Some(map) = record.get("model_usage").and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (model, entry) in map {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let usage = ModelUsage {
            input_tokens: obj.get("input_tokens").and_then(Value::as_u64),
            output_tokens: obj.get("output_tokens").and_then(Value::as_u64),
            cache_read_tokens: obj.get("cache_read_tokens").and_then(Value::as_u64),
            cache_write_tokens: obj.get("cache_write_tokens").and_then(Value::as_u64),
            reasoning_output_tokens: obj.get("reasoning_output_tokens").and_then(Value::as_u64),
            // `serde_json` numbers are always finite (invariant pinned by
            // `seat_costs_model_usage_edge_cases`), so `as_f64()` cannot yield
            // NaN or infinity.
            cost_usd: obj
                .get("cost_usd")
                .and_then(Value::as_f64)
                .filter(|c| *c >= 0.0)
                .map(Cost),
        };
        if !usage.is_empty() {
            out.insert(model.clone(), usage);
        }
    }
    out
}

fn merge_model_usage(
    target: &mut BTreeMap<String, ModelUsage>,
    source: &BTreeMap<String, ModelUsage>,
) {
    for (model, usage) in source {
        target
            .entry(model.clone())
            .and_modify(|existing| existing.merge(usage))
            .or_insert_with(|| usage.clone());
    }
}

/// One effect's accounting, as its events fold it in journal order.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct EffectAccounting {
    pub(crate) attempts: u64,
    pub(crate) turns: u64,
    pub(crate) cost: Cost,
    pub(crate) models: BTreeSet<String>,
    /// The efforts this effect was CONFIGURED with, gathered exactly
    /// as the models beside them are: both harnesses that echo one
    /// write it per turn, so an effect that changed level mid-thread
    /// reports both rather than the last.
    pub(crate) efforts: BTreeSet<String>,
    /// The boundaries the records that name a model carry beside it
    /// (decision 0046 ruling 3; design DD19), gathered exactly as
    /// the models are: from the seat records themselves, never from
    /// the `effect/started` entries (design DD14).
    pub(crate) boundaries: BTreeSet<String>,
    pub(crate) turns_usage: Usage,
    pub(crate) finishing_usage: Usage,
    pub(crate) model_usage: BTreeMap<String, ModelUsage>,
}

/// The word a record carries beside its model, if it names one: a
/// record without a model carries no boundary a reader may trust
/// (design DD19), so the pair is read together.
fn boundary_beside_model(record: &Value) -> Option<&str> {
    record.get("model").and_then(Value::as_str)?;
    record.get("boundary").and_then(Value::as_str)
}

/// Per-member token and model accounting within a single attempt of an effect:
/// a panel's members each keep their own turns/finishing usage and `model_usage`
/// so a second member's finishing checkpoint accumulates alongside the first
/// instead of overwriting it, while a repeated finishing checkpoint for the same
/// member replaces only that member's finishing state.
fn validated_cache_tiers(usage: &Usage) -> TokenUsage {
    let mut write_5m = usage.cache_write_5m;
    let mut write_1h = usage.cache_write_1h;
    enforce_cache_write_tiers(usage.cache_write, &mut write_5m, &mut write_1h);
    TokenUsage {
        cache_write_tokens: usage.cache_write,
        cache_write_5m_tokens: write_5m,
        cache_write_1h_tokens: write_1h,
        ..TokenUsage::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct MemberAttempt {
    turns_usage: Usage,
    last_turn: Option<Meter>,
    finishing_usage: Usage,
    finishing_settles: bool,
    model_usage: BTreeMap<String, ModelUsage>,
}

impl MemberAttempt {
    fn effective_usage(&self) -> Usage {
        if !self.turns_usage.has_any() {
            return self.finishing_usage.clone();
        }
        let mut out = self.turns_usage.clone();
        let turns = validated_cache_tiers(&out);
        out.cache_write_5m = turns.cache_write_5m_tokens;
        out.cache_write_1h = turns.cache_write_1h_tokens;
        if !self.finishing_settles {
            return out;
        }
        out.output = self.finishing_usage.output;
        out.reasoning = self.finishing_usage.reasoning;
        let finish = validated_cache_tiers(&self.finishing_usage);
        if settles_cache_tiers(
            turns.cache_write_tokens,
            has_cache_write_tiers(&turns),
            Some(&finish),
        ) {
            out.cache_write = finish.cache_write_tokens;
            out.cache_write_5m = finish.cache_write_5m_tokens;
            out.cache_write_1h = finish.cache_write_1h_tokens;
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AttemptKey {
    Named(String, Opening),
    Unnamed(u64),
}

#[derive(Debug, Clone, Default, PartialEq)]
struct AttemptBucket {
    members: BTreeMap<Option<String>, MemberAttempt>,
    seen: u8,
}

impl AttemptBucket {
    const FINISHING_USAGE: u8 = 1 << 0;
    const MODEL_USAGE: u8 = 1 << 1;
    const TURNS: u8 = 1 << 2;
    const COST: u8 = 1 << 3;
    const LEGACY_USAGE: u8 = 1 << 4;

    fn has_any_turns(&self) -> bool {
        self.members
            .values()
            .any(|member| member.turns_usage.has_any())
    }

    fn mark(&mut self, flag: u8) {
        self.seen |= flag;
    }

    fn has(&self, flag: u8) -> bool {
        self.seen & flag != 0
    }
}

/// Per-attempt checkpoint state for one effect, keyed by `attempt_id` so
/// interleaved late checkpoints stay on their own attempt while per-attempt
/// turn deduplication, turn precedence, panel-member finishing checkpoints,
/// and result fallbacks are resolved per attempt and summed cleanly across attempts.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AttemptState {
    buckets: Vec<(AttemptKey, AttemptBucket)>,
    openings: OpeningTracker,
    last_started: Option<AttemptKey>,
    next_unnamed: u64,
}

impl AttemptState {
    fn bucket(&mut self, key: AttemptKey) -> &mut AttemptBucket {
        if let Some(pos) = self.buckets.iter().position(|(k, _)| *k == key) {
            return &mut self.buckets[pos].1;
        }
        self.buckets.push((key, AttemptBucket::default()));
        &mut self.buckets.last_mut().expect("just pushed").1
    }

    fn start_attempt(&mut self, attempt_id: Option<&str>, event: &EventEnvelope) {
        let key = match attempt_id {
            Some(id) => {
                self.openings.start(id, event);
                AttemptKey::Named(id.to_string(), self.openings.generation(id, None))
            }
            None => {
                self.next_unnamed += 1;
                AttemptKey::Unnamed(self.next_unnamed)
            }
        };
        self.bucket(key.clone());
        self.last_started = Some(key);
    }

    /// Move the finishing session flag off earlier openings of `(attempt_id, member)`
    /// when a reopened opening records a finishing checkpoint, matching
    /// `summary/checkpoint.rs`, `summary/site.rs`, and `SeatRow`.
    fn clear_earlier_finishing(
        &mut self,
        attempt_id: Option<&str>,
        member: &Option<String>,
    ) -> bool {
        let Some(id) = attempt_id else {
            return false;
        };
        let current = self.openings.generation(id, member.as_deref());
        let mut cleared = false;
        for (key, bucket) in &mut self.buckets {
            if !matches!(key, AttemptKey::Named(other, gen) if other == id && *gen < current) {
                continue;
            }
            let Some(entry) = bucket.members.get_mut(member) else {
                continue;
            };
            if entry.finishing_usage.has_any() || entry.finishing_settles {
                entry.finishing_usage = Usage::default();
                entry.finishing_settles = false;
                cleared = true;
            }
        }
        cleared
    }

    fn bucket_for(&mut self, attempt_id: Option<&str>, member: Option<&str>) -> &mut AttemptBucket {
        let key = match attempt_id {
            Some(id) => AttemptKey::Named(id.to_string(), self.openings.generation(id, member)),
            None => self.last_started.clone().unwrap_or(AttemptKey::Unnamed(0)),
        };
        self.bucket(key)
    }

    fn sync(&self, accounting: &mut EffectAccounting) {
        let mut total_usage = Usage::default();
        let mut total_models = BTreeMap::new();
        let mut has_turns = false;
        for (_, bucket) in &self.buckets {
            for member in bucket.members.values() {
                if member.turns_usage.has_any() {
                    has_turns = true;
                }
                total_usage.merge(&member.effective_usage());
                merge_model_usage(&mut total_models, &member.model_usage);
            }
        }
        enforce_cache_write_tiers(
            total_usage.cache_write,
            &mut total_usage.cache_write_5m,
            &mut total_usage.cache_write_1h,
        );
        if has_turns {
            accounting.turns_usage = total_usage;
            accounting.finishing_usage = Usage::default();
        } else {
            accounting.turns_usage = Usage::default();
            accounting.finishing_usage = total_usage;
        }
        accounting.model_usage = total_models;
    }
}

fn record_checkpoint_usage(bucket: &mut AttemptBucket, checkpoint: &Value) -> bool {
    let step = checkpoint.get("step").and_then(Value::as_str);
    let member_key = field(checkpoint, "member").map(str::to_string);
    if is_turn_step(step) {
        let meter = Meter::of(checkpoint);
        if !meter.metered() {
            return false;
        }
        let member = bucket.members.entry(member_key).or_default();
        if member.last_turn.as_ref() == Some(&meter) {
            return false;
        }
        member.last_turn = Some(meter);
        member.turns_usage.merge(&Usage::from_record(checkpoint));
        return true;
    }
    if is_finishing_step(step) {
        let mut changed = false;
        let usage = Usage::from_record(checkpoint);
        if usage.has_any() {
            let settles = is_settling_finishing_step(step) && usage.output.is_some();
            let member = bucket.members.entry(member_key.clone()).or_default();
            member.finishing_usage = usage;
            member.finishing_settles = settles;
            bucket.mark(AttemptBucket::FINISHING_USAGE);
            changed = true;
        }
        let models = read_model_usage(checkpoint);
        if !models.is_empty() {
            bucket.members.entry(member_key).or_default().model_usage = models;
            bucket.mark(AttemptBucket::MODEL_USAGE);
            changed = true;
        }
        return changed;
    }
    if !is_session_started(step) && !bucket.has(AttemptBucket::FINISHING_USAGE) {
        let usage = Usage::from_record(checkpoint);
        if usage.has_any() {
            let member = bucket.members.entry(member_key).or_default();
            member.finishing_usage = usage;
            member.finishing_settles = false;
            bucket.mark(AttemptBucket::LEGACY_USAGE);
            return true;
        }
    }
    false
}

impl EffectAccounting {
    /// One event of a seated effect: a start is an attempt, and its
    /// checkpoints and results are read; no other event is.
    pub(crate) fn note(&mut self, event: &EventEnvelope, attempt: &mut AttemptState) {
        let payload = &event.payload;
        let attempt_id = field(payload, "attempt_id");
        match event.event_type {
            EventType::EffectStarted => {
                self.attempts += 1;
                attempt.start_attempt(attempt_id, event);
            }
            EventType::EffectCheckpointed => {
                self.add_checkpoint(attempt_id, &payload["checkpoint"], attempt);
            }
            EventType::EffectSucceeded => {
                self.add_result(attempt_id, &payload["result"], attempt);
            }
            EventType::RunStarted
            | EventType::PhaseEntered
            | EventType::EffectRequested
            | EventType::EffectFailed
            | EventType::EffectIndeterminate
            | EventType::TransitionDecided
            | EventType::OperatorCommanded
            | EventType::OperatorAccepted
            | EventType::OperatorRejected
            | EventType::RunParked
            | EventType::RunCompleted
            | EventType::RunStopped => {}
        }
    }

    /// The model, the boundary beside it and the effort a checkpoint or
    /// a result names.
    fn add_claims(&mut self, record: &Value) {
        if let Some(model) = record.get("model").and_then(Value::as_str) {
            self.models.insert(model.to_string());
        }
        if let Some(boundary) = boundary_beside_model(record) {
            self.boundaries.insert(boundary.to_string());
        }
        if let Some(effort) = record.get("effort").and_then(Value::as_str) {
            self.efforts.insert(effort.to_string());
        }
    }

    fn add_checkpoint(
        &mut self,
        attempt_id: Option<&str>,
        checkpoint: &Value,
        attempt: &mut AttemptState,
    ) {
        // The contract bounds a count below and never above, so a sum
        // past `u64::MAX` saturates as the token counts do: a sealed
        // journal folds, never panics or wraps (decision 0071 ruling 8).
        let turns = checkpoint
            .get("num_turns")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let member = field(checkpoint, "member");
        let bucket = attempt.bucket_for(attempt_id, member);
        if turns > 0 {
            self.turns = self.turns.saturating_add(turns);
            bucket.mark(AttemptBucket::TURNS);
        }
        // Every attempt's report is summed: the rule the
        // view states once, and reads as its `cost` (#376).
        if let Some(cost) = reported_cost(checkpoint) {
            self.cost.0 += cost;
            if cost != 0.0 {
                bucket.mark(AttemptBucket::COST);
            }
        }
        self.add_claims(checkpoint);
        let mut changed = record_checkpoint_usage(bucket, checkpoint);
        let step = checkpoint.get("step").and_then(Value::as_str);
        if is_finishing_step(step) {
            let member = field(checkpoint, "member").map(str::to_string);
            changed |= attempt.clear_earlier_finishing(attempt_id, &member);
        }
        if changed {
            attempt.sync(self);
        }
    }

    fn add_result(&mut self, attempt_id: Option<&str>, result: &Value, attempt: &mut AttemptState) {
        self.add_claims(result);
        let bucket = attempt.bucket_for(attempt_id, None);
        let mut changed = false;
        if !bucket.has(AttemptBucket::FINISHING_USAGE)
            && !bucket.has(AttemptBucket::LEGACY_USAGE)
            && !bucket.has_any_turns()
        {
            let usage = Usage::from_record(result);
            if usage.has_any() {
                let member = bucket.members.entry(None).or_default();
                member.finishing_usage = usage;
                member.finishing_settles = false;
                changed = true;
            }
        }
        if !bucket.has(AttemptBucket::MODEL_USAGE) {
            let models = read_model_usage(result);
            if !models.is_empty() {
                merge_model_usage(
                    &mut bucket.members.entry(None).or_default().model_usage,
                    &models,
                );
                changed = true;
            }
        }
        let need_turns = !bucket.has(AttemptBucket::TURNS);
        let need_cost = !bucket.has(AttemptBucket::COST);
        if changed {
            attempt.sync(self);
        }
        if need_turns {
            let turns = result.get("num_turns").and_then(Value::as_u64).unwrap_or(0);
            self.turns = self.turns.saturating_add(turns);
        }
        if need_cost {
            if let Some(cost) = reported_cost(result) {
                if self.cost.0 == 0.0 {
                    self.cost.0 = cost;
                } else {
                    self.cost.0 += cost;
                }
            }
        }
    }
}

/// Each seated effect's accounting, by effect id, beside the seat the
/// last `effect/requested` naming one names: attempts from
/// `effect/started`, turns, cost and usage from the checkpoints and the
/// result. Evidence for an effect no request seated is not read.
fn effects_of(
    events: &[EventEnvelope],
) -> BTreeMap<String, (String, EffectAccounting, AttemptState)> {
    let mut effects: BTreeMap<String, (String, EffectAccounting, AttemptState)> = BTreeMap::new();
    for event in events {
        let payload = &event.payload;
        let id = field(payload, "effect_id");
        if event.event_type == EventType::EffectRequested {
            if let (Some(id), Some(seat)) = (id, field(payload, "seat")) {
                let effect = effects.entry(id.to_string()).or_default();
                effect.0 = seat.to_string();
            }
            continue;
        }
        if let Some((_, accounting, attempt)) = id.and_then(|id| effects.get_mut(id)) {
            accounting.note(event, attempt);
        }
    }
    effects
}

#[derive(Default)]
struct SeatAccounting {
    attempts: u64,
    turns: u64,
    cost: f64,
    models: BTreeSet<String>,
    efforts: BTreeSet<String>,
    boundaries: BTreeSet<String>,
    usage: Usage,
    model_usage: BTreeMap<String, ModelUsage>,
}

impl SeatAccounting {
    fn add(&mut self, effect: &EffectAccounting) {
        self.attempts = self.attempts.saturating_add(effect.attempts);
        self.turns = self.turns.saturating_add(effect.turns);
        self.cost += effect.cost.0;
        self.models.extend(effect.models.iter().cloned());
        self.efforts.extend(effect.efforts.iter().cloned());
        self.boundaries.extend(effect.boundaries.iter().cloned());
        self.usage.merge(if effect.turns_usage.has_any() {
            &effect.turns_usage
        } else {
            &effect.finishing_usage
        });
        merge_model_usage(&mut self.model_usage, &effect.model_usage);
    }
}

/// The sentinels of decision 0031 are what a harness reports when it
/// names no model. A seat that also served a real model reports that one
/// alone; a seat that only ever reported a sentinel keeps the sentinel.
/// The same reduction serves both axes: decision 0035 reuses 0031's two
/// sentinels for the effort rather than inventing a second pair, so "a
/// real value outranks a sentinel, and a seat that only ever reported a
/// sentinel keeps it" is one rule stated once.
/// The boundary is reduced by the same rule (decision 0046 ruling 3),
/// with its own word for the empty set: `not recorded` is an explicit
/// absence — a journal written before the boundary was named — and never
/// a default.
fn reduce(mut values: BTreeSet<String>, none: &str) -> String {
    let mut named = values.clone();
    named.remove("not reported");
    named.remove("not applicable");
    if !named.is_empty() {
        values = named;
    }
    // One value joins as itself.
    match values.len() {
        0 => none.to_string(),
        _ => values.into_iter().collect::<Vec<_>>().join(", "),
    }
}

/// One seat's record, as `brokkr stats costs` and `brokkr runs compare` print it,
/// equal to another only where its cost is the other's by its bits.
#[derive(Debug, PartialEq, Serialize)]
pub struct SeatCost {
    attempts: u64,
    turns: u64,
    cost_usd: Cost,
    // `model` is the provider's claim, not proof (decision
    // 0035 ruling 2); `boundary` beside it is the plain word
    // its hands stood behind (decision 0046 ruling 3);
    // `effort` is configuration, never a report of what the
    // model did. The one figure here that meters that is
    // `reasoning_output_tokens`.
    model: String,
    boundary: String,
    effort: String,
    #[serde(flatten)]
    usage: Usage,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    model_usage: BTreeMap<String, ModelUsage>,
}

impl SeatCost {
    fn of(mut accounting: SeatAccounting) -> SeatCost {
        enforce_cache_write_tiers(
            accounting.usage.cache_write,
            &mut accounting.usage.cache_write_5m,
            &mut accounting.usage.cache_write_1h,
        );
        SeatCost {
            attempts: accounting.attempts,
            turns: accounting.turns,
            cost_usd: Cost(accounting.cost),
            model: reduce(accounting.models, "not reported"),
            boundary: reduce(accounting.boundaries, "not recorded"),
            effort: reduce(accounting.efforts, "not reported"),
            usage: accounting.usage,
            model_usage: accounting.model_usage,
        }
    }
}

/// Each seat's record and the total cost, from `effects`, each seated
/// effect's seat and accounting in effect id order: the one sum
/// [`seat_costs`] and the rows' reader make.
pub(crate) fn summed<'a>(
    effects: impl Iterator<Item = (&'a str, &'a EffectAccounting)>,
) -> (BTreeMap<String, SeatCost>, f64) {
    let mut seats: BTreeMap<String, SeatAccounting> = BTreeMap::new();
    for (seat, effect) in effects {
        seats.entry(seat.to_string()).or_default().add(effect);
    }
    let total: f64 = seats.values().map(|seat| seat.cost).sum();
    let report = seats
        .into_iter()
        .map(|(seat, accounting)| (seat, SeatCost::of(accounting)))
        .collect();
    (report, total)
}

/// Per-seat attempts/turns/cost/token usage from the journal — the aggregation
/// shared by `brokkr stats costs` and `brokkr runs compare`: attempts from
/// `effect/started` joined through `effect/requested.seat`, turns and
/// cost from `effect/checkpointed` payloads. Returns the per-seat
/// report map and the total cost.
pub fn seat_costs(events: &[EventEnvelope]) -> (BTreeMap<String, SeatCost>, f64) {
    let effects = effects_of(events);
    summed(
        effects
            .values()
            .map(|(seat, accounting, _)| (seat.as_str(), accounting)),
    )
}

#[cfg(test)]
mod tests;
