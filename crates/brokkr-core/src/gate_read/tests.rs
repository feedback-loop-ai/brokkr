use serde_json::json;

use super::*;
use crate::envelope_builder::EnvelopeBuilder;
use crate::findings::Finding;

const HEAD_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const HEAD_C: &str = "cccccccccccccccccccccccccccccccccccccccc";
const SHA256_HEAD: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SITE_HEX: &str = "1111111111111111111111111111111111111111111111111111111111111111";

fn sample_finding(id: &str, file: &str, severity: &str, security: bool) -> Finding {
    serde_json::from_value(json!({
        "site": SITE_HEX,
        "id": id,
        "file": file,
        "line": 42,
        "summary": format!("issue {id}"),
        "severity": severity,
        "security": security,
    }))
    .expect("valid finding")
}

fn prior_with_finding() -> (PriorGateVerdict, Finding) {
    let finding = sample_finding("f1", "src/lib.rs", "high", false);
    let prior = PriorGateVerdict {
        head: Some(HEAD_A.into()),
        has_covered: true,
        findings_readable: true,
        worktree_dirty: false,
        findings: vec![finding.clone()],
    };
    (prior, finding)
}

fn delta_policy(limit: Option<usize>, touches: &[&str]) -> GateReadPolicy {
    GateReadPolicy {
        mode: GateReadPolicyMode::Delta,
        delta_files_gt: limit,
        delta_touches: touches
            .iter()
            .map(|p| DeltaGlob::parse(p).expect("valid glob"))
            .collect(),
    }
}

#[test]
fn glob_syntax_validation_fails_closed_on_invalid_patterns() {
    assert_eq!(DeltaGlob::parse(""), Err(GlobError::Empty));
    assert_eq!(DeltaGlob::parse("/etc/passwd"), Err(GlobError::Absolute));
    assert_eq!(DeltaGlob::parse("a/../b"), Err(GlobError::ParentTraversal));
    assert_eq!(DeltaGlob::parse(".."), Err(GlobError::ParentTraversal));
    assert_eq!(DeltaGlob::parse("a\\b"), Err(GlobError::InvalidSeparator));
    assert_eq!(DeltaGlob::parse("a\0b"), Err(GlobError::InvalidSeparator));
    assert_eq!(DeltaGlob::parse("src/"), Err(GlobError::InvalidSeparator));
    assert_eq!(
        DeltaGlob::parse("src//a.rs"),
        Err(GlobError::InvalidSeparator)
    );
    assert_eq!(DeltaGlob::parse("a**b"), Err(GlobError::InvalidGlobstar));
    assert_eq!(DeltaGlob::parse("src/***"), Err(GlobError::InvalidGlobstar));
    assert_eq!(DeltaGlob::parse("src/[abc"), Err(GlobError::UnclosedClass));
    assert_eq!(DeltaGlob::parse("src/[]"), Err(GlobError::EmptyClass));
    assert_eq!(DeltaGlob::parse("src/[!]"), Err(GlobError::EmptyClass));
    assert_eq!(
        DeltaGlob::parse("src/[z-a].rs"),
        Err(GlobError::InvalidRange {
            start: 'z',
            end: 'a'
        })
    );

    let g = DeltaGlob::parse("contracts/**").unwrap();
    assert_eq!(g.as_str(), "contracts/**");
    assert_eq!(g.to_string(), "contracts/**");
    let serialized = serde_json::to_string(&g).unwrap();
    let round_trip: DeltaGlob = serde_json::from_str(&serialized).unwrap();
    assert_eq!(round_trip, g);
}

#[test]
fn glob_matching_covers_wildcards_globstar_classes_and_boundaries() {
    let contracts = DeltaGlob::parse("contracts/**").unwrap();
    assert!(contracts.matches("contracts/a.json"));
    assert!(contracts.matches("contracts/sub/b.json"));
    assert!(!contracts.matches("contracts"));
    assert!(!contracts.matches("contracts_extra/a.json"));
    assert!(!contracts.matches(""));
    assert!(!contracts.matches("/contracts/a.json"));
    assert!(!contracts.matches("contracts/a.json/"));
    assert!(!contracts.matches("contracts//a.json"));

    let any_cargo = DeltaGlob::parse("**/Cargo.toml").unwrap();
    assert!(any_cargo.matches("Cargo.toml"));
    assert!(any_cargo.matches("crates/a/Cargo.toml"));
    assert!(!any_cargo.matches("crates/a/Cargo.lock"));

    let nested_rs = DeltaGlob::parse("src/**/*.rs").unwrap();
    assert!(nested_rs.matches("src/lib.rs"));
    assert!(nested_rs.matches("src/a/b/mod.rs"));
    assert!(!nested_rs.matches("src/a/b/mod.md"));

    let all = DeltaGlob::parse("**").unwrap();
    assert!(all.matches("README.md"));
    assert!(all.matches("a/b/c"));

    let single = DeltaGlob::parse("src/?.rs").unwrap();
    assert!(single.matches("src/a.rs"));
    assert!(!single.matches("src/ab.rs"));

    let class = DeltaGlob::parse("src/[a-c]_[!0-9]_[a-].rs").unwrap();
    assert!(class.matches("src/b_x_-.rs"));
    assert!(class.matches("src/a_z_a.rs"));
    assert!(!class.matches("src/d_x_a.rs"));
    assert!(!class.matches("src/a_5_a.rs"));

    let caret_neg = DeltaGlob::parse("src/[^x].rs").unwrap();
    assert!(caret_neg.matches("src/y.rs"));
    assert!(!caret_neg.matches("src/x.rs"));
}

