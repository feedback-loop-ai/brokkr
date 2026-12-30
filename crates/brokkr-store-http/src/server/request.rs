//! Decode a closed request once and hold the backend mutex from lock
//! validation through the committing operation.

use brokkr_store::StoreError;
use serde_json::value::RawValue;
use std::sync::atomic::Ordering;
use uuid::Uuid;

use super::lock::{LockAnswer, LostLocks};
use super::{
    dispatch, http, lock, session, Backend, DispatchGuard, DispatchReply, Locks, Reply, Server,
    Status, WorkOp,
};
use crate::body::{LockSubject, RebuildReq, RequestBody, SyncPendingScope};
use crate::lock_subject::{DecodedOp, RequestSubjects};
use crate::op::{Op, ProjectionOp};
use crate::wire::WireError;

impl<B: Send> Server<B> {
    /// The answer to one request: its token first, then its path, then its
    /// scope, so a caller without a token learns nothing of the contract.
    pub(crate) fn answer(&self, request: &http::Request, issued: Uuid) -> Reply {
        let Some(scope) = request
            .token
            .as_deref()
            .and_then(|token| self.tokens.scope_of(token))
        else {
            return Reply::refusal(
                Status::Unauthorized,
                "the request's bearer token is refused",
            );
        };
        if request.path == super::stream::PATH {
            // Every admitted scope includes read access.
            return self.subscribe(request);
        }
        let Some(op) = Op::parse(&request.path) else {
            return Reply::refusal(
                Status::NotFound,
                "no operation of the contract is at that path",
            );
        };
        if !scope.covers(op.scope()) {
            return Reply::refusal(
                Status::Forbidden,
                "the token's scope does not cover that operation",
            );
        }
        let (envelope, decoded) = match decode_request(op, &request.body) {
            Ok(pair) => pair,
            Err(reply) => return reply,
        };
        let body = envelope.body.get().as_bytes();
        let mut backend = self.backend();
        let needs_subjects = !envelope.locks.is_empty()
            || backend.dispatch_guard.is_present()
            || matches!(decoded, DecodedOp::Projection(ProjectionOp::RebuildFrom));
        let subjects = match session::resolve_subjects(
            &decoded,
            body,
            needs_subjects,
            (self.ports)(&backend.value).coordination,
        ) {
            Ok(subjects) => subjects,
            Err(err) => return dispatch::refused(err),
        };
        let empty = RequestSubjects::default();
        let targets = subjects.as_ref().unwrap_or(&empty);
        let (lost, incoming) = match backend.partition_locks(&envelope.locks, targets) {
            Ok(pair) => pair,
            Err(err) => return dispatch::refused(err),
        };
        crate::client::with_lock_scope(&incoming, &lost.subjects(), issued, || {
            let remote = match envelope.expected_log_id {
                Some(expected) => {
                    let ports = (self.ports)(&backend.value);
                    match dispatch::checked_remote_log(ports, self.log_id, expected.0) {
                        Ok(remote) => remote,
                        Err(err) => return dispatch::refused(err),
                    }
                }
                None => None,
            };
            let call = || {
                self.answer_work_request(
                    &mut backend,
                    decoded,
                    body,
                    (&incoming, issued),
                    &lost,
                    subjects.as_ref(),
                )
            };
            match remote {
                Some(remote) => crate::client::with_served_log_id(remote, call),
                None => call(),
            }
        })
    }

    fn subscribe(&self, request: &http::Request) -> Reply {
        let mut cursor: brokkr_store::ports::subscription::Cursor =
            match serde_json::from_slice(&request.body) {
                Ok(cursor) => cursor,
                Err(err) => return bad_body(err),
            };
        match request.last_event_id {
            http::LastId::Absent => {}
            http::LastId::After(seq) => cursor.after = seq,
            http::LastId::Invalid => {
                return Reply::refusal(
                    Status::BadRequest,
                    "Last-Event-ID must be a single decimal sequence",
                )
            }
        }
        if let Err(err) = cursor.bounds() {
            return dispatch::refused(err);
        }
        let backend = self.backend();
        match (self.ports)(&backend.value).event_log.subscriber() {
            Some(open) => Reply::Stream(cursor, open),
            None => Reply::refusal(Status::NotFound, "this log has no subscription port"),
        }
    }

    fn answer_work_request(
        &self,
        backend: &mut Backend<B>,
        decoded: DecodedOp,
        body: &[u8],
        proofs: (&[Uuid], Uuid),
        lost: &LostLocks,
        subjects: Option<&RequestSubjects>,
    ) -> Reply {
        let (locks, issued) = proofs;
        if let Some(targets) = subjects {
            if let Err(err) = check_subjects(&decoded, targets, lost) {
                return dispatch::refused(err);
            }
            if let DecodedOp::SyncPending(SyncPendingScope::CheckLocks(runs)) = decoded {
                return self.preflight_sync_locks(backend, locks, targets, &runs);
            }
        }
        let work = match WorkOp::try_from(decoded) {
            Ok(work) => work,
            Err(subject) => return self.answer_lock(backend, subject, issued),
        };
        if subjects.as_ref().is_some_and(|s| s.dispatch) && !backend.verify_dispatch_guard() {
            return Reply::json(Status::Conflict, &WireError::lock_lost());
        }
        self.dispatch_work(backend, work, locks, subjects, body, lost)
    }

    fn preflight_sync_locks(
        &self,
        backend: &mut Backend<B>,
        locks: &[Uuid],
        targets: &RequestSubjects,
        runs: &[String],
    ) -> Reply {
        let base_ports = (self.ports)(&backend.value);
        match backend
            .ports_for(base_ports, &WorkOp::SyncPending, locks, targets)
            .and_then(|(ports, _)| ports.coordination.preflight_sync_cooldowns(runs))
        {
            Ok(()) => Reply::json(Status::Ok, &0u64),
            Err(err) => dispatch::refused(err),
        }
    }

