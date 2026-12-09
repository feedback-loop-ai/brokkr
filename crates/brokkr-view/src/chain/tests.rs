use std::collections::BTreeMap;

use brokkr_core::chain::{
    ChainManifestRecord, ChainStageRecord, JunctionSelection, JunctionTarget, RecipeOutline,
    StageJunctionRecord,
};
use brokkr_core::fold::fold;
use brokkr_core::{EventEnvelope, EventType};
use serde_json::{json, Value};

use crate::commands::Unavailable;
use crate::run_view;
use crate::tests::envelope_builder::EnvelopeBuilder;

fn parked_review_events(
    chain: Option<&ChainManifestRecord>,
    triage: &str,
    review: &str,
) -> Vec<EventEnvelope> {
    let mut manifest = json!({"bundle_name": "demo"});
    if let Some(c) = chain {
        manifest["chain"] = json!(c);
    }
    let mut evs = vec![EnvelopeBuilder::new(
        EventType::RunStarted,
        json!({"feature": "demo", "manifest": manifest, "phases": [triage, review, "done", "stop"]}),
    )
    .seq(1)
    .sealed()];
    append_sealed(&mut evs, EventType::PhaseEntered, json!({"phase": triage}));
    append_effect(&mut evs, "e1", "a1", triage, json!({"result": "feature"}));
    append_sealed(
        &mut evs,
        EventType::TransitionDecided,
        json!({"rule_id": "T1", "from": triage, "result": "feature", "next": review, "severity": "normal", "inputs": {}}),
    );
    append_sealed(&mut evs, EventType::PhaseEntered, json!({"phase": review}));
    append_effect(
        &mut evs,
        "e2",
        "a2",
        review,
        json!({"result": "residual", "notes": "check this"}),
    );
    append_sealed(
        &mut evs,
        EventType::TransitionDecided,
        json!({"rule_id": "R-PARK", "from": review, "result": "residual", "next": null, "severity": null, "problem": "needs human", "inputs": {}}),
    );
    append_sealed(
        &mut evs,
        EventType::RunParked,
        json!({"reason": "needs human"}),
    );
    evs
}

#[test]
fn chain_rail_dashboard_and_commands_use_typed_stage_index_not_double_underscore() {
    let chain_record: ChainManifestRecord = serde_json::from_value(json!({
        "stages": [
            {"id": "a", "recipe": "r1", "base_recipe_digest": "a".repeat(64), "stage_digest": "b".repeat(64),
             "continue_on": "done", "phases": ["a__triage", "a__review"], "protected_phases": ["a__review"]},
            {"id": "b", "recipe": "r2", "base_recipe_digest": "c".repeat(64), "stage_digest": "d".repeat(64),
             "phases": ["b__work"], "protected_phases": ["b__work"]}
        ],
        "outline": {}
    }))
    .unwrap();

    let chain_events = parked_review_events(Some(&chain_record), "a__triage", "a__review");
    let chain_state = fold(&chain_events).expect("chain folds");
    let chain_view = run_view(&chain_events, Some(&chain_state));
    let triage_phase = chain_view
        .phases
        .iter()
        .find(|p| p.name == "a__triage")
        .unwrap();
    assert_eq!(triage_phase.strategy.as_deref(), Some("feature"));
    assert_eq!(
        chain_view
            .dashboard
            .last_review
            .as_ref()
            .and_then(|c| c.phase.as_deref()),
        Some("a__review")
    );
    assert!(chain_view
        .unavailable
        .iter()
        .any(|d| d.action == Unavailable::TalkToReviewer));

    let plain_events = parked_review_events(None, "foo__triage", "gate__review");
    let plain_state = fold(&plain_events).expect("standalone folds");
    let plain_view = run_view(&plain_events, Some(&plain_state));
    let plain_triage = plain_view
        .phases
        .iter()
        .find(|p| p.name == "foo__triage")
        .unwrap();
    assert_eq!(plain_triage.strategy, None);
    assert_eq!(plain_view.dashboard.last_review, None);
    assert!(!plain_view
        .unavailable
        .iter()
        .any(|d| d.action == Unavailable::TalkToReviewer));
}

fn append_sealed(events: &mut Vec<EventEnvelope>, kind: EventType, payload: Value) {
    let prev = events.last().unwrap().event_hash.clone();
    let seq = events.len() as u64 + 1;
    let env = EnvelopeBuilder::new(kind, payload)
        .seq(seq)
        .previous(&prev)
        .sealed();
    events.push(env);
}

