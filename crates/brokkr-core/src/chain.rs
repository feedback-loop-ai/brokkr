//! Pure recipe outline, ordered chain, and junction manifest types (decision
//! 0136, Slices 2 and 3).
//!
//! No I/O, no clock, no randomness (decision 0071 ruling 1). Both standalone
//! recipes and composed chains present the same [`RecipeOutline`] interface so
//! chains can compose hierarchically, and [`ChainManifestRecord`] /
//! [`taken_junctions`] provide one pure derivation of chain and junction
//! metadata for `brokkr-view` and `brokkr-cli` (decision 0071 rulings 5 and 7).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::envelope::{EventEnvelope, EventType};
use crate::payload;
use crate::policy::{stage_prefixed, JUNCTION_SELECTION, STAGE_SEPARATOR};

/// Maximum length in bytes of a typed outline requirement or output item name.
pub const OUTLINE_ITEM_MAX_BYTES: usize = 64;

/// Grammar summary for typed outline items (`needs` and `endings[*].outputs`).
pub const OUTLINE_ITEM_GRAMMAR: &str = "^[a-z][a-z0-9._-]*$";

/// Grammar summary for chain-level junction terminal ending names.
pub const JUNCTION_TERMINAL_GRAMMAR: &str = "^[a-z][a-z0-9_-]*$";

/// Returns `true` when `name` is a valid typed outline requirement/output name.
pub fn valid_outline_item(name: &str) -> bool {
    valid_item_name(name, "._-")
}

/// Returns `true` when `name` is a valid non-`stop` chain terminal name for a
/// junction `end` arm (never empty, at most 64 bytes, no `__` separator, never
/// `"stop"`).
pub fn valid_junction_terminal(name: &str) -> bool {
    name != "stop" && !name.contains(STAGE_SEPARATOR) && valid_item_name(name, "_-")
}

fn valid_item_name(name: &str, punctuation: &str) -> bool {
    if name.len() > OUTLINE_ITEM_MAX_BYTES {
        return false;
    }
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || punctuation.contains(c))
}

/// Closed destination of one junction arm (decision 0136, Slice 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum JunctionTarget {
    /// Route to another declared stage in this chain (optionally overriding
    /// that stage's crew for this arm).
    Stage {
        stage: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        instance: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        crew_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        crew_digest: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stage_digest: Option<String>,
    },
    /// Conclude the chain on the named non-`stop` terminal ending.
    End { terminal: String },
}

impl JunctionTarget {
    /// Human-readable one-token label for this junction target.
    pub fn label(&self) -> String {
        match self {
            JunctionTarget::Stage {
                stage,
                crew_name: Some(crew),
                ..
            } => format!("{stage}({crew})"),
            JunctionTarget::Stage {
                stage,
                crew_name: None,
                ..
            } => stage.clone(),
            JunctionTarget::End { terminal } => format!("end:{terminal}"),
        }
    }
}

/// Closed routing table pinned on a stage in `manifest["chain"]["stages"]`
/// (decision 0136, Slice 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageJunctionRecord {
    pub on_ending: BTreeMap<String, JunctionTarget>,
}

/// One crew-specialized compiled instance of a target stage when multiple
/// junction arms route to the same stage with distinct crews (decision 0136,
/// Slice 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainStageInstanceRecord {
    pub instance: String,
    pub stage_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crew_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crew_digest: Option<String>,
    pub phases: Vec<String>,
    pub protected_phases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<ChainStageRecord>,
}

/// Engine-recorded junction branch selected on a `transition/decided` event
/// under `inputs["junction"]` (decision 0136, Slice 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JunctionSelection {
    pub from_stage: String,
    pub ending: String,
    pub target: JunctionTarget,
}

/// One taken junction transition derived from a run's journal events
/// (decision 0136, Slice 3; decision 0071 ruling 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TakenJunction {
    pub seq: u64,
    pub from_phase: String,
    pub to_phase: String,
    pub rule_id: String,
    #[serde(flatten)]
    pub selection: JunctionSelection,
}

