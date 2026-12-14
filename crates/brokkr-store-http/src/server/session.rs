//! Lock-session routing, subject resolution, and multi-lock co-guarding for
//! `/v1` requests (decision 0156 ruling 4, decision 0071 rulings 2, 3 and 8).

use std::io;

use brokkr_store::ports::{CoordinationStore, PortLock, SessionPorts};
use brokkr_store::{EntryState, QueueRefusal, StoreError};

use super::dispatch::WorkOp;
use super::Ports;
use crate::lock_subject::{self, RequestSubjects};
use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LogOp, Op, ProjectionOp};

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
    pub(crate) cooldown_session: Option<&'a SessionPorts>,
}

/// Whether `err` (or a wrapped `ProjectionLag` source) reports a lost or
/// indeterminate lock session so the server eagerly re-verifies affected proofs.
pub(crate) fn is_session_fault(err: &StoreError) -> bool {
    match err {
        StoreError::LockLost | StoreError::CommitIndeterminate(_) => true,
        StoreError::ProjectionLag { source, .. } => is_session_fault(source),
        _ => false,
    }
}

/// Whether `op` mutates backend state and therefore must never fall back to an
/// unguarded base port when a held lock carries `SessionPorts`.
pub(crate) fn is_write_op(op: WorkOp) -> bool {
    match op {
        WorkOp::Log(
            LogOp::CreateRun
            | LogOp::CreateRunWithEvents
            | LogOp::CreateRunWithEventsFenced
            | LogOp::AppendEnvelopes
            | LogOp::ImportRunStream,
        )
        | WorkOp::Projection(ProjectionOp::ApplyEnvelopes | ProjectionOp::RebuildFrom)
        | WorkOp::Claim(
            ClaimOp::ClaimNext
            | ClaimOp::DispatchHold
            | ClaimOp::LinkPort
            | ClaimOp::ReclaimPort
            | ClaimOp::FailPort
            | ClaimOp::ReconcileLink
            | ClaimOp::ReconcileReclaim
            | ClaimOp::AdoptPort
            | ClaimOp::SpawnPort,
        )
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
            | CooldownOp::SyncPending
            | CooldownOp::ClearPending,
        )
        | WorkOp::Lift(LiftOp::GrantLifts | LiftOp::MarkLiftHandled) => true,
        WorkOp::Log(
            LogOp::Head
            | LogOp::ReadStream
            | LogOp::ReadPendingCooldownStream
            | LogOp::Manifest
            | LogOp::RunMetadata
            | LogOp::RunClaimLease
            | LogOp::ListRunIds
            | LogOp::Identity,
        )
        | WorkOp::Projection(ProjectionOp::ListRuns)
        | WorkOp::Claim(
            ClaimOp::ClaimCandidates | ClaimOp::DispatchHolder | ClaimOp::ClaimLeaseStands,
        )
        | WorkOp::Entry(
            EntryOp::ListQueue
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

/// Resolve the exact lock subjects `op` touches, looking up the claimed entry's
/// linked run for `SpawnPort`/`AdoptPort` and pending cooldown markers for
/// `SyncPending`. Any backend read error (other than `UnknownEntry`) fails
/// closed instead of narrowing subjects.
pub(crate) fn resolve_subjects(
    op: Op,
    body: &[u8],
    coordination: &dyn CoordinationStore,
) -> Result<RequestSubjects, StoreError> {
    let mut subjects = lock_subject::subjects_of(op, body);
    let entry = match op {
        Op::Claim(ClaimOp::SpawnPort) => lock_subject::spawn_entry(body),
        Op::Claim(ClaimOp::AdoptPort) => lock_subject::adopt_entry(body),
        _ => None,
    };
    if let Some(entry) = entry {
        match coordination.queue_entry(entry) {
            Ok(row) => {
                if let EntryState::Claimed { run, .. } = row.state {
                    subjects.runs.push(run);
                }
            }
            Err(StoreError::Queue(QueueRefusal::UnknownEntry(_))) => {}
            Err(err) => return Err(err),
        }
    }
    if op == Op::Cooldown(CooldownOp::SyncPending) {
        let pending = coordination.pending_cooldown_runs()?;
        if !pending.is_empty() {
            subjects.cooldown = true;
            subjects.runs = pending.into_iter().map(|(run_id, _)| run_id).collect();
        }
    }
    Ok(subjects)
}

fn missing_session_port(port: &str) -> StoreError {
    StoreError::Io(io::Error::other(format!(
        "split session configuration cannot route writes without a session-bound {port} port"
    )))
}

fn route_fenced_create<'a>(
    mut ports: Ports<'a>,
    locks: &ActiveLocks<'a>,
) -> Result<(Ports<'a>, Option<PeerGuardReset<'a>>), StoreError> {
    let (primary, peer_probe) = match (locks.run_session, locks.dispatch_session) {
        (Some(run), _) => (
            Some(run),
            locks.dispatch_lock.and_then(PortLock::liveness_probe),
        ),
        (None, Some(disp)) => (
            Some(disp),
            locks.run_lock.and_then(PortLock::liveness_probe),
        ),
        (None, None) => (None, None),
    };
    if let Some(primary) = primary {
        let log = primary
            .session_ports()
            .and_then(|s| s.event_log.as_deref())
            .ok_or_else(|| missing_session_port("event_log"))?;
        ports.event_log = log;
        if let Some(probe) = peer_probe {
            if !primary.set_peer_guard(Some(probe)) {
                return Err(missing_session_port("co-guard"));
            }
            return Ok((ports, Some(PeerGuardReset(primary))));
        }
    }
    Ok((ports, None))
}

/// Substitute session-bound ports for `op`, refusing writes when a session-backed
/// lock lacks the required port (preventing split-PG fallback to unguarded base
/// connections) and co-guarding `CreateRunWithEventsFenced` when both run and
/// dispatch locks are held.
pub(crate) fn route_ports<'a>(
    mut ports: Ports<'a>,
    op: WorkOp,
    subjects: &RequestSubjects,
    locks: &ActiveLocks<'a>,
) -> Result<(Ports<'a>, Option<PeerGuardReset<'a>>), StoreError> {
    let writing = is_write_op(op);
    let run_session = locks.run_session.and_then(PortLock::session_ports);
    let dispatch_session = locks.dispatch_session.and_then(PortLock::session_ports);
    match op {
        WorkOp::Log(LogOp::CreateRunWithEventsFenced) => return route_fenced_create(ports, locks),
        WorkOp::Log(_) => {
            if let Some(session) = run_session {
                if let Some(log) = session.event_log.as_deref() {
                    ports.event_log = log;
                } else if writing {
                    return Err(missing_session_port("event_log"));
                }
            }
        }
        WorkOp::Projection(_) => {
            if let Some(session) = run_session {
                ports.projections = session
                    .projections
                    .as_deref()
                    .ok_or_else(|| missing_session_port("projections"))?;
            }
        }
        WorkOp::Claim(_) | WorkOp::Entry(_) | WorkOp::Cooldown(_) | WorkOp::Lift(_) => {
            let chosen = if subjects.dispatch {
                dispatch_session
            } else if subjects.cooldown {
                locks.cooldown_session.or(run_session)
            } else {
                run_session
            };
            if let Some(session) = chosen {
                if let Some(coord) = session.coordination.as_deref() {
                    ports.coordination = coord;
                } else if writing {
                    return Err(missing_session_port("coordination"));
                }
            }
        }
    }
    Ok((ports, None))
}
