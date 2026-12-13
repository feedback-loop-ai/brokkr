//! Codex's live stream checkpoints and session totals.

use serde_json::{json, Map, Value};

use super::capability_calls::{onto_codex_row, read_codex};
#[cfg(test)]
use super::refusal::codex_refusal;
use super::row::FoldInput;
use super::{
    add_usage, fold_result_meta, model_in_json, AdapterKind, CapturedId, CodexThreadEcho, Emitted,
    Locator, Row, Step, Transcript, EFFORT_NOT_REPORTED, MODEL_NOT_REPORTED,
};
use crate::drivers::{RefusalClassifier, RowOutcome};

pub(crate) mod usage;
pub(crate) use usage::CodexUsageBaseline;
use usage::CODEX_USAGE_KEYS;

#[derive(Clone, Copy)]
enum Event {
    Thread,
    Start,
    Item(Step),
    Complete,
    Result,
}

const EVENT_KINDS: &[(&str, Event)] = &[
    ("thread.started", Event::Thread),
    ("turn.started", Event::Start),
    ("item.started", Event::Item(Step::ItemStarted)),
    ("item.completed", Event::Item(Step::ItemCompleted)),
    ("turn.completed", Event::Complete),
    ("result", Event::Result),
];

/// Thread-identity confirmation state for Codex usage delta accounting,
/// latching on the exact same first non-empty `thread.started` event as
/// [`super::LaunchHold::observe`] (decision 0071 rulings 2, 3, and 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResumedThread {
    /// Cold launch with no offered root to confirm.
    Cold,
    /// Resumed launch awaiting the first non-empty `thread.started`.
    Pending(String),
    /// First non-empty `thread.started` confirmed the offered root.
    Confirmed,
    /// First non-empty `thread.started` named a different thread.
    Mismatched,
}

impl ResumedThread {
    pub(crate) fn from_offered(offered: Option<String>) -> Self {
        match offered {
            Some(thread) => Self::Pending(thread),
            None => Self::Cold,
        }
    }

    fn observe(&mut self, identity: &CapturedId, usage: &mut CodexUsageBaseline) {
        if !identity.is_non_empty() {
            return;
        }
        let Self::Pending(offered) = self else {
            return;
        };
        if identity.ident.is_offered(offered) {
            *self = Self::Confirmed;
        } else {
            // On `Confirmation::Mismatch` the harness named another thread than
            // the offered root, so fail closed on the prior cumulative baseline.
            *self = Self::Mismatched;
            usage.fail_closed();
        }
    }
}

/// Mutable fold state for one Codex invocation attempt (decision 0071
/// ruling 10: parameter object keeping `fold_codex_row_with` within the
/// parameter ceiling).
pub(crate) struct CodexFoldState<'a> {
    pub(crate) turn: u64,
    pub(crate) transcript: Transcript,
    pub(crate) echo: CodexThreadEcho<'a>,
    pub(crate) usage: CodexUsageBaseline,
    pub(crate) resumed_thread: ResumedThread,
}

/// Classify a refusal only before the first counted turn (0053). Keep
/// folding later rows so a recovered invocation retains its work.
#[cfg(test)]
pub(super) fn fold_codex_row(
    row: &Row<'_>,
    turn: &mut u64,
    session_meta: &mut Map<String, Value>,
    transcript: &mut Transcript,
    echo: &mut CodexThreadEcho<'_>,
    emit: &mut impl FnMut(&Emitted),
) -> RowOutcome {
    let mut state = CodexFoldState {
        turn: *turn,
        transcript: std::mem::replace(transcript, Transcript::none()),
        echo: std::mem::take(echo),
        usage: CodexUsageBaseline::Cold,
        resumed_thread: ResumedThread::Cold,
    };
    let outcome = fold_codex_row_with(row, &mut state, session_meta, emit, &codex_refusal);
    *turn = state.turn;
    *transcript = state.transcript;
    *echo = state.echo;
    outcome
}

/// [`fold_codex_row`] with an explicit refusal classifier supplied by
/// [`crate::drivers::run_held_on`] from `HarnessDriver::classify_refusal`.
pub(crate) fn fold_codex_row_with(
    row: &Row<'_>,
    state: &mut CodexFoldState<'_>,
    session_meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
    classify: RefusalClassifier<'_>,
) -> RowOutcome {
    let mut produced_result = false;
    let refusal = FoldInput {
        row,
        refusal: (state.turn == 0).then(|| classify(row)).flatten(),
        identity: CapturedId::codex(row),
    }
    .fold(|row, identity| {
        produced_result = fold_codex_event(row, identity, state, session_meta, emit);
        None
    });
    RowOutcome {
        refusal,
        produced_result,
    }
}

