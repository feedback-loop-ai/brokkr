//! Pure recipe outline and ordered chain manifest types (decision 0136,
//! Slice 2).
//!
//! No I/O, no clock, no randomness (decision 0071 ruling 1). Both standalone
//! recipes and composed chains present the same [`RecipeOutline`] interface so
//! chains can compose hierarchically, and [`ChainManifestRecord`] provides one
//! pure derivation of chain metadata for `brokkr-view` and `brokkr-cli`
//! (decision 0071 rulings 5 and 7).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::envelope::{EventEnvelope, EventType};
use crate::policy::{stage_prefixed, STAGE_SEPARATOR};

/// Maximum length in bytes of a typed outline requirement or output item name.
pub const OUTLINE_ITEM_MAX_BYTES: usize = 64;

/// Grammar summary for typed outline items (`needs` and `endings[*].outputs`).
pub const OUTLINE_ITEM_GRAMMAR: &str = "^[a-z][a-z0-9._-]*$";

/// Returns `true` when `name` is a valid typed outline requirement/output name.
pub fn valid_outline_item(name: &str) -> bool {
    if name.is_empty() || name.len() > OUTLINE_ITEM_MAX_BYTES {
        return false;
    }
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
}

/// One named terminal outcome in a [`RecipeOutline`] (decision 0136 ruling 8).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndingSpec {
    /// Typed outputs/artifacts produced when the recipe finishes on this ending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
}

/// A recipe's typed input/output boundary (decision 0136 ruling 8).
///
/// Standalone recipes and composed chains expose the same outline interface so
/// chains can be composed inside outer chains.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeOutline {
    /// Typed inputs/artifacts required before this recipe starts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// Closed named exit outcomes and the outputs each ending produces.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub endings: BTreeMap<String, EndingSpec>,
}

impl RecipeOutline {
    /// Returns `true` when neither `needs` nor `endings` was declared.
    pub fn is_empty(&self) -> bool {
        self.needs.is_empty() && self.endings.is_empty()
    }

    /// Derives the implicit outline for a standalone recipe that did not write
    /// an explicit `outline` block: empty `needs`, and each declared terminal
    /// phase with empty `outputs`.
    pub fn implicit_for(terminals: &[String]) -> Self {
        let endings = terminals
            .iter()
            .map(|terminal| (terminal.clone(), EndingSpec::default()))
            .collect();
        Self {
            needs: Vec::new(),
            endings,
        }
    }
}

/// One compiled stage pinned inside `manifest["chain"]["stages"]`
/// (decision 0136 ruling 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainStageRecord {
    /// Unique stage identifier within this chain.
    pub id: String,
    /// Library recipe name resolved for this stage.
    pub recipe: String,
    /// Structural digest of the stage's base recipe independent of bound crews.
    pub base_recipe_digest: String,
    /// Full manifest digest of the compiled stage.
    pub stage_digest: String,
    /// Ending that advances to the successor stage; absent on the final stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continue_on: Option<String>,
    /// Optional crew summary label bound to this stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crew_name: Option<String>,
    /// Optional SHA-256 digest of the stage's resolved crew binding record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crew_digest: Option<String>,
    /// Namespaced working phase names belonging to this stage, in stage order.
    pub phases: Vec<String>,
    /// Namespaced protected review phase(s) enforced for this stage.
    pub protected_phases: Vec<String>,
    /// Sub-stages when this stage is itself a nested chain; omitted for leaf stages.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<ChainStageRecord>,
}

/// Typed leaf-stage membership of one working phase inside a flattened chain
/// (decision 0136, Slice 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagePhase {
    /// Leaf stage prefix in the flattened bundle (for example `"plan"` or `"outer__inner"`).
    pub stage_id: String,
    /// Stage-local bare phase name (for example `"review"`, `"triage"`, `"qa__check"`).
    pub local_phase: String,
    /// Namespaced protected review phase(s) enforced for this leaf stage.
    pub protected_phases: Vec<String>,
}

/// Typed lookup mapping flattened chain phase names to their leaf-stage
/// [`StagePhase`] metadata. Empty for standalone recipes, so standalone phases
/// containing `__` always resolve as their own bare names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StageIndex {
    phases: BTreeMap<String, StagePhase>,
}

impl StageIndex {
    /// Build a typed stage index from a compiled chain manifest record.
    pub fn from_chain(record: &ChainManifestRecord) -> Self {
        let mut phases = BTreeMap::new();
        collect_stage_phases(None, &record.stages, &mut phases);
        Self { phases }
    }

    /// Look up the leaf-stage membership of `phase`; `None` for standalone
    /// recipes or phases outside the chain's stage table.
    pub fn get(&self, phase: &str) -> Option<&StagePhase> {
        self.phases.get(phase)
    }

    /// Resolve `phase` to its stage-local bare name (`phase` unchanged for
    /// standalone recipes, even when `phase` contains `__`).
    pub fn local_phase<'a>(&'a self, phase: &'a str) -> &'a str {
        self.phases
            .get(phase)
            .map_or(phase, |entry| entry.local_phase.as_str())
    }

