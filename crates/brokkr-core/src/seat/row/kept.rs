//! A seat row as the store keeps it (decision 0089 ruling 1): each field
//! in a column of its own, in SQLite's own types, so the store writes and
//! reads a row knowing only its columns, and a row read back is the row
//! written. A value the projection keeps with the seq that stated it
//! keeps that seq in the column before it; a part read back as no row
//! writes is refused, so a row edited past its writer reads as none.
//! Counts are kept as their bits, `u64` as `i64`, so no count is cut, and
//! so are costs, `f64` as `i64`: SQLite keeps a whole-valued REAL as an
//! integer, which reads a cost of -0.0 back as +0.0. A record's cost is
//! finite, since its record's JSON can state no other, so a session's
//! cost reads back only finite; `spent` sums them, and two costs near
//! `f64::MAX` sum to an infinity, but finite terms never sum to a NaN, so
//! `spent` reads back finite or an infinity, and a NaN in either is no
//! row. An outcome column reads back only the words its writer writes,
//! the turns' meter only a turn's that carries tokens, and the session
//! meter only a record's that is no turn and settles only on its output;
//! a meter's total reads back only as its input and output sum to it. A
//! list is one column of length-prefixed entries, read back only as its
//! writer writes it (`listed`). An effect's accounting (`costed`) is kept
//! in columns of its own, its sets each a list in order and each entry
//! once, its cost summed as `spent` is: its start count, turns and cost
//! read back all or none, and none without the rest of it; on a request's
//! own row alone, and on every one naming a seat.

mod costs;

use std::collections::BTreeSet;

use self::costs::{accounting, kept_billing, kept_model_usage};
use super::listed::{entries, kept, Listed};
use super::{
    CarriedFrom, Carry, Finish, Last, Member, Outcome, Pin, Provider, SeatRow, Session, Stamp,
    Turned,
};
use crate::seat::costs::{EffectAccounting, Usage};
use crate::seat::meter::{Meter, Metering};
use crate::seat::{finish_usage, TokenUsage, Transcript};
use crate::stamp::parse_millis;
use crate::summary::{Bounded, MODEL_BYTES, NAME_BYTES};

/// One column's value, in the SQLite types a row is kept in.
#[derive(Debug, Clone, PartialEq)]
pub enum Datum {
    Null,
    Integer(i64),
    Text(String),
}

const INTEGER: &str = "INTEGER";
const TEXT: &str = "TEXT";

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Outcome::Working => "working",
            Outcome::Succeeded => "succeeded",
            Outcome::Failed => "failed",
            Outcome::Indeterminate => "indeterminate",
            Outcome::Carried => "carried",
        }
    }

    /// The outcome a terminal event concludes an attempt with: one the
    /// view lets a member's finish name, but never `working`.
    fn concluded(word: &str) -> Option<Outcome> {
        Outcome::named(word).filter(|outcome| *outcome != Outcome::Working)
    }
}

/// A row's columns as they are written: [`SeatRow::COLUMNS`]' order.
struct Put(Vec<Datum>);

impl Put {
    fn int(&mut self, value: Option<u64>) {
        let value = value.map(|value| Datum::Integer(value as i64));
        self.0.push(value.unwrap_or(Datum::Null));
    }

    fn signed(&mut self, value: Option<i64>) {
        let value = value.map(Datum::Integer);
        self.0.push(value.unwrap_or(Datum::Null));
    }

    fn text(&mut self, value: Option<&str>) {
        let value = value.map(|value| Datum::Text(value.to_string()));
        self.0.push(value.unwrap_or(Datum::Null));
    }

    fn real(&mut self, value: Option<f64>) {
        self.int(value.map(f64::to_bits));
    }

    fn flag(&mut self, value: Option<bool>) {
        self.int(value.map(u64::from));
    }

