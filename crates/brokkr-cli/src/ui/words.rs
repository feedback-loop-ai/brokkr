//! Typed model words and the console's CSS mappings.

use std::collections::BTreeMap;

use brokkr_view::transcript::Role;
use brokkr_view::{NodeState, Standing, StatusClass};
use serde::Serialize;

#[derive(Serialize)]
struct Palette {
    active: NodeState,
    assistant: Role,
    waiting: &'static str,
    running: StatusClass,
    badges: BTreeMap<&'static str, &'static str>,
    visited_phase: &'static str,
    default_phase: &'static str,
    phases: BTreeMap<&'static str, &'static str>,
    nodes: BTreeMap<&'static str, &'static str>,
}

pub(super) fn palette() -> String {
    use NodeState::{Active, Failed, Finished, Indeterminate, Unknown};
    use StatusClass::{AwaitingOperator, Completed, Neutral, Running, Stopped};
    serde_json::to_string(&Palette {
        active: Active,
        assistant: Role::Assistant,
        waiting: Standing::Waiting.label(),
        running: Running,
        badges: [Neutral, Running, Completed, Stopped, AwaitingOperator]
            .into_iter()
            .map(|class| (class.as_str(), class.as_str()))
            .collect(),
        visited_phase: "on-visited",
        default_phase: node_class(Finished),
        phases: [(Stopped, Failed), (AwaitingOperator, Indeterminate)]
            .into_iter()
            .map(|(class, state)| (class.as_str(), node_class(state)))
            .collect(),
        nodes: [Failed, Indeterminate, Unknown, Active, Finished]
            .into_iter()
            .map(|state| (state.as_str(), node_class(state)))
            .collect(),
    })
    .expect("static words serialize")
}

fn node_class(state: NodeState) -> &'static str {
    match state {
        NodeState::Failed => "on-halt",
        NodeState::Indeterminate => "on-park",
        NodeState::Unknown | NodeState::Active => "in-active",
        NodeState::Finished => "on-phosphor",
    }
}
