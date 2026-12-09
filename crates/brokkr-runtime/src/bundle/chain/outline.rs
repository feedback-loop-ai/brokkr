//! Recipe outline parsing, terminal validation, and compile-time inter-stage
//! joint verification (decision 0136 ruling 8 & ruling 9).

use std::collections::{BTreeMap, BTreeSet};

use brokkr_core::chain::{valid_outline_item, EndingSpec, RecipeOutline};
use brokkr_core::policy::{stage_prefixed, Machine};
use serde_json::Value;

use super::{ChainError, CompiledStage};

/// Validate outline syntax: non-empty, closed item grammar, no duplicate items.
pub(in crate::bundle) fn validate_outline_syntax(
    recipe: &str,
    outline: &RecipeOutline,
) -> Result<(), ChainError> {
    if outline.is_empty() {
        return Err(ChainError::EmptyOutline {
            recipe: recipe.to_string(),
        });
    }
    validate_item_list(recipe, "needs", &outline.needs)?;
    for (ending, spec) in &outline.endings {
        let place = format!("endings.{ending}.outputs");
        validate_item_list(recipe, &place, &spec.outputs)?;
    }
    Ok(())
}

fn validate_item_list(recipe: &str, place: &str, items: &[String]) -> Result<(), ChainError> {
    let mut seen = BTreeSet::new();
    for item in items {
        if !valid_outline_item(item) {
            return Err(ChainError::InvalidOutlineItem {
                recipe: recipe.to_string(),
                place: place.to_string(),
                item: item.clone(),
            });
        }
        if !seen.insert(item.as_str()) {
            return Err(ChainError::DuplicateOutlineItem {
                recipe: recipe.to_string(),
                place: place.to_string(),
                item: item.clone(),
            });
        }
    }
    Ok(())
}

/// Parse and validate an optional `outline` on a standalone recipe against its
/// compiled phase machine.
pub(in crate::bundle) fn resolve_standalone_outline(
    recipe_name: &str,
    document: &Value,
    machine: &Machine,
) -> Result<RecipeOutline, ChainError> {
    let Some(raw) = document.get("outline") else {
        return Ok(RecipeOutline::implicit_for(&machine.terminal));
    };
    let parsed: RecipeOutline =
        serde_json::from_value(raw.clone()).map_err(|error| ChainError::InvalidOutline {
            recipe: recipe_name.to_string(),
            reason: error.to_string(),
        })?;
    validate_outline_syntax(recipe_name, &parsed)?;
    let endings = check_endings_against_terminals(recipe_name, parsed.endings, &machine.terminal)?;
    Ok(RecipeOutline {
        needs: parsed.needs,
        endings,
    })
}

pub(super) fn check_endings_against_terminals(
    recipe: &str,
    mut endings: BTreeMap<String, EndingSpec>,
    terminals: &[String],
) -> Result<BTreeMap<String, EndingSpec>, ChainError> {
    if endings.is_empty() {
        return Ok(RecipeOutline::implicit_for(terminals).endings);
    }
    for ending in endings.keys() {
        if !terminals.iter().any(|t| t == ending) {
            return Err(ChainError::UnknownOutlineEnding {
                recipe: recipe.to_string(),
                ending: ending.clone(),
                terminals: terminals.to_vec(),
            });
        }
    }
    for terminal in terminals {
        if terminal != "stop" && !endings.contains_key(terminal) {
            return Err(ChainError::MissingOutlineEnding {
                recipe: recipe.to_string(),
                terminal: terminal.clone(),
            });
        }
    }
    if terminals.iter().any(|t| t == "stop") {
        endings.entry("stop".to_string()).or_default();
    }
    Ok(endings)
}

/// Verify every adjacent stage joint `stages[i] -> stages[i + 1]` at compile
/// time before flattening: `continue_on` names a real ending of `stages[i]`,
/// and that ending's declared outputs satisfy all of `stages[i + 1].needs`.
pub(in crate::bundle) fn verify_stage_joints(
    chain_name: &str,
    stages: &[CompiledStage],
) -> Result<(), ChainError> {
    for pair in stages.windows(2) {
        let prev = &pair[0];
        let next = &pair[1];
        let ending = prev.continue_on.as_deref().unwrap_or("done");
        let Some(spec) = prev.bundle.outline.endings.get(ending) else {
            let available: Vec<String> = prev
                .bundle
                .outline
                .endings
                .keys()
                .filter(|k| k.as_str() != "stop")
                .cloned()
                .collect();
            return Err(ChainError::UnknownStageEnding {
                chain: chain_name.to_string(),
                stage: prev.id.clone(),
                recipe: prev.recipe.clone(),
                ending: ending.to_string(),
                available,
            });
        };
        let produced: BTreeSet<&str> = spec.outputs.iter().map(String::as_str).collect();
        let missing: Vec<String> = next
            .bundle
            .outline
            .needs
            .iter()
            .filter(|need| !produced.contains(need.as_str()))
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(ChainError::UnsatisfiedStageNeeds(Box::new(
                super::StageJointMismatch {
                    chain: chain_name.to_string(),
                    from_stage: prev.id.clone(),
                    from_ending: ending.to_string(),
                    to_stage: next.id.clone(),
                    missing,
                    produced: spec.outputs.clone(),
                },
            )));
        }
    }
    Ok(())
}

