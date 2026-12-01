//! `&T` forwarding impls of the three storage ports, so a borrowed backend
//! is itself a port (decision 0128 ruling 1).

use brokkr_core::envelope::EventEnvelope;
use serde_json::Value;

use super::{
    ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, Judge, ProjectionStore, RunMetadata,
};
use crate::{Cooldown, EntryId, NewEntry, QueueEntry, StoreError};

impl<T: EventLog + ?Sized> EventLog for &T {
    fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError> {
        (**self).create_run(run_id, manifest)
    }

    fn append_envelopes(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        (**self).append_envelopes(run_id, expected_head, envelopes)
    }

    fn import_run_stream(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        (**self).import_run_stream(run_id, manifest, envelopes)
    }

    fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        (**self).head(run_id)
    }

    fn read_stream(&self, run_id: &str, from_seq: u64) -> Result<Vec<EventEnvelope>, StoreError> {
        (**self).read_stream(run_id, from_seq)
    }

    fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
        (**self).manifest(run_id)
    }

    fn run_metadata(&self, run_id: &str) -> Result<Option<RunMetadata>, StoreError> {
        (**self).run_metadata(run_id)
    }

    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        (**self).list_run_ids()
    }
}

impl<T: ProjectionStore + ?Sized> ProjectionStore for &T {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        (**self).apply_envelopes(run_id, manifest, envelopes)
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        (**self).list_runs()
    }

    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        (**self).rebuild_from(log)
    }
}

impl<T: CoordinationStore + ?Sized> CoordinationStore for &T {
    fn enqueue(&self, entry: &NewEntry<'_>, now: &str) -> Result<EntryId, StoreError> {
        (**self).enqueue(entry, now)
    }

    fn list_queue(&self) -> Result<Vec<QueueEntry>, StoreError> {
        (**self).list_queue()
    }

    fn active_cooldowns(&self, now: &str) -> Result<Vec<Cooldown>, StoreError> {
        (**self).active_cooldowns(now)
    }

    fn claim_next(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        (**self).claim_next(ask, judge)
    }
}
