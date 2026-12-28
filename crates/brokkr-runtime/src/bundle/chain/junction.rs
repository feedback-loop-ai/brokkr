//! Closed-table inter-stage junctions for composable recipe chains (decision
//! 0136, Slice 3): strict fail-closed parsing, strict DAG & reachability
//! verification, eager arm-crew compilation, DAG must-analysis outline
//! verification, and flattening into one pinned [`Bundle`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use brokkr_core::chain::valid_junction_terminal;
use brokkr_core::policy::{dag_topo_order, stage_prefixed};
use serde::Deserialize;
use serde_json::Value;

use super::{
    build_stage_crew, compile_entry, load_crew_source, merge_crew_overlay, partition_top_crew,
    resolve_stage_dir, BoundChainDoc, ChainCompileCtx, ChainError, ChainRecipeDoc, StageSpec,
};
use crate::bundle::crew::{CrewError, ResolvedCrew, ResolvedSeatBinding};
use crate::bundle::{Bundle, CompileError};
use crate::places::Origin;

#[cfg(test)]
mod tests;

/// Raw authoring schema for a stage's `junction` block in `bundle.json`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::bundle) struct StageJunctionSpec {
    pub(in crate::bundle) on_ending: BTreeMap<String, JunctionArmSpec>,
}

/// Raw authoring schema for one arm inside `junction.on_ending`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::bundle) struct JunctionArmSpec {
    #[serde(default, deserialize_with = "super::deserialize_some")]
    pub(in crate::bundle) stage: Option<String>,
    #[serde(default, deserialize_with = "super::deserialize_some")]
    pub(in crate::bundle) end: Option<String>,
    #[serde(default, deserialize_with = "super::deserialize_some")]
    pub(in crate::bundle) crew: Option<String>,
}

/// Refuse positional JSON arrays or other non-object values for each stage
/// entry, `junction`, `junction.on_ending`, and every arm entry before serde
/// struct deserialization (decision 0071 ruling 3; decision 0136 ruling 11).
pub(super) fn validate_raw_junction_objects(parsed: &Value, path: &Path) -> Result<(), ChainError> {
    let Some(stages) = parsed.get("stages").and_then(Value::as_array) else {
        return Ok(());
    };
    for (idx, stage) in stages.iter().enumerate() {
        let Some(stage_obj) = stage.as_object() else {
            return Err(parse_object_err(path, &format!("stages[{idx}]"), stage));
        };
        let Some(junction) = stage_obj.get("junction") else {
            continue;
        };
        let Some(junction_obj) = junction.as_object() else {
            return Err(parse_object_err(path, "stage junction", junction));
        };
        let Some(on_ending) = junction_obj.get("on_ending") else {
            continue;
        };
        let Some(arms) = on_ending.as_object() else {
            return Err(parse_object_err(path, "junction.on_ending", on_ending));
        };
        for (ending, arm) in arms {
            if !arm.is_object() {
                return Err(parse_object_err(
                    path,
                    &format!("junction.on_ending.{ending}"),
                    arm,
                ));
            }
        }
    }
    Ok(())
}

fn parse_object_err(path: &Path, field: &str, value: &Value) -> ChainError {
    let kind = if value.is_null() {
        "null"
    } else {
        "non-object"
    };
    ChainError::ParseChainDoc {
        path: path.to_path_buf(),
        reason: format!("invalid type: {kind}, expected a JSON object for {field}"),
    }
}

/// Validated closed destination parsed from [`JunctionArmSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ParsedJunctionArm {
    Stage { stage: String, crew: Option<String> },
    End { terminal: String },
}

/// Validated closed routing table for one stage.
#[derive(Debug, Clone)]
pub(super) struct ParsedStageJunction {
    pub(super) on_ending: BTreeMap<String, ParsedJunctionArm>,
}

#[derive(Clone)]
struct ResolvedArmCrew {
    key: String,
    crew: ResolvedCrew,
}

type StagePlans = BTreeMap<String, Vec<PlannedInstance>>;
type ArmTargetMap = BTreeMap<(String, String), String>;

struct PlannedInstance {
    prefix: String,
    effective_crew: Option<ResolvedCrew>,
}

/// One directed inter-stage edge in a junction chain (either a junction
/// `stage` arm or an explicit `continue_on` linear step).
pub(super) struct StageEdge<'a> {
    pub(super) from: &'a str,
    pub(super) ending: &'a str,
    pub(super) to: &'a str,
    pub(super) from_junction: bool,
}

