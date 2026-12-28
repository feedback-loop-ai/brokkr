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

fn view_of(record: CrewManifestRecord) -> CrewView {
    let label = record.label();
    CrewView { label, record }
}

/// Derive [`CrewView`] from a run's journal events; `None` for unbound runs.
pub(crate) fn of_events(events: &[EventEnvelope]) -> Option<CrewView> {
    CrewManifestRecord::of_events(events).map(view_of)
}

/// Derive [`CrewView`] from a compiled or stored run manifest; `None` for
/// unbound runs (decision 0181).
pub fn crew_of_manifest(manifest: &serde_json::Value) -> Option<CrewView> {
    CrewManifestRecord::of_manifest(manifest)
        .ok()
        .flatten()
        .map(view_of)
}
