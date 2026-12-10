//! Unit and mutation-killing tests for `brokkr_core::approval`
//! (proposed decision 0147, #1608).

use serde_json::{json, Value};

use crate::canonical::sha256_hex;
use crate::envelope::{EventEnvelope, EventType};
use crate::fold::{
    fold, is_late_word, reserved_annotation, reserved_word, skipped_annotations, SkippedAnnotation,
};

use super::*;

const COMMIT_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const COMMIT_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const TREE_A: &str = "1111111111111111111111111111111111111111";
const TREE_B: &str = "2222222222222222222222222222222222222222";
const BUNDLE_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BUNDLE_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const POLICY_A: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const POLICY_B: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const T0: &str = "2026-12-08T10:00:00Z";
const T_EXP: &str = "2026-12-08T11:00:00Z";
const T_BEFORE_EXP: &str = "2026-12-08T10:59:59.999999999Z";
const T_AFTER_EXP: &str = "2026-12-08T11:00:00.000000001Z";

fn id(raw: &str) -> ApprovalId {
    ApprovalId::new(raw).expect("valid approval id")
}

fn scope() -> ApprovalScope {
    ApprovalScope {
        run_id: "run-1608".to_string(),
        action: ApprovalAction::Ship,
        candidate_commit: COMMIT_A.to_string(),
        candidate_tree: TREE_A.to_string(),
        bundle_digest: BUNDLE_A.to_string(),
        policy_digest: POLICY_A.to_string(),
        risk_tier: RiskTier::High,
    }
}

fn approver(who: &str) -> ApproverIdentity {
    ApproverIdentity::new(who, Some("local-cli".into())).expect("valid approver")
}

fn grant(raw_id: &str, who: &str) -> ApprovalGrant {
    ApprovalGrant {
        approval_id: id(raw_id),
        scope: scope(),
        approver: approver(who),
        expires_at: None,
        note: Some("approved for ship".to_string()),
    }
}

fn consume(raw_id: &str, at: &str) -> ApprovalConsumption {
    ApprovalConsumption {
        approval_id: id(raw_id),
        scope: scope(),
        consumed_at: at.to_string(),
        phase: "ship".to_string(),
        note: Some("consumed at ship gate".to_string()),
    }
}

fn approval_envelope(seq: u64, record: &ApprovalRecord) -> EventEnvelope {
    EventEnvelope {
        run_id: "run-1608".to_string(),
        seq,
        event_id: format!("ev-{seq}"),
        event_schema_version: 1,
        event_type: EventType::OperatorCommanded,
        recorded_at: T0.to_string(),
        attempt_id: None,
        causation_id: None,
        correlation_id: "run-1608".to_string(),
        payload: json!({
            "command_id": format!("cmd-{seq}"),
            "command": APPROVAL_COMMAND,
            "operator": "alice",
            "args": serde_json::to_value(record).expect("serialize approval record"),
        }),
        previous_hash: crate::canonical::ZERO_HASH.to_string(),
        event_hash: "e".repeat(64),
    }
}

#[test]
fn value_objects_validate_closed_vocabularies_and_bounds() {
    assert_eq!(ApprovalAction::ALL.len(), 3);
    for action in ApprovalAction::ALL {
        assert_eq!(ApprovalAction::parse(action.as_str()), Some(action));
        assert_eq!(action.to_string(), action.as_str());
    }
    assert_eq!(ApprovalAction::parse("deploy"), None);

    assert_eq!(RiskTier::ALL.len(), 3);
    for tier in RiskTier::ALL {
        assert_eq!(RiskTier::parse(tier.as_str()), Some(tier));
        assert_eq!(tier.to_string(), tier.as_str());
    }
    assert_eq!(RiskTier::parse("critical"), None);

    assert_eq!(ScopeField::RunId.to_string(), "run_id");
    assert_eq!(ScopeField::Action.to_string(), "action");
    assert_eq!(ScopeField::CandidateCommit.to_string(), "candidate_commit");
    assert_eq!(ScopeField::CandidateTree.to_string(), "candidate_tree");
    assert_eq!(ScopeField::BundleDigest.to_string(), "bundle_digest");
    assert_eq!(ScopeField::PolicyDigest.to_string(), "policy_digest");
    assert_eq!(ScopeField::RiskTier.to_string(), "risk_tier");

    assert!(matches!(
        ApprovalId::new(""),
        Err(ApprovalRefusal::InvalidApprovalId { .. })
    ));
    assert!(matches!(
        ApprovalId::new("-bad"),
        Err(ApprovalRefusal::InvalidApprovalId { .. })
    ));
    assert!(matches!(
        ApprovalId::new("a/b"),
        Err(ApprovalRefusal::InvalidApprovalId { .. })
    ));
    assert!(ApprovalId::new("a".repeat(128)).is_ok());
    assert!(matches!(
        ApprovalId::new("a".repeat(129)),
        Err(ApprovalRefusal::InvalidApprovalId { .. })
    ));
    let good = ApprovalId::new("appr_1.2-3").unwrap();
    assert_eq!(good.as_str(), "appr_1.2-3");
    assert_eq!(good.to_string(), "appr_1.2-3");
    let deser_err: Result<ApprovalId, _> = serde_json::from_str("\"-nope\"");
    assert!(deser_err.is_err());
    let deser_ok: ApprovalId = serde_json::from_str("\"appr-ok\"").unwrap();
    assert_eq!(deser_ok.as_str(), "appr-ok");

    let mut sha256_scope = scope();
    sha256_scope.candidate_commit = BUNDLE_A.to_string();
    sha256_scope.candidate_tree = BUNDLE_B.to_string();
    assert!(sha256_scope.validate().is_ok());
}

