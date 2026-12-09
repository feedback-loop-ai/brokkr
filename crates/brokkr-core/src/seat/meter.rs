//! What a seat's checkpoints metered, by the one rule a seat's tokens are
//! read by: its turns, else its finishing session record, never both. The
//! run view's participants and the attempt walk the analytics readout and
//! the recipe's graph share both read it here (decision 0071 ruling 5).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{add_token, finish_usage, token_usage, TokenUsage};
use crate::envelope::EventEnvelope;
use crate::residual::text as field;
use crate::stamp::parse_millis;

/// Whether `step` is a per-turn checkpoint step (`seat-turn` or
/// `turn-completed`): the one home shared by [`Meter::of`], seat rows, and
/// `seat_costs` (decision 0071 ruling 5).
pub(crate) fn is_turn_step(step: Option<&str>) -> bool {
    matches!(step, Some("seat-turn" | "turn-completed"))
}

/// Whether `step` is a finishing session checkpoint (`*-session-finished`):
/// the one home shared by [`Meter::of`], seat rows, and `seat_costs`
/// (decision 0071 ruling 5).
pub(crate) fn is_finishing_step(step: Option<&str>) -> bool {
    step.is_some_and(|step| step.ends_with("-session-finished"))
}

/// Whether `step` is a settling Claude finishing session checkpoint
/// (`claude-code-` or `claude-lanetally-session-finished`): the driver's own
/// step, the one mark a journal already written bears, shared by [`Meter::of`]
/// and `seat_costs` (decision 0071 ruling 5; decision 0075 ruling 1).
pub(crate) fn is_settling_finishing_step(step: Option<&str>) -> bool {
    is_finishing_step(step) && step.is_some_and(|step| step.starts_with("claude-"))
}

/// Opening generation `(reopen_count, sited)` for one `(attempt_id, member)`
/// pair, shared by `seat_costs` and `brokkr-view` so per-opening turn
/// deduplication and finishing-session ownership match `SeatRow` (`sited.rs`)
/// identically (decision 0071 rulings 5 and 7).
pub type Opening = (u64, bool);

/// Tracks `(attempt_id, member)` opening generations across `EffectStarted`
/// events: pre-start checkpoints sit at `(0, false)`, a first providerless
/// start stays on `(0, false)`, a first sited start advances each
/// provider-bearing provenance member to `(0, true)`, and every reopen
/// increments the reopen count and clears prior `sited` entries for
/// `attempt_id` so a providerless or unparseable-timestamp reopen reports
/// `(reopen, false)`, matching `SiteMap::detach` and `SeatRow`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpeningTracker {
    reopens: BTreeMap<String, u64>,
    sited: BTreeMap<String, BTreeSet<Option<String>>>,
}

impl OpeningTracker {
    /// Record an `EffectStarted` event for `attempt_id`.
    pub fn start(&mut self, attempt_id: &str, event: &EventEnvelope) {
        self.reopens
            .entry(attempt_id.to_string())
            .and_modify(|count| *count += 1)
            .or_insert(0);
        self.sited.remove(attempt_id);
        if parse_millis(&event.recorded_at).is_none() {
            return;
        }
        let entries = event.payload.get("provenance").and_then(Value::as_array);
        for entry in entries.into_iter().flatten() {
            if field(entry, "provider").is_some() {
                let member = field(entry, "member").map(str::to_string);
                self.sited
                    .entry(attempt_id.to_string())
                    .or_default()
                    .insert(member);
            }
        }
    }

    /// Current opening generation for `(attempt_id, member)`.
    pub fn generation(&self, attempt_id: &str, member: Option<&str>) -> Opening {
        let reopen = self.reopens.get(attempt_id).copied().unwrap_or(0);
        let sited = self
            .sited
            .get(attempt_id)
            .is_some_and(|members| members.contains(&member.map(str::to_string)));
        (reopen, sited)
    }
}