    /// The seq `last` was stated at, and the value it states.
    fn seq<'a, T>(&mut self, last: &'a Last<T>) -> Option<&'a T> {
        self.int(last.as_ref().map(|(seq, _)| *seq));
        last.as_ref().map(|(_, value)| value)
    }

    fn stamp(&mut self, stamp: Option<&Stamp>) {
        self.int(stamp.map(|stamp| stamp.seq));
        self.text(stamp.map(|stamp| stamp.at.as_str()));
    }

    fn usage(&mut self, usage: Option<&TokenUsage>) {
        let counts: [fn(&TokenUsage) -> Option<u64>; 8] = [
            |usage| usage.input_tokens,
            |usage| usage.output_tokens,
            |usage| usage.cache_read_tokens,
            |usage| usage.cache_write_tokens,
            |usage| usage.cache_write_5m_tokens,
            |usage| usage.cache_write_1h_tokens,
            |usage| usage.reasoning_output_tokens,
            |usage| usage.total_tokens,
        ];
        for count in counts {
            self.int(usage.and_then(count));
        }
    }

    fn meter(&mut self, meter: Option<&Meter>) {
        self.flag(meter.map(|meter| meter.turn));
        self.flag(meter.map(|meter| meter.settles));
        self.usage(meter.and_then(|meter| meter.usage.as_ref()));
    }

    /// An effect's accounting: its counts and cost, its sets, its turns'
    /// and its finishing record's counters, its models and its billing.
    fn costs(&mut self, costs: Option<&EffectAccounting>) {
        self.int(costs.map(|costs| costs.attempts));
        self.int(costs.map(|costs| costs.turns));
        self.real(costs.map(|costs| costs.cost.0));
        let sets: [fn(&EffectAccounting) -> &BTreeSet<String>; 3] = [
            |costs| &costs.models,
            |costs| &costs.efforts,
            |costs| &costs.boundaries,
        ];
        for set in sets {
            let listed = costs.and_then(|costs| kept(set(costs).iter().map(String::as_str)));
            self.text(listed.as_deref());
        }
        let usages: [fn(&EffectAccounting) -> &Usage; 2] =
            [|costs| &costs.turns_usage, |costs| &costs.finishing_usage];
        for usage in usages {
            let counts = costs.map(|costs| usage(costs).counts());
            for count in counts.unwrap_or_default() {
                self.int(count);
            }
        }
        let models = costs.and_then(|costs| kept_model_usage(costs.model_usage.total().as_ref()));
        self.text(models.as_deref());
        for figure in costs.map(kept_billing).unwrap_or_default() {
            self.int(figure);
        }
    }
}

/// A row's columns as they are read back, in the order they were put.
struct Take<I>(I);

/// Both parts of a value or neither, else no row.
pub(super) fn both<A, B>(a: Option<A>, b: Option<B>) -> Option<Option<(A, B)>> {
    match (a, b) {
        (None, None) => Some(None),
        (Some(a), Some(b)) => Some(Some((a, b))),
        _ => None,
    }
}

/// Whether `meter` carries an output count, as a settling record does.
fn reports_output(meter: &Meter) -> bool {
    let usage = meter.usage.as_ref();
    usage.is_some_and(|usage| usage.output_tokens.is_some())
}

impl<I: Iterator<Item = Datum>> Take<I> {
    fn int(&mut self) -> Option<Option<u64>> {
        match self.0.next()? {
            Datum::Null => Some(None),
            Datum::Integer(value) => Some(Some(value as u64)),
            _ => None,
        }
    }

    fn text(&mut self) -> Option<Option<String>> {
        match self.0.next()? {
            Datum::Null => Some(None),
            Datum::Text(value) => Some(Some(value)),
            _ => None,
        }
    }

    /// A cost by its bits, where `admits` it.
    fn real(&mut self, admits: fn(f64) -> bool) -> Option<Option<f64>> {
        match self.int()?.map(f64::from_bits) {
            Some(cost) if !admits(cost) => None,
            cost => Some(cost),
        }
    }

    /// A record's cost: finite, as its record states it.
    fn cost(&mut self) -> Option<Option<f64>> {
        self.real(f64::is_finite)
    }

    /// Costs summed: finite or an infinity, never a NaN.
    fn spent(&mut self) -> Option<Option<f64>> {
        self.real(|spent| !spent.is_nan())
    }

    fn flag(&mut self) -> Option<Option<bool>> {
        match self.int()? {
            None => Some(None),
            Some(0) => Some(Some(false)),
            Some(1) => Some(Some(true)),
            Some(_) => None,
        }
    }

    /// A value and the seq that stated it, `of` reading the value.
    fn last<T>(&mut self, of: impl FnOnce(&mut Self) -> Option<Option<T>>) -> Option<Last<T>> {
        let seq = self.int()?;
        both(seq, of(self)?)
    }