/// Enumerate every directed inter-stage edge across `stages` in stage order.
pub(super) fn stage_edges<'a>(
    stages: &'a [StageSpec],
    junctions: &'a BTreeMap<String, ParsedStageJunction>,
) -> Vec<StageEdge<'a>> {
    let mut edges = Vec::new();
    for (idx, stage) in stages.iter().enumerate() {
        if let Some(junction) = junctions.get(&stage.id) {
            for (ending, arm) in &junction.on_ending {
                if let ParsedJunctionArm::Stage { stage: target, .. } = arm {
                    edges.push(StageEdge {
                        from: stage.id.as_str(),
                        ending: ending.as_str(),
                        to: target.as_str(),
                        from_junction: true,
                    });
                }
            }
        } else if let Some(cont) = stage.continue_on.as_deref() {
            edges.push(StageEdge {
                from: stage.id.as_str(),
                ending: cont,
                to: stages[idx + 1].id.as_str(),
                from_junction: false,
            });
        }
    }
    edges
}

/// Routing disposition of a non-`stop` ending on a non-junction stage.
pub(super) enum NonJunctionEnding {
    /// Continues into the next stage in `stages`.
    ContinueToNext,
    /// Exits the chain on this public terminal name (qualified by logical
    /// `stage.id` for non-final stages, bare for the final stage).
    ChainTerminal(String),
}

/// Single-home classification for non-`stop` endings of a non-junction stage
/// so lowering and outline derivation stay in lockstep and never leak
/// crew-specialized `_armN` suffixes into the chain's public outline.
pub(super) fn classify_non_junction_ending(
    is_non_final: bool,
    stage: &StageSpec,
    ending: &str,
) -> NonJunctionEnding {
    if is_non_final {
        if stage.continue_on.as_deref() == Some(ending) {
            NonJunctionEnding::ContinueToNext
        } else {
            NonJunctionEnding::ChainTerminal(stage_prefixed(&stage.id, ending))
        }
    } else {
        NonJunctionEnding::ChainTerminal(ending.to_string())
    }
}

struct CompiledInstance {
    stage_id: String,
    instance_id: String,
    bundle: Bundle,
    top_level_sites: BTreeSet<String>,
}

/// Parse and validate all stage junction specs and routing rules across `doc`.
pub(super) fn parse_chain_junctions(
    chain: &str,
    stages: &[StageSpec],
) -> Result<BTreeMap<String, ParsedStageJunction>, ChainError> {
    let stage_ids: BTreeSet<&str> = stages.iter().map(|s| s.id.as_str()).collect();
    let last_idx = stages.len() - 1;
    let mut parsed = BTreeMap::new();
    for (idx, stage) in stages.iter().enumerate() {
        if let Some(spec) = &stage.junction {
            if stage.continue_on.is_some() {
                return Err(ChainError::ContinueOnWithJunction {
                    chain: chain.to_string(),
                    stage: stage.id.clone(),
                });
            }
            let table = parse_stage_junction(chain, &stage.id, spec, &stage_ids)?;
            parsed.insert(stage.id.clone(), table);
        } else if idx < last_idx && stage.continue_on.is_none() {
            return Err(ChainError::ImplicitFallthroughInJunctionChain {
                chain: chain.to_string(),
                stage: stage.id.clone(),
                next_stage: stages[idx + 1].id.clone(),
            });
        }
    }
    Ok(parsed)
}

fn parse_stage_junction(
    chain: &str,
    stage_id: &str,
    spec: &StageJunctionSpec,
    stage_ids: &BTreeSet<&str>,
) -> Result<ParsedStageJunction, ChainError> {
    if spec.on_ending.is_empty() {
        return Err(ChainError::EmptyJunction {
            chain: chain.to_string(),
            stage: stage_id.to_string(),
        });
    }
    let mut on_ending = BTreeMap::new();
    for (ending, arm) in &spec.on_ending {
        if ending == "stop" {
            return Err(ChainError::JunctionOnStop {
                chain: chain.to_string(),
                stage: stage_id.to_string(),
            });
        }
        let parsed = parse_junction_arm(chain, stage_id, ending, arm, stage_ids)?;
        on_ending.insert(ending.clone(), parsed);
    }
    Ok(ParsedStageJunction { on_ending })
}

