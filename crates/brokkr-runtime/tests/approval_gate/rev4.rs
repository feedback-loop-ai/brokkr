//! Revision 4 regression tests for decision 0147.

use super::*;

#[test]
fn malformed_sibling_gate_in_the_opening_refuses_dispatch() {
    own_home!();
    let (dir, repo, marker) = ship_fixture();
    let mut bundle = ship_bundle(dir.path(), &marker, 2, false);
    bundle.manifest["approvals"]["gates"]["review"] =
        json!({"action": "gate-clearance", "risk_tier": "low", "required_approvals": "1"});
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    let mut engine = Engine::start(store, bundle, "malformed sibling gate", Some(repo)).unwrap();

    let err = engine.drive().unwrap_err();
    assert!(
        matches!(
            err,
            EngineError::PinnedApprovalPolicy(ApprovalRefusal::InvalidField {
                field: "manifest.approvals",
                ..
            })
        ),
        "{err:?}"
    );
    assert!(!marker.exists());
    let events = engine.store.load(&engine.run_id).unwrap();
    assert!(!events
        .iter()
        .any(|event| event.event_type == EventType::EffectStarted));
}

#[test]
fn reject_without_id_refuses_mismatched_parked_scope() {
    own_home!();
    let (dir, repo, marker) = ship_fixture();
    let bundle = ship_bundle(dir.path(), &marker, 1, false);
    let mut engine = Engine::start(
        Store::open(&dir.path().join("forge.db")).unwrap(),
        bundle,
        "parked scope",
        Some(repo),
    )
    .unwrap();
    assert_parks(&mut engine);
    let count = engine.store.load(&engine.run_id).unwrap().len();
    for (action, tier, field, asserted, current) in [
        (
            Some(ApprovalAction::GateClearance),
            None,
            "action",
            "gate-clearance",
            "ship",
        ),
        (None, Some(RiskTier::Low), "risk_tier", "low", "high"),
    ] {
        let ask = RejectAsk {
            action,
            risk_tier: tier,
            ..reject_ask("bob", "do not ship", None, None, None)
        };
        let err = operator_reject(engine.store.as_sqlite_mut().unwrap(), &engine.run_id, &ask)
            .unwrap_err();
        assert!(
            matches!(
                err, EngineError::ApprovalRefused(ApprovalOpRefusal::AssertedDigestMismatch {
                    field: actual, asserted: ref wanted, current: ref found,
                }) if actual == field && wanted == asserted && found == current
            ),
            "{err:?}"
        );
    }
    assert_eq!(engine.store.load(&engine.run_id).unwrap().len(), count);
}

#[test]
fn gated_phase_text_is_validated_when_compiled() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    for (phase, diagnostic) in [
        ("ship ", "must not have leading or trailing whitespace"),
        ("sh\u{0007}ip", "contains control characters"),
    ] {
        let root = dir.path().join(if phase.ends_with(' ') {
            "space"
        } else {
            "control"
        });
        let (agents, adapters) = write_bundle(
            &root,
            &marker,
            Some(json!({phase: ship_gate(1)["ship"]})),
            false,
        );
        let policy = root.join("policy.json");
        let text = fs::read_to_string(&policy).unwrap();
        fs::write(
            &policy,
            text.replace(r#""ship""#, &serde_json::to_string(phase).unwrap()),
        )
        .unwrap();
        let config = root.join("bundle.json");
        let mut doc: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        let seats = doc["seats"].as_object_mut().unwrap();
        let ship = seats.remove("ship").unwrap();
        seats.insert(phase.into(), ship);
        fs::write(config, doc.to_string()).unwrap();

        let error = Bundle::compile_with(&root, &agents, &adapters).unwrap_err();
        assert!(
            matches!(
                error, CompileError::Approval(ApprovalCompileError::InvalidRule {
                    phase: ref name, ref detail,
                }) if name == phase && detail.contains(diagnostic)
            ),
            "{error:?}"
        );
    }
}

