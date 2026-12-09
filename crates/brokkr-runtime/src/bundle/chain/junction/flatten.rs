//! Eager flattening of verified junction DAGs into one pinned [`Bundle`]
//! (decision 0136, Slice 3).

use std::collections::BTreeMap;
use std::path::Path;

use brokkr_core::chain::{
    ChainStageInstanceRecord, ChainStageRecord, JunctionSelection, JunctionTarget,
    StageJunctionRecord,
};
use brokkr_core::policy::{stage_prefixed, JunctionStageMachine, Machine, StageEndingRoute};

use super::outline::resolve_junction_chain_outline;
use super::{
    classify_non_junction_ending, CompiledInstance, NonJunctionEnding, ParsedJunctionArm,
    ParsedStageJunction,
};
use crate::bundle::chain::flatten::{
    collect_leaf_guards_from, enforce_stage_protected_phases, extend_prefixed_junction_rules,
    merge_capabilities_from, merge_instance_bundle, seal_chain_bundle, MergedBundleSummary,
    MergedState, SealedBundleInput,
};
use crate::bundle::chain::{BoundChainDoc, ChainCompileCtx, ChainRecipeDoc, StageSpec};
use crate::bundle::crew::ResolvedCrew;
use crate::bundle::{Bundle, CompileError};
use crate::places::Origin;

pub(super) struct JunctionFlattenInput<'a> {
    pub(super) junctions: BTreeMap<String, ParsedStageJunction>,
    pub(super) topo_order: Vec<String>,
    pub(super) arm_targets: BTreeMap<(String, String), String>,
    pub(super) compiled: Vec<CompiledInstance>,
    pub(super) top_crew: Option<&'a ResolvedCrew>,
}

pub(super) struct SavedInstanceRules {
    stage_id: String,
    instance_id: String,
    rule_nexts: Vec<(String, String)>,
    inner_junction_rules: BTreeMap<String, Vec<JunctionSelection>>,
}

