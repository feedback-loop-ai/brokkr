//! Pure crew manifest data and one-derivation display summary (decision 0136,
//! Slice 1).
//!
//! No I/O, no clock, no randomness (decision 0071 ruling 1). Every surface
//! derives the human-facing crew label through [`CrewManifestRecord::label`]
//! so `brokkr runs`, `brokkr runs inspect`, the TUI and JSON readouts stay in
//! lockstep (decision 0071 rulings 5 and 7).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::canonical::sha256_hex;
use crate::chain::{ChainManifestRecord, JunctionTarget, StageJunctionRecord};
use crate::envelope::EventEnvelope;
use crate::summary::cut;

/// The byte bound for a run summary row's cut crew label.
pub const CREW_BYTES: usize = 128;

/// The bounded, human-readable crew summary label carried on fleet rows
/// (`page::Row::crew`, `brokkr_view::RunRow::crew`). Held behind
/// `Option<Box<CrewLabel>>` so an unbound row pays one pointer instead of a
/// 24-byte `Option<String>`, keeping fleet pages within their heap budget
/// (decision 0089 ruling 9; decision 0136).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

/// Where a resolved seat binding came from (decision 0136 ruling 5;
/// decision 0181).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrewBindingOrigin {
    /// Supplied by a `--crew` file.
    #[serde(rename = "crew")]
    CrewFile,
    /// Supplied by a `--seat` CLI flag (replaces any `--crew` binding for the same site).
    #[serde(rename = "cli")]
    CliFlag,
    /// Supplied by a `--model` CLI flag (bounded to the seat agent's declared models).
    #[serde(rename = "model")]
    ModelFlag,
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

pub(crate) fn manifest_object(
    manifest: &serde_json::Value,
) -> Result<&serde_json::Map<String, serde_json::Value>, serde_json::Error> {
    manifest
        .as_object()
        .ok_or_else(|| serde::de::Error::custom("manifest must be a JSON object"))
}

impl CrewManifestRecord {
    /// Reads `crew` from a compiled run manifest; `Ok(None)` for unbound runs,
    /// or `Err` when the manifest is not a JSON object or `crew` is present
    /// but fails schema deserialization (fail-closed, decision 0181).
    pub fn of_manifest(manifest: &serde_json::Value) -> Result<Option<Self>, serde_json::Error> {
        manifest_object(manifest)?
            .get("crew")
            .map(Self::deserialize)
            .transpose()
    }

    /// Reads `manifest.crew` from a `run/started` event payload.
    pub(crate) fn of_started(payload: &serde_json::Value) -> Option<Self> {
        StartedCrew::deserialize(payload).ok()?.manifest.crew
    }

    /// Reads `manifest.crew` from a run's journal events; `None` for unbound
    /// runs or journals that do not start with `run/started`.
    pub fn of_events(events: &[EventEnvelope]) -> Option<Self> {
        crate::chain::started_payload(events).and_then(Self::of_started)
    }

