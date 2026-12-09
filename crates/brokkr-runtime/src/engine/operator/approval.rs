//! Fenced operator commands that journal `operator-approval/v1` grants,
//! rejections, and revocations (proposed decision 0147, #1608).
//!
//! Every digest assertion and ledger invariant is verified BEFORE anything is
//! appended; a refusal writes nothing to the journal.

use std::collections::{BTreeMap, BTreeSet};

use brokkr_core::approval::{
    latest_candidate_from_events, manifest_approvals, parse_rfc3339_nanos,
    policy_digest_from_manifest, ApprovalAction, ApprovalGateRule, ApprovalGrant, ApprovalId,
    ApprovalLedger, ApprovalRecord, ApprovalRefusal, ApprovalRejection, ApprovalRevocation,
    ApprovalScope, ApproverIdentity, RiskTier, APPROVAL_COMMAND,
};
use brokkr_core::canonical::sha256_hex;
use brokkr_core::dispatch::bundle_manifest_from_run;
use brokkr_core::envelope::EventEnvelope;
use brokkr_core::fold::Status;
use brokkr_store::Store;
use thiserror::Error;
use uuid::Uuid;

use super::{append_annotation, decided, EngineError};

/// Typed refusal returned by [`operator_approve`] and [`operator_reject`] when
/// no event is written.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApprovalOpRefusal {
    #[error("run '{run_id}' is already {status}; approvals apply only to live runs")]
    TerminalRun { run_id: String, status: String },
    #[error("run '{run_id}' pinned manifest is unreadable: {detail}")]
    UnreadableManifest { run_id: String, detail: String },
    #[error(
        "run '{run_id}' has no recorded candidate commit/tree in the journal; supply both --commit and --tree or wait for verify/approval park"
    )]
    MissingCandidate { run_id: String },
    #[error("candidate {field} moved: caller asserted '{asserted}', journal holds '{current}'")]
    AssertedDigestMismatch {
        field: &'static str,
        asserted: String,
        current: String,
    },
    #[error(
        "run '{run_id}' declares multiple distinct approval gates ({gates}); supply --action and --risk-tier or wait for an approval-gate park",
        gates = gates.join(", ")
    )]
    AmbiguousGate { run_id: String, gates: Vec<String> },
    #[error("approval expires_at '{expires_at}' is not after now '{now}'")]
    AlreadyExpired { expires_at: String, now: String },
    #[error(transparent)]
    Ledger(#[from] ApprovalRefusal),
}

macro_rules! approval_ask {
    ($(#[$doc:meta])* $name:ident<$scope:lifetime> { $($fields:tt)* }) => {
        $(#[$doc])*
        pub struct $name<$scope> {
            pub approver_id: &$scope str,
            pub source: Option<&$scope str>,
            $($fields)*
            pub approval_id: Option<&$scope str>,
            pub action: Option<ApprovalAction>,
            pub risk_tier: Option<RiskTier>,
            pub expected_commit: Option<&$scope str>,
            pub expected_tree: Option<&$scope str>,
            pub expected_bundle_digest: Option<&$scope str>,
            pub expected_policy_digest: Option<&$scope str>,
        }
    };
}

approval_ask! {
    /// Inputs for [`operator_approve`].
    ApproveAsk<'a> {
        pub note: &'a str,
        pub expires_at: Option<&'a str>,
    }
}

approval_ask! {
    /// Inputs for [`operator_reject`]. With `approval_id`, revoke that grant
    /// after checking supplied assertions. Otherwise, reject the candidate scope.
    RejectAsk<'a> {
        pub reason: &'a str,
    }
}

enum ScopeIntent {
    Grant,
    Reject,
}

struct ExpectedDigests<'a> {
    commit: Option<&'a str>,
    tree: Option<&'a str>,
    bundle: Option<&'a str>,
    policy: Option<&'a str>,
}

