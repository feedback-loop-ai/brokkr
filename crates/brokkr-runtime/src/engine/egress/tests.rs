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
        .record_egress(["egress-effect", attempt, site], None, Some(evidence))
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

#[cfg(target_os = "linux")]
#[test]
fn egress_resolution_refuses_denylisted_names_in_a_hand_built_bundle() {
    use std::os::unix::fs::PermissionsExt;

    let (dir, mut engine) = worktree_seated("egress-effect");
    let repo = dir.path().join("work");
    let home = dir.path().join("home");
    let store = dir.path().join("fixture.env");
    std::fs::write(
        &store,
        "PATH=fixture-path-value\nLD_PRELOAD=fixture-loader-value\n",
    )
    .unwrap();
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o600)).unwrap();
    let names = ["PATH", "LD_PRELOAD"];
    let found = names.map(|name| {
        let mut policy = EgressPolicy::parse_json(
            r#"{"rules":[{
                "host":"api.example.test",
                "credential":{"header_name":"X-Key", "secret_name":"TEST_TOKEN"}
            }]}"#,
        )
        .unwrap();
        policy.rules[0].credential.as_mut().unwrap().secret_name = name.into();
        let spec = HandsSpec {
            egress: Some(policy),
            ..HandsSpec::default()
        };
        set_site_hands(&mut engine.bundle, "work", spec.clone());
        let mut spawn = SiteSpawn::inherit(vec!["unused".into()]);
        spawn.egress_reach = Some(Box::new(seal(
            &spec,
            &home,
            &repo,
            &git_facts(&repo),
            Some((&store, &store)),
        )));
        match prepare(&engine.bundle, "work", &spawn) {
            Err(LaunchRefusal::Proxy(EgressProxyError::InvalidSecretName { reason })) => {
                Some(reason)
            }
            _ => None,
        }
    });
    assert_eq!(
        found,
        names.map(|name| Some(brokkr_hands::secret::validate_name(name).unwrap_err()))
    );
}

fn without_credentials() -> HandsSpec {
    HandsSpec {
        egress: Some(EgressPolicy { rules: Vec::new() }),
        ..HandsSpec::default()
    }
}

#[test]
fn the_egress_record_budget_is_shared_only_by_sites_of_one_attempt() {
    use crate::bundle::SeatBody;
    use crate::engine::dispatch::{site_name, Dispatch};
    use crate::engine::tests::{draft_then_finish, member};

    let (_dir, mut engine) = worktree_seated("egress-effect");
    let bundle = &mut engine.bundle;
    let single = bundle.seats["work"].clone();
    bundle.seats.insert("work:other".into(), single.clone());
    bundle.seats.insert(
        "work:selector".into(),
        crate::bundle::Seat {
            body: SeatBody::Select {
                cases: [
                    (
                        "feature".into(),
                        SeatBody::Sequence {
                            steps: draft_then_finish(
                                "role.md",
                                vec![],
                                &["drafted"],
                                vec![member("lint", vec![]), member("format", vec![])],
                            ),
                        },
                    ),
                    ("chore".into(), single.body.clone()),
                ]
                .into(),
                default: None,
            },
            ..single
        },
    );
    for site in [
        "work",
        "work:other",
        "work:selector:feature:draft",
        "work:selector:feature:finish:lint",
        "work:selector:chore",
    ] {
        set_site_hands(bundle, site, without_credentials());
    }
    set_site_hands(
        bundle,
        "work:selector:feature:finish:format",
        HandsSpec::default(),
    );

    for (seat_name, case, expected) in [
        ("work", None, 1),
        ("work:other", None, 1),
        ("work:selector", Some("feature"), 2),
        ("work:selector", Some("chore"), 1),
    ] {
        let (body, _) = bundle.seats[seat_name].body.selected(case).unwrap();
        let at = Dispatch {
            effect_id: "effect",
            attempt_id: "attempt",
            seat_name,
            case,
            site_name: &site_name(seat_name, case),
            body,
            gate: false,
            events: &[],
        };
        assert_eq!(
            attempt_site_count(bundle, &at).map(NonZeroUsize::get),
            Some(expected),
            "{}",
            at.site_name
        );
    }
}

pub(crate) fn finish_policyless_drivers(engine: &mut Engine) {
    use crate::engine::{tests::checkpointing_command, DriverRun};
    use brokkr_protocol::AttemptOutcome;

    for site in ["work", "review"] {
        let outcome = AttemptOutcome::Succeeded {
            result: json!({"result": "pass"}),
        };
        let spawn = SiteSpawn::inherit(checkpointing_command(site, site, &[], outcome.clone()));
        let report = engine
            .run_driver(
                site,
                site,
                site,
                &spawn,
                json!({}),
                std::time::Duration::from_secs(5),
                None,
                None,
            )
            .unwrap();
        let DriverRun::Ran(report) = report else {
            panic!("the policy-free {site} driver must finish");
        };
        assert_eq!(report.outcome, outcome);
    }
}

#[cfg(target_os = "linux")]
mod driver_tests;