#[test]
fn scope_approver_verification_and_gate_rule_validation() {
    let mut bad = scope();
    bad.candidate_commit = "A".repeat(40);
    assert_eq!(
        bad.validate(),
        Err(ApprovalRefusal::InvalidDigest {
            field: "candidate_commit",
            value: "A".repeat(40),
        })
    );
    let mut bad_tree = scope();
    bad_tree.candidate_tree = "1234".to_string();
    assert_eq!(
        bad_tree.validate(),
        Err(ApprovalRefusal::InvalidDigest {
            field: "candidate_tree",
            value: "1234".to_string(),
        })
    );
    let mut bad_bundle = scope();
    bad_bundle.bundle_digest = "A".repeat(64);
    assert_eq!(
        bad_bundle.validate(),
        Err(ApprovalRefusal::InvalidDigest {
            field: "bundle_digest",
            value: "A".repeat(64),
        })
    );
    let mut bad_policy = scope();
    bad_policy.policy_digest = "zzzz".to_string();
    assert_eq!(
        bad_policy.validate(),
        Err(ApprovalRefusal::InvalidDigest {
            field: "policy_digest",
            value: "zzzz".to_string(),
        })
    );
    let mut bad_run = scope();
    bad_run.run_id = "   ".to_string();
    assert!(matches!(
        bad_run.validate(),
        Err(ApprovalRefusal::InvalidField {
            field: "run_id",
            ..
        })
    ));
    let mut ctrl_run = scope();
    ctrl_run.run_id = "run\n1".to_string();
    assert!(matches!(
        ctrl_run.validate(),
        Err(ApprovalRefusal::InvalidField {
            field: "run_id",
            ..
        })
    ));
    let mut long_run = scope();
    long_run.run_id = "r".repeat(129);
    assert!(matches!(
        long_run.validate(),
        Err(ApprovalRefusal::InvalidField {
            field: "run_id",
            ..
        })
    ));
}

#[test]
fn approver_and_gate_rule_validation() {
    assert!(matches!(
        ApproverIdentity::new("", None),
        Err(ApprovalRefusal::InvalidField {
            field: "approver_id",
            ..
        })
    ));
    assert!(matches!(
        ApproverIdentity::new("alice ", None),
        Err(ApprovalRefusal::InvalidField {
            field: "approver_id",
            ..
        })
    ));
    assert!(matches!(
        ApproverIdentity::new(" alice", None),
        Err(ApprovalRefusal::InvalidField {
            field: "approver_id",
            ..
        })
    ));
    assert!(matches!(
        ApproverIdentity::new("alice", Some("x".repeat(65))),
        Err(ApprovalRefusal::InvalidField {
            field: "source",
            ..
        })
    ));

    let zero_rule = ApprovalGateRule {
        action: ApprovalAction::Ship,
        risk_tier: RiskTier::High,
        required_approvals: 0,
    };
    assert_eq!(
        zero_rule.validate(),
        Err(ApprovalRefusal::InvalidQuorum { required: 0 })
    );
    let ok_rule = ApprovalGateRule {
        required_approvals: 1,
        ..zero_rule
    };
    assert!(ok_rule.validate().is_ok());
}

#[test]
fn every_single_scope_field_mismatch_refuses_with_exact_field() {
    let base = scope();
    let cases: Vec<(ScopeField, ApprovalScope, String, String)> = vec![
        (
            ScopeField::RunId,
            ApprovalScope {
                run_id: "run-other".into(),
                ..base.clone()
            },
            "run-other".into(),
            base.run_id.clone(),
        ),
        (
            ScopeField::Action,
            ApprovalScope {
                action: ApprovalAction::GateClearance,
                ..base.clone()
            },
            "gate-clearance".into(),
            "ship".into(),
        ),
        (
            ScopeField::CandidateCommit,
            ApprovalScope {
                candidate_commit: COMMIT_B.into(),
                ..base.clone()
            },
            COMMIT_B.into(),
            COMMIT_A.into(),
        ),
        (
            ScopeField::CandidateTree,
            ApprovalScope {
                candidate_tree: TREE_B.into(),
                ..base.clone()
            },
            TREE_B.into(),
            TREE_A.into(),
        ),
        (
            ScopeField::BundleDigest,
            ApprovalScope {
                bundle_digest: BUNDLE_B.into(),
                ..base.clone()
            },
            BUNDLE_B.into(),
            BUNDLE_A.into(),
        ),
        (
            ScopeField::PolicyDigest,
            ApprovalScope {
                policy_digest: POLICY_B.into(),
                ..base.clone()
            },
            POLICY_B.into(),
            POLICY_A.into(),
        ),
        (
            ScopeField::RiskTier,
            ApprovalScope {
                risk_tier: RiskTier::Medium,
                ..base.clone()
            },
            "medium".into(),
            "high".into(),
        ),
    ];

    for (expected_field, drifted, expected_val, found_val) in cases {
        let mut ledger = ApprovalLedger::new();
        ledger.record_grant(grant("a1", "alice"), 1).unwrap();

        let mut c = consume("a1", T0);
        c.scope = drifted.clone();
        assert_eq!(
            ledger.record_consume(c, 2),
            Err(ApprovalRefusal::ScopeMismatch {
                approval_id: id("a1"),
                field: expected_field,
                expected: expected_val.clone(),
                found: found_val.clone(),
            })
        );
        assert_eq!(
            ledger.status_of(&id("a1"), Some(&drifted), Some(T0)),
            Ok(ApprovalStatus::Invalidated {
                field: expected_field,
                expected: expected_val,
                found: found_val,
            })
        );
        assert_eq!(
            ledger.evaluate_quorum(&drifted, 1, T0),
            Err(ApprovalRefusal::QuorumNotMet {
                required: 1,
                valid_distinct: 0,
                expected: Box::new(drifted),
            })
        );
    }
}

