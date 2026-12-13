use serde_json::{json, Value};

use super::{
    classify_terminal, read_replay_declaration, read_worktree_reach, AttemptReplayContext,
    ReachGap, ReceivedOutcome, ReceivedStatus, ReplayBasis, ReplayDecision, ReplayEvidenceError,
    ReplayMode, ReplayModeError, TerminalInput, WorktreeReach,
};
use crate::envelope::EventType;
use crate::envelope_builder::EnvelopeBuilder;
use crate::fold::fold;

fn boxed_manifest() -> Value {
    json!({
        "hands": {
            "implement": { "kind": "workspace", "network": false, "binds": [] }
        },
        "boundary": {
            "implement": "namespace"
        },
        "capabilities": {
            "realm": "test",
            "grants": {},
            "definitions": {},
            "dialects": {},
            "sites": {
                "implement": {
                    "office": "worker",
                    "asks": {},
                    "subtracted": [],
                    "candidates": [
                        {
                            "provider": "claude",
                            "held": {
                                "repo-read": { "classes": ["reads"] }
                            },
                            "not_held": {},
                            "notices": [],
                            "native": { "inventory": "known", "declaration": "0", "on": [], "off": [] },
                            "model_pins": { "read": [] }
                        }
                    ]
                }
            }
        }
    })
}

fn base_ctx<'a>() -> AttemptReplayContext<'a> {
    AttemptReplayContext {
        declaration: ReplayMode::None,
        idempotency_key: Some("run-1:3"),
        attempt_id: "att-1",
        cleanup_settled: true,
        accepted_idempotency_key: None,
        start_failure: false,
        transport_limit_exceeded: false,
        reach: WorktreeReach::BeyondWorktree(ReachGap::Unboxed),
    }
}

#[test]
fn replay_mode_parses_closed_vocabulary() {
    assert_eq!(ReplayMode::parse("none"), Ok(ReplayMode::None));
    assert_eq!(
        ReplayMode::parse("deduplicates"),
        Ok(ReplayMode::Deduplicates)
    );
    assert_eq!(ReplayMode::None.as_str(), "none");
    assert_eq!(ReplayMode::Deduplicates.as_str(), "deduplicates");
    assert_eq!(
        ReplayMode::parse("idempotent"),
        Err(ReplayModeError::Unknown("idempotent".into()))
    );
}

