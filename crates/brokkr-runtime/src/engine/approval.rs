//! Runtime opt-in digest-bound operator approval gate enforcement
//! (decision 0147, #1608; research 0014).
//!
//! Runs before any seat attempt starts for a gated phase so irreversible
//! effects (such as `ship`) never execute without valid, unexpired,
//! single-use operator approval bound to the exact current candidate commit,
//! tree, bundle digest, and policy digest.

use brokkr_core::approval::{
    manifest_approvals, ApprovalGateProblemCode, ApprovalGateProblemEvidence, ApprovalGateRule,
    ApprovalLedger, ApprovalParkEvidence, ApprovalRecord, ApprovalRefusal, ApprovalScope,
    ManifestApprovals, APPROVAL_COMMAND,
};
use brokkr_core::canonical::sha256_hex;
use brokkr_core::dispatch::bundle_manifest_from_run;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::fold::RunState;
use brokkr_core::park::{Park, ParkCause};
use serde::Deserialize;
use serde_json::{json, Value};
use thiserror::Error;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use super::decide::{CandidateReading, VerifiedCandidate, VerifiedWitnessCheck};
use super::dispatch::Dispatch;
use super::payloads::{into_value, OperatorCommandedPayload};
use super::{Engine, EngineError};

/// Approval state for the run, from its opening policy through driver handoff.
#[derive(Default)]
pub(super) struct ApprovalDispatch {
    /// The opening event supplies both digests and every gate for this engine.
    policy: std::sync::OnceLock<Result<Option<PinnedApprovalPolicy>, ApprovalRefusal>>,
    pub(super) target: Option<ApprovedTarget>,
    pub(super) seams: ApprovalSeams,
}

struct PinnedApprovalPolicy {
    bundle_digest: String,
    approvals: ManifestApprovals,
}

impl PinnedApprovalPolicy {
    fn from_opening(events: &[EventEnvelope]) -> Result<Option<Self>, ApprovalRefusal> {
        // The fold admits an attempt only after applying run/started.
        let manifest = &events[0].payload["manifest"];
        let Some(approvals) = manifest_approvals(manifest)? else {
            return Ok(None);
        };
        let bundle =
            bundle_manifest_from_run(manifest).map_err(|error| ApprovalRefusal::InvalidField {
                field: "manifest",
                detail: error.to_string(),
            })?;
        Ok(Some(Self {
            bundle_digest: sha256_hex(&bundle),
            approvals,
        }))
    }
}

/// Verified target commit/tree bound by a consumed approval quorum, carried to
/// driver handoff so the engine re-verifies clean HEAD/tree immediately before
/// spawning any driver subprocess (decision 0147 ruling 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ApprovedTarget {
    pub(super) phase: String,
    pub(super) scope: ApprovalScope,
}

/// Optional closure seams for testing approval-gate consumption atomicity and
/// handoff re-verification (decision 0071 ruling 2, decision 0147).
pub(super) type ConsumeHook = Box<dyn FnOnce() + Send>;
pub(super) type HandoffHook = Box<dyn FnOnce(&std::path::Path) + Send>;

#[derive(Default)]
pub(super) struct ApprovalSeams {
    pub(super) before_consume: Option<ConsumeHook>,
    pub(super) before_handoff: Option<HandoffHook>,
}

/// Outcome of evaluating an opt-in approval gate before starting a seat attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ApprovalGateOutcome {
    /// Phase has no approval gate (`None`), or valid approvals were consumed
    /// atomically for the returned verified target (`Some`).
    Proceed(Option<ApprovedTarget>),
    /// Gate refused and parked the run awaiting operator approval.
    Parked,
}

/// Typed pre-quorum refusal raised before evaluating the approval ledger.
#[derive(Debug, Error)]
enum GateProblem<'a> {
    #[error("approval gate on phase '{phase}' refused: worktree is dirty")]
    DirtyWorktree { phase: &'a str },
    #[error("approval gate on phase '{phase}' refused: worktree has no git commit")]
    NoCommit { phase: &'a str },
    #[error(
        "approval gate on phase '{phase}' refused: candidate differs from the journaled verified HEAD/tree"
    )]
    CandidateDrift {
        phase: &'a str,
        expected: VerifiedCandidate,
        observed: VerifiedCandidate,
    },
    #[error(
        "approval gate on phase '{phase}' refused: verified candidate witness is missing or unreadable"
    )]
    MissingWitness { phase: &'a str },
}