/// Record a digest-bound, single-use operator approval grant in the journal,
/// fenced on the head this verification read (decision 0029).
pub fn operator_approve(
    store: &mut Store,
    run_id: &str,
    ask: &ApproveAsk<'_>,
    now: &str,
) -> Result<EventEnvelope, EngineError> {
    let (events, head) = read_live_run(store, run_id)?;

    let scope = resolve_scope(
        store,
        run_id,
        &events,
        (ask.action, ask.risk_tier),
        ScopeIntent::Grant,
        &ExpectedDigests {
            commit: ask.expected_commit,
            tree: ask.expected_tree,
            bundle: ask.expected_bundle_digest,
            policy: ask.expected_policy_digest,
        },
    )?;

    if let Some(expires_at) = ask.expires_at {
        let now_nanos = parse_rfc3339_nanos("now", now).map_err(refused_ledger)?;
        let exp_nanos = parse_rfc3339_nanos("expires_at", expires_at).map_err(refused_ledger)?;
        if now_nanos >= exp_nanos {
            return Err(EngineError::ApprovalRefused(
                ApprovalOpRefusal::AlreadyExpired {
                    expires_at: expires_at.to_string(),
                    now: now.to_string(),
                },
            ));
        }
    }

    let approval_id = match ask.approval_id {
        Some(raw) => ApprovalId::new(raw).map_err(refused_ledger)?,
        None => {
            ApprovalId::new(format!("appr-{}", Uuid::new_v4().simple())).map_err(refused_ledger)?
        }
    };
    let approver = ApproverIdentity::new(
        ask.approver_id,
        Some(ask.source.unwrap_or("local-cli").to_string()),
    )
    .map_err(refused_ledger)?;

    let grant = ApprovalGrant {
        approval_id,
        scope,
        approver,
        expires_at: ask.expires_at.map(str::to_string),
        note: Some(ask.note.to_string()),
    };
    let mut ledger = ApprovalLedger::fold_events(&events).map_err(refused_ledger)?;
    ledger
        .record_grant(grant.clone(), 0)
        .map_err(refused_ledger)?;

    append_annotation(
        store,
        run_id,
        &head,
        APPROVAL_COMMAND,
        ask.approver_id,
        ApprovalRecord::Grant(grant),
    )
}

/// Record either a revocation of an existing granted `approval_id` or an
/// explicit rejection of the run's current candidate scope, fenced on the
/// journal head (decision 0029).
pub fn operator_reject(
    store: &mut Store,
    run_id: &str,
    ask: &RejectAsk<'_>,
) -> Result<EventEnvelope, EngineError> {
    let (events, head) = read_live_run(store, run_id)?;

    let approver = ApproverIdentity::new(
        ask.approver_id,
        Some(ask.source.unwrap_or("local-cli").to_string()),
    )
    .map_err(refused_ledger)?;
    let mut ledger = ApprovalLedger::fold_events(&events).map_err(refused_ledger)?;

    let record = if let Some(target_id) = ask.approval_id {
        let approval_id = ApprovalId::new(target_id).map_err(refused_ledger)?;
        let entry = ledger.get(&approval_id).ok_or_else(|| {
            refused_ledger(ApprovalRefusal::UnknownApprovalId {
                approval_id: approval_id.clone(),
            })
        })?;
        let current_candidate = latest_candidate_from_events(&events);
        verify_revoke_assertions(&entry.scope, current_candidate.as_ref(), ask)?;
        let revocation = ApprovalRevocation {
            approval_id,
            approver,
            reason: ask.reason.to_string(),
        };
        ledger
            .record_revoke(revocation.clone(), 0)
            .map_err(refused_ledger)?;
        ApprovalRecord::Revoke(revocation)
    } else {
        let expected = ExpectedDigests {
            commit: ask.expected_commit,
            tree: ask.expected_tree,
            bundle: ask.expected_bundle_digest,
            policy: ask.expected_policy_digest,
        };
        let scope = resolve_scope(
            store,
            run_id,
            &events,
            (ask.action, ask.risk_tier),
            ScopeIntent::Reject,
            &expected,
        )?;
        let approval_id =
            ApprovalId::new(format!("rej-{}", Uuid::new_v4().simple())).map_err(refused_ledger)?;
        let rejection = ApprovalRejection {
            approval_id,
            scope,
            approver,
            reason: ask.reason.to_string(),
        };
        ledger
            .record_reject(rejection.clone(), 0)
            .map_err(refused_ledger)?;
        ApprovalRecord::Reject(rejection)
    };

    append_annotation(
        store,
        run_id,
        &head,
        APPROVAL_COMMAND,
        ask.approver_id,
        record,
    )
}

