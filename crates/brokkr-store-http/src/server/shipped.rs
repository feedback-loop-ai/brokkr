//! The log a projection is rebuilt from over HTTP: the client's verified
//! runs, shipped whole, read here as an [`EventLog`] that refuses every
//! write (decision 0156 ruling 2).

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventEnvelope;
use brokkr_store::ports::{EventLog, RunMetadata};
use brokkr_store::StoreError;
use serde_json::Value;

use crate::body::ShippedRun;
use crate::HttpStoreError;

/// A client's verified runs, read-only.
pub(crate) struct ShippedLog {
    runs: Vec<ShippedRun>,
}

impl ShippedLog {
    pub(crate) fn new(runs: Vec<ShippedRun>) -> ShippedLog {
        ShippedLog { runs }
    }

    fn run(&self, run_id: &str) -> Result<&ShippedRun, StoreError> {
        self.runs
            .iter()
            .find(|run| run.run_id == run_id)
            .ok_or_else(|| StoreError::RunNotFound(run_id.to_string()))
    }
}

fn refused() -> Result<(), StoreError> {
    Err(HttpStoreError::ShippedLogWrite.into())
}

impl EventLog for ShippedLog {
    fn create_run(&self, _run_id: &str, _manifest: &Value) -> Result<(), StoreError> {
        refused()
    }

    fn create_run_with_events(
        &self,
        _run_id: &str,
        _manifest: &Value,
        _envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        refused()
    }

    fn append_envelopes(
        &self,
        _run_id: &str,
        _expected_head: (u64, &str),
        _envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        refused()
    }

    fn import_run_stream(
        &self,
        _run_id: &str,
        _manifest: &Value,
        _envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        refused()
    }

    fn adopt_run_stream(
        &self,
        _run_id: &str,
        _manifest: &brokkr_store::ports::AdoptionManifest,
        _envelopes: &[EventEnvelope],
        _arrival: &brokkr_store::Arrival,
    ) -> Result<(), StoreError> {
        refused()
    }

    fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        Ok(self.run(run_id)?.events.last().map_or_else(
            || (0, ZERO_HASH.to_string()),
            |last| (last.seq, last.event_hash.clone()),
        ))
    }

    fn read_stream(&self, run_id: &str, from_seq: u64) -> Result<Vec<EventEnvelope>, StoreError> {
        Ok(self
            .run(run_id)?
            .events
            .iter()
            .filter(|event| event.seq >= from_seq)
            .cloned()
            .collect())
    }

    fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
        Ok(self.run(run_id)?.manifest.clone())
    }

    fn run_metadata(&self, run_id: &str) -> Result<Option<RunMetadata>, StoreError> {
        Ok(self.run(run_id)?.metadata.clone())
    }

    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        Ok(self.runs.iter().map(|run| run.run_id.clone()).collect())
    }
}
