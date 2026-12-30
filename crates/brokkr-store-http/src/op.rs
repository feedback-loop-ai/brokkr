//! The `/v1` contract's operations: one per storage-port method, each at
//! `/v1/<port>/<name>` and each needing one [`Scope`] (decision 0156
//! rulings 1 and 5). Client and server both read this table, so a path
//! or a scope is written once (decision 0071 ruling 5).

use crate::Scope;

/// One operation of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Log(LogOp),
    Origin(OriginOp),
    Projection(ProjectionOp),
    Claim(ClaimOp),
    AdoptPort,
    SpawnPort,
    Entry(EntryOp),
    Cooldown(CooldownOp),
    SyncPending,
    Lift(LiftOp),
    Lock(LockOp),
}

/// [`brokkr_store::ports::EventLog`]'s methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogOp {
    CreateRun,
    CreateRunWithEvents,
    CreateRunWithEventsFenced,
    AppendEnvelopes,
    ImportRunStream,
    AdoptRunStream,
    Arrival,
    Head,
    ReadStream,
    ReadPendingCooldownStream,
    Manifest,
    RunMetadata,
    RunClaimLease,
    ListRunIds,
    ListActiveRunIds,
    FindRunByClaimLease,
    Identity,
}

/// Where a run is driven from (decision 0183 ruling 4): the two forms of
/// [`brokkr_store::ports::EventLog::create_run_from`] and
/// [`brokkr_store::ports::EventLog::run_origin_host`], on the event log's
/// own path segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OriginOp {
    /// A run created with its origin, under no lease.
    CreateRunFrom,
    /// A run created with its origin, under a standing claim lease.
    CreateRunFencedFrom,
    /// The origin a run's creation recorded.
    RunOriginHost,
}

/// [`brokkr_store::ports::ProjectionStore`]'s methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectionOp {
    ApplyEnvelopes,
    ListRuns,
    KeptRuns,
    CatchUpRun,
    RebuildFrom,
}

/// The dispatcher's queue methods of
/// [`brokkr_store::ports::CoordinationStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClaimOp {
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

/// The queue entry methods of [`brokkr_store::ports::CoordinationStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryOp {
    Enqueue,
    ListQueue,
    ListActiveQueue,
    QueueEntry,
    Latch,
    Repin,
    ClaimGeneration,
    ClaimLease,
    Spawned,
}

/// The cool-down methods of [`brokkr_store::ports::CoordinationStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CooldownOp {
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

/// The cool-down lift methods of
/// [`brokkr_store::ports::CoordinationStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiftOp {
    EffectLifts,
    LiftHighWater,
    GrantLifts,
    MarkLiftHandled,
    IsLiftHandled,
}

/// The lock methods of [`brokkr_store::ports::CoordinationStore`], each
/// held for as long as its connection stands (decision 0156 ruling 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockOp {
    Run,
    Dispatch,
    CooldownAppend,
}

impl Op {
    /// Every operation, in the table's order.
    pub(crate) fn all() -> impl Iterator<Item = Op> {
        let log = LogOp::ALL.into_iter().map(Op::Log);
        let log = log.chain(OriginOp::ALL.into_iter().map(Op::Origin));
        let projection = ProjectionOp::ALL.into_iter().map(Op::Projection);
        let claim = ClaimOp::ALL.into_iter().map(Op::Claim);
        let entry = EntryOp::ALL.into_iter().map(Op::Entry);
        let cooldown = CooldownOp::ALL.into_iter().map(Op::Cooldown);
        let lift = LiftOp::ALL.into_iter().map(Op::Lift);
        let lock = LockOp::ALL.into_iter().map(Op::Lock);
        log.chain(projection)
            .chain(claim)
            .chain([Op::AdoptPort, Op::SpawnPort])
            .chain(entry)
            .chain(cooldown)
            .chain([Op::SyncPending])
            .chain(lift)
            .chain(lock)
    }

    /// The operation at contract path `path`, if any.
    pub(crate) fn parse(path: &str) -> Option<Op> {
        Op::all().find(|op| op.path() == path)
    }

    /// The port segment of the operation's path.
    fn port(self) -> &'static str {
        match self {
            Op::Log(_) | Op::Origin(_) => "event-log",
            Op::Projection(_) => "projection",
            Op::Claim(_) | Op::AdoptPort | Op::SpawnPort | Op::Entry(_) => "queue",
            Op::Cooldown(_) | Op::SyncPending => "cooldown",
            Op::Lift(_) => "lift",
            Op::Lock(_) => "lock",
        }
    }

    fn spec(self) -> (&'static str, Scope) {
        match self {
            Op::Log(op) => op.spec(),
            Op::Origin(op) => op.spec(),
            Op::Projection(op) => op.spec(),
            Op::Claim(op) => op.spec(),
            Op::AdoptPort => ("adopt-port", Scope::Worker),
            Op::SpawnPort => ("spawn-port", Scope::Worker),
            Op::Entry(op) => op.spec(),
            Op::Cooldown(op) => op.spec(),
            Op::SyncPending => ("sync-pending", Scope::Worker),
            Op::Lift(op) => op.spec(),
            Op::Lock(op) => op.spec(),
        }
    }

    /// The operation's name, as its path ends and its refusals name it.
    pub(crate) fn name(self) -> &'static str {
        self.spec().0
    }

    /// The scope a token needs to call it.
    pub(crate) fn scope(self) -> Scope {
        self.spec().1
    }

    /// Its contract path, `/v1/<port>/<name>`.
    pub(crate) fn path(self) -> String {
        format!("/v1/{}/{}", self.port(), self.name())
    }
}

