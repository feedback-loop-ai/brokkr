//! Locks over HTTP (decision 0156 ruling 4): a lock is held by its
//! connection. The server answers an acquired lock with a first line and
//! keeps the connection open; when the client drops its
//! [`PortLock`](brokkr_store::ports::PortLock), or dies, the connection
//! closes and the server releases the lock.
//!
//! A backend whose locks are local files beside its path
//! ([`PortLockOutcome::LocalFilesystem`]) has its run and dispatch locks
//! held here instead, by name, for as long as their connections stand:
//! the server is every remote client's one way to that backend.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use brokkr_store::ports::{
    CooldownLockCheck, PortLock, PortLockOutcome, RebuildCheck, SessionPorts,
};
use brokkr_store::StoreError;

use super::http::Status;
use super::{Ports, Reply};
use crate::body::{LockProof, LockReply};
use crate::lock_subject::LockSubject;
use crate::HttpStoreError;
use uuid::Uuid;

/// The lock subjects whose carried proofs are no longer live on this server.
#[derive(Default)]
pub(crate) struct LostLocks {
    runs: BTreeSet<String>,
    dispatch: bool,
    cooldown_append: bool,
}

impl LostLocks {
    /// Partition a request's carried lock proofs into lost subjects and live
    /// incoming proof identifiers.
    pub(crate) fn from_request(locks: &[LockProof], live: &BTreeSet<Uuid>) -> (Self, Vec<Uuid>) {
        let mut lost = Self::default();
        let mut incoming = Vec::new();
        for entry in locks {
            if live.contains(&entry.proof.0) {
                incoming.push(entry.proof.0);
            } else {
                lost.insert(&entry.subject);
            }
        }
        (lost, incoming)
    }

    fn insert(&mut self, subject: &LockSubject) {
        match subject {
            LockSubject::Run(run_id) => {
                self.runs.insert(run_id.clone());
            }
            LockSubject::Dispatch => self.dispatch = true,
            LockSubject::CooldownAppend => self.cooldown_append = true,
        }
    }

    /// Every lost subject, for forwarding to an upstream HTTP store.
    pub(crate) fn subjects(&self) -> Vec<LockSubject> {
        let mut subjects: Vec<LockSubject> =
            self.runs.iter().cloned().map(LockSubject::Run).collect();
        if self.dispatch {
            subjects.push(LockSubject::Dispatch);
        }
        if self.cooldown_append {
            subjects.push(LockSubject::CooldownAppend);
        }
        subjects
    }

    pub(crate) fn rebuild_check(&self) -> RebuildCheck<'_> {
        RebuildCheck::LostRuns(&self.runs)
    }

    pub(crate) fn cooldown_check(&self) -> CooldownLockCheck<'static> {
        if self.cooldown_append {
            CooldownLockCheck::Lost
        } else {
            CooldownLockCheck::Available
        }
    }

    /// Refuse if `run_id`'s carried lock proof is lost.
    pub(crate) fn check_run(&self, run_id: &str) -> Result<(), StoreError> {
        self.rebuild_check().run(run_id)
    }

    /// Refuse if a carried dispatch lock proof is lost.
    pub(crate) fn check_dispatch(&self) -> Result<(), StoreError> {
        if self.dispatch {
            return Err(HttpStoreError::LockLost("server").into());
        }
        Ok(())
    }

    /// Refuse if a carried cool-down append lock proof is lost.
    pub(crate) fn check_cooldown_append(&self) -> Result<(), StoreError> {
        self.cooldown_check().check()
    }
}

/// A lock the server holds for a client's connection.
pub(crate) enum Hold {
    /// The backend's own lock.
    Backend { held: PortLock },
    /// A lock the server holds by name for a backend of local file locks.
    Lease { _held: Lease },
}

impl Hold {
    /// Whether the underlying backend lock is still held.
    pub(crate) fn is_held(&mut self) -> bool {
        match self {
            Hold::Backend { held } => held.is_held(),
            Hold::Lease { .. } => true,
        }
    }

    /// Session-bound ports executing writes on this lock's backend session.
    pub(crate) fn session_ports(&self) -> Option<&SessionPorts> {
        match self {
            Hold::Backend { held } => held.session_ports(),
            Hold::Lease { .. } => None,
        }
    }

    /// Borrow the underlying backend [`PortLock`], when this hold is not a
    /// local-filesystem name lease.
    pub(crate) fn port_lock(&self) -> Option<&PortLock> {
        match self {
            Hold::Backend { held } => Some(held),
            Hold::Lease { .. } => None,
        }
    }
}

/// An acquired lock together with the subject its proof guards.
pub(crate) struct HeldLock {
    pub(crate) subject: LockSubject,
    pub(crate) hold: Hold,
}

type Named = Arc<Mutex<BTreeSet<String>>>;

/// The names the server holds when serving in-process tests or handing out
/// a single remote dispatch lease under a held journal dispatch guard.
#[derive(Default)]
pub(crate) struct Leases {
    names: Named,
}

/// Ownership of the served journal's dispatch lock.
pub(crate) enum DispatchGuard {
    /// No server-owned dispatch lock; delegate `LockOp::Dispatch` directly to
    /// the backend.
    None,
    /// The server holds the journal's dispatch lock and verifies it before
    /// granting a remote dispatch lease.
    Held(PortLock),
    /// The server noticed its dedicated dispatch lock session dropped and
    /// refuses remote dispatch leases from then on.
    Lost,
}

impl DispatchGuard {
    /// Mark a held guard lost once and report the loss on stderr so the
    /// operator sees that remote dispatch leases are refused until restart.
    pub(crate) fn mark_lost(&mut self) {
        if matches!(self, DispatchGuard::Held(_)) {
            *self = DispatchGuard::Lost;
            eprintln!(
                "brokkr serve: lost journal dispatch lock; refusing remote dispatch leases until restart"
            );
        }
    }