    fn stamp(&mut self) -> Option<Option<Stamp>> {
        let stamp = both(self.int()?, self.text()?)?;
        Some(stamp.map(|(seq, at)| Stamp { seq, at }))
    }

    /// An outcome by its word, `of` reading the words its writer writes.
    fn outcome(&mut self, of: fn(&str) -> Option<Outcome>) -> Option<Option<Outcome>> {
        self.text()?.map_or(Some(None), |word| of(&word).map(Some))
    }

    /// How a terminal event concluded an attempt, as `Seats::ended` keeps it.
    fn ended(&mut self) -> Option<Option<Outcome>> {
        self.outcome(Outcome::concluded)
    }

    fn provider(&mut self) -> Option<Last<Provider>> {
        match (self.int()?, self.text()?) {
            (None, None) => Some(None),
            (Some(seq), name) => Some(Some((seq, Provider::of(name.as_deref())))),
            (None, Some(_)) => None,
        }
    }

    /// A member's finish: the outcome it pins, its time and its outcome as
    /// shown, each kept with its seq and none without it.
    fn finish(&mut self) -> Option<Last<(Pin, Finish)>> {
        let seq = self.int()?;
        let pin = self.outcome(Outcome::named)?;
        let (at, outcome) = (self.text()?, self.text()?);
        let pin = match (seq, pin) {
            (None, None) => return (at.is_none() && outcome.is_none()).then_some(None),
            (Some(_), Some(outcome)) => Pin::Pinned(outcome),
            (Some(_), None) => Pin::Unpinned,
            (None, Some(_)) => return None,
        };
        let finish = Finish { at: at?, outcome };
        Some(seq.map(|seq| (seq, (pin, finish))))
    }

    /// A `seat-turn`'s turn and tool, both or neither, and a target only
    /// beside them.
    fn turn(&mut self) -> Option<Last<Turned>> {
        let seq = self.int()?;
        let said = both(self.text()?, self.text()?)?;
        let target = self.text()?;
        match (both(seq, said)?, target) {
            (None, None) => Some(None),
            (Some((seq, (turn, tool))), target) => Some(Some((seq, Turned { turn, tool, target }))),
            (None, Some(_)) => None,
        }
    }

    /// Its finished steps, its member's tag, its models, its early tags
    /// and its early lines, each list as [`Listed::of_kept`] reads it back.
    fn listed(&mut self) -> Option<Listed> {
        let (steps, tagged, models) = (self.text()?, self.int()?, self.text()?);
        Listed::of_kept(steps, tagged, models, self.text()?, self.text()?)
    }

    /// A site's dated facts, [`SeatRow::data`]' last columns: each key
    /// checked against the row's own fields where it is derived from one,
    /// so a row whose key was edited past its source reads as no row. A
    /// site's `provider_key` is its start's and its `model_key` its site
    /// reading's, which no row field holds once a later start moves the
    /// participant's provider or model, so each is kept as its writer read
    /// it and the digest names an edit; a row no site opened still has its
    /// keys checked against its whole provider and model. Its site is a
    /// count or none.
    fn site(&mut self, row: &mut SeatRow) -> Option<()> {
        let started = self.int()?.map(|value| value as i64);
        if started != row.started_ms() {
            return None;
        }
        let text = |take: &mut Self, want: Option<String>| -> Option<()> {
            let found = take.text()?;
            (found == want).then_some(())
        };
        text(self, row.phase_key())?;
        let provider = self.text()?;
        let model = self.text()?;
        let metering = self.int()?.and_then(|value| Metering::at(value as i64))?;
        let site = self.int()?;
        let opening = self.int()?;
        if site.is_some() {
            if opening.is_some() {
                return None;
            }
            // A site's provider key is its own start's, which no other
            // field holds once a later start moves the participant's
            // provider: it is read back as written, checked by the digest.
            row.site_provider = provider;
            row.site_model = model;
        } else {
            if opening.is_some_and(|n| n == 0 || row.attempt_id.is_none()) {
                return None;
            }
            if provider != row.provider_key() || model != row.model_key() {
                return None;
            }
        }
        row.metering = metering;
        row.site = site;
        row.opening = opening;
        Some(())
    }