impl LogOp {
    const ALL: [LogOp; 17] = [
        LogOp::CreateRun,
        LogOp::CreateRunWithEvents,
        LogOp::CreateRunWithEventsFenced,
        LogOp::AppendEnvelopes,
        LogOp::ImportRunStream,
        LogOp::AdoptRunStream,
        LogOp::Arrival,
        LogOp::Head,
        LogOp::ReadStream,
        LogOp::ReadPendingCooldownStream,
        LogOp::Manifest,
        LogOp::RunMetadata,
        LogOp::RunClaimLease,
        LogOp::ListRunIds,
        LogOp::ListActiveRunIds,
        LogOp::FindRunByClaimLease,
        LogOp::Identity,
    ];

    pub(crate) const SPECS: [(LogOp, &'static str, Scope); 17] = [
        (LogOp::CreateRun, "create-run", Scope::Worker),
        (
            LogOp::CreateRunWithEvents,
            "create-run-with-events",
            Scope::Worker,
        ),
        (
            LogOp::CreateRunWithEventsFenced,
            "create-run-with-events-fenced",
            Scope::Worker,
        ),
        (LogOp::AppendEnvelopes, "append-envelopes", Scope::Worker),
        (LogOp::ImportRunStream, "import-run-stream", Scope::Admin),
        (LogOp::AdoptRunStream, "adopt-run-stream", Scope::Admin),
        (LogOp::Arrival, "arrival", Scope::Read),
        (LogOp::Head, "head", Scope::Read),
        (LogOp::ReadStream, "read-stream", Scope::Read),
        (
            LogOp::ReadPendingCooldownStream,
            "read-pending-cooldown-stream",
            Scope::Read,
        ),
        (LogOp::Manifest, "manifest", Scope::Read),
        (LogOp::RunMetadata, "run-metadata", Scope::Read),
        (LogOp::RunClaimLease, "run-claim-lease", Scope::Read),
        (LogOp::ListRunIds, "list-run-ids", Scope::Read),
        (LogOp::ListActiveRunIds, "list-active-run-ids", Scope::Read),
        (
            LogOp::FindRunByClaimLease,
            "find-run-by-claim-lease",
            Scope::Read,
        ),
        (LogOp::Identity, "identity", Scope::Read),
    ];

    fn spec(self) -> (&'static str, Scope) {
        let (_, name, scope) = Self::SPECS[self as usize];
        (name, scope)
    }
}

impl OriginOp {
    const ALL: [OriginOp; 3] = [
        OriginOp::CreateRunFrom,
        OriginOp::CreateRunFencedFrom,
        OriginOp::RunOriginHost,
    ];

    fn spec(self) -> (&'static str, Scope) {
        match self {
            OriginOp::CreateRunFrom => ("create-run-from", Scope::Worker),
            OriginOp::CreateRunFencedFrom => ("create-run-fenced-from", Scope::Worker),
            OriginOp::RunOriginHost => ("run-origin-host", Scope::Read),
        }
    }
}

impl ProjectionOp {
    const ALL: [ProjectionOp; 5] = [
        ProjectionOp::ApplyEnvelopes,
        ProjectionOp::ListRuns,
        ProjectionOp::KeptRuns,
        ProjectionOp::CatchUpRun,
        ProjectionOp::RebuildFrom,
    ];

    fn spec(self) -> (&'static str, Scope) {
        match self {
            ProjectionOp::ApplyEnvelopes => ("apply-envelopes", Scope::Worker),
            ProjectionOp::ListRuns => ("list-runs", Scope::Read),
            ProjectionOp::KeptRuns => ("kept-runs", Scope::Read),
            ProjectionOp::CatchUpRun => ("catch-up-run", Scope::Read),
            ProjectionOp::RebuildFrom => ("rebuild-from", Scope::Admin),
        }
    }
}

impl ClaimOp {
    const ALL: [ClaimOp; 10] = [
        ClaimOp::ClaimCandidates,
        ClaimOp::ClaimNext,
        ClaimOp::DispatchHold,
        ClaimOp::DispatchHolder,
        ClaimOp::ClaimLeaseStands,
        ClaimOp::LinkPort,
        ClaimOp::ReclaimPort,
        ClaimOp::FailPort,
        ClaimOp::ReconcileLink,
        ClaimOp::ReconcileReclaim,
    ];

