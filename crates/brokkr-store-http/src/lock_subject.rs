//! Subject scoping and single-pass edge decoding for HTTP lock proofs
//! (decision 0156 ruling 4, decision 0071 rulings 2, 3 and 5): one table
//! classifies every `/v1` operation by which lock subjects it touches, and
//! operations whose parsed payload drives both subject resolution and dispatch
//! (`Lock`, `SyncPending`, `AdoptPort`, `SpawnPort`) are decoded once into
//! [`DecodedOp`].

use serde::de::DeserializeOwned;

use brokkr_store::ports::EntryPin;

use crate::body::{
    AdoptReq, AppendReq, ApplyReq, CommandReq, EffectReq, Empty, EnvelopesReq, FencedCreateReq,
    FromReq, GrantReq, LinkReq, ManifestReq, MarkReq, PendingReadReq, ReadReq, RoundReq, RunReq,
    SettleReq, SiteReq, SpawnReq, StepReq, StreamReq, SyncPendingReq, SyncPendingScope,
    WriterMarkReq, WriterReq,
};
use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LockOp, LogOp, Op, OriginOp, ProjectionOp};

pub(crate) use crate::body::LockSubject;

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
    /// Whether this request touches `subject`.
    pub(crate) fn covers(&self, subject: &LockSubject) -> bool {
        match subject {
            LockSubject::Dispatch => self.dispatch,
            LockSubject::CooldownAppend => self.cooldown,
            LockSubject::Run(run_id) => self.any_run || self.runs.iter().any(|run| run == run_id),
        }
    }
}

/// `AdoptPort` payload decoded once at the edge with its optional caller pin
/// already converted to [`EntryPin`].
#[derive(Debug)]
pub(crate) struct DecodedAdopt {
    pub(crate) step: StepReq,
    pub(crate) expected_lease: String,
    pub(crate) pin: Option<EntryPin>,
}

/// `SpawnPort` payload decoded once at the edge with its optional caller pin
/// already converted to [`EntryPin`].
#[derive(Debug)]
pub(crate) struct DecodedSpawn {
    pub(crate) step: StepReq,
    pub(crate) pin: Option<EntryPin>,
}

/// One `/v1` operation decoded once at the edge. Operations whose parsed body
/// drives both lock-subject resolution and backend dispatch carry their decoded
/// payload here so neither resolution nor dispatch parses them twice.
#[derive(Debug)]
pub(crate) enum DecodedOp {
    Lock(LockSubject),
    Log(LogOp),
    Origin(OriginOp),
    Projection(ProjectionOp),
    Claim(ClaimOp),
    AdoptPort(DecodedAdopt),
    SpawnPort(DecodedSpawn),
    Entry(EntryOp),
    Cooldown(CooldownOp),
    SyncPending(SyncPendingScope),
    Lift(LiftOp),
}

