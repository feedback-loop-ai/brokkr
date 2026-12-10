//! Eager flattening of verified chain stages into one deterministic pinned
//! [`Bundle`] (decision 0136 rulings 1, 9, and 10).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use brokkr_core::approval::{policy_digest_from_manifest, ApprovalGateRule};
use brokkr_core::canonical::sha256_hex;
use brokkr_core::chain::{
    ChainManifestRecord, ChainStageRecord, JunctionSelection, JunctionTarget, RecipeOutline,
};
use brokkr_core::crew::{CrewBindingRecord, CrewManifestRecord};
use brokkr_core::policy::{stage_prefixed, ChainStageMachine, Machine};
use serde::Serialize;
use serde_json::{Map, Value};

use super::outline::resolve_chain_outline;
use super::{
    BoundChainDoc, ChainCompileCtx, ChainError, ChainRecipeDoc, ChainState, CompiledStage,
    LeafStageGuard,
};
use crate::agents::DeclaredKinds;
use crate::bundle::compose::Ancestor;
use crate::bundle::crew::bind::base_recipe_digest_of;
use crate::bundle::crew::ResolvedCrew;
use crate::bundle::{
    assemble, manifest_for, phases, pins, refuse_aliasing_sites, refuse_global_aliasing, Bundle,
    CharterPins, CompileError, Seat, SiteFacts, Supplied,
};
use crate::places::Origin;

pub(super) struct MergedState {
    pub(super) seats: BTreeMap<String, Seat>,
    pub(super) sites: BTreeMap<String, SiteFacts>,
    pub(super) dialect_prompts: BTreeMap<String, String>,
    pub(super) charters: CharterPins,
    pub(super) declared_kinds: DeclaredKinds,
    pub(super) roots: Vec<PathBuf>,
    pub(super) origins: Vec<Origin>,
    pub(super) stage_layers: Vec<Ancestor>,
    pub(super) protected_phases: Vec<String>,
    pub(super) stage_records: Vec<ChainStageRecord>,
    pub(super) top_crew_bindings: BTreeMap<String, CrewBindingRecord>,
    pub(super) approvals: BTreeMap<String, ApprovalGateRule>,
    pub(super) stage_policies: Vec<StagePolicyPin>,
}

#[derive(Serialize)]
pub(super) struct StagePolicyPin {
    pub(super) id: String,
    pub(super) continue_on: Option<String>,
    pub(super) policy_digest: String,
}

#[derive(Serialize)]
struct ChainPolicyTable<'a> {
    stages: &'a [StagePolicyPin],
}

impl MergedState {
    pub(super) fn new(dir: &Path, origin: Origin, stage_capacity: usize) -> Self {
        Self {
            seats: BTreeMap::new(),
            sites: BTreeMap::new(),
            dialect_prompts: BTreeMap::new(),
            charters: CharterPins::new(),
            declared_kinds: DeclaredKinds::default(),
            roots: vec![dir.to_path_buf()],
            origins: vec![origin],
            stage_layers: Vec::new(),
            protected_phases: Vec::new(),
            stage_records: Vec::with_capacity(stage_capacity),
            top_crew_bindings: BTreeMap::new(),
            approvals: BTreeMap::new(),
            stage_policies: Vec::with_capacity(stage_capacity),
        }
    }
}

pub(super) struct SealedBundleInput {
    pub(super) doc: ChainRecipeDoc,
    pub(super) bound_doc: BoundChainDoc,
    pub(super) flat_machine: Machine,
    pub(super) chain_outline: RecipeOutline,
    pub(super) flat_capabilities: Value,
    pub(super) merged: MergedState,
    pub(super) leaf_guards: Vec<LeafStageGuard>,
    pub(super) junction_rules: BTreeMap<String, Vec<JunctionSelection>>,
}

