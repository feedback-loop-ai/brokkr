use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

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

fn two_ending_machine() -> Machine {
    Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": ["work", "review", "fast", "deep", "blocked", "stop"],
        "initial": "work",
        "terminal": ["fast", "deep", "blocked", "stop"],
        "shippable_from": ["review"],
        "rules": [
            {"id": "W-OK", "from": "work", "result": "complete", "next": "review", "reason": "ok"},
            {"id": "W-STOP", "from": "work", "result": "broken", "next": "stop", "severity": "hard", "reason": "stop"},
            {"id": "R-FAST", "from": "review", "result": "fast", "next": "fast", "reason": "fast"},
            {"id": "R-DEEP", "from": "review", "result": "deep", "next": "deep", "reason": "deep"},
            {"id": "R-BLK", "from": "review", "result": "blocked", "next": "blocked", "reason": "blocked"},
            {"id": "R-LOOP", "from": "review", "result": "retry", "when": {"visits_work_gte": 2}, "next": "stop", "severity": "hard", "reason": "cap"},
            {"id": "R-RETRY", "from": "review", "result": "retry", "next": "work", "reason": "retry"}
        ]
    }))
    .unwrap()
}

fn leaf_machine(with_stop: bool) -> Machine {
    let mut phases = vec!["run", "done"];
    let mut terminal = vec!["done"];
    let mut rules = vec![json!({
        "id": "RUN-OK",
        "from": "run",
        "result": "complete",
        "next": "done",
        "reason": "done"
    })];
    if with_stop {
        phases.push("stop");
        terminal.push("stop");
        rules.push(json!({
            "id": "RUN-STOP",
            "from": "run",
            "result": "broken",
            "next": "stop",
            "severity": "hard",
            "reason": "stop"
        }));
    }
    Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": phases,
        "initial": "run",
        "terminal": terminal,
        "rules": rules
    }))
    .unwrap()
}

#[test]
fn compose_junction_chain_routes_branches_dedups_terminals_and_rewrites_visits() {
    let router = two_ending_machine();
    let fast = leaf_machine(true);
    let deep = leaf_machine(true);

    let flat = Machine::compose_junction_chain(&[
        JunctionStageMachine {
            stage_id: "triage",
            machine: &router,
            routes: BTreeMap::from([
                ("fast", StageEndingRoute::Stage("fast")),
                ("deep", StageEndingRoute::Stage("deep")),
                ("blocked", StageEndingRoute::Terminal("blocked")),
            ]),
        },
        JunctionStageMachine {
            stage_id: "fast",
            machine: &fast,
            routes: BTreeMap::from([("done", StageEndingRoute::Terminal("done"))]),
        },
        JunctionStageMachine {
            stage_id: "deep",
            machine: &deep,
            routes: BTreeMap::from([("done", StageEndingRoute::Terminal("done"))]),
        },
    ])
    .unwrap();

    assert_eq!(flat.initial, "triage__work");
    assert_eq!(flat.shippable_from, vec!["triage__review"]);
    assert_eq!(flat.terminal, vec!["blocked", "done", "stop"]);

    let empty = Map::new();
    assert!(matches!(
        flat.evaluate("triage__review", "fast", &empty),
        Outcome::Ruling { ref rule_id, ref next_phase, .. }
            if rule_id == "triage__R-FAST" && next_phase == "fast__run"
    ));
    assert!(matches!(
        flat.evaluate("triage__review", "deep", &empty),
        Outcome::Ruling { ref rule_id, ref next_phase, .. }
            if rule_id == "triage__R-DEEP" && next_phase == "deep__run"
    ));
    assert!(matches!(
        flat.evaluate("triage__review", "blocked", &empty),
        Outcome::Ruling { ref rule_id, ref next_phase, .. }
            if rule_id == "triage__R-BLK" && next_phase == "blocked"
    ));
    assert!(matches!(
        flat.evaluate("triage__work", "broken", &empty),
        Outcome::Ruling { ref next_phase, .. } if next_phase == "stop"
    ));
    assert!(matches!(
        flat.evaluate("fast__run", "complete", &empty),
        Outcome::Ruling { ref next_phase, .. } if next_phase == "done"
    ));
    assert!(matches!(
        flat.evaluate("deep__run", "complete", &empty),
        Outcome::Ruling { ref next_phase, .. } if next_phase == "done"
    ));
    let mut visits = Map::new();
    visits.insert("visits_triage__work".into(), json!(2));
    assert!(matches!(
        flat.evaluate("triage__review", "retry", &visits),
        Outcome::Ruling { ref next_phase, .. } if next_phase == "stop"
    ));
    assert!(matches!(
        flat.evaluate("triage__review", "retry", &empty),
        Outcome::Ruling { ref next_phase, .. } if next_phase == "triage__work"
    ));

    // No-stop machines must omit "stop" from composed terminals.
    let no_stop_a = leaf_machine(false);
    let no_stop_b = leaf_machine(false);
    let flat_no_stop = Machine::compose_junction_chain(&[
        done_stage("a", &no_stop_a, StageEndingRoute::Stage("b")),
        done_stage("b", &no_stop_b, StageEndingRoute::Terminal("finished")),
    ])
    .unwrap();
    assert_eq!(flat_no_stop.terminal, vec!["finished"]);
}