fn append_effect(
    events: &mut Vec<EventEnvelope>,
    id: &str,
    attempt: &str,
    phase: &str,
    result: Value,
) {
    append_sealed(
        events,
        EventType::EffectRequested,
        json!({"effect_id": id, "seat": phase, "phase": phase}),
    );
    append_sealed(
        events,
        EventType::EffectStarted,
        json!({"effect_id": id, "attempt_id": attempt}),
    );
    append_sealed(
        events,
        EventType::EffectSucceeded,
        json!({"effect_id": id, "attempt_id": attempt, "result": result}),
    );
}

fn decide_phase(
    events: &mut Vec<EventEnvelope>,
    id: &str,
    phase: &str,
    result: &str,
    rule_id: &str,
    next: Option<&str>,
) {
    append_effect(
        events,
        id,
        &format!("{id}-a1"),
        phase,
        json!({"result": result}),
    );
    append_sealed(
        events,
        EventType::TransitionDecided,
        json!({
            "rule_id": rule_id, "from": phase, "result": result,
            "next": next, "severity": next.map(|_| "normal"),
            "problem": next.is_none().then_some("parked"), "inputs": {}
        }),
    );
}

fn rail_strategy(view: &crate::RunView, phase: &str) -> Option<String> {
    view.phases
        .iter()
        .find(|p| p.name == phase)
        .and_then(|p| p.strategy.clone())
}

fn two_triage_stage_events() -> Vec<EventEnvelope> {
    let chain_record: ChainManifestRecord = serde_json::from_value(json!({
        "stages": [
            {"id": "a", "recipe": "r1", "base_recipe_digest": "a".repeat(64), "stage_digest": "b".repeat(64),
             "continue_on": "done", "phases": ["a__triage", "a__work", "a__review"], "protected_phases": ["a__review"]},
            {"id": "b", "recipe": "r2", "base_recipe_digest": "c".repeat(64), "stage_digest": "d".repeat(64),
             "phases": ["b__triage", "b__work", "b__review"], "protected_phases": ["b__review"]}
        ],
        "outline": {}
    }))
    .unwrap();
    let order = [
        "a__triage",
        "a__work",
        "a__review",
        "b__triage",
        "b__work",
        "b__review",
        "done",
        "stop",
    ];
    let mut events = vec![EnvelopeBuilder::new(
        EventType::RunStarted,
        json!({"feature": "multi-triage", "manifest": {"bundle_name": "chain", "chain": chain_record}, "phases": order}),
    )
    .seq(1)
    .sealed()];
    append_sealed(
        &mut events,
        EventType::PhaseEntered,
        json!({"phase": "a__triage"}),
    );
    decide_phase(
        &mut events,
        "e1",
        "a__triage",
        "chore",
        "a__T-CHORE",
        Some("a__work"),
    );
    append_sealed(
        &mut events,
        EventType::PhaseEntered,
        json!({"phase": "a__work"}),
    );
    decide_phase(
        &mut events,
        "e2",
        "a__work",
        "complete",
        "a__W-OK",
        Some("a__review"),
    );
    append_sealed(
        &mut events,
        EventType::PhaseEntered,
        json!({"phase": "a__review"}),
    );
    decide_phase(
        &mut events,
        "e3",
        "a__review",
        "clean",
        "a__R-CLEAN",
        Some("b__triage"),
    );
    append_sealed(
        &mut events,
        EventType::PhaseEntered,
        json!({"phase": "b__triage"}),
    );
    events
}

#[test]
fn chain_rail_records_strategy_per_triage_stage_snapshot() {
    let mut events = two_triage_stage_events();

    // Snapshot 1: a__triage decided `chore`, b__triage has not yet decided.
    let snap1_state = fold(&events).expect("snapshot 1 folds");
    let snap1_view = run_view(&events, Some(&snap1_state));
    assert_eq!(
        rail_strategy(&snap1_view, "a__triage").as_deref(),
        Some("chore")
    );
    assert_eq!(rail_strategy(&snap1_view, "b__triage"), None);
    assert_eq!(rail_strategy(&run_view(&events, None), "a__triage"), None);

    // Snapshot 2: b__triage decides `design`.
    decide_phase(
        &mut events,
        "e4",
        "b__triage",
        "design",
        "b__T-DESIGN",
        Some("b__work"),
    );
    append_sealed(
        &mut events,
        EventType::PhaseEntered,
        json!({"phase": "b__work"}),
    );
    let snap2_state = fold(&events).expect("snapshot 2 folds");
    let snap2_view = run_view(&events, Some(&snap2_state));
    assert_eq!(
        rail_strategy(&snap2_view, "a__triage").as_deref(),
        Some("chore")
    );
    assert_eq!(
        rail_strategy(&snap2_view, "b__triage").as_deref(),
        Some("design")
    );
    assert_eq!(rail_strategy(&snap2_view, "a__work"), None);

    // Non-strategy revisit (`blocked`) folds cleanly and does not overwrite `design`.
    let mut with_extra = events.clone();
    decide_phase(
        &mut with_extra,
        "e5",
        "b__work",
        "retry",
        "b__W-RETRY",
        Some("b__triage"),
    );
    append_sealed(
        &mut with_extra,
        EventType::PhaseEntered,
        json!({"phase": "b__triage"}),
    );
    decide_phase(
        &mut with_extra,
        "e6",
        "b__triage",
        "blocked",
        "b__T-BLK",
        None,
    );
    let extra_state = fold(&with_extra).expect("non-strategy triage revisit folds");
    let view_extra = run_view(&with_extra, Some(&extra_state));
    assert_eq!(
        rail_strategy(&view_extra, "b__triage").as_deref(),
        Some("design")
    );
    assert_eq!(
        rail_strategy(&view_extra, "a__triage").as_deref(),
        Some("chore")
    );

    // A malformed `TransitionDecided` missing `result` is refused fail-closed by `fold`.
    let mut malformed = events;
    append_sealed(
        &mut malformed,
        EventType::TransitionDecided,
        json!({"from": "b__triage", "next": "b__work"}),
    );
    assert!(fold(&malformed).is_err());
}