/// Flatten compiled and joint-verified stages into one flat [`Bundle`].
pub(in crate::bundle) fn flatten_chain(
    ctx: &ChainCompileCtx<'_>,
    dir: &Path,
    origin: Origin,
    mut doc: ChainRecipeDoc,
    bound_doc: BoundChainDoc,
    mut compiled: Vec<CompiledStage>,
    top_crew: Option<&ResolvedCrew>,
) -> Result<Bundle, CompileError> {
    let stage_machines: Vec<ChainStageMachine<'_>> = compiled
        .iter()
        .map(|s| ChainStageMachine {
            stage_id: &s.id,
            machine: &s.bundle.machine,
            continue_on: s.continue_on.as_deref(),
        })
        .collect();
    let flat_machine = Machine::compose_chain(&stage_machines)?;
    let leaf_guards = collect_leaf_guards(&compiled);
    enforce_stage_protected_phases(&doc.name, &leaf_guards, &flat_machine)?;
    let chain_outline =
        resolve_chain_outline(&doc.name, doc.outline.take(), &compiled, &flat_machine)?;
    let flat_capabilities = merge_capabilities(ctx, &compiled)?;
    let mut junction_rules = BTreeMap::new();
    for stage in &mut compiled {
        let inner = std::mem::take(&mut stage.bundle.chain_state.junction_rules);
        extend_prefixed_junction_rules(&stage.id, inner, &mut junction_rules);
    }
    let merged = merge_stages(&doc.name, dir, origin, compiled)?;
    seal_chain_bundle(
        ctx,
        dir,
        top_crew,
        SealedBundleInput {
            doc,
            bound_doc,
            flat_machine,
            chain_outline,
            flat_capabilities,
            merged,
            leaf_guards,
            junction_rules,
        },
    )
}

/// Prefix and append nested junction rule metadata from an inner compiled
/// bundle into an outer chain's `junction_rules` map, preserving inner-to-outer
/// firing order when both linear and junction chains nest (decision 0136,
/// Slice 3).
pub(super) fn extend_prefixed_junction_rules(
    prefix: &str,
    inner: BTreeMap<String, Vec<JunctionSelection>>,
    out: &mut BTreeMap<String, Vec<JunctionSelection>>,
) {
    for (inner_rule, selections) in inner {
        let entry = out.entry(stage_prefixed(prefix, &inner_rule)).or_default();
        for sel in selections {
            entry.push(prefix_selection(prefix, sel));
        }
    }
}

fn prefix_selection(prefix: &str, sel: JunctionSelection) -> JunctionSelection {
    let target = match sel.target {
        JunctionTarget::Stage {
            stage,
            instance,
            crew_name,
            crew_digest,
            stage_digest,
        } => JunctionTarget::Stage {
            stage: stage_prefixed(prefix, &stage),
            instance: instance.map(|inst| stage_prefixed(prefix, &inst)),
            crew_name,
            crew_digest,
            stage_digest,
        },
        JunctionTarget::End { terminal } => JunctionTarget::End { terminal },
    };
    JunctionSelection {
        from_stage: stage_prefixed(prefix, &sel.from_stage),
        ending: sel.ending,
        target,
    }
}