#[test]
fn expiry_boundary_enforces_now_ge_expires_at() {
    let mut g = grant("exp-1", "alice");
    g.expires_at = Some(T_EXP.to_string());

    let mut ledger = ApprovalLedger::new();
    ledger.record_grant(g.clone(), 1).unwrap();
    assert_eq!(ledger.get(&id("exp-1")).unwrap().expires_at(), Some(T_EXP));
    assert_eq!(
        ledger.status_of(&id("exp-1"), Some(&scope()), Some(T_BEFORE_EXP)),
        Ok(ApprovalStatus::Active)
    );
    assert!(ledger.evaluate_quorum(&scope(), 1, T_BEFORE_EXP).is_ok());
    assert!(ledger
        .record_consume(consume("exp-1", T_BEFORE_EXP), 2)
        .is_ok());

    let mut at_boundary = ApprovalLedger::new();
    at_boundary.record_grant(g, 1).unwrap();
    assert_eq!(
        at_boundary.status_of(&id("exp-1"), Some(&scope()), Some(T_EXP)),
        Ok(ApprovalStatus::Expired {
            expires_at: T_EXP.to_string()
        })
    );
    assert_eq!(
        at_boundary.evaluate_quorum(&scope(), 1, T_EXP),
        Err(ApprovalRefusal::QuorumNotMet {
            required: 1,
            valid_distinct: 0,
            expected: Box::new(scope()),
        })
    );
    assert_eq!(
        at_boundary.record_consume(consume("exp-1", T_EXP), 2),
        Err(ApprovalRefusal::Expired {
            approval_id: id("exp-1"),
            expires_at: T_EXP.to_string(),
            now: T_EXP.to_string(),
        })
    );
    assert_eq!(
        at_boundary.record_consume(consume("exp-1", T_AFTER_EXP), 3),
        Err(ApprovalRefusal::Expired {
            approval_id: id("exp-1"),
            expires_at: T_EXP.to_string(),
            now: T_AFTER_EXP.to_string(),
        })
    );
    assert_eq!(
        parse_rfc3339_nanos("now", "not-a-timestamp"),
        Err(ApprovalRefusal::InvalidTimestamp {
            field: "now",
            value: "not-a-timestamp".into(),
        })
    );
}

#[test]
fn duplicate_id_single_use_revoke_and_reject_lifecycle() {
    let mut ledger = ApprovalLedger::new();
    ledger.record_grant(grant("a1", "alice"), 1).unwrap();
    assert_eq!(
        ledger.record_grant(grant("a1", "bob"), 2),
        Err(ApprovalRefusal::DuplicateApprovalId {
            approval_id: id("a1")
        })
    );
    let rej_dup = ApprovalRejection {
        approval_id: id("a1"),
        scope: scope(),
        approver: approver("bob"),
        reason: "no".into(),
    };
    assert_eq!(
        ledger.record_reject(rej_dup, 2),
        Err(ApprovalRefusal::DuplicateApprovalId {
            approval_id: id("a1")
        })
    );

    ledger.record_consume(consume("a1", T0), 3).unwrap();
    assert_eq!(
        ledger.status_of(&id("a1"), Some(&scope()), Some(T0)),
        Ok(ApprovalStatus::Consumed {
            consumed_at: T0.to_string(),
            phase: "ship".to_string(),
        })
    );
    assert_eq!(
        ledger.record_consume(consume("a1", T0), 4),
        Err(ApprovalRefusal::AlreadyConsumed {
            approval_id: id("a1")
        })
    );
    assert_eq!(
        ledger.record_revoke(
            ApprovalRevocation {
                approval_id: id("a1"),
                approver: approver("alice"),
                reason: "too late".into(),
            },
            5,
        ),
        Err(ApprovalRefusal::AlreadyConsumed {
            approval_id: id("a1")
        })
    );
}

