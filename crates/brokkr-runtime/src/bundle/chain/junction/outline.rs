//! Compile-time outline verification and DAG must-analysis outline derivation
//! for junction chains (decision 0136, Slice 3).

use std::collections::{BTreeMap, BTreeSet};

use brokkr_core::chain::{EndingSpec, RecipeOutline};
use brokkr_core::policy::Machine;

use super::{
    classify_non_junction_ending, stage_edges, CompiledInstance, NonJunctionEnding,
    ParsedJunctionArm, ParsedStageJunction,
};
use crate::bundle::chain::outline::{check_explicit_chain_outline, extend_unique};
use crate::bundle::chain::{ChainError, StageJointMismatch, StageSpec};

pub(super) fn stage_outline<'a>(
    compiled: &'a [CompiledInstance],
    stage_id: &str,
) -> &'a RecipeOutline {
    &compiled
        .iter()
        .find(|inst| inst.stage_id == stage_id)
        .expect("every declared stage has at least one compiled instance")
        .bundle
        .outline
}

/// Verify total ending coverage on every junction stage and `needs`/`outputs`
/// compatibility on every reachable inter-stage edge (junction arms and
/// explicit `continue_on` steps).
pub(super) fn verify_junction_outlines(
    chain_name: &str,
    stages: &[StageSpec],
    junctions: &BTreeMap<String, ParsedStageJunction>,
    compiled: &[CompiledInstance],
) -> Result<(), ChainError> {
    for (idx, stage) in stages.iter().enumerate() {
        let from_outline = stage_outline(compiled, &stage.id);
        if let Some(junction) = junctions.get(&stage.id) {
            verify_stage_junction_endings(chain_name, stage, junction, from_outline)?;
            verify_junction_arm_needs(chain_name, &stage.id, junction, from_outline, compiled)?;
        } else if let Some(cont) = stage.continue_on.as_deref() {
            verify_linear_step_needs(
                chain_name,
                stage,
                cont,
                &stages[idx + 1],
                from_outline,
                compiled,
            )?;
        }
    }
    Ok(())
}

fn verify_junction_arm_needs(
    chain_name: &str,
    from_stage: &str,
    junction: &ParsedStageJunction,
    from_outline: &RecipeOutline,
    compiled: &[CompiledInstance],
) -> Result<(), ChainError> {
    for (ending, arm) in &junction.on_ending {
        if let ParsedJunctionArm::Stage { stage: target, .. } = arm {
            let to_outline = stage_outline(compiled, target);
            check_edge_needs(
                chain_name,
                from_stage,
                ending,
                &from_outline.endings[ending].outputs,
                target,
                &to_outline.needs,
            )?;
        }
    }
    Ok(())
}

fn verify_linear_step_needs(
    chain_name: &str,
    stage: &StageSpec,
    cont: &str,
    next: &StageSpec,
    from_outline: &RecipeOutline,
    compiled: &[CompiledInstance],
) -> Result<(), ChainError> {
    let Some(spec) = from_outline.endings.get(cont) else {
        return Err(ChainError::UnknownStageEnding {
            chain: chain_name.to_string(),
            stage: stage.id.clone(),
            recipe: stage.recipe.clone(),
            ending: cont.to_string(),
            available: non_stop_endings(from_outline),
        });
    };
    let to_outline = stage_outline(compiled, &next.id);
    check_edge_needs(
        chain_name,
        &stage.id,
        cont,
        &spec.outputs,
        &next.id,
        &to_outline.needs,
    )
}

fn verify_stage_junction_endings(
    chain_name: &str,
    stage: &StageSpec,
    junction: &ParsedStageJunction,
    outline: &RecipeOutline,
) -> Result<(), ChainError> {
    for ending in junction.on_ending.keys() {
        if !outline.endings.contains_key(ending) {
            return Err(ChainError::UnknownJunctionEnding {
                chain: chain_name.to_string(),
                stage: stage.id.clone(),
                recipe: stage.recipe.clone(),
                ending: ending.clone(),
                available: non_stop_endings(outline),
            });
        }
    }
    for ending in outline.endings.keys() {
        if ending != "stop" && !junction.on_ending.contains_key(ending) {
            return Err(ChainError::MissingJunctionEnding {
                chain: chain_name.to_string(),
                stage: stage.id.clone(),
                recipe: stage.recipe.clone(),
                ending: ending.clone(),
            });
        }
    }
    Ok(())
}

fn non_stop_endings(outline: &RecipeOutline) -> Vec<String> {
    outline
        .endings
        .keys()
        .filter(|k| k.as_str() != "stop")
        .cloned()
        .collect()
}

fn check_edge_needs(
    chain_name: &str,
    from_stage: &str,
    from_ending: &str,
    produced: &[String],
    to_stage: &str,
    needs: &[String],
) -> Result<(), ChainError> {
    let produced_set: BTreeSet<&str> = produced.iter().map(String::as_str).collect();
    let missing: Vec<String> = needs
        .iter()
        .filter(|need| !produced_set.contains(need.as_str()))
        .cloned()
        .collect();
    if !missing.is_empty() {
        return Err(ChainError::UnsatisfiedStageNeeds(Box::new(
            StageJointMismatch {
                chain: chain_name.to_string(),
                from_stage: from_stage.to_string(),
                from_ending: from_ending.to_string(),
                to_stage: to_stage.to_string(),
                missing,
                produced: produced.to_vec(),
            },
        )));
    }
    Ok(())
}

