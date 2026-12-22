//! What Qoder bills a turn (decision 0179): credits, on the one row of a
//! message that ends its request, and never a dollar or a token.
//!
//! Qoder writes a message as a row per content block, and only the last
//! carries `credits`, `original_credits`, `billable`, `request_id` and
//! `context_usage_ratio`. The Claude fold takes a message's usage from its
//! first row, so these are read here, each request once by its id. The first
//! checkpoint that row folds to carries its charge; the session record
//! carries the sums.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::adapters::claude_fold::MAX_MODEL_USAGE_ENTRIES;
use crate::adapters::row::{Ident, Row};
use crate::adapters::stream_turn::plain;

/// How far below the turns' own sum a session total may fall by rounding.
const ROUNDING: f64 = 1e-9;

/// Credits, over every request and by the internal code Qoder bills under.
#[derive(Debug, Clone, Default, PartialEq)]
struct Spent {
    total: f64,
    models: BTreeMap<String, f64>,
}

/// The turn's billing so far.
#[derive(Default)]
pub(super) struct Billing {
    /// Whether this launch rejoins a session. What `total_credits` covers
    /// then, the session or this turn, is not measured, so it is not read.
    warm: bool,
    seen: BTreeSet<Ident>,
    /// What the turn's own rows were billed.
    turns: Spent,
    /// What the last result said the session was billed.
    session: Option<Spent>,
    requests: u64,
    context: Option<f64>,
}

/// `row`'s number at `path`, where it is above zero.
fn positive(row: &Row<'_>, path: &str) -> Option<f64> {
    row.number(path).filter(|amount| *amount > 0.0)
}

/// The share of the context window `usage` states, where it is one.
fn context(usage: &Row<'_>) -> Option<f64> {
    positive(usage, "/context_usage_ratio").filter(|ratio| *ratio <= 1.0)
}

impl Billing {
    pub(super) fn of(warm: bool) -> Billing {
        Billing {
            warm,
            ..Billing::default()
        }
    }

    /// Read `row`'s charge, and return what its turn's checkpoint carries:
    /// nothing for a row that states none, or states a request again.
    pub(super) fn read(&mut self, row: &Row<'_>) -> Map<String, Value> {
        if row.is("/type", "result") {
            self.settle(row);
        }
        let usage = row.at("/message/usage");
        match usage.filter(|_| row.is("/type", "assistant")) {
            Some(usage) => self.charge(&usage, row.text("/message/model")),
            None => Map::new(),
        }
    }

    fn charge(&mut self, usage: &Row<'_>, model: Option<String>) -> Map<String, Value> {
        let mut charge = Map::new();
        let request = usage.ident("/request_id");
        if request.is_some_and(|request| !self.seen.insert(request)) {
            return charge;
        }
        let billable = usage.flag("/billable");
        let credits = positive(usage, "/credits").filter(|_| billable != Some(false));
        if let Some(credits) = credits {
            self.turns.total += credits;
            if let Some(model) = model.filter(|model| plain(model)) {
                *self.turns.models.entry(model).or_default() += credits;
            }
        }
        self.requests += u64::from(billable == Some(true));
        let ratio = context(usage);
        self.context = ratio.or(self.context);
        let figures = [
            ("credits", credits),
            ("original_credits", positive(usage, "/original_credits")),
            ("context_usage_ratio", ratio),
        ];
        for (key, figure) in figures {
            charge.extend(figure.map(|figure| (key.to_owned(), Value::from(figure))));
        }
        if billable == Some(true) {
            charge.insert("billed_requests".into(), Value::from(1));
        }
        charge
    }

    fn settle(&mut self, result: &Row<'_>) {
        self.context = result
            .at("/usage")
            .and_then(|usage| context(&usage))
            .or(self.context);
        let Some(total) = positive(result, "/total_credits").filter(|_| !self.warm) else {
            return;
        };
        let models = result.entries("/modelUsage").into_iter().flatten();
        let models = models.filter(|(model, _)| plain(model));
        self.session = Some(Spent {
            total,
            models: models
                .filter_map(|(model, usage)| Some((model, positive(&usage, "/credits")?)))
                .collect(),
        });
    }

    /// The credits spent: the session's own total, which also covers a
    /// request no row was written for, unless the rows were billed more.
    fn spent(&self) -> &Spent {
        let covers = |session: &&Spent| session.total + ROUNDING >= self.turns.total;
        self.session.as_ref().filter(covers).unwrap_or(&self.turns)
    }

    /// Write the sums over `meta`, the session record, once the shared fold
    /// has written its own; a figure Qoder never reported stays absent.
    pub(super) fn write(&self, meta: &mut Map<String, Value>) {
        let spent = self.spent();
        if spent.total > 0.0 {
            meta.insert("total_credits".into(), Value::from(spent.total));
        }
        if self.requests > 0 {
            meta.insert("billed_requests".into(), Value::from(self.requests));
        }
        if let Some(ratio) = self.context {
            meta.insert("context_usage_ratio".into(), Value::from(ratio));
        }
        if spent.models.is_empty() {
            return;
        }
        let reported = meta.get("model_usage").and_then(Value::as_object);
        let mut models = reported.cloned().unwrap_or_default();
        for (model, credits) in &spent.models {
            let usage = models
                .entry(model.clone())
                .or_insert_with(|| Value::Object(Map::new()));
            usage["credits"] = Value::from(*credits);
        }
        // A breakdown past the contract's bound is left out whole: a part
        // of it would read as all of it.
        if models.len() <= MAX_MODEL_USAGE_ENTRIES {
            meta.insert("model_usage".into(), Value::Object(models));
        }
    }
}