fn routed_stage<'a>(
    stage_id: &'a str,
    machine: &'a Machine,
    routes: impl IntoIterator<Item = (&'a str, StageEndingRoute<'a>)>,
) -> JunctionStageMachine<'a> {
    JunctionStageMachine {
        stage_id,
        machine,
        routes: routes.into_iter().collect(),
    }
}

fn done_stage<'a>(
    stage_id: &'a str,
    machine: &'a Machine,
    route: StageEndingRoute<'a>,
) -> JunctionStageMachine<'a> {
    routed_stage(stage_id, machine, [("done", route)])
}

fn assert_junction_error(stages: &[JunctionStageMachine<'_>], malformed: Malformed) {
    assert_eq!(
        Machine::compose_junction_chain(stages).unwrap_err(),
        PolicyError::Malformed(malformed),
    );
}

#[test]
fn compose_junction_chain_refuses_stage_and_ending_errors() {
    let leaf = leaf_machine(true);

    // Too few stages (0 and 1).
    assert_junction_error(&[], Malformed::ChainTooFewStages { count: 0 });
    assert_junction_error(
        &[done_stage(
            "only",
            &leaf,
            StageEndingRoute::Terminal("done"),
        )],
        Malformed::ChainTooFewStages { count: 1 },
    );

    // Duplicate stage id.
    assert_junction_error(
        &[
            done_stage("dup", &leaf, StageEndingRoute::Terminal("done")),
            done_stage("dup", &leaf, StageEndingRoute::Terminal("done")),
        ],
        Malformed::ChainDuplicateStageId {
            stage: "dup".into(),
        },
    );

    // Route on "stop" ending refused.
    assert_junction_error(
        &[
            routed_stage(
                "a",
                &leaf,
                [
                    ("done", StageEndingRoute::Stage("b")),
                    ("stop", StageEndingRoute::Stage("b")),
                ],
            ),
            done_stage("b", &leaf, StageEndingRoute::Terminal("done")),
        ],
        Malformed::ChainUnknownEndingRoute {
            stage: "a".into(),
            ending: "stop".into(),
        },
    );

    // Unknown ending key refused.
    assert_junction_error(
        &[
            routed_stage(
                "a",
                &leaf,
                [
                    ("done", StageEndingRoute::Stage("b")),
                    ("ghost", StageEndingRoute::Terminal("done")),
                ],
            ),
            done_stage("b", &leaf, StageEndingRoute::Terminal("done")),
        ],
        Malformed::ChainUnknownEndingRoute {
            stage: "a".into(),
            ending: "ghost".into(),
        },
    );

    // Missing non-stop ending route refused.
    assert_junction_error(
        &[
            routed_stage("a", &leaf, []),
            done_stage("b", &leaf, StageEndingRoute::Terminal("done")),
        ],
        Malformed::ChainMissingEndingRoute {
            stage: "a".into(),
            ending: "done".into(),
        },
    );
}

#[test]
fn compose_junction_chain_refuses_target_and_collision_errors() {
    let leaf = leaf_machine(true);

    // Self-loop refused.
    assert_junction_error(
        &[
            done_stage("a", &leaf, StageEndingRoute::Stage("a")),
            done_stage("b", &leaf, StageEndingRoute::Terminal("done")),
        ],
        Malformed::ChainRouteSelfLoop {
            stage: "a".into(),
            ending: "done".into(),
        },
    );

    // Unknown target stage refused.
    assert_junction_error(
        &[
            done_stage("a", &leaf, StageEndingRoute::Stage("missing")),
            done_stage("b", &leaf, StageEndingRoute::Terminal("done")),
        ],
        Malformed::ChainUnknownRouteTarget {
            stage: "a".into(),
            ending: "done".into(),
            target: "missing".into(),
        },
    );

    // Routing to terminal "stop" refused.
    assert_junction_error(
        &[
            done_stage("a", &leaf, StageEndingRoute::Stage("b")),
            done_stage("b", &leaf, StageEndingRoute::Terminal("stop")),
        ],
        Malformed::ChainRouteToStop {
            stage: "b".into(),
            ending: "done".into(),
        },
    );

    // Terminal colliding with working phase refused.
    assert_junction_error(
        &[
            done_stage("a", &leaf, StageEndingRoute::Stage("b")),
            done_stage("b", &leaf, StageEndingRoute::Terminal("a__run")),
        ],
        Malformed::ChainTerminalCollision {
            terminal: "a__run".into(),
        },
    );
}

#[test]
fn compose_junction_chain_refuses_multi_hop_cycles_and_dedups_repeated_edges() {
    let leaf = leaf_machine(false);
    let router = two_ending_machine();

    // 2-hop cycle: a -> b -> a.
    assert_junction_error(
        &[
            done_stage("a", &leaf, StageEndingRoute::Stage("b")),
            done_stage("b", &leaf, StageEndingRoute::Stage("a")),
        ],
        Malformed::ChainRouteCycle {
            cycle: "a -> b -> a".into(),
        },
    );

    // The b -> c -> b cycle is refused whether a reaches it or ends separately.
    for entry_route in [
        StageEndingRoute::Stage("b"),
        StageEndingRoute::Terminal("done"),
    ] {
        assert_junction_error(
            &[
                done_stage("a", &leaf, entry_route),
                done_stage("b", &leaf, StageEndingRoute::Stage("c")),
                done_stage("c", &leaf, StageEndingRoute::Stage("b")),
            ],
            Malformed::ChainRouteCycle {
                cycle: "b -> c -> b".into(),
            },
        );
    }

    // Diamond with repeated edge targets (fast & deep both -> mid, mid -> final,
    // blocked -> final): must compose cleanly.
    let composed = Machine::compose_junction_chain(&[
        routed_stage(
            "triage",
            &router,
            [
                ("fast", StageEndingRoute::Stage("mid")),
                ("deep", StageEndingRoute::Stage("mid")),
                ("blocked", StageEndingRoute::Stage("final")),
            ],
        ),
        done_stage("mid", &leaf, StageEndingRoute::Stage("final")),
        done_stage("final", &leaf, StageEndingRoute::Terminal("done")),
    ])
    .expect("acyclic diamond with repeated edge targets must compose");
    assert_eq!(composed.initial, "triage__work");
}

#[test]
fn dag_topo_order_handles_missing_sink_entries_and_cycles() {
    let edges = BTreeMap::from([("a", vec!["b", "c"]), ("b", vec!["c"])]);
    let order = super::dag_topo_order(&["a"], &edges).expect("acyclic graph with omitted sink");
    assert_eq!(order, vec!["a", "b", "c"]);

    let cyclic = BTreeMap::from([("a", vec!["b"]), ("b", vec!["a"])]);
    assert_eq!(
        super::dag_topo_order(&["a"], &cyclic).unwrap_err(),
        vec!["a", "b", "a"]
    );

    // Deep linear chain (20,000 nodes) must complete iteratively without overflowing the thread stack.
    let names: Vec<String> = (0..20_000).map(|i| format!("s{i}")).collect();
    let roots: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut deep_edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for pair in roots.windows(2) {
        deep_edges.insert(pair[0], vec![pair[1]]);
    }
    let deep_order = super::dag_topo_order(&roots, &deep_edges).expect("deep acyclic chain");
    assert_eq!(deep_order.len(), 20_000);
    assert_eq!(deep_order.first().map(String::as_str), Some("s0"));
    assert_eq!(deep_order.last().map(String::as_str), Some("s19999"));
}

#[test]
fn compose_junction_chain_prefixes_working_phase_named_stop_when_not_terminal() {
    let working_stop = Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": ["review", "stop", "done"],
        "initial": "review",
        "terminal": ["done"],
        "rules": [
            {"id": "R1", "from": "review", "result": "hold", "next": "stop", "reason": "keep working"},
            {"id": "R2", "from": "stop", "result": "complete", "next": "done", "reason": "done"}
        ],
    }))
    .expect("valid stage with a working phase named stop");
    let leaf = leaf_machine(true);
    let composed = Machine::compose_junction_chain(&[
        done_stage("a", &working_stop, StageEndingRoute::Stage("b")),
        done_stage("b", &leaf, StageEndingRoute::Terminal("done")),
    ])
    .expect("working phase named stop in a non-stop-terminal stage must prefix cleanly");
    assert!(composed.phases.iter().any(|p| p == "a__stop"));
    let r1 = composed.rules.iter().find(|r| r.id == "a__R1").unwrap();
    assert_eq!(r1.next.as_deref(), Some("a__stop"));
}