/// Derive a junction DAG's effective outline via exact topological must-analysis
/// and validate any explicit `outline` declared on the chain `bundle.json`.
pub(super) fn resolve_junction_chain_outline(
    chain_name: &str,
    declared: Option<RecipeOutline>,
    stages: &[StageSpec],
    junctions: &BTreeMap<String, ParsedStageJunction>,
    topo_order: &[String],
    compiled: &[CompiledInstance],
    flat_machine: &Machine,
) -> Result<RecipeOutline, ChainError> {
    let derived = derive_junction_chain_outline(
        chain_name,
        stages,
        junctions,
        topo_order,
        compiled,
        flat_machine,
    )?;
    check_explicit_chain_outline(chain_name, declared, &stages[0].id, derived, flat_machine)
}

pub(super) fn derive_junction_chain_outline(
    chain_name: &str,
    stages: &[StageSpec],
    junctions: &BTreeMap<String, ParsedStageJunction>,
    topo_order: &[String],
    compiled: &[CompiledInstance],
    flat_machine: &Machine,
) -> Result<RecipeOutline, ChainError> {
    let incoming_stage_edges = collect_stage_incoming_edges(stages, junctions);
    let mut guaranteed_in: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for stage_id in topo_order {
        let Some(edges) = incoming_stage_edges.get(stage_id.as_str()) else {
            guaranteed_in.insert(stage_id.as_str(), Vec::new());
            continue;
        };
        let sets: Vec<Vec<String>> = edges
            .iter()
            .map(|&(from_id, ending)| {
                let mut acc = guaranteed_in[from_id].clone();
                extend_unique(
                    &mut acc,
                    &stage_outline(compiled, from_id).endings[ending].outputs,
                );
                acc
            })
            .collect();
        guaranteed_in.insert(stage_id.as_str(), intersect_output_lists(&sets));
    }

    let term_edges = collect_terminal_edges(stages, junctions, compiled);
    let mut endings = BTreeMap::new();
    for term in &flat_machine.terminal {
        if term == "stop" {
            endings.insert("stop".to_string(), EndingSpec::default());
            continue;
        }
        let Some(edges) = term_edges.get(term.as_str()) else {
            return Err(ChainError::MissingOutlineEnding {
                recipe: chain_name.to_string(),
                terminal: term.clone(),
            });
        };
        let sets: Vec<Vec<String>> = edges
            .iter()
            .map(|(from_id, ending)| {
                let mut acc = guaranteed_in[from_id.as_str()].clone();
                extend_unique(
                    &mut acc,
                    &stage_outline(compiled, from_id).endings[ending].outputs,
                );
                acc
            })
            .collect();
        endings.insert(
            term.clone(),
            EndingSpec {
                outputs: intersect_output_lists(&sets),
            },
        );
    }

    Ok(RecipeOutline {
        needs: stage_outline(compiled, &stages[0].id).needs.clone(),
        endings,
    })
}

fn collect_stage_incoming_edges<'a>(
    stages: &'a [StageSpec],
    junctions: &'a BTreeMap<String, ParsedStageJunction>,
) -> BTreeMap<&'a str, Vec<(&'a str, &'a str)>> {
    let mut incoming: BTreeMap<&'a str, Vec<(&'a str, &'a str)>> = BTreeMap::new();
    for edge in stage_edges(stages, junctions) {
        incoming
            .entry(edge.to)
            .or_default()
            .push((edge.from, edge.ending));
    }
    incoming
}

fn collect_terminal_edges(
    stages: &[StageSpec],
    junctions: &BTreeMap<String, ParsedStageJunction>,
    compiled: &[CompiledInstance],
) -> BTreeMap<String, Vec<(String, String)>> {
    let mut by_term: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let last_idx = stages.len() - 1;
    for (idx, stage) in stages.iter().enumerate() {
        if let Some(junction) = junctions.get(&stage.id) {
            for (ending, arm) in &junction.on_ending {
                if let ParsedJunctionArm::End { terminal } = arm {
                    by_term
                        .entry(terminal.clone())
                        .or_default()
                        .push((stage.id.clone(), ending.clone()));
                }
            }
            continue;
        }
        collect_non_junction_terminal_edges(idx < last_idx, stage, compiled, &mut by_term);
    }
    by_term
}

fn collect_non_junction_terminal_edges(
    is_non_final: bool,
    stage: &StageSpec,
    compiled: &[CompiledInstance],
    by_term: &mut BTreeMap<String, Vec<(String, String)>>,
) {
    let outline = stage_outline(compiled, &stage.id);
    for ending in outline.endings.keys() {
        if ending == "stop" {
            continue;
        }
        if let NonJunctionEnding::ChainTerminal(chain_term) =
            classify_non_junction_ending(is_non_final, stage, ending)
        {
            by_term
                .entry(chain_term)
                .or_default()
                .push((stage.id.clone(), ending.clone()));
        }
    }
}

fn intersect_output_lists(sets: &[Vec<String>]) -> Vec<String> {
    let (first, rest) = sets
        .split_first()
        .expect("every reachable stage or terminal has at least one incoming edge");
    first
        .iter()
        .filter(|item| rest.iter().all(|other| other.contains(item)))
        .cloned()
        .collect()
}
