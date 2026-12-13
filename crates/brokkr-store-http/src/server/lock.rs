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

use brokkr_store::ports::{PortLock, PortLockOutcome};
use brokkr_store::StoreError;

use uuid::Uuid;

use super::dispatch::{answer_with, DispatchCtx};
use super::http::Status;
use super::Reply;
use crate::body::{Empty, LockProof, LockReply, LockSubject, RunReq};
use crate::op::LockOp;
use crate::HttpStoreError;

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

    /// Refuse if `run_id`'s carried lock proof is lost.
    pub(crate) fn check_run(&self, run_id: &str) -> Result<(), StoreError> {
        if self.runs.contains(run_id) {
            return Err(HttpStoreError::LockLost("server").into());
        }
        Ok(())
    }

    /// Refuse if any carried run lock proof is lost.
    pub(crate) fn check_all_runs(&self) -> Result<(), StoreError> {
        if !self.runs.is_empty() {
            return Err(HttpStoreError::LockLost("server").into());
        }
        Ok(())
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
        if self.cooldown_append {
            return Err(HttpStoreError::LockLost("server").into());
        }
        Ok(())
    }
}

/// A lock the server holds for a client's connection.
pub(crate) enum Hold {
    /// The backend's own lock.
    Backend { _held: PortLock },
    /// A lock the server holds by name for a backend of local file locks.
    Lease { _held: Lease },
}

type Named = Arc<Mutex<BTreeSet<String>>>;

/// The names the server holds for backends of local file locks.
#[derive(Default)]
pub(crate) struct Leases(Named);

/// One held name, released when dropped.
pub(crate) struct Lease {
    held: Named,
    name: String,
}

impl Leases {
    /// Hold `name`, unless it is held already.
    fn take(&self, name: String) -> Option<Lease> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(name.clone()).then(|| Lease {
            held: Arc::clone(&self.0),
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

fn contended() -> Reply {
    Reply::json(Status::Ok, &LockReply::Contended)
}

fn held(lock: PortLock) -> Reply {
    Reply::Held(Hold::Backend { _held: lock })
}

fn unneeded() -> Reply {
    Reply::json(Status::Ok, &LockReply::Unneeded)
}

/// The backend's answer to a run or dispatch lock request, a local-file
/// backend's held by name here.
pub(crate) fn outcome(
    leases: &Leases,
    outcome: Result<PortLockOutcome, StoreError>,
    name: String,
) -> Result<Reply, StoreError> {
    Ok(match outcome? {
        PortLockOutcome::Acquired(lock) => held(lock),
        PortLockOutcome::Contended => contended(),
        PortLockOutcome::LocalFilesystem => leases
            .take(name)
            .map_or_else(contended, |lease| Reply::Held(Hold::Lease { _held: lease })),
    })
}

/// The backend's answer to a cool-down append lock request: a lock to
/// hold, or none needed.
pub(crate) fn appending(lock: Option<PortLock>) -> Reply {
    lock.map_or_else(unneeded, held)
}

/// Answer one lock request.
pub(super) fn lock(ctx: &DispatchCtx<'_>, op: LockOp, body: &[u8]) -> Reply {
    let coordination = ctx.ports.coordination;
    match op {
        LockOp::Run => answer_with(ctx, body, |req: RunReq, lost| {
            lost.check_run(&req.run_id)?;
            let name = format!("run:{}", req.run_id);
            outcome(ctx.leases, coordination.try_lock_run(&req.run_id), name)
        }),
        LockOp::Dispatch => answer_with(ctx, body, |_: Empty, lost| {
            lost.check_dispatch()?;
            outcome(
                ctx.leases,
                coordination.try_lock_dispatch(),
                "dispatch".to_string(),
            )
        }),
        LockOp::CooldownAppend => answer_with(ctx, body, |_: Empty, lost| {
            lost.check_cooldown_append()?;
            coordination.lock_cooldown_append().map(appending)
        }),
    }
}
