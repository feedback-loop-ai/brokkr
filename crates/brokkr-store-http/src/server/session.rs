//! Lock-session routing, subject resolution, and multi-lock co-guarding for
//! `/v1` requests (decision 0156 ruling 4, decision 0071 rulings 2, 3 and 8).

use brokkr_store::ports::{CoordinationStore, EntryPin, PortLock, SessionPorts};
use brokkr_store::{EntryId, EntryState, QueueRefusal, StoreError};

use super::dispatch::WorkOp;
use super::Ports;
use crate::body::SyncPendingScope;
use crate::lock_subject::{self, DecodedOp, RequestSubjects};
use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LogOp, OriginOp, ProjectionOp};

/// RAII guard that clears a temporary peer-lock check from a [`PortLock`]'s
/// session as soon as a multi-lock operation finishes (even on unwind).
pub(crate) struct PeerGuardReset<'a>(&'a PortLock);

impl Drop for PeerGuardReset<'_> {
    fn drop(&mut self) {
        let _ = self.0.set_peer_guard(None);
    }
}

/// Session-bearing locks relevant to a single request, borrowed from the
/// server's backend state.
pub(crate) struct ActiveLocks<'a> {
    pub(crate) dispatch_session: Option<&'a PortLock>,
    pub(crate) dispatch_lock: Option<&'a PortLock>,
    pub(crate) run_session: Option<&'a PortLock>,
    pub(crate) run_lock: Option<&'a PortLock>,
    pub(crate) cooldown_lock: Option<&'a PortLock>,
}

/// Whether `err` (or a wrapped `ProjectionLag` source) reports a lost or
/// indeterminate lock session so the server eagerly re-verifies affected proofs.
pub(crate) fn is_session_fault(err: &StoreError) -> bool {
    match err {
        StoreError::LockLost | StoreError::CommitIndeterminate(_) => true,
        StoreError::ProjectionLag { source, .. }
        | StoreError::FencedAppendLanded { source, .. }
        | StoreError::FencedAppendRolledBack { source, .. } => is_session_fault(source),
        _ => false,
    }
}

/// Whether `op` mutates backend state and therefore must never fall back to an
/// unguarded base port when a held lock carries `SessionPorts`.
pub(crate) fn is_write_op(op: &WorkOp) -> bool {
    match op {
        WorkOp::Log(
            LogOp::CreateRun
            | LogOp::CreateRunWithEvents
            | LogOp::CreateRunWithEventsFenced
            | LogOp::AppendEnvelopes
            | LogOp::ImportRunStream
            | LogOp::AdoptRunStream,
        )
        | WorkOp::Origin(OriginOp::CreateRunFrom | OriginOp::CreateRunFencedFrom)
        | WorkOp::Projection(ProjectionOp::ApplyEnvelopes | ProjectionOp::RebuildFrom)
        | WorkOp::Claim(
            ClaimOp::ClaimNext
            | ClaimOp::DispatchHold
            | ClaimOp::LinkPort
            | ClaimOp::ReclaimPort
            | ClaimOp::FailPort
            | ClaimOp::ReconcileLink
            | ClaimOp::ReconcileReclaim,
        )
        | WorkOp::AdoptPort(_)
        | WorkOp::SpawnPort(_)
        | WorkOp::Entry(EntryOp::Enqueue | EntryOp::Latch | EntryOp::Repin)
        | WorkOp::Cooldown(
            CooldownOp::ApplyCooldowns
            | CooldownOp::ApplyCooldownsCounted
            | CooldownOp::AppendRound
            | CooldownOp::EndProbe
            | CooldownOp::SettleProbeHolds
            | CooldownOp::MarkPending
            | CooldownOp::MarkPendingWriter
            | CooldownOp::ClearPendingWriter
            | CooldownOp::ClearPending,
        )
        | WorkOp::SyncPending
        | WorkOp::Lift(LiftOp::GrantLifts | LiftOp::MarkLiftHandled) => true,
        WorkOp::Log(
            LogOp::Head
            | LogOp::ReadStream
            | LogOp::ReadPendingCooldownStream
            | LogOp::Manifest
            | LogOp::Arrival
            | LogOp::RunMetadata
            | LogOp::RunClaimLease
            | LogOp::ListRunIds
            | LogOp::ListActiveRunIds
            | LogOp::FindRunByClaimLease
            | LogOp::Identity,
        )
        | WorkOp::Origin(OriginOp::RunOriginHost)
        | WorkOp::Projection(
            ProjectionOp::ListRuns | ProjectionOp::KeptRuns | ProjectionOp::CatchUpRun,
        )
        | WorkOp::Claim(
            ClaimOp::ClaimCandidates | ClaimOp::DispatchHolder | ClaimOp::ClaimLeaseStands,
        )
        | WorkOp::Entry(
            EntryOp::ListQueue
            | EntryOp::ListActiveQueue
            | EntryOp::QueueEntry
            | EntryOp::ClaimGeneration
            | EntryOp::ClaimLease
            | EntryOp::Spawned,
        )
        | WorkOp::Cooldown(
            CooldownOp::ActiveCooldowns
            | CooldownOp::CooldownRounds
            | CooldownOp::CooldownHeldRounds
            | CooldownOp::PendingRuns,
        )
        | WorkOp::Lift(LiftOp::EffectLifts | LiftOp::LiftHighWater | LiftOp::IsLiftHandled) => {
            false
        }
    }
}

