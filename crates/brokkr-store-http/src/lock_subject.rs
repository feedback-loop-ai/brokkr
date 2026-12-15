//! Subject scoping and single-pass edge decoding for HTTP lock proofs
//! (decision 0156 ruling 4, decision 0071 rulings 2, 3 and 5): one table
//! classifies every `/v1` operation by which lock subjects it touches, and
//! operations whose parsed payload drives both subject resolution and dispatch
//! (`SyncPending`, `AdoptPort`, `SpawnPort`) are decoded once into
//! [`DecodedOp`].

use serde::de::DeserializeOwned;

use brokkr_store::ports::EntryPin;

use crate::body::{
    AdoptReq, AppendReq, ApplyReq, CommandReq, EffectReq, EnvelopesReq, FencedCreateReq, GrantReq,
    LinkReq, ManifestReq, MarkReq, PendingReadReq, ReadReq, RoundReq, RunReq, SettleReq, SiteReq,
    SpawnReq, StepReq, StreamReq, SyncPendingReq, SyncPendingScope, WriterMarkReq, WriterReq,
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

/// Claim operations whose JSON body is decoded directly during dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawClaimOp {
    ClaimCandidates,
    ClaimNext,
    DispatchHold,
    DispatchHolder,
    ClaimLeaseStands,
    LinkPort,
    ReclaimPort,
    FailPort,
    ReconcileLink,
    ReconcileReclaim,
}

/// Cool-down operations whose JSON body is decoded directly during dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawCooldownOp {
    ActiveCooldowns,
    ApplyCooldowns,
    ApplyCooldownsCounted,
    CooldownRounds,
    CooldownHeldRounds,
    AppendRound,
    EndProbe,
    SettleProbeHolds,
    MarkPending,
    MarkPendingWriter,
    ClearPendingWriter,
    ClearPending,
    PendingRuns,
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
    Lock(LockOp),
    Log(LogOp),
    Projection(ProjectionOp),
    Claim(RawClaimOp),
    AdoptPort(DecodedAdopt),
    SpawnPort(DecodedSpawn),
    Entry(EntryOp),
    Cooldown(RawCooldownOp),
    SyncPending(SyncPendingScope),
    Lift(LiftOp),
}

impl DecodedOp {
    /// Decode `op`'s edge payload once when subject resolution and dispatch
    /// share it, or pass raw operations straight through.
    pub(crate) fn decode(op: Op, body: &[u8]) -> Result<Self, serde_json::Error> {
        match op {
            Op::Lock(op) => Ok(Self::Lock(op)),
            Op::Log(op) => Ok(Self::Log(op)),
            Op::Projection(op) => Ok(Self::Projection(op)),
            Op::Claim(op) => decode_claim(op, body),
            Op::Entry(op) => Ok(Self::Entry(op)),
            Op::Cooldown(op) => decode_cooldown(op, body),
            Op::Lift(op) => Ok(Self::Lift(op)),
        }
    }
}

fn decode_claim(op: ClaimOp, body: &[u8]) -> Result<DecodedOp, serde_json::Error> {
    let raw = match op {
        ClaimOp::ClaimCandidates => RawClaimOp::ClaimCandidates,
        ClaimOp::ClaimNext => RawClaimOp::ClaimNext,
        ClaimOp::DispatchHold => RawClaimOp::DispatchHold,
        ClaimOp::DispatchHolder => RawClaimOp::DispatchHolder,
        ClaimOp::ClaimLeaseStands => RawClaimOp::ClaimLeaseStands,
        ClaimOp::LinkPort => RawClaimOp::LinkPort,
        ClaimOp::ReclaimPort => RawClaimOp::ReclaimPort,
        ClaimOp::FailPort => RawClaimOp::FailPort,
        ClaimOp::ReconcileLink => RawClaimOp::ReconcileLink,
        ClaimOp::ReconcileReclaim => RawClaimOp::ReconcileReclaim,
        ClaimOp::AdoptPort => {
            let req: AdoptReq = serde_json::from_slice(body)?;
            return Ok(DecodedOp::AdoptPort(DecodedAdopt {
                step: req.step,
                expected_lease: req.expected_lease,
                pin: req.pin.map(EntryPin::from),
            }));
        }
        ClaimOp::SpawnPort => {
            let req: SpawnReq = serde_json::from_slice(body)?;
            return Ok(DecodedOp::SpawnPort(DecodedSpawn {
                step: req.step,
                pin: req.pin.map(EntryPin::from),
            }));
        }
    };
    Ok(DecodedOp::Claim(raw))
}

