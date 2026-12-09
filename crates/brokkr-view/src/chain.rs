//! Chain composition view model derived once from `run/started`
//! (decision 0136 ruling 10; decision 0071 ruling 7).

use brokkr_core::chain::{taken_junctions, ChainManifestRecord, TakenJunction};
use brokkr_core::EventEnvelope;
use serde::Serialize;

/// The chain composition a run started with (and any junction branches taken),
/// derived once for `brokkr runs inspect`, the TUI, and JSON readouts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChainView {
    /// Human-readable chain summary (for example `plan -> build` or
    /// `triage[chore->fast, feature->deep] | fast[done->end:done] | deep`).
    pub label: String,
    /// Junction arms taken so far in journal order; omitted when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken_junctions: Vec<TakenJunction>,
    #[serde(flatten)]
    pub record: ChainManifestRecord,
}

/// Derive [`ChainView`] from a run's journal events; `None` for non-chain runs.
pub(crate) fn of_events(events: &[EventEnvelope]) -> Option<ChainView> {
    let record = ChainManifestRecord::of_events(events)?;
    let label = record.label();
    let taken_junctions = taken_junctions(events);
    Some(ChainView {
        label,
        taken_junctions,
        record,
    })
}

#[cfg(test)]
mod tests;
