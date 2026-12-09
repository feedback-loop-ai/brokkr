//! Unit tests for `brokkr_view::approvals` and approval rows in `operator_trail`
//! (proposed decision 0147, #1608).

use brokkr_core::approval::{
    ApprovalAction, ApprovalConsumption, ApprovalGrant, ApprovalId, ApprovalParkEvidence,
    ApprovalRecord, ApprovalRejection, ApprovalRevocation, ApprovalScope, ApproverIdentity,
    RiskTier, APPROVAL_COMMAND,
};
use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::{EventEnvelope, EventType};
use serde_json::json;

use crate::run_view;

const COMMIT_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const COMMIT_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const TREE_A: &str = "1111111111111111111111111111111111111111";
const TREE_B: &str = "2222222222222222222222222222222222222222";
const BUNDLE_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const POLICY_A: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const T0: &str = "2026-12-08T10:00:00Z";
const T_EXP: &str = "2026-12-08T11:00:00Z";
const T_AFTER: &str = "2026-12-08T12:00:00Z";

fn scope(commit: &str, tree: &str) -> ApprovalScope {
    ApprovalScope {
        run_id: "r1".into(),
        action: ApprovalAction::Ship,
        candidate_commit: commit.into(),
        candidate_tree: tree.into(),
        bundle_digest: BUNDLE_A.into(),
        policy_digest: POLICY_A.into(),
        risk_tier: RiskTier::High,
    }
}

fn ev(seq: u64, event_type: EventType, payload: serde_json::Value) -> EventEnvelope {
    EventEnvelope {
        run_id: "r1".into(),
        seq,
        event_id: format!("ev-{seq}"),
        event_schema_version: 1,
        event_type,
        recorded_at: T0.into(),
        attempt_id: None,
        causation_id: None,
        correlation_id: "r1".into(),
        payload,
        previous_hash: ZERO_HASH.into(),
        event_hash: "f".repeat(64),
    }
}

fn approval_ev(seq: u64, record: &ApprovalRecord) -> EventEnvelope {
    ev(
        seq,
        EventType::OperatorCommanded,
        json!({
            "command_id": format!("cmd-{seq}"),
            "command": APPROVAL_COMMAND,
            "operator": "alice",
            "args": serde_json::to_value(record).unwrap(),
        }),
    )
}

fn approver(name: &str) -> ApproverIdentity {
    ApproverIdentity::new(name, Some("local-cli".into())).unwrap()
}

fn grant(
    id: &str,
    who: &str,
    commit: &str,
    tree: &str,
    expires_at: Option<&str>,
) -> ApprovalRecord {
    ApprovalRecord::Grant(ApprovalGrant {
        approval_id: ApprovalId::new(id).unwrap(),
        scope: scope(commit, tree),
        approver: approver(who),
        expires_at: expires_at.map(str::to_string),
        note: Some("ok".into()),
    })
}

