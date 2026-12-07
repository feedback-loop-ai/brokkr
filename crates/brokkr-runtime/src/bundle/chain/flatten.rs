//! Eager flattening of verified chain stages into one deterministic pinned
//! [`Bundle`] (decision 0136 rulings 1, 9, and 10).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use brokkr_core::canonical::sha256_hex;
use brokkr_core::chain::{ChainManifestRecord, ChainStageRecord};
use brokkr_core::crew::{CrewBindingRecord, CrewManifestRecord};
use brokkr_core::policy::{stage_prefixed, ChainStageMachine, Machine};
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
    seats: BTreeMap<String, Seat>,
    sites: BTreeMap<String, SiteFacts>,
    dialect_prompts: BTreeMap<String, String>,
    charters: CharterPins,
    declared_kinds: DeclaredKinds,
    roots: Vec<PathBuf>,
    origins: Vec<Origin>,
    stage_layers: Vec<Ancestor>,
    protected_phases: Vec<String>,
    stage_records: Vec<ChainStageRecord>,
    top_crew_bindings: BTreeMap<String, CrewBindingRecord>,
}

/// Flatten compiled and joint-verified stages into one flat [`Bundle`].
pub(in crate::bundle) fn flatten_chain(
    ctx: &ChainCompileCtx<'_>,
    dir: &Path,
    origin: Origin,
    doc: ChainRecipeDoc,
    bound_doc: BoundChainDoc,
    compiled: Vec<CompiledStage>,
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
    let chain_outline = resolve_chain_outline(&doc.name, doc.outline, &compiled, &flat_machine)?;
    let flat_capabilities = merge_capabilities(ctx, &compiled)?;
    let boundary = ctx.realm.2.boundary;
    let merged = merge_stages(&doc.name, dir, origin, compiled)?;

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
        },
        crew_record,
        dialect_prompts: merged.dialect_prompts,
    })
}

