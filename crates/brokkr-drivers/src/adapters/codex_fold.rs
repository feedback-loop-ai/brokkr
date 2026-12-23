//! Codex's live stream checkpoints and session totals.

use serde_json::{json, Map, Value};

use super::capability_calls::{onto_codex_row, read_codex};
use super::probe::admitted_tool_name;
#[cfg(test)]
use super::refusal::codex_refusal;
use super::row::FoldInput;
use super::{
    add_usage, fold_result_meta, insert_positive, model_in_json, subset_admitted, AdapterKind,
    CapturedId, CodexThreadEcho, Emitted, Locator, Row, Step, Transcript, EFFORT_NOT_REPORTED,
    MODEL_NOT_REPORTED,
};
use crate::drivers::{RefusalClassifier, RowOutcome};

pub(crate) mod usage;
pub(crate) use usage::CodexUsageBaseline;
use usage::{UsageEntry, CODEX_USAGE_KEYS};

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
    /// Accumulated cold-run totals and reported subsets so the result's
    /// subset counters stay valid across turns (decision 0071 rulings 3, 5).
    pub(crate) cold_usage: ColdUsage,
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
    cold_usage: &mut ColdUsage,
    emit: &mut impl FnMut(&Emitted),
) -> RowOutcome {
    let mut state = CodexFoldState {
        turn: *turn,
        transcript: std::mem::replace(transcript, Transcript::none()),
        echo: std::mem::take(echo),
        usage: CodexUsageBaseline::Cold,
        cold_usage: std::mem::take(cold_usage),
        resumed_thread: ResumedThread::Cold,
    };
    let outcome = fold_codex_row_with(row, &mut state, session_meta, emit, &codex_refusal);
    *turn = state.turn;
    *transcript = state.transcript;
    *echo = state.echo;
    *cold_usage = state.cold_usage;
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
        drift: None,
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
            // An item before any `turn.started` is still work under the first
            // turn: v9's tool->turn dependency refuses an item checkpoint
            // without a positive turn, so clamp to 1 rather than writing zero.
            // Completion and result rows carry no tool and omit a zero
            // `turn`/`num_turns` (decision 0175).
            let turn = state.turn.max(1);
            let checkpoint =
                json!({"turn": turn, "harness": AdapterKind::Codex.checkpoint_harness()});
            let mut checkpoint = onto_codex_row(read_codex(row), row, checkpoint);
            keep_admitted_tool(&mut checkpoint, row);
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
            fold_turn_usage(
                row,
                &mut state.usage,
                &mut state.cold_usage,
                session_meta,
                &mut checkpoint,
            );
            // The turn count is journaled HERE, not only from `result`.
            // Verified against codex-cli 0.148.0: a real `codex exec
            // --json` run ends at `turn.completed` and emits no `result`
            // event at all, so a codex seat's num_turns never reached
            // `brokkr stats costs` — the aggregator saw per-turn token keys it
            // does not sum and nothing else. Cost in USD is reported
            // nowhere in that stream (`usage` is token counts only), so
            // total_cost_usd stays absent rather than invented.
            insert_positive(session_meta, "num_turns", state.turn);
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

/// Keep the codex item checkpoint's shown tool only when the item type the
/// harness reported is one the seat-record `tool` field accepts, omitting an
/// empty or malformed item type instead of emitting a row the frozen v9
/// checkpoint fence refuses (decision 0071 ruling 3). The wire grammar is
/// checked on the raw item type before masking, matching pi's and
/// opencode's `seat_record_tool` edge; the engine's whole observation is
/// left untouched.
fn keep_admitted_tool(checkpoint: &mut Value, row: &Row<'_>) {
    let admitted = row.wire_text("/item/type").is_none_or(admitted_tool_name);
    if !admitted {
        checkpoint
            .as_object_mut()
            .expect("codex item checkpoint is a JSON object")
            .remove("tool");
    }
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
    let mut checkpoint = Map::new();
    insert_positive(&mut checkpoint, "turn", turn);
    checkpoint.extend([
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
    ]);
    checkpoint
}

fn fold_turn_usage(
    row: &Row<'_>,
    baseline: &mut CodexUsageBaseline,
    cold: &mut ColdUsage,
    meta: &mut Map<String, Value>,
    checkpoint: &mut Map<String, Value>,
) {
    match baseline {
        CodexUsageBaseline::Cold => {
            if let Some(usage) = row.at("/usage") {
                fold_usage(&usage, cold, meta, checkpoint);
            }
        }
        CodexUsageBaseline::Ready(_) => {
            let Some(delta) = baseline.advance(row.raw_line()) else {
                return;
            };
            record_usage(&delta.entries(), meta, checkpoint);
        }
        CodexUsageBaseline::Unusable => {}
    }
}

/// The position of `key` in the full [`CODEX_USAGE_KEYS`] entry table.
fn usage_index(entries: &[UsageEntry], key: &str) -> usize {
    entries
        .iter()
        .position(|entry| entry.key == key)
        .expect("every subset total is a usage key")
}

/// The total a subset counter is checked against, or `None` when that total
/// was absent from the reading: every entry array is the full
/// [`CODEX_USAGE_KEYS`] table, so the total key is always present.
fn usage_total(entries: &[UsageEntry], key: &str) -> Option<u64> {
    entries[usage_index(entries, key)].value
}

/// The positive counters one reading admits, keyed by journal name after its
/// own subset pair is checked through [`subset_admitted`].
fn admitted_entries(entries: &[UsageEntry]) -> Vec<(&'static str, u64)> {
    let mut admitted = Vec::new();
    for entry in entries {
        let Some(value) = entry.value else {
            continue;
        };
        let keep = match entry.subset_of {
            Some(total_key) => subset_admitted(value, usage_total(entries, total_key)),
            None => subset_admitted(value, None),
        };
        if keep {
            admitted.push((entry.key, value));
        }
    }
    admitted
}

/// Write one reading's admitted counters onto its checkpoint.
fn insert_admitted(admitted: &[(&'static str, u64)], checkpoint: &mut Map<String, Value>) {
    for &(key, value) in admitted {
        checkpoint.insert(key.into(), Value::from(value));
    }
}

/// Record accepted resumed delta counters into both `meta` and `checkpoint`
/// once, applying the v9 positive and subset guards through their single
/// home [`subset_admitted`].
fn record_usage(
    entries: &[UsageEntry],
    meta: &mut Map<String, Value>,
    checkpoint: &mut Map<String, Value>,
) {
    let admitted = admitted_entries(entries);
    for &(key, value) in &admitted {
        add_usage(meta, key, value);
    }
    insert_admitted(&admitted, checkpoint);
}

/// Accumulates a cold invocation's reported totals and subsets across turns
/// so the result's subset counters never exceed an accumulated total. A
/// subset reported beside an absent total stays positive; when a smaller
/// total later arrives it is bounded to that total and the reported excess
/// is kept, so a later larger total restores it instead of the counts being
/// silently lost (decision 0071 rulings 3 and 5).
#[derive(Default)]
pub(crate) struct ColdUsage {
    totals: [Option<u64>; CODEX_USAGE_KEYS.len()],
    subsets: [u64; CODEX_USAGE_KEYS.len()],
}

impl ColdUsage {
    fn record(
        &mut self,
        entries: &[UsageEntry],
        admitted: &[(&'static str, u64)],
        meta: &mut Map<String, Value>,
    ) {
        for &(key, value) in admitted {
            let index = usage_index(entries, key);
            match entries[index].subset_of {
                None => {
                    self.totals[index] =
                        Some(self.totals[index].unwrap_or(0).saturating_add(value));
                    add_usage(meta, key, value);
                }
                Some(_) => {
                    self.subsets[index] = self.subsets[index].saturating_add(value);
                }
            }
        }
        for (index, entry) in entries.iter().enumerate() {
            let Some(total_key) = entry.subset_of else {
                continue;
            };
            let total = self.totals[usage_index(entries, total_key)];
            let allowed = total.map_or(self.subsets[index], |total| self.subsets[index].min(total));
            if !insert_positive(meta, entry.key, allowed) {
                meta.remove(entry.key);
            }
        }
    }
}

fn fold_usage(
    usage: &Row<'_>,
    cold: &mut ColdUsage,
    meta: &mut Map<String, Value>,
    checkpoint: &mut Map<String, Value>,
) {
    let entries = CODEX_USAGE_KEYS.map(|key| UsageEntry {
        key: key.journal,
        value: usage.unsigned_count(key.pointer),
        subset_of: key.subset_of,
    });
    let admitted = admitted_entries(&entries);
    insert_admitted(&admitted, checkpoint);
    cold.record(&entries, &admitted, meta);
}
