//! Dispatch reads for backends without indexes and clients talking to older
//! servers. Each scan uses the original port operations (decision 0071 R5).

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventEnvelope;
use brokkr_core::fold::terminal_event;

use super::{verify_chain_checked, CoordinationStore, EventLog};
use crate::{EntryState, Generation, ImportError, QueueEntry, StoreError, VerifyError};

/// Canonical claim lease text `<generation>:<worker>` shared across SQLite and
/// PostgreSQL coordination stores (decision 0071 ruling 5; `#1455` Slice 2B).
pub fn lease_text(worker: &str, generation: Generation) -> String {
    format!("{}:{worker}", generation.0)
}

/// Apply the fold's opening rule to a verified first event before filtering.
#[doc(hidden)]
pub fn verify_active_start(first: &EventEnvelope) -> Result<(), StoreError> {
    brokkr_core::fold::require_run_started(first)
        .map_err(|err| StoreError::Import(Box::new(ImportError::Verify(VerifyError::Fold(err)))))
}

/// Filter the run list by the events that open and conclude a run.
pub fn scan_active_runs(log: &(impl EventLog + ?Sized)) -> Result<Vec<String>, StoreError> {
    let mut ids = Vec::new();
    for run in log.list_run_ids()? {
        let events = log.read_stream(&run, 1)?;
        verify_chain_checked(&run, (0, ZERO_HASH), &events)?;
        let Some(first) = events.first() else {
            continue;
        };
        verify_active_start(first)?;
        if !events
            .iter()
            .any(|e| terminal_event(e.event_type).is_some())
        {
            ids.push(run);
        }
    }
    Ok(ids)
}

/// Match local provenance, including every entry claimed under one lease.
pub fn scan_claim_lease(
    log: &(impl EventLog + ?Sized),
    lease: &str,
) -> Result<Vec<String>, StoreError> {
    let mut ids = Vec::new();
    for run in log.list_run_ids()? {
        if log.run_claim_lease(&run)?.as_deref() == Some(lease) {
            ids.push(run);
        }
    }
    Ok(ids)
}

/// Retain the queue's order and the waits of each surviving entry.
pub fn scan_active_queue(
    coord: &(impl CoordinationStore + ?Sized),
) -> Result<Vec<QueueEntry>, StoreError> {
    let mut active = Vec::new();
    for entry in coord.list_queue()? {
        match entry.state {
            EntryState::Queued | EntryState::Held | EntryState::Launching => active.push(entry),
            EntryState::Claimed { .. } if !coord.queue_entry_spawned(entry.id)? => {
                active.push(entry)
            }
            EntryState::Claimed { .. } | EntryState::Dropped => {}
        }
    }
    Ok(active)
}