fn collect_leaf_guards(stages: &[CompiledStage]) -> Vec<LeafStageGuard> {
    let mut guards = Vec::new();
    for stage in stages {
        if stage.bundle.chain_state.leaf_guards.is_empty() {
            guards.push(LeafStageGuard {
                stage: stage.id.clone(),
                entry: stage_prefixed(&stage.id, &stage.bundle.machine.initial),
                protected_phases: stage
                    .bundle
                    .protected_phases
                    .iter()
                    .map(|p| stage_prefixed(&stage.id, p))
                    .collect(),
            });
        } else {
            for inner in &stage.bundle.chain_state.leaf_guards {
                guards.push(LeafStageGuard {
                    stage: stage_prefixed(&stage.id, &inner.stage),
                    entry: stage_prefixed(&stage.id, &inner.entry),
                    protected_phases: inner
                        .protected_phases
                        .iter()
                        .map(|p| stage_prefixed(&stage.id, p))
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
    let authority = crate::capabilities::Authority::load(ctx.capabilities.clone())
        .map_err(CompileError::Capability)?;
    let mut flat_sites = BTreeMap::new();
    let mut defs = Map::new();
    let mut dialects = Map::new();
    let mut consulted = Vec::new();
    for stage in stages {
        for (label, facts) in &stage.bundle.sites {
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
            flat_sites.insert(stage_prefixed(&stage.id, label), facts.clone());
        }
        extend_json_map(
            &stage.bundle.manifest,
            "/capabilities/definitions",
            &mut defs,
        );
        extend_json_map(
            &stage.bundle.manifest,
            "/capabilities/dialects",
            &mut dialects,
        );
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

pub(super) fn merge_stages(
    chain_name: &str,
    dir: &Path,
    origin: Origin,
    compiled: Vec<CompiledStage>,
) -> Result<MergedState, ChainError> {
    let mut state = MergedState {
        seats: BTreeMap::new(),
        sites: BTreeMap::new(),
        dialect_prompts: BTreeMap::new(),
        charters: CharterPins::new(),
        declared_kinds: DeclaredKinds::default(),
        roots: vec![dir.to_path_buf()],
        origins: vec![origin],
        stage_layers: Vec::new(),
        protected_phases: Vec::new(),
        stage_records: Vec::with_capacity(compiled.len()),
        top_crew_bindings: BTreeMap::new(),
    };
    for stage in compiled {
        merge_one_stage(chain_name, stage, &mut state)?;
    }
    Ok(state)
}

fn merge_one_stage(
    chain_name: &str,
    stage: CompiledStage,
    state: &mut MergedState,
) -> Result<(), ChainError> {
    let stage_digest = stage.bundle.manifest_digest();
    let (base_recipe_digest, crew_name, crew_digest) = stage_crew_identity(&stage.bundle);
    collect_top_crew_records(chain_name, &stage, &mut state.top_crew_bindings)?;

    let stage_phases: Vec<String> = stage
        .bundle
        .machine
        .phases
        .iter()
        .filter(|p| !stage.bundle.machine.terminal.contains(p))
        .map(|p| stage_prefixed(&stage.id, p))
        .collect();
    let stage_protected: Vec<String> = stage
        .bundle
        .protected_phases
        .iter()
        .map(|p| stage_prefixed(&stage.id, p))
        .collect();
    state.protected_phases.extend(stage_protected.clone());

    for (phase, seat) in stage.bundle.seats {
        state.seats.insert(stage_prefixed(&stage.id, &phase), seat);
    }
    for (site, facts) in stage.bundle.sites {
        state.sites.insert(stage_prefixed(&stage.id, &site), facts);
    }
    for (phase, prompt) in stage.bundle.dialect_prompts {
        state
            .dialect_prompts
            .insert(stage_prefixed(&stage.id, &phase), prompt);
    }
    for (role, pins) in stage.bundle.charters {
        state.charters.entry(role).or_default().extend(pins);
    }
    state.declared_kinds.extend(stage.bundle.declared_kinds);
    for (root, root_origin) in stage.bundle.roots.into_iter().zip(stage.bundle.origins) {
        if !state.roots.contains(&root) {
            state.roots.push(root);
            state.origins.push(root_origin);
        }
    }
    let stage_files = stage_layer_files(chain_name, &stage.id, &stage.bundle.manifest)?;
    push_layer(
        chain_name,
        &mut state.stage_layers,
        Ancestor {
            name: stage.bundle.name,
            reached_as: None,
            dir: stage.bundle.dir,
            digest: stage_digest.clone(),
            files: stage_files,
        },
    )?;
    for layer in stage
        .bundle
        .chain
        .into_iter()
        .chain(stage.bundle.folder)
        .chain(stage.bundle.chain_state.layers)
    {
        push_layer(chain_name, &mut state.stage_layers, layer)?;
    }
    let nested_stages = stage
        .bundle
        .chain_state
        .record
        .map(|rec| rec.stages)
        .unwrap_or_default();
    state.stage_records.push(ChainStageRecord {
        id: stage.id,
        recipe: stage.recipe,
        base_recipe_digest,
        stage_digest,
        continue_on: stage.continue_on,
        crew_name,
        crew_digest,
        phases: stage_phases,
        protected_phases: stage_protected,
        stages: nested_stages,
    });
    Ok(())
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

fn collect_top_crew_records(
    chain_name: &str,
    stage: &CompiledStage,
    out: &mut BTreeMap<String, CrewBindingRecord>,
) -> Result<(), ChainError> {
    if stage.top_level_sites.is_empty() {
        return Ok(());
    }
    let Some(record) = stage.bundle.crew_record.as_ref() else {
        return Err(ChainError::MissingStageCrewRecord {
            chain: chain_name.to_string(),
            stage: stage.id.clone(),
        });
    };
    for site in &stage.top_level_sites {
        let Some(binding) = record.bindings.get(site) else {
            return Err(ChainError::MissingStageCrewSite {
                chain: chain_name.to_string(),
                stage: stage.id.clone(),
                site: site.clone(),
            });
        };
        out.insert(stage_prefixed(&stage.id, site), binding.clone());
    }
    Ok(())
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