#[test]
fn revoke_before_consume_and_unknown_id_refusals() {
    let mut ledger = ApprovalLedger::new();
    ledger.record_grant(grant("a2", "bob"), 6).unwrap();
    ledger
        .record_revoke(
            ApprovalRevocation {
                approval_id: id("a2"),
                approver: approver("bob"),
                reason: "withdrawn".into(),
            },
            7,
        )
        .unwrap();
    assert_eq!(
        ledger.status_of(&id("a2"), Some(&scope()), Some(T0)),
        Ok(ApprovalStatus::Revoked {
            revoker_id: "bob".to_string(),
            reason: "withdrawn".to_string(),
        })
    );
    assert_eq!(
        ledger.record_revoke(
            ApprovalRevocation {
                approval_id: id("a2"),
                approver: approver("bob"),
                reason: "again".into(),
            },
            8,
        ),
        Err(ApprovalRefusal::AlreadyRevoked {
            approval_id: id("a2")
        })
    );
    assert_eq!(
        ledger.record_consume(consume("a2", T0), 9),
        Err(ApprovalRefusal::Revoked {
            approval_id: id("a2")
        })
    );

    assert_eq!(
        ledger.record_consume(consume("missing", T0), 10),
        Err(ApprovalRefusal::UnknownApprovalId {
            approval_id: id("missing")
        })
    );
    assert_eq!(
        ledger.record_revoke(
            ApprovalRevocation {
                approval_id: id("missing"),
                approver: approver("alice"),
                reason: "nope".into(),
            },
            11,
        ),
        Err(ApprovalRefusal::UnknownApprovalId {
            approval_id: id("missing")
        })
    );
    assert_eq!(
        ledger.status_of(&id("missing"), None, None),
        Err(ApprovalRefusal::UnknownApprovalId {
            approval_id: id("missing")
        })
    );
}

#[test]
fn explicit_rejection_blocks_exact_scope_but_not_moved_commit() {
    let mut ledger = ApprovalLedger::new();
    let rej = ApprovalRejection {
        approval_id: id("rej-1"),
        scope: scope(),
        approver: approver("carol"),
        reason: "needs changes".into(),
    };
    ledger.record_reject(rej, 12).unwrap();
    assert_eq!(
        ledger.status_of(&id("rej-1"), Some(&scope()), Some(T0)),
        Ok(ApprovalStatus::Rejected {
            reason: "needs changes".into()
        })
    );
    assert_eq!(
        ledger.record_consume(consume("rej-1", T0), 13),
        Err(ApprovalRefusal::Rejected {
            approval_id: id("rej-1")
        })
    );
    assert_eq!(
        ledger.record_revoke(
            ApprovalRevocation {
                approval_id: id("rej-1"),
                approver: approver("carol"),
                reason: "undo".into(),
            },
            14,
        ),
        Err(ApprovalRefusal::Rejected {
            approval_id: id("rej-1")
        })
    );
    ledger.record_grant(grant("a3", "dave"), 15).unwrap();
    assert_eq!(
        ledger.evaluate_quorum(&scope(), 1, T0),
        Err(ApprovalRefusal::ScopeRejected {
            approval_id: id("rej-1"),
            approver_id: "carol".into(),
            reason: "needs changes".into(),
        })
    );

    let mut scope_b = scope();
    scope_b.candidate_commit = COMMIT_B.into();
    scope_b.candidate_tree = TREE_B.into();
    let mut g_b = grant("b1", "dave");
    g_b.scope = scope_b.clone();
    ledger.record_grant(g_b, 16).unwrap();
    let met = ledger.evaluate_quorum(&scope_b, 1, T0).unwrap();
    assert_eq!(met.selected_approval_ids, vec![id("b1")]);
}

fn assert_one_of_two_approvers(ledger: &ApprovalLedger) {
    assert_eq!(
        ledger.evaluate_quorum(&scope(), 2, T0),
        Err(ApprovalRefusal::QuorumNotMet {
            required: 2,
            valid_distinct: 1,
            expected: Box::new(scope()),
        })
    );
}

#[test]
fn distinct_approver_quorum_deduplicates_and_consumes_exact_required_count() {
    let mut ledger = ApprovalLedger::new();
    assert_eq!(
        ledger.evaluate_quorum(&scope(), 0, T0),
        Err(ApprovalRefusal::InvalidQuorum { required: 0 })
    );

    ledger.record_grant(grant("a1", "alice"), 1).unwrap();
    ledger.record_grant(grant("a2", "alice"), 2).unwrap();
    assert_one_of_two_approvers(&ledger);

    ledger.record_grant(grant("b1", "bob"), 3).unwrap();
    ledger.record_grant(grant("c1", "carol"), 4).unwrap();

    let consumed = ledger
        .consume_quorum(&scope(), 2, T0, "ship", Some("quorum met".into()))
        .unwrap();
    assert_eq!(consumed.len(), 2);
    assert_eq!(consumed[0].approval_id, id("a1"));
    assert_eq!(consumed[1].approval_id, id("b1"));
    assert_eq!(ledger.entries().len(), 4);

    let next = ledger.evaluate_quorum(&scope(), 2, T0).unwrap();
    assert_eq!(next.selected_approval_ids, vec![id("a2"), id("c1")]);
}