fn verify_revoke_assertions(
    scope: &ApprovalScope,
    current_candidate: Option<&brokkr_core::approval::JournalCandidate>,
    ask: &RejectAsk<'_>,
) -> Result<(), EngineError> {
    assert_digest_matches("commit", ask.expected_commit, &scope.candidate_commit)?;
    assert_digest_matches("tree", ask.expected_tree, &scope.candidate_tree)?;
    if let Some(current) = current_candidate {
        assert_digest_matches("commit", ask.expected_commit, &current.commit)?;
        assert_digest_matches("tree", ask.expected_tree, &current.tree)?;
    }
    assert_digest_matches(
        "bundle_digest",
        ask.expected_bundle_digest,
        &scope.bundle_digest,
    )?;
    assert_digest_matches(
        "policy_digest",
        ask.expected_policy_digest,
        &scope.policy_digest,
    )?;
    assert_scope_kind(scope, ask.action, ask.risk_tier)
}

fn assert_scope_kind(
    scope: &ApprovalScope,
    action: Option<ApprovalAction>,
    risk_tier: Option<RiskTier>,
) -> Result<(), EngineError> {
    assert_digest_matches(
        "action",
        action.map(ApprovalAction::as_str),
        scope.action.as_str(),
    )?;
    assert_digest_matches(
        "risk_tier",
        risk_tier.map(RiskTier::as_str),
        scope.risk_tier.as_str(),
    )?;
    Ok(())
}

fn read_live_run(
    store: &mut Store,
    run_id: &str,
) -> Result<(Vec<EventEnvelope>, super::Head), EngineError> {
    let events = store.load(run_id)?;
    let (state, head) = decided(store, run_id, &events)?;
    refuse_terminal(run_id, state.run.status())?;
    Ok((events, head))
}

fn refuse_terminal(run_id: &str, status: Status) -> Result<(), EngineError> {
    if matches!(status, Status::Completed | Status::Stopped) {
        return Err(EngineError::ApprovalRefused(
            ApprovalOpRefusal::TerminalRun {
                run_id: run_id.to_string(),
                status: status.as_str().to_string(),
            },
        ));
    }
    Ok(())
}

fn refused_ledger(err: ApprovalRefusal) -> EngineError {
    EngineError::ApprovalRefused(ApprovalOpRefusal::Ledger(err))
}

fn assert_digest_matches(
    field: &'static str,
    asserted: Option<&str>,
    current: &str,
) -> Result<(), EngineError> {
    if let Some(expected) = asserted {
        if expected != current {
            return Err(EngineError::ApprovalRefused(
                ApprovalOpRefusal::AssertedDigestMismatch {
                    field,
                    asserted: expected.to_string(),
                    current: current.to_string(),
                },
            ));
        }
    }
    Ok(())
}

fn resolve_scope(
    store: &Store,
    run_id: &str,
    events: &[EventEnvelope],
    (action_override, tier_override): (Option<ApprovalAction>, Option<RiskTier>),
    intent: ScopeIntent,
    expected: &ExpectedDigests<'_>,
) -> Result<ApprovalScope, EngineError> {
    let raw_manifest = store.manifest(run_id)?;
    let base_manifest = bundle_manifest_from_run(&raw_manifest).map_err(|err| {
        EngineError::ApprovalRefused(ApprovalOpRefusal::UnreadableManifest {
            run_id: run_id.to_string(),
            detail: err.to_string(),
        })
    })?;
    let bundle_digest = sha256_hex(&base_manifest);
    let approvals = manifest_approvals(&base_manifest).map_err(refused_ledger)?;
    let policy_digest = match &approvals {
        Some(approvals) => approvals.policy_digest.clone(),
        None => policy_digest_from_manifest(&base_manifest).map_err(refused_ledger)?,
    };
    assert_digest_matches("bundle_digest", expected.bundle, &bundle_digest)?;
    assert_digest_matches("policy_digest", expected.policy, &policy_digest)?;

    let (candidate_commit, candidate_tree, parked_scope) =
        resolve_candidate(run_id, events, expected)?;

    let (action, risk_tier) = resolve_action_and_tier(
        run_id,
        approvals.as_ref().map(|section| &section.gates),
        parked_scope.as_ref(),
        (action_override, tier_override),
        intent,
    )?;
    let scope = ApprovalScope {
        run_id: run_id.to_string(),
        action,
        candidate_commit,
        candidate_tree,
        bundle_digest,
        policy_digest,
        risk_tier,
    };
    scope.validate().map_err(refused_ledger)?;
    Ok(scope)
}

