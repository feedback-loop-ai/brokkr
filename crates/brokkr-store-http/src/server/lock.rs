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

use super::dispatch::answer_with;
use super::http::Status;
use super::{Ports, Reply};
use crate::body::{Empty, LockReply, RunReq};
use crate::op::LockOp;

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
pub(crate) struct Leases {
    names: Named,
    local_dispatch_held: bool,
}

/// One held name, released when dropped.
pub(crate) struct Lease {
    held: Named,
    name: String,
}

impl Leases {
    pub(super) fn new(local_dispatch_held: bool) -> Self {
        Self {
            local_dispatch_held,
            ..Self::default()
        }
    }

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
pub(super) fn lock(ports: Ports<'_>, leases: &Leases, op: LockOp, body: &[u8]) -> Reply {
    let coordination = ports.coordination;
    match op {
        LockOp::Run => answer_with(body, |req: RunReq| {
            let name = format!("run:{}", req.run_id);
            outcome(leases, coordination.try_lock_run(&req.run_id), name)
        }),
        LockOp::Dispatch => answer_with(body, |_: Empty| {
            outcome(
                leases,
                if leases.local_dispatch_held {
                    Ok(PortLockOutcome::LocalFilesystem)
                } else {
                    coordination.try_lock_dispatch()
                },
                "dispatch".to_string(),
            )
        }),
        LockOp::CooldownAppend => answer_with(body, |_: Empty| {
            coordination.lock_cooldown_append().map(appending)
        }),
    }
}