fn leaf_stage(
    id: &str,
    recipe: &str,
    (base_digest, digest): (char, char),
    phases: &[&str],
    protected: &str,
) -> ChainStageRecord {
    ChainStageRecord {
        id: id.into(),
        recipe: recipe.into(),
        base_recipe_digest: base_digest.to_string().repeat(64),
        stage_digest: digest.to_string().repeat(64),
        continue_on: None,
        junction: None,
        crew_name: None,
        crew_digest: None,
        phases: phases.iter().map(|phase| (*phase).into()).collect(),
        protected_phases: vec![protected.into()],
        stages: Vec::new(),
        instances: Vec::new(),
    }
}

#[test]
fn run_view_linear_chain_omits_empty_taken_junctions_in_json() {
    let linear = ChainManifestRecord {
        stages: vec![leaf_stage(
            "a",
            "r",
            ('a', 'b'),
            &["a__triage", "a__review"],
            "a__review",
        )],
        outline: RecipeOutline::default(),
    };
    let linear_events = parked_review_events(Some(&linear), "a__triage", "a__review");
    let linear_state = fold(&linear_events).unwrap();
    let linear_view = run_view(&linear_events, Some(&linear_state));
    let linear_chain = linear_view.chain.as_ref().expect("linear chain view");
    assert!(linear_chain.taken_junctions.is_empty());
    let linear_json = serde_json::to_value(linear_chain).unwrap();
    assert!(!linear_json
        .as_object()
        .unwrap()
        .contains_key("taken_junctions"));
}

fn ship_target() -> JunctionTarget {
    JunctionTarget::Stage {
        stage: "ship".into(),
        instance: None,
        crew_name: Some("ops".into()),
        crew_digest: Some("1".repeat(64)),
        stage_digest: Some("2".repeat(64)),
    }
}

fn sample_junction_chain_manifest() -> ChainManifestRecord {
    let arms = BTreeMap::from([
        ("fast".into(), ship_target()),
        (
            "blocked".into(),
            JunctionTarget::End {
                terminal: "blocked".into(),
            },
        ),
    ]);
    ChainManifestRecord {
        stages: vec![
            ChainStageRecord {
                junction: Some(StageJunctionRecord { on_ending: arms }),
                ..leaf_stage(
                    "triage",
                    "triage-r",
                    ('a', 'b'),
                    &["triage__decide"],
                    "triage__decide",
                )
            },
            ChainStageRecord {
                crew_name: Some("ops".into()),
                crew_digest: Some("1".repeat(64)),
                ..leaf_stage("ship", "ship-r", ('c', 'd'), &["ship__run"], "ship__run")
            },
        ],
        outline: RecipeOutline::default(),
    }
}