fn resolve_entry_pin(
    entry: EntryId,
    request_pin: Option<&EntryPin>,
    coordination: &dyn CoordinationStore,
    subjects: &mut RequestSubjects,
) -> Result<(), StoreError> {
    let resolved_pin = match coordination.queue_entry(entry) {
        Ok(row) => match row.state {
            EntryState::Claimed { run, .. } => EntryPin::Claimed(run),
            _ => EntryPin::NotClaimed,
        },
        Err(StoreError::Queue(QueueRefusal::UnknownEntry(_))) => EntryPin::NotClaimed,
        Err(err) => return Err(err),
    };
    let subject_pin = request_pin.unwrap_or(&resolved_pin);
    if let EntryPin::Claimed(run) = subject_pin {
        subjects.runs.push(run.clone());
    }
    subjects.entry_pin = Some(resolved_pin);
    Ok(())
}

/// Resolve the exact lock subjects `decoded` touches, sharing
/// [`lock_subject::subjects_of_decoded`] directly with the classifier and
/// looking up the claimed entry's linked run for `SpawnPort`/`AdoptPort` and
/// pending cooldown markers for `SyncPendingScope::All`. Any backend read error
/// (other than `UnknownEntry`) fails closed instead of narrowing subjects.
pub(crate) fn resolve_subjects(
    decoded: &DecodedOp,
    body: &[u8],
    needs_subjects: bool,
    coordination: &dyn CoordinationStore,
) -> Result<Option<RequestSubjects>, StoreError> {
    match decoded {
        DecodedOp::SyncPending(SyncPendingScope::Runs(_) | SyncPendingScope::CheckLocks(_)) => {
            return Ok(Some(lock_subject::subjects_of_decoded(decoded, body)));
        }
        DecodedOp::SyncPending(SyncPendingScope::All) if !needs_subjects => return Ok(None),
        DecodedOp::SyncPending(SyncPendingScope::All) => {
            let pending = coordination.pending_cooldown_runs()?;
            let runs = pending.into_iter().map(|(run_id, _)| run_id).collect();
            return Ok(Some(lock_subject::sync_pending_runs(runs)));
        }
        _ => {}
    }
    if !needs_subjects {
        return Ok(None);
    }
    let mut subjects = lock_subject::subjects_of_decoded(decoded, body);
    let target = match decoded {
        DecodedOp::SpawnPort(req) => Some((req.step.lease.entry(), req.pin.as_ref())),
        DecodedOp::AdoptPort(req) => Some((req.step.lease.entry(), req.pin.as_ref())),
        _ => None,
    };
    if let Some((entry, request_pin)) = target {
        resolve_entry_pin(entry, request_pin, coordination, &mut subjects)?;
    }
    Ok(Some(subjects))
}

fn missing_session_port() -> StoreError {
    StoreError::SplitSessionUnsupported
}

fn route_fenced_create<'a>(locks: &ActiveLocks<'a>) -> Option<&'a PortLock> {
    locks.run_session.or(locks.dispatch_session)
}