    fn carried(&mut self) -> Option<Last<Carry>> {
        let seq = self.int()?;
        let carry = match (both(seq, self.text()?)?, self.int()?) {
            (None, None) => return Some(None),
            (Some((_, attempt_id)), None) => Carry::Unsourced(attempt_id),
            (Some((_, attempt_id)), Some(ordinal)) => Carry::From(CarriedFrom {
                attempt_id,
                ordinal: ordinal as usize,
            }),
            (None, Some(_)) => return None,
        };
        Some(seq.map(|seq| (seq, carry)))
    }

    /// A meter's counts, its total the one [`finish_usage`] derives from
    /// them, as every meter's is: a total its parts do not make is no row.
    fn usage(&mut self) -> Option<Option<TokenUsage>> {
        let usage = TokenUsage {
            input_tokens: self.int()?,
            output_tokens: self.int()?,
            cache_read_tokens: self.int()?,
            cache_write_tokens: self.int()?,
            cache_write_5m_tokens: self.int()?,
            cache_write_1h_tokens: self.int()?,
            reasoning_output_tokens: self.int()?,
            total_tokens: self.int()?,
        };
        match finish_usage(usage.clone()) {
            Some(finished) => (finished == usage).then_some(Some(usage)),
            None => (usage == TokenUsage::default()).then_some(None),
        }
    }

    fn meter(&mut self) -> Option<Option<Meter>> {
        let flags = both(self.flag()?, self.flag()?)?;
        match (flags, self.usage()?) {
            (None, None) => Some(None),
            (Some((turn, settles)), usage) => Some(Some(Meter {
                turn,
                settles,
                usage,
            })),
            (None, Some(_)) => None,
        }
    }

    /// The turns' meter a row keeps, as `SeatRow::metered` keeps one:
    /// a turn's, with its tokens, and a turn's meter never settles.
    fn metered(&mut self) -> Option<Option<Meter>> {
        match self.meter()? {
            Some(meter) if !meter.metered() || meter.settles => None,
            meter => Some(meter),
        }
    }

    /// A session record's meter, as `Meter::of` reads one: never a turn's,
    /// and settling only on the output it reports.
    fn session_meter(&mut self) -> Option<Option<Meter>> {
        match self.meter()? {
            Some(meter) if meter.turn || (meter.settles && !reports_output(&meter)) => None,
            meter => Some(meter),
        }
    }

    fn session(&mut self) -> Option<Last<Session>> {
        let seq = self.int()?;
        let meter = self.session_meter()?;
        let (cost, id) = (self.cost()?, self.text()?);
        match both(seq, meter)? {
            Some((seq, meter)) => Some(Some((seq, Session { meter, cost, id }))),
            None => (cost.is_none() && id.is_none()).then_some(None),
        }
    }

    fn transcript(&mut self) -> Option<Option<Transcript>> {
        let named = both(self.text()?, self.text()?)?;
        let transcript = both(named, self.text()?)?;
        Some(transcript.map(|((kind, locator), home)| Transcript {
            kind,
            locator,
            home,
        }))
    }

    /// One record's token counters, as [`Put::costs`] keeps them.
    fn counters(&mut self) -> Option<Usage> {
        Some(Usage {
            input: self.int()?,
            output: self.int()?,
            cache_read: self.int()?,
            cache_write: self.int()?,
            cache_write_5m: self.int()?,
            cache_write_1h: self.int()?,
            reasoning: self.int()?,
            #[cfg(test)]
            merges: Default::default(),
        })
    }

    fn billed(&mut self) -> Option<[Option<u64>; 4]> {
        Some([self.int()?, self.int()?, self.int()?, self.int()?])
    }

    /// An effect's accounting as [`Put::costs`] keeps it: its start count,
    /// turns and cost, a cost summed as `spent` is, all or none; its sets,
    /// its counters, its per-model breakdown and its billing.
    fn costs(&mut self) -> Option<Option<EffectAccounting>> {
        let counted = both(both(self.int()?, self.int()?)?, self.spent()?)?;
        let sets = [self.text()?, self.text()?, self.text()?];
        let usages = [self.counters()?, self.counters()?];
        let model_usage = self.text()?;
        let billed = self.billed()?;
        accounting(counted, sets, usages, model_usage, billed)
    }
}