#[test]
fn glob_class_edges_and_malformed_paths_are_pinned() {
    for pattern in ["[a-", "x[a-"] {
        assert_eq!(
            DeltaGlob::parse(pattern),
            Err(GlobError::UnclosedClass),
            "{pattern}"
        );
    }
    // (glob, path, matches): a range after a literal prefix, a one-character
    // range, and the path shapes refused by the empty-part check alone.
    let cases = [
        ("abc[x-z]", "abcy", true),
        ("abc[x-z]", "abcw", false),
        ("[a-a]", "a", true),
        ("[a-a]", "b", false),
        ("**", "a", true),
        ("**", "", false),
        ("**", "/a", false),
        ("**", "a/", false),
        ("**", "a//b", false),
    ];
    for (glob, path, expected) in cases {
        let parsed = DeltaGlob::parse(glob).unwrap();
        assert_eq!(parsed.matches(path), expected, "{glob} on {path:?}");
    }
}

#[test]
fn gate_read_input_truncation_flag_is_strictly_greater_than_listed() {
    for (total, truncated) in [(1, false), (2, true)] {
        let plan = GateReadPlan::Delta {
            since_head: HEAD_A.into(),
            current_head: HEAD_B.into(),
            changed_files: vec!["src/lib.rs".into()],
            changed_files_total: total,
            standing_findings: Vec::new(),
            carried_findings: Vec::new(),
        };
        let GateReadInput::Delta {
            changed_files_truncated,
            ..
        } = plan.to_input("/tmp/e1.patch".into())
        else {
            panic!("a delta plan projects a delta input");
        };
        assert_eq!(changed_files_truncated, truncated, "total {total}");
    }
}

#[test]
fn policy_deserialization_and_validation() {
    let full: GateReadPolicy = serde_json::from_value(json!({"mode": "full"})).unwrap();
    assert!(!full.is_delta());
    assert_eq!(
        serde_json::to_value(&full).unwrap(),
        json!({"mode": "full"})
    );

    let delta: GateReadPolicy = serde_json::from_value(json!({
        "mode": "delta",
        "delta_files_gt": 25,
        "delta_touches": ["contracts/**", "policy/**"]
    }))
    .unwrap();
    assert!(delta.is_delta());
    assert_eq!(delta.delta_files_gt, Some(25));
    assert_eq!(delta.delta_touches.len(), 2);
    assert_eq!(
        serde_json::to_value(&delta).unwrap(),
        json!({
            "mode": "delta",
            "delta_files_gt": 25,
            "delta_touches": ["contracts/**", "policy/**"]
        })
    );

    let err = serde_json::from_value::<GateReadPolicy>(json!({
        "mode": "delta",
        "delta_files_gt": 0
    }))
    .unwrap_err()
    .to_string();
    assert!(err.contains("at least 1"), "{err}");

    let err = serde_json::from_value::<GateReadPolicy>(json!({
        "mode": "full",
        "delta_files_gt": 10
    }))
    .unwrap_err()
    .to_string();
    assert!(err.contains("delta_files_gt"), "{err}");

    for bad_full in [
        json!({"mode": "full", "delta_touches": ["policy/**"]}),
        json!({"mode": "full", "delta_touches": []}),
        json!({"mode": "full", "delta_touches": null}),
        json!({"mode": "full", "delta_files_gt": null}),
    ] {
        assert!(
            serde_json::from_value::<GateReadPolicy>(bad_full.clone()).is_err(),
            "expected refusal for {bad_full}"
        );
    }
    let err = GateReadPolicy::try_from(
        serde_json::from_value::<RawGateReadPolicy>(json!({
            "mode": "full",
            "delta_touches": []
        }))
        .unwrap(),
    )
    .unwrap_err();
    assert_eq!(
        err,
        GateReadPolicyError::DeltaOptionOnFull {
            field: "delta_touches"
        }
    );

    let err = serde_json::from_value::<GateReadPolicy>(json!({
        "mode": "delta",
        "delta_touches": ["../escape"]
    }))
    .unwrap_err()
    .to_string();
    assert!(err.contains("invalid glob"), "{err}");

    assert!(serde_json::from_value::<GateReadPolicy>(json!({
        "mode": "delta",
        "extra_field": true
    }))
    .is_err());
}

#[test]
fn trigger_and_mode_strings_match_closed_vocabulary() {
    assert_eq!(GateReadMode::Full.as_str(), "full");
    assert_eq!(GateReadMode::Delta.as_str(), "delta");
    let cases = [
        (WholeReadTrigger::FirstVisit, "first_visit"),
        (WholeReadTrigger::MissingPriorHead, "missing_prior_head"),
        (WholeReadTrigger::UnreadableGit, "unreadable_git"),
        (WholeReadTrigger::AncestorLost, "ancestor_lost"),
        (WholeReadTrigger::WorktreeDirty, "worktree_dirty"),
        (WholeReadTrigger::DeltaFilesGt, "delta_files_gt"),
        (WholeReadTrigger::DeltaTouches, "delta_touches"),
        (WholeReadTrigger::DeltaBytesGt, "delta_bytes_gt"),
        (WholeReadTrigger::DeltaIncomplete, "delta_incomplete"),
    ];
    for (trigger, word) in cases {
        assert_eq!(trigger.as_str(), word);
        assert_eq!(trigger.to_string(), word);
    }
}

