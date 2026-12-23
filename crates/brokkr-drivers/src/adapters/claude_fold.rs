//! What a claude stream folds beside the session record: the assistant
//! records counted so far, the usage its `result`s have settled, and the
//! cost a resumed process started from.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

mod cost_state_scan;
mod model_usage;

pub(super) use self::model_usage::MAX_MODEL_USAGE_ENTRIES;
use self::model_usage::{
    diff_against_baseline, is_monotonic_from, read_stream_model_usage, sum_finite_costs,
    RestoredModelBaseline,
};
#[cfg(test)]
pub(super) use self::model_usage::{
    diff_cost, format_model_usage, restored_cost_state, ModelUsageFormatError, RawModelUsage,
};
#[cfg(not(test))]
use self::model_usage::{format_model_usage, restored_cost_state, RawModelUsage};
use super::capability_calls::{onto_row, read_claude};
#[cfg(test)]
use super::claude_refusal;
use super::row::{CapturedId, FoldInput, Ident, Row};
use super::step::{Emitted, Step};
use super::{
    add_usage, effort_in_json, fold_result_meta, model_in_json, subset_admitted,
    EFFORT_NOT_REPORTED, MODEL_NOT_REPORTED,
};
use crate::transcript::{Locator, Transcript};
use crate::PreSessionRefusal;

const REASONING: &str = "reasoning_output_tokens";
const CACHE_WRITE: &str = "cache_write_tokens";
const CACHE_WRITE_5M: &str = "cache_write_5m_tokens";
const CACHE_WRITE_1H: &str = "cache_write_1h_tokens";
const USAGE_FIELDS: [&str; 7] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "cache_write_5m_tokens",
    "cache_write_1h_tokens",
    "reasoning_output_tokens",
];

/// Monotonicity state for cumulative `result.total_cost_usd` across queued
/// `result` rows inside one Claude process.
#[derive(Default)]
enum CumulativeCost {
    #[default]
    Unseen,
    Seen(f64),
    Inconsistent,
}

/// Monotonicity state for cumulative `result.modelUsage` across queued
/// `result` rows inside one Claude process.
#[derive(Default)]
enum CumulativeModelUsage {
    #[default]
    Unseen,
    Seen(BTreeMap<String, RawModelUsage>),
    Inconsistent,
}

/// A claude stream's fold across its `result`s.
///
/// A `result` reports its own query's usage and turn count, not the
/// session's. A message queued into the session (a background task's
/// notice) runs another query, and that query ends in a result of its
/// own. Measured on Claude Code 2.1.302 (2026-10-18): a session whose
/// background task finished reported 33,845 cache reads over two turns,
/// then 22,923 over one, and `modelUsage` carried both. So the results
/// are summed. `modelUsage` is no substitute: on `--resume` it also
/// carries the earlier process's usage, as `total_cost_usd` does. Kept
/// last-result-only, a seat journaled 310,250 of its 26,882,705 cache
/// reads and one of its turns (swarmail, epic-120-batch-1-of-6-smtp-
/// and-p-2c675a1a).
#[derive(Default)]
pub(crate) struct ClaudeFold {
    /// Assistant records counted: the live turn count until a result.
    pub(super) turns: u64,
    /// Whether at least one `result` row has been folded.
    settled_result: bool,
    /// Every result's usage and turns so far, summed.
    settled: Map<String, Value>,
    /// Whether this launch rejoins an existing Claude session (`--resume`).
    rejoining: bool,
    /// The session cost a resumed process started from, read before it
    /// launched; `None` on a cold launch or when no valid `cost-state` existed.
    restored_cost: Option<f64>,
    /// The per-model cumulative usage a resumed process started from, read
    /// from the newest valid `cost-state` record before launch; `None` on a
    /// cold launch or when no valid `cost-state.modelUsage` existed.
    restored_model_usage: Option<RestoredModelBaseline>,
    /// High-water cumulative `total_cost_usd` across `result` rows; latches
    /// `Inconsistent` if any subsequent `result` regresses.
    cumulative_cost: CumulativeCost,
    /// High-water cumulative `modelUsage` across `result` rows; latches
    /// `Inconsistent` if any subsequent `result` regresses or drops a model.
    cumulative_model_usage: CumulativeModelUsage,
    /// The id of the message the last assistant line carried.
    message: Option<Ident>,
}

