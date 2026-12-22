//! What a seat's records report of a harness that bills in credits
//! (decision 0179): the credits spent, the requests they were billed for
//! and the latest share of the model's context window in use.
//!
//! A turn row carries its own request's `credits`, once; a session record or
//! a result carries `total_credits`, over every request of the invocation. A
//! total therefore settles the turns of its opening and member rather than
//! adding to them, and the turns stand alone where no total was written. As
//! dollars are, totals are summed over every opening of every attempt.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{AttemptState, Cost, EffectAccounting};
use crate::seat::meter::is_turn_step;

/// Credits and the requests they were billed for, each `None` where no
/// record reported it: an unknown is never a zero.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Billing {
    pub(crate) credits: Option<Cost>,
    pub(crate) billed_requests: Option<u64>,
}

/// The latest context usage ratio reported, beside the seq that stated it.
pub(crate) type Context = Option<(u64, Cost)>;

/// `record`'s number at `key`, where it is above zero.
pub(super) fn positive(record: &Value, key: &str) -> Option<Cost> {
    let amount = record.get(key)?.as_f64()?;
    (amount > 0.0).then_some(Cost(amount))
}

/// Add a reported figure to a total no record may have opened yet.
pub(super) fn add_credits(total: &mut Option<Cost>, credits: Option<Cost>) {
    if let Some(Cost(credits)) = credits {
        *total = Some(Cost(total.unwrap_or_default().0 + credits));
    }
}

impl Billing {
    fn read(record: &Value, credits: &str) -> Self {
        Self {
            credits: positive(record, credits),
            billed_requests: record.get("billed_requests").and_then(Value::as_u64),
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        add_credits(&mut self.credits, other.credits);
        crate::seat::add_token(&mut self.billed_requests, other.billed_requests);
    }
}

/// One opening's records of one member: its turns' sum, and its totals'.
#[derive(Debug, Clone, Default, PartialEq)]
struct Site {
    turns: Billing,
    settled: Billing,
}

impl Site {
    fn effective(&self) -> Billing {
        Billing {
            credits: self.settled.credits.or(self.turns.credits),
            billed_requests: self.settled.billed_requests.or(self.turns.billed_requests),
        }
    }
}

/// Each opening's and member's records, in the order their amounts are
/// summed. An opening is its bucket's place in [`AttemptState`].
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct BillingSites(BTreeMap<(usize, Option<String>), Site>);

impl BillingSites {
    fn total(&self) -> Billing {
        let mut total = Billing::default();
        for site in self.0.values() {
            total.merge(site.effective());
        }
        total
    }

    /// Whether a record of `opening` settled `step`'s member, or any member
    /// where the result names no step.
    fn settled(&self, opening: usize, step: Option<&str>) -> bool {
        self.0
            .range((opening, None)..(opening + 1, None))
            .filter(|((_, member), _)| step.is_none() || member.as_deref() == step)
            .any(|(_, site)| site.settled != Billing::default())
    }
}

impl AttemptState {
    /// A checkpoint of `member` in `opening`: a turn's own credits, or any
    /// other record's total.
    pub(super) fn bill_checkpoint(
        &mut self,
        (opening, member): (usize, &Option<String>),
        checkpoint: &Value,
        accounting: &mut EffectAccounting,
    ) {
        let turn = is_turn_step(checkpoint.get("step").and_then(Value::as_str));
        let billing = Billing::read(checkpoint, if turn { "credits" } else { "total_credits" });
        if billing == Billing::default() {
            return;
        }
        let site = self.billing.0.entry((opening, member.clone())).or_default();
        if turn {
            site.turns.merge(billing);
        } else {
            site.settled.merge(billing);
        }
        accounting.billing = self.billing.total();
    }

    /// A result of `step` in `opening`: the fallback for an opening whose
    /// session record told no total, as its cost is.
    pub(super) fn bill_result(
        &mut self,
        (opening, step): (usize, Option<&str>),
        result: &Value,
        accounting: &mut EffectAccounting,
    ) {
        let billing = Billing::read(result, "total_credits");
        if billing == Billing::default() || self.billing.settled(opening, step) {
            return;
        }
        let site = (opening, step.map(str::to_string));
        self.billing.0.entry(site).or_default().settled = billing;
        accounting.billing = self.billing.total();
    }
}

/// The later of two readings, by the seq that stated each.
pub(super) fn later(one: Context, other: Context) -> Context {
    match (one, other) {
        (Some(one), Some(other)) => Some(if other.0 >= one.0 { other } else { one }),
        (one, other) => one.or(other),
    }
}

#[cfg(test)]
mod tests;