#[test]
fn plan_gate_read_covers_all_triggers_and_exact_gt_boundary() {
    let policy = delta_policy(Some(2), &["contracts/**", "policy/**"]);
    let (prior, finding) = prior_with_finding();

    // 1. first_visit
    let p = plan_gate_read(
        &policy,
        None,
        GitDiffObservation::HeadOnly {
            current_head: Some(HEAD_A.into()),
            worktree_dirty: false,
        },
    );
    assert_eq!(p.mode(), GateReadMode::Full);
    assert_eq!(
        p,
        GateReadPlan::Full {
            trigger: WholeReadTrigger::FirstVisit,
            since_head: None,
            current_head: Some(HEAD_A.into()),
            worktree_dirty: false,
        }
    );

    // 2. missing_prior_head (None or malformed)
    let no_head = PriorGateVerdict {
        head: None,
        has_covered: true,
        findings_readable: true,
        worktree_dirty: false,
        findings: vec![],
    };
    assert_eq!(
        plan_gate_read(&policy, Some(&no_head), GitDiffObservation::Unreadable),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::MissingPriorHead,
            since_head: None,
            current_head: None,
            worktree_dirty: true,
        }
    );
    let bad_head = PriorGateVerdict {
        head: Some("not-a-sha".into()),
        has_covered: true,
        findings_readable: true,
        worktree_dirty: false,
        findings: vec![],
    };
    assert_eq!(
        plan_gate_read(
            &policy,
            Some(&bad_head),
            GitDiffObservation::HeadOnly {
                current_head: Some(HEAD_B.into()),
                worktree_dirty: false,
            }
        ),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::MissingPriorHead,
            since_head: None,
            current_head: Some(HEAD_B.into()),
            worktree_dirty: false,
        }
    );

    // 3. unreadable_git
    assert_eq!(
        plan_gate_read(&policy, Some(&prior), GitDiffObservation::Unreadable),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::UnreadableGit,
            since_head: Some(HEAD_A.into()),
            current_head: None,
            worktree_dirty: true,
        }
    );
    assert_eq!(
        plan_gate_read(
            &policy,
            Some(&prior),
            GitDiffObservation::HeadOnly {
                current_head: Some(HEAD_B.into()),
                worktree_dirty: false,
            }
        ),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::UnreadableGit,
            since_head: Some(HEAD_A.into()),
            current_head: Some(HEAD_B.into()),
            worktree_dirty: true,
        }
    );

    // 4. ancestor_lost
    assert_eq!(
        plan_gate_read(
            &policy,
            Some(&prior),
            GitDiffObservation::AncestorLost {
                current_head: HEAD_B.into(),
                worktree_dirty: false,
            }
        ),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::AncestorLost,
            since_head: Some(HEAD_A.into()),
            current_head: Some(HEAD_B.into()),
            worktree_dirty: false,
        }
    );

    // 5. delta_touches (even if also exceeding delta_files_gt)
    assert_eq!(
        plan_gate_read(
            &policy,
            Some(&prior),
            GitDiffObservation::Delta {
                current_head: HEAD_B.into(),
                changed_files: vec![
                    "src/a.rs".into(),
                    "src/b.rs".into(),
                    "contracts/foo.json".into(),
                ],
                patch: PatchObservation::Complete,
            }
        ),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaTouches,
            since_head: Some(HEAD_A.into()),
            current_head: Some(HEAD_B.into()),
            worktree_dirty: false,
        }
    );

    // 6. delta_files_gt: EXACT `>` vs `>=` boundary!
    let at_limit = plan_gate_read(
        &policy,
        Some(&prior),
        GitDiffObservation::Delta {
            current_head: HEAD_B.into(),
            changed_files: vec!["src/a.rs".into(), "src/b.rs".into()],
            patch: PatchObservation::Complete,
        },
    );
    assert_eq!(at_limit.mode(), GateReadMode::Delta);
    assert_eq!(
        at_limit,
        GateReadPlan::Delta {
            since_head: HEAD_A.into(),
            current_head: HEAD_B.into(),
            changed_files: vec!["src/a.rs".into(), "src/b.rs".into()],
            changed_files_total: 2,
            standing_findings: vec![finding.clone()],
            carried_findings: Vec::new(),
        }
    );

    assert_eq!(
        plan_gate_read(
            &policy,
            Some(&prior),
            GitDiffObservation::Delta {
                current_head: HEAD_B.into(),
                changed_files: vec!["src/a.rs".into(), "src/b.rs".into(), "src/c.rs".into()],
                patch: PatchObservation::Complete,
            }
        ),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaFilesGt,
            since_head: Some(HEAD_A.into()),
            current_head: Some(HEAD_B.into()),
            worktree_dirty: false,
        }
    );

    // 7. Empty delta works cleanly without crashing.
    assert_eq!(
        plan_gate_read(
            &policy,
            Some(&prior),
            GitDiffObservation::Delta {
                current_head: HEAD_A.into(),
                changed_files: vec![],
                patch: PatchObservation::Complete,
            }
        ),
        GateReadPlan::Delta {
            since_head: HEAD_A.into(),
            current_head: HEAD_A.into(),
            changed_files: vec![],
            changed_files_total: 0,
            standing_findings: vec![finding],
            carried_findings: Vec::new(),
        }
    );

    // 8. Truncation beyond MAX_CHANGED_FILES_LIST when no delta_files_gt cap is set.
    let unlimited = delta_policy(None, &[]);
    let many: Vec<String> = (0..120).map(|i| format!("src/f{i:03}.rs")).collect();
    let big_delta = plan_gate_read(
        &unlimited,
        Some(&prior),
        GitDiffObservation::Delta {
            current_head: SHA256_HEAD.into(),
            changed_files: many,
            patch: PatchObservation::Complete,
        },
    );
    match big_delta {
        GateReadPlan::Delta {
            changed_files,
            changed_files_total,
            ..
        } => {
            assert_eq!(changed_files.len(), MAX_CHANGED_FILES_LIST);
            assert_eq!(changed_files_total, 120);
        }
        other => panic!("expected Delta, got {other:?}"),
    }
}

