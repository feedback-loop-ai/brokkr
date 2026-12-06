//! Chain composition view model derived once from `run/started`
//! (decision 0136 ruling 10; decision 0071 ruling 7).

use brokkr_core::chain::ChainManifestRecord;
use brokkr_core::EventEnvelope;
use serde::Serialize;

/// The ordered chain composition a run started with, derived once for
/// `brokkr runs inspect`, the TUI, and JSON readouts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChainView {
    /// Human-readable ordered stage summary (for example `plan -> build`).
    pub label: String,
    #[serde(flatten)]
    pub record: ChainManifestRecord,
}

/// Derive [`ChainView`] from a run's journal events; `None` for non-chain runs.
pub(crate) fn of_events(events: &[EventEnvelope]) -> Option<ChainView> {
    let record = ChainManifestRecord::of_events(events)?;
    let label = record.label();
    Some(ChainView { label, record })
}

#[cfg(test)]
mod tests;
