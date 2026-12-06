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
}
