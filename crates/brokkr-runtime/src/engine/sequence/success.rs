//! The one append-and-refusal fence a successful effect result passes
//! through (decision 0034, ruling 6), for a final result and an early
//! sequence ending alike.

use brokkr_core::envelope::EventType;
use brokkr_store::{SeatRecordError, StoreError};
use serde_json::Value;

use super::super::heads::Span;
use super::super::{Engine, EngineError, Unproven};
use super::{Carried, SequenceRun, StepAt, StepRun, StepVerdict};
use crate::bundle::SeatClass;

impl Engine {
    /// Append a successful result under the seat-record fence (decision
    /// 0034, ruling 6; amended by decision 0140): a refused result
    /// is handed to `on_refused` so the caller applies the replay reach gate
    /// instead of turning it into an engine error.
    pub(crate) fn append_succeeded_under_fence(
        &mut self,
        payload: Value,
        attempt_id: &str,
        on_refused: impl FnOnce(&mut Self, SeatRecordError) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        match self.append(
            EventType::EffectSucceeded,
            payload,
            Some(attempt_id.to_string()),
        ) {
            Ok(_) => Ok(()),
            Err(EngineError::Store(StoreError::SeatRecord(refusal))) => on_refused(self, refusal),
            Err(error) => Err(error),
        }
    }

    pub(super) fn settle_step_with_head(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        ran: StepRun,
        carried: &mut Carried,
    ) -> Result<StepVerdict<()>, EngineError> {
        if !matches!(ran.unproven, Unproven::Proven) {
            carried.all_settled = false;
        }
        if at.step.class == SeatClass::Work {
            if let Some(head) = self.changed_private_head() {
                carried.work_head = Some(head);
            }
        }
        if let Some(reason) = self.check_gate_span(Span::Step, run.effect_id) {
            if let Some(kept) =
                self.settle_gate_defect_private_git(carried.work_head.take(), carried.all_settled)
            {
                self.append_kept_notice_to_stderr(&kept.to_string());
            }
            self.append_gate_defect(run.effect_id, Some(run.attempt_id.to_string()), &reason)?;
            return Ok(StepVerdict::Ended);
        }
        self.settle_step(run, at, ran, carried)
    }
}