impl DecodedOp {
    /// Decode `op`'s edge payload once when subject resolution and dispatch
    /// share it, or pass raw operations straight through.
    pub(crate) fn decode(op: Op, body: &[u8]) -> Result<Self, serde_json::Error> {
        match op {
            Op::Lock(op) => decode_lock(op, body).map(Self::Lock),
            Op::Log(op) => Ok(Self::Log(op)),
            Op::Origin(op) => Ok(Self::Origin(op)),
            Op::Projection(op) => Ok(Self::Projection(op)),
            Op::Claim(op) => Ok(Self::Claim(op)),
            Op::AdoptPort => {
                let req: AdoptReq = serde_json::from_slice(body)?;
                Ok(Self::AdoptPort(DecodedAdopt {
                    step: req.step,
                    expected_lease: req.expected_lease,
                    pin: req.pin.map(EntryPin::from),
                }))
            }
            Op::SpawnPort => {
                let req: SpawnReq = serde_json::from_slice(body)?;
                Ok(Self::SpawnPort(DecodedSpawn {
                    step: req.step,
                    pin: req.pin.map(EntryPin::from),
                }))
            }
            Op::Entry(op) => Ok(Self::Entry(op)),
            Op::Cooldown(op) => Ok(Self::Cooldown(op)),
            Op::SyncPending => {
                let req: SyncPendingReq = serde_json::from_slice(body)?;
                Ok(Self::SyncPending(req.scope))
            }
            Op::Lift(op) => Ok(Self::Lift(op)),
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
        LogOp::AdoptRunStream => run_only(one_run::<crate::body::AdoptionReq>(body, |r| {
            r.stream.run_id
        })),
        LogOp::AppendEnvelopes => run_only(one_run::<AppendReq>(body, |r| r.run_id)),
        LogOp::Head
        | LogOp::Manifest
        | LogOp::Arrival
        | LogOp::RunMetadata
        | LogOp::RunClaimLease => run_only(one_run::<RunReq>(body, |r| r.run_id)),
        LogOp::ReadStream => run_only(one_run::<ReadReq>(body, |r| r.run_id)),
        LogOp::ReadPendingCooldownStream => run_only(one_run::<PendingReadReq>(body, |r| r.run_id)),
        LogOp::CreateRunWithEventsFenced => RequestSubjects {
            dispatch: true,
            runs: one_run::<FencedCreateReq>(body, |r| r.stream.run_id),
            ..RequestSubjects::default()
        },
        LogOp::ListRunIds
        | LogOp::ListActiveRunIds
        | LogOp::FindRunByClaimLease
        | LogOp::Identity => RequestSubjects::default(),
    }
}

/// Each origin operation touches what its event-log sibling without an
/// origin touches: the run, and the dispatch lock under a claim lease.
fn origin_subjects(op: OriginOp, body: &[u8]) -> RequestSubjects {
    match op {
        OriginOp::CreateRunFrom => {
            run_only(one_run::<FromReq<StreamReq>>(body, |r| r.create.run_id))
        }
        OriginOp::CreateRunFencedFrom => RequestSubjects {
            dispatch: true,
            runs: one_run::<FromReq<FencedCreateReq>>(body, |r| r.create.stream.run_id),
            ..RequestSubjects::default()
        },
        OriginOp::RunOriginHost => run_only(one_run::<RunReq>(body, |r| r.run_id)),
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
        | ClaimOp::ReconcileReclaim => RequestSubjects {
            dispatch: true,
            ..RequestSubjects::default()
        },
        ClaimOp::LinkPort | ClaimOp::ReconcileLink => RequestSubjects {
            dispatch: true,
            runs: one_run::<LinkReq>(body, |r| r.run_id),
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

fn decode_lock(op: LockOp, body: &[u8]) -> Result<LockSubject, serde_json::Error> {
    match op {
        LockOp::Run => serde_json::from_slice(body).map(|req: RunReq| LockSubject::Run(req.run_id)),
        LockOp::Dispatch => serde_json::from_slice(body).map(|_: Empty| LockSubject::Dispatch),
        LockOp::CooldownAppend => {
            serde_json::from_slice(body).map(|_: Empty| LockSubject::CooldownAppend)
        }
    }
}

fn lock_subjects(subject: &LockSubject) -> RequestSubjects {
    match subject {
        LockSubject::Run(run) => run_only(vec![run.clone()]),
        LockSubject::Dispatch => RequestSubjects {
            dispatch: true,
            ..RequestSubjects::default()
        },
        LockSubject::CooldownAppend => RequestSubjects {
            cooldown: true,
            ..RequestSubjects::default()
        },
    }
}

/// Build the lock subjects for an `Op::SyncPending` run list.
pub(crate) fn sync_pending_runs(runs: Vec<String>) -> RequestSubjects {
    if runs.is_empty() {
        RequestSubjects::default()
    } else {
        cooldown_run(runs)
    }
}

/// The static lock subjects of an already-decoded request, shared directly by
/// server admission and classifier tests.
pub(crate) fn subjects_of_decoded(decoded: &DecodedOp, body: &[u8]) -> RequestSubjects {
    match decoded {
        DecodedOp::Log(op) => log_subjects(*op, body),
        DecodedOp::Origin(op) => origin_subjects(*op, body),
        DecodedOp::Projection(ProjectionOp::ApplyEnvelopes) => {
            run_only(one_run::<ApplyReq>(body, |r| r.run_id))
        }
        DecodedOp::Projection(ProjectionOp::RebuildFrom) => RequestSubjects {
            any_run: true,
            ..RequestSubjects::default()
        },
        DecodedOp::Projection(
            ProjectionOp::ListRuns | ProjectionOp::KeptRuns | ProjectionOp::CatchUpRun,
        ) => RequestSubjects::default(),
        DecodedOp::Claim(op) => claim_subjects(*op, body),
        DecodedOp::AdoptPort(_) | DecodedOp::SpawnPort(_) => RequestSubjects {
            dispatch: true,
            ..RequestSubjects::default()
        },
        DecodedOp::Entry(EntryOp::Latch) => RequestSubjects {
            dispatch: true,
            ..RequestSubjects::default()
        },
        DecodedOp::Entry(
            EntryOp::Enqueue
            | EntryOp::ListQueue
            | EntryOp::ListActiveQueue
            | EntryOp::QueueEntry
            | EntryOp::Repin
            | EntryOp::ClaimGeneration
            | EntryOp::ClaimLease
            | EntryOp::Spawned,
        ) => RequestSubjects::default(),
        DecodedOp::Cooldown(op) => cooldown_subjects(*op, body),
        DecodedOp::SyncPending(
            SyncPendingScope::Runs(runs) | SyncPendingScope::CheckLocks(runs),
        ) => sync_pending_runs(runs.clone()),
        DecodedOp::SyncPending(SyncPendingScope::All) => RequestSubjects::default(),
        DecodedOp::Lift(op) => lift_subjects(*op, body),
        DecodedOp::Lock(subject) => lock_subjects(subject),
    }
}

/// The lock subjects `op` with JSON payload `body` touches.
#[cfg(test)]
pub(crate) fn subjects_of(op: Op, body: &[u8]) -> RequestSubjects {
    match DecodedOp::decode(op, body) {
        Ok(decoded) => subjects_of_decoded(&decoded, body),
        Err(_) => RequestSubjects::default(),
    }
}