/// Whether `step` is a session-opening checkpoint (`session-started`): the one
/// home shared by [`Meter::of`], seat rows, and `seat_costs` (decision 0071
/// ruling 5).
pub(crate) fn is_session_started(step: Option<&str>) -> bool {
    step == Some("session-started")
}

/// Whether `usage` carries either split cache-write tier counter (`5m` or `1h`).
pub(crate) fn has_cache_write_tiers(usage: &TokenUsage) -> bool {
    usage.cache_write_5m_tokens.is_some() || usage.cache_write_1h_tokens.is_some()
}

/// Whether a settling Claude session record should supply the seat's
/// cache-write total and 5m/1h tier split: true when the session record carries
/// at least one validated tier count (`cache_write_tokens < u64::MAX`), and
/// either no deduplicated metered turn reported `cache_write_tokens`, or
/// deduplicated metered turns summed to the exact same `cache_write_tokens`
/// total as the session record and either carried no tier counts at all or
/// were strictly refined by the session's split without contradicting either
/// turn-measured tier (`session_5m >= turn_5m`, `session_1h >= turn_1h`, and
/// at least one tier strictly increases).
pub(crate) fn settles_cache_tiers(
    turn_writes: Option<u64>,
    turn_5m: Option<u64>,
    turn_1h: Option<u64>,
    session: Option<&TokenUsage>,
) -> bool {
    let Some(session) = session.filter(|usage| has_cache_write_tiers(usage)) else {
        return false;
    };
    if turn_writes.is_none() {
        return true;
    }
    if turn_writes != session.cache_write_tokens {
        return false;
    }
    if turn_5m.is_none() && turn_1h.is_none() {
        return true;
    }
    let t_5m = turn_5m.unwrap_or(0);
    let t_1h = turn_1h.unwrap_or(0);
    let s_5m = session.cache_write_5m_tokens.unwrap_or(0);
    let s_1h = session.cache_write_1h_tokens.unwrap_or(0);
    s_5m >= t_5m && s_1h >= t_1h && (s_5m > t_5m || s_1h > t_1h)
}

/// Accumulate `usage`'s seven counters into `sum` without running
/// [`finish_usage`] yet, so streaming folds match one-shot [`sum_usage`]
/// identically without premature tier invalidation or repopulation
/// (decision 0071 ruling 5).
pub fn add_usage(sum: &mut TokenUsage, usage: &TokenUsage) {
    add_token(&mut sum.input_tokens, usage.input_tokens);
    add_token(&mut sum.output_tokens, usage.output_tokens);
    add_token(&mut sum.cache_read_tokens, usage.cache_read_tokens);
    add_token(&mut sum.cache_write_tokens, usage.cache_write_tokens);
    add_token(&mut sum.cache_write_5m_tokens, usage.cache_write_5m_tokens);
    add_token(&mut sum.cache_write_1h_tokens, usage.cache_write_1h_tokens);
    add_token(
        &mut sum.reasoning_output_tokens,
        usage.reasoning_output_tokens,
    );
}

/// The sum of `usages`, by the rule above [`add_token`]: each one's
/// `total_tokens` is not read but made again from the summed parts.
pub fn sum_usage(usages: impl Iterator<Item = TokenUsage>) -> Option<TokenUsage> {
    let mut sum = TokenUsage::default();
    for usage in usages {
        add_usage(&mut sum, &usage);
    }
    finish_usage(sum)
}

/// One checkpoint's metering, read once: the tokens it carries, whether
/// it is one of its seat's turns, and whether, as a Claude session record
/// reporting output, it settles the output its seat's turns streamed.
#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    pub(crate) turn: bool,
    pub(crate) settles: bool,
    pub(crate) usage: Option<TokenUsage>,
}