#[test]
fn worktree_reach_requires_boxed_hands_network_off_and_no_writes_capability() {
    let manifest = boxed_manifest();
    assert_eq!(
        read_worktree_reach(Some(&manifest), "implement"),
        WorktreeReach::WorktreeOnly
    );
    let mut proxied = manifest.clone();
    proxied["egress"] = json!({"implement": "b".repeat(64)});
    assert_eq!(
        read_worktree_reach(Some(&proxied), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::EgressPolicy)
    );
    assert_eq!(
        ReachGap::EgressPolicy.to_string(),
        "seat has an egress policy in its pinned manifest"
    );
    assert_eq!(
        serde_json::to_value(ReachGap::EgressPolicy).unwrap(),
        json!({"kind": "egress_policy"})
    );
    proxied["egress"] = json!(false);
    assert_eq!(
        read_worktree_reach(Some(&proxied), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::UnreadableManifest)
    );
    proxied["egress"] = json!({"review": "b".repeat(64)});
    assert_eq!(
        read_worktree_reach(Some(&proxied), "implement"),
        WorktreeReach::WorktreeOnly
    );
    // Inline site absent from capabilities.sites holds no writes capability.
    let mut inline = manifest.clone();
    inline["capabilities"]["sites"] = json!({});
    assert_eq!(
        read_worktree_reach(Some(&inline), "implement"),
        WorktreeReach::WorktreeOnly
    );

    // Network enabled -> beyond worktree.
    let mut net_on = manifest.clone();
    net_on["hands"]["implement"]["network"] = json!(true);
    assert_eq!(
        read_worktree_reach(Some(&net_on), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::NetworkOn)
    );

    // All three boxed boundaries prove worktree-only reach.
    for word in ["seatbelt", "container"] {
        let mut boxed = manifest.clone();
        boxed["boundary"]["implement"] = json!(word);
        assert_eq!(
            read_worktree_reach(Some(&boxed), "implement"),
            WorktreeReach::WorktreeOnly,
            "boundary={word}"
        );
    }

    // Open or harness boundary -> beyond worktree.
    for word in ["open", "harness"] {
        let mut unboxed = manifest.clone();
        unboxed["boundary"]["implement"] = json!(word);
        assert_eq!(
            read_worktree_reach(Some(&unboxed), "implement"),
            WorktreeReach::BeyondWorktree(ReachGap::UnboxedBoundary {
                boundary: word.into()
            })
        );
    }

    // Held `writes` capability -> beyond worktree.
    let mut writes = manifest.clone();
    writes["capabilities"]["sites"]["implement"]["candidates"][0]["held"]["issue-tracker"] =
        json!({ "classes": ["reads", "writes"] });
    assert_eq!(
        read_worktree_reach(Some(&writes), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::WritesCapability {
            capability: "issue-tracker".into()
        })
    );

    // Missing or unreadable fields fail closed.
    assert_eq!(
        read_worktree_reach(None, "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::UnreadableManifest)
    );
    let mut no_hands = manifest.clone();
    no_hands.as_object_mut().unwrap().remove("hands");
    assert_eq!(
        read_worktree_reach(Some(&no_hands), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::Unboxed)
    );
    let mut bad_boundary = manifest.clone();
    bad_boundary["boundary"]["implement"] = json!("bogus");
    assert_eq!(
        read_worktree_reach(Some(&bad_boundary), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::UnreadableBoundary)
    );
    let mut bad_caps = manifest;
    bad_caps.as_object_mut().unwrap().remove("capabilities");
    assert_eq!(
        read_worktree_reach(Some(&bad_caps), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::UnreadableCapabilities)
    );
}

#[test]
fn replay_declaration_reads_pinned_manifest_and_fails_closed() {
    let manifest = json!({ "replay": { "implement": "deduplicates", "bad": "bogus" } });
    assert_eq!(
        read_replay_declaration(Some(&manifest), "implement"),
        ReplayMode::Deduplicates
    );
    assert_eq!(
        read_replay_declaration(Some(&manifest), "review"),
        ReplayMode::None
    );
    assert_eq!(
        read_replay_declaration(Some(&manifest), "bad"),
        ReplayMode::None
    );
    assert_eq!(read_replay_declaration(None, "implement"), ReplayMode::None);
}

#[test]
fn classify_terminal_enforces_ruled_retry_matrix() {
    // 1. Unresolved cleanup ALWAYS parks, even on a deduplicates site with echoed key.
    let mut unresolved = base_ctx();
    unresolved.declaration = ReplayMode::Deduplicates;
    unresolved.accepted_idempotency_key = Some("run-1:3");
    unresolved.cleanup_settled = false;
    assert_eq!(
        classify_terminal(
            &unresolved,
            TerminalInput::Indeterminate {
                reason: "killed".into()
            }
        ),
        ReplayDecision::ParkIndeterminate {
            reason: "killed".into(),
            basis: ReplayBasis::CleanupUnresolved,
        }
    );

    // 2. Pre-session refusal retries even when unboxed.
    let mut pre = base_ctx();
    pre.start_failure = true;
    assert_eq!(
        classify_terminal(
            &pre,
            TerminalInput::Failed {
                error: "provider 429".into()
            }
        ),
        ReplayDecision::RetryableFailed {
            error: "provider 429".into(),
            basis: ReplayBasis::PreSessionRefusal,
        }
    );

    // 3. Post-acceptance failure retries ONLY on WorktreeOnly reach.
    let mut wt = base_ctx();
    wt.reach = WorktreeReach::WorktreeOnly;
    assert_eq!(
        classify_terminal(
            &wt,
            TerminalInput::Failed {
                error: "exit 1".into()
            }
        ),
        ReplayDecision::RetryableFailed {
            error: "exit 1".into(),
            basis: ReplayBasis::WorktreeOnlyFailure,
        }
    );

    let beyond = base_ctx();
    match classify_terminal(
        &beyond,
        TerminalInput::Failed {
            error: "exit 1".into(),
        },
    ) {
        ReplayDecision::ParkIndeterminate { reason, basis } => {
            assert!(reason.contains("exit 1"), "{reason}");
            assert_eq!(
                basis,
                ReplayBasis::PartialSideEffectBeyondWorktree {
                    gap: ReachGap::Unboxed
                }
            );
        }
        other => panic!("expected park for beyond-worktree failure, got {other:?}"),
    }
}

#[test]
fn classify_terminal_enforces_indeterminate_and_deduplicates_rows() {
    // 4. Transport limit ALWAYS parks, for both `none` and `deduplicates` with echoed key.
    for declaration in [ReplayMode::None, ReplayMode::Deduplicates] {
        let mut limit = base_ctx();
        limit.declaration = declaration;
        limit.accepted_idempotency_key = Some("run-1:3");
        limit.transport_limit_exceeded = true;
        assert_eq!(
            classify_terminal(
                &limit,
                TerminalInput::Indeterminate {
                    reason: "line limit".into()
                }
            ),
            ReplayDecision::ParkIndeterminate {
                reason: "line limit".into(),
                basis: ReplayBasis::TransportLimitExceeded,
            }
        );
    }

    // 4b. Indeterminate deduplicates without an idempotency key parks UncertainOutcomeUndeclared.
    let mut no_key = base_ctx();
    no_key.declaration = ReplayMode::Deduplicates;
    no_key.idempotency_key = None;
    assert!(matches!(
        classify_terminal(
            &no_key,
            TerminalInput::Indeterminate {
                reason: "killed".into()
            }
        ),
        ReplayDecision::ParkIndeterminate {
            basis: ReplayBasis::UncertainOutcomeUndeclared,
            ..
        }
    ));

    // 5. Deduplicates + echoed key + settled cleanup converts indeterminate to retryable failed.
    let mut dedup = base_ctx();
    dedup.declaration = ReplayMode::Deduplicates;
    dedup.accepted_idempotency_key = Some("run-1:3");
    assert_eq!(
        classify_terminal(
            &dedup,
            TerminalInput::Indeterminate {
                reason: "killed".into()
            }
        ),
        ReplayDecision::RetryableFailed {
            error: "killed".into(),
            basis: ReplayBasis::DeduplicatedReplay {
                declaration: ReplayMode::Deduplicates,
                idempotency_key: "run-1:3".into(),
                delivering_attempt_id: "att-1".into(),
                received: ReceivedOutcome::indeterminate("killed"),
            },
        }
    );

    // 6. Deduplicates WITHOUT echoed key (or wrong key) parks IdentityNotDelivered.
    for echoed in [None, Some("run-1:999")] {
        let mut undelivered = base_ctx();
        undelivered.declaration = ReplayMode::Deduplicates;
        undelivered.accepted_idempotency_key = echoed;
        match classify_terminal(
            &undelivered,
            TerminalInput::Indeterminate {
                reason: "killed".into(),
            },
        ) {
            ReplayDecision::ParkIndeterminate { basis, .. } => {
                assert_eq!(
                    basis,
                    ReplayBasis::IdentityNotDelivered {
                        declaration: ReplayMode::Deduplicates,
                        expected_idempotency_key: "run-1:3".into(),
                    }
                );
            }
            other => panic!("expected park for undelivered identity, got {other:?}"),
        }
    }
}

#[test]
fn replay_basis_reads_valid_payloads_and_refuses_malformed() {
    assert_eq!(ReplayBasis::read(&json!({})), Ok(None));

    let valid = json!({
        "replay": {
            "basis": "deduplicated_replay",
            "declaration": "deduplicates",
            "idempotency_key": "r:3",
            "delivering_attempt_id": "a1",
            "received": { "status": "indeterminate", "reason": "killed" }
        }
    });
    assert_eq!(
        ReplayBasis::read(&valid),
        Ok(Some(ReplayBasis::DeduplicatedReplay {
            declaration: ReplayMode::Deduplicates,
            idempotency_key: "r:3".into(),
            delivering_attempt_id: "a1".into(),
            received: ReceivedOutcome::indeterminate("killed"),
        }))
    );

    let valid_refused = json!({
        "replay": {
            "basis": "deduplicated_replay",
            "declaration": "deduplicates",
            "idempotency_key": "r:3",
            "delivering_attempt_id": "a1",
            "received": { "status": "refused", "reason": "seat record refused" }
        }
    });
    assert_eq!(
        ReplayBasis::read(&valid_refused),
        Ok(Some(ReplayBasis::DeduplicatedReplay {
            declaration: ReplayMode::Deduplicates,
            idempotency_key: "r:3".into(),
            delivering_attempt_id: "a1".into(),
            received: ReceivedOutcome::refused("seat record refused"),
        }))
    );
    let bad_status = json!({
        "replay": {
            "basis": "deduplicated_replay",
            "declaration": "deduplicates",
            "idempotency_key": "r:3",
            "delivering_attempt_id": "a1",
            "received": { "status": "failed", "reason": "exit 1" }
        }
    });
    assert!(matches!(
        ReplayBasis::read(&bad_status),
        Err(ReplayEvidenceError::Malformed(_))
    ));

    let wrong_decl = json!({
        "replay": {
            "basis": "deduplicated_replay",
            "declaration": "none",
            "idempotency_key": "r:3",
            "delivering_attempt_id": "a1",
            "received": { "status": "indeterminate", "reason": "killed" }
        }
    });
    assert_eq!(
        ReplayBasis::read(&wrong_decl),
        Err(ReplayEvidenceError::WrongDeclaration)
    );

    let empty_key = json!({
        "replay": {
            "basis": "identity_not_delivered",
            "declaration": "deduplicates",
            "expected_idempotency_key": ""
        }
    });
    assert_eq!(
        ReplayBasis::read(&empty_key),
        Err(ReplayEvidenceError::EmptyField("expected_idempotency_key"))
    );
}

#[test]
fn effect_failed_with_replay_evidence_folds_identically_to_one_without() {
    let event = |seq, ty, payload| EnvelopeBuilder::new(ty, payload).seq(seq).build();
    let prefix = || {
        vec![
            event(
                1,
                EventType::RunStarted,
                json!({"feature": "f", "manifest": {}}),
            ),
            event(2, EventType::PhaseEntered, json!({"phase": "implement"})),
            event(
                3,
                EventType::EffectRequested,
                json!({"effect_id": "e1", "seat": "implement", "phase": "implement", "idempotency_key": "r:3", "input_digest": "d"}),
            ),
            event(
                4,
                EventType::EffectStarted,
                json!({"effect_id": "e1", "attempt_id": "a1", "driver": "exec"}),
            ),
        ]
    };

    let mut plain = prefix();
    plain.push(event(
        5,
        EventType::EffectFailed,
        json!({"effect_id": "e1", "attempt_id": "a1", "error": "killed"}),
    ));

    let mut with_replay = prefix();
    with_replay.push(event(
        5,
        EventType::EffectFailed,
        json!({
            "effect_id": "e1",
            "attempt_id": "a1",
            "error": "killed",
            "replay": {
                "basis": "deduplicated_replay",
                "declaration": "deduplicates",
                "idempotency_key": "r:3",
                "delivering_attempt_id": "a1",
                "received": { "status": "indeterminate", "reason": "killed" }
            }
        }),
    ));

    let state_plain = fold(&plain).unwrap();
    let state_replay = fold(&with_replay).unwrap();
    assert_eq!(state_plain, state_replay);
}

#[test]
fn worktree_reach_rejects_writable_binds_and_accepts_read_only_and_overlay_binds() {
    let manifest = boxed_manifest();

    // Read-only and overlay binds stay worktree-only (neither writes to the host).
    for mode in ["ro", "overlay"] {
        let mut confined = manifest.clone();
        confined["hands"]["implement"]["binds"] = json!([
            { "path": "/host/cache", "mode": mode, "mask": [] }
        ]);
        assert_eq!(
            read_worktree_reach(Some(&confined), "implement"),
            WorktreeReach::WorktreeOnly,
            "mode={mode}"
        );
    }

    // Writable host bind (`rw`) fails closed as WritableBind.
    let mut rw = manifest.clone();
    rw["hands"]["implement"]["binds"] = json!([
        { "path": "/host/ro", "mode": "ro", "mask": [] },
        { "path": "/host/out", "mode": "rw", "mask": [] }
    ]);
    assert_eq!(
        read_worktree_reach(Some(&rw), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::WritableBind {
            path: "/host/out".into()
        })
    );

    // Missing, non-array, malformed, empty-path, or unknown-mode binds fail closed.
    let mut missing_binds = manifest.clone();
    missing_binds["hands"]["implement"]
        .as_object_mut()
        .unwrap()
        .remove("binds");
    let bad_cases = [
        missing_binds,
        {
            let mut m = manifest.clone();
            m["hands"]["implement"]["binds"] = json!("not-an-array");
            m
        },
        {
            let mut m = manifest.clone();
            m["hands"]["implement"]["binds"] = json!(["not-an-object"]);
            m
        },
        {
            let mut m = manifest.clone();
            m["hands"]["implement"]["binds"] = json!([{ "path": "", "mode": "ro" }]);
            m
        },
        {
            let mut m = manifest;
            m["hands"]["implement"]["binds"] = json!([{ "path": "/host/x", "mode": "bogus" }]);
            m
        },
    ];
    for bad in bad_cases {
        assert_eq!(
            read_worktree_reach(Some(&bad), "implement"),
            WorktreeReach::BeyondWorktree(ReachGap::UnreadableHands),
            "{bad}"
        );
    }

    // WritableBind round-trips through ReplayBasis::read and refuses empty path.
    let valid_gap = json!({
        "replay": {
            "basis": "partial_side_effect_beyond_worktree",
            "gap": { "kind": "writable_bind", "path": "/host/out" }
        }
    });
    assert_eq!(
        ReplayBasis::read(&valid_gap),
        Ok(Some(ReplayBasis::PartialSideEffectBeyondWorktree {
            gap: ReachGap::WritableBind {
                path: "/host/out".into()
            }
        }))
    );
    let empty_path = json!({
        "replay": {
            "basis": "partial_side_effect_beyond_worktree",
            "gap": { "kind": "writable_bind", "path": "" }
        }
    });
    assert_eq!(
        ReplayBasis::read(&empty_path),
        Err(ReplayEvidenceError::EmptyField("gap.path"))
    );
}

#[test]
fn classify_failed_parks_beyond_worktree_even_on_deduplicates_site() {
    let mut dedup = base_ctx();
    dedup.declaration = ReplayMode::Deduplicates;
    dedup.accepted_idempotency_key = Some("run-1:3");
    match classify_terminal(
        &dedup,
        TerminalInput::Failed {
            error: "command exited with status 1".into(),
        },
    ) {
        ReplayDecision::ParkIndeterminate { reason, basis } => {
            assert_eq!(
                basis,
                ReplayBasis::PartialSideEffectBeyondWorktree {
                    gap: ReachGap::Unboxed
                }
            );
            assert!(
                reason.contains("command exited with status 1")
                    && reason.contains("seat reach is not proven to be its worktree"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("executor failure on unboxed deduplicates must park, got {other:?}"),
    }
}

#[test]
fn classify_refused_allows_deduplicated_retry_with_refused_status() {
    let mut dedup = base_ctx();
    dedup.declaration = ReplayMode::Deduplicates;
    dedup.accepted_idempotency_key = Some("run-1:3");
    assert_eq!(
        classify_terminal(
            &dedup,
            TerminalInput::Refused {
                reason: "seat record refused".into()
            }
        ),
        ReplayDecision::RetryableFailed {
            error: "seat record refused".into(),
            basis: ReplayBasis::DeduplicatedReplay {
                declaration: ReplayMode::Deduplicates,
                idempotency_key: "run-1:3".into(),
                delivering_attempt_id: "att-1".into(),
                received: ReceivedOutcome {
                    status: ReceivedStatus::Refused,
                    reason: "seat record refused".into(),
                },
            },
        }
    );

    // Worktree-only refused result keeps worktree_only_failure.
    let mut boxed = base_ctx();
    boxed.reach = WorktreeReach::WorktreeOnly;
    assert_eq!(
        classify_terminal(
            &boxed,
            TerminalInput::Refused {
                reason: "seat record refused".into()
            }
        ),
        ReplayDecision::RetryableFailed {
            error: "seat record refused".into(),
            basis: ReplayBasis::WorktreeOnlyFailure,
        }
    );
}

#[test]
fn classify_refused_parks_missing_key_limit_echo_and_cleanup_gaps() {
    let mut dedup = base_ctx();
    dedup.declaration = ReplayMode::Deduplicates;
    dedup.accepted_idempotency_key = Some("run-1:3");
    let assert_refused_unboxed =
        |ctx: &AttemptReplayContext<'_>, expected: &str| match classify_terminal(
            ctx,
            TerminalInput::Refused {
                reason: "seat record refused".into(),
            },
        ) {
            ReplayDecision::ParkIndeterminate { reason, basis } => {
                assert_eq!(
                    basis,
                    ReplayBasis::PartialSideEffectBeyondWorktree {
                        gap: ReachGap::Unboxed
                    }
                );
                assert!(reason.contains(expected), "unexpected reason: {reason}");
            }
            other => panic!("expected partial_side_effect_beyond_worktree, got {other:?}"),
        };

    // Non-deduplicating beyond-worktree refused result parks PartialSideEffectBeyondWorktree.
    assert_refused_unboxed(&base_ctx(), "seat reach is not proven to be its worktree");

    // Missing or empty idempotency key on refused deduplicates parks PartialSideEffectBeyondWorktree.
    for key in [None, Some("")] {
        let mut no_key = dedup.clone();
        no_key.idempotency_key = key;
        assert_refused_unboxed(&no_key, "no idempotency key");
    }

    // Transport limit exceeded stands over deduplication on refused results too.
    let mut limited = dedup.clone();
    limited.transport_limit_exceeded = true;
    assert_eq!(
        classify_terminal(
            &limited,
            TerminalInput::Refused {
                reason: "seat record refused".into()
            }
        ),
        ReplayDecision::ParkIndeterminate {
            reason: "seat record refused".into(),
            basis: ReplayBasis::TransportLimitExceeded,
        }
    );

    // Missing or mismatched echo parks IdentityNotDelivered.
    for echoed in [None, Some("run-1:999")] {
        let mut bad = dedup.clone();
        bad.accepted_idempotency_key = echoed;
        match classify_terminal(
            &bad,
            TerminalInput::Refused {
                reason: "seat record refused".into(),
            },
        ) {
            ReplayDecision::ParkIndeterminate { basis, .. } => assert_eq!(
                basis,
                ReplayBasis::IdentityNotDelivered {
                    declaration: ReplayMode::Deduplicates,
                    expected_idempotency_key: "run-1:3".into(),
                }
            ),
            other => panic!("expected park for missing/mismatched echo, got {other:?}"),
        }
    }

    // Unsettled cleanup parks CleanupUnresolved even on deduplicates Refused and Failed.
    let mut unsettled = dedup;
    unsettled.cleanup_settled = false;
    for outcome in [
        TerminalInput::Refused {
            reason: "seat record refused".into(),
        },
        TerminalInput::Failed {
            error: "seat record refused".into(),
        },
    ] {
        assert_eq!(
            classify_terminal(&unsettled, outcome),
            ReplayDecision::ParkIndeterminate {
                reason: "seat record refused".into(),
                basis: ReplayBasis::CleanupUnresolved,
            }
        );
    }
}

#[test]
fn replay_basis_and_worktree_reach_cover_every_malformed_and_gap_branch() {
    assert_eq!(ReplayMode::None.as_str(), "none");
    assert_eq!(ReplayMode::Deduplicates.as_str(), "deduplicates");

    for (raw, expected) in [
        (
            json!({"replay": {"basis": "deduplicated_replay", "declaration": "deduplicates", "idempotency_key": "", "delivering_attempt_id": "a", "received": {"status": "indeterminate", "reason": "k"}}}),
            Err(ReplayEvidenceError::EmptyField("idempotency_key")),
        ),
        (
            json!({"replay": {"basis": "deduplicated_replay", "declaration": "deduplicates", "idempotency_key": "r:1", "delivering_attempt_id": "", "received": {"status": "indeterminate", "reason": "k"}}}),
            Err(ReplayEvidenceError::EmptyField("delivering_attempt_id")),
        ),
        (
            json!({"replay": {"basis": "deduplicated_replay", "declaration": "deduplicates", "idempotency_key": "r:1", "delivering_attempt_id": "a", "received": {"status": "indeterminate", "reason": ""}}}),
            Err(ReplayEvidenceError::EmptyField("received.reason")),
        ),
        (
            json!({"replay": {"basis": "deduplicated_succeeded", "declaration": "none", "idempotency_key": "r:1", "delivering_attempt_id": "a"}}),
            Err(ReplayEvidenceError::WrongDeclaration),
        ),
        (
            json!({"replay": {"basis": "deduplicated_succeeded", "declaration": "deduplicates", "idempotency_key": "", "delivering_attempt_id": "a"}}),
            Err(ReplayEvidenceError::EmptyField("idempotency_key")),
        ),
        (
            json!({"replay": {"basis": "deduplicated_succeeded", "declaration": "deduplicates", "idempotency_key": "r:1", "delivering_attempt_id": ""}}),
            Err(ReplayEvidenceError::EmptyField("delivering_attempt_id")),
        ),
        (
            json!({"replay": {"basis": "identity_not_delivered", "declaration": "none", "expected_idempotency_key": "r:1"}}),
            Err(ReplayEvidenceError::WrongDeclaration),
        ),
        (
            json!({"replay": {"basis": "partial_side_effect_beyond_worktree", "gap": {"kind": "unboxed_boundary", "boundary": ""}}}),
            Err(ReplayEvidenceError::EmptyField("gap.boundary")),
        ),
        (
            json!({"replay": {"basis": "partial_side_effect_beyond_worktree", "gap": {"kind": "writes_capability", "capability": ""}}}),
            Err(ReplayEvidenceError::EmptyField("gap.capability")),
        ),
    ] {
        assert_eq!(ReplayBasis::read(&raw), expected, "{raw}");
    }
    for ok in [
        json!({"replay": {"basis": "cleanup_unresolved"}}),
        json!({"replay": {"basis": "deduplicated_succeeded", "declaration": "deduplicates", "idempotency_key": "r:1", "delivering_attempt_id": "a"}}),
        json!({"replay": {"basis": "partial_side_effect_beyond_worktree", "gap": {"kind": "unboxed_boundary", "boundary": "open"}}}),
        json!({"replay": {"basis": "partial_side_effect_beyond_worktree", "gap": {"kind": "writes_capability", "capability": "gh"}}}),
        json!({"replay": {"basis": "partial_side_effect_beyond_worktree", "gap": {"kind": "egress_policy"}}}),
        json!({"replay": {"basis": "partial_side_effect_beyond_worktree", "gap": {"kind": "unreadable_manifest"}}}),
    ] {
        assert!(ReplayBasis::read(&ok).unwrap().is_some(), "{ok}");
    }
    assert_eq!(
        classify_terminal(
            &base_ctx(),
            TerminalInput::Indeterminate {
                reason: "lost".into()
            }
        ),
        ReplayDecision::ParkIndeterminate {
            reason: "lost".into(),
            basis: ReplayBasis::UncertainOutcomeUndeclared,
        }
    );
}

#[test]
fn worktree_reach_rejects_every_unreadable_manifest_shape() {
    let mutate = |f: fn(&mut Value)| -> Value {
        let mut m = boxed_manifest();
        f(&mut m);
        m
    };
    for (m, gap) in [
        (mutate(|m| m["hands"] = json!({})), ReachGap::Unboxed),
        (
            mutate(|m| m["hands"] = json!([])),
            ReachGap::UnreadableHands,
        ),
        (
            mutate(|m| m["hands"]["implement"] = json!("workspace")),
            ReachGap::UnreadableHands,
        ),
        (
            mutate(|m| m["hands"]["implement"]["network"] = json!("off")),
            ReachGap::UnreadableHands,
        ),
        (
            mutate(|m| {
                m.as_object_mut().unwrap().remove("boundary");
            }),
            ReachGap::UnreadableBoundary,
        ),
        (
            mutate(|m| m["capabilities"]["sites"]["implement"]["candidates"] = json!("bad")),
            ReachGap::UnreadableCapabilities,
        ),
        (
            mutate(|m| m["capabilities"]["sites"]["implement"]["candidates"] = json!([{}])),
            ReachGap::UnreadableCapabilities,
        ),
        (
            mutate(|m| {
                m["capabilities"]["sites"]["implement"]["candidates"] =
                    json!([{"held": {"x": {}}}]);
            }),
            ReachGap::UnreadableCapabilities,
        ),
        (
            mutate(|m| {
                m["capabilities"]["sites"]["implement"]["candidates"] =
                    json!([{"held": {"x": {"classes": [123]}}}]);
            }),
            ReachGap::UnreadableCapabilities,
        ),
    ] {
        assert_eq!(
            read_worktree_reach(Some(&m), "implement"),
            WorktreeReach::BeyondWorktree(gap),
            "{m}"
        );
    }
}