    /// The one derivation of a run's human-readable crew summary label
    /// shown in `brokkr runs`, `RunRow`, `Summary`, and `RunView`.
    pub fn label(&self) -> String {
        if let Some(name) = &self.name {
            let cli_seats: Vec<&str> = self
                .bindings
                .iter()
                .filter(|(_, b)| b.origin != CrewBindingOrigin::CrewFile)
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

/// Compute the structural base recipe digest from an assembled manifest
/// (independent of launch-time crew or model overrides; decision 0136 ruling 7,
/// decision 0181). For chain manifests, includes each stage's base identity so
/// nested base edits move the digest.
pub fn base_recipe_digest(
    manifest: &serde_json::Value,
    chain: Option<&ChainManifestRecord>,
) -> String {
    let mut base = serde_json::json!({
        "engine": manifest["engine"],
        "event_schema": manifest["event_schema"],
        "database_schema": manifest["database_schema"],
        "driver_protocol": manifest["driver_protocol"],
        "bundle_name": manifest["bundle_name"],
        "files": manifest["files"],
    });
    // Virtual site pins describe the selected agent. Real recipe files
    // (including a literal @egress directory) stay in the base identity.
    if let Some(files) = base["files"].as_object_mut() {
        files.retain(|key, _| !key.starts_with(crate::egress::MANIFEST_PREFIX));
    }
    if let Some(chain) = chain {
        let stages: Vec<serde_json::Value> = chain
            .stages
            .iter()
            .map(|stage| {
                let mut entry = serde_json::json!({
                    "id": stage.id,
                    "recipe": stage.recipe,
                    "base_recipe_digest": stage.base_recipe_digest,
                    "continue_on": stage.continue_on,
                });
                if let Some(junction) = &stage.junction {
                    entry["junction"] = junction_base_structure(junction);
                }
                entry
            })
            .collect();
        base["chain_base"] = serde_json::json!({
            "stages": stages,
            "outline": chain.outline,
        });
    }
    sha256_hex(&base)
}

fn junction_base_structure(junction: &StageJunctionRecord) -> serde_json::Value {
    let arms: BTreeMap<&str, serde_json::Value> = junction
        .on_ending
        .iter()
        .map(|(ending, target)| (ending.as_str(), junction_target_base(target)))
        .collect();
    serde_json::json!({ "on_ending": arms })
}

fn junction_target_base(target: &JunctionTarget) -> serde_json::Value {
    match target {
        JunctionTarget::Stage { stage, .. } => {
            serde_json::json!({"kind": "stage", "stage": stage})
        }
        JunctionTarget::End { terminal } => {
            serde_json::json!({"kind": "end", "terminal": terminal})
        }
    }
}

/// The closed recipe identity parsed once from a stored run manifest at the
/// read edge (decision 0071 ruling 3; decision 0181).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeIdentity(RecipeIdentityKind);

#[derive(Debug, Clone, PartialEq, Eq)]
enum RecipeIdentityKind {
    Unbound {
        manifest_sha256: String,
        base_recipe_digest: Option<String>,
    },
    Bound {
        base_recipe_digest: String,
    },
    Invalid,
}

fn computed_base_recipe_digest(
    manifest: &serde_json::Value,
    chain: Option<&ChainManifestRecord>,
) -> Option<String> {
    manifest
        .get("files")
        .is_some_and(serde_json::Value::is_object)
        .then(|| base_recipe_digest(manifest, chain))
}

impl RecipeIdentity {
    /// Parse a stored run manifest once into its closed recipe identity
    /// (decision 0071 ruling 3; decision 0181). Fails closed to an invalid
    /// identity (never matching in [`Self::same_recipe`]) when the manifest is
    /// not a JSON object, carries an unparseable `crew` or `chain` section,
    /// lacks a `files` object on a bound manifest, or carries a
    /// `crew.base_recipe_digest` that does not match the manifest's computed
    /// structural digest.
    pub fn of_manifest(manifest: &serde_json::Value) -> Self {
        let Ok(crew) = CrewManifestRecord::of_manifest(manifest) else {
            return Self(RecipeIdentityKind::Invalid);
        };
        let Ok(chain) = ChainManifestRecord::of_manifest(manifest) else {
            return Self(RecipeIdentityKind::Invalid);
        };
        let computed = computed_base_recipe_digest(manifest, chain.as_ref());
        let kind = match crew {
            Some(crew) => match computed {
                Some(digest) if crew.base_recipe_digest == digest => RecipeIdentityKind::Bound {
                    base_recipe_digest: digest,
                },
                Some(_) | None => RecipeIdentityKind::Invalid,
            },
            None => RecipeIdentityKind::Unbound {
                manifest_sha256: sha256_hex(manifest),
                base_recipe_digest: computed,
            },
        };
        Self(kind)
    }

    /// Whether two parsed run identities belong to the same base recipe
    /// (decision 0181). Unbound runs compare full manifest digests (preserving
    /// exact prior semantics); when either run carries a verified `crew` or
    /// `--model` override, both compare by their shared structural base recipe
    /// digest. Any invalid identity fails closed (`false`).
    pub fn same_recipe(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (
                RecipeIdentityKind::Unbound {
                    manifest_sha256: a, ..
                },
                RecipeIdentityKind::Unbound {
                    manifest_sha256: b, ..
                },
            ) => a == b,
            (
                RecipeIdentityKind::Bound {
                    base_recipe_digest: a,
                },
                RecipeIdentityKind::Bound {
                    base_recipe_digest: b,
                },
            ) => a == b,
            (
                RecipeIdentityKind::Bound {
                    base_recipe_digest: a,
                },
                RecipeIdentityKind::Unbound {
                    base_recipe_digest: b,
                    ..
                },
            )
            | (
                RecipeIdentityKind::Unbound {
                    base_recipe_digest: b,
                    ..
                },
                RecipeIdentityKind::Bound {
                    base_recipe_digest: a,
                },
            ) => b.as_deref() == Some(a.as_str()),
            (
                RecipeIdentityKind::Invalid,
                RecipeIdentityKind::Invalid
                | RecipeIdentityKind::Unbound { .. }
                | RecipeIdentityKind::Bound { .. },
            )
            | (
                RecipeIdentityKind::Unbound { .. } | RecipeIdentityKind::Bound { .. },
                RecipeIdentityKind::Invalid,
            ) => false,
        }
    }
}

#[cfg(test)]
mod tests;