fn parse_junction_arm(
    chain: &str,
    stage_id: &str,
    ending: &str,
    arm: &JunctionArmSpec,
    stage_ids: &BTreeSet<&str>,
) -> Result<ParsedJunctionArm, ChainError> {
    match (&arm.stage, &arm.end) {
        (Some(_), Some(_)) => Err(ChainError::JunctionArmAmbiguous {
            chain: chain.to_string(),
            stage: stage_id.to_string(),
            ending: ending.to_string(),
        }),
        (None, None) => Err(ChainError::JunctionArmMissingTarget {
            chain: chain.to_string(),
            stage: stage_id.to_string(),
            ending: ending.to_string(),
        }),
        (Some(target), None) => {
            if target == stage_id {
                return Err(ChainError::JunctionSelfLoop {
                    chain: chain.to_string(),
                    stage: stage_id.to_string(),
                    ending: ending.to_string(),
                });
            }
            if !stage_ids.contains(target.as_str()) {
                return Err(ChainError::UnknownJunctionTarget {
                    chain: chain.to_string(),
                    stage: stage_id.to_string(),
                    ending: ending.to_string(),
                    target: target.clone(),
                });
            }
            Ok(ParsedJunctionArm::Stage {
                stage: target.clone(),
                crew: arm.crew.clone(),
            })
        }
        (None, Some(terminal)) => {
            if arm.crew.is_some() {
                return Err(ChainError::JunctionEndWithCrew {
                    chain: chain.to_string(),
                    stage: stage_id.to_string(),
                    ending: ending.to_string(),
                });
            }
            if terminal == "stop" {
                return Err(ChainError::JunctionEndStop {
                    chain: chain.to_string(),
                    stage: stage_id.to_string(),
                    ending: ending.to_string(),
                });
            }
            if !valid_junction_terminal(terminal) {
                return Err(ChainError::InvalidJunctionTerminal {
                    chain: chain.to_string(),
                    stage: stage_id.to_string(),
                    ending: ending.to_string(),
                    terminal: terminal.clone(),
                });
            }
            Ok(ParsedJunctionArm::End {
                terminal: terminal.clone(),
            })
        }
    }
}

/// Verify the declared stage graph is a strict DAG rooted at `stages[0]` with
/// zero unreachable dead stages, returning its topological order.
pub(super) fn verify_stage_graph(
    chain: &str,
    stages: &[StageSpec],
    junctions: &BTreeMap<String, ParsedStageJunction>,
) -> Result<Vec<String>, ChainError> {
    let edges = build_adjacency(stages, junctions);
    let topo = dag_topo_order(&[stages[0].id.as_str()], &edges).map_err(|cycle| {
        ChainError::StageGraphCycle {
            chain: chain.to_string(),
            cycle: cycle.join(" -> "),
        }
    })?;
    let visited: BTreeSet<&str> = topo.iter().map(String::as_str).collect();
    for stage in stages {
        if !visited.contains(stage.id.as_str()) {
            return Err(ChainError::UnreachableStage {
                chain: chain.to_string(),
                stage: stage.id.clone(),
            });
        }
    }
    Ok(topo)
}

fn build_adjacency<'a>(
    stages: &'a [StageSpec],
    junctions: &'a BTreeMap<String, ParsedStageJunction>,
) -> BTreeMap<&'a str, Vec<&'a str>> {
    let mut edges: BTreeMap<&'a str, Vec<&'a str>> = stages
        .iter()
        .map(|stage| (stage.id.as_str(), Vec::new()))
        .collect();
    for edge in stage_edges(stages, junctions) {
        let out = edges
            .get_mut(edge.from)
            .expect("edge source is a declared stage");
        if !out.contains(&edge.to) {
            out.push(edge.to);
        }
    }
    edges
}

mod flatten;
mod outline;

/// Compile a chain recipe that declares one or more stage junctions.
pub(super) fn compile_junction_chain(
    ctx: &ChainCompileCtx<'_>,
    dir: &Path,
    origin: Origin,
    doc: ChainRecipeDoc,
    bound_doc: BoundChainDoc,
    top_crew: Option<&ResolvedCrew>,
    stack: &[std::path::PathBuf],
) -> Result<Bundle, CompileError> {
    let junctions = parse_chain_junctions(&doc.name, &doc.stages)?;
    let topo_order = verify_stage_graph(&doc.name, &doc.stages, &junctions)?;

    let crews_dir = super::super::crew::crews_dir_for(ctx.roots.0);
    let (stage_overlays, unmatched_top) = partition_top_crew(&doc.stages, top_crew);
    let stage_defaults =
        resolve_stage_default_crews(&doc.stages, &stage_overlays, &crews_dir, ctx.workdir)?;
    let arm_crews = resolve_arm_crews(&junctions, &stage_overlays, &crews_dir, ctx.workdir)?;
    let (plans, arm_targets) =
        plan_stage_instances(&doc.stages, &junctions, &stage_defaults, &arm_crews);

    let compiled =
        compile_planned_instances(ctx, dir, origin, &doc, &plans, &stage_overlays, stack)?;
    refuse_unmatched_top_crew_instances(&unmatched_top, &compiled)?;
    outline::verify_junction_outlines(&doc.name, &doc.stages, &junctions, &compiled)?;

    flatten::flatten_junction_chain(
        ctx,
        dir,
        origin,
        doc,
        bound_doc,
        flatten::JunctionFlattenInput {
            junctions,
            topo_order,
            arm_targets,
            compiled,
            top_crew,
        },
    )
}

