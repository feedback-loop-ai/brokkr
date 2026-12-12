use super::*;
use crate::engine::{effect_replay::tests::worktree_seated, payloads, tests::set_site_hands};
use brokkr_core::egress::{
    EgressCounts, EgressDecision, EgressDenyReason, EgressPolicy, EgressRecord,
};
use brokkr_hands::hands::{git_facts, seal, HandsSpec};
use serde_json::json;

#[test]
fn attempt_egress_refuses_absent_or_moved_bindings_and_journals_a_bounded_log() {
    let (dir, mut engine) = worktree_seated("egress-effect");
    let site = "work";
    let spec = HandsSpec {
        egress: Some(
            EgressPolicy::parse_json(
                r#"{"rules":[{
            "host":"api.example.test",
            "credential":{"header_name":"Authorization", "secret_name":"TEST_TOKEN"}
        }]}"#,
            )
            .unwrap(),
        ),
        ..HandsSpec::default()
    };
    set_site_hands(&mut engine.bundle, site, spec.clone());
    let mut spawn = SiteSpawn::inherit(vec!["unused".into()]);
    if !cfg!(target_os = "linux") {
        assert!(matches!(
            prepare(&engine.bundle, site, &spawn),
            Err(LaunchRefusal::Host)
        ));
        return;
    }
    assert!(
        matches!(prepare(&engine.bundle, site, &spawn), Err(LaunchRefusal::UnsealedExec(refused)) if refused == site)
    );
    let repo = dir.path().join("work");
    let home = dir.path().join("home");
    let git = git_facts(&repo);
    spawn.egress_reach = Some(Box::new(seal(&spec, &home, &repo, &git, None)));
    assert!(matches!(
        prepare(&engine.bundle, site, &spawn),
        Err(LaunchRefusal::MissingStore)
    ));
    let store = dir.path().join("fixture.env");
    let other = dir.path().join("other.env");
    spawn.egress_reach = Some(Box::new(seal(
        &spec,
        &home,
        &repo,
        &git,
        Some((&store, &other)),
    )));
    assert!(matches!(
        prepare(&engine.bundle, site, &spawn),
        Err(LaunchRefusal::MovedStore)
    ));

    let attempt = "egress-attempt";
    engine
        .append(
            EventType::EffectStarted,
            payloads::effect_started("egress-effect", attempt, "exec"),
            Some(attempt.to_string()),
        )
        .unwrap();
    let evidence = EgressEvidence {
        decisions: vec![EgressRecord {
            decision: EgressDecision::Denied {
                target: None,
                reason: EgressDenyReason::MalformedRequest,
            },
            denied_method: None,
            matched: None,
        }],
        dropped: EgressCounts {
            denied: 8,
            ..EgressCounts::default()
        },
    };
    engine
        .record_egress(["egress-effect", attempt, site], Some(evidence))
        .unwrap();
    let events = engine.store.load(&engine.run_id).unwrap();
    let event = events.last().unwrap();
    assert_eq!(event.event_type, EventType::EffectCheckpointed);
    assert_eq!(event.attempt_id.as_deref(), Some(attempt));
    assert_eq!(
        event.payload,
        json!({
            "effect_id": "egress-effect", "attempt_id": attempt, "site": site,
                "checkpoint": {"step": "egress-proxy"},
            "egress": {
                "decisions": [{"decision": {"outcome": "denied", "reason": "malformed_request"}}],
                "dropped": {"allowed": 0, "denied": 8, "upstream_failed_after_egress": 0}
            }
        })
    );
    let counts = brokkr_view::run_view(&events, None).egress.unwrap();
    assert_eq!((counts.counts.denied, counts.dropped.denied), (9, 8));
    assert_eq!(
        counts.text,
        "0 allowed, 9 denied, 0 failed after egress, 8 beyond the journal cap"
    );
}