#[test]
fn journal_event_folding_record_validation_and_reserved_annotation() {
    let g = grant("g1", "alice");
    let rec_grant = ApprovalRecord::Grant(g);
    let rec_consume = ApprovalRecord::Consume(consume("g1", T0));
    let rec_rej = ApprovalRecord::Reject(ApprovalRejection {
        approval_id: id("r1"),
        scope: ApprovalScope {
            candidate_commit: COMMIT_B.into(),
            ..scope()
        },
        approver: approver("bob"),
        reason: "blocked".into(),
    });
    let rec_rev = ApprovalRecord::Revoke(ApprovalRevocation {
        approval_id: id("g2"),
        approver: approver("carol"),
        reason: "revoked".into(),
    });
    assert_eq!(rec_grant.approval_id(), &id("g1"));
    assert_eq!(rec_consume.approval_id(), &id("g1"));
    assert_eq!(rec_rej.approval_id(), &id("r1"));
    assert_eq!(rec_rev.approval_id(), &id("g2"));
    assert!(rec_grant.validate().is_ok());
    assert!(rec_consume.validate().is_ok());
    assert!(rec_rej.validate().is_ok());
    assert!(rec_rev.validate().is_ok());

    let ev1 = approval_envelope(1, &rec_grant);
    let ev2 = approval_envelope(2, &rec_consume);
    let unrelated = EventEnvelope {
        event_type: EventType::RunParked,
        ..ev1.clone()
    };
    let other_cmd = EventEnvelope {
        payload: json!({"command_id": "c", "command": "retry", "operator": "alice", "args": {}}),
        ..ev1.clone()
    };
    let empty_args = EventEnvelope {
        payload: json!({"command_id": "c", "command": APPROVAL_COMMAND, "operator": "alice", "args": {}}),
        ..ev1.clone()
    };
    assert!(read_event(&unrelated).is_none());
    assert!(read_event(&other_cmd).is_none());
    assert!(read_event(&empty_args).is_none());

    let folded =
        ApprovalLedger::fold_events(&[unrelated, other_cmd, empty_args.clone(), ev1.clone(), ev2])
            .unwrap();
    assert_eq!(folded.entries().len(), 1);
    assert_eq!(
        folded.status_of(&id("g1"), Some(&scope()), Some(T0)),
        Ok(ApprovalStatus::Consumed {
            consumed_at: T0.to_string(),
            phase: "ship".to_string(),
        })
    );
    let from_recs = ApprovalLedger::fold_records([rec_grant, rec_consume]).unwrap();
    assert_eq!(from_recs.entries().len(), 1);

    assert!(matches!(
        record::read_args(&json!({"kind": "unknown"})),
        Err(ApprovalRefusal::MalformedRecord { .. })
    ));
    let mut bad_note_grant = grant("bad-note", "alice");
    bad_note_grant.note = Some("   ".into());
    assert!(matches!(
        bad_note_grant.validate(),
        Err(ApprovalRefusal::InvalidField { field: "note", .. })
    ));
    let mut bad_note_consume = consume("g1", T0);
    bad_note_consume.note = Some("\0".into());
    assert!(matches!(
        bad_note_consume.validate(),
        Err(ApprovalRefusal::InvalidField { field: "note", .. })
    ));
}

#[test]
fn approval_command_is_reserved_annotation_and_terminal_lawful() {
    let ev1 = approval_envelope(1, &ApprovalRecord::Grant(grant("g1", "alice")));
    let empty_args = EventEnvelope {
        payload: json!({"command_id": "c", "command": APPROVAL_COMMAND, "operator": "alice", "args": {}}),
        ..ev1.clone()
    };
    assert!(reserved_annotation(APPROVAL_COMMAND));
    assert_eq!(reserved_word(&ev1), Some(APPROVAL_COMMAND));
    assert!(!is_late_word(&ev1));
    assert!(is_late_word(&empty_args));

    let mut started = EventEnvelope {
        seq: 1,
        event_type: EventType::RunStarted,
        payload: json!({
            "feature": "f",
            "bundle": "fast",
            "manifest_digest": BUNDLE_A,
            "initial_phase": "implement",
        }),
        ..ev1.clone()
    };
    started.event_id = "ev-start".into();
    let mut completed = EventEnvelope {
        seq: 2,
        event_type: EventType::RunCompleted,
        payload: json!({}),
        ..ev1.clone()
    };
    completed.event_id = "ev-done".into();
    let mut terminal_approval = ev1;
    terminal_approval.seq = 3;
    assert!(fold(&[started, completed, terminal_approval]).is_ok());
}

