//! What `brokkr stats costs` and `brokkr runs compare` print of each seat: its
//! attempts, turns, cost and token usage, and the models, efforts and
//! boundaries its records name (#351). Each effect's accounting is folded
//! here once (decision 0071 ruling 5), from the journal for
//! [`seat_costs`] and by the writer's seat projection, which keeps it on
//! its request's own row (decision 0089 slice 3), so the rows read back
//! the seats `seat_costs` gives ([`row::costs`](crate::seat::row::costs)).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::envelope::{EventEnvelope, EventType};
use crate::residual::text as field;
mod attempts;
mod billing;
mod model_fold;

pub(crate) use attempts::AttemptState;
pub(crate) use billing::{Billing, Context};
pub(crate) use model_fold::ModelFold;
#[cfg(test)]
use tests::TestCounter;

use crate::seat::meter::is_finishing_step;
use crate::seat::{enforce_cache_write_tiers, reported_cost};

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

/// Each counter prints under its [`USAGE_KEYS`] name. The input and output
/// totals print [`NOT_REPORTED`] where no record reported one, and each other
/// counter prints only when a record reported it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Usage {
    #[serde(rename = "input_tokens", serialize_with = "reported")]
    pub(crate) input: Option<u64>,
    #[serde(rename = "output_tokens", serialize_with = "reported")]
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
    #[cfg(test)]
    #[serde(skip)]
    pub(super) merges: TestCounter,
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
        #[cfg(test)]
        self.merges.inc();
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

/// Decision 0031's sentinel: what a readout prints of a figure no record
/// reported. An unknown is never a zero.
const NOT_REPORTED: &str = "not reported";

/// `figure` as a readout prints it: its value, or [`NOT_REPORTED`].
pub fn reported<T: Serialize, S: Serializer>(
    figure: &Option<T>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match figure {
        Some(figure) => figure.serialize(serializer),
        None => serializer.serialize_str(NOT_REPORTED),
    }
}

/// The dollars `sum` holds, or `None` where no record priced anything: every
/// seat-record contract refuses a `total_cost_usd` of zero, so a sum of zero
/// is the sum of no report.
pub fn priced(sum: f64) -> Option<f64> {
    (sum != 0.0).then_some(sum)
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

/// Per-model token, cost and credit breakdown reported on a finishing checkpoint or result.
#[derive(Debug, Default, PartialEq, Serialize)]
#[cfg_attr(not(test), derive(Clone))]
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) credits: Option<Cost>,
    #[cfg(test)]
    #[serde(skip)]
    pub(super) clones: TestCounter,
}

#[cfg(test)]
impl Clone for ModelUsage {
    fn clone(&self) -> Self {
        self.clones.inc();
        Self {
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            reasoning_output_tokens: self.reasoning_output_tokens,
            cost_usd: self.cost_usd,
            credits: self.credits,
            clones: self.clones.clone(),
        }
    }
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
        billing::add_credits(&mut self.credits, other.credits);
    }

    /// Drop a sum past the largest finite figure, which no readout can
    /// print, and say whether anything is left.
    fn keep_finite(&mut self) -> bool {
        for figure in [&mut self.cost_usd, &mut self.credits] {
            *figure = figure.filter(|figure| figure.0.is_finite());
        }
        !self.is_empty()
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
            credits: billing::positive(entry, "credits"),
            #[cfg(test)]
            clones: TestCounter::default(),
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
    pub(crate) model_usage: ModelFold,
    pub(crate) billing: Billing,
    pub(crate) context: Context,
}