    /// Whether this server owns a journal dispatch guard (held or lost).
    pub(crate) fn is_present(&self) -> bool {
        !matches!(self, DispatchGuard::None)
    }

    /// Borrow the server's held dispatch [`PortLock`], when active.
    pub(crate) fn port_lock(&self) -> Option<&PortLock> {
        match self {
            DispatchGuard::Held(guard) => Some(guard),
            DispatchGuard::None | DispatchGuard::Lost => None,
        }
    }
}

pub(crate) type RunLockFn<'a> = &'a dyn Fn(&str) -> Result<PortLockOutcome, StoreError>;

/// Lock state and optional backend run-lock hook passed to `lock::lock`.
pub(crate) struct Locks<'a> {
    pub(crate) leases: &'a Leases,
    pub(crate) dispatch_guard: &'a mut DispatchGuard,
    pub(crate) run_lock: Option<RunLockFn<'a>>,
}

/// One held name, released when dropped.
pub(crate) struct Lease {
    held: Named,
    name: String,
}

impl Leases {
    /// Hold `name`, unless it is held already.
    fn take(&self, name: String) -> Option<Lease> {
        let mut held = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(name.clone()).then(|| Lease {
            held: Arc::clone(&self.names),
            name,
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.remove(&self.name);
    }
}

pub(crate) enum LockAnswer {
    Held(HeldLock),
    Immediate(Reply),
}

fn contended() -> LockAnswer {
    LockAnswer::Immediate(Reply::json(Status::Ok, &LockReply::Contended))
}

fn held(subject: LockSubject, lock: PortLock) -> Result<LockAnswer, StoreError> {
    if lock.session_ports().is_some_and(|ports| {
        ports.event_log.is_none() || ports.projections.is_none() || ports.coordination.is_none()
    }) {
        return Err(StoreError::SplitSessionUnsupported);
    }
    Ok(LockAnswer::Held(HeldLock {
        subject,
        hold: Hold::Backend { held: lock },
    }))
}

fn unneeded() -> LockAnswer {
    LockAnswer::Immediate(Reply::json(Status::Ok, &LockReply::Unneeded))
}

/// The backend's answer to a run or dispatch lock request, a local-file
/// backend's held by name here.
pub(crate) fn outcome(
    leases: &Leases,
    outcome: Result<PortLockOutcome, StoreError>,
    subject: LockSubject,
    name: String,
) -> Result<LockAnswer, StoreError> {
    finish_lock(subject, outcome?, |subject| {
        Ok(leases.take(name).map_or_else(contended, |lease| {
            LockAnswer::Held(HeldLock {
                subject,
                hold: Hold::Lease { _held: lease },
            })
        }))
    })
}

fn finish_lock(
    subject: LockSubject,
    outcome: PortLockOutcome,
    local: impl FnOnce(LockSubject) -> Result<LockAnswer, StoreError>,
) -> Result<LockAnswer, StoreError> {
    match outcome {
        PortLockOutcome::Acquired(lock) => held(subject, lock),
        PortLockOutcome::Contended => Ok(contended()),
        PortLockOutcome::LocalFilesystem => local(subject),
    }
}

/// The backend's answer to a cool-down append lock request: a lock to
/// hold, or none needed.
pub(crate) fn appending(lock: Option<PortLock>) -> Result<LockAnswer, StoreError> {
    lock.map_or_else(
        || Ok(unneeded()),
        |lock| held(LockSubject::CooldownAppend, lock),
    )
}

fn dispatch_lost() -> LockAnswer {
    LockAnswer::Immediate(Reply::refusal(
        Status::Busy,
        "the server lost its journal dispatch lock",
    ))
}

/// Answer a served journal's run lock directly from its real backend lock
/// (file `flock` or PostgreSQL advisory lock), failing closed rather than
/// falling back to an in-memory lease.
pub(crate) fn lock_from_backend(
    subject: LockSubject,
    outcome: Result<PortLockOutcome, StoreError>,
) -> Result<LockAnswer, StoreError> {
    finish_lock(subject, outcome?, |_| {
        Err(StoreError::Io(std::io::Error::other(
            "served backend does not hold its own run locks",
        )))
    })
}

/// Answer one lock request.
pub(super) fn lock(
    ports: Ports<'_>,
    locks: Locks<'_>,
    subject: LockSubject,
) -> Result<LockAnswer, StoreError> {
    let coordination = ports.coordination;
    match subject {
        LockSubject::Run(ref run_id) => {
            if let Some(try_lock_run) = locks.run_lock {
                let result = try_lock_run(run_id);
                lock_from_backend(subject, result)
            } else {
                let name = format!("run:{run_id}");
                outcome(
                    locks.leases,
                    coordination.try_lock_run(run_id),
                    subject,
                    name,
                )
            }
        }
        LockSubject::Dispatch => match locks.dispatch_guard {
            DispatchGuard::None => outcome(
                locks.leases,
                coordination.try_lock_dispatch(),
                LockSubject::Dispatch,
                "dispatch".to_string(),
            ),
            DispatchGuard::Held(guard) => {
                if guard.is_held() {
                    outcome(
                        locks.leases,
                        Ok(PortLockOutcome::LocalFilesystem),
                        LockSubject::Dispatch,
                        "dispatch".to_string(),
                    )
                } else {
                    locks.dispatch_guard.mark_lost();
                    Ok(dispatch_lost())
                }
            }
            DispatchGuard::Lost => Ok(dispatch_lost()),
        },
        LockSubject::CooldownAppend => coordination.lock_cooldown_append().and_then(appending),
    }
}