#[test]
fn policy_digest_and_latest_candidate_extraction() {
    let manifest_pinned = json!({
        "approvals": pinned_approvals(POLICY_A),
        "files": { "policy.json": POLICY_B }
    });
    assert_eq!(
        policy_digest_from_manifest(&manifest_pinned),
        Ok(POLICY_A.into())
    );

    let bad_pinned = json!({
        "approvals": pinned_approvals("bad"),
        "files": { "policy.json": POLICY_B }
    });
    assert!(matches!(
        policy_digest_from_manifest(&json!({ "files": "not-an-object" })),
        Err(ApprovalRefusal::InvalidField {
            field: "manifest.files",
            ..
        })
    ));
    assert!(matches!(
        policy_digest_from_manifest(&bad_pinned),
        Err(ApprovalRefusal::InvalidDigest {
            field: "policy_digest",
            ..
        })
    ));

    let manifest_standalone = json!({ "files": { "policy.json": POLICY_B } });
    assert_eq!(
        policy_digest_from_manifest(&manifest_standalone),
        Ok(POLICY_B.into())
    );
    let bad_file = json!({ "files": { "policy.json": "not-hex" } });
    assert!(matches!(
        policy_digest_from_manifest(&bad_file),
        Err(ApprovalRefusal::InvalidDigest {
            field: "policy_digest",
            ..
        })
    ));

    let manifest_composed = json!({
        "files": {
            "@compose/0000/base": POLICY_A,
            "bundle.json": BUNDLE_A,
        }
    });
    let expected_compose = sha256_hex(&json!({ "@compose/0000/base": POLICY_A }));
    assert_eq!(
        policy_digest_from_manifest(&manifest_composed),
        Ok(expected_compose)
    );

    let manifest_other = json!({ "files": { "bundle.json": BUNDLE_A } });
    assert_eq!(
        policy_digest_from_manifest(&manifest_other),
        Ok(sha256_hex(&json!({ "bundle.json": BUNDLE_A })))
    );

    assert!(matches!(
        policy_digest_from_manifest(&json!({})),
        Err(ApprovalRefusal::InvalidField {
            field: "manifest.files",
            ..
        })
    ));
    assert!(matches!(
        policy_digest_from_manifest(&json!({ "files": {} })),
        Err(ApprovalRefusal::InvalidField {
            field: "manifest.files",
            ..
        })
    ));
}

#[test]
fn latest_candidate_prefers_highest_seq_across_verify_and_approval_park() {
    let mut base_ev = approval_envelope(1, &ApprovalRecord::Grant(grant("g1", "alice")));
    let mut verified_ev = base_ev.clone();
    verified_ev.seq = 2;
    verified_ev.event_type = EventType::TransitionDecided;
    verified_ev.payload = json!({
        "inputs": {
            "verified_candidate": { "head": COMMIT_A, "tree": TREE_A }
        }
    });
    let mut bad_verified = verified_ev.clone();
    bad_verified.seq = 3;
    bad_verified.payload = json!({
        "inputs": {
            "verified_candidate": { "head": "bad", "tree": TREE_A }
        }
    });
    let mut park_ev = base_ev.clone();
    park_ev.seq = 4;
    park_ev.event_type = EventType::RunParked;
    let park_scope = ApprovalScope {
        candidate_commit: COMMIT_B.into(),
        candidate_tree: TREE_B.into(),
        ..scope()
    };
    park_ev.payload = json!({
        "reason": "missing approval",
        "evidence": {
            "approval_gate": ApprovalParkEvidence {
                phase: "ship".into(),
                scope: park_scope.clone(),
                required_approvals: 1,
                valid_distinct: 0,
                refusal: "missing".into(),
            }
        }
    });
    base_ev.seq = 1;
    assert_eq!(latest_candidate_from_events(&[base_ev]), None);
    let cand_v = latest_candidate_from_events(&[verified_ev.clone(), bad_verified]).unwrap();
    assert_eq!(cand_v.commit, COMMIT_A);
    assert_eq!(cand_v.tree, TREE_A);
    assert_eq!(cand_v.expected_scope, None);

    let cand_p = latest_candidate_from_events(&[verified_ev, park_ev]).unwrap();
    assert_eq!(cand_p.commit, COMMIT_B);
    assert_eq!(cand_p.tree, TREE_B);
    assert_eq!(cand_p.expected_scope, Some(park_scope));
}

#[test]
fn optional_fields_none_and_non_hex_git_oid_and_fold_records_all_variants() {
    // Non-hex 40-char git OID hits `!is_ascii_hexdigit()` branch.
    let mut non_hex = scope();
    non_hex.candidate_commit = "g".repeat(40);
    assert_eq!(
        non_hex.validate(),
        Err(ApprovalRefusal::InvalidDigest {
            field: "candidate_commit",
            value: "g".repeat(40),
        })
    );

    // Approver with None source.
    let minimal_approver = ApproverIdentity::new("ops", None).unwrap();

    // Grant with note: None, consumption with note: None, fold_records covering all 4 variants.
    let g1 = ApprovalGrant {
        approval_id: id("m1"),
        scope: scope(),
        approver: minimal_approver.clone(),
        expires_at: None,
        note: None,
    };
    let g2 = ApprovalGrant {
        approval_id: id("m2"),
        scope: scope(),
        approver: minimal_approver.clone(),
        expires_at: None,
        note: None,
    };
    let g3 = ApprovalGrant {
        approval_id: id("m3"),
        scope: scope(),
        approver: minimal_approver.clone(),
        expires_at: None,
        note: None,
    };
    let rev = ApprovalRevocation {
        approval_id: id("m2"),
        approver: minimal_approver.clone(),
        reason: "revoked".into(),
    };
    let rej = ApprovalRejection {
        approval_id: id("m-rej"),
        scope: ApprovalScope {
            candidate_commit: COMMIT_B.into(),
            ..scope()
        },
        approver: minimal_approver,
        reason: "rejected".into(),
    };
    let cons = ApprovalConsumption {
        approval_id: id("m1"),
        scope: scope(),
        consumed_at: T0.into(),
        phase: "ship".into(),
        note: None,
    };
    let ledger = ApprovalLedger::fold_records([
        ApprovalRecord::Grant(g1),
        ApprovalRecord::Grant(g2),
        ApprovalRecord::Grant(g3),
        ApprovalRecord::Revoke(rev),
        ApprovalRecord::Reject(rej),
        ApprovalRecord::Consume(cons),
    ])
    .unwrap();
    // status_of with expected=None, now=None on an active grant.
    assert_eq!(
        ledger.status_of(&id("m3"), None, None),
        Ok(ApprovalStatus::Active)
    );

    // verified_candidate with valid commit but invalid tree hits `!is_git_oid_hex(tree)`.
    let mut bad_tree_ev = approval_envelope(1, &ApprovalRecord::Grant(grant("x1", "alice")));
    bad_tree_ev.event_type = EventType::TransitionDecided;
    bad_tree_ev.payload = json!({
        "inputs": {
            "verified_candidate": { "head": COMMIT_A, "tree": "not-a-tree" }
        }
    });
    assert_eq!(latest_candidate_from_events(&[bad_tree_ev]), None);
}