impl SeatRow {
    /// A row under its key, its request's seq and effect, its attempt and
    /// its member, holding nothing else yet: the one skeleton both the
    /// projection opens a row on and a kept row is read onto.
    pub(super) fn keyed(
        request_seq: u64,
        effect_id: String,
        attempt_id: Option<String>,
        member: Member,
    ) -> SeatRow {
        SeatRow {
            request_seq,
            effect_id,
            attempt_id,
            member,
            seat: None,
            phase: None,
            started: None,
            since: None,
            first: None,
            last: None,
            model: None,
            site_model: None,
            effort: None,
            provider: None,
            site_provider: None,
            boundary: None,
            stamp: None,
            ended: None,
            finish: None,
            turn: None,
            carried: None,
            turns: None,
            items: None,
            spent: None,
            metered: None,
            session: None,
            transcript: None,
            listed: Listed::default(),
            live: false,
            costs: None,
            site: None,
            opening: None,
            metering: Metering::Session,
        }
    }

    /// The columns a row is kept in, by name and SQL type, in the order
    /// [`SeatRow::data`] gives their values.
    pub const COLUMNS: [(&'static str, &'static str); 105] = [
        ("request_seq", INTEGER),
        ("effect_id", TEXT),
        ("attempt_id", TEXT),
        ("member", TEXT),
        ("seat", TEXT),
        ("phase", TEXT),
        ("started_seq", INTEGER),
        ("started_at", TEXT),
        ("since", INTEGER),
        ("first_seq", INTEGER),
        ("first_at", TEXT),
        ("last_seq", INTEGER),
        ("last_at", TEXT),
        ("model_seq", INTEGER),
        ("model", TEXT),
        ("effort_seq", INTEGER),
        ("effort", TEXT),
        ("provider_seq", INTEGER),
        ("provider", TEXT),
        ("boundary_seq", INTEGER),
        ("boundary", TEXT),
        ("stamp_seq", INTEGER),
        ("stamp", TEXT),
        ("ended_seq", INTEGER),
        ("ended", TEXT),
        ("pin_seq", INTEGER),
        ("pin", TEXT),
        ("finish_at", TEXT),
        ("finish_outcome", TEXT),
        ("carried_seq", INTEGER),
        ("carried_attempt_id", TEXT),
        ("carried_ordinal", INTEGER),
        ("turns", INTEGER),
        ("items", INTEGER),
        ("spent_seq", INTEGER),
        ("spent", INTEGER),
        ("metered_turn", INTEGER),
        ("metered_settles", INTEGER),
        ("metered_input_tokens", INTEGER),
        ("metered_output_tokens", INTEGER),
        ("metered_cache_read_tokens", INTEGER),
        ("metered_cache_write_tokens", INTEGER),
        ("metered_cache_write_5m_tokens", INTEGER),
        ("metered_cache_write_1h_tokens", INTEGER),
        ("metered_reasoning_output_tokens", INTEGER),
        ("metered_total_tokens", INTEGER),
        ("session_seq", INTEGER),
        ("session_turn", INTEGER),
        ("session_settles", INTEGER),
        ("session_input_tokens", INTEGER),
        ("session_output_tokens", INTEGER),
        ("session_cache_read_tokens", INTEGER),
        ("session_cache_write_tokens", INTEGER),
        ("session_cache_write_5m_tokens", INTEGER),
        ("session_cache_write_1h_tokens", INTEGER),
        ("session_reasoning_output_tokens", INTEGER),
        ("session_total_tokens", INTEGER),
        ("session_cost", INTEGER),
        ("session_id", TEXT),
        ("transcript_seq", INTEGER),
        ("transcript_kind", TEXT),
        ("transcript_locator", TEXT),
        ("transcript_home", TEXT),
        ("seat_turn_seq", INTEGER),
        ("seat_turn", TEXT),
        ("seat_turn_tool", TEXT),
        ("seat_turn_target", TEXT),
        ("steps", TEXT),
        ("tagged_seq", INTEGER),
        ("models", TEXT),
        ("early_tags", TEXT),
        ("early_lines", TEXT),
        ("live", INTEGER),
        ("costs_attempts", INTEGER),
        ("costs_turns", INTEGER),
        ("costs_cost", INTEGER),
        ("costs_models", TEXT),
        ("costs_efforts", TEXT),
        ("costs_boundaries", TEXT),
        ("costs_turn_input_tokens", INTEGER),
        ("costs_turn_output_tokens", INTEGER),
        ("costs_turn_cache_read_tokens", INTEGER),
        ("costs_turn_cache_write_tokens", INTEGER),
        ("costs_turn_cache_write_5m_tokens", INTEGER),
        ("costs_turn_cache_write_1h_tokens", INTEGER),
        ("costs_turn_reasoning_output_tokens", INTEGER),
        ("costs_finishing_input_tokens", INTEGER),
        ("costs_finishing_output_tokens", INTEGER),
        ("costs_finishing_cache_read_tokens", INTEGER),
        ("costs_finishing_cache_write_tokens", INTEGER),
        ("costs_finishing_cache_write_5m_tokens", INTEGER),
        ("costs_finishing_cache_write_1h_tokens", INTEGER),
        ("costs_finishing_reasoning_output_tokens", INTEGER),
        ("costs_model_usage", TEXT),
        ("costs_credits", INTEGER),
        ("costs_billed_requests", INTEGER),
        ("costs_context_seq", INTEGER),
        ("costs_context_usage_ratio", INTEGER),
        ("started_ms", INTEGER),
        ("phase_key", TEXT),
        ("provider_key", TEXT),
        ("model_key", TEXT),
        ("metering", INTEGER),
        ("site", INTEGER),
        ("opening", INTEGER),
    ];

