//! Persistence helpers for [`EffectAccounting`] inside [`super::SeatRow`]:
//! canonical set serialization, bitwise-exact `model_usage` serialization, and
//! strict read-back validation.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{both, entries, kept};
use crate::seat::costs::{Billing, Context, Cost, EffectAccounting, ModelFold, ModelUsage, Usage};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeptModelUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cost_bits: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    credits_bits: Option<u64>,
}

impl KeptModelUsage {
    fn from_usage(usage: &ModelUsage) -> Self {
        Self {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_write_tokens,
            reasoning_output_tokens: usage.reasoning_output_tokens,
            cost_bits: usage.cost_usd.map(|c| c.0.to_bits()),
            credits_bits: usage.credits.map(|c| c.0.to_bits()),
        }
    }

    fn into_usage(self) -> Option<ModelUsage> {
        let cost_usd = summed(self.cost_bits, |cost| cost >= 0.0)?;
        let credits = summed(self.credits_bits, |credits| credits > 0.0)?;
        let usage = ModelUsage {
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            reasoning_output_tokens: self.reasoning_output_tokens,
            cost_usd,
            credits,
            #[cfg(test)]
            clones: Default::default(),
        };
        (!usage.is_empty()).then_some(usage)
    }
}

/// A summed figure by its bits, or `None` where `admits` refuses it. A sum
/// can overflow finite `f64` to `+inf` (just like `spent` and `costs_cost`),
/// never to `NaN`, which no comparison admits.
fn summed(bits: Option<u64>, admits: fn(f64) -> bool) -> Option<Option<Cost>> {
    match bits.map(f64::from_bits) {
        Some(figure) if !admits(figure) => None,
        figure => Some(figure.map(Cost)),
    }
}

/// Canonical JSON text for a non-empty `model_usage` map, or `None` when empty.
pub(super) fn kept_model_usage(models: &BTreeMap<String, ModelUsage>) -> Option<String> {
    if models.is_empty() {
        return None;
    }
    let kept: BTreeMap<&str, KeptModelUsage> = models
        .iter()
        .map(|(k, v)| (k.as_str(), KeptModelUsage::from_usage(v)))
        .collect();
    serde_json::to_string(&kept).ok()
}

/// Read back a `costs_model_usage` column, requiring exact canonical round-trip.
pub(super) fn parse_model_usage(text: Option<String>) -> Option<BTreeMap<String, ModelUsage>> {
    let Some(raw) = text else {
        return Some(BTreeMap::new());
    };
    let parsed: BTreeMap<String, KeptModelUsage> = serde_json::from_str(&raw).ok()?;
    let mut models = BTreeMap::new();
    for (name, entry) in parsed {
        models.insert(name, entry.into_usage()?);
    }
    (kept_model_usage(&models).as_deref() == Some(raw.as_str())).then_some(models)
}

/// The set a column [`super::Put::costs`] keeps holds, none for `None`, or
/// `None` where its entries are cut short, out of order or not each once.
fn set(text: Option<String>) -> Option<BTreeSet<String>> {
    let read = text.as_deref().map_or(Some(Vec::new()), entries)?;
    let set: BTreeSet<String> = read.into_iter().map(str::to_string).collect();
    (kept(set.iter().map(String::as_str)) == text).then_some(set)
}

/// What a harness that bills in credits reported, as its columns hold it:
/// the credits' bits, the billed requests, and the context ratio's seq and
/// bits.
pub(super) type Billed = [Option<u64>; 4];

/// The billing columns' values, [`super::Put::costs`]' last four.
pub(super) fn kept_billing(costs: &EffectAccounting) -> Billed {
    let bits = |figure: Cost| figure.0.to_bits();
    [
        costs.billing.credits.map(bits),
        costs.billing.billed_requests,
        costs.context.map(|(seq, _)| seq),
        costs.context.map(|(_, ratio)| bits(ratio)),
    ]
}

/// Read [`kept_billing`]'s columns back: each amount above zero, and a
/// ratio only beside the seq that stated it.
fn billing([credits, billed_requests, seq, ratio]: Billed) -> Option<(Billing, Context)> {
    let positive = |figure| figure > 0.0;
    let billing = Billing {
        credits: summed(credits, positive)?,
        billed_requests,
    };
    Some((billing, both(seq, summed(ratio, positive)?)?))
}

/// The accounting its columns hold, [`super::Take::costs`]' read: its counts
/// and cost, its sets' columns, its counters, its per-model breakdown and
/// its billing.
pub(super) fn accounting(
    counted: Option<((u64, u64), f64)>,
    sets: [Option<String>; 3],
    usages: [Usage; 2],
    model_usage: Option<String>,
    billed: Billed,
) -> Option<Option<EffectAccounting>> {
    let Some(((attempts, turns), cost)) = counted else {
        let none = [None, None, None];
        return (sets == none
            && usages == [Usage::default(), Usage::default()]
            && model_usage.is_none()
            && billed == [None; 4])
            .then_some(None);
    };
    let [models, efforts, boundaries] = sets;
    let [turns_usage, finishing_usage] = usages;
    let (billing, context) = billing(billed)?;
    Some(Some(EffectAccounting {
        attempts,
        turns,
        cost: Cost(cost),
        models: set(models)?,
        efforts: set(efforts)?,
        boundaries: set(boundaries)?,
        turns_usage,
        finishing_usage,
        model_usage: ModelFold::from_kept(parse_model_usage(model_usage)?),
        billing,
        context,
    }))
}