#[test]
fn run_view_and_trail_surface_every_approval_status() {
    let start = ev(
        1,
        EventType::RunStarted,
        json!({"feature": "f", "bundle": "fast", "manifest_digest": BUNDLE_A, "initial_phase": "ship"}),
    );
    let g_invalidated = approval_ev(2, &grant("appr-old", "alice", COMMIT_A, TREE_A, None));
    let verified_b = ev(
        3,
        EventType::TransitionDecided,
        json!({"inputs": {"verified_candidate": {"head": COMMIT_B, "tree": TREE_B}}}),
    );
    let g_consumed = approval_ev(4, &grant("appr-ok", "bob", COMMIT_B, TREE_B, None));
    let c_consumed = approval_ev(
        5,
        &ApprovalRecord::Consume(ApprovalConsumption {
            approval_id: ApprovalId::new("appr-ok").unwrap(),
            scope: scope(COMMIT_B, TREE_B),
            consumed_at: T0.into(),
            phase: "ship".into(),
            note: None,
        }),
    );
    let g_revoked = approval_ev(6, &grant("appr-rev", "carol", COMMIT_B, TREE_B, None));
    let r_revoked = approval_ev(
        7,
        &ApprovalRecord::Revoke(ApprovalRevocation {
            approval_id: ApprovalId::new("appr-rev").unwrap(),
            approver: approver("carol"),
            reason: "withdrawn".into(),
        }),
    );
    let rej = approval_ev(
        8,
        &ApprovalRecord::Reject(ApprovalRejection {
            approval_id: ApprovalId::new("rej-1").unwrap(),
            scope: scope(COMMIT_A, TREE_A),
            approver: approver("dave"),
            reason: "bad diff".into(),
        }),
    );
    let g_exp = approval_ev(9, &grant("appr-exp", "erin", COMMIT_B, TREE_B, Some(T_EXP)));

    let events = vec![
        start,
        g_invalidated,
        verified_b,
        g_consumed,
        c_consumed,
        g_revoked,
        r_revoked,
        rej,
        g_exp,
    ];

    // Before expiry: appr-exp is active, appr-old is invalidated via verified_candidate.
    let view_before = run_view(&events, None).with_approvals_at(&events, None, T0);
    assert_eq!(view_before.approvals.error, None);
    let statuses: Vec<(&str, &str)> = view_before
        .approvals
        .entries
        .iter()
        .map(|a| (a.approval_id.as_str(), a.status.as_str()))
        .collect();
    assert_eq!(
        statuses,
        vec![
            ("appr-old", "invalidated"),
            ("appr-ok", "consumed"),
            ("appr-rev", "revoked"),
            ("rej-1", "rejected"),
            ("appr-exp", "active"),
        ]
    );
    assert!(view_before.approvals.entries[0]
        .line
        .contains("candidate_commit mismatch"));
    assert!(view_before.approvals.entries[1].line.contains("phase ship"));
    assert!(view_before.approvals.entries[2]
        .line
        .contains("revoked by carol: withdrawn"));
    assert!(view_before.approvals.entries[3].line.contains("bad diff"));
    assert_eq!(view_before.approvals.entries[3].kind, "reject");

    // Trail rows reflect every approval record kind.
    let trail_texts: Vec<&str> = view_before
        .journal
        .iter()
        .map(|row| row.what.text.as_str())
        .collect();
    assert!(trail_texts
        .iter()
        .any(|t| t.starts_with("approval grant appr-old")));
    assert!(trail_texts
        .iter()
        .any(|t| t.starts_with("approval consume appr-ok")));
    assert!(trail_texts
        .iter()
        .any(|t| t.starts_with("approval revoke appr-rev")));
    assert!(trail_texts
        .iter()
        .any(|t| t.starts_with("approval reject rej-1")));

    // After expiry: appr-exp turns expired.
    let view_after = run_view(&events, None).with_approvals_at(&events, None, T_AFTER);
    assert_eq!(view_after.approvals.entries[4].status, "expired");
    assert!(view_after.approvals.entries[4].line.contains(T_EXP));
}

#[test]
fn approvals_of_handles_parked_scope_no_candidate_and_malformed_ledger_gracefully() {
    let g_a = approval_ev(1, &grant("appr-1", "alice", COMMIT_A, TREE_A, None));
    // Without any candidate event in journal, grant stays active.
    let no_cand = super::approvals_of(std::slice::from_ref(&g_a), None);
    assert_eq!(no_cand.error, None);
    assert_eq!(no_cand.entries.len(), 1);
    assert_eq!(no_cand.entries[0].status, "active");

    // With parked approval_gate evidence naming a different scope, comparison uses expected_scope.
    let park = ev(
        2,
        EventType::RunParked,
        json!({
            "reason": "missing approval",
            "evidence": {
                "approval_gate": ApprovalParkEvidence {
                    phase: "ship".into(),
                    scope: scope(COMMIT_B, TREE_B),
                    required_approvals: 1,
                    valid_distinct: 0,
                    refusal: "missing".into(),
                }
            }
        }),
    );
    let parked = super::approvals_of(&[g_a, park], Some(T0));
    assert_eq!(parked.error, None);
    assert_eq!(parked.entries[0].status, "invalidated");

    // Corrupted approval event surfaces a typed ledger error rather than silently returning empty.
    let bad = ev(
        1,
        EventType::OperatorCommanded,
        json!({"command_id": "c1", "command": APPROVAL_COMMAND, "operator": "x", "args": {"kind": "bogus"}}),
    );
    let malformed = super::approvals_of(&[bad], Some(T0));
    assert!(malformed.entries.is_empty());
    let err = malformed.error.expect("corrupted ledger surfaces error");
    assert_eq!(err.seq, 1);
    assert!(err.line.contains("ledger error at seq 1"));
}