#[test]
fn run_view_surfaces_junction_graph_and_taken_branches() {
    let jchain = sample_junction_chain_manifest();
    let sel = JunctionSelection {
        from_stage: "triage".into(),
        ending: "fast".into(),
        target: ship_target(),
    };
    let mut evs = vec![EnvelopeBuilder::new(
        EventType::RunStarted,
        json!({
            "feature": "demo",
            "manifest": {"bundle_name": "jdemo", "chain": jchain},
            "phases": ["triage__decide", "ship__run", "blocked", "done", "stop"]
        }),
    )
    .seq(1)
    .sealed()];
    append_sealed(
        &mut evs,
        EventType::PhaseEntered,
        json!({"phase": "triage__decide"}),
    );
    append_effect(
        &mut evs,
        "e1",
        "a1",
        "triage__decide",
        json!({"result": "fast"}),
    );
    append_sealed(
        &mut evs,
        EventType::TransitionDecided,
        json!({
            "rule_id": "triage__R-FAST",
            "from": "triage__decide",
            "result": "fast",
            "next": "ship__run",
            "severity": "normal",
            "inputs": { "junction": sel }
        }),
    );
    append_sealed(
        &mut evs,
        EventType::PhaseEntered,
        json!({"phase": "ship__run"}),
    );

    let state = fold(&evs).unwrap();
    let view = run_view(&evs, Some(&state));
    let chain = view.chain.expect("junction chain view");
    assert_eq!(
        chain.label,
        "triage[blocked->end:blocked, fast->ship(ops)] | ship(ops)"
    );
    assert_eq!(chain.taken_junctions.len(), 1);
    assert_eq!(chain.taken_junctions[0].label(), "triage.fast -> ship(ops)");
    assert_eq!(chain.taken_junctions[0].from_phase, "triage__decide");
    assert_eq!(chain.taken_junctions[0].to_phase, "ship__run");
    assert_eq!(chain.taken_junctions[0].rule_id, "triage__R-FAST");
}

fn sample_linear_over_junction_record() -> ChainManifestRecord {
    let stage = |id: &str, phase: &str| ChainStageRecord {
        id: id.into(),
        recipe: id.into(),
        base_recipe_digest: "1".repeat(64),
        stage_digest: "1".repeat(64),
        continue_on: None,
        junction: None,
        crew_name: None,
        crew_digest: None,
        phases: if phase.is_empty() {
            vec![]
        } else {
            vec![phase.into()]
        },
        protected_phases: if phase.is_empty() {
            vec![]
        } else {
            vec![phase.into()]
        },
        stages: Vec::new(),
        instances: Vec::new(),
    };
    let mut inner_triage = stage("triage", "triage__decide");
    inner_triage.junction = Some(StageJunctionRecord {
        on_ending: BTreeMap::from([
            (
                "fast".into(),
                JunctionTarget::Stage {
                    stage: "ship".into(),
                    instance: None,
                    crew_name: None,
                    crew_digest: None,
                    stage_digest: None,
                },
            ),
            (
                "blocked".into(),
                JunctionTarget::End {
                    terminal: "blocked".into(),
                },
            ),
        ]),
    });
    let mut prep = stage("prep", "prep__work");
    prep.continue_on = Some("done".into());
    let mut inner = stage("inner", "");
    inner.stages = vec![inner_triage, stage("ship", "ship__run")];
    ChainManifestRecord {
        stages: vec![prep, inner],
        outline: RecipeOutline::default(),
    }
}

#[test]
fn run_view_surfaces_multi_hop_taken_junctions_and_nested_linear_junction_label() {
    let chain_rec = sample_linear_over_junction_record();
    let sel_inner = JunctionSelection {
        from_stage: "inner__triage".into(),
        ending: "blocked".into(),
        target: JunctionTarget::End {
            terminal: "blocked".into(),
        },
    };
    let sel_outer = JunctionSelection {
        from_stage: "inner".into(),
        ending: "blocked".into(),
        target: JunctionTarget::End {
            terminal: "outer-blocked".into(),
        },
    };

    let mut evs = Vec::new();
    let first = EnvelopeBuilder::new(
        EventType::RunStarted,
        json!({
            "bundle_digest": "d".repeat(64),
            "feature": "nested",
            "repo_path": "/tmp/repo",
            "manifest": {
                "name": "linear-over-junc",
                "files": {},
                "chain": chain_rec
            }
        }),
    )
    .seq(1)
    .sealed();
    let prev = first.event_hash.clone();
    evs.push(first);
    evs.push(
        EnvelopeBuilder::new(
            EventType::TransitionDecided,
            json!({
                "rule_id": "inner__triage__R-BLOCKED",
                "from": "inner__triage__decide",
                "result": "blocked",
                "next": "outer-blocked",
                "severity": "normal",
                "inputs": { "junction": [sel_inner, sel_outer] }
            }),
        )
        .seq(2)
        .previous(&prev)
        .sealed(),
    );

    let view = run_view(&evs, None);
    let chain = view.chain.expect("nested chain view");
    assert_eq!(
        chain.label,
        "prep -> inner{triage[blocked->end:blocked, fast->ship] | ship}"
    );
    assert_eq!(chain.taken_junctions.len(), 2);
    assert_eq!(
        chain.taken_junctions[0].label(),
        "inner__triage.blocked -> end:blocked"
    );
    assert_eq!(
        chain.taken_junctions[1].label(),
        "inner.blocked -> end:outer-blocked"
    );
}