#[test]
fn bad_manifest_unknown_revoke_id_and_multi_gate_override_disambiguation() {
    own_home!();
    // 1. Opening manifest with valid approvals but malformed run-manifest/v2 shape refuses.
    let (dir, repo, marker) = ship_fixture();
    let mut bad_bundle = ship_bundle(dir.path(), &marker, 1, false);
    bad_bundle.manifest["schema"] = json!("forge-run-manifest/v2");
    let mut bad_engine = Engine::start(
        Store::open(&dir.path().join("bad-manifest.db")).unwrap(),
        bad_bundle,
        "bad v2 manifest",
        Some(repo),
    )
    .unwrap();
    assert!(matches!(
        bad_engine.drive().unwrap_err(),
        EngineError::PinnedApprovalPolicy(ApprovalRefusal::InvalidField {
            field: "manifest",
            ..
        })
    ));

    // 2. Unparked multi-gate run (same action across two risk tiers) exercises explicit
    //    action/risk_tier overrides, ambiguous-tier refusal, unmatched-action fallback,
    //    and unknown --approval-id revocation refusal.
    let (dir2, repo2, marker2) = ship_fixture();
    let mut multi = ship_bundle(dir2.path(), &marker2, 1, false);
    multi.manifest["approvals"]["gates"] = json!({
        "review": {"action": "ship", "risk_tier": "low", "required_approvals": 1},
        "ship": {"action": "ship", "risk_tier": "high", "required_approvals": 1}
    });
    let mut engine = Engine::start(
        Store::open(&dir2.path().join("multi.db")).unwrap(),
        multi,
        "multi-tier gates",
        Some(repo2),
    )
    .unwrap();

    // Unknown --approval-id revocation fails closed with UnknownApprovalId.
    let unknown_rev = operator_reject(
        engine.store.as_sqlite_mut().unwrap(),
        &engine.run_id,
        &reject_ask("bob", "unknown id", Some("appr-does-not-exist"), None, None),
    )
    .unwrap_err();
    assert!(
        matches!(
            unknown_rev,
            EngineError::ApprovalRefused(ApprovalOpRefusal::Ledger(
                ApprovalRefusal::UnknownApprovalId { .. }
            ))
        ),
        "{unknown_rev:?}"
    );

    // Explicit action matching two distinct tiers -> AmbiguousGate.
    let now = "2026-12-09T10:00:00Z";
    let dummy_oid = "a".repeat(40);
    let mut ask = ask_approve(
        "alice",
        "grant",
        Some("appr-1"),
        Some(&dummy_oid),
        Some(&dummy_oid),
        None,
        None,
    );
    ask.action = Some(ApprovalAction::Ship);
    let err_same = operator_approve(
        engine.store.as_sqlite_mut().unwrap(),
        &engine.run_id,
        &ask,
        now,
    )
    .unwrap_err();
    assert!(
        matches!(
            err_same,
            EngineError::ApprovalRefused(ApprovalOpRefusal::AmbiguousGate { .. })
        ),
        "{err_same:?}"
    );

    // Explicit action matching no gate falls back to all gates' tiers -> AmbiguousGate.
    ask.action = Some(ApprovalAction::CapabilityActivation);
    let err_none = operator_approve(
        engine.store.as_sqlite_mut().unwrap(),
        &engine.run_id,
        &ask,
        now,
    )
    .unwrap_err();
    assert!(
        matches!(
            err_none,
            EngineError::ApprovalRefused(ApprovalOpRefusal::AmbiguousGate { .. })
        ),
        "{err_none:?}"
    );

    // Explicit action AND explicit risk_tier disambiguates cleanly and records the grant.
    ask.action = Some(ApprovalAction::Ship);
    ask.risk_tier = Some(RiskTier::High);
    let landed = operator_approve(
        engine.store.as_sqlite_mut().unwrap(),
        &engine.run_id,
        &ask,
        now,
    )
    .unwrap();
    assert_eq!(landed.event_type, EventType::OperatorCommanded);
}