    /// This row's values, in [`SeatRow::COLUMNS`]' order.
    pub fn data(&self) -> Vec<Datum> {
        let mut put = Put(Vec::with_capacity(SeatRow::COLUMNS.len()));
        put.int(Some(self.request_seq));
        put.text(Some(self.effect_id.as_str()));
        put.text(self.attempt_id.as_deref());
        put.text(match &self.member {
            Member::Seat => None,
            Member::Named(member) => Some(member.as_str()),
        });
        put.text(self.seat.as_deref());
        put.text(self.phase.as_deref());
        put.stamp(self.started.as_ref());
        put.int(self.since);
        put.stamp(self.first.as_ref());
        put.stamp(self.last.as_ref());
        for last in [&self.model, &self.effort] {
            let value = put.seq(last);
            put.text(value.map(String::as_str));
        }
        let provider = put.seq(&self.provider);
        put.text(provider.and_then(|provider| match provider {
            Provider::Unnamed => None,
            Provider::Named(name) => Some(name.as_str()),
        }));
        for last in [&self.boundary, &self.stamp] {
            let value = put.seq(last);
            put.text(value.map(String::as_str));
        }
        let ended = put.seq(&self.ended);
        put.text(ended.map(|outcome| outcome.word()));
        let finish = put.seq(&self.finish);
        put.text(finish.and_then(|(pin, _)| match pin {
            Pin::Pinned(outcome) => Some(outcome.word()),
            Pin::Unpinned => None,
        }));
        put.text(finish.map(|(_, finish)| finish.at.as_str()));
        put.text(finish.and_then(|(_, finish)| finish.outcome.as_deref()));
        self.put_tail(&mut put);
        let turn = put.seq(&self.turn);
        put.text(turn.map(|turn| turn.turn.as_str()));
        put.text(turn.map(|turn| turn.tool.as_str()));
        put.text(turn.and_then(|turn| turn.target.as_deref()));
        put.text(self.listed.steps_kept().as_deref());
        put.int(self.listed.tagged);
        put.text(self.listed.models_kept().as_deref());
        put.text(self.listed.early_kept().as_deref());
        put.text(self.listed.lines_kept().as_deref());
        put.flag(Some(self.live));
        put.costs(self.costs.as_deref());
        put.signed(self.started_ms());
        put.text(self.phase_key().as_deref());
        put.text(self.provider_key().as_deref());
        put.text(self.model_key().as_deref());
        put.int(Some(self.metering.index() as u64));
        put.int(self.site);
        put.int(self.opening);
        put.0
    }

    /// The site's start in milliseconds: the attempt's first start's stamp by
    /// the one parse, none where the row holds no start or it does not parse.
    fn started_ms(&self) -> Option<i64> {
        self.started
            .as_ref()
            .and_then(|start| parse_millis(&start.at))
    }

    /// The phase cut to its group key's bound where it is stored.
    fn phase_key(&self) -> Option<String> {
        self.phase
            .as_deref()
            .map(|phase| Bounded::within(phase, NAME_BYTES).cut.to_string())
    }