#[test]
fn consume_after_scope_rejection_is_refused_in_fold_events() {
    let mut g = grant("g1", "alice");
    g.expires_at = Some(T_EXP.into());
    let rej = ApprovalRejection {
        approval_id: id("r1"),
        scope: scope(),
        approver: approver("bob"),
        reason: "vetoed before ship".into(),
    };
    let events = [
        approval_envelope(1, &ApprovalRecord::Grant(g)),
        approval_envelope(2, &ApprovalRecord::Reject(rej)),
        approval_envelope(3, &ApprovalRecord::Consume(consume("g1", T_BEFORE_EXP))),
    ];
    assert_eq!(
        ApprovalLedger::fold_events(&events),
        Err(ApprovalRefusal::ScopeRejected {
            approval_id: id("r1"),
            approver_id: "bob".into(),
            reason: "vetoed before ship".into(),
        })
    );
}

#[test]
fn canonical_approver_identity_deduplicates_case_and_rejects_edge_whitespace() {
    assert!(matches!(
        ApproverIdentity::new("alice ", Some("local-cli".into())),
        Err(ApprovalRefusal::InvalidField {
            field: "approver_id",
            ..
        })
    ));
    let mut ledger = ApprovalLedger::new();
    ledger.record_grant(grant("a1", "alice"), 1).unwrap();
    ledger.record_grant(grant("a2", "Alice"), 2).unwrap();
    ledger.record_grant(grant("a3", "ALICE"), 3).unwrap();
    assert_one_of_two_approvers(&ledger);
    ledger.record_grant(grant("b1", "Bob"), 4).unwrap();
    let met = ledger.evaluate_quorum(&scope(), 2, T0).unwrap();
    assert_eq!(met.selected_approval_ids, vec![id("a1"), id("b1")]);
}

#[test]
fn fold_events_with_prefix_preserves_valid_prefix_before_duplicate_id_error() {
    let events = [
        approval_envelope(1, &ApprovalRecord::Grant(grant("g1", "alice"))),
        approval_envelope(2, &ApprovalRecord::Grant(grant("g1", "bob"))),
    ];
    let (ledger, err) = ApprovalLedger::fold_events_with_prefix(&events);
    assert_eq!(ledger.entries().len(), 1);
    assert_eq!(ledger.entries()[0].approval_id, id("g1"));
    assert_eq!(
        err,
        Some((
            2,
            ApprovalRefusal::DuplicateApprovalId {
                approval_id: id("g1"),
            }
        ))
    );
}

#[test]
fn repair_skipped_annotations_reports_valid_approval_record_in_late_tail() {
    // Kills surviving mutant at fold/annotation.rs:74 (`AnnotationWord::Approval => false`).
    let mut start = approval_envelope(1, &ApprovalRecord::Grant(grant("x", "alice")));
    start.event_type = EventType::RunStarted;
    start.payload = json!({ "run_id": "run-1608" });

    let mut stop = start.clone();
    stop.seq = 2;
    stop.event_id = "ev-2".into();
    stop.event_type = EventType::RunStopped;
    stop.payload = json!({ "reason": "done" });

    let approval_ev = approval_envelope(3, &ApprovalRecord::Grant(grant("g1", "alice")));

    let mut repair = start.clone();
    repair.seq = 4;
    repair.event_id = "ev-4".into();
    repair.event_type = EventType::OperatorCommanded;
    repair.payload = json!({
        "command_id": "cmd-repair",
        "command": "repair",
        "operator": "op",
        "args": {
            "first_seq": 3,
            "last_seq": 3,
            "terminal_seq": 2,
            "event_types": ["operator/commanded"],
            "reason": "repair late tail"
        }
    });

    let events = [start, stop, approval_ev, repair];
    let skipped = skipped_annotations(&events, &events[3]).unwrap();
    assert_eq!(
        skipped,
        vec![SkippedAnnotation {
            seq: 3,
            event_type: EventType::OperatorCommanded,
            word: APPROVAL_COMMAND,
        }]
    );
}

