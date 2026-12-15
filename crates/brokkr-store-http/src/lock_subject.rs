//! Subject scoping for HTTP lock proofs (decision 0156 ruling 4, decision 0071
//! rulings 2, 3 and 5): one table classifies every `/v1` operation by which
//! lock subjects it touches, decoding the closed request types from
//! [`crate::body`] directly so classification can never drift from the server
//! handlers.

use serde::de::DeserializeOwned;

use brokkr_store::ports::EntryPin;
use brokkr_store::EntryId;

use crate::body::{
    AdoptReq, AppendReq, ApplyReq, CommandReq, EffectReq, EnvelopesReq, FencedCreateReq, GrantReq,
    LinkReq, ManifestReq, MarkReq, PendingReadReq, ReadReq, RoundReq, RunReq, SettleReq, SiteReq,
    SpawnReq, StreamReq, SyncPendingReq, SyncPendingScope, WriterMarkReq, WriterReq,
};
use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LockOp, LogOp, Op, ProjectionOp};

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
    pub(crate) any_run: bool,
    pub(crate) runs: Vec<String>,
    pub(crate) entry_pin: Option<EntryPin>,
}

impl RequestSubjects {
    /// Whether this request touches no lock subjects at all.
    pub(crate) fn is_empty(&self) -> bool {
        !self.dispatch && !self.cooldown && !self.any_run && self.runs.is_empty()
    }

    /// Whether this request touches `subject`.
    pub(crate) fn covers(&self, subject: &LockSubject) -> bool {
        match subject {
            LockSubject::Dispatch => self.dispatch,
            LockSubject::CooldownAppend => self.cooldown,
            LockSubject::Run(run_id) => self.any_run || self.runs.iter().any(|run| run == run_id),
        }
    }
}

fn one_run<Q: DeserializeOwned>(body: &[u8], run_id: fn(Q) -> String) -> Vec<String> {
    serde_json::from_slice::<Q>(body)
        .map(|req| vec![run_id(req)])
        .unwrap_or_default()
}

fn run_only(runs: Vec<String>) -> RequestSubjects {
    RequestSubjects {
        runs,
        ..RequestSubjects::default()
    }
}

fn cooldown_run(runs: Vec<String>) -> RequestSubjects {
    RequestSubjects {
        cooldown: true,
        runs,
        ..RequestSubjects::default()
    }
}