impl ClaudeFold {
    /// The fold for a launch that rejoins `session`, or a cold one.
    ///
    /// `--resume` restores the session's running cost and per-model usage from
    /// the newest `cost-state` record in its transcript, and each `result`
    /// after it reports those cumulative totals plus this process's own. The
    /// record is read before the process launches so this attempt journals
    /// only its own incremental delta rather than double-counting earlier
    /// visits. On a resumed launch where no valid `cost-state` baseline can be
    /// read (for example after an earlier visit crashed before flushing
    /// `cost-state`), cumulative `total_cost_usd` and `model_usage` fail
    /// closed (omitted) while incremental `result.usage` tokens remain intact.
    ///
    /// The transcript is a weaker source than the stream, as the dsh tail is:
    /// the seat can write its own home, so only the numeric cost and per-model
    /// baseline counters are read from the unique `<session>.jsonl` before
    /// launch, nothing but subtraction is derived from them, any missing,
    /// ambiguous, corrupt, partial, or regressed baseline fails closed, and at
    /// worst the record holds a baseline a compromised seat chose.
    pub(crate) fn rejoining(home: &Path, session: Option<&str>) -> ClaudeFold {
        let rejoining = session.is_some();
        let state = session.and_then(|session| restored_cost_state(home, session));
        ClaudeFold {
            rejoining,
            restored_cost: state.as_ref().map(|state| state.total_cost_usd),
            restored_model_usage: state.and_then(|state| state.model_usage),
            ..ClaudeFold::default()
        }
    }

    /// Whether an assistant line is the message the line before it began.
    /// Claude Code streams a message as a line per content block, each
    /// repeating the message's id and its usage, so a fold that counted
    /// every line read a seat's tokens two and a half times over (114
    /// Claude seats in the swarmail journal: 774.6M input against their
    /// transcripts' 315.1M). A line without an id is a message of its own.
    pub(super) fn repeats(&mut self, id: Option<Ident>) -> bool {
        let repeat = id.is_some() && id == self.message;
        self.message = id;
        repeat
    }

    /// Whether the stream has observed any assistant turn or settled `result`
    /// row, used by `claude`/`lanetally` and `qoder` to absorb a prompt
    /// `BrokenPipe` when the child exited 0 after producing work or a result.
    pub(crate) fn observed_work_or_result(&self) -> bool {
        self.turns > 0 || self.settled_result
    }

    /// One `result` folded: its usage, thinking count and turns added to
    /// what earlier results settled, and the sums written over the live
    /// estimate, which repeats a message's usage per content block and
    /// reads its output before it is final.
    pub(super) fn settle(&mut self, event: &Row<'_>, session_meta: &mut Map<String, Value>) {
        self.settled_result = true;
        let mut reported = claude_usage(event.at("/usage"));
        for (key, pointer) in [
            ("num_turns", "/num_turns"),
            (REASONING, "/usage/output_tokens_details/thinking_tokens"),
        ] {
            if let Some(value) = event.unsigned_count(pointer).filter(|value| *value != 0) {
                reported.insert(key.into(), Value::from(value));
            }
        }
        for (key, value) in reported {
            let value = value.as_u64().expect("claude usage is a positive integer");
            add_usage(&mut self.settled, &key, value);
        }
        for key in [CACHE_WRITE_5M, CACHE_WRITE_1H, REASONING] {
            if !self.settled.contains_key(key) {
                session_meta.remove(key);
            }
        }
        session_meta.extend(self.settled.clone());
        // Claude's thinking is a session figure, on the session record
        // only (decision 0035 ruling 4), and a SUBSET of output_tokens
        // (seat-record v6). Which of Claude's two figures is off when it
        // is not cannot be told from the stream, so it is then absent.
        // Compare against the output total the record will actually carry:
        // `claude_usage` drops an explicit zero result output, so a live
        // assistant estimate may remain in `session_meta` and must bound the
        // settled thinking count (decision 0071 rulings 3 and 5).
        let output = session_meta.get("output_tokens").and_then(Value::as_u64);
        let thought = session_meta.get(REASONING).and_then(Value::as_u64);
        if thought.is_some_and(|thought| !subset_admitted(thought, output)) {
            session_meta.remove(REASONING);
        }
        enforce_cache_write_tiers(session_meta);
        self.settle_cost(event, session_meta);
        self.settle_model_usage(event, session_meta);
    }