pub(super) fn seal_chain_bundle(
    ctx: &ChainCompileCtx<'_>,
    dir: &Path,
    top_crew: Option<&ResolvedCrew>,
    input: SealedBundleInput,
) -> Result<Bundle, CompileError> {
    let SealedBundleInput {
        doc,
        bound_doc,
        flat_machine,
        chain_outline,
        flat_capabilities,
        merged,
        leaf_guards,
        junction_rules,
    } = input;
    let boundary = ctx.realm.2.boundary;

    refuse_aliasing_sites(&merged.seats)?;
    refuse_global_aliasing(&merged.seats)?;
    phases::seated_and_ruled(&flat_machine, &merged.seats)?;

    let projections = assemble::projections(&merged.sites);
    let select_records = assemble::select_records(&merged.seats);
    let drivers = (!projections.drivers.is_empty()).then_some(&projections.drivers);
    let consumed = consumed_chain_doc(&doc.name, &bound_doc);
    let mut manifest = manifest_for(
        dir,
        &doc.name,
        &[],
        Some(&projections.records),
        drivers,
        &projections.hands,
        &select_records,
        (boundary, crate::container::hands_boundary(boundary)),
        Some(flat_capabilities),
        &consumed,
    )?;
    if !bound_doc.held.intact(&bound_doc.digest, bound_doc.bytes) {
        return Err(ChainError::ChangedDuringCompile { chain: doc.name }.into());
    }

    let chain_record = ChainManifestRecord {
        stages: merged.stage_records,
        outline: chain_outline.clone(),
    };
    manifest["chain"] =
        serde_json::to_value(&chain_record).expect("chain manifest record serializes");
    super::super::replay::pin_manifest(&merged.sites, &mut manifest);
    if !merged.approvals.is_empty() {
        for phase in merged.approvals.keys() {
            super::super::approval::check_phase_name(phase)?;
        }
        let chain_policy = serde_json::to_value(&ChainPolicyTable {
            stages: &merged.stage_policies,
        })
        .expect("chain policy table serializes");
        super::super::approval::pin_manifest(&merged.approvals, &chain_policy, &mut manifest);
    }

    let crew_record = top_crew.map(|top_crew| {
        let base_recipe_digest = base_recipe_digest_of(&manifest, Some(&chain_record));
        let pin = CrewManifestRecord {
            base_recipe_digest,
            name: top_crew.name().map(str::to_string),
            source: top_crew.source().cloned(),
            bindings: merged.top_crew_bindings,
        };
        manifest["crew"] = serde_json::to_value(&pin).expect("crew manifest record serializes");
        pin
    });

    let stage_index = chain_record.stage_index();
    let protected_phase = final_protected_phase(&doc.name, &merged.protected_phases)?;
    Ok(Bundle {
        declared_kinds: merged.declared_kinds,
        hands: projections.hands,
        inline_resume: projections.inline_resume,
        sites: merged.sites,
        charters: merged.charters,
        name: doc.name,
        description: doc.description,
        cost: doc.cost,
        dir: dir.to_path_buf(),
        roots: merged.roots,
        origins: merged.origins,
        boundary,
        executable: ctx.engine.clone(),
        chain: Vec::new(),
        folder: None,
        machine: flat_machine,
        seats: merged.seats,
        manifest,
        protected_phase,
        protected_phases: merged.protected_phases,
        container_profile: None,
        outline: chain_outline,
        chain_state: ChainState {
            record: Some(chain_record),
            index: stage_index,
            layers: merged.stage_layers,
            leaf_guards,
            junction_rules,
        },
        crew_record,
        dialect_prompts: merged.dialect_prompts,
        approvals: merged.approvals,
    })
}

fn collect_leaf_guards(stages: &[CompiledStage]) -> Vec<LeafStageGuard> {
    let items: Vec<(&str, &Bundle)> = stages.iter().map(|s| (s.id.as_str(), &s.bundle)).collect();
    collect_leaf_guards_from(&items)
}

pub(super) fn collect_leaf_guards_from(stages: &[(&str, &Bundle)]) -> Vec<LeafStageGuard> {
    let mut guards = Vec::new();
    for &(prefix, bundle) in stages {
        if bundle.chain_state.leaf_guards.is_empty() {
            guards.push(LeafStageGuard {
                stage: prefix.to_string(),
                entry: stage_prefixed(prefix, &bundle.machine.initial),
                protected_phases: bundle
                    .protected_phases
                    .iter()
                    .map(|p| stage_prefixed(prefix, p))
                    .collect(),
            });
        } else {
            for inner in &bundle.chain_state.leaf_guards {
                guards.push(LeafStageGuard {
                    stage: stage_prefixed(prefix, &inner.stage),
                    entry: stage_prefixed(prefix, &inner.entry),
                    protected_phases: inner
                        .protected_phases
                        .iter()
                        .map(|p| stage_prefixed(prefix, p))
                        .collect(),
                });
            }
        }
    }
    guards
}

