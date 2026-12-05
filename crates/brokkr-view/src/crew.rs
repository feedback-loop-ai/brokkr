//! Crew view model derived once from `run/started` (decision 0136 ruling 7,
//! decision 0071 ruling 7).

use brokkr_core::crew::CrewManifestRecord;
use brokkr_core::EventEnvelope;
use serde::Serialize;

/// The crew provenance and bindings a run started with, derived once for
/// `brokkr runs inspect`, the TUI, and JSON readouts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CrewView {
    /// Human-readable crew summary label (same derivation as `brokkr runs`).
    pub label: String,
    #[serde(flatten)]
    pub record: CrewManifestRecord,
}

/// Derive [`CrewView`] from a run's journal events; `None` for unbound runs.
pub(crate) fn of_events(events: &[EventEnvelope]) -> Option<CrewView> {
    let record = CrewManifestRecord::of_events(events)?;
    let label = record.label();
    Some(CrewView { label, record })
}