    /// The provider cut to its group key's bound where it is stored: the
    /// start's where a site opened the row, the participant's last stated
    /// where none did, and none where that states none.
    fn provider_key(&self) -> Option<String> {
        let name = match self.site {
            Some(_) => self.site_provider.as_deref()?,
            None => match self.provider.as_ref().map(|(_, provider)| provider)? {
                Provider::Unnamed => return None,
                Provider::Named(name) => name.as_str(),
            },
        };
        Some(Bounded::within(name, NAME_BYTES).cut.to_string())
    }

    /// The model cut to its group key's bound where it is stored: the
    /// site reading's model where a site opened the row, the whole model
    /// its records stated otherwise (decision 0089 ruling 7).
    fn model_key(&self) -> Option<String> {
        let model = match self.site {
            Some(_) => self.site_model.as_deref(),
            None => self.model.as_ref().map(|(_, model)| model.as_str()),
        }?;
        Some(Bounded::within(model, MODEL_BYTES).cut.to_string())
    }

    fn put_tail(&self, put: &mut Put) {
        let carried = put.seq(&self.carried);
        put.text(carried.map(Carry::attempt_id));
        let source = carried.and_then(Carry::source);
        put.int(source.map(|source| source.ordinal as u64));
        put.int(self.turns);
        put.int(self.items);
        let spent = put.seq(&self.spent);
        put.real(spent.copied());
        put.meter(self.metered.as_deref());
        let session = put.seq(&self.session).map(Box::as_ref);
        put.meter(session.map(|session| &session.meter));
        put.real(session.and_then(|session| session.cost));
        put.text(session.and_then(|session| session.id.as_deref()));
        let transcript = put.seq(&self.transcript);
        put.text(transcript.map(|transcript| transcript.kind.as_str()));
        put.text(transcript.map(|transcript| transcript.locator.as_str()));
        put.text(transcript.map(|transcript| transcript.home.as_str()));
    }

    /// The row `data` holds, read in [`SeatRow::COLUMNS`]' order, or
    /// `None` where it holds a value of another type than its column's,
    /// a part of a value without the rest, an accounting on a row no
    /// writer keeps one on or none on one it does, or more or fewer values.
    pub fn of_data(data: Vec<Datum>) -> Option<SeatRow> {
        let mut take = Take(data.into_iter());
        let mut row = take.opened()?;
        take.stated(&mut row)?;
        take.counted(&mut row)?;
        row.turn = take.turn()?;
        row.listed = take.listed()?;
        row.live = take.flag()??;
        row.costs = take.costs()?.map(Box::new);
        take.site(&mut row)?;
        let costed = row.costed();
        take.0.next().is_none().then_some(row).filter(|_| costed)
    }
}

impl<I: Iterator<Item = Datum>> Take<I> {
    /// A row as it is opened: its key, its seat and phase, and its dates.
    fn opened(&mut self) -> Option<SeatRow> {
        let keyed = SeatRow::keyed(
            self.int()??,
            self.text()??,
            self.text()?,
            Member::of(self.text()?.as_deref()),
        );
        Some(SeatRow {
            seat: self.text()?,
            phase: self.text()?,
            started: self.stamp()?,
            since: self.int()?,
            first: self.stamp()?,
            last: self.stamp()?,
            ..keyed
        })
    }

    /// What its records stated last, each with its seq.
    fn stated(&mut self, row: &mut SeatRow) -> Option<()> {
        row.model = self.last(Self::text)?;
        row.effort = self.last(Self::text)?;
        row.provider = self.provider()?;
        row.boundary = self.last(Self::text)?;
        row.stamp = self.last(Self::text)?;
        row.ended = self.last(Self::ended)?;
        row.finish = self.finish()?;
        Some(())
    }

    /// What it carries and what its records count, price and meter.
    fn counted(&mut self, row: &mut SeatRow) -> Option<()> {
        row.carried = self.carried()?;
        row.turns = self.int()?;
        row.items = self.int()?;
        row.spent = self.last(Self::spent)?;
        row.metered = self.metered()?.map(Box::new);
        row.session = self
            .session()?
            .map(|(seq, session)| (seq, Box::new(session)));
        row.transcript = self.last(Self::transcript)?;
        Some(())
    }
}

#[cfg(test)]
mod tests;