    fn spec(self) -> (&'static str, Scope) {
        match self {
            ClaimOp::ClaimCandidates => ("claim-candidates", Scope::Worker),
            ClaimOp::ClaimNext => ("claim-next", Scope::Worker),
            ClaimOp::DispatchHold => ("dispatch-hold", Scope::Worker),
            ClaimOp::DispatchHolder => ("dispatch-holder", Scope::Read),
            ClaimOp::ClaimLeaseStands => ("claim-lease-stands", Scope::Read),
            ClaimOp::LinkPort => ("link-port", Scope::Worker),
            ClaimOp::ReclaimPort => ("reclaim-port", Scope::Worker),
            ClaimOp::FailPort => ("fail-port", Scope::Worker),
            ClaimOp::ReconcileLink => ("reconcile-link", Scope::Worker),
            ClaimOp::ReconcileReclaim => ("reconcile-reclaim", Scope::Worker),
        }
    }
}

impl EntryOp {
    const ALL: [EntryOp; 9] = [
        EntryOp::Enqueue,
        EntryOp::ListQueue,
        EntryOp::ListActiveQueue,
        EntryOp::QueueEntry,
        EntryOp::Latch,
        EntryOp::Repin,
        EntryOp::ClaimGeneration,
        EntryOp::ClaimLease,
        EntryOp::Spawned,
    ];

    fn spec(self) -> (&'static str, Scope) {
        match self {
            EntryOp::Enqueue => ("enqueue", Scope::Admin),
            EntryOp::ListQueue => ("list-queue", Scope::Read),
            EntryOp::ListActiveQueue => ("list-active-queue", Scope::Read),
            EntryOp::QueueEntry => ("entry", Scope::Read),
            EntryOp::Latch => ("latch", Scope::Worker),
            EntryOp::Repin => ("repin", Scope::Admin),
            EntryOp::ClaimGeneration => ("claim-generation", Scope::Read),
            EntryOp::ClaimLease => ("claim-lease", Scope::Read),
            EntryOp::Spawned => ("spawned", Scope::Read),
        }
    }
}

impl CooldownOp {
    const ALL: [CooldownOp; 13] = [
        CooldownOp::ActiveCooldowns,
        CooldownOp::ApplyCooldowns,
        CooldownOp::ApplyCooldownsCounted,
        CooldownOp::CooldownRounds,
        CooldownOp::CooldownHeldRounds,
        CooldownOp::AppendRound,
        CooldownOp::EndProbe,
        CooldownOp::SettleProbeHolds,
        CooldownOp::MarkPending,
        CooldownOp::MarkPendingWriter,
        CooldownOp::ClearPendingWriter,
        CooldownOp::ClearPending,
        CooldownOp::PendingRuns,
    ];

    fn spec(self) -> (&'static str, Scope) {
        match self {
            CooldownOp::ActiveCooldowns => ("active", Scope::Read),
            CooldownOp::ApplyCooldowns => ("apply", Scope::Worker),
            CooldownOp::ApplyCooldownsCounted => ("apply-counted", Scope::Worker),
            CooldownOp::CooldownRounds => ("rounds", Scope::Read),
            CooldownOp::CooldownHeldRounds => ("held-rounds", Scope::Read),
            CooldownOp::AppendRound => ("append-round", Scope::Worker),
            CooldownOp::EndProbe => ("end-probe", Scope::Worker),
            CooldownOp::SettleProbeHolds => ("settle-probe-holds", Scope::Worker),
            CooldownOp::MarkPending => ("mark-pending", Scope::Worker),
            CooldownOp::MarkPendingWriter => ("mark-pending-writer", Scope::Worker),
            CooldownOp::ClearPendingWriter => ("clear-pending-writer", Scope::Worker),
            CooldownOp::ClearPending => ("clear-pending", Scope::Worker),
            CooldownOp::PendingRuns => ("pending-runs", Scope::Read),
        }
    }
}

impl LiftOp {
    const ALL: [LiftOp; 5] = [
        LiftOp::EffectLifts,
        LiftOp::LiftHighWater,
        LiftOp::GrantLifts,
        LiftOp::MarkLiftHandled,
        LiftOp::IsLiftHandled,
    ];

    fn spec(self) -> (&'static str, Scope) {
        match self {
            LiftOp::EffectLifts => ("effect-lifts", Scope::Read),
            LiftOp::LiftHighWater => ("high-water", Scope::Read),
            LiftOp::GrantLifts => ("grant", Scope::Worker),
            LiftOp::MarkLiftHandled => ("mark-handled", Scope::Worker),
            LiftOp::IsLiftHandled => ("is-handled", Scope::Read),
        }
    }
}

impl LockOp {
    const ALL: [LockOp; 3] = [LockOp::Run, LockOp::Dispatch, LockOp::CooldownAppend];

    fn spec(self) -> (&'static str, Scope) {
        match self {
            LockOp::Run => ("run", Scope::Worker),
            LockOp::Dispatch => ("dispatch", Scope::Worker),
            LockOp::CooldownAppend => ("cooldown-append", Scope::Worker),
        }
    }
}