/// Lower compiled junction-stage instances into one flattened [`Bundle`].
pub(super) fn flatten_junction_chain(
    ctx: &ChainCompileCtx<'_>,
    dir: &Path,
    origin: Origin,
    doc: ChainRecipeDoc,
    bound_doc: BoundChainDoc,
    input: JunctionFlattenInput<'_>,
) -> Result<Bundle, CompileError> {
    let JunctionFlattenInput {
        junctions,
        topo_order,
        arm_targets,
        compiled,
        top_crew,
    } = input;

    let owned_routes = build_instance_routes(&doc.stages, &junctions, &arm_targets, &compiled);
    let flat_machine = compose_flat_machine(&compiled, &owned_routes)?;

    let inst_pairs: Vec<(&str, &Bundle)> = compiled
        .iter()
        .map(|inst| (inst.instance_id.as_str(), &inst.bundle))
        .collect();
    let leaf_guards = collect_leaf_guards_from(&inst_pairs);
    enforce_stage_protected_phases(&doc.name, &leaf_guards, &flat_machine)?;
    let chain_outline = resolve_junction_chain_outline(
        &doc.name,
        doc.outline.clone(),
        &doc.stages,
        &junctions,
        &topo_order,
        &compiled,
        &flat_machine,
    )?;
    let flat_capabilities = merge_capabilities_from(ctx, &inst_pairs)?;

    let mut merged = MergedState::new(dir, origin, doc.stages.len());
    let (summaries_by_prefix, saved_rules) = merge_all_instances(&doc.name, compiled, &mut merged)?;
    let junction_records = build_junction_records(&junctions, &arm_targets, &summaries_by_prefix);
    merged.stage_records =
        build_stage_records(&doc.stages, &junction_records, &summaries_by_prefix);
    let junction_rules = collect_junction_rules(saved_rules, &junction_records);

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

enum OwnedRoute {
    Stage(String),
    Terminal(String),
}

fn build_instance_routes(
    stages: &[StageSpec],
    junctions: &BTreeMap<String, ParsedStageJunction>,
    arm_targets: &BTreeMap<(String, String), String>,
    compiled: &[CompiledInstance],
) -> Vec<BTreeMap<String, OwnedRoute>> {
    let stage_pos: BTreeMap<&str, usize> = stages
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();
    let last_idx = stages.len() - 1;
    compiled
        .iter()
        .map(|inst| {
            let idx = stage_pos[inst.stage_id.as_str()];
            let stage = &stages[idx];
            routes_for_instance(
                idx < last_idx,
                stage,
                stages.get(idx + 1),
                junctions,
                arm_targets,
                inst,
            )
        })
        .collect()
}

fn routes_for_instance(
    is_non_final: bool,
    stage: &StageSpec,
    next_stage: Option<&StageSpec>,
    junctions: &BTreeMap<String, ParsedStageJunction>,
    arm_targets: &BTreeMap<(String, String), String>,
    inst: &CompiledInstance,
) -> BTreeMap<String, OwnedRoute> {
    let mut routes = BTreeMap::new();
    if let Some(junction) = junctions.get(&stage.id) {
        for (ending, arm) in &junction.on_ending {
            let route = match arm {
                ParsedJunctionArm::Stage { .. } => {
                    OwnedRoute::Stage(arm_targets[&(stage.id.clone(), ending.clone())].clone())
                }
                ParsedJunctionArm::End { terminal } => OwnedRoute::Terminal(terminal.clone()),
            };
            routes.insert(ending.clone(), route);
        }
        return routes;
    }
    for term in &inst.bundle.machine.terminal {
        if term == "stop" {
            continue;
        }
        let route = match classify_non_junction_ending(is_non_final, stage, term) {
            NonJunctionEnding::ContinueToNext => OwnedRoute::Stage(
                next_stage
                    .expect("non-final stage has a following stage")
                    .id
                    .clone(),
            ),
            NonJunctionEnding::ChainTerminal(chain_term) => OwnedRoute::Terminal(chain_term),
        };
        routes.insert(term.clone(), route);
    }
    routes
}

fn compose_flat_machine(
    compiled: &[CompiledInstance],
    owned_routes: &[BTreeMap<String, OwnedRoute>],
) -> Result<Machine, CompileError> {
    let machines: Vec<JunctionStageMachine<'_>> = compiled
        .iter()
        .zip(owned_routes)
        .map(|(inst, routes)| JunctionStageMachine {
            stage_id: &inst.instance_id,
            machine: &inst.bundle.machine,
            routes: routes
                .iter()
                .map(|(ending, route)| {
                    let borrowed = match route {
                        OwnedRoute::Stage(target) => StageEndingRoute::Stage(target.as_str()),
                        OwnedRoute::Terminal(term) => StageEndingRoute::Terminal(term.as_str()),
                    };
                    (ending.as_str(), borrowed)
                })
                .collect(),
        })
        .collect();
    Ok(Machine::compose_junction_chain(&machines)?)
}

pub(super) struct MergedInstanceEntry {
    stage_id: String,
    instance_id: String,
    summary: MergedBundleSummary,
}

pub(super) fn merge_all_instances(
    chain_name: &str,
    compiled: Vec<CompiledInstance>,
    merged: &mut MergedState,
) -> Result<
    (
        BTreeMap<String, MergedInstanceEntry>,
        Vec<SavedInstanceRules>,
    ),
    CompileError,
> {
    let mut by_prefix = BTreeMap::new();
    let mut saved = Vec::with_capacity(compiled.len());
    for mut inst in compiled {
        let rule_nexts: Vec<(String, String)> = inst
            .bundle
            .machine
            .rules
            .iter()
            .filter_map(|r| r.next.as_ref().map(|n| (r.id.clone(), n.clone())))
            .collect();
        let inner_junction_rules = std::mem::take(&mut inst.bundle.chain_state.junction_rules);
        saved.push(SavedInstanceRules {
            stage_id: inst.stage_id.clone(),
            instance_id: inst.instance_id.clone(),
            rule_nexts,
            inner_junction_rules,
        });
        let summary = merge_instance_bundle(
            chain_name,
            &inst.instance_id,
            inst.bundle,
            &inst.top_level_sites,
            merged,
        )?;
        by_prefix.insert(
            inst.instance_id.clone(),
            MergedInstanceEntry {
                stage_id: inst.stage_id,
                instance_id: inst.instance_id,
                summary,
            },
        );
    }
    Ok((by_prefix, saved))
}

fn build_junction_records(
    junctions: &BTreeMap<String, ParsedStageJunction>,
    arm_targets: &BTreeMap<(String, String), String>,
    summaries: &BTreeMap<String, MergedInstanceEntry>,
) -> BTreeMap<String, StageJunctionRecord> {
    let mut out = BTreeMap::new();
    for (stage_id, junction) in junctions {
        let mut on_ending = BTreeMap::new();
        for (ending, arm) in &junction.on_ending {
            let target = match arm {
                ParsedJunctionArm::Stage { stage, crew } => {
                    let prefix = &arm_targets[&(stage_id.clone(), ending.clone())];
                    let entry = &summaries[prefix];
                    let is_specialized = prefix != stage;
                    JunctionTarget::Stage {
                        stage: stage.clone(),
                        instance: is_specialized.then(|| prefix.clone()),
                        crew_name: crew.as_ref().and_then(|_| entry.summary.crew_name.clone()),
                        crew_digest: crew
                            .as_ref()
                            .and_then(|_| entry.summary.crew_digest.clone()),
                        stage_digest: (crew.is_some() || is_specialized)
                            .then(|| entry.summary.stage_digest.clone()),
                    }
                }
                ParsedJunctionArm::End { terminal } => JunctionTarget::End {
                    terminal: terminal.clone(),
                },
            };
            on_ending.insert(ending.clone(), target);
        }
        out.insert(stage_id.clone(), StageJunctionRecord { on_ending });
    }
    out
}

fn build_stage_records(
    stages: &[StageSpec],
    junction_records: &BTreeMap<String, StageJunctionRecord>,
    summaries: &BTreeMap<String, MergedInstanceEntry>,
) -> Vec<ChainStageRecord> {
    let mut records = Vec::with_capacity(stages.len());
    for stage in stages {
        let mut entries: Vec<&MergedInstanceEntry> = summaries
            .values()
            .filter(|entry| entry.stage_id == stage.id)
            .collect();
        entries.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
        let junction = junction_records.get(&stage.id).cloned();
        if entries.len() == 1 {
            let s = &entries[0].summary;
            records.push(ChainStageRecord {
                id: stage.id.clone(),
                recipe: stage.recipe.clone(),
                base_recipe_digest: s.base_recipe_digest.clone(),
                stage_digest: s.stage_digest.clone(),
                continue_on: stage.continue_on.clone(),
                junction,
                crew_name: s.crew_name.clone(),
                crew_digest: s.crew_digest.clone(),
                phases: s.phases.clone(),
                protected_phases: s.protected_phases.clone(),
                stages: s.nested_stages.clone(),
                instances: Vec::new(),
            });
        } else {
            let instances = entries
                .iter()
                .map(|entry| ChainStageInstanceRecord {
                    instance: entry.instance_id.clone(),
                    stage_digest: entry.summary.stage_digest.clone(),
                    crew_name: entry.summary.crew_name.clone(),
                    crew_digest: entry.summary.crew_digest.clone(),
                    phases: entry.summary.phases.clone(),
                    protected_phases: entry.summary.protected_phases.clone(),
                    stages: entry.summary.nested_stages.clone(),
                })
                .collect();
            records.push(ChainStageRecord {
                id: stage.id.clone(),
                recipe: stage.recipe.clone(),
                base_recipe_digest: entries[0].summary.base_recipe_digest.clone(),
                stage_digest: entries[0].summary.stage_digest.clone(),
                continue_on: stage.continue_on.clone(),
                junction,
                crew_name: None,
                crew_digest: None,
                phases: Vec::new(),
                protected_phases: Vec::new(),
                stages: Vec::new(),
                instances,
            });
        }
    }
    records
}

fn collect_junction_rules(
    saved: Vec<SavedInstanceRules>,
    junction_records: &BTreeMap<String, StageJunctionRecord>,
) -> BTreeMap<String, Vec<JunctionSelection>> {
    let mut rules: BTreeMap<String, Vec<JunctionSelection>> = BTreeMap::new();
    for inst in saved {
        extend_prefixed_junction_rules(&inst.instance_id, inst.inner_junction_rules, &mut rules);
        if let Some(record) = junction_records.get(&inst.stage_id) {
            for (rule_id, next_phase) in inst.rule_nexts {
                if let Some(target) = record.on_ending.get(&next_phase) {
                    rules
                        .entry(stage_prefixed(&inst.instance_id, &rule_id))
                        .or_default()
                        .push(JunctionSelection {
                            from_stage: inst.stage_id.clone(),
                            ending: next_phase,
                            target: target.clone(),
                        });
                }
            }
        }
    }
    rules
}
