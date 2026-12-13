//! Subject scoping for HTTP lock proofs (decision 0156 ruling 4, decision 0071
//! rulings 2 and 5): one table classifies every `/v1` operation by which lock
//! subjects it touches, so both client proof attachment and server proof
//! verification refuse a lost lock only on its own subject while unrelated
//! subjects pass.

use serde::Deserialize;

use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LogOp, Op, ProjectionOp};

/// What a held HTTP lock proof stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LockSubject {
    Dispatch,
    Run(String),
    CooldownAppend,
}

/// The lock subjects one `/v1` request touches.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct RequestSubjects {
    pub(crate) dispatch: bool,
    pub(crate) cooldown: bool,
    pub(crate) runs: Vec<String>,
}

impl RequestSubjects {
    /// Whether this request touches `subject`.
    pub(crate) fn covers(&self, subject: &LockSubject) -> bool {
        match subject {
            LockSubject::Dispatch => self.dispatch,
            LockSubject::CooldownAppend => self.cooldown,
            LockSubject::Run(run_id) => self.runs.iter().any(|run| run == run_id),
        }
    }
}

#[derive(Deserialize)]
struct RunIdField {
    run_id: String,
}

#[derive(Deserialize)]
struct FencedStreamField {
    stream: RunIdField,
}

#[derive(Deserialize)]
struct MarkField {
    mark: RunIdField,
}

#[derive(Deserialize)]
struct SiteField {
    site: RunIdField,
}

#[derive(Deserialize)]
struct GrantsField {
    grants: Vec<RunIdField>,
}

fn run_field(body: &[u8]) -> Vec<String> {
    serde_json::from_slice::<RunIdField>(body)
        .map(|req| vec![req.run_id])
        .unwrap_or_default()
}

fn log_subjects(op: LogOp, body: &[u8]) -> RequestSubjects {
    match op {
        LogOp::CreateRun
        | LogOp::CreateRunWithEvents
        | LogOp::AppendEnvelopes
        | LogOp::ImportRunStream
        | LogOp::Head
        | LogOp::ReadStream
        | LogOp::ReadPendingCooldownStream
        | LogOp::Manifest
        | LogOp::RunMetadata
        | LogOp::RunClaimLease => RequestSubjects {
            runs: run_field(body),
            ..RequestSubjects::default()
        },
        LogOp::CreateRunWithEventsFenced => RequestSubjects {
            dispatch: true,
            cooldown: false,
            runs: serde_json::from_slice::<FencedStreamField>(body)
                .map(|req| vec![req.stream.run_id])
                .unwrap_or_default(),
        },
        LogOp::ListRunIds | LogOp::Identity => RequestSubjects::default(),
    }
}

fn claim_subjects(op: ClaimOp, body: &[u8]) -> RequestSubjects {
    match op {
        ClaimOp::ClaimCandidates
        | ClaimOp::ClaimNext
        | ClaimOp::DispatchHold
        | ClaimOp::ClaimLeaseStands
        | ClaimOp::ReclaimPort
        | ClaimOp::FailPort
        | ClaimOp::ReconcileReclaim
        | ClaimOp::AdoptPort => RequestSubjects {
            dispatch: true,
            ..RequestSubjects::default()
        },
        ClaimOp::LinkPort | ClaimOp::ReconcileLink | ClaimOp::SpawnPort => RequestSubjects {
            dispatch: true,
            cooldown: false,
            runs: run_field(body),
        },
        ClaimOp::DispatchHolder => RequestSubjects::default(),
    }
}

fn cooldown_subjects(op: CooldownOp, body: &[u8]) -> RequestSubjects {
    match op {
        CooldownOp::ApplyCooldowns
        | CooldownOp::ApplyCooldownsCounted
        | CooldownOp::MarkPending
        | CooldownOp::ClearPending
        | CooldownOp::ClearPendingWriter => RequestSubjects {
            dispatch: false,
            cooldown: true,
            runs: run_field(body),
        },
        CooldownOp::MarkPendingWriter => RequestSubjects {
            dispatch: false,
            cooldown: true,
            runs: serde_json::from_slice::<MarkField>(body)
                .map(|req| vec![req.mark.run_id])
                .unwrap_or_default(),
        },
        CooldownOp::AppendRound => RequestSubjects {
            dispatch: false,
            cooldown: true,
            runs: serde_json::from_slice::<SiteField>(body)
                .map(|req| vec![req.site.run_id])
                .unwrap_or_default(),
        },
        CooldownOp::SyncPending | CooldownOp::EndProbe => RequestSubjects {
            cooldown: true,
            ..RequestSubjects::default()
        },
        CooldownOp::CooldownRounds
        | CooldownOp::CooldownHeldRounds
        | CooldownOp::SettleProbeHolds => RequestSubjects {
            runs: run_field(body),
            ..RequestSubjects::default()
        },
        CooldownOp::ActiveCooldowns | CooldownOp::PendingRuns => RequestSubjects::default(),
    }
}

fn lift_subjects(op: LiftOp, body: &[u8]) -> RequestSubjects {
    match op {
        LiftOp::EffectLifts
        | LiftOp::LiftHighWater
        | LiftOp::MarkLiftHandled
        | LiftOp::IsLiftHandled => RequestSubjects {
            runs: run_field(body),
            ..RequestSubjects::default()
        },
        LiftOp::GrantLifts => RequestSubjects {
            runs: serde_json::from_slice::<GrantsField>(body)
                .map(|req| req.grants.into_iter().map(|g| g.run_id).collect())
                .unwrap_or_default(),
            ..RequestSubjects::default()
        },
    }
}

/// The lock subjects `op` with JSON payload `body` touches.
pub(crate) fn subjects_of(op: Op, body: &[u8]) -> RequestSubjects {
    match op {
        Op::Log(op) => log_subjects(op, body),
        Op::Projection(ProjectionOp::ApplyEnvelopes) => RequestSubjects {
            runs: run_field(body),
            ..RequestSubjects::default()
        },
        Op::Projection(ProjectionOp::ListRuns | ProjectionOp::RebuildFrom) => {
            RequestSubjects::default()
        }
        Op::Claim(op) => claim_subjects(op, body),
        Op::Entry(EntryOp::Latch) => RequestSubjects {
            dispatch: true,
            ..RequestSubjects::default()
        },
        Op::Entry(
            EntryOp::Enqueue
            | EntryOp::ListQueue
            | EntryOp::QueueEntry
            | EntryOp::Repin
            | EntryOp::ClaimGeneration
            | EntryOp::ClaimLease
            | EntryOp::Spawned,
        ) => RequestSubjects::default(),
        Op::Cooldown(op) => cooldown_subjects(op, body),
        Op::Lift(op) => lift_subjects(op, body),
        Op::Lock(_) => RequestSubjects::default(),
    }
}