fn resolve_stage_default_crews(
    stages: &[StageSpec],
    stage_overlays: &BTreeMap<String, BTreeMap<String, ResolvedSeatBinding>>,
    crews_dir: &Path,
    workdir: &Path,
) -> Result<BTreeMap<String, Option<ResolvedCrew>>, CompileError> {
    let mut out = BTreeMap::new();
    for stage in stages {
        let effective = build_stage_crew(stage, stage_overlays.get(&stage.id), crews_dir, workdir)?;
        out.insert(stage.id.clone(), effective);
    }
    Ok(out)
}

fn resolve_arm_crews(
    junctions: &BTreeMap<String, ParsedStageJunction>,
    stage_overlays: &BTreeMap<String, BTreeMap<String, ResolvedSeatBinding>>,
    crews_dir: &Path,
    workdir: &Path,
) -> Result<BTreeMap<(String, String), ResolvedArmCrew>, CompileError> {
    let mut out = BTreeMap::new();
    for (stage_id, junction) in junctions {
        for (ending, arm) in &junction.on_ending {
            let ParsedJunctionArm::Stage {
                stage: target,
                crew: Some(raw),
            } = arm
            else {
                continue;
            };
            let base = load_crew_source(raw, crews_dir, workdir)?;
            let crew = merge_crew_overlay(target, Some(base), stage_overlays.get(target))?
                .expect("arm crew override produces a resolved crew");
            let key = crew.canonical_key();
            out.insert(
                (stage_id.clone(), ending.clone()),
                ResolvedArmCrew { key, crew },
            );
        }
    }
    Ok(out)
}

fn plan_stage_instances(
    stages: &[StageSpec],
    junctions: &BTreeMap<String, ParsedStageJunction>,
    stage_defaults: &BTreeMap<String, Option<ResolvedCrew>>,
    arm_crews: &BTreeMap<(String, String), ResolvedArmCrew>,
) -> (StagePlans, ArmTargetMap) {
    let default_keys: BTreeMap<&str, Option<String>> = stage_defaults
        .iter()
        .map(|(id, crew)| (id.as_str(), crew.as_ref().map(ResolvedCrew::canonical_key)))
        .collect();
    let (needs_default, mut stage_arm_keys) =
        collect_incoming_crews(stages, junctions, &default_keys, arm_crews);
    let (plans, key_to_prefix) =
        assign_instance_prefixes(stages, stage_defaults, &needs_default, &mut stage_arm_keys);
    let arm_targets = map_arm_targets(junctions, arm_crews, &key_to_prefix);
    (plans, arm_targets)
}

fn collect_incoming_crews(
    stages: &[StageSpec],
    junctions: &BTreeMap<String, ParsedStageJunction>,
    default_keys: &BTreeMap<&str, Option<String>>,
    arm_crews: &BTreeMap<(String, String), ResolvedArmCrew>,
) -> (BTreeSet<String>, BTreeMap<String, Vec<ResolvedArmCrew>>) {
    let mut needs_default = BTreeSet::from([stages[0].id.clone()]);
    let mut stage_arm_keys: BTreeMap<String, Vec<ResolvedArmCrew>> = BTreeMap::new();
    for edge in stage_edges(stages, junctions) {
        let Some(resolved) = edge
            .from_junction
            .then(|| arm_crews.get(&(edge.from.to_string(), edge.ending.to_string())))
            .flatten()
        else {
            needs_default.insert(edge.to.to_string());
            continue;
        };
        if default_keys[edge.to].as_deref() == Some(resolved.key.as_str()) {
            needs_default.insert(edge.to.to_string());
            continue;
        }
        let list = stage_arm_keys.entry(edge.to.to_string()).or_default();
        if !list.iter().any(|existing| existing.key == resolved.key) {
            list.push(resolved.clone());
        }
    }
    (needs_default, stage_arm_keys)
}

