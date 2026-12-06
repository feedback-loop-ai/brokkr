//! What a seat's checkpoints metered, by the one rule a seat's tokens are
//! read by: its turns, else its finishing session record, never both. The
//! run view's participants and the attempt walk the analytics readout and
//! the recipe's graph share both read it here (decision 0071 ruling 5).

use serde_json::Value;

use super::{add_token, finish_usage, token_usage, TokenUsage};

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
    Session,
}

impl Metering {
    /// How a seat with `meters` and the session record `session` is read.
    pub fn of<'a>(
        meters: impl IntoIterator<Item = &'a Meter>,
        session: Option<&Meter>,
    ) -> Metering {
        let turns = meters
            .into_iter()
            .any(|meter| meter.turn && meter.usage.is_some());
        Metering::decide(turns, session.is_some_and(|session| session.settles))
    }

    /// The rule from [`Metering::of`]'s two inputs: whether any of the
    /// site's checkpoints is a metered turn, and whether its finishing
    /// session record settles.
    pub(crate) fn decide(turns: bool, settles: bool) -> Metering {
        match (turns, settles) {
            (true, true) => Metering::Settled,
            (true, false) => Metering::Turns,
            (false, _) => Metering::Session,
        }
    }

    /// The rule as the seat row's `metering` column keeps it.
    pub(crate) fn index(self) -> i64 {
        match self {
            Metering::Session => 0,
            Metering::Turns => 1,
            Metering::Settled => 2,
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
        let finishing = is_finishing_step(step);
        // Only turn and finishing session steps carry metered token usage;
        // `session-started` and intermediate steps never meter tokens, matching
        // `seat_costs` and `summary::checkpoint` (decision 0071 rulings 5 and 7).
        let usage = (turn || finishing)
            .then(|| token_usage(std::iter::once(checkpoint)))
            .flatten();
        // `claude-code-` and `claude-lanetally-session-finished`: the
        // driver's own step, the one mark a journal already written bears.
        let claude = step.is_some_and(|step| step.starts_with("claude-")) && finishing;
        Meter {
            turn,
            settles: claude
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
    }
}

/// Combine a site's accumulated turn usage and finishing session usage under
/// `by`: the one home shared by seat rows, run-view participant scans,
/// analytics attempts, and windowed SQLite site reads (decision 0071 rulings
/// 5 and 7).
///
/// Under [`Metering::Settled`], turns own input, cache-read, and cache-write
/// counters (including split cache-write tiers when turns report them, so
/// multi-attempt participants sum every attempt's measured tiers). When turns
/// are present in the slice and carry `cache_write_tokens` without tiers, the
/// session record's tiers are inherited and checked against the turns'
/// `cache_write_tokens`; when turns carry no `cache_write_tokens` at all, the
/// session record's `cache_write_tokens` and tiers are inherited. When turns
/// are absent from a windowed slice of a settled site, only the session
/// record's output and reasoning tokens are counted so disjoint windows never
/// double-count cache writes.
pub fn fold_usage(by: Metering, turns: TokenUsage, session: TokenUsage) -> Option<TokenUsage> {
    match by {
        Metering::Turns => finish_usage(turns),
        Metering::Session => finish_usage(session),
        Metering::Settled => {
            let has_turns = turns != TokenUsage::default();
            let turns_have_tiers =
                turns.cache_write_5m_tokens.is_some() || turns.cache_write_1h_tokens.is_some();
            let (cache_write_tokens, cache_write_5m_tokens, cache_write_1h_tokens) = if !has_turns {
                (None, None, None)
            } else if turns_have_tiers {
                (
                    turns.cache_write_tokens,
                    turns.cache_write_5m_tokens,
                    turns.cache_write_1h_tokens,
                )
            } else if turns.cache_write_tokens.is_some() {
                (
                    turns.cache_write_tokens,
                    session.cache_write_5m_tokens,
                    session.cache_write_1h_tokens,
                )
            } else {
                (
                    session.cache_write_tokens,
                    session.cache_write_5m_tokens,
                    session.cache_write_1h_tokens,
                )
            };
            finish_usage(TokenUsage {
                input_tokens: turns.input_tokens,
                output_tokens: session.output_tokens,
                cache_read_tokens: turns.cache_read_tokens,
                cache_write_tokens,
                cache_write_5m_tokens,
                cache_write_1h_tokens,
                reasoning_output_tokens: session.reasoning_output_tokens,
                total_tokens: None,
            })
        }
    }
}