#[test]
fn gate_read_record_round_trip_and_refusals() {
    let finding = sample_finding("f1", "src/lib.rs", "medium", true);
    let prior = PriorGateVerdict {
        head: Some(HEAD_A.into()),
        has_covered: true,
        findings_readable: true,
        worktree_dirty: false,
        findings: vec![finding.clone()],
    };

    assert_eq!(
        GateReadRecord::read(&json!({"effect_id": "e1"})).unwrap(),
        None
    );

    let full_plan = GateReadPlan::Full {
        trigger: WholeReadTrigger::AncestorLost,
        since_head: Some(HEAD_A.into()),
        current_head: Some(HEAD_B.into()),
        worktree_dirty: false,
    };
    let full_rec = full_plan.to_record();
    assert_eq!(full_rec.mode(), GateReadMode::Full);
    assert_eq!(full_rec.trigger(), Some(WholeReadTrigger::AncestorLost));
    let payload = json!({"gate_read": full_rec});
    assert_eq!(
        GateReadRecord::read(&payload).unwrap(),
        Some(full_rec.clone())
    );
    assert_eq!(
        GateReadPlan::from_record(&full_rec, Some(&prior)),
        Ok(full_plan)
    );

    let delta_plan = GateReadPlan::Delta {
        since_head: HEAD_A.into(),
        current_head: HEAD_B.into(),
        changed_files: vec!["src/lib.rs".into()],
        changed_files_total: 1,
        standing_findings: vec![finding.clone()],
        carried_findings: Vec::new(),
    };
    let delta_rec = delta_plan.to_record();
    assert_eq!(delta_rec.mode(), GateReadMode::Delta);
    assert_eq!(delta_rec.trigger(), None);
    let payload = json!({"gate_read": delta_rec});
    assert_eq!(
        GateReadRecord::read(&payload).unwrap(),
        Some(delta_rec.clone())
    );
    assert_eq!(
        GateReadPlan::from_record(&delta_rec, Some(&prior)),
        Ok(delta_plan)
    );
    assert_eq!(
        GateReadPlan::from_record(&delta_rec, None),
        Err(GateReadRecordError::InvalidFindingPartition)
    );

    let bad_cases = [
        json!({"gate_read": null}),
        json!({"gate_read": {"mode": "full"}}),
        json!({"gate_read": {"mode": "full", "trigger": "first_visit", "changed_files": []}}),
        json!({"gate_read": {"mode": "full", "trigger": "first_visit", "changed_files_total": 0}}),
        json!({"gate_read": {"mode": "full", "trigger": "first_visit", "standing_findings": []}}),
        json!({"gate_read": {"mode": "full", "trigger": "first_visit", "carried_findings": []}}),
        json!({"gate_read": {"mode": "delta", "trigger": "first_visit", "since_head": HEAD_A, "current_head": HEAD_B, "changed_files": [], "changed_files_total": 0, "standing_findings": []}}),
        json!({"gate_read": {"mode": "delta", "since_head": HEAD_A}}),
        json!({"gate_read": {"mode": "delta", "since_head": HEAD_A, "current_head": HEAD_B, "changed_files": ["a.rs", "b.rs"], "changed_files_total": 1, "standing_findings": []}}),
        json!({"gate_read": {"mode": "full", "trigger": "first_visit", "current_head": "ZZZZ"}}),
        json!({"gate_read": {"mode": "full", "trigger": "first_visit", "since_head": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}}),
        json!({"gate_read": {"mode": "full", "trigger": "first_visit", "changed_files": null}}),
        json!({"gate_read": {"mode": "full", "trigger": "first_visit", "since_head": null}}),
        json!({"gate_read": {"mode": "full", "trigger": "first_visit", "worktree_dirty": null}}),
        json!({"gate_read": {"mode": "delta", "since_head": HEAD_A, "current_head": HEAD_B, "changed_files": null, "changed_files_total": 0, "standing_findings": []}}),
        json!({"gate_read": {"mode": "delta", "since_head": HEAD_A, "current_head": HEAD_B, "worktree_dirty": false, "changed_files": [], "changed_files_total": 0, "standing_findings": []}}),
        json!({"gate_read": {"mode": "delta", "since_head": HEAD_A, "current_head": HEAD_B, "changed_files": [""], "changed_files_total": 1, "standing_findings": []}}),
    ];
    for bad in bad_cases {
        assert!(
            GateReadRecord::read(&bad).is_err(),
            "expected error for {bad}"
        );
    }
}

#[test]
fn worktree_dirty_forces_full_and_gate_read_input_round_trips_typed() {
    let policy: GateReadPolicy = serde_json::from_value(json!({"mode": "delta"})).unwrap();
    let (prior, finding) = prior_with_finding();
    let dirty_plan = plan_gate_read(
        &policy,
        Some(&prior),
        GitDiffObservation::WorktreeDirty {
            current_head: HEAD_A.into(),
        },
    );
    assert_eq!(
        dirty_plan,
        GateReadPlan::Full {
            trigger: WholeReadTrigger::WorktreeDirty,
            since_head: Some(HEAD_A.into()),
            current_head: Some(HEAD_A.into()),
            worktree_dirty: true,
        }
    );
    assert_eq!(WholeReadTrigger::WorktreeDirty.as_str(), "worktree_dirty");

    let full_input = dirty_plan.to_input("/unused.patch".into());
    let full_json = serde_json::to_value(&full_input).unwrap();
    assert_eq!(full_json["mode"], "full");
    assert_eq!(full_json["trigger"], "worktree_dirty");
    assert_eq!(
        serde_json::from_value::<GateReadInput>(full_json).unwrap(),
        full_input
    );

    let delta_plan = GateReadPlan::Delta {
        since_head: HEAD_A.into(),
        current_head: HEAD_B.into(),
        changed_files: vec!["src/lib.rs".into()],
        changed_files_total: 2,
        standing_findings: vec![finding],
        carried_findings: Vec::new(),
    };
    let delta_input = delta_plan.to_input("/tmp/e1.patch".into());
    let delta_json = serde_json::to_value(&delta_input).unwrap();
    assert_eq!(delta_json["mode"], "delta");
    assert_eq!(delta_json["changed_files_truncated"], true);
    assert_eq!(
        serde_json::from_value::<GateReadInput>(delta_json).unwrap(),
        delta_input
    );
    assert!(serde_json::from_value::<GateReadInput>(json!({
        "mode": "full",
        "trigger": "first_visit",
        "unknown": 1
    }))
    .is_err());
}

