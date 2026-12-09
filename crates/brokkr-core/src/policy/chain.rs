//! Pure phase-machine flattening for ordered recipe chains and junction DAGs
//! (decision 0136, Slices 2 and 3).

use std::collections::BTreeMap;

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
        let mut machine =
            working_machine(stages.iter().map(|stage| (stage.stage_id, stage.machine)));
        collect_terminals(stages, &mut machine.phases, &mut machine.terminal)?;

        for (idx, stage) in stages.iter().enumerate() {
            let next_stage_entry = stages
                .get(idx + 1)
                .map(|next| stage_prefixed(next.stage_id, &next.machine.initial));
            for rule in &stage.machine.rules {
                machine.rules.push(rewrite_rule(stage.stage_id, rule, |n| {
                    rewrite_next(stage, next_stage_entry.as_deref(), n)
                }));
            }
        }

        finalize_composed(machine)
    }

    /// Flatten two or more stage instances connected by a closed junction
    /// routing table into one deterministic chain machine and validate it
    /// under decision 0050 (decision 0136, Slice 3).
    pub fn compose_junction_chain(
        stages: &[JunctionStageMachine<'_>],
    ) -> Result<Machine, PolicyError> {
        let stage_entries = validate_junction_routes(stages)?;
        let mut machine =
            working_machine(stages.iter().map(|stage| (stage.stage_id, stage.machine)));
        collect_junction_terminals(stages, &mut machine.phases, &mut machine.terminal)?;

        for stage in stages {
            for rule in &stage.machine.rules {
                machine
                    .rules
                    .push(rewrite_rule(stage.stage_id, rule, |next| {
                        rewrite_junction_next(stage, &stage_entries, next)
                    }));
            }
        }

        finalize_composed(machine)
    }
}

/// Closed destination for one non-`stop` ending of a stage instance in a
/// junction chain (decision 0136, Slice 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageEndingRoute<'a> {
    /// Route to the initial phase of the target stage instance (`stage_id`).
    Stage(&'a str),
    /// Conclude the chain on the named non-`stop` terminal phase.
    Terminal(&'a str),
}

/// One compiled stage instance's phase machine and its closed ending routes
/// (decision 0136, Slice 3).
pub struct JunctionStageMachine<'a> {
    pub stage_id: &'a str,
    pub machine: &'a Machine,
    /// Total mapping from each non-`stop` terminal of `machine` to its target.
    pub routes: BTreeMap<&'a str, StageEndingRoute<'a>>,
}

fn working_machine<'a>(mut stages: impl Iterator<Item = (&'a str, &'a Machine)>) -> Machine {
    let (first_id, first) = stages
        .next()
        .expect("composition requires at least two stages");
    let mut machine = Machine {
        phases: Vec::new(),
        initial: stage_prefixed(first_id, &first.initial),
        terminal: Vec::new(),
        shippable_from: Vec::new(),
        rules: Vec::new(),
    };
    for (stage_id, stage) in std::iter::once((first_id, first)).chain(stages) {
        machine.phases.extend(
            stage
                .phases
                .iter()
                .filter(|phase| !stage.terminal.contains(phase))
                .map(|phase| stage_prefixed(stage_id, phase)),
        );
        machine.shippable_from.extend(
            stage
                .shippable_from
                .iter()
                .map(|phase| stage_prefixed(stage_id, phase)),
        );
    }
    machine
}

fn rewrite_rule(stage_id: &str, rule: &Rule, map_next: impl FnOnce(&str) -> String) -> Rule {
    Rule {
        id: stage_prefixed(stage_id, &rule.id),
        from: stage_prefixed(stage_id, &rule.from),
        result: rule.result.clone(),
        next: rule.next.as_deref().map(map_next),
        severity: rule.severity.clone(),
        reason: rule.reason.clone(),
        requires_artifacts: rule.requires_artifacts.clone(),
        when: rule
            .when
            .iter()
            .map(|c| rewrite_condition(stage_id, c))
            .collect(),
    }
}

fn finalize_composed(machine: Machine) -> Result<Machine, PolicyError> {
    let has_park = machine.rules.iter().any(|r| r.next.is_none());
    machine.refuse_findings(has_park)?;
    machine.refuse_unruled()?;
    Ok(machine)
}

fn validate_junction_routes<'a>(
    stages: &'a [JunctionStageMachine<'a>],
) -> Result<BTreeMap<&'a str, String>, PolicyError> {
    if stages.len() < 2 {
        return Err(Malformed::ChainTooFewStages {
            count: stages.len(),
        }
        .into());
    }
    let mut stage_entries = BTreeMap::new();
    for stage in stages {
        let entry = stage_prefixed(stage.stage_id, &stage.machine.initial);
        if stage_entries.insert(stage.stage_id, entry).is_some() {
            return Err(Malformed::ChainDuplicateStageId {
                stage: stage.stage_id.to_string(),
            }
            .into());
        }
    }
    for stage in stages {
        validate_one_stage_routes(stage, &stage_entries)?;
    }
    refuse_route_cycles(stages)?;
    Ok(stage_entries)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitState {
    Visiting,
    Visited,
}