pub(super) fn enforce_stage_protected_phases(
    chain_name: &str,
    guards: &[LeafStageGuard],
    flat_machine: &Machine,
) -> Result<(), ChainError> {
    for guard in guards {
        for protected in &guard.protected_phases {
            if let Some(terminal) =
                phases::bypassing_terminal(flat_machine, &guard.entry, protected)
            {
                return Err(ChainError::ProtectedPhaseBypassed {
                    chain: chain_name.to_string(),
                    stage: guard.stage.clone(),
                    protected: protected.clone(),
                    terminal: terminal.to_string(),
                });
            }
        }
    }
    Ok(())
}

pub(super) fn merge_capabilities(
    ctx: &ChainCompileCtx<'_>,
    stages: &[CompiledStage],
) -> Result<Value, CompileError> {
    let items: Vec<(&str, &Bundle)> = stages.iter().map(|s| (s.id.as_str(), &s.bundle)).collect();
    merge_capabilities_from(ctx, &items)
}

pub(super) fn merge_capabilities_from(
    ctx: &ChainCompileCtx<'_>,
    stages: &[(&str, &Bundle)],
) -> Result<Value, CompileError> {
    let authority = crate::capabilities::Authority::load(ctx.capabilities.clone())
        .map_err(CompileError::Capability)?;
    let mut flat_sites = BTreeMap::new();
    let mut defs = Map::new();
    let mut dialects = Map::new();
    let mut consulted = Vec::new();
    for &(prefix, bundle) in stages {
        for (label, facts) in &bundle.sites {
            let site_caps = facts
                .capabilities
                .as_ref()
                .expect("the capability walk gave every compiled site an outcome");
            consulted.extend(
                site_caps
                    .asks
                    .asks
                    .keys()
                    .chain(&site_caps.asks.subtracted)
                    .cloned(),
            );
            flat_sites.insert(stage_prefixed(prefix, label), facts.clone());
        }
        extend_json_map(&bundle.manifest, "/capabilities/definitions", &mut defs);
        extend_json_map(&bundle.manifest, "/capabilities/dialects", &mut dialects);
    }
    let mut record = authority.manifest(&consulted);
    if !defs.is_empty() {
        record["definitions"] = Value::Object(defs);
    }
    if !dialects.is_empty() {
        record["dialects"] = Value::Object(dialects);
    }
    record["sites"] = Value::Object(pins::capability_sites(&flat_sites));
    Ok(record)
}

fn extend_json_map(manifest: &Value, pointer: &str, out: &mut Map<String, Value>) {
    let entries = manifest
        .pointer(pointer)
        .and_then(Value::as_object)
        .expect("compiled stage capabilities manifest writes definitions and dialects maps");
    for (k, v) in entries {
        out.insert(k.clone(), v.clone());
    }
}

pub(super) fn final_protected_phase(
    chain_name: &str,
    protected_phases: &[String],
) -> Result<String, ChainError> {
    let Some(phase) = protected_phases.last() else {
        return Err(ChainError::MissingProtectedPhase {
            chain: chain_name.to_string(),
        });
    };
    Ok(phase.clone())
}

pub(super) struct MergedBundleSummary {
    pub(super) base_recipe_digest: String,
    pub(super) stage_digest: String,
    pub(super) crew_name: Option<String>,
    pub(super) crew_digest: Option<String>,
    pub(super) phases: Vec<String>,
    pub(super) protected_phases: Vec<String>,
    pub(super) nested_stages: Vec<ChainStageRecord>,
    pub(super) stage_policy_digest: String,
}

pub(super) fn merge_stages(
    chain_name: &str,
    dir: &Path,
    origin: Origin,
    compiled: Vec<CompiledStage>,
) -> Result<MergedState, ChainError> {
    let mut state = MergedState::new(dir, origin, compiled.len());
    for stage in compiled {
        let summary = merge_instance_bundle(
            chain_name,
            &stage.id,
            stage.bundle,
            &stage.top_level_sites,
            &mut state,
        )?;
        state.stage_policies.push(StagePolicyPin {
            id: stage.id.clone(),
            continue_on: stage.continue_on.clone(),
            policy_digest: summary.stage_policy_digest,
        });
        state.stage_records.push(ChainStageRecord {
            id: stage.id,
            recipe: stage.recipe,
            base_recipe_digest: summary.base_recipe_digest,
            stage_digest: summary.stage_digest,
            continue_on: stage.continue_on,
            junction: None,
            crew_name: summary.crew_name,
            crew_digest: summary.crew_digest,
            phases: summary.phases,
            protected_phases: summary.protected_phases,
            stages: summary.nested_stages,
            instances: Vec::new(),
        });
    }
    Ok(state)
}