fn settled_gate_events(
    phase: &str,
    effect_id: &str,
    result: serde_json::Value,
    decision: serde_json::Value,
) -> Vec<crate::EventEnvelope> {
    let ev = |t, p| EnvelopeBuilder::new(t, p).run("run-1").build();
    vec![
        ev(
            EventType::EffectRequested,
            json!({"effect_id": effect_id, "phase": phase, "seat": phase}),
        ),
        ev(
            EventType::EffectSucceeded,
            json!({"effect_id": effect_id, "result": result}),
        ),
        ev(EventType::TransitionDecided, decision),
    ]
}

fn stage_scoped_verdict_events(f_a: &Finding) -> Vec<crate::EventEnvelope> {
    let ev = |t, p| EnvelopeBuilder::new(t, p).run("run-1").build();
    let mut events = vec![
        ev(EventType::PhaseEntered, json!({"phase": "stage_a__review"})),
        ev(EventType::EffectRequested, json!({"effect_id": "e0"})),
        ev(
            EventType::TransitionDecided,
            json!({"from": "stage_a__review", "result": "fail"}),
        ),
        ev(
            EventType::EffectRequested,
            json!({"effect_id": "e0b", "phase": "stage_a__review"}),
        ),
        ev(EventType::EffectSucceeded, json!({"effect_id": "e0b"})),
    ];
    events.extend(settled_gate_events(
        "stage_a__review",
        "e1",
        json!({
            "result": "fail",
            "checked_head": HEAD_A,
            "covered": {"kind": "head", "head_digest": SITE_HEX, "dirty": true},
            "findings": [f_a.clone()]
        }),
        json!({"from": "stage_a__review", "result": "fail", "next": "stage_a__implement"}),
    ));
    events.extend(settled_gate_events(
        "analyze",
        "e2",
        json!({"result": "revise", "covered": {"kind": "head", "head": HEAD_B, "dirty": true}}),
        json!({"from": "analyze", "result": "revise", "next": "specify"}),
    ));
    events.extend(settled_gate_events(
        "legacy",
        "e3",
        json!({"result": "fail"}),
        json!({"from": "legacy", "result": "fail", "inputs": {"reviewed_heads": {"default": HEAD_C}}}),
    ));
    events.extend(settled_gate_events(
        "multi",
        "e4",
        json!({"result": "fail"}),
        json!({"from": "multi", "result": "fail", "inputs": {"reviewed_heads": {"r1": HEAD_A, "r2": HEAD_B}}}),
    ));
    events.extend(settled_gate_events(
        "stage_a__review",
        "e5",
        json!({"result": "pass", "checked_head": HEAD_C}),
        json!({"from": "stage_a__review", "result": "__schema-invalid__", "problem": "bad"}),
    ));
    events.push(ev(
        EventType::EffectRequested,
        json!({"effect_id": "e6", "phase": "stage_b__review", "seat": "stage_b__review"}),
    ));
    events.push(ev(
        EventType::EffectSucceeded,
        json!({"effect_id": "e6", "result": {"result": "fail", "checked_head": HEAD_C}}),
    ));
    events.push(ev(
        EventType::TransitionDecided,
        json!({"from": "stage_a__implement", "result": "done", "next": "stage_a__review"}),
    ));

    events
}

#[test]
fn prior_verdict_is_strictly_stage_scoped_and_ignores_unsettled_or_problem_decisions() {
    let f_a = sample_finding("stage-a-bug", "src/a.rs", "high", false);
    let events = stage_scoped_verdict_events(&f_a);
    assert_eq!(
        prior_verdict(&events, "stage_a__review"),
        Some(PriorGateVerdict {
            head: Some(HEAD_A.into()),
            has_covered: true,
            findings_readable: true,
            worktree_dirty: true,
            findings: vec![f_a.clone()],
        })
    );
    assert_eq!(
        prior_verdict_before_effect(&events, "stage_a__review", "missing-effect"),
        Some(PriorGateVerdict {
            head: Some(HEAD_A.into()),
            has_covered: true,
            findings_readable: true,
            worktree_dirty: true,
            findings: vec![f_a.clone()],
        })
    );
    assert_eq!(prior_verdict(&events, "stage_b__review"), None);
    assert_eq!(
        prior_verdict(&events, "analyze"),
        Some(PriorGateVerdict {
            head: Some(HEAD_B.into()),
            has_covered: true,
            findings_readable: true,
            worktree_dirty: true,
            findings: vec![]
        })
    );
    assert_eq!(
        prior_verdict(&events, "legacy"),
        Some(PriorGateVerdict {
            head: Some(HEAD_C.into()),
            has_covered: false,
            findings_readable: true,
            worktree_dirty: true,
            findings: vec![]
        })
    );
    assert_eq!(
        prior_verdict(&events, "multi"),
        Some(PriorGateVerdict {
            head: None,
            has_covered: false,
            findings_readable: true,
            worktree_dirty: true,
            findings: vec![]
        })
    );
    assert_eq!(
        prior_verdict_before_effect(&events, "stage_a__review", "e1"),
        None
    );
    assert_eq!(
        prior_verdict_before_effect(&events, "stage_a__review", "e5"),
        Some(PriorGateVerdict {
            head: Some(HEAD_A.into()),
            has_covered: true,
            findings_readable: true,
            worktree_dirty: true,
            findings: vec![f_a]
        })
    );
}