fn log_subjects(op: LogOp, body: &[u8]) -> RequestSubjects {
    match op {
        LogOp::CreateRun => run_only(one_run::<ManifestReq>(body, |r| r.run_id)),
        LogOp::CreateRunWithEvents | LogOp::ImportRunStream => {
            run_only(one_run::<StreamReq>(body, |r| r.run_id))
        }
        LogOp::AppendEnvelopes => run_only(one_run::<AppendReq>(body, |r| r.run_id)),
        LogOp::Head | LogOp::Manifest | LogOp::RunMetadata | LogOp::RunClaimLease => {
            run_only(one_run::<RunReq>(body, |r| r.run_id))
        }
        LogOp::ReadStream => run_only(one_run::<ReadReq>(body, |r| r.run_id)),
        LogOp::ReadPendingCooldownStream => run_only(one_run::<PendingReadReq>(body, |r| r.run_id)),
        LogOp::CreateRunWithEventsFenced => RequestSubjects {
            dispatch: true,
            runs: one_run::<FencedCreateReq>(body, |r| r.stream.run_id),
            ..RequestSubjects::default()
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
        ClaimOp::LinkPort | ClaimOp::ReconcileLink => RequestSubjects {
            dispatch: true,
            runs: one_run::<LinkReq>(body, |r| r.run_id),
            ..RequestSubjects::default()
        },
        ClaimOp::SpawnPort => RequestSubjects {
            dispatch: true,
            ..RequestSubjects::default()
        },
        ClaimOp::DispatchHolder => RequestSubjects::default(),
    }
}

fn cooldown_subjects(op: CooldownOp, body: &[u8]) -> RequestSubjects {
    match op {
        CooldownOp::ApplyCooldowns | CooldownOp::ApplyCooldownsCounted => {
            cooldown_run(one_run::<EnvelopesReq>(body, |r| r.run_id))
        }
        CooldownOp::MarkPending | CooldownOp::ClearPending => {
            cooldown_run(one_run::<MarkReq>(body, |r| r.run_id))
        }
        CooldownOp::MarkPendingWriter => {
            cooldown_run(one_run::<WriterMarkReq>(body, |r| r.mark.run_id))
        }
        CooldownOp::ClearPendingWriter => cooldown_run(one_run::<WriterReq>(body, |r| r.run_id)),
        CooldownOp::AppendRound => cooldown_run(one_run::<RoundReq>(body, |r| r.site.run_id)),
        // `SyncPending` with an explicit run set scopes directly to those runs;
        // `SyncPendingScope::All` derives its exact runs from
        // `pending_cooldown_runs()` in the server's `resolve_subjects`.
        CooldownOp::SyncPending => match sync_pending_scope(body) {
            Some(SyncPendingScope::Runs(runs)) => sync_pending_runs(runs),
            _ => RequestSubjects::default(),
        },
        // `EndProbe` always passes a `None` hold over HTTP (touching no run or
        // cooldown).
        CooldownOp::EndProbe => RequestSubjects::default(),
        CooldownOp::CooldownRounds | CooldownOp::CooldownHeldRounds => {
            run_only(one_run::<SiteReq>(body, |r| r.run_id))
        }
        CooldownOp::SettleProbeHolds => run_only(one_run::<SettleReq>(body, |r| r.run_id)),
        CooldownOp::ActiveCooldowns | CooldownOp::PendingRuns => RequestSubjects::default(),
    }
}

fn lift_subjects(op: LiftOp, body: &[u8]) -> RequestSubjects {
    match op {
        LiftOp::EffectLifts => run_only(one_run::<EffectReq>(body, |r| r.run_id)),
        LiftOp::LiftHighWater => RequestSubjects::default(),
        LiftOp::MarkLiftHandled | LiftOp::IsLiftHandled => {
            run_only(one_run::<CommandReq>(body, |r| r.run_id))
        }
        LiftOp::GrantLifts => run_only(
            serde_json::from_slice::<GrantReq>(body)
                .map(|req| req.grants.into_iter().map(|g| g.run_id).collect())
                .unwrap_or_default(),
        ),
    }
}

fn lock_subjects(op: LockOp, body: &[u8]) -> RequestSubjects {
    match op {
        LockOp::Run => run_only(one_run::<RunReq>(body, |r| r.run_id)),
        LockOp::Dispatch => RequestSubjects {
            dispatch: true,
            ..RequestSubjects::default()
        },
        LockOp::CooldownAppend => RequestSubjects {
            cooldown: true,
            ..RequestSubjects::default()
        },
    }
}

/// Build the lock subjects for a `CooldownOp::SyncPending` run list.
pub(crate) fn sync_pending_runs(runs: Vec<String>) -> RequestSubjects {
    if runs.is_empty() {
        RequestSubjects::default()
    } else {
        cooldown_run(runs)
    }
}

fn sync_pending_scope(body: &[u8]) -> Option<SyncPendingScope> {
    serde_json::from_slice::<SyncPendingReq>(body)
        .ok()
        .map(|req| req.scope)
}

/// Decode the entry and optional caller pin targeted by `ClaimOp::SpawnPort`
/// so the server can scope its run subject to the entry's effective run.
pub(crate) fn spawn_entry(body: &[u8]) -> Option<(EntryId, Option<EntryPin>)> {
    serde_json::from_slice::<SpawnReq>(body)
        .ok()
        .map(|req| (req.step.lease.entry(), req.pin.map(EntryPin::from)))
}

/// Decode the entry and optional caller pin targeted by `ClaimOp::AdoptPort`
/// so the server can scope its run subject to the entry's effective run.
pub(crate) fn adopt_entry(body: &[u8]) -> Option<(EntryId, Option<EntryPin>)> {
    serde_json::from_slice::<AdoptReq>(body)
        .ok()
        .map(|req| (req.step.lease.entry(), req.pin.map(EntryPin::from)))
}

/// The lock subjects `op` with JSON payload `body` touches.
pub(crate) fn subjects_of(op: Op, body: &[u8]) -> RequestSubjects {
    match op {
        Op::Log(op) => log_subjects(op, body),
        Op::Projection(ProjectionOp::ApplyEnvelopes) => {
            run_only(one_run::<ApplyReq>(body, |r| r.run_id))
        }
        Op::Projection(ProjectionOp::RebuildFrom) => RequestSubjects {
            any_run: true,
            ..RequestSubjects::default()
        },
        Op::Projection(ProjectionOp::ListRuns) => RequestSubjects::default(),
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
        Op::Lock(op) => lock_subjects(op, body),
    }
}