pub(super) fn merge_instance_bundle(
    chain_name: &str,
    prefix: &str,
    bundle: Bundle,
    top_level_sites: &BTreeSet<String>,
    state: &mut MergedState,
) -> Result<MergedBundleSummary, ChainError> {
    let stage_digest = bundle.manifest_digest();
    let (base_recipe_digest, crew_name, crew_digest) = stage_crew_identity(&bundle);
    collect_top_crew_records_for(
        chain_name,
        prefix,
        &bundle,
        top_level_sites,
        &mut state.top_crew_bindings,
    )?;

    let stage_phases: Vec<String> = bundle
        .machine
        .phases
        .iter()
        .filter(|p| !bundle.machine.terminal.contains(p))
        .map(|p| stage_prefixed(prefix, p))
        .collect();
    let stage_protected: Vec<String> = bundle
        .protected_phases
        .iter()
        .map(|p| stage_prefixed(prefix, p))
        .collect();
    state.protected_phases.extend(stage_protected.clone());

    for (phase, seat) in bundle.seats {
        state.seats.insert(stage_prefixed(prefix, &phase), seat);
    }
    for (site, facts) in bundle.sites {
        state.sites.insert(stage_prefixed(prefix, &site), facts);
    }
    for (phase, prompt) in bundle.dialect_prompts {
        state
            .dialect_prompts
            .insert(stage_prefixed(prefix, &phase), prompt);
    }
    for (phase, rule) in bundle.approvals {
        state.approvals.insert(stage_prefixed(prefix, &phase), rule);
    }
    let stage_policy_digest =
        policy_digest_from_manifest(&bundle.manifest).unwrap_or_else(|_| stage_digest.clone());
    for (role, pins) in bundle.charters {
        state.charters.entry(role).or_default().extend(pins);
    }
    state.declared_kinds.extend(bundle.declared_kinds);
    for (root, root_origin) in bundle.roots.into_iter().zip(bundle.origins) {
        if !state.roots.contains(&root) {
            state.roots.push(root);
            state.origins.push(root_origin);
        }
    }
    let stage_files = stage_layer_files(chain_name, prefix, &bundle.manifest)?;
    push_layer(
        chain_name,
        &mut state.stage_layers,
        Ancestor {
            name: bundle.name,
            reached_as: None,
            dir: bundle.dir,
            digest: stage_digest.clone(),
            files: stage_files,
        },
    )?;
    for layer in bundle
        .chain
        .into_iter()
        .chain(bundle.folder)
        .chain(bundle.chain_state.layers)
    {
        push_layer(chain_name, &mut state.stage_layers, layer)?;
    }
    let nested_stages = bundle
        .chain_state
        .record
        .map(|rec| rec.stages)
        .unwrap_or_default();
    Ok(MergedBundleSummary {
        base_recipe_digest,
        stage_digest,
        crew_name,
        crew_digest,
        phases: stage_phases,
        protected_phases: stage_protected,
        nested_stages,
        stage_policy_digest,
    })
}

fn stage_layer_files(
    chain_name: &str,
    stage_id: &str,
    manifest: &Value,
) -> Result<Map<String, Value>, ChainError> {
    let Some(files) = manifest.get("files").and_then(Value::as_object) else {
        return Err(ChainError::MissingStageFiles {
            chain: chain_name.to_string(),
            stage: stage_id.to_string(),
        });
    };
    Ok(files.clone())
}