impl GateProblem<'_> {
    fn evidence(&self) -> ApprovalGateProblemEvidence {
        match self {
            GateProblem::DirtyWorktree { phase } => ApprovalGateProblemEvidence {
                code: ApprovalGateProblemCode::DirtyWorktree,
                phase: (*phase).to_string(),
                verified_commit: None,
                verified_tree: None,
                observed_commit: None,
                observed_tree: None,
            },
            GateProblem::NoCommit { phase } => ApprovalGateProblemEvidence {
                code: ApprovalGateProblemCode::NoCommit,
                phase: (*phase).to_string(),
                verified_commit: None,
                verified_tree: None,
                observed_commit: None,
                observed_tree: None,
            },
            GateProblem::CandidateDrift {
                phase,
                expected,
                observed,
            } => ApprovalGateProblemEvidence {
                code: ApprovalGateProblemCode::CandidateDrift,
                phase: (*phase).to_string(),
                verified_commit: Some(expected.head.clone()),
                verified_tree: Some(expected.tree.clone()),
                observed_commit: Some(observed.head.clone()),
                observed_tree: Some(observed.tree.clone()),
            },
            GateProblem::MissingWitness { phase } => ApprovalGateProblemEvidence {
                code: ApprovalGateProblemCode::MissingWitness,
                phase: (*phase).to_string(),
                verified_commit: None,
                verified_tree: None,
                observed_commit: None,
                observed_tree: None,
            },
        }
    }
}

#[derive(Deserialize)]
struct IndeterminateHandoffPayload {
    approval_gate_problem: Option<ApprovalGateProblemEvidence>,
}

/// Extract typed approval-handoff drift evidence carried on an
/// `effect/indeterminate` settlement, if present.
pub(super) fn handoff_problem_of(event: &EventEnvelope) -> Option<ApprovalGateProblemEvidence> {
    IndeterminateHandoffPayload::deserialize(&event.payload)
        .ok()?
        .approval_gate_problem
}

impl Engine {
    /// Enforce the opt-in approval gate configured for `seat`, if any.
    /// Atomically consumes all selected approval IDs in one fenced transaction
    /// before proceeding, or parks the run with typed evidence naming exact
    /// expected digests.
    pub(super) fn enforce_approval_gate(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
        seat: &str,
    ) -> Result<ApprovalGateOutcome, EngineError> {
        let policy = self
            .approvals
            .policy
            .get_or_init(|| PinnedApprovalPolicy::from_opening(events))
            .as_ref()
            .map_err(|error| EngineError::PinnedApprovalPolicy(error.clone()))?;
        let Some((policy, gate)) = policy
            .as_ref()
            .and_then(|policy| Some((policy, policy.approvals.gates.get(seat)?)))
        else {
            return Ok(ApprovalGateOutcome::Proceed(None));
        };
        let found = match self.read_gate_candidate(seat, state) {
            Ok(candidate) => candidate,
            Err(problem) => {
                let reason = problem.to_string();
                let evidence = json!({ "approval_gate_problem": problem.evidence() });
                self.park_with_evidence(&Park::ruled(reason), evidence)?;
                return Ok(ApprovalGateOutcome::Parked);
            }
        };
        let scope = self.expected_approval_scope(policy, gate, &found);
        let required = gate.required_approvals;
        let mut ledger = match ApprovalLedger::fold_events(events) {
            Ok(ledger) => ledger,
            Err(err) => {
                let reason =
                    format!("approval gate refused: journal approval ledger invalid: {err}");
                self.park_approval_refusal(seat, &scope, (required, 0), reason)?;
                return Ok(ApprovalGateOutcome::Parked);
            }
        };
        let now = (self.cooldown.clock.now)()
            .format(&Rfc3339)
            .expect("clock instant formats as RFC 3339");
        let note = Some(format!("consumed before executing phase '{seat}'"));
        match ledger.consume_quorum(&scope, required, &now, seat, note) {
            Ok(consumptions) => {
                let payloads: Vec<Value> = consumptions
                    .into_iter()
                    .map(|consumption| {
                        let command_id = Uuid::new_v4().to_string();
                        let record = ApprovalRecord::Consume(consumption);
                        into_value(&OperatorCommandedPayload {
                            command_id: &command_id,
                            command: APPROVAL_COMMAND,
                            operator: "engine",
                            args: &record,
                        })
                    })
                    .collect();
                self.append_fenced_batch(EventType::OperatorCommanded, &payloads)?;
                Ok(ApprovalGateOutcome::Proceed(Some(ApprovedTarget {
                    phase: seat.to_string(),
                    scope,
                })))
            }
            Err(refusal) => {
                let valid_distinct = match &refusal {
                    ApprovalRefusal::QuorumNotMet { valid_distinct, .. } => *valid_distinct,
                    _ => 0,
                };
                let req = (required, valid_distinct);
                self.park_approval_refusal(seat, &scope, req, refusal.to_string())?;
                Ok(ApprovalGateOutcome::Parked)
            }
        }
    }