/// The port used to choose and bind the request's primary session.
#[derive(Clone, Copy)]
enum Target {
    Log(LogOp),
    /// The event log again, for the operations that carry a run's origin.
    Origin(OriginOp),
    Projection,
    Coordination,
}

impl Target {
    fn of(op: &WorkOp) -> Self {
        match op {
            WorkOp::Log(log) => Self::Log(*log),
            WorkOp::Origin(origin) => Self::Origin(*origin),
            WorkOp::Projection(_) => Self::Projection,
            WorkOp::Claim(_)
            | WorkOp::AdoptPort(_)
            | WorkOp::SpawnPort(_)
            | WorkOp::Entry(_)
            | WorkOp::Cooldown(_)
            | WorkOp::SyncPending
            | WorkOp::Lift(_) => Self::Coordination,
        }
    }
}

/// Route writes through a session holding their subject. Attach the other
/// held lock to the committing session for every write that touches both.
pub(crate) fn route_ports<'a>(
    mut ports: Ports<'a>,
    op: &WorkOp,
    subjects: &RequestSubjects,
    locks: &ActiveLocks<'a>,
) -> Result<(Ports<'a>, Option<PeerGuardReset<'a>>), StoreError> {
    let writing = is_write_op(op);
    let target = Target::of(op);
    let primary = match target {
        Target::Log(LogOp::CreateRunWithEventsFenced)
        | Target::Origin(OriginOp::CreateRunFencedFrom) => route_fenced_create(locks),
        Target::Log(_)
        | Target::Origin(OriginOp::CreateRunFrom | OriginOp::RunOriginHost)
        | Target::Projection => locks.run_session,
        Target::Coordination => {
            if subjects.dispatch {
                if writing && locks.run_session.is_some() && locks.dispatch_session.is_none() {
                    return Err(missing_session_port());
                }
                locks.dispatch_session
            } else {
                locks
                    .cooldown_lock
                    .filter(|lock| lock.session_ports().is_some())
                    .or(locks.run_session)
            }
        }
    };
    let Some(primary) = primary else {
        return Ok((ports, None));
    };
    if let Some(session) = primary.session_ports() {
        bind_port(&mut ports, target, session, writing)?;
    }
    let peer = if subjects.dispatch {
        [locks.dispatch_lock, locks.run_lock]
    } else {
        [locks.cooldown_lock, locks.run_lock]
    };
    let guard = if writing {
        attach_peer(primary, peer)?
    } else {
        None
    };
    Ok((ports, guard))
}

fn bind_port<'a>(
    ports: &mut Ports<'a>,
    target: Target,
    session: &'a SessionPorts,
    writing: bool,
) -> Result<(), StoreError> {
    match target {
        Target::Log(_) | Target::Origin(_) => {
            if let Some(log) = session.event_log.as_deref() {
                ports.event_log = log;
                // A fenced append commits on the coordination transaction.
                // Keep both sides of that transaction on the lock session.
                if matches!(target, Target::Log(LogOp::AppendEnvelopes)) {
                    ports.coordination = session
                        .coordination
                        .as_deref()
                        .ok_or_else(missing_session_port)?;
                }
            } else if writing {
                return Err(missing_session_port());
            }
        }
        Target::Projection => {
            ports.projections = session
                .projections
                .as_deref()
                .ok_or_else(missing_session_port)?;
        }
        Target::Coordination => {
            if let Some(coord) = session.coordination.as_deref() {
                ports.coordination = coord;
            } else if writing {
                return Err(missing_session_port());
            }
        }
    }
    Ok(())
}

fn attach_peer<'a>(
    primary: &'a PortLock,
    locks: [Option<&PortLock>; 2],
) -> Result<Option<PeerGuardReset<'a>>, StoreError> {
    let peer = locks
        .into_iter()
        .flatten()
        .find(|peer| !std::ptr::eq(primary, *peer));
    if let Some(probe) = peer.and_then(PortLock::liveness_probe) {
        if !primary.set_peer_guard(Some(probe)) {
            return Err(missing_session_port());
        }
        return Ok(Some(PeerGuardReset(primary)));
    }
    Ok(None)
}
