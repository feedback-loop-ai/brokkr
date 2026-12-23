//! The probe's adapter bound (decision 0103 ruling 4(a)): a probe ends
//! only on a provider's answer, and that answer is a model-output event,
//! never a session start, `turn.started`, `accepted`, a spawn, a hang or
//! an error. The first answer is admitted and no second; a probe that
//! ends with none carries no answer.

use serde_json::Value;

use super::{row::Row, AdapterKind, Emitted, Step};
use crate::native_controls::grammar;
use crate::Probe;

/// A start's optional probe marker. Absent is not a probe; present must
/// be the marker, so a `false` is refused rather than read as absence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(super) enum ProbeRequest {
    #[error("seat refused to start: the start's `probe` field is present but not true")]
    Malformed,
}

pub(super) fn requested(start: &Value) -> Result<bool, ProbeRequest> {
    match start.get("probe") {
        None => Ok(false),
        Some(value) => serde_json::from_value::<Probe>(value.clone())
            .map(|_| true)
            .map_err(|_| ProbeRequest::Malformed),
    }
}

/// One invocation's probe bound: the first answer's checkpoint, and
/// nothing after it.
#[derive(Default)]
pub(crate) struct ProbeAnswer {
    requested: bool,
    answer: Option<Value>,
}

impl ProbeAnswer {
    pub(crate) fn new(requested: bool) -> ProbeAnswer {
        ProbeAnswer {
            requested,
            answer: None,
        }
    }

    pub(crate) fn requested(&self) -> bool {
        self.requested
    }

    /// Does `row` answer this invocation's probe? Only when a probe was
    /// requested, and only by the adapter's model-output answer
    /// ([`is_answer`]). One home for every family's reader.
    pub(super) fn answers(&self, kind: AdapterKind, row: &Row<'_>) -> bool {
        self.requested && is_answer(kind, row)
    }

    /// Has the first answer been admitted? The adapter stops its harness
    /// at that point (decision 0103 ruling 4(a)).
    pub(crate) fn answered(&self) -> bool {
        self.answer.is_some()
    }

    /// Admit this event's checkpoints if it is the adapter's answer. The
    /// first answer latches; a later one is not admitted.
    pub(super) fn admit(&mut self, answer_event: bool, emitted: &[Value]) {
        if !self.requested || self.answer.is_some() || !answer_event {
            return;
        }
        self.answer = emitted.first().cloned();
    }

    pub(crate) fn take(&mut self) -> Option<Value> {
        self.answer.take()
    }
}

/// Is this event the adapter's model-output answer for a probe?
pub(super) fn is_answer(kind: AdapterKind, event: &Row<'_>) -> bool {
    crate::drivers::Driver::of(kind).is_probe_answer(event)
}

/// One checkpoint as a seat row: masked on the parsed strings (decision
/// 0012, layer 5), then the two sentinels the seat record's fields require
/// when the harness reported neither. Every fold emits a JSON object and
/// the seat record (0034) is defined on objects.
pub(crate) fn seat_row(
    kind: AdapterKind,
    bindings: &[crate::secret::BoundSecret],
    data: &Value,
) -> Value {
    let mut data = data.clone();
    if !bindings.is_empty() {
        crate::secret::mask_json(&mut data, bindings);
    }
    let checkpoint = data
        .as_object_mut()
        .expect("driver checkpoints are JSON objects");
    let (default_model, default_effort) = crate::drivers::Driver::of(kind).default_sentinels();
    checkpoint
        .entry("model")
        .or_insert_with(|| Value::String(default_model.to_string()));
    // The same default, one field over (decision 0035 ruling 3): a fold
    // that read its harness's echo has already written the level.
    checkpoint
        .entry("effort")
        .or_insert_with(|| Value::String(default_effort.to_string()));
    data
}