fn assign_instance_prefixes(
    stages: &[StageSpec],
    stage_defaults: &BTreeMap<String, Option<ResolvedCrew>>,
    needs_default: &BTreeSet<String>,
    stage_arm_keys: &mut BTreeMap<String, Vec<ResolvedArmCrew>>,
) -> (StagePlans, ArmTargetMap) {
    let mut plans = BTreeMap::new();
    let mut key_to_prefix = BTreeMap::new();
    for stage in stages {
        let has_default = needs_default.contains(&stage.id);
        let overrides = stage_arm_keys.remove(&stage.id).unwrap_or_default();
        let total = usize::from(has_default) + overrides.len();
        let mut list = Vec::with_capacity(total);
        if has_default {
            list.push(PlannedInstance {
                prefix: stage.id.clone(),
                effective_crew: stage_defaults[&stage.id].clone(),
            });
        }
        for (i, resolved) in overrides.into_iter().enumerate() {
            let prefix = if total > 1 {
                format!("{}_arm{}", stage.id, i + 1)
            } else {
                stage.id.clone()
            };
            key_to_prefix.insert((stage.id.clone(), resolved.key), prefix.clone());
            list.push(PlannedInstance {
                prefix,
                effective_crew: Some(resolved.crew),
            });
        }
        plans.insert(stage.id.clone(), list);
    }
    (plans, key_to_prefix)
}

fn map_arm_targets(
    junctions: &BTreeMap<String, ParsedStageJunction>,
    arm_crews: &BTreeMap<(String, String), ResolvedArmCrew>,
    key_to_prefix: &BTreeMap<(String, String), String>,
) -> BTreeMap<(String, String), String> {
    let mut arm_targets = BTreeMap::new();
    for (stage_id, junction) in junctions {
        for (ending, arm) in &junction.on_ending {
            let ParsedJunctionArm::Stage { stage: target, .. } = arm else {
                continue;
            };
            let prefix = arm_crews
                .get(&(stage_id.clone(), ending.clone()))
                .and_then(|resolved| key_to_prefix.get(&(target.clone(), resolved.key.clone())))
                .cloned()
                .unwrap_or_else(|| target.clone());
            arm_targets.insert((stage_id.clone(), ending.clone()), prefix);
        }
    }
    arm_targets
}

fn compile_planned_instances(
    ctx: &ChainCompileCtx<'_>,
    dir: &Path,
    origin: Origin,
    doc: &ChainRecipeDoc,
    plans: &BTreeMap<String, Vec<PlannedInstance>>,
    stage_overlays: &BTreeMap<String, BTreeMap<String, ResolvedSeatBinding>>,
    stack: &[std::path::PathBuf],
) -> Result<Vec<CompiledInstance>, CompileError> {
    let mut compiled = Vec::new();
    for stage in &doc.stages {
        let stage_dir = resolve_stage_dir(dir, origin, ctx.shelves, &doc.name, stage)?;
        let top_level_sites: BTreeSet<String> = stage_overlays
            .get(&stage.id)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for plan in &plans[&stage.id] {
            let bundle = compile_entry(
                ctx.engine,
                (&stage_dir, ctx.shelves),
                ctx.roots,
                ctx.realm.clone(),
                ctx.capabilities,
                (
                    ctx.workdir,
                    plan.effective_crew
                        .clone()
                        .map(super::super::crew::CrewInput::Resolved),
                ),
                stack,
            )?;
            compiled.push(CompiledInstance {
                stage_id: stage.id.clone(),
                instance_id: plan.prefix.clone(),
                bundle,
                top_level_sites: top_level_sites.clone(),
            });
        }
    }
    Ok(compiled)
}

fn refuse_unmatched_top_crew_instances(
    unmatched: &[String],
    compiled: &[CompiledInstance],
) -> Result<(), CompileError> {
    if unmatched.is_empty() {
        return Ok(());
    }
    let mut known = Vec::new();
    let mut seen_stages = BTreeSet::new();
    for inst in compiled {
        if !seen_stages.insert(inst.stage_id.as_str()) {
            continue;
        }
        for site in inst.bundle.seats.keys() {
            known.push(stage_prefixed(&inst.stage_id, site));
        }
    }
    Err(CrewError::UnknownSeats {
        unknown: unmatched.to_vec(),
        known,
    }
    .into())
}
