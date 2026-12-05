//! Pure crew manifest data and one-derivation display summary (decision 0136,
//! Slice 1).
//!
//! No I/O, no clock, no randomness (decision 0071 ruling 1). Every surface
//! derives the human-facing crew label through [`CrewManifestRecord::label`]
//! so `brokkr runs`, `brokkr runs inspect`, the TUI and JSON readouts stay in
//! lockstep (decision 0071 rulings 5 and 7).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::envelope::{EventEnvelope, EventType};
use crate::summary::cut;

/// The byte bound for a run summary row's cut crew label.
pub const CREW_BYTES: usize = 128;

/// The bounded, human-readable crew summary label carried on fleet rows
/// (`page::Row::crew`, `brokkr_view::RunRow::crew`). Held behind
/// `Option<Box<CrewLabel>>` so an unbound row pays one pointer instead of a
/// 24-byte `Option<String>`, keeping fleet pages within their heap budget
/// (decision 0089 ruling 9; decision 0136).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct CrewLabel(String);

impl CrewLabel {
    /// Boxes a formatted crew label for a fleet row, cut to [`CREW_BYTES`] at
    /// a UTF-8 character boundary so stored summary rows and whole reads agree
    /// on one bounded label (decision 0071 ruling 7).
    pub fn boxed(label: String) -> Box<Self> {
        let held = cut(&label, CREW_BYTES);
        let bounded = if held.len() == label.len() {
            label
        } else {
            held.to_string()
        };
        Box::new(Self(bounded))
    }

    /// Derives the bounded crew summary label from a run's journal events;
    /// `None` for unbound runs.
    pub fn of_events(events: &[EventEnvelope]) -> Option<Box<Self>> {
        CrewManifestRecord::of_events(events).map(|record| Self::boxed(record.label()))
    }

    /// Borrows the label text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How a crew file was named at launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrewFileKind {
    /// Named crew resolved from `<library>/crews/<name>.json`.
    Library,
    /// Explicit filesystem path given to `--crew`.
    Path,
}

/// The crew file pinned into a run manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrewFileOrigin {
    pub kind: CrewFileKind,
    pub reference: String,
    pub sha256: String,
}

/// Where a resolved seat binding came from (decision 0136 ruling 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrewBindingOrigin {
    /// Supplied by a `--crew` file.
    #[serde(rename = "crew")]
    CrewFile,
    /// Supplied by a `--seat` CLI flag (replaces any `--crew` binding for the same site).
    #[serde(rename = "cli")]
    CliFlag,
}

/// Execution limits bound by a crew entry (mirrors `brokkr_runtime::bundle::Limits`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrewLimits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
}

/// One resolved seat or site binding pinned into the run manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrewBindingRecord {
    pub origin: CrewBindingOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efforts: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<CrewLimits>,
}

impl CrewBindingRecord {
    /// Compact one-binding description used when no named crew file was supplied.
    pub fn short_spec(&self) -> String {
        match (&self.agent, &self.models) {
            (Some(agent), Some(models)) => format!("{agent}({})", models.join("+")),
            (Some(agent), None) => agent.clone(),
            (None, Some(models)) => models.join("+"),
            (None, None) => match &self.efforts {
                Some(efforts) if !efforts.is_empty() => efforts
                    .iter()
                    .map(|(m, e)| format!("{m}:{e}"))
                    .collect::<Vec<_>>()
                    .join("+"),
                _ => "limits".to_string(),
            },
        }
    }
}

/// The crew section pinned into a crew-bound bundle's `manifest["crew"]`
/// (decision 0136 ruling 7). Absent from unbound bundles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrewManifestRecord {
    pub base_recipe_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<CrewFileOrigin>,
    pub bindings: BTreeMap<String, CrewBindingRecord>,
}

#[derive(Deserialize)]
struct StartedCrew {
    manifest: StartedManifest,
}

#[derive(Deserialize)]
struct StartedManifest {
    #[serde(default)]
    crew: Option<CrewManifestRecord>,
}

impl CrewManifestRecord {
    /// Reads `manifest.crew` from a `run/started` event payload.
    pub(crate) fn of_started(payload: &serde_json::Value) -> Option<Self> {
        StartedCrew::deserialize(payload).ok()?.manifest.crew
    }

    /// Reads `manifest.crew` from a run's journal events; `None` for unbound
    /// runs or journals that do not start with `run/started`.
    pub fn of_events(events: &[EventEnvelope]) -> Option<Self> {
        let started = events
            .first()
            .filter(|event| event.event_type == EventType::RunStarted)?;
        Self::of_started(&started.payload)
    }

    /// The one derivation of a run's human-readable crew summary label
    /// shown in `brokkr runs`, `RunRow`, `Summary`, and `RunView`.
    pub fn label(&self) -> String {
        if let Some(name) = &self.name {
            let cli_seats: Vec<&str> = self
                .bindings
                .iter()
                .filter(|(_, b)| b.origin == CrewBindingOrigin::CliFlag)
                .map(|(seat, _)| seat.as_str())
                .collect();
            return match cli_seats.as_slice() {
                [] => name.clone(),
                [only] => format!("{name} (+{only})"),
                many => format!("{name} (+{} seats)", many.len()),
            };
        }
        self.bindings
            .iter()
            .map(|(seat, binding)| format!("{seat}={}", binding.short_spec()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests;