/// Publish a checkpoint through the shared mask. An item start's file
/// target has its own text projection, which also masks JSON-escaped
/// spellings. Keep only a prefix of that projection so clipping cannot
/// expose a partial binding or create a new spelling.
pub(super) fn seat_checkpoint(
    kind: AdapterKind,
    bindings: &[crate::secret::BoundSecret],
    data: &Emitted,
) -> Value {
    let (Step::ItemStarted, Some(Value::String(target))) = (data.step, data.row.get("target"))
    else {
        return seat_row(kind, bindings, &data.row);
    };
    let mut row = data.row.clone();
    let bounded = bounded_target(&crate::secret::mask_projected(target, bindings));
    let object = row
        .as_object_mut()
        .expect("driver checkpoints are JSON objects");
    if bounded.is_empty() {
        object.remove("target");
    } else {
        object.insert("target".into(), Value::String(bounded));
    }
    // `seat_row` masks the whole row last, including the projected target
    // and its key, so no bound value can ride in unmasked or bypass the
    // engine's masked-key refusal (decision 0114 D3 invariants 1-3).
    let mut row = seat_row(kind, bindings, &row);
    // That second mask can expand a marker whose text contains a bound
    // value (a binding spelling `secret`, say), so the 80-character bound
    // must hold on the value emitted AFTER the final mask (decision 0175
    // rulings 2 and 3). Find the field by its masked key, the same key
    // `seat_row` wrote.
    let key = crate::secret::mask_text(b"target", bindings);
    if let Some(Value::String(text)) = row.get_mut(&key) {
        *text = bounded_target(text);
    }
    row
}

/// A target projection bounded to the seat-record `target` ceiling,
/// stopping at the first control character so a clipped value never
/// carries one (decision 0175 rulings 2 and 3).
fn bounded_target(text: &str) -> String {
    text.chars()
        .take(80)
        .take_while(|character| !character.is_control())
        .collect()
}

/// A wire tool name must be one the seat-record checkpoint `tool` field
/// accepts: a non-empty ASCII identifier at most 80 bytes, beginning with
/// an alphanumeric. Anything else fails the wire decode (decision 0071
/// ruling 3).
pub(crate) fn admitted_tool_name(name: &str) -> bool {
    let Some(first) = name.bytes().next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && name.len() <= 80
        && name.bytes().skip(1).all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'/' | b'-')
        })
}

/// The short alias for `--model` in `kind`'s native command grammar.
pub(crate) fn model_flag(kind: AdapterKind) -> Option<&'static str> {
    // Qoder reads its declared short flag at its own launch (#1178).
    // The shared reader has no grammar for Qoder (#1256, item 6).
    grammar::grammar(kind.command_name())?
        .options
        .iter()
        .filter(|spec| spec.canonical == "--model")
        .flat_map(|spec| spec.aliases.iter().copied())
        .next()
}

/// Did the invocation end by a signal without producing an answer?
pub(super) fn unanswered_signal(answer_present: bool, exit_code: i32) -> bool {
    !answer_present && super::lost::ended_by_signal(exit_code)
}

/// One probe invocation's settled outcome for [`report_answer`].
pub(super) struct ProbeReport {
    pub(super) effect_id: String,
    pub(super) attempt_id: String,
    pub(super) answer: Option<Value>,
    pub(super) refusal: Option<crate::PreSessionRefusal>,
    pub(super) began_work: bool,
    pub(super) exit_code: i32,
    pub(super) launch: super::LaunchTerminal,
}

/// Report a probe's one answer, or its typed refusal, or say it has
/// neither. The answer is the checkpoint the model-output event emitted;
/// `accepted` alone is never one (decision 0103 ruling 4(a)). A refusal
/// before any answer travels through the same refusal-to-start check as an
/// ordinary attempt (decision 0103 ruling 1(a)), so a child ended by a
/// signal without an answer parks as lost rather than returning a typed
/// refusal.
pub(super) fn report_answer(
    send: &mut impl FnMut(crate::Body),
    kind: AdapterKind,
    bindings: &[crate::secret::BoundSecret],
    report: ProbeReport,
) {
    if unanswered_signal(report.answer.is_some(), report.exit_code) {
        super::lost::by_signal(report.exit_code);
        return;
    }
    let refusal = super::lost::refusal_to_start(
        report.refusal,
        report.began_work,
        || false,
        report.exit_code,
        report.launch,
    );
    match report.answer {
        Some(answer) => {
            let row = seat_row(kind, bindings, &answer);
            send(crate::Body::Accepted {
                effect_id: report.effect_id.clone(),
                attempt_id: report.attempt_id.clone(),
                session_ref: None,
                idempotency_key: None,
            });
            send(crate::Body::Checkpoint {
                effect_id: report.effect_id.clone(),
                attempt_id: report.attempt_id.clone(),
                data: row.clone(),
            });
            send(crate::Body::Result {
                refusal: None,
                effect_id: report.effect_id,
                attempt_id: report.attempt_id,
                status: crate::ResultStatus::Succeeded,
                result: Some(row),
                error: None,
            });
        }
        None => send(crate::Body::Result {
            refusal,
            effect_id: report.effect_id,
            attempt_id: report.attempt_id,
            status: crate::ResultStatus::Failed,
            result: None,
            error: Some("probe ended without an answer".into()),
        }),
    }
}