/// Which of a seat's checkpoints meter it: its turns when any of them
/// carries tokens, else its finishing `session` record alone. It is
/// decided over all the seat's checkpoints, so a window holding only some
/// of them never reads both, which would count the same work twice.
///
/// A Claude seat's turns are `Settled`: their input and cache figures are
/// final, but a streamed line carries its message's output before it is
/// final, and Claude reports what it spent thinking in its results alone.
/// Its session record sums the results (each its own query's), so the
/// seat's output and reasoning are that record's. Batch 2's implement
/// seat streamed 2k output and its results reported 103,479.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metering {
    Turns,
    Settled,
    SettledTiers,
    Session,
}

impl Metering {
    /// How a seat with `meters` and the session record `session` is read.
    pub fn of<'a>(
        meters: impl IntoIterator<Item = &'a Meter>,
        session: Option<&Meter>,
    ) -> Metering {
        let mut turns = false;
        let mut turn_writes = None;
        let mut turn_5m = None;
        let mut turn_1h = None;
        for usage in meters
            .into_iter()
            .filter(|meter| meter.metered())
            .filter_map(Meter::usage)
        {
            turns = true;
            add_token(&mut turn_writes, usage.cache_write_tokens);
            add_token(&mut turn_5m, usage.cache_write_5m_tokens);
            add_token(&mut turn_1h, usage.cache_write_1h_tokens);
        }
        let settles = session.is_some_and(|session| session.settles);
        let settles_tiers = settles
            && settles_cache_tiers(
                turn_writes,
                turn_5m,
                turn_1h,
                session.and_then(Meter::usage),
            );
        Metering::decide(turns, settles, settles_tiers)
    }

    /// The rule from [`Metering::of`]'s inputs: whether any of the site's
    /// checkpoints is a metered turn, whether its finishing session record
    /// settles output, and whether that settling record also supplies the
    /// cache-write tier split.
    pub(crate) fn decide(turns: bool, settles: bool, settles_tiers: bool) -> Metering {
        match (turns, settles, settles_tiers) {
            (true, true, true) => Metering::SettledTiers,
            (true, true, false) => Metering::Settled,
            (true, false, _) => Metering::Turns,
            (false, _, _) => Metering::Session,
        }
    }

    /// The rule as the seat row's `metering` column keeps it.
    pub(crate) fn index(self) -> i64 {
        match self {
            Metering::Session => 0,
            Metering::Turns => 1,
            Metering::Settled => 2,
            Metering::SettledTiers => 3,
        }
    }

    /// The rule a seat row's `metering` column holds, where it holds one:
    /// the inverse of the index the seat row's `metering` column writes,
    /// so a reader of a stored checkpoint counts its tokens by the rule
    /// its site's row keeps
    /// (decision 0089 ruling 7).
    pub fn at(index: i64) -> Option<Metering> {
        match index {
            0 => Some(Metering::Session),
            1 => Some(Metering::Turns),
            2 => Some(Metering::Settled),
            3 => Some(Metering::SettledTiers),
            _ => None,
        }
    }
}

/// Each message metered once. Claude Code streams an assistant message
/// as a line per content block, every line repeating the message's usage,
/// and its driver journaled a turn with that usage for each line until it
/// learned to carry it on the message's first line alone: a Claude seat's
/// turns summed as written read its tokens two and a half times over. A
/// turn whose usage is the one the seat's last metered turn carried is
/// that message again, and meters nothing; a turn that carries none, as
/// the tool uses after a message's first, is passed over. Two messages of
/// one session do not report the same counts, since each reads the
/// context the one before it grew. `meters` are one seat's, in order.
pub fn once<'a>(meters: impl IntoIterator<Item = &'a mut Meter>) {
    let mut last = None;
    let metered = meters
        .into_iter()
        .filter(|meter| meter.turn && meter.usage.is_some());
    for meter in metered {
        if meter.usage == last {
            meter.usage = None;
        } else {
            last.clone_from(&meter.usage);
        }
    }
}