    fn settle_cost(&mut self, event: &Row<'_>, session_meta: &mut Map<String, Value>) {
        // The process's cumulative cost so far, less what `--resume` restored.
        // On a resumed launch with no valid `cost-state` baseline, or whenever
        // a cumulative `result` regresses below the launch baseline or a prior
        // `result`, fail closed (omit `total_cost_usd`).
        // `serde_json` numbers are always finite (invariant pinned by
        // `serde_json_numbers_are_always_finite`), so both `total` and
        // `baseline` are finite and non-negative, making `total - baseline`
        // finite without an unreachable `.is_finite()` branch.
        if matches!(self.cumulative_cost, CumulativeCost::Inconsistent) {
            session_meta.remove("total_cost_usd");
            return;
        }
        let Some(total) = event
            .number("/total_cost_usd")
            .filter(|total| *total >= 0.0)
        else {
            if event.has("/total_cost_usd")
                || matches!(self.cumulative_cost, CumulativeCost::Seen(_))
            {
                self.cumulative_cost = CumulativeCost::Inconsistent;
                session_meta.remove("total_cost_usd");
            } else if self.rejoining {
                session_meta.remove("total_cost_usd");
            }
            return;
        };
        if matches!(self.cumulative_cost, CumulativeCost::Seen(prev) if total < prev) {
            self.cumulative_cost = CumulativeCost::Inconsistent;
            session_meta.remove("total_cost_usd");
            return;
        }
        let baseline = if self.rejoining {
            let Some(restored) = self.restored_cost else {
                session_meta.remove("total_cost_usd");
                return;
            };
            restored
        } else {
            0.0
        };
        if total < baseline {
            self.cumulative_cost = CumulativeCost::Inconsistent;
            session_meta.remove("total_cost_usd");
            return;
        }
        self.cumulative_cost = CumulativeCost::Seen(total);
        let own = total - baseline;
        if own > 0.0 {
            session_meta.insert("total_cost_usd".into(), Value::from(own));
        } else {
            session_meta.remove("total_cost_usd");
        }
    }

    fn fail_model_usage(&mut self, session_meta: &mut Map<String, Value>) {
        self.cumulative_model_usage = CumulativeModelUsage::Inconsistent;
        session_meta.remove("model_usage");
    }

    fn deltas_exceed_own_cost(&self, deltas: &BTreeMap<String, RawModelUsage>) -> bool {
        let (CumulativeCost::Seen(total), Some(restored_cost)) =
            (&self.cumulative_cost, self.restored_cost)
        else {
            return false;
        };
        cost_deltas_exceed_own(*total, restored_cost, deltas)
    }

    fn settle_model_usage(&mut self, event: &Row<'_>, session_meta: &mut Map<String, Value>) {
        if matches!(self.cumulative_cost, CumulativeCost::Inconsistent) {
            self.fail_model_usage(session_meta);
            return;
        }
        if matches!(
            self.cumulative_model_usage,
            CumulativeModelUsage::Inconsistent
        ) {
            session_meta.remove("model_usage");
            return;
        }
        if !event.has("/modelUsage") {
            if matches!(self.cumulative_model_usage, CumulativeModelUsage::Seen(_)) {
                self.fail_model_usage(session_meta);
            } else {
                session_meta.remove("model_usage");
            }
            return;
        }
        let Some(current) = read_stream_model_usage(event, self.rejoining) else {
            self.fail_model_usage(session_meta);
            return;
        };
        if matches!(
            &self.cumulative_model_usage,
            CumulativeModelUsage::Seen(prev) if !is_monotonic_from(&current, prev)
        ) {
            self.fail_model_usage(session_meta);
            return;
        }
        let deltas = if self.rejoining {
            let Some(restored) = self.restored_model_usage.as_ref() else {
                session_meta.remove("model_usage");
                return;
            };
            let Some(deltas) = diff_against_baseline(&current, restored) else {
                self.fail_model_usage(session_meta);
                return;
            };
            if self.deltas_exceed_own_cost(&deltas) {
                self.fail_model_usage(session_meta);
                return;
            }
            deltas
        } else {
            current.clone()
        };
        let formatted = match format_model_usage(deltas) {
            Ok(formatted) => formatted,
            Err(_) => {
                self.fail_model_usage(session_meta);
                return;
            }
        };
        let nonzero: BTreeMap<String, RawModelUsage> = current
            .into_iter()
            .filter(|(_, usage)| !usage.is_zero())
            .collect();
        self.cumulative_model_usage = CumulativeModelUsage::Seen(nonzero);
        match formatted {
            Some(usage) => {
                session_meta.insert("model_usage".into(), usage);
            }
            None => {
                session_meta.remove("model_usage");
            }
        }
    }
}

/// Whether per-model cost deltas exceed the visit's own total cost delta
/// (failing closed on any non-finite operand, bound, or sum).
pub(super) fn cost_deltas_exceed_own(
    total: f64,
    restored_cost: f64,
    deltas: &BTreeMap<String, RawModelUsage>,
) -> bool {
    let own_cost = total - restored_cost;
    let bound = own_cost + 1e-6 * total.max(1.0);
    if !total.is_finite() || !restored_cost.is_finite() || !bound.is_finite() {
        return true;
    }
    sum_finite_costs(deltas.values().map(|u| u.cost_usd))
        .is_none_or(|delta_cost| delta_cost > bound)
}