#[test]
fn duplicate_grant_id_preserves_valid_prefix_and_surfaces_typed_ledger_error() {
    let g1 = approval_ev(1, &grant("appr-dup", "alice", COMMIT_A, TREE_A, None));
    let g2 = approval_ev(2, &grant("appr-dup", "bob", COMMIT_A, TREE_A, None));
    let view = super::approvals_of(&[g1, g2], Some(T0));
    assert_eq!(view.entries.len(), 1);
    assert_eq!(view.entries[0].approval_id, "appr-dup");
    assert_eq!(view.entries[0].approver_id, "alice");
    let err = view
        .error
        .expect("duplicate approval_id must expose ledger error");
    assert_eq!(err.seq, 2);
    assert!(err.message.contains("duplicate approval_id 'appr-dup'"));
    assert!(err.line.contains("ledger error at seq 2"));

    // A second RunStarted preserves the opening manifest_gates, and a non-approval
    // RunParked leaves parked_by_gate untouched.
    let start_with_gate = ev(
        1,
        EventType::RunStarted,
        json!({
            "manifest": {
                "approvals": {
                    "policy_digest": POLICY_A,
                    "gates": {
                        "ship": {
                            "action": "ship",
                            "risk_tier": "high",
                            "required_approvals": 1
                        }
                    }
                }
            }
        }),
    );
    let second_start = ev(2, EventType::RunStarted, json!({}));
    let plain_park = ev(3, EventType::RunParked, json!({"reason": "plain"}));
    let ctx = super::GateContext::from_events(&[start_with_gate, second_start, plain_park]);
    assert!(ctx.manifest_gates.contains_key("ship"));
    assert!(ctx.parked_by_gate.is_empty());
}

#[test]
fn multi_gate_bundle_does_not_invalidate_other_gate_grants_when_second_gate_parks() {
    let start = ev(
        1,
        EventType::RunStarted,
        json!({
            "feature": "f",
            "bundle": "multi",
            "manifest_digest": BUNDLE_A,
            "initial_phase": "review",
            "manifest": {
                "approvals": {
                    "policy_digest": POLICY_A,
                    "gates": {
                        "review": {
                            "action": "gate-clearance",
                            "risk_tier": "medium",
                            "required_approvals": 1
                        },
                        "ship": {
                            "action": "ship",
                            "risk_tier": "high",
                            "required_approvals": 1
                        }
                    }
                }
            }
        }),
    );
    let gate1_grant = approval_ev(
        2,
        &ApprovalRecord::Grant(ApprovalGrant {
            approval_id: ApprovalId::new("g-review").unwrap(),
            scope: ApprovalScope {
                action: ApprovalAction::GateClearance,
                risk_tier: RiskTier::Medium,
                ..scope(COMMIT_A, TREE_A)
            },
            approver: approver("alice"),
            expires_at: None,
            note: Some("review cleared".into()),
        }),
    );
    let ship_park = ev(
        3,
        EventType::RunParked,
        json!({
            "reason": "missing ship approval",
            "evidence": {
                "approval_gate": ApprovalParkEvidence {
                    phase: "ship".into(),
                    scope: scope(COMMIT_A, TREE_A),
                    required_approvals: 1,
                    valid_distinct: 0,
                    refusal: "missing".into(),
                }
            }
        }),
    );
    let view = super::approvals_of(&[start, gate1_grant, ship_park], Some(T0));
    assert_eq!(view.error, None);
    assert_eq!(view.entries.len(), 1);
    assert_eq!(view.entries[0].approval_id, "g-review");
    assert_eq!(
        view.entries[0].status, "active",
        "gate-clearance grant on same commit must not be invalidated by ship gate park"
    );
}