    fn answer_lock(&self, backend: &mut Backend<B>, subject: LockSubject, issued: Uuid) -> Reply {
        let value = &backend.value;
        let ports = (self.ports)(value);
        // Keep admission, acquisition and registration under the same mutex as stream_slot.
        let needs_slot = match subject {
            LockSubject::CooldownAppend => ports.coordination.may_hold_cooldown_append_lock(),
            LockSubject::Run(_) | LockSubject::Dispatch => true,
        };
        if needs_slot
            && self.streaming.load(Ordering::SeqCst)
                > backend.stream_capacity(self.config.connections_max, Some(&subject))
        {
            return Reply::refusal(Status::Busy, "the last connection is reserved for a writer");
        }
        let run_lock = self
            .run_lock
            .map(|hook| move |run_id: &str| hook(value, run_id));
        let locks = Locks {
            leases: &self.leases,
            dispatch_guard: &mut backend.dispatch_guard,
            run_lock: run_lock.as_ref().map(|hook| hook as lock::RunLockFn<'_>),
        };
        let reply = lock::lock(ports, locks, subject);
        if matches!(backend.dispatch_guard, DispatchGuard::Lost) {
            backend.invalidate_dispatch();
        }
        match reply {
            Ok(LockAnswer::Held(held)) => Reply::Held(backend.insert_lock(issued, held)),
            Ok(LockAnswer::Immediate(reply)) => reply,
            Err(err) => dispatch::refused(err),
        }
    }

    fn dispatch_work(
        &self,
        backend: &mut Backend<B>,
        work: WorkOp,
        locks: &[Uuid],
        subjects: Option<&RequestSubjects>,
        body: &[u8],
        lost: &LostLocks,
    ) -> Reply {
        let outcome = {
            let base_ports = (self.ports)(&backend.value);
            let routed = match subjects {
                Some(subjects) => backend.ports_for(base_ports, &work, locks, subjects),
                None => Ok((base_ports, None)),
            };
            match routed {
                Ok((ports, _peer_guard)) => {
                    let probe = backend.local_dispatch_probe(&work, locks, subjects);
                    let write =
                        || dispatch::dispatch(ports, self.log_id, work, body, subjects, lost);
                    if let Some(probe) = probe {
                        brokkr_store::with_sqlite_commit_guard(move || probe.is_held(), write)
                    } else {
                        write()
                    }
                }
                Err(err) => DispatchReply::Store(err),
            }
        };
        match outcome {
            DispatchReply::Ready(reply) => reply,
            DispatchReply::Store(err) => {
                if session::is_session_fault(&err) {
                    backend.reverify_after_fault(locks, subjects);
                }
                dispatch::refused(err)
            }
        }
    }
}

fn decode_request(op: Op, raw: &[u8]) -> Result<(RequestBody<&RawValue>, DecodedOp), Reply> {
    // A raw inner value preserves duplicate keys for the operation's
    // closed decoder. Re-encoding a JSON map would silently erase them.
    let envelope = serde_json::from_slice::<RequestBody<&RawValue>>(raw).map_err(bad_body)?;
    let body = envelope.body.get().as_bytes();
    let decoded = DecodedOp::decode(op, body).map_err(bad_body)?;
    if envelope.expected_log_id.is_some()
        && matches!(decoded, DecodedOp::Projection(ProjectionOp::RebuildFrom))
        && matches!(serde_json::from_slice(body), Ok(RebuildReq::Shipped { .. }))
    {
        return Err(Reply::refusal(
            Status::BadRequest,
            "a shipped projection rebuild may not carry expected_log_id",
        ));
    }
    Ok((envelope, decoded))
}

fn bad_body(err: serde_json::Error) -> Reply {
    Reply::refusal(
        Status::BadRequest,
        &format!("the request body is not this operation's: {err}"),
    )
}

fn check_subjects(
    decoded: &DecodedOp,
    targets: &RequestSubjects,
    lost: &LostLocks,
) -> Result<(), StoreError> {
    if targets.dispatch {
        lost.check_dispatch()?;
    }
    // A rebuild checks the actual run set in its transaction. A sync may
    // skip the cooldown lock on a backend which has no pending writer.
    if targets.cooldown
        && !matches!(
            decoded,
            DecodedOp::SyncPending(SyncPendingScope::All | SyncPendingScope::Runs(_))
        )
    {
        lost.check_cooldown_append()?;
    }
    for run in &targets.runs {
        lost.check_run(run)?;
    }
    Ok(())
}

/// A lock operation owns its connection. Every other operation uses the
/// ordinary request / reply dispatch path.
impl TryFrom<DecodedOp> for WorkOp {
    type Error = LockSubject;

    fn try_from(decoded: DecodedOp) -> Result<Self, Self::Error> {
        Ok(match decoded {
            DecodedOp::Lock(subject) => return Err(subject),
            DecodedOp::Log(op) => WorkOp::Log(op),
            DecodedOp::Origin(op) => WorkOp::Origin(op),
            DecodedOp::Projection(op) => WorkOp::Projection(op),
            DecodedOp::Claim(op) => WorkOp::Claim(op),
            DecodedOp::AdoptPort(req) => WorkOp::AdoptPort(req),
            DecodedOp::SpawnPort(req) => WorkOp::SpawnPort(req),
            DecodedOp::Entry(op) => WorkOp::Entry(op),
            DecodedOp::Cooldown(op) => WorkOp::Cooldown(op),
            DecodedOp::SyncPending(_) => WorkOp::SyncPending,
            DecodedOp::Lift(op) => WorkOp::Lift(op),
        })
    }
}