#[derive(Clone, Copy)]
enum Event {
    System,
    Assistant,
    Result,
}

#[derive(Clone, Copy)]
pub(crate) enum Source<'a> {
    Claude,
    Qoder { model: Option<&'a str> },
}

impl Source<'_> {
    fn model(self, event: &Row<'_>) -> Option<String> {
        match self {
            Self::Claude => model_in_json(event),
            Self::Qoder { model } => model.map(str::to_owned),
        }
    }

    fn identity(self, event: &Row<'_>) -> Option<CapturedId> {
        match self {
            Self::Claude => CapturedId::claude(event),
            // Qoder disables session persistence, so its id is not a locator.
            Self::Qoder { .. } => None,
        }
    }
}

/// Classify a raw refusal before folding anything this row reported.
#[cfg(test)]
pub(crate) fn fold_stream_event(
    event: &Row<'_>,
    source: Source<'_>,
    fold: &mut ClaudeFold,
    meta: &mut Map<String, Value>,
    transcript: &mut Transcript,
    emit: &mut impl FnMut(&Emitted),
) -> Option<PreSessionRefusal> {
    fold_stream_event_with(event, source, fold, meta, transcript, emit, claude_refusal)
}

/// Classify a raw refusal with `classify` before folding anything this row
/// reported, so [`crate::drivers::HarnessDriver::classify_refusal`] is the
/// single refusal classifier in live stream folding (decision 0133).
pub(crate) fn fold_stream_event_with(
    event: &Row<'_>,
    source: Source<'_>,
    fold: &mut ClaudeFold,
    meta: &mut Map<String, Value>,
    transcript: &mut Transcript,
    emit: &mut impl FnMut(&Emitted),
    classify: impl FnOnce(&Row<'_>) -> Option<PreSessionRefusal>,
) -> Option<PreSessionRefusal> {
    let refusal = (fold.turns == 0).then(|| classify(event)).flatten();
    FoldInput {
        row: event,
        refusal,
        identity: source.identity(event),
    }
    .fold(|event, identity| {
        fold_event(event, identity, source, fold, meta, transcript, emit);
        None
    })
}

/// One Claude stream row folded into seat telemetry. Transcript records
/// become available as soon as init announces an id. Each tool-use block
/// becomes one seat-turn checkpoint, in order. Text-only turns emit one
/// checkpoint as well, and usage rides only the first checkpoint.
fn fold_event(
    event: &Row<'_>,
    identity: Option<CapturedId>,
    source: Source<'_>,
    fold: &mut ClaudeFold,
    session_meta: &mut Map<String, Value>,
    transcript: &mut Transcript,
    emit: &mut impl FnMut(&Emitted),
) {
    let kinds = &[
        ("system", Event::System),
        ("assistant", Event::Assistant),
        ("result", Event::Result),
    ];
    match event.kind("/type", kinds) {
        Some(Event::System) => {
            if let Some(identity) = identity {
                transcript.record(Locator::Session(identity), session_meta, emit);
            }
        }
        Some(Event::Assistant) => {
            let base = fold.turn(event, source, session_meta);
            emit_turn(event, base, emit);
        }
        Some(Event::Result) => {
            fold_result_meta(
                event,
                source.model(event),
                identity,
                session_meta,
                transcript,
                emit,
            );
            fold.settle(event, session_meta);
        }
        None => {}
    }
}

impl ClaudeFold {
    fn turn(
        &mut self,
        event: &Row<'_>,
        source: Source<'_>,
        meta: &mut Map<String, Value>,
    ) -> Map<String, Value> {
        let repeat = self.repeats(event.ident("/message/id"));
        self.turns += u64::from(!repeat);
        meta.insert("num_turns".into(), Value::from(self.turns));

        let mut base = Map::new();
        base.insert("turn".into(), Value::from(self.turns));
        // Each record names the effort it applied (decision 0035 ruling
        // 3). An absent or invalid token leaves the last valid one in meta.
        for (key, label, missing) in [
            ("model", source.model(event), MODEL_NOT_REPORTED),
            ("effort", effort_in_json(event), EFFORT_NOT_REPORTED),
        ] {
            if let Some(label) = &label {
                meta.insert(key.into(), Value::String(label.clone()));
            }
            base.insert(
                key.into(),
                Value::String(label.unwrap_or_else(|| missing.into())),
            );
        }
        if !repeat {
            // Thinking tokens are reported only in the result (0035 ruling 4).
            for (key, value) in claude_usage(event.at("/message/usage")) {
                add_usage(
                    meta,
                    &key,
                    value.as_u64().expect("claude usage is a positive integer"),
                );
                base.insert(key, value);
            }
            enforce_cache_write_tiers(meta);
        }
        base
    }
}

fn emit_turn(event: &Row<'_>, mut base: Map<String, Value>, emit: &mut impl FnMut(&Emitted)) {
    let blocks = event
        .items("/message/content")
        .into_iter()
        .flatten()
        .filter(|block| block.is("/type", "tool_use"));
    let mut emitted = false;
    for block in blocks {
        let mut checkpoint = base.clone();
        // The journal keeps only file_path, never commands, URLs or full inputs.
        if let Some(target) = block.text("/input/file_path") {
            checkpoint.insert(
                "target".into(),
                Value::String(target.chars().take(80).collect()),
            );
        }
        emit(&Emitted::new(
            Step::SeatTurn,
            onto_row(read_claude(&block), Value::Object(checkpoint)),
        ));
        if !emitted {
            for key in USAGE_FIELDS {
                base.remove(key);
            }
        }
        emitted = true;
    }
    if !emitted {
        emit(&Emitted::new(Step::SeatTurn, Value::Object(base)));
    }
}

/// Delegate the cache-write tier saturation and subset invariant to its single
/// executable home in `brokkr-core` (`finish_usage` -> `enforce_cache_write_tiers`).
fn validated_cache_write_tiers(
    total: Option<u64>,
    write_5m: Option<u64>,
    write_1h: Option<u64>,
) -> (Option<u64>, Option<u64>) {
    let Some(checked) = brokkr_core::seat::finish_usage(brokkr_core::seat::TokenUsage {
        cache_write_tokens: total,
        cache_write_5m_tokens: write_5m,
        cache_write_1h_tokens: write_1h,
        ..Default::default()
    }) else {
        return (None, None);
    };
    (checked.cache_write_5m_tokens, checked.cache_write_1h_tokens)
}

/// Drop cache-write tier counters from `meta` via [`validated_cache_write_tiers`].
fn enforce_cache_write_tiers(meta: &mut Map<String, Value>) {
    let write_5m = meta.get(CACHE_WRITE_5M).and_then(Value::as_u64);
    let write_1h = meta.get(CACHE_WRITE_1H).and_then(Value::as_u64);
    if write_5m.is_none() && write_1h.is_none() {
        return;
    }
    let write = meta.get(CACHE_WRITE).and_then(Value::as_u64);
    let (kept_5m, kept_1h) = validated_cache_write_tiers(write, write_5m, write_1h);
    if kept_5m.is_none() {
        meta.remove(CACHE_WRITE_5M);
    }
    if kept_1h.is_none() {
        meta.remove(CACHE_WRITE_1H);
    }
}

/// Claude reports cache reads and cache creations beside its uncached
/// input count. The seat record's input count is inclusive of reads,
/// while cache creations retain their own `cache_write_tokens` name and
/// optional 5m / 1h ephemeral subsets (dropped fail-closed if their sum
/// exceeds `cache_write_tokens`).
fn claude_usage(usage: Option<Row<'_>>) -> Map<String, Value> {
    let Some(usage) = usage else {
        return Map::new();
    };
    let raw = |path| usage.unsigned_count(path).unwrap_or_default();
    let read = raw("/cache_read_input_tokens");
    let write = raw("/cache_creation_input_tokens");
    let write_5m = raw("/cache_creation/ephemeral_5m_input_tokens");
    let write_1h = raw("/cache_creation/ephemeral_1h_input_tokens");
    let (kept_5m, kept_1h) = validated_cache_write_tiers(
        (write > 0).then_some(write),
        (write_5m > 0).then_some(write_5m),
        (write_1h > 0).then_some(write_1h),
    );
    let (input, cache_read) = match raw("/input_tokens").checked_add(read) {
        Some(total) => (total, read),
        None => (0, 0),
    };
    [
        ("input_tokens", input),
        ("output_tokens", raw("/output_tokens")),
        ("cache_read_tokens", cache_read),
        (CACHE_WRITE, write),
        (CACHE_WRITE_5M, kept_5m.unwrap_or_default()),
        (CACHE_WRITE_1H, kept_1h.unwrap_or_default()),
    ]
    .into_iter()
    .filter(|(_, count)| *count != 0)
    .map(|(key, count)| (key.to_owned(), Value::from(count)))
    .collect()
}