/// Fold Codex's stable `exec --json` JSONL into bounded live telemetry.
/// Commands, item bodies, model output, reasoning, and filesystem paths are
/// intentionally ignored; the journal records progress and usage, not a
/// transcript.
fn fold_codex_event(
    row: &Row<'_>,
    identity: Option<CapturedId>,
    state: &mut CodexFoldState<'_>,
    session_meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
) -> bool {
    let kind = row.kind("/type", EVENT_KINDS);
    match kind {
        Some(Event::Thread) => {
            if let Some(identity) = identity {
                state.resumed_thread.observe(&identity, &mut state.usage);
                state
                    .echo
                    .locate(state.transcript.home(), identity.ident.clone());
                // Publish the locator before work so a deadline after
                // the first turn still leaves a resume handle (0053 ruling 8).
                state
                    .transcript
                    .record(Locator::Session(identity), session_meta, emit);
            }
        }
        Some(Event::Start) => {
            state.turn += 1;
            emit(&Emitted::new(
                Step::TurnStarted,
                json!({"turn": state.turn, "harness": AdapterKind::Codex.checkpoint_harness()}),
            ));
        }
        Some(Event::Item(step)) => {
            let checkpoint =
                json!({"turn": state.turn, "harness": AdapterKind::Codex.checkpoint_harness()});
            let checkpoint = onto_codex_row(read_codex(row), row, checkpoint);
            emit(&Emitted::new(step, checkpoint));
        }
        Some(Event::Complete) => {
            let mut checkpoint = turn_checkpoint(row, state.turn, session_meta, &mut state.echo);
            if matches!(state.resumed_thread, ResumedThread::Pending(_)) {
                // On a resumed attempt, a `turn.completed` before a non-empty
                // `thread.started` confirms the offered root cannot subtract
                // the offered root's baseline; fail closed.
                state.usage.fail_closed();
            }
            fold_turn_usage(row, &mut state.usage, session_meta, &mut checkpoint);
            // The turn count is journaled HERE, not only from `result`.
            // Verified against codex-cli 0.148.0: a real `codex exec
            // --json` run ends at `turn.completed` and emits no `result`
            // event at all, so a codex seat's num_turns never reached
            // `brokkr stats costs` — the aggregator saw per-turn token keys it
            // does not sum and nothing else. Cost in USD is reported
            // nowhere in that stream (`usage` is token counts only), so
            // total_cost_usd stays absent rather than invented.
            session_meta.insert("num_turns".into(), Value::from(state.turn));
            emit(&Emitted::new(
                Step::TurnCompleted,
                Value::Object(checkpoint),
            ));
        }
        // Conformance shims and older clients may provide only final metadata.
        Some(Event::Result) => {
            fold_result_meta(
                row,
                model_in_json(row),
                identity,
                session_meta,
                &mut state.transcript,
                emit,
            );
            if let Some(value) = row.unsigned_count("/num_turns").filter(|value| *value > 0) {
                session_meta.insert("num_turns".into(), Value::from(value));
            }
            if let Some(value) = row.number("/total_cost_usd").filter(|value| *value > 0.0) {
                session_meta.insert("total_cost_usd".into(), Value::from(value));
            }
        }
        None => {}
    }
    matches!(kind, Some(Event::Start | Event::Complete | Event::Result))
}

fn turn_checkpoint(
    row: &Row<'_>,
    turn: u64,
    session_meta: &mut Map<String, Value>,
    echo: &mut CodexThreadEcho<'_>,
) -> Map<String, Value> {
    // Codex usually reports these through its rollout (0035 ruling 3).
    // A model the stream names is the more direct report.
    let (thread_model, effort) = echo.echo();
    let model = model_in_json(row).or(thread_model);
    if let Some(model) = &model {
        session_meta.insert("model".into(), Value::String(model.clone()));
    }
    if let Some(effort) = &effort {
        session_meta.insert("effort".into(), Value::String(effort.clone()));
    }
    Map::from_iter([
        ("turn".into(), Value::from(turn)),
        (
            "harness".into(),
            Value::from(AdapterKind::Codex.checkpoint_harness()),
        ),
        (
            "model".into(),
            Value::from(model.as_deref().unwrap_or(MODEL_NOT_REPORTED)),
        ),
        (
            "effort".into(),
            Value::from(effort.as_deref().unwrap_or(EFFORT_NOT_REPORTED)),
        ),
    ])
}

fn fold_turn_usage(
    row: &Row<'_>,
    baseline: &mut CodexUsageBaseline,
    meta: &mut Map<String, Value>,
    checkpoint: &mut Map<String, Value>,
) {
    match baseline {
        CodexUsageBaseline::Cold => {
            if let Some(usage) = row.at("/usage") {
                fold_usage(&usage, meta, checkpoint);
            }
        }
        CodexUsageBaseline::Ready(_) => {
            let Some(delta) = baseline.advance(row.raw_line()) else {
                return;
            };
            for (target, value) in delta.entries() {
                if value > 0 {
                    checkpoint.insert(target.into(), Value::from(value));
                    add_usage(meta, target, value);
                }
            }
        }
        CodexUsageBaseline::Unusable => {}
    }
}

fn fold_usage(usage: &Row<'_>, meta: &mut Map<String, Value>, checkpoint: &mut Map<String, Value>) {
    for key in &CODEX_USAGE_KEYS {
        if let Some(value) = usage.unsigned_count(key.pointer).filter(|value| *value > 0) {
            checkpoint.insert(key.journal.into(), Value::from(value));
            add_usage(meta, key.journal, value);
        }
    }
}
