use serde_json::{json, Map, Value};

use super::*;
use crate::policy::{Outcome, TABLE_SCHEMA_V2};

fn stage_machine(extra_terminals: &[&str], extra_rules: Vec<Value>) -> Machine {
    let mut phases = vec!["work", "review", "done"];
    let mut terminal = vec!["done"];
    for t in extra_terminals {
        phases.push(t);
        terminal.push(t);
    }
    phases.push("stop");
    terminal.push("stop");
    let mut rules = vec![
        json!({"id": "W-OK", "from": "work", "result": "complete", "next": "review", "reason": "review"}),
        json!({"id": "R-CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "done"}),
    ];
    rules.extend(extra_rules);
    Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": phases,
        "initial": "work",
        "terminal": terminal,
        "rules": rules,
    }))
    .expect("valid stage machine")
}

fn stage_machine_with_visits() -> Machine {
    stage_machine(
        &[],
        vec![
            json!({"id": "R-CAP", "from": "review", "result": "residual", "when": {"visits_work_gte": 2}, "next": "stop", "severity": "hard", "reason": "cap"}),
            json!({"id": "R-BACK", "from": "review", "result": "residual", "next": "work", "reason": "retry"}),
        ],
    )
}

fn stage_machine_with_escalate() -> Machine {
    stage_machine(
        &["escalate"],
        vec![
            json!({"id": "R-ESC", "from": "review", "result": "residual", "next": "escalate", "reason": "escalate"}),
            json!({"id": "R-FAIL", "from": "review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}),
        ],
    )
}

#[test]
fn compose_chain_rewrites_visit_predicates_and_stage_transitions() {
    let s1 = stage_machine_with_visits();
    let s2 = stage_machine_with_visits();
    let flat = Machine::compose_chain(&[
        ChainStageMachine {
            stage_id: "plan",
            machine: &s1,
            continue_on: Some("done"),
        },
        ChainStageMachine {
            stage_id: "build",
            machine: &s2,
            continue_on: None,
        },
    ])
    .expect("chain machine composes cleanly");

    let out = flat.evaluate("plan__review", "clean", &Map::new());
    assert!(matches!(out, Outcome::Ruling { ref next_phase, .. } if next_phase == "build__work"));

    let mut inputs = Map::new();
    inputs.insert("visits_plan__work".into(), json!(2));
    let capped = flat.evaluate("plan__review", "residual", &inputs);
    assert!(matches!(
        capped,
        Outcome::Ruling { ref next_phase, ref rule_id, .. }
            if next_phase == "stop" && rule_id == "plan__R-CAP"
    ));
}

#[test]
fn compose_chain_refuses_empty_and_single_stage_slices() {
    let empty_err = Machine::compose_chain(&[]).expect_err("empty chain must refuse");
    assert_eq!(
        empty_err,
        PolicyError::Malformed(Malformed::ChainTooFewStages { count: 0 })
    );
    assert_eq!(
        empty_err.to_string(),
        "malformed phase machine table: ordered chain requires at least 2 stages, got 0"
    );

    let one = stage_machine_with_visits();
    let single_err = Machine::compose_chain(&[ChainStageMachine {
        stage_id: "only",
        machine: &one,
        continue_on: None,
    }])
    .expect_err("single-stage chain must refuse");
    assert_eq!(
        single_err,
        PolicyError::Malformed(Malformed::ChainTooFewStages { count: 1 })
    );
    assert_eq!(
        single_err.to_string(),
        "malformed phase machine table: ordered chain requires at least 2 stages, got 1"
    );
}

#[test]
fn compose_chain_refuses_colliding_uncontinued_terminal_names() {
    let s1 = stage_machine_with_escalate();
    let s2 = stage_machine_with_visits();
    let inner = Machine::compose_chain(&[
        ChainStageMachine {
            stage_id: "x",
            machine: &s1,
            continue_on: Some("done"),
        },
        ChainStageMachine {
            stage_id: "y",
            machine: &s2,
            continue_on: None,
        },
    ])
    .expect("inner chain composes");
    assert!(inner.terminal.contains(&"x__escalate".to_string()));

    let err = Machine::compose_chain(&[
        ChainStageMachine {
            stage_id: "x",
            machine: &s1,
            continue_on: Some("done"),
        },
        ChainStageMachine {
            stage_id: "z",
            machine: &inner,
            continue_on: None,
        },
    ])
    .expect_err("colliding terminal x__escalate must refuse");
    assert_eq!(
        err,
        PolicyError::Malformed(Malformed::ChainTerminalCollision {
            terminal: "x__escalate".into()
        })
    );
    assert_eq!(
        err.to_string(),
        "malformed phase machine table: chain terminal 'x__escalate' collides across stages"
    );
}

#[test]
fn compose_chain_preserves_non_visit_conditions_shippable_from_and_handles_no_stop_and_phase_collision(
) {
    let s1 = Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": ["work", "review", "done"],
        "initial": "work",
        "terminal": ["done"],
        "shippable_from": ["review"],
        "rules": [
            {"id": "W-OK", "from": "work", "result": "complete", "next": "review", "reason": "review"},
            {"id": "R-FLAG", "from": "review", "result": "residual", "when": {"has_security_residual": true, "consecutive_failures_gte": 2}, "next": "work", "reason": "fix"},
            {"id": "R-OK", "from": "review", "result": "residual", "next": "done", "reason": "done"}
        ]
    }))
    .unwrap();
    let s2 = Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": ["build", "done"],
        "initial": "build",
        "terminal": ["done"],
        "rules": [
            {"id": "B-OK", "from": "build", "result": "complete", "next": "done", "reason": "done"}
        ]
    }))
    .unwrap();
    let flat = Machine::compose_chain(&[
        ChainStageMachine {
            stage_id: "a",
            machine: &s1,
            continue_on: Some("done"),
        },
        ChainStageMachine {
            stage_id: "b",
            machine: &s2,
            continue_on: None,
        },
    ])
    .unwrap();
    assert_eq!(flat.shippable_from, vec!["a__review".to_string()]);
    assert!(!flat.terminal.contains(&"stop".to_string()));
    let mut inputs = Map::new();
    inputs.insert("has_security_residual".into(), json!(true));
    inputs.insert("consecutive_failures".into(), json!(2));
    assert!(matches!(
        flat.evaluate("a__review", "residual", &inputs),
        Outcome::Ruling { ref next_phase, .. } if next_phase == "a__work"
    ));

    // Final stage terminal colliding with earlier stage working phase (`a__work`) must refuse.
    let s_collide = Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": ["build", "a__work"],
        "initial": "build",
        "terminal": ["a__work"],
        "rules": [
            {"id": "B-END", "from": "build", "result": "complete", "next": "a__work", "reason": "end"}
        ]
    }))
    .unwrap();
    let err = Machine::compose_chain(&[
        ChainStageMachine {
            stage_id: "a",
            machine: &s1,
            continue_on: Some("done"),
        },
        ChainStageMachine {
            stage_id: "b",
            machine: &s_collide,
            continue_on: None,
        },
    ])
    .unwrap_err();
    assert_eq!(
        err,
        PolicyError::Malformed(Malformed::ChainTerminalCollision {
            terminal: "a__work".into()
        })
    );
}