impl TakenJunction {
    /// One-derivation human summary of this taken branch for `brokkr runs inspect`.
    pub fn label(&self) -> String {
        format!(
            "{}.{} -> {}",
            self.selection.from_stage,
            self.selection.ending,
            self.selection.target.label()
        )
    }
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
    /// Ending that advances to the successor stage; absent on the final stage
    /// or when `junction` is declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continue_on: Option<String>,
    /// Closed junction routing table when this stage routes via `junction`;
    /// omitted for linear `continue_on` / terminal stages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub junction: Option<StageJunctionRecord>,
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
    /// Crew-specialized compiled instances when multiple junction arms route
    /// to this stage with distinct crews; omitted otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instances: Vec<ChainStageInstanceRecord>,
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

fn index_leaf_phases(
    parent_prefix: Option<&str>,
    own_id: &str,
    phases: &[String],
    protected: &[String],
    out: &mut BTreeMap<String, StagePhase>,
) {
    let full_prefix = qualify(parent_prefix, own_id);
    let own_prefix = format!("{own_id}{STAGE_SEPARATOR}");
    let protected_phases: Vec<String> = protected
        .iter()
        .map(|p| qualify(parent_prefix, p))
        .collect();
    for phase in phases {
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

fn collect_stage_phases(
    parent_prefix: Option<&str>,
    stages: &[ChainStageRecord],
    out: &mut BTreeMap<String, StagePhase>,
) {
    for stage in stages {
        if !stage.instances.is_empty() {
            for inst in &stage.instances {
                let full_prefix = qualify(parent_prefix, &inst.instance);
                if !inst.stages.is_empty() {
                    collect_stage_phases(Some(&full_prefix), &inst.stages, out);
                } else {
                    index_leaf_phases(
                        parent_prefix,
                        &inst.instance,
                        &inst.phases,
                        &inst.protected_phases,
                        out,
                    );
                }
            }
            continue;
        }
        let full_prefix = qualify(parent_prefix, &stage.id);
        if !stage.stages.is_empty() {
            collect_stage_phases(Some(&full_prefix), &stage.stages, out);
            continue;
        }
        index_leaf_phases(
            parent_prefix,
            &stage.id,
            &stage.phases,
            &stage.protected_phases,
            out,
        );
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
    /// Reads `chain` from a compiled run manifest; `Ok(None)` when absent, or
    /// `Err` when the manifest is not a JSON object or `chain` is present but
    /// fails schema deserialization (fail-closed, decision 0181).
    pub(crate) fn of_manifest(
        manifest: &serde_json::Value,
    ) -> Result<Option<Self>, serde_json::Error> {
        crate::crew::manifest_object(manifest)?
            .get("chain")
            .map(Self::deserialize)
            .transpose()
    }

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

    /// Returns `true` when any stage (including nested sub-stages) declares a
    /// closed junction routing table.
    fn has_junctions(&self) -> bool {
        stages_have_junctions(&self.stages)
    }

    /// One-derivation human summary of the chain's stages (and junction arms
    /// when declared), for `RunView` and `brokkr runs inspect` (decision 0071
    /// ruling 7). Linear chains without junctions keep their exact Slice 2 form.
    pub fn label(&self) -> String {
        if !self.has_junctions() {
            return self
                .stages
                .iter()
                .map(stage_name_label)
                .collect::<Vec<_>>()
                .join(" -> ");
        }
        format_stages_label(&self.stages)
    }
}

fn format_stages_label(stages: &[ChainStageRecord]) -> String {
    if stages.iter().any(|stage| stage.junction.is_some()) {
        return stages
            .iter()
            .map(junction_stage_label)
            .collect::<Vec<_>>()
            .join(" | ");
    }
    stages
        .iter()
        .map(stage_name_with_nested_junctions)
        .collect::<Vec<_>>()
        .join(" -> ")
}

fn stages_have_junctions(stages: &[ChainStageRecord]) -> bool {
    stages.iter().any(|stage| {
        stage.junction.is_some()
            || stages_have_junctions(&stage.stages)
            || stage
                .instances
                .iter()
                .any(|inst| stages_have_junctions(&inst.stages))
    })
}

fn nested_junction_stages(stage: &ChainStageRecord) -> Option<&[ChainStageRecord]> {
    if stages_have_junctions(&stage.stages) {
        return Some(&stage.stages);
    }
    stage
        .instances
        .iter()
        .find(|inst| stages_have_junctions(&inst.stages))
        .map(|inst| inst.stages.as_slice())
}

fn stage_name_label(stage: &ChainStageRecord) -> String {
    match &stage.crew_name {
        Some(crew) => format!("{}({crew})", stage.id),
        None => stage.id.clone(),
    }
}

fn stage_name_with_nested_junctions(stage: &ChainStageRecord) -> String {
    let name = stage_name_label(stage);
    match nested_junction_stages(stage) {
        Some(sub) => format!("{name}{{{}}}", format_stages_label(sub)),
        None => name,
    }
}

fn junction_stage_label(stage: &ChainStageRecord) -> String {
    let name = stage_name_with_nested_junctions(stage);
    if let Some(junction) = &stage.junction {
        let arms = junction
            .on_ending
            .iter()
            .map(|(ending, target)| format!("{ending}->{}", target.label()))
            .collect::<Vec<_>>()
            .join(", ");
        return format!("{name}[{arms}]");
    }
    if let Some(cont) = &stage.continue_on {
        return format!("{name}[{cont}]");
    }
    name
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RecordedJunctions {
    One(JunctionSelection),
    Many(Vec<JunctionSelection>),
}

/// Derive all taken junction selections in journal order from a run's events
/// (decision 0136, Slice 3; decision 0071 ruling 7).
pub fn taken_junctions(events: &[EventEnvelope]) -> Vec<TakenJunction> {
    let mut out = Vec::new();
    for event in events {
        if event.event_type != EventType::TransitionDecided {
            continue;
        }
        let Ok(decision) = payload::decided(event) else {
            continue;
        };
        let (Some(to_phase), Some(rule_id)) = (decision.next.present(), decision.rule_id.present())
        else {
            continue;
        };
        let Some(raw) = decision.input(JUNCTION_SELECTION) else {
            continue;
        };
        let selections = match serde_json::from_value::<RecordedJunctions>(raw.clone()) {
            Ok(RecordedJunctions::One(selection)) => vec![selection],
            Ok(RecordedJunctions::Many(selections)) => selections,
            Err(_) => continue,
        };
        for selection in selections {
            out.push(TakenJunction {
                seq: event.seq,
                from_phase: decision.from.clone(),
                to_phase: to_phase.clone(),
                rule_id: rule_id.clone(),
                selection,
            });
        }
    }
    out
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