#[test]
fn prior_worktree_dirty_and_incomplete_patch_observations_force_full() {
    let policy = delta_policy(Some(10), &["contracts/**"]);
    let dirty_prior = PriorGateVerdict {
        head: Some(HEAD_A.into()),
        has_covered: true,
        findings_readable: true,
        worktree_dirty: true,
        findings: vec![sample_finding("f", "src/lib.rs", "low", false)],
    };
    let clean_prior = PriorGateVerdict {
        head: Some(HEAD_A.into()),
        has_covered: true,
        findings_readable: true,
        worktree_dirty: false,
        findings: vec![sample_finding("f", "src/lib.rs", "low", false)],
    };

    // Prior visit saw a dirty tree -> clean current tree still forces full(worktree_dirty),
    // recording worktree_dirty: false on this clean visit so a third clean visit qualifies for delta.
    assert_delta_falls_back_to_full(
        &policy,
        &dirty_prior,
        "src/lib.rs",
        PatchObservation::Complete,
        WholeReadTrigger::WorktreeDirty,
    );

    // Binary / -diff non-text files force full(delta_incomplete).
    assert_delta_falls_back_to_full(
        &policy,
        &clean_prior,
        "src/secret.rs",
        PatchObservation::IncompleteBinary,
        WholeReadTrigger::DeltaIncomplete,
    );

    // Patch exceeding 256 KiB cap forces full(delta_bytes_gt).
    assert_delta_falls_back_to_full(
        &policy,
        &clean_prior,
        "src/big.rs",
        PatchObservation::ExceedsMaxBytes,
        WholeReadTrigger::DeltaBytesGt,
    );
}

fn assert_delta_falls_back_to_full(
    policy: &GateReadPolicy,
    prior: &PriorGateVerdict,
    changed_file: &str,
    patch: PatchObservation,
    trigger: WholeReadTrigger,
) {
    assert_eq!(
        plan_gate_read(
            policy,
            Some(prior),
            GitDiffObservation::Delta {
                current_head: HEAD_B.into(),
                changed_files: vec![changed_file.into()],
                patch,
            },
        ),
        GateReadPlan::Full {
            trigger,
            since_head: Some(HEAD_A.into()),
            current_head: Some(HEAD_B.into()),
            worktree_dirty: false,
        }
    );
}

#[test]
fn prior_verdict_tracks_requested_dirty_flag_and_last_effect_occurrence() {
    let ev = |t, p| EnvelopeBuilder::new(t, p).run("run-1").build();
    let f1 = sample_finding("f1", "src/a.rs", "high", false);
    let events = vec![
        ev(
            EventType::EffectRequested,
            json!({
                "effect_id": "e1",
                "phase": "review",
                "seat": "review",
                "gate_read": {
                    "mode": "full",
                    "trigger": "first_visit",
                    "current_head": HEAD_A,
                    "worktree_dirty": true
                }
            }),
        ),
        ev(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "e1",
                "result": {
                    "result": "residual",
                    "covered": {"kind": "head", "head": HEAD_A, "dirty": false},
                    "findings": [f1]
                }
            }),
        ),
        ev(
            EventType::TransitionDecided,
            json!({"from": "review", "result": "residual", "next": "implement"}),
        ),
        // Second clean delta request/settle
        ev(
            EventType::EffectRequested,
            json!({
                "effect_id": "e2",
                "phase": "review",
                "seat": "review",
                "gate_read": {
                    "mode": "delta",
                    "since_head": HEAD_A,
                    "current_head": HEAD_B,
                    "changed_files": ["src/a.rs"],
                    "changed_files_total": 1,
                    "standing_findings": []
                }
            }),
        ),
        ev(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "e2",
                "result": {
                    "result": "residual",
                    "covered": {"kind": "head", "head": HEAD_B, "dirty": false}
                }
            }),
        ),
        ev(
            EventType::TransitionDecided,
            json!({"from": "review", "result": "residual", "next": "implement"}),
        ),
        // Repeated effect_id (operator retry of deduplicates effect) with malformed gate_read fails closed
        ev(
            EventType::EffectRequested,
            json!({
                "effect_id": "e2",
                "phase": "review",
                "seat": "review",
                "gate_read": {"mode": "invalid"}
            }),
        ),
    ];

    // Before first e2? Wait: rposition stops at the LAST e2, which is AFTER e2 settled!
    let before_last_e2 = prior_verdict_before_effect(&events, "review", "e2").unwrap();
    assert_eq!(before_last_e2.head.as_deref(), Some(HEAD_B));
    assert!(!before_last_e2.worktree_dirty);

    // Before e1: no prior verdict.
    assert_eq!(prior_verdict_before_effect(&events, "review", "e1"), None);

    // Prefix up to first e2 sees dirty e1 even though covered.dirty was false.
    let after_e1 = prior_verdict(&events[..3], "review").unwrap();
    assert_eq!(after_e1.head.as_deref(), Some(HEAD_A));
    assert!(after_e1.worktree_dirty);
    assert_eq!(after_e1.findings, vec![f1]);

    // Malformed gate_read on effect/requested fails closed as dirty.
    let mut bad_events = events;
    bad_events.push(ev(
        EventType::EffectSucceeded,
        json!({
            "effect_id": "e2",
            "result": {
                "result": "residual",
                "covered": {"kind": "head", "head": HEAD_C, "dirty": false}
            }
        }),
    ));
    bad_events.push(ev(
        EventType::TransitionDecided,
        json!({"from": "review", "result": "residual", "next": "implement"}),
    ));
    let after_bad = prior_verdict(&bad_events, "review").unwrap();
    assert_eq!(after_bad.head.as_deref(), Some(HEAD_C));
    assert!(after_bad.worktree_dirty);
}

