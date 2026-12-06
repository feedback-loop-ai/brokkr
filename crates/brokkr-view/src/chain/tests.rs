use brokkr_core::chain::ChainManifestRecord;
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
    let mut evs: Vec<EventEnvelope> = Vec::new();
    let mut seq = 1u64;
    let first = EnvelopeBuilder::new(
        EventType::RunStarted,
        json!({"feature": "demo", "manifest": manifest, "phases": [triage, review, "done", "stop"]}),
    )
    .seq(seq)
    .sealed();
    let mut prev = first.event_hash.clone();
    evs.push(first);
    let mut push = |kind: EventType, payload: Value| {
        seq += 1;
        let env = EnvelopeBuilder::new(kind, payload)
            .seq(seq)
            .previous(&prev)
            .sealed();
        prev = env.event_hash.clone();
        evs.push(env);
    };
    push(EventType::PhaseEntered, json!({"phase": triage}));
    push(
        EventType::EffectRequested,
        json!({"effect_id": "e1", "seat": triage, "phase": triage}),
    );
    push(
        EventType::EffectStarted,
        json!({"effect_id": "e1", "attempt_id": "a1"}),
    );
    push(
        EventType::EffectSucceeded,
        json!({"effect_id": "e1", "attempt_id": "a1", "result": {"result": "feature"}}),
    );
    push(
        EventType::TransitionDecided,
        json!({"rule_id": "T1", "from": triage, "result": "feature", "next": review, "severity": "normal", "inputs": {}}),
    );
    push(EventType::PhaseEntered, json!({"phase": review}));
    push(
        EventType::EffectRequested,
        json!({"effect_id": "e2", "seat": review, "phase": review}),
    );
    push(
        EventType::EffectStarted,
        json!({"effect_id": "e2", "attempt_id": "a2"}),
    );
    push(
        EventType::EffectSucceeded,
        json!({"effect_id": "e2", "attempt_id": "a2", "result": {"result": "residual", "notes": "check this"}}),
    );
    push(
        EventType::TransitionDecided,
        json!({"rule_id": "R-PARK", "from": review, "result": "residual", "next": null, "severity": null, "problem": "needs human", "inputs": {}}),
    );
    push(EventType::RunParked, json!({"reason": "needs human"}));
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

fn decide_phase(
    events: &mut Vec<EventEnvelope>,
    id: &str,
    phase: &str,
    result: &str,
    rule_id: &str,
    next: Option<&str>,
) {
    append_sealed(
        events,
        EventType::EffectRequested,
        json!({"effect_id": id, "seat": phase, "phase": phase}),
    );
    append_sealed(
        events,
        EventType::EffectStarted,
        json!({"effect_id": id, "attempt_id": format!("{id}-a1")}),
    );
    append_sealed(
        events,
        EventType::EffectSucceeded,
        json!({"effect_id": id, "attempt_id": format!("{id}-a1"), "result": {"result": result}}),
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