fn walked_files_match(left: &Map<String, Value>, right: &Map<String, Value>) -> bool {
    let is_walked =
        |(key, _): &(&String, &Value)| crate::bundle::compose::reserved_prefix(key).is_none();
    left.iter()
        .filter(is_walked)
        .eq(right.iter().filter(is_walked))
}

pub(super) fn push_layer(
    chain_name: &str,
    layers: &mut Vec<Ancestor>,
    layer: Ancestor,
) -> Result<(), ChainError> {
    if let Some(known) = layers.iter().find(|known| known.dir == layer.dir) {
        if !walked_files_match(&known.files, &layer.files) {
            return Err(ChainError::DivergentStageLayer {
                chain: chain_name.to_string(),
                dir: layer.dir,
            });
        }
        return Ok(());
    }
    layers.push(layer);
    Ok(())
}

fn stage_crew_identity(bundle: &Bundle) -> (String, Option<String>, Option<String>) {
    if let Some(record) = &bundle.crew_record {
        let crew_val = serde_json::to_value(record).expect("crew manifest record serializes");
        let crew_digest = Some(sha256_hex(&crew_val));
        return (
            record.base_recipe_digest.clone(),
            Some(record.label()),
            crew_digest,
        );
    }
    (
        base_recipe_digest_of(&bundle.manifest, bundle.chain_state.record.as_ref()),
        None,
        None,
    )
}

fn collect_top_crew_records_for(
    chain_name: &str,
    prefix: &str,
    bundle: &Bundle,
    top_level_sites: &BTreeSet<String>,
    out: &mut BTreeMap<String, CrewBindingRecord>,
) -> Result<(), ChainError> {
    if top_level_sites.is_empty() {
        return Ok(());
    }
    let Some(record) = bundle.crew_record.as_ref() else {
        return Err(ChainError::MissingStageCrewRecord {
            chain: chain_name.to_string(),
            stage: prefix.to_string(),
        });
    };
    let nested_stages = bundle
        .chain_state
        .record
        .as_ref()
        .map(|rec| rec.stages.as_slice())
        .unwrap_or(&[]);
    for site in top_level_sites {
        for expanded in expand_stage_sites(nested_stages, site) {
            let Some(binding) = record.bindings.get(&expanded) else {
                return Err(ChainError::MissingStageCrewSite {
                    chain: chain_name.to_string(),
                    stage: prefix.to_string(),
                    site: expanded,
                });
            };
            out.insert(stage_prefixed(prefix, &expanded), binding.clone());
        }
    }
    Ok(())
}

/// Expand a logical stage-namespaced site (`<stage>__<rest>`) across any
/// crew-specialized compiled instances in `stages` recursively so outer
/// `--seat <outer>__<logical_stage>__<site>=...` overrides fan out across
/// nested specialized junction instances (decision 0136 ruling 11).
pub(super) fn expand_stage_sites(stages: &[ChainStageRecord], site: &str) -> Vec<String> {
    let Some((head, rest)) = site.split_once(brokkr_core::policy::STAGE_SEPARATOR) else {
        return vec![site.to_string()];
    };
    let Some(stage) = stages.iter().find(|s| s.id == head) else {
        return vec![site.to_string()];
    };
    if !stage.instances.is_empty() {
        let mut out = Vec::new();
        for inst in &stage.instances {
            for leaf in expand_stage_sites(&inst.stages, rest) {
                out.push(stage_prefixed(&inst.instance, &leaf));
            }
        }
        return out;
    }
    expand_stage_sites(&stage.stages, rest)
        .into_iter()
        .map(|leaf| stage_prefixed(&stage.id, &leaf))
        .collect()
}

fn consumed_chain_doc(chain_name: &str, bound: &BoundChainDoc) -> BTreeMap<String, Supplied> {
    let mut consumed = BTreeMap::new();
    let binding = bound.held.binding();
    let consumer = format!("chain '{chain_name}' bundle.json");
    for key in binding.keys() {
        consumed.insert(
            key.to_string(),
            binding.supplied(&bound.digest, bound.bytes, consumer.clone()),
        );
    }
    consumed
}