#[test]
fn malformed_prior_covered_or_findings_reads_whole_instead_of_dropping() {
    let f1 = sample_finding("f1", "src/a.rs", "high", false);
    let verdict = |result: serde_json::Value| {
        let decision = json!({"from": "review", "result": "residual", "next": "implement"});
        prior_verdict(
            &settled_gate_events("review", "e1", result, decision),
            "review",
        )
        .unwrap()
    };
    let clean_covered = json!({"kind": "head", "head": HEAD_A, "dirty": false});
    assert_eq!(
        verdict(json!({"result": "residual", "covered": clean_covered, "findings": [f1]})),
        PriorGateVerdict {
            head: Some(HEAD_A.into()),
            has_covered: true,
            findings_readable: true,
            worktree_dirty: false,
            findings: vec![f1.clone()],
        }
    );
    let malformed = [
        (
            json!({"result": "residual", "checked_head": HEAD_A, "covered": {"kind": "bogus"}, "findings": [f1]}),
            WholeReadTrigger::UnkeyedResult,
        ),
        (
            json!({"result": "residual", "covered": clean_covered, "checked_head": HEAD_A, "findings": [{"id": "x"}]}),
            WholeReadTrigger::UnplaceableFinding,
        ),
        (
            json!({"result": "residual", "covered": clean_covered, "checked_head": HEAD_A, "findings": null}),
            WholeReadTrigger::UnplaceableFinding,
        ),
    ];
    for (result, trigger) in malformed {
        let prior = verdict(result);
        assert!(prior.worktree_dirty);
        assert_delta_falls_back_to_full(
            &delta_policy(None, &[]),
            &prior,
            "src/a.rs",
            PatchObservation::Complete,
            trigger,
        );
    }
}

#[test]
fn legacy_and_security_verdicts_take_whole_reads_even_with_a_reviewed_head() {
    let findings = [sample_finding("security", "src/a.rs", "high", true)];
    let covered = json!({"kind": "head", "head": HEAD_A, "dirty": false});
    for (result, trigger) in [
        (
            json!({"result": "residual", "checked_head": HEAD_A}),
            WholeReadTrigger::UnkeyedResult,
        ),
        (
            json!({"result": "security-hold", "covered": covered, "findings": findings}),
            WholeReadTrigger::StandingSecurity,
        ),
    ] {
        let decision = json!({"from": "review", "result": "residual", "next": "implement"});
        let events = settled_gate_events("review", "e1", result, decision);
        let prior = prior_verdict(&events, "review").unwrap();
        assert_eq!(prior.head.as_deref(), Some(HEAD_A));
        assert_delta_falls_back_to_full(
            &delta_policy(None, &[]),
            &prior,
            "src/a.rs",
            PatchObservation::Complete,
            trigger,
        );
    }
}

#[test]
fn return_threshold_and_unplaceable_blockers_force_whole_reads() {
    use crate::policy::Severity;
    let (prior, _) = prior_with_finding();
    let plan = plan_gate_read(
        &delta_policy(None, &[]),
        Some(&prior),
        GitDiffObservation::Delta {
            current_head: HEAD_B.into(),
            changed_files: vec!["src/lib.rs".into()],
            patch: PatchObservation::Complete,
        },
    );
    let outside = |_: &Finding| FindingPlacement::Outside {
        translated_line: 50u64.try_into().unwrap(),
    };
    for (threshold, wanted) in [
        (None, WholeReadTrigger::OutsideThreshold),
        (Some(Severity::High), WholeReadTrigger::OutsideThreshold),
    ] {
        assert_eq!(
            plan.clone()
                .place_findings(threshold, outside)
                .to_record()
                .trigger(),
            Some(wanted)
        );
    }
    assert_eq!(
        plan.clone()
            .place_findings(None, |_| FindingPlacement::Unplaceable)
            .to_record()
            .trigger(),
        Some(WholeReadTrigger::UnplaceableFinding)
    );
    assert_eq!(
        plan.place_findings(Some(Severity::Critical), outside)
            .to_record()
            .trigger(),
        Some(WholeReadTrigger::OutsideThreshold)
    );
    let low = PriorGateVerdict {
        findings: vec![sample_finding("low", "src/lib.rs", "low", false)],
        ..prior
    };
    let plan = plan_gate_read(
        &delta_policy(None, &[]),
        Some(&low),
        GitDiffObservation::Delta {
            current_head: HEAD_B.into(),
            changed_files: vec!["src/other.rs".into()],
            patch: PatchObservation::Complete,
        },
    );
    assert_eq!(
        plan.clone()
            .place_findings(Some(Severity::Low), outside)
            .to_record()
            .trigger(),
        Some(WholeReadTrigger::OutsideThreshold)
    );
    let carried = plan.place_findings(Some(Severity::Critical), outside);
    assert_eq!(
        GateReadPlan::from_record(&carried.to_record(), Some(&low)),
        Ok(carried)
    );
}

#[test]
fn an_opted_verdict_binds_reported_findings_to_each_declared_residual_input() {
    use crate::findings::{bind_gate_read, ResidualInput, ResidualPair, WordRefusal};
    use crate::policy::Severity;
    let pair = ResidualPair::declared_in(&["has_security_residual", "max_residual_severity"]);
    let record = |finding, inputs| json!({"findings": [finding], "inputs": inputs});
    let security = record(
        sample_finding("security", "src/a.rs", "high", true),
        json!({"max_residual_severity": "high", "has_security_residual": false}),
    );
    assert_eq!(
        bind_gate_read(security.as_object().unwrap(), "security-hold", pair),
        Err(WordRefusal::UnderstatedSecurity)
    );
    let finding = sample_finding("f", "src/a.rs", "high", false);
    let residual = record(
        finding.clone(),
        json!({"max_residual_severity":"low","has_security_residual":false}),
    );
    assert_eq!(
        bind_gate_read(residual.as_object().unwrap(), "residual", pair),
        Err(WordRefusal::UnderstatedSeverity {
            reported: Severity::Low,
            required: Severity::High
        })
    );
    let missing = record(finding, json!({"max_residual_severity":"high"}));
    assert_eq!(
        bind_gate_read(missing.as_object().unwrap(), "residual", pair),
        Err(WordRefusal::MissingFindingInput {
            input: ResidualInput::HasSecurityResidual
        })
    );
    assert_eq!(
        bind_gate_read(
            missing.as_object().unwrap(),
            "drift",
            ResidualPair::declared_in(&[] as &[&str])
        ),
        Ok(())
    );
}

