//! Pure phase-machine flattening for ordered recipe chains (decision 0136,
//! Slice 2).

use super::{Condition, Machine, Malformed, PolicyError, Rule, VISIT_PREFIX};

/// Separator between a stage identifier (`^[a-z][a-z0-9-]*$`) and a
/// stage-local phase or rule name in a flattened chain bundle.
pub const STAGE_SEPARATOR: &str = "__";

/// One compiled stage's phase machine and its continuation ending into the
/// successor stage.
pub struct ChainStageMachine<'a> {
    pub stage_id: &'a str,
    pub machine: &'a Machine,
    /// Non-`stop` ending that advances to the next stage's initial phase
    /// (`Some` for every non-final stage, `None` for the final stage).
    pub continue_on: Option<&'a str>,
}

/// Namespace `name` under `stage_id`.
pub fn stage_prefixed(stage_id: &str, name: &str) -> String {
    format!("{stage_id}{STAGE_SEPARATOR}{name}")
}

fn rewrite_condition(stage_id: &str, condition: &Condition) -> Condition {
    match condition {
        Condition::CounterGte { name, threshold } if name.starts_with(VISIT_PREFIX) => {
            let local_phase = &name[VISIT_PREFIX.len()..];
            Condition::CounterGte {
                name: format!("{VISIT_PREFIX}{}", stage_prefixed(stage_id, local_phase)),
                threshold: *threshold,
            }
        }
        other => other.clone(),
    }
}

fn rewrite_next(
    stage: &ChainStageMachine<'_>,
    next_stage_entry: Option<&str>,
    next: &str,
) -> String {
    if next == "stop" {
        return "stop".to_string();
    }
    if let Some(entry) = next_stage_entry {
        if stage.continue_on == Some(next) {
            return entry.to_string();
        }
        return stage_prefixed(stage.stage_id, next);
    }
    if stage.machine.terminal.iter().any(|t| t == next) {
        return next.to_string();
    }
    stage_prefixed(stage.stage_id, next)
}

fn collect_terminals(
    stages: &[ChainStageMachine<'_>],
    phases: &mut Vec<String>,
    terminal: &mut Vec<String>,
) -> Result<(), PolicyError> {
    let last_idx = stages.len() - 1;
    let mut saw_stop = false;
    for (idx, stage) in stages.iter().enumerate() {
        for term in &stage.machine.terminal {
            if term == "stop" {
                saw_stop = true;
                continue;
            }
            let mapped = if idx < last_idx {
                if stage.continue_on == Some(term.as_str()) {
                    continue;
                }
                stage_prefixed(stage.stage_id, term)
            } else {
                term.clone()
            };
            if terminal.contains(&mapped) || phases.contains(&mapped) {
                return Err(Malformed::ChainTerminalCollision { terminal: mapped }.into());
            }
            terminal.push(mapped.clone());
            phases.push(mapped);
        }
    }
    if saw_stop {
        terminal.push("stop".to_string());
        phases.push("stop".to_string());
    }
    Ok(())
}

impl Machine {
    /// Flatten two or more stage phase machines into one deterministic chain
    /// machine and validate it under decision 0050.
    pub fn compose_chain(stages: &[ChainStageMachine<'_>]) -> Result<Machine, PolicyError> {
        if stages.len() < 2 {
            return Err(Malformed::ChainTooFewStages {
                count: stages.len(),
            }
            .into());
        }
        let mut phases = Vec::new();
        let mut terminal = Vec::new();
        let mut shippable_from = Vec::new();
        let mut rules = Vec::new();

        for stage in stages {
            for phase in &stage.machine.phases {
                if !stage.machine.terminal.contains(phase) {
                    phases.push(stage_prefixed(stage.stage_id, phase));
                }
            }
            for phase in &stage.machine.shippable_from {
                shippable_from.push(stage_prefixed(stage.stage_id, phase));
            }
        }
        collect_terminals(stages, &mut phases, &mut terminal)?;

        for (idx, stage) in stages.iter().enumerate() {
            let next_stage_entry = stages
                .get(idx + 1)
                .map(|next| stage_prefixed(next.stage_id, &next.machine.initial));
            for rule in &stage.machine.rules {
                rules.push(Rule {
                    id: stage_prefixed(stage.stage_id, &rule.id),
                    from: stage_prefixed(stage.stage_id, &rule.from),
                    result: rule.result.clone(),
                    next: rule
                        .next
                        .as_deref()
                        .map(|n| rewrite_next(stage, next_stage_entry.as_deref(), n)),
                    severity: rule.severity.clone(),
                    reason: rule.reason.clone(),
                    requires_artifacts: rule.requires_artifacts.clone(),
                    when: rule
                        .when
                        .iter()
                        .map(|c| rewrite_condition(stage.stage_id, c))
                        .collect(),
                });
            }
        }

        let initial = stage_prefixed(stages[0].stage_id, &stages[0].machine.initial);
        let machine = Machine {
            phases,
            initial,
            terminal,
            shippable_from,
            rules,
        };
        let has_park = machine.rules.iter().any(|r| r.next.is_none());
        machine.refuse_findings(has_park)?;
        machine.refuse_unruled()?;
        Ok(machine)
    }
}

#[cfg(test)]
mod tests;