/// A start refused before anything launches: `failed`, no `accepted` and
/// no checkpoint (decision 0053's failure to start).
pub(super) fn refused_start(
    send: &mut impl FnMut(crate::Body),
    effect_id: String,
    attempt_id: String,
    error: String,
) {
    send(crate::Body::Result {
        refusal: None,
        effect_id,
        attempt_id,
        status: crate::ResultStatus::Failed,
        result: None,
        error: Some(error),
    });
}

/// A determinate configuration refusal after the driver has accepted: it
/// keeps `accepted` exactly as it always was, so only a provider refusal
/// moves the fail-to-start boundary.
pub(super) fn determinate_failure(
    send: &mut impl FnMut(crate::Body),
    effect_id: &str,
    attempt_id: &str,
    error: String,
) {
    send(crate::Body::Accepted {
        effect_id: effect_id.to_string(),
        attempt_id: attempt_id.to_string(),
        session_ref: None,
        idempotency_key: None,
    });
    send(crate::Body::Result {
        refusal: None,
        effect_id: effect_id.to_string(),
        attempt_id: attempt_id.to_string(),
        status: crate::ResultStatus::Failed,
        result: None,
        error: Some(error),
    });
}

/// Send `accepted` once, flushing the pre-session rows buffered while the
/// session was opening. The one home of decision 0053's boundary and the
/// buffer's flush discipline.
pub(super) fn accept_and_flush(
    send: &mut impl FnMut(crate::Body),
    effect_id: &str,
    attempt_id: &str,
    idempotency_key: Option<&str>,
    accepted_sent: &mut bool,
    buffered: &mut Vec<(Step, Value)>,
) {
    if *accepted_sent {
        return;
    }
    *accepted_sent = true;
    send(crate::Body::Accepted {
        effect_id: effect_id.to_string(),
        attempt_id: attempt_id.to_string(),
        session_ref: None,
        idempotency_key: idempotency_key.map(str::to_string),
    });
    for (_, row) in buffered.drain(..) {
        send(crate::Body::Checkpoint {
            effect_id: effect_id.to_string(),
            attempt_id: attempt_id.to_string(),
            data: row,
        });
    }
}

/// Fold one event through `fold`, capturing the checkpoints it emitted so
/// a probe can admit the first answer and no second. The capture wraps
/// the same `watch` the ordinary path uses, so a probe's answer is the
/// checkpoint that event emitted — never one rebuilt here.
pub(crate) fn fold_capturing<T>(
    probe: &mut ProbeAnswer,
    answer_event: bool,
    watch: &mut impl FnMut(&Emitted),
    fold: impl FnOnce(&mut dyn FnMut(&Emitted)) -> T,
) -> T {
    let mut emitted: Vec<Value> = Vec::new();
    let classified = {
        let mut capture = |data: &Emitted| {
            if answer_event {
                emitted.push(data.row.clone());
            }
            watch(data);
        };
        fold(&mut capture)
    };
    probe.admit(answer_event, &emitted);
    classified
}

#[cfg(test)]
mod tests;

/// Extract the `idempotency_key` to echo in `accepted` (`driver-replay/v1`,
/// decision 0006's 2026-10-11 addendum, ruling 4). Only the built-in `exec`
/// driver echoes it; model harnesses never claim delivery.
pub(super) fn echo_idempotency_key(kind: AdapterKind, key: Option<&str>) -> Option<&str> {
    (kind == AdapterKind::Exec).then_some(key).flatten()
}