/// Traverse a directed graph from `roots` using an explicit iterative DFS
/// stack (constant native call stack depth), returning visited nodes in
/// topological order or the first detected cycle (`[a, b, ..., a]`).
pub fn dag_topo_order(
    roots: &[&str],
    edges: &BTreeMap<&str, Vec<&str>>,
) -> Result<Vec<String>, Vec<String>> {
    let mut state: BTreeMap<&str, VisitState> = BTreeMap::new();
    let mut path: Vec<&str> = Vec::new();
    let mut frames: Vec<(&str, usize)> = Vec::new();
    let mut post_order = Vec::with_capacity(edges.len());
    for &root in roots {
        if state.contains_key(root) {
            continue;
        }
        state.insert(root, VisitState::Visiting);
        path.push(root);
        frames.push((root, 0));
        while let Some((node, idx)) = frames.last_mut() {
            let cur = *node;
            let next_edge = edges.get(cur).and_then(|ns| ns.get(*idx)).copied();
            if let Some(next) = next_edge {
                *idx += 1;
                match state.get(next).copied() {
                    Some(VisitState::Visiting) => {
                        let start = path
                            .iter()
                            .position(|&p| p == next)
                            .expect("visiting node is on active DFS path");
                        let mut cycle: Vec<String> =
                            path[start..].iter().map(|&n| n.to_string()).collect();
                        cycle.push(next.to_string());
                        return Err(cycle);
                    }
                    Some(VisitState::Visited) => {}
                    None => {
                        state.insert(next, VisitState::Visiting);
                        path.push(next);
                        frames.push((next, 0));
                    }
                }
            } else {
                frames.pop();
                path.pop();
                state.insert(cur, VisitState::Visited);
                post_order.push(cur.to_string());
            }
        }
    }
    post_order.reverse();
    Ok(post_order)
}

fn refuse_route_cycles(stages: &[JunctionStageMachine<'_>]) -> Result<(), PolicyError> {
    let mut edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for stage in stages {
        let out = edges.entry(stage.stage_id).or_default();
        for route in stage.routes.values() {
            if let StageEndingRoute::Stage(target) = route {
                if !out.contains(target) {
                    out.push(target);
                }
            }
        }
    }
    let roots: Vec<&str> = stages.iter().map(|s| s.stage_id).collect();
    dag_topo_order(&roots, &edges).map_err(|cycle| Malformed::ChainRouteCycle {
        cycle: cycle.join(" -> "),
    })?;
    Ok(())
}

fn validate_one_stage_routes(
    stage: &JunctionStageMachine<'_>,
    stage_entries: &BTreeMap<&str, String>,
) -> Result<(), PolicyError> {
    for (&ending, route) in &stage.routes {
        if ending == "stop" || !stage.machine.terminal.iter().any(|t| t == ending) {
            return Err(Malformed::ChainUnknownEndingRoute {
                stage: stage.stage_id.to_string(),
                ending: ending.to_string(),
            }
            .into());
        }
        validate_route_target(stage.stage_id, ending, route, stage_entries)?;
    }
    for term in &stage.machine.terminal {
        if term != "stop" && !stage.routes.contains_key(term.as_str()) {
            return Err(Malformed::ChainMissingEndingRoute {
                stage: stage.stage_id.to_string(),
                ending: term.clone(),
            }
            .into());
        }
    }
    Ok(())
}

fn validate_route_target(
    stage_id: &str,
    ending: &str,
    route: &StageEndingRoute<'_>,
    stage_entries: &BTreeMap<&str, String>,
) -> Result<(), PolicyError> {
    match route {
        StageEndingRoute::Stage(target) if *target == stage_id => {
            Err(Malformed::ChainRouteSelfLoop {
                stage: stage_id.to_string(),
                ending: ending.to_string(),
            }
            .into())
        }
        StageEndingRoute::Stage(target) if !stage_entries.contains_key(target) => {
            Err(Malformed::ChainUnknownRouteTarget {
                stage: stage_id.to_string(),
                ending: ending.to_string(),
                target: (*target).to_string(),
            }
            .into())
        }
        StageEndingRoute::Terminal("stop") => Err(Malformed::ChainRouteToStop {
            stage: stage_id.to_string(),
            ending: ending.to_string(),
        }
        .into()),
        StageEndingRoute::Stage(_) | StageEndingRoute::Terminal(_) => Ok(()),
    }
}

fn collect_junction_terminals(
    stages: &[JunctionStageMachine<'_>],
    phases: &mut Vec<String>,
    terminal: &mut Vec<String>,
) -> Result<(), PolicyError> {
    let mut saw_stop = false;
    for stage in stages {
        for term in &stage.machine.terminal {
            if term == "stop" {
                saw_stop = true;
                continue;
            }
            if let StageEndingRoute::Terminal(mapped) = stage.routes[term.as_str()] {
                if terminal.iter().any(|t| t == mapped) {
                    continue;
                }
                if phases.iter().any(|p| p == mapped) {
                    return Err(Malformed::ChainTerminalCollision {
                        terminal: mapped.to_string(),
                    }
                    .into());
                }
                terminal.push(mapped.to_string());
                phases.push(mapped.to_string());
            }
        }
    }
    if saw_stop {
        terminal.push("stop".to_string());
        phases.push("stop".to_string());
    }
    Ok(())
}

fn rewrite_junction_next(
    stage: &JunctionStageMachine<'_>,
    stage_entries: &BTreeMap<&str, String>,
    next: &str,
) -> String {
    if next == "stop" && stage.machine.terminal.iter().any(|t| t == "stop") {
        return "stop".to_string();
    }
    match stage.routes.get(next) {
        Some(StageEndingRoute::Stage(target)) => stage_entries[target].clone(),
        Some(StageEndingRoute::Terminal(term)) => (*term).to_string(),
        None => stage_prefixed(stage.stage_id, next),
    }
}

#[cfg(test)]
mod tests;