fn resolve_candidate(
    run_id: &str,
    events: &[EventEnvelope],
    expected: &ExpectedDigests<'_>,
) -> Result<(String, String, Option<ApprovalScope>), EngineError> {
    match latest_candidate_from_events(events) {
        Some(cand) => {
            assert_digest_matches("commit", expected.commit, &cand.commit)?;
            assert_digest_matches("tree", expected.tree, &cand.tree)?;
            Ok((cand.commit, cand.tree, cand.expected_scope))
        }
        None => match (expected.commit, expected.tree) {
            (Some(commit), Some(tree)) => Ok((commit.to_string(), tree.to_string(), None)),
            _ => Err(EngineError::ApprovalRefused(
                ApprovalOpRefusal::MissingCandidate {
                    run_id: run_id.to_string(),
                },
            )),
        },
    }
}

fn resolve_action_and_tier(
    run_id: &str,
    gates: Option<&BTreeMap<String, ApprovalGateRule>>,
    parked_scope: Option<&ApprovalScope>,
    (action_override, tier_override): (Option<ApprovalAction>, Option<RiskTier>),
    intent: ScopeIntent,
) -> Result<(ApprovalAction, RiskTier), EngineError> {
    if let Some(scope) = parked_scope {
        if matches!(intent, ScopeIntent::Reject) {
            assert_scope_kind(scope, action_override, tier_override)?;
        }
        return Ok((
            action_override.unwrap_or(scope.action),
            tier_override.unwrap_or(scope.risk_tier),
        ));
    }
    let Some(gates) = gates else {
        return Ok((
            action_override.unwrap_or(ApprovalAction::Ship),
            tier_override.unwrap_or(RiskTier::High),
        ));
    };
    let action = match action_override {
        Some(action) => action,
        None => unique_gate_action(run_id, gates)?,
    };
    let risk_tier = match tier_override {
        Some(tier) => tier,
        None => unique_gate_tier(run_id, gates, action)?,
    };
    Ok((action, risk_tier))
}

fn unique_gate_action(
    run_id: &str,
    gates: &BTreeMap<String, ApprovalGateRule>,
) -> Result<ApprovalAction, EngineError> {
    let actions: BTreeSet<ApprovalAction> = gates.values().map(|rule| rule.action).collect();
    if actions.len() == 1 {
        return Ok(*actions.iter().next().expect("non-empty unique action"));
    }
    Err(EngineError::ApprovalRefused(
        ApprovalOpRefusal::AmbiguousGate {
            run_id: run_id.to_string(),
            gates: gate_labels(gates),
        },
    ))
}

fn unique_gate_tier(
    run_id: &str,
    gates: &BTreeMap<String, ApprovalGateRule>,
    action: ApprovalAction,
) -> Result<RiskTier, EngineError> {
    let matching: BTreeSet<RiskTier> = gates
        .values()
        .filter(|rule| rule.action == action)
        .map(|rule| rule.risk_tier)
        .collect();
    let tiers = if matching.is_empty() {
        gates.values().map(|rule| rule.risk_tier).collect()
    } else {
        matching
    };
    if tiers.len() == 1 {
        return Ok(*tiers.iter().next().expect("non-empty unique tier"));
    }
    Err(EngineError::ApprovalRefused(
        ApprovalOpRefusal::AmbiguousGate {
            run_id: run_id.to_string(),
            gates: gate_labels(gates),
        },
    ))
}

fn gate_labels(gates: &BTreeMap<String, ApprovalGateRule>) -> Vec<String> {
    gates
        .iter()
        .map(|(phase, rule)| format!("{phase} ({}/{})", rule.action, rule.risk_tier))
        .collect()
}