    /// Derive a [`StageIndex`] from a `run/started` event payload; empty for
    /// non-chain runs.
    pub(crate) fn of_started(payload: &serde_json::Value) -> Self {
        match ChainManifestRecord::of_started(payload) {
            Some(chain) => chain.stage_index(),
            None => Self::default(),
        }
    }

    /// Derive a [`StageIndex`] from a run's journal events; empty for non-chain
    /// runs or journals that do not start with `run/started`.
    pub fn of_events(events: &[EventEnvelope]) -> Self {
        match ChainManifestRecord::of_events(events) {
            Some(chain) => chain.stage_index(),
            None => Self::default(),
        }
    }

    /// Resolve bare `office` within `phase`'s own leaf stage (for example
    /// `"a__specify"` for `phase = "a__design"`, `office = "specify"`), or
    /// return `office` unchanged when `phase` is not part of a chain stage
    /// (standalone recipes, even when `phase` contains `__`).
    pub fn sibling_phase(&self, phase: &str, office: &str) -> String {
        match self.phases.get(phase) {
            Some(entry) => stage_prefixed(&entry.stage_id, office),
            None => office.to_string(),
        }
    }

    /// Returns `true` when `phase` resolves to the stage-local office `office`.
    pub fn is_office(&self, phase: &str, office: &str) -> bool {
        self.local_phase(phase) == office
    }

    /// Returns `true` when this index has no chain stage entries (standalone recipe).
    pub fn is_empty(&self) -> bool {
        self.phases.is_empty()
    }

    /// Every flattened phase in this index whose stage-local name matches `office`.
    pub fn phases_for_office(&self, office: &str) -> Vec<&str> {
        self.phases
            .iter()
            .filter(|(_, entry)| entry.local_phase == office)
            .map(|(phase, _)| phase.as_str())
            .collect()
    }
}

fn qualify(parent_prefix: Option<&str>, name: &str) -> String {
    match parent_prefix {
        Some(parent) => stage_prefixed(parent, name),
        None => name.to_string(),
    }
}

fn collect_stage_phases(
    parent_prefix: Option<&str>,
    stages: &[ChainStageRecord],
    out: &mut BTreeMap<String, StagePhase>,
) {
    for stage in stages {
        let full_prefix = qualify(parent_prefix, &stage.id);
        if !stage.stages.is_empty() {
            collect_stage_phases(Some(&full_prefix), &stage.stages, out);
            continue;
        }
        let own_prefix = format!("{}{STAGE_SEPARATOR}", stage.id);
        let protected_phases: Vec<String> = stage
            .protected_phases
            .iter()
            .map(|p| qualify(parent_prefix, p))
            .collect();
        for phase in &stage.phases {
            let local_phase = phase
                .strip_prefix(&own_prefix)
                .unwrap_or(phase.as_str())
                .to_string();
            let full_phase = qualify(parent_prefix, phase);
            out.insert(
                full_phase,
                StagePhase {
                    stage_id: full_prefix.clone(),
                    local_phase,
                    protected_phases: protected_phases.clone(),
                },
            );
        }
    }
}

/// The chain composition pinned in `manifest["chain"]` (decision 0136 ruling 10).
/// Absent from non-chain bundles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainManifestRecord {
    /// Ordered stage list in execution order.
    pub stages: Vec<ChainStageRecord>,
    /// The chain's resolved typed outline.
    pub outline: RecipeOutline,
}

#[derive(Deserialize)]
struct StartedChain {
    manifest: StartedManifest,
}

#[derive(Deserialize)]
struct StartedManifest {
    #[serde(default)]
    chain: Option<ChainManifestRecord>,
}

impl ChainManifestRecord {
    /// Reads `manifest.chain` from a `run/started` event payload.
    pub(crate) fn of_started(payload: &serde_json::Value) -> Option<Self> {
        StartedChain::deserialize(payload).ok()?.manifest.chain
    }

    /// Reads `manifest.chain` from a run's journal events; `None` for non-chain
    /// runs or journals that do not start with `run/started`.
    pub fn of_events(events: &[EventEnvelope]) -> Option<Self> {
        started_payload(events).and_then(Self::of_started)
    }

    /// Derive the typed phase-to-stage lookup table for this chain.
    pub fn stage_index(&self) -> StageIndex {
        StageIndex::from_chain(self)
    }

    /// One-derivation human summary of the chain's ordered stages, for
    /// `RunView` and `brokkr runs inspect` (decision 0071 ruling 7).
    pub fn label(&self) -> String {
        self.stages
            .iter()
            .map(|stage| match &stage.crew_name {
                Some(crew) => format!("{}({crew})", stage.id),
                None => stage.id.clone(),
            })
            .collect::<Vec<_>>()
            .join(" -> ")
    }
}

/// Return the payload of the leading `run/started` event, if present.
pub(crate) fn started_payload(events: &[EventEnvelope]) -> Option<&serde_json::Value> {
    events
        .first()
        .filter(|event| event.event_type == EventType::RunStarted)
        .map(|event| &event.payload)
}

#[cfg(test)]
mod tests;