#[test]
fn same_action_different_risk_tier_gates_do_not_invalidate_each_other() {
    let start = ev(
        1,
        EventType::RunStarted,
        json!({
            "feature": "f",
            "bundle": "two-ships",
            "manifest_digest": BUNDLE_A,
            "initial_phase": "staging",
            "manifest": {
                "approvals": {
                    "policy_digest": POLICY_A,
                    "gates": {
                        "staging": {
                            "action": "ship",
                            "risk_tier": "low",
                            "required_approvals": 1
                        },
                        "prod": {
                            "action": "ship",
                            "risk_tier": "high",
                            "required_approvals": 1
                        }
                    }
                }
            }
        }),
    );
    let high_grant = approval_ev(
        2,
        &ApprovalRecord::Grant(ApprovalGrant {
            approval_id: ApprovalId::new("g-high").unwrap(),
            scope: ApprovalScope {
                action: ApprovalAction::Ship,
                risk_tier: RiskTier::High,
                ..scope(COMMIT_A, TREE_A)
            },
            approver: approver("alice"),
            expires_at: None,
            note: Some("prod approved".into()),
        }),
    );
    let wrong_tier_grant = approval_ev(
        3,
        &ApprovalRecord::Grant(ApprovalGrant {
            approval_id: ApprovalId::new("g-medium").unwrap(),
            scope: ApprovalScope {
                action: ApprovalAction::Ship,
                risk_tier: RiskTier::Medium,
                ..scope(COMMIT_A, TREE_A)
            },
            approver: approver("bob"),
            expires_at: None,
            note: Some("unconfigured tier".into()),
        }),
    );
    let low_park = ev(
        4,
        EventType::RunParked,
        json!({
            "reason": "missing staging approval",
            "evidence": {
                "approval_gate": ApprovalParkEvidence {
                    phase: "staging".into(),
                    scope: ApprovalScope {
                        action: ApprovalAction::Ship,
                        risk_tier: RiskTier::Low,
                        ..scope(COMMIT_A, TREE_A)
                    },
                    required_approvals: 1,
                    valid_distinct: 0,
                    refusal: "missing".into(),
                }
            }
        }),
    );
    let view = super::approvals_of(&[start, high_grant, wrong_tier_grant, low_park], Some(T0));
    assert_eq!(view.error, None);
    assert_eq!(view.entries.len(), 2);
    assert_eq!(view.entries[0].approval_id, "g-high");
    assert_eq!(
        view.entries[0].status, "active",
        "parking ship/low must not invalidate a valid ship/high grant"
    );
    assert_eq!(view.entries[1].approval_id, "g-medium");
    assert_eq!(
        view.entries[1].status, "invalidated",
        "unconfigured ship/medium grant must be invalidated against parked gate"
    );
}

#[test]
fn with_approvals_at_excludes_late_tail_grants_skipped_by_operator_repair() {
    let mut events = crate::tests::seat_journal();
    let pre_seq = u64::try_from(events.len() + 1).unwrap();
    let mut pre_grant = approval_ev(
        pre_seq,
        &grant("g-before", "alice", COMMIT_A, TREE_A, Some(T_EXP)),
    );
    pre_grant.run_id = "r1".into();
    events.push(pre_grant);

    let stop_seq = pre_seq + 1;
    let mut stopped = ev(
        stop_seq,
        EventType::RunStopped,
        json!({"reason": "stopped"}),
    );
    stopped.run_id = "r1".into();
    events.push(stopped);

    let late_seq = stop_seq + 1;
    let mut late_grant = approval_ev(late_seq, &grant("g-late", "bob", COMMIT_A, TREE_A, None));
    late_grant.run_id = "r1".into();
    events.push(late_grant);

    let repair_seq = late_seq + 1;
    let mut repair = ev(
        repair_seq,
        EventType::OperatorCommanded,
        json!({
            "command_id": "c-repair",
            "command": "repair",
            "operator": "operator",
            "args": {
                "first_seq": late_seq,
                "last_seq": late_seq,
                "terminal_seq": stop_seq,
                "event_types": ["operator/commanded"],
                "reason": "skip late approval"
            }
        }),
    );
    repair.run_id = "r1".into();
    events.push(repair);

    let state = brokkr_core::fold::fold(&events).expect("repaired stopped run folds");
    assert_eq!(
        state.late_tail.as_ref().map(|tail| tail.last_seq),
        Some(late_seq)
    );

    let untimed = run_view(&events, Some(&state));
    assert_eq!(untimed.approvals.entries.len(), 1);
    assert_eq!(untimed.approvals.entries[0].approval_id, "g-before");

    let timed = untimed.with_approvals_at(&events, Some(&state), T_AFTER);
    assert_eq!(timed.approvals.error, None);
    assert_eq!(
        timed.approvals.entries.len(),
        1,
        "timed with_approvals_at must NOT re-include repaired late-tail grant g-late"
    );
    assert_eq!(timed.approvals.entries[0].approval_id, "g-before");
    assert_eq!(timed.approvals.entries[0].status, "expired");
}