/// Derive a chain's effective outline from its compiled stages and verify any
/// explicit `outline` written on the chain `bundle.json`.
pub(in crate::bundle) fn resolve_chain_outline(
    chain_name: &str,
    declared: Option<RecipeOutline>,
    stages: &[CompiledStage],
    flat_machine: &Machine,
) -> Result<RecipeOutline, ChainError> {
    let derived = derive_chain_outline(stages, flat_machine);
    check_explicit_chain_outline(chain_name, declared, &stages[0].id, derived, flat_machine)
}

/// Validate an optional explicit chain `outline` against a derived outline and
/// flattened phase machine (shared by linear chains and junction DAGs).
pub(super) fn check_explicit_chain_outline(
    chain_name: &str,
    declared: Option<RecipeOutline>,
    first_stage: &str,
    derived: RecipeOutline,
    flat_machine: &Machine,
) -> Result<RecipeOutline, ChainError> {
    let Some(declared) = declared else {
        return Ok(derived);
    };
    validate_outline_syntax(chain_name, &declared)?;
    let declared_needs: BTreeSet<&str> = declared.needs.iter().map(String::as_str).collect();
    let missing_needs: Vec<String> = derived
        .needs
        .iter()
        .filter(|need| !declared_needs.contains(need.as_str()))
        .cloned()
        .collect();
    if !missing_needs.is_empty() {
        return Err(ChainError::UnsatisfiedChainNeeds {
            chain: chain_name.to_string(),
            first_stage: first_stage.to_string(),
            missing: missing_needs,
        });
    }
    if declared.endings.is_empty() {
        return Ok(RecipeOutline {
            needs: declared.needs,
            endings: derived.endings,
        });
    }
    let checked =
        check_endings_against_terminals(chain_name, declared.endings, &flat_machine.terminal)?;
    verify_declared_outputs(chain_name, &checked, &derived.endings)?;
    Ok(RecipeOutline {
        needs: declared.needs,
        endings: checked,
    })
}

fn verify_declared_outputs(
    chain_name: &str,
    checked: &BTreeMap<String, EndingSpec>,
    derived_endings: &BTreeMap<String, EndingSpec>,
) -> Result<(), ChainError> {
    for (ending, spec) in checked {
        let available = derived_endings
            .get(ending)
            .map(|s| s.outputs.as_slice())
            .unwrap_or(&[]);
        let avail_set: BTreeSet<&str> = available.iter().map(String::as_str).collect();
        for output in &spec.outputs {
            if !avail_set.contains(output.as_str()) {
                return Err(ChainError::UndeclaredChainOutput {
                    chain: chain_name.to_string(),
                    ending: ending.clone(),
                    output: output.clone(),
                    produced: available.to_vec(),
                });
            }
        }
    }
    Ok(())
}

fn derive_chain_outline(stages: &[CompiledStage], flat_machine: &Machine) -> RecipeOutline {
    let needs = stages[0].bundle.outline.needs.clone();
    let mut endings = BTreeMap::new();
    let last_idx = stages.len() - 1;
    let mut prefix_outputs: Vec<Vec<String>> = Vec::with_capacity(stages.len());
    let mut acc: Vec<String> = Vec::new();
    for (idx, stage) in stages.iter().enumerate() {
        prefix_outputs.push(acc.clone());
        if idx < last_idx {
            let cont = stage.continue_on.as_deref().unwrap_or("done");
            extend_unique(&mut acc, &stage.bundle.outline.endings[cont].outputs);
        }
    }
    for term in &flat_machine.terminal {
        if term == "stop" {
            endings.insert("stop".to_string(), EndingSpec::default());
            continue;
        }
        let outputs = outputs_for_terminal(term, stages, &prefix_outputs);
        endings.insert(term.clone(), EndingSpec { outputs });
    }
    RecipeOutline { needs, endings }
}

fn outputs_for_terminal(
    term: &str,
    stages: &[CompiledStage],
    prefix_outputs: &[Vec<String>],
) -> Vec<String> {
    let last_idx = stages.len() - 1;
    for (idx, stage) in stages.iter().enumerate().take(last_idx) {
        for (ending, spec) in &stage.bundle.outline.endings {
            if ending != "stop"
                && stage.continue_on.as_deref() != Some(ending.as_str())
                && stage_prefixed(&stage.id, ending) == term
            {
                let mut out = prefix_outputs[idx].clone();
                extend_unique(&mut out, &spec.outputs);
                return out;
            }
        }
    }
    let mut out = prefix_outputs[last_idx].clone();
    extend_unique(
        &mut out,
        &stages[last_idx].bundle.outline.endings[term].outputs,
    );
    out
}

pub(super) fn extend_unique(target: &mut Vec<String>, items: &[String]) {
    for item in items {
        if !target.contains(item) {
            target.push(item.clone());
        }
    }
}
