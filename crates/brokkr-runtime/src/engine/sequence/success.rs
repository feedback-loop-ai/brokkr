//! The one append-and-refusal fence a successful effect result passes
//! through (decision 0034, ruling 6), for a final result and an early
//! sequence ending alike.

use brokkr_core::envelope::EventType;
use brokkr_store::{SeatRecordError, StoreError};
use serde_json::Value;

use super::super::{Engine, EngineError};

impl Engine {
    /// Append a successful result under the seat-record fence (decision
    /// 0034, ruling 6; amended by proposed decision 0140): a refused result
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
        run: &super::SequenceRun,
        at: &super::StepAt,
        ran: super::StepRun,
        carried: &mut super::Carried,
    ) -> Result<super::StepVerdict<()>, EngineError> {
        let (span, attempt_id) = (
            super::super::heads::Span::Step,
            Some(run.attempt_id.to_string()),
        );
        if self
            .finish_gate_head_check(span, run.effect_id, attempt_id)?
            .is_some()
        {
            return Ok(super::StepVerdict::Ended);
        }
        self.settle_step(run, at, ran, carried)
    }
}
