use super::*;
use serde_json::json;

#[test]
fn the_recorded_order_reads_whole_or_uses_the_legacy_fallback() {
    for payload in [
        json!({}),
        json!({"phases":"verify"}),
        json!({"phases":["verify",1]}),
    ] {
        assert_eq!(recorded_order(&payload), None);
    }
    assert_eq!(
        recorded_order(&json!({"phases":["verify","review"]})),
        Some(vec!["verify".into(), "review".into()])
    );
}

#[test]
fn the_strategy_is_shown_beside_the_triage_phase_only() {
    use crate::tests::{ev, state};
    use brokkr_core::fold::Status;
    const T0: &str = "2026-01-01T00:00:00Z";

    let events = vec![
        ev(1, EventType::RunStarted, json!({"feature": "route it"}), T0),
        ev(2, EventType::PhaseEntered, json!({"phase": "triage"}), T0),
        ev(
            3,
            EventType::TransitionDecided,
            json!({"from":"triage", "result":"chore", "rule_id":"TRIAGE-CHORE",
                   "next":"implement", "severity":"normal", "inputs":{}, "problem":null}),
            T0,
        ),
        ev(
            4,
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            T0,
        ),
    ];
    let mut folded = state(Some("implement"), Status::Running, None);
    folded.strategy = Some("chore".into());
    folded
        .phase_strategies
        .insert("triage".into(), "chore".into());
    let view = run_view(&events, Some(&folded));
    assert_eq!(view.summary.unwrap().strategy.as_deref(), Some("chore"));
    assert_eq!(view.phases[0].name, "triage");
    assert_eq!(view.phases[0].strategy.as_deref(), Some("chore"));
    assert_eq!(view.phases[1].strategy, None);
}