/// The word a record carries beside its model, if it names one: a
/// record without a model carries no boundary a reader may trust
/// (design DD19), so the pair is read together.
fn boundary_beside_model(record: &Value) -> Option<&str> {
    record.get("model").and_then(Value::as_str)?;
    record.get("boundary").and_then(Value::as_str)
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
                self.add_context(event.seq, &payload["checkpoint"]);
                self.add_checkpoint(attempt_id, &payload["checkpoint"], attempt);
            }
            EventType::EffectSucceeded => {
                self.add_context(event.seq, &payload["result"]);
                self.add_result(
                    attempt_id,
                    field(payload, "step"),
                    &payload["result"],
                    attempt,
                );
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

    /// The latest context usage ratio a record reported stands.
    fn add_context(&mut self, seq: u64, record: &Value) {
        let ratio = billing::positive(record, "context_usage_ratio");
        self.context = billing::later(self.context, ratio.map(|ratio| (seq, ratio)));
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
        let member = field(checkpoint, "member").map(str::to_string);
        let (idx, sited) = attempt.opening_for(attempt_id, member.as_deref());
        let member_key = (member.clone(), sited);
        let bucket = attempt.bucket_at_mut(idx);
        if turns > 0 {
            self.turns = self.turns.saturating_add(turns);
            bucket
                .members
                .entry(member_key.clone())
                .or_default()
                .seen_turns = true;
        }
        // Every attempt's report is summed: the rule the
        // view states once, and reads as its `cost` (#376).
        if let Some(cost) = reported_cost(checkpoint) {
            self.cost.0 += cost;
            if cost != 0.0 {
                bucket
                    .members
                    .entry(member_key.clone())
                    .or_default()
                    .seen_cost = true;
            }
        }
        self.add_claims(checkpoint);
        attempt.bill_checkpoint((idx, &member), checkpoint, self);
        let step = checkpoint.get("step").and_then(Value::as_str);
        let mut changed = if is_finishing_step(step) {
            attempt.clear_earlier_finishing(&member, idx, sited, &mut self.model_usage)
        } else {
            false
        };
        if attempt.record_checkpoint_usage(idx, member_key, checkpoint, &mut self.model_usage) {
            changed = true;
        }
        if changed {
            attempt.sync(self);
        }
    }

    fn add_result(
        &mut self,
        attempt_id: Option<&str>,
        step: Option<&str>,
        result: &Value,
        attempt: &mut AttemptState,
    ) {
        self.add_claims(result);
        let (idx, sited) = attempt.opening_for(attempt_id, step);
        attempt.bill_result((idx, step), result, self);
        let member_name = step.map(str::to_string);
        let bucket = attempt.bucket_at_mut(idx);
        let member_key = (member_name.clone(), sited);
        let mut finishing_usage = None;
        if !bucket.has_usage_for(step) {
            let usage = Usage::from_record(result);
            if usage.has_any() {
                let member = bucket.members.entry(member_key.clone()).or_default();
                member.finishing_usage = usage;
                finishing_usage = Some(member.bucket_usage());
            }
        }
        let models_added = !self.model_usage.has_usage_for(idx, step)
            && self
                .model_usage
                .set((idx, member_key.clone()), read_model_usage(result));
        if !bucket.has_turns_count_for(step) {
            let turns = result.get("num_turns").and_then(Value::as_u64).unwrap_or(0);
            if turns > 0 {
                self.turns = self.turns.saturating_add(turns);
                bucket
                    .members
                    .entry(member_key.clone())
                    .or_default()
                    .seen_turns = true;
            }
        }
        if !bucket.has_cost_for(step) {
            if let Some(cost) = reported_cost(result) {
                if self.cost.0 == 0.0 {
                    self.cost.0 = cost;
                } else {
                    self.cost.0 += cost;
                }
                if cost != 0.0 {
                    bucket
                        .members
                        .entry(member_key.clone())
                        .or_default()
                        .seen_cost = true;
                }
            }
        }
        if finishing_usage.is_some() || models_added {
            attempt.note_finishing(&member_name, idx, sited);
        }
        if let Some(member_usage) = finishing_usage {
            attempt.update_usage_tree(idx, &member_key, member_usage);
            attempt.sync(self);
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
    billing: Billing,
    context: Context,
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
        merge_model_usage(&mut self.model_usage, effect.model_usage.total().as_ref());
        self.billing.merge(effect.billing);
        self.context = billing::later(self.context, effect.context);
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
    // Dollars, where a record priced any: a harness that reports none
    // spent an unknown amount, never 0.
    #[serde(serialize_with = "reported")]
    cost_usd: Option<Cost>,
    // The harness's own billing unit beside its dollars, never converted
    // (decision 0179), and only where a record reported it.
    #[serde(skip_serializing_if = "Option::is_none")]
    credits: Option<Cost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    billed_requests: Option<u64>,
    /// The last share of the context window a record reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    context_usage_ratio: Option<Cost>,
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
        accounting
            .model_usage
            .retain(|_, usage| usage.keep_finite());
        let billing = accounting.billing;
        SeatCost {
            attempts: accounting.attempts,
            turns: accounting.turns,
            cost_usd: priced(accounting.cost).map(Cost),
            credits: billing.credits.filter(|credits| credits.0.is_finite()),
            billed_requests: billing.billed_requests,
            context_usage_ratio: accounting.context.map(|(_, ratio)| ratio),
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

/// The credits a run spent: over its seats, and by the model the harness
/// billed them to, under the harness's own name for it. Empty where no
/// record reported any.
#[derive(Debug, Default, PartialEq)]
pub struct RunCredits {
    pub total: Option<f64>,
    pub by_model: BTreeMap<String, f64>,
}

/// The [`RunCredits`] of a run's `seats`, summed in seat order.
pub fn run_credits(seats: &BTreeMap<String, SeatCost>) -> RunCredits {
    let mut run = RunCredits::default();
    for seat in seats.values() {
        if let Some(Cost(credits)) = seat.credits {
            *run.total.get_or_insert(0.0) += credits;
        }
        for (model, usage) in &seat.model_usage {
            if let Some(Cost(credits)) = usage.credits {
                *run.by_model.entry(model.clone()).or_default() += credits;
            }
        }
    }
    run
}

#[cfg(test)]
mod tests;
