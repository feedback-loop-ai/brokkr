//! Driver checkpoint identity, decided before its wire row is masked.

use serde_json::{json, Value};

use crate::adapter_data::AdapterKind;
use crate::drivers::secret_mask::{AttemptSecrets, LiveMaskState};
use crate::secret::BoundSecret;
use crate::Body;

use super::probe::{self, seat_checkpoint};
use super::row::CapturedId;

/// Maximum live checkpoints held while a watched staged credential file has
/// changed and does not yet parse. Passing this limit drops held rows and
/// latches a staged-refresh refusal.
pub(crate) const MAX_HELD_CHECKPOINT_ROWS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Step {
    Transcript,
    HarnessStarted,
    RootRetracted,
    ExecStarted,
    SeatTurn,
    TurnStarted,
    ItemStarted,
    ItemCompleted,
    TurnCompleted,
    SessionFinished(AdapterKind),
}

impl Step {
    pub(super) fn as_str(self) -> &'static str {
        self.word()
    }

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Transcript => "transcript",
            Self::HarnessStarted => "harness-started",
            Self::RootRetracted => "root-retracted",
            Self::ExecStarted => "exec-started",
            Self::SeatTurn => "seat-turn",
            Self::TurnStarted => "turn-started",
            Self::ItemStarted => "item-started",
            Self::ItemCompleted => "item-completed",
            Self::TurnCompleted => "turn-completed",
            Self::SessionFinished(kind) => kind.session_finished(),
        }
    }
}

/// A checkpoint proves work only beyond the two pre-session steps.
pub(super) fn begins_work(step: Step) -> bool {
    match step {
        Step::Transcript
        | Step::HarnessStarted
        | Step::RootRetracted
        | Step::SessionFinished(_) => false,
        Step::ExecStarted
        | Step::SeatTurn
        | Step::TurnStarted
        | Step::ItemStarted
        | Step::ItemCompleted
        | Step::TurnCompleted => true,
    }
}

pub(crate) struct Emitted {
    pub(crate) step: Step,
    pub(crate) row: Value,
    pub(super) identity: Option<CapturedId>,
}

impl Emitted {
    pub(crate) fn new(step: Step, mut row: Value) -> Self {
        row["step"] = Value::String(step.as_str().into());
        Self {
            step,
            row,
            identity: None,
        }
    }

    pub(crate) fn transcript(address: &Value, identity: Option<CapturedId>) -> Self {
        let mut emitted = Self::new(Step::Transcript, json!({"transcript": address}));
        emitted.identity = identity;
        emitted
    }
}

impl super::LaunchHold {
    /// The one door every emitted row passes through, so that the
    /// harness naming its own session is what publishes the launch —
    /// and publishes it BEFORE the first work row, where decision 0053's
    /// buffer will keep it in order.
    ///
    /// Claude and Codex attach the raw identity to their transcript
    /// checkpoint. Dsh confirms its session separately from its retained
    /// directory locator.
    pub(crate) fn observe(&mut self, data: &Emitted, emit: &mut impl FnMut(&Emitted)) {
        emit(data);
        if begins_work(data.step) {
            self.began_work = true;
        }
        if self.outcome.is_some()
            || data.step != Step::Transcript
            || !self.plan.confirms_from_locator
        {
            return;
        }
        if let Some(identity) = data.identity.as_ref().filter(|id| id.is_non_empty()) {
            self.confirm(&identity.ident, &identity.display, emit);
        }
    }
}

/// Live checkpoint gate for one seat attempt.
///
/// Buffers pre-session checkpoints until work begins (decision 0053) and holds
/// raw checkpoints while a watched staged credential file is half-written so no
/// live row is ever published under a stale mask (decision 0166).
pub(super) struct LiveCheckpoints<'a> {
    kind: AdapterKind,
    probe: bool,
    effect_id: &'a str,
    attempt_id: &'a str,
    echo_key: Option<&'a str>,
    accepted_sent: bool,
    began_work: bool,
    buffered: Vec<(Step, Value)>,
    held: Vec<Emitted>,
}

impl<'a> LiveCheckpoints<'a> {
    pub(super) fn new(
        kind: AdapterKind,
        probe: bool,
        effect_id: &'a str,
        attempt_id: &'a str,
        echo_key: Option<&'a str>,
    ) -> Self {
        Self {
            kind,
            probe,
            effect_id,
            attempt_id,
            echo_key,
            accepted_sent: false,
            began_work: false,
            buffered: Vec::new(),
            held: Vec::new(),
        }
    }

    pub(super) fn began_work(&self) -> bool {
        self.began_work
    }

    /// Probe output is reported after invocation. Live output requires a
    /// non-stale, valid staged credential so a row cannot reveal an unobserved
    /// refresh: while the staged file has changed and does not parse, rows are
    /// held in order up to [`MAX_HELD_CHECKPOINT_ROWS`] and published only
    /// after a later refresh parses a version that byte-extends every
    /// unparseable snapshot seen in the window. A latched violation drops the
    /// held rows.
    pub(super) fn live_checkpoint(
        &mut self,
        data: &Emitted,
        secrets: &AttemptSecrets,
        send: &mut impl FnMut(Body),
    ) {
        if self.probe {
            return;
        }
        match secrets.live_mask() {
            LiveMaskState::Ready(bindings) => {
                self.publish_held(&bindings, send);
                self.publish(data.step, seat_checkpoint(self.kind, &bindings, data), send);
            }
            LiveMaskState::Stale => {
                if self.held.len() >= MAX_HELD_CHECKPOINT_ROWS {
                    self.held.clear();
                    secrets.latch_hold_limit(MAX_HELD_CHECKPOINT_ROWS);
                    return;
                }
                self.held.push(Emitted {
                    step: data.step,
                    row: data.row.clone(),
                    identity: None,
                });
            }
            LiveMaskState::Violated => {
                self.held.clear();
            }
        }
    }

    /// Refresh any watched staged credential once; if the mask is ready
    /// (decision 0166), publish held rows masked in order, otherwise drop them.
    /// A non-extending or invalid recovery latches a violation, so the mask
    /// is not ready and no held row is published.
    pub(super) fn flush_held(&mut self, secrets: &AttemptSecrets, send: &mut impl FnMut(Body)) {
        match secrets.live_mask() {
            LiveMaskState::Ready(bindings) => self.publish_held(&bindings, send),
            LiveMaskState::Stale | LiveMaskState::Violated => self.held.clear(),
        }
    }

    fn publish_held(&mut self, bindings: &[BoundSecret], send: &mut impl FnMut(Body)) {
        let pending = std::mem::take(&mut self.held);
        for held in pending {
            self.publish(held.step, seat_checkpoint(self.kind, bindings, &held), send);
        }
    }

    /// Send `accepted` once and flush buffered pre-session checkpoints, never
    /// touching unmasked held rows.
    pub(super) fn accept_and_flush(&mut self, send: &mut impl FnMut(Body)) {
        probe::accept_and_flush(
            send,
            self.effect_id,
            self.attempt_id,
            self.echo_key,
            &mut self.accepted_sent,
            &mut self.buffered,
        );
    }

    fn publish(&mut self, step: Step, row: Value, send: &mut impl FnMut(Body)) {
        if self.began_work || begins_work(step) {
            self.began_work = true;
            self.accept_and_flush(send);
            send(Body::Checkpoint {
                effect_id: self.effect_id.to_owned(),
                attempt_id: self.attempt_id.to_owned(),
                data: row,
            });
        } else {
            self.buffered.push((step, row));
        }
    }
}

#[cfg(test)]
mod tests;