impl Meter {
    pub fn of(checkpoint: &Value) -> Meter {
        let step = checkpoint.get("step").and_then(Value::as_str);
        let turn = is_turn_step(step);
        // `session-started` never meters tokens, while turn, finishing, and
        // legacy custom checkpoints (e.g. `usage-reported`) preserve their
        // recorded token usage (decision 0071 rulings 5 and 7).
        let usage = (!is_session_started(step))
            .then(|| token_usage(std::iter::once(checkpoint)))
            .flatten();
        Meter {
            turn,
            settles: is_settling_finishing_step(step)
                && usage
                    .as_ref()
                    .is_some_and(|usage| usage.output_tokens.is_some()),
            usage,
        }
    }

    /// The tokens this checkpoint carries, as its record states them: the
    /// one reading a keeper of the checkpoint's facts writes (decision 0089
    /// ruling 7).
    pub fn usage(&self) -> Option<&TokenUsage> {
        self.usage.as_ref()
    }

    /// Whether it is one of its seat's turns: the fact a checkpoint's row
    /// keeps so a window's tokens are metered by its site's rule from the
    /// rows alone (decision 0089 rulings 4 and 7).
    pub fn turn(&self) -> bool {
        self.turn
    }

    /// Whether it is one of its seat's turns and carries tokens: a turn
    /// [`once`] reads.
    pub(crate) fn metered(&self) -> bool {
        self.turn && self.usage.is_some()
    }

    /// Clear this checkpoint's usage when `Checking` marked it a repeated turn.
    pub(crate) fn clear_usage(&mut self) {
        self.usage = None;
    }

    /// This turn and `next` as one: their tokens summed by
    /// [`sum_usage`], so the turns a seat's row keeps beside its first
    /// count as they would one by one.
    pub(crate) fn and(mut self, next: &Meter) -> Meter {
        self.usage = sum_usage([self.usage, next.usage.clone()].into_iter().flatten());
        self
    }

    /// The tokens this checkpoint adds to its seat metered `by`;
    /// `session` says whether it is the seat's session record.
    pub fn counted(&self, by: Metering, session: bool) -> Option<TokenUsage> {
        counted(by, self.turn, session, self.usage.clone())
    }
}

/// The tokens one checkpoint adds to a site metered `by`, from the facts a
/// checkpoint row keeps: whether it is one of the site's turns, whether it
/// is its participant's last session record, and the tokens it carries.
/// The one home of [`Meter::counted`]'s rule, so a reader of a stored
/// checkpoint counts it as the whole-run reading does (decision 0089
/// ruling 7).
pub fn counted(
    by: Metering,
    turn: bool,
    session: bool,
    usage: Option<TokenUsage>,
) -> Option<TokenUsage> {
    match by {
        Metering::Turns => usage.filter(|_| turn),
        Metering::Session => usage.filter(|_| session),
        Metering::Settled if turn => usage.map(|usage| TokenUsage {
            output_tokens: None,
            reasoning_output_tokens: None,
            ..usage
        }),
        Metering::Settled => usage.filter(|_| session).map(|usage| TokenUsage {
            output_tokens: usage.output_tokens,
            reasoning_output_tokens: usage.reasoning_output_tokens,
            ..TokenUsage::default()
        }),
        Metering::SettledTiers if turn => usage.map(|usage| TokenUsage {
            output_tokens: None,
            reasoning_output_tokens: None,
            cache_write_tokens: None,
            cache_write_5m_tokens: None,
            cache_write_1h_tokens: None,
            ..usage
        }),
        Metering::SettledTiers => usage.filter(|_| session).map(|usage| TokenUsage {
            output_tokens: usage.output_tokens,
            reasoning_output_tokens: usage.reasoning_output_tokens,
            cache_write_tokens: usage.cache_write_tokens,
            cache_write_5m_tokens: usage.cache_write_5m_tokens,
            cache_write_1h_tokens: usage.cache_write_1h_tokens,
            ..TokenUsage::default()
        }),
    }
}

#[cfg(test)]
mod tests;