    /// Re-verify clean worktree HEAD/tree matches the consumed approval scope
    /// immediately before spawning any driver subprocess. If a concurrent writer
    /// moved HEAD or dirtied the checkout between consumption and driver
    /// handoff, refuse to launch and settle the open attempt as
    /// `effect/indeterminate` carrying typed candidate-drift evidence.
    pub(super) fn verify_approved_target_before_launch(
        &mut self,
        at: &Dispatch<'_>,
    ) -> Result<bool, EngineError> {
        let Some(target) = self.approvals.target.clone() else {
            return Ok(true);
        };
        if let Some(hook) = self.approvals.seams.before_handoff.take() {
            hook(&self.repo);
        }
        let excludes = self.verified_scratch_excludes();
        let observed = self.live_candidate_reading(excludes);
        let matched = matches!(
            &observed,
            CandidateReading::Verified(live)
                if live.head == target.scope.candidate_commit
                    && live.tree == target.scope.candidate_tree
        );
        if matched {
            return Ok(true);
        }
        self.spans.abandon();
        let (observed_commit, observed_tree, observed_desc) = describe_handoff_drift(observed);
        let reason = format!(
            "approval gate handoff refused on phase '{}': worktree drifted from consumed target commit {} (tree {}) to {observed_desc}",
            target.phase, target.scope.candidate_commit, target.scope.candidate_tree
        );
        let problem = ApprovalGateProblemEvidence {
            code: ApprovalGateProblemCode::HandoffCandidateDrift,
            phase: target.phase,
            verified_commit: Some(target.scope.candidate_commit),
            verified_tree: Some(target.scope.candidate_tree),
            observed_commit,
            observed_tree,
        };
        let mut payload =
            super::payloads::effect_indeterminate(at.effect_id, at.attempt_id, &reason);
        payload["approval_gate_problem"] =
            serde_json::to_value(&problem).expect("approval gate problem serializes");
        let cause = Some(at.attempt_id.to_string());
        self.append(EventType::EffectIndeterminate, payload, cause)?;
        Ok(false)
    }

    fn read_gate_candidate<'a>(
        &self,
        phase: &'a str,
        state: &RunState,
    ) -> Result<VerifiedCandidate, GateProblem<'a>> {
        let excludes = self.verified_scratch_excludes();
        let live = self.live_candidate_reading(excludes);
        let found = match &live {
            CandidateReading::Verified(candidate) => candidate.clone(),
            CandidateReading::Unclean
            | CandidateReading::OwnershipRefused
            | CandidateReading::Unreadable
            | CandidateReading::Unanswered(_) => {
                return Err(GateProblem::DirtyWorktree { phase });
            }
            CandidateReading::NoCommit => return Err(GateProblem::NoCommit { phase }),
        };
        if !self.phase_holds_verified_witness(phase) {
            return Ok(found);
        }
        match self.check_verified_witness(phase, state, || live) {
            VerifiedWitnessCheck::Satisfied => Ok(found),
            VerifiedWitnessCheck::MissingWitness
            | VerifiedWitnessCheck::OwnershipRefused
            | VerifiedWitnessCheck::Unreadable
            | VerifiedWitnessCheck::Unanswered(_) => Err(GateProblem::MissingWitness { phase }),
            VerifiedWitnessCheck::Drift { expected } => Err(GateProblem::CandidateDrift {
                phase,
                expected,
                observed: found,
            }),
        }
    }

    fn expected_approval_scope(
        &self,
        policy: &PinnedApprovalPolicy,
        gate: &ApprovalGateRule,
        candidate: &VerifiedCandidate,
    ) -> ApprovalScope {
        ApprovalScope {
            run_id: self.run_id.clone(),
            action: gate.action,
            candidate_commit: candidate.head.clone(),
            candidate_tree: candidate.tree.clone(),
            bundle_digest: policy.bundle_digest.clone(),
            policy_digest: policy.approvals.policy_digest.clone(),
            risk_tier: gate.risk_tier,
        }
    }

    fn park_approval_refusal(
        &mut self,
        phase: &str,
        scope: &ApprovalScope,
        (required_approvals, valid_distinct): (u32, u32),
        reason: String,
    ) -> Result<(), EngineError> {
        let evidence = ApprovalParkEvidence {
            phase: phase.to_string(),
            scope: scope.clone(),
            required_approvals,
            valid_distinct,
            refusal: reason.clone(),
        };
        let cause = ParkCause::ruled(None, reason.clone());
        self.park_with_evidence(
            &Park::new(reason, cause),
            json!({ "approval_gate": evidence }),
        )
    }
}

fn describe_handoff_drift(observed: CandidateReading) -> (Option<String>, Option<String>, String) {
    match observed {
        CandidateReading::Verified(live) => {
            let desc = format!("commit {} (tree {})", live.head, live.tree);
            (Some(live.head), Some(live.tree), desc)
        }
        CandidateReading::Unclean
        | CandidateReading::OwnershipRefused
        | CandidateReading::Unreadable => (None, None, "dirty worktree".to_string()),
        CandidateReading::Unanswered(cause) => (
            None,
            None,
            format!("a worktree git gave no answer of: {cause}"),
        ),
        CandidateReading::NoCommit => (None, None, "no git commit".to_string()),
    }
}

#[cfg(test)]
mod drift_description_tests {
    use super::*;

    #[test]
    fn describe_handoff_drift_formats_unanswered_reading() {
        let (commit, tree, desc) = describe_handoff_drift(CandidateReading::Unanswered(
            brokkr_hands::hands::Unanswered::Deadline,
        ));
        assert_eq!((commit, tree), (None, None));
        assert!(desc.starts_with("a worktree git gave no answer of:"));
    }
}