#[test]
fn the_return_threshold_uses_the_lowest_backward_severity_rule() {
    use crate::policy::{Machine, Severity};
    let mut table = json!({
        "schema": "forge.phase-machine/v2",
        "phases": ["implement", "correctness", "ship", "done"],
        "initial": "implement",
        "terminal": ["done"],
        "rules": [
            {"id":"WORK", "from":"implement", "result":"done", "next":"correctness", "reason":"ready"},
            {"id":"HARD", "from":"correctness", "result":"residual", "next":"implement", "reason":"hard",
                "when":{"max_residual_severity_above":"high"}},
            {"id":"SOFT", "from":"correctness", "result":"residual", "next":"implement", "reason":"soft",
                "when":{"max_residual_severity_above":"low"}},
            {"id":"FORWARD", "from":"correctness", "result":"clean", "next":"ship", "reason":"advance",
                "when":{"max_residual_severity_above":"none"}},
            {"id":"SHIP", "from":"ship", "result":"done", "next":"done", "reason":"done"},
            {"id":"TERMINAL", "from":"correctness", "result":"clean", "next":"done", "reason":"done"}
        ]
    });
    let machine = Machine::from_table(&table).unwrap();
    assert_eq!(
        machine.gate_return_threshold("correctness"),
        Some(Severity::Medium)
    );
    assert_eq!(machine.gate_return_threshold("missing"), None);
    table["rules"].as_array_mut().unwrap().remove(2);
    let machine = Machine::from_table(&table).unwrap();
    assert_eq!(
        machine.gate_return_threshold("correctness"),
        Some(Severity::Critical)
    );
}

#[test]
fn full_plan_place_findings_is_noop_and_record_validates_all_triggers_and_empty_paths() {
    let full = GateReadPlan::Full {
        trigger: WholeReadTrigger::FirstVisit,
        since_head: None,
        current_head: Some(HEAD_A.into()),
        worktree_dirty: false,
    };
    assert_eq!(
        full.clone()
            .place_findings(None, |_| FindingPlacement::Unplaceable),
        full
    );

    for (name, trigger) in [
        ("clean_prior", WholeReadTrigger::CleanPrior),
        ("standing_security", WholeReadTrigger::StandingSecurity),
        ("unplaceable_finding", WholeReadTrigger::UnplaceableFinding),
        ("outside_threshold", WholeReadTrigger::OutsideThreshold),
        ("missing_prior_head", WholeReadTrigger::MissingPriorHead),
        ("first_visit", WholeReadTrigger::FirstVisit),
        ("unkeyed_result", WholeReadTrigger::UnkeyedResult),
        ("unreadable_git", WholeReadTrigger::UnreadableGit),
        ("ancestor_lost", WholeReadTrigger::AncestorLost),
        ("worktree_dirty", WholeReadTrigger::WorktreeDirty),
        ("delta_files_gt", WholeReadTrigger::DeltaFilesGt),
        ("delta_touches", WholeReadTrigger::DeltaTouches),
        ("delta_bytes_gt", WholeReadTrigger::DeltaBytesGt),
        ("delta_incomplete", WholeReadTrigger::DeltaIncomplete),
    ] {
        assert_eq!(trigger.as_str(), name);
        assert_eq!(trigger.to_string(), name);
    }

    let empty_path_delta = json!({
        "gate_read": {
            "mode": "delta",
            "since_head": HEAD_A,
            "current_head": HEAD_B,
            "changed_files": [""],
            "changed_files_total": 1,
            "standing_findings": []
        }
    });
    assert!(matches!(
        GateReadRecord::read(&empty_path_delta),
        Err(GateReadRecordError::Shape(_))
    ));
}

#[test]
fn delta_base_non_blocking_carries_and_record_carried_field_serialization() {
    use crate::policy::Severity;

    let (prior, _) = prior_with_finding();
    assert_eq!(prior.delta_base(), Some(HEAD_A));
    let unkeyed = PriorGateVerdict {
        has_covered: false,
        ..prior.clone()
    };
    assert_eq!(unkeyed.delta_base(), None);

    let low = PriorGateVerdict {
        findings: vec![sample_finding("low-carry", "src/lib.rs", "low", false)],
        ..prior
    };
    let base_plan = plan_gate_read(
        &delta_policy(None, &[]),
        Some(&low),
        GitDiffObservation::Delta {
            current_head: HEAD_B.into(),
            changed_files: vec!["src/other.rs".into()],
            patch: PatchObservation::Complete,
        },
    );

    let carried_outside = base_plan
        .clone()
        .place_findings(Some(Severity::Medium), |_| FindingPlacement::Outside {
            translated_line: 42u64.try_into().unwrap(),
        });
    assert_eq!(carried_outside.to_record().trigger(), None);
    let outside_json = serde_json::to_value(carried_outside.to_record()).unwrap();
    assert_eq!(
        outside_json["carried_findings"].as_array().unwrap().len(),
        1
    );
    assert_eq!(outside_json["carried_findings"][0]["line"], 42);

    let carried_unplaceable = base_plan
        .clone()
        .place_findings(Some(Severity::Medium), |_| FindingPlacement::Unplaceable);
    assert_eq!(carried_unplaceable.to_record().trigger(), None);
    let unplaceable_json = serde_json::to_value(carried_unplaceable.to_record()).unwrap();
    assert_eq!(
        unplaceable_json["carried_findings"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(unplaceable_json["carried_findings"][0]["line"].is_null());

    let kept_inside =
        base_plan.place_findings(Some(Severity::Medium), |_| FindingPlacement::Inside);
    let inside_json = serde_json::to_value(kept_inside.to_record()).unwrap();
    assert!(inside_json.get("carried_findings").is_none());
}