#[test]
fn parked_candidate_rejects_parseable_evidence_whose_scope_fails_validation() {
    // Kills surviving mutant at approval/record.rs:300 (removing `parsed.scope.validate().ok()?`).
    let mut invalid_scope = scope();
    invalid_scope.candidate_commit = "not-a-valid-git-oid".into();
    let mut ev = approval_envelope(1, &ApprovalRecord::Grant(grant("x", "alice")));
    ev.event_type = EventType::RunParked;
    ev.payload = json!({
        "reason": "missing approval",
        "evidence": {
            "approval_gate": {
                "phase": "ship",
                "scope": invalid_scope,
                "required_approvals": 1,
                "valid_distinct": 0,
                "refusal": "missing"
            }
        }
    });
    assert_eq!(latest_candidate_from_events(&[ev]), None);
}

fn pinned_approvals(policy_digest: &str) -> Value {
    json!({
        "policy_digest": policy_digest,
        "gates": {
            "ship": {
                "action": "ship",
                "risk_tier": "high",
                "required_approvals": 2
            }
        }
    })
}

#[test]
fn manifest_approval_gates_reads_pinned_gates_and_handles_absent_section() {
    let absent = json!({ "files": { "policy.json": POLICY_A } });
    assert!(manifest_approvals(&absent).unwrap().is_none());

    let pinned = json!({ "approvals": pinned_approvals(POLICY_A) });
    let gates = manifest_approvals(&pinned).unwrap().unwrap().gates;
    assert_eq!(gates.len(), 1);
    assert_eq!(
        gates["ship"],
        ApprovalGateRule {
            action: ApprovalAction::Ship,
            risk_tier: RiskTier::High,
            required_approvals: 2,
        }
    );

    for (approvals, field) in [
        (Value::Null, "manifest.approvals"),
        (
            json!({"policy_digest": POLICY_A, "gates": {}}),
            "manifest.approvals.gates",
        ),
        (
            json!({"policy_digest": POLICY_A, "gates": {"ship ": pinned["approvals"]["gates"]["ship"]}}),
            "phase",
        ),
    ] {
        let manifest = json!({"approvals": approvals, "files": {"policy.json": POLICY_B}});
        assert!(matches!(
            policy_digest_from_manifest(&manifest),
            Err(ApprovalRefusal::InvalidField { field: actual, .. }) if actual == field
        ));
    }
    let mut zero = pinned;
    zero["approvals"]["gates"]["ship"]["required_approvals"] = json!(0);
    assert_eq!(
        policy_digest_from_manifest(&zero),
        Err(ApprovalRefusal::InvalidQuorum { required: 0 })
    );
}

#[test]
fn fold_events_rejects_null_absent_and_non_object_approval_args() {
    let valid_grant = approval_envelope(1, &ApprovalRecord::Grant(grant("g1", "alice")));

    let null_args = EventEnvelope {
        seq: 2,
        event_id: "ev-2".into(),
        payload: json!({
            "command_id": "cmd-null",
            "command": APPROVAL_COMMAND,
            "operator": "alice",
            "args": null
        }),
        ..valid_grant.clone()
    };
    assert!(matches!(
        read_event(&null_args),
        Some(Err(ApprovalRefusal::MalformedRecord { .. }))
    ));
    assert!(matches!(
        ApprovalLedger::fold_events(&[valid_grant.clone(), null_args]),
        Err(ApprovalRefusal::MalformedRecord { .. })
    ));

    let missing_args = EventEnvelope {
        seq: 2,
        event_id: "ev-2".into(),
        payload: json!({
            "command_id": "cmd-missing",
            "command": APPROVAL_COMMAND,
            "operator": "alice"
        }),
        ..valid_grant.clone()
    };
    assert!(matches!(
        ApprovalLedger::fold_events(&[valid_grant.clone(), missing_args]),
        Err(ApprovalRefusal::MalformedRecord { .. })
    ));

    let non_object_args = EventEnvelope {
        seq: 2,
        event_id: "ev-2".into(),
        payload: json!({
            "command_id": "cmd-int",
            "command": APPROVAL_COMMAND,
            "operator": "alice",
            "args": 42
        }),
        ..valid_grant.clone()
    };
    assert!(matches!(
        ApprovalLedger::fold_events(&[valid_grant.clone(), non_object_args]),
        Err(ApprovalRefusal::MalformedRecord { .. })
    ));

    let missing_command = EventEnvelope {
        seq: 2,
        event_id: "ev-2".into(),
        payload: json!({}),
        ..valid_grant
    };
    assert!(read_event(&missing_command).is_none());
}

#[test]
fn validate_refuses_invalid_rejection_revocation_record_and_allows_exact_max_len() {
    let bad_rej = ApprovalRejection {
        approval_id: id("rej-bad"),
        scope: scope(),
        approver: approver("alice"),
        reason: String::new(),
    };
    assert!(matches!(
        bad_rej.validate(),
        Err(ApprovalRefusal::InvalidField {
            field: "reason",
            ..
        })
    ));
    assert!(matches!(
        ApprovalRecord::Reject(bad_rej).validate(),
        Err(ApprovalRefusal::InvalidField {
            field: "reason",
            ..
        })
    ));

    let bad_rev = ApprovalRevocation {
        approval_id: id("rev-bad"),
        approver: approver("alice"),
        reason: String::new(),
    };
    assert!(matches!(
        bad_rev.validate(),
        Err(ApprovalRefusal::InvalidField {
            field: "reason",
            ..
        })
    ));

    let exact_max = "a".repeat(128);
    assert!(ApproverIdentity::new(exact_max, None).is_ok());
}