fn decode_cooldown(op: CooldownOp, body: &[u8]) -> Result<DecodedOp, serde_json::Error> {
    let raw = match op {
        CooldownOp::ActiveCooldowns => RawCooldownOp::ActiveCooldowns,
        CooldownOp::ApplyCooldowns => RawCooldownOp::ApplyCooldowns,
        CooldownOp::ApplyCooldownsCounted => RawCooldownOp::ApplyCooldownsCounted,
        CooldownOp::CooldownRounds => RawCooldownOp::CooldownRounds,
        CooldownOp::CooldownHeldRounds => RawCooldownOp::CooldownHeldRounds,
        CooldownOp::AppendRound => RawCooldownOp::AppendRound,
        CooldownOp::EndProbe => RawCooldownOp::EndProbe,
        CooldownOp::SettleProbeHolds => RawCooldownOp::SettleProbeHolds,
        CooldownOp::MarkPending => RawCooldownOp::MarkPending,
        CooldownOp::MarkPendingWriter => RawCooldownOp::MarkPendingWriter,
        CooldownOp::ClearPendingWriter => RawCooldownOp::ClearPendingWriter,
        CooldownOp::ClearPending => RawCooldownOp::ClearPending,
        CooldownOp::PendingRuns => RawCooldownOp::PendingRuns,
        CooldownOp::SyncPending => {
            let req: SyncPendingReq = serde_json::from_slice(body)?;
            return Ok(DecodedOp::SyncPending(req.scope));
        }
    };
    Ok(DecodedOp::Cooldown(raw))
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

fn claim_subjects(op: RawClaimOp, body: &[u8]) -> RequestSubjects {
    match op {
        RawClaimOp::ClaimCandidates
        | RawClaimOp::ClaimNext
        | RawClaimOp::DispatchHold
        | RawClaimOp::ClaimLeaseStands
        | RawClaimOp::ReclaimPort
        | RawClaimOp::FailPort
        | RawClaimOp::ReconcileReclaim => RequestSubjects {
            dispatch: true,
            ..RequestSubjects::default()
        },
        RawClaimOp::LinkPort | RawClaimOp::ReconcileLink => RequestSubjects {
            dispatch: true,
            runs: one_run::<LinkReq>(body, |r| r.run_id),
            ..RequestSubjects::default()
        },
        RawClaimOp::DispatchHolder => RequestSubjects::default(),
    }
}

fn cooldown_subjects(op: RawCooldownOp, body: &[u8]) -> RequestSubjects {
    match op {
        RawCooldownOp::ApplyCooldowns | RawCooldownOp::ApplyCooldownsCounted => {
            cooldown_run(one_run::<EnvelopesReq>(body, |r| r.run_id))
        }
        RawCooldownOp::MarkPending | RawCooldownOp::ClearPending => {
            cooldown_run(one_run::<MarkReq>(body, |r| r.run_id))
        }
        RawCooldownOp::MarkPendingWriter => {
            cooldown_run(one_run::<WriterMarkReq>(body, |r| r.mark.run_id))
        }
        RawCooldownOp::ClearPendingWriter => cooldown_run(one_run::<WriterReq>(body, |r| r.run_id)),
        RawCooldownOp::AppendRound => cooldown_run(one_run::<RoundReq>(body, |r| r.site.run_id)),
        // `EndProbe` always passes a `None` hold over HTTP (touching no run or
        // cooldown).
        RawCooldownOp::EndProbe => RequestSubjects::default(),
        RawCooldownOp::CooldownRounds | RawCooldownOp::CooldownHeldRounds => {
            run_only(one_run::<SiteReq>(body, |r| r.run_id))
        }
        RawCooldownOp::SettleProbeHolds => run_only(one_run::<SettleReq>(body, |r| r.run_id)),
        RawCooldownOp::ActiveCooldowns | RawCooldownOp::PendingRuns => RequestSubjects::default(),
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

/// The static lock subjects of an already-decoded request, shared directly by
/// server admission and classifier tests.
pub(crate) fn subjects_of_decoded(decoded: &DecodedOp, body: &[u8]) -> RequestSubjects {
    match decoded {
        DecodedOp::Log(op) => log_subjects(*op, body),
        DecodedOp::Projection(ProjectionOp::ApplyEnvelopes) => {
            run_only(one_run::<ApplyReq>(body, |r| r.run_id))
        }
        DecodedOp::Projection(ProjectionOp::RebuildFrom) => RequestSubjects {
            any_run: true,
            ..RequestSubjects::default()
        },
        DecodedOp::Projection(ProjectionOp::ListRuns) => RequestSubjects::default(),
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
            | EntryOp::QueueEntry
            | EntryOp::Repin
            | EntryOp::ClaimGeneration
            | EntryOp::ClaimLease
            | EntryOp::Spawned,
        ) => RequestSubjects::default(),
        DecodedOp::Cooldown(op) => cooldown_subjects(*op, body),
        DecodedOp::SyncPending(SyncPendingScope::Runs(runs)) => sync_pending_runs(runs.clone()),
        DecodedOp::SyncPending(SyncPendingScope::All) => RequestSubjects::default(),
        DecodedOp::Lift(op) => lift_subjects(*op, body),
        DecodedOp::Lock(op) => lock_subjects(*op, body),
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
