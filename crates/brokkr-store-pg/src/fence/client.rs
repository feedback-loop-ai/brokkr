//! Select the connection before taking a non-reentrant client mutex.

use std::cell::RefCell;
use std::sync::Mutex;

use brokkr_store::ports::{EventLog, PortStoreIdentity, VerifiedRun};
use brokkr_store::{StoreError, TopologyRefusal};

use super::{
    run_in_shared_tx, ActiveFenceTx, FenceLog, FenceOp, PgHandleIdentity, PgSessionContext,
    ProjectionTables, ProjectionUpdate, ACTIVE_FENCE_TX,
};
use crate::{PgClient, PgError};

// A direct rebuild is independent of any outer route fence. Its checked
// callbacks and log reads may still use the very same dedicated session.
// Keep the mutex locked against other threads but lend this thread the
// transaction for reads until verification returns or unwinds.
struct RebuildTx {
    source: PortStoreIdentity,
    session: PgSessionContext,
    client: *const Mutex<PgClient>,
    tx: PgClient,
}

thread_local! {
    static REBUILD: RefCell<Option<RebuildTx>> = const { RefCell::new(None) };
}

pub(super) fn rebuilding(client: &Mutex<PgClient>) -> bool {
    REBUILD.with_borrow(|slot| {
        slot.as_ref()
            .is_some_and(|r| std::ptr::eq(r.client, client))
    })
}

struct RebuildGuard<'a>(&'a mut PgClient);

impl Drop for RebuildGuard<'_> {
    fn drop(&mut self) {
        *self.0 = REBUILD.replace(None).expect("active rebuild").tx;
    }
}

pub(crate) fn verify_rebuild<T>(
    client: &Mutex<PgClient>,
    session: &PgSessionContext,
    source: PortStoreIdentity,
    tx: &mut PgClient,
    verify: impl FnOnce() -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let owned = std::mem::replace(tx, PgClient::closed_placeholder());
    REBUILD.set(Some(RebuildTx {
        client,
        source,
        session: session.clone(),
        tx: owned,
    }));
    let _guard = RebuildGuard(tx);
    verify()
}

fn held(client: &Mutex<PgClient>) -> bool {
    ACTIVE_FENCE_TX.with(|slot| slot.borrow().as_ref().is_some_and(|f| f.holds(client)))
}

pub(crate) fn check_unfenced(client: &Mutex<PgClient>) -> Result<(), StoreError> {
    if held(client) || rebuilding(client) {
        return Err(TopologyRefusal::NestedRouteFence.into());
    }
    Ok(())
}

pub(crate) fn lock_unfenced(
    client: &Mutex<PgClient>,
) -> Result<std::sync::MutexGuard<'_, PgClient>, StoreError> {
    check_unfenced(client)?;
    Ok(crate::lock_client(client))
}

/// Creation and import commit on the event client even when another
/// client in the same store owns the projection transaction.
pub(crate) fn lock_new_run<'a>(
    client: &'a Mutex<PgClient>,
    identity: &PgHandleIdentity,
) -> Result<std::sync::MutexGuard<'a, PgClient>, StoreError> {
    if ACTIVE_FENCE_TX.with_borrow(|slot| {
        slot.as_ref()
            .is_some_and(|f| identity.store_id == Some(f.store_id))
    }) {
        return Err(TopologyRefusal::NestedRouteFence.into());
    }
    let mut db = lock_unfenced(client)?;
    ACTIVE_FENCE_TX.with_borrow_mut(|slot| {
        if let Some(fence) = slot {
            fence.check_table_wait(&mut db)?;
        }
        Ok(db)
    })
}

/// A callback may open a fence through a second store after the scan has
/// read its run. Refuse before the event can commit, even if the caller
/// catches the subsequent projection refusal. Include split source logs.
pub(super) fn check_rebuild_append(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
) -> Result<(), StoreError> {
    let source = REBUILD.with_borrow(|slot| slot.as_ref().map(|r| r.source));
    let Some(source) = source else {
        return Ok(());
    };
    if identity
        .store_id
        .is_some_and(|id| source == PortStoreIdentity::Owned(id))
    {
        return Err(TopologyRefusal::NestedRouteFence.into());
    }
    ProjectionClient::for_handle(client, identity).check_write(identity)
}

/// The peer proof belongs to the connection, even if its current transaction
/// is poisoned. Installing or clearing it performs no SQL.
pub(crate) fn set_peer_guard(
    client: &Mutex<PgClient>,
    guard: Option<brokkr_store::ports::LivenessProbe>,
) {
    if rebuilding(client) {
        REBUILD.with_borrow_mut(|slot| {
            slot.as_mut()
                .expect("active rebuild")
                .tx
                .set_peer_guard(guard)
        });
    } else if held(client) {
        ACTIVE_FENCE_TX.with(|slot| {
            let mut active = slot.borrow_mut();
            let fence = active.as_mut().expect("held lock session");
            fence.tx.set_peer_guard(guard);
        });
    } else {
        crate::lock_client(client).set_peer_guard(guard);
    }
}

fn with_fenced_client<T>(
    f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    ACTIVE_FENCE_TX.with(|slot| {
        let mut active = slot.borrow_mut();
        let fence = active.as_mut().expect("fenced client selected");
        run_in_shared_tx(fence, FenceOp::Read, f)
    })
}

/// A multi-statement read may need a snapshot of its own outside a fence.
/// Inside the fence the caller already owns the transaction.
pub(crate) fn read_client<T>(
    client: &Mutex<PgClient>,
    begin: Option<&str>,
    read: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    if held(client) {
        return with_fenced_client(read);
    }
    if rebuilding(client) {
        return REBUILD
            .with_borrow_mut(|slot| read(&mut slot.as_mut().expect("active rebuild").tx));
    }
    let mut db = crate::lock_client(client);
    match begin {
        Some(sql) => db.in_transaction_with_begin(sql, read, PgError::into_store_error),
        None => read(&mut db),
    }
}

/// A remote probe holds the same PortLock check mutex needed by the
/// client owner. Never block on that owner, even during a direct rebuild.
pub(crate) fn probe_client(
    client: &Mutex<PgClient>,
    busy: impl FnOnce() -> bool,
    check: impl FnOnce(&mut PgClient) -> Result<bool, StoreError>,
) -> bool {
    if held(client) || rebuilding(client) {
        return read_client(client, None, check).unwrap_or(false);
    }
    match client.try_lock() {
        Ok(mut db) => check(&mut db).unwrap_or(false),
        Err(std::sync::TryLockError::WouldBlock) => busy(),
        Err(std::sync::TryLockError::Poisoned(_)) => false,
    }
}

pub(crate) fn read_log<T>(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    read: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    ProjectionClient::for_handle(client, identity).with(read)
}

/// Keep the thread-local borrow scoped to each query so a rebuild can
/// read through the event log between projection operations.
pub(crate) enum ProjectionClient<'a> {
    Fenced,
    Direct(&'a Mutex<PgClient>),
}

pub(crate) enum ProjectionOp<'a> {
    Read,
    Keep(&'a str),
    Rebuild { shared_log: bool },
}

/// Ask the log outside the thread-local borrow. Its answer includes the
/// dedicated lock-session identity, even when the store has several ports.
pub(crate) fn reads_shared_log(log: &dyn EventLog) -> bool {
    let run = ACTIVE_FENCE_TX.with_borrow(|slot| slot.as_ref().map(|f| f.run_id.clone()));
    run.is_some_and(|id| log.in_shared_fence_tx(&id))
}

impl ProjectionOp<'_> {
    pub(crate) fn rebuild(log: &dyn EventLog) -> Self {
        Self::Rebuild {
            shared_log: reads_shared_log(log),
        }
    }
}

/// Only rebuilding the fence's own projection can discharge a split
/// failure. A colocated rebuild also owns the fence's table locks.
pub(crate) struct FencedRebuild {
    pub(crate) run_id: String,
    locked: bool,
}

impl FencedRebuild {
    pub(crate) fn begin(identity: &PgHandleIdentity) -> Option<Self> {
        ACTIVE_FENCE_TX.with_borrow_mut(|slot| {
            let fence = slot
                .as_mut()
                .filter(|f| identity.store_id == Some(f.store_id))?;
            let locked = fence.projections != ProjectionTables::Separate;
            if locked {
                fence.projections = ProjectionTables::Rebuilding;
            }
            Some(Self {
                run_id: fence.run_id.clone(),
                locked,
            })
        })
    }

    /// Check before DELETE, including when a previous repair succeeded or
    /// the snapshot omits the entire run.
    pub(crate) fn check_snapshot(&self, verified: &[VerifiedRun]) -> Result<(), StoreError> {
        ACTIVE_FENCE_TX.with_borrow(|slot| {
            let fence = slot.as_ref().expect("active rebuild fence");
            let FenceLog::Split {
                committed: Some(tip),
                ..
            } = &fence.log
            else {
                return Ok(());
            };
            let includes_tip = verified.iter().any(|run| {
                run.run_id == tip.run_id
                    && run.events.iter().any(|e| e.event_hash == tip.event_hash)
            });
            if !includes_tip {
                return Err(StoreError::DivergentEventLog {
                    run_id: tip.run_id.clone(),
                });
            }
            Ok(())
        })
    }

    pub(crate) fn repaired(&self) {
        ACTIVE_FENCE_TX.with_borrow_mut(|slot| {
            let fence = slot.as_mut().expect("active rebuild fence");
            fence.record_projection(&self.run_id, ProjectionUpdate::Rebuilt);
        });
    }
}

impl Drop for FencedRebuild {
    fn drop(&mut self) {
        if self.locked {
            ACTIVE_FENCE_TX.with_borrow_mut(|slot| {
                slot.as_mut().expect("fenced rebuild").projections = ProjectionTables::Locked;
            });
        }
    }
}

pub(super) fn check_lock_namespace(
    tx: &mut PgClient,
    owner: &mut PgClient,
) -> Result<(), StoreError> {
    if !owner.transaction_live() || !matches!(super::prove_same_live_server(tx, owner), Ok(false)) {
        return Err(TopologyRefusal::NestedRouteFence.into());
    }
    Ok(())
}

impl<'a> ProjectionClient<'a> {
    pub(crate) fn for_handle(client: &'a Mutex<PgClient>, identity: &PgHandleIdentity) -> Self {
        let shared = ACTIVE_FENCE_TX.with(|slot| {
            slot.borrow().as_ref().is_some_and(|fence| {
                fence.holds(client) || identity.is_shared_tx_with(&fence.coord_identity)
            })
        });
        if shared {
            Self::Fenced
        } else {
            Self::Direct(client)
        }
    }

    /// Journal normally catches up every run after rebuilding. A fenced
    /// target keeps its own verified row instead. Only a subsequent durable
    /// split append needs Journal to follow its new head.
    pub(crate) fn keeps_runs(self) -> bool {
        match self {
            Self::Direct(_) => true,
            Self::Fenced => ACTIVE_FENCE_TX.with_borrow(|slot| {
                matches!(
                    slot.as_ref().expect("fenced target").log,
                    FenceLog::Split {
                        pending_keep: true,
                        ..
                    }
                )
            }),
        }
    }

    /// The direct rebuild lends its live connection across callbacks.
    /// Compare the actual database and server even for standalone peers
    /// that share neither the store identity nor the client pointer.
    pub(super) fn check_write(&self, identity: &PgHandleIdentity) -> Result<(), StoreError> {
        if let Self::Direct(client) = self {
            check_unfenced(client)?;
        }
        let same_tables = REBUILD.with_borrow(|slot| {
            slot.as_ref()
                .is_some_and(|owner| owner.session.same_tables(&identity.session))
        });
        if same_tables {
            self.with(|tx| {
                REBUILD.with_borrow_mut(|slot| {
                    let owner = &mut slot.as_mut().expect("active rebuild").tx;
                    check_lock_namespace(tx, owner)
                })
            })?;
        }
        Ok(())
    }

    pub(crate) fn check_direct_write(tx: &mut PgClient) -> Result<(), StoreError> {
        ACTIVE_FENCE_TX.with_borrow_mut(|slot| {
            if let Some(fence) = slot {
                fence.check_projection_wait(tx)?;
            }
            Ok(())
        })
    }

    /// A rebuild or kept row cannot be deferred like an incremental apply.
    /// Refuse MixedStoreHandles before a direct target can publish a shared
    /// transaction's uncommitted head.
    fn check_projection(
        &self,
        fence: &mut ActiveFenceTx,
        identity: &PgHandleIdentity,
        op: ProjectionOp<'_>,
    ) -> Result<bool, StoreError> {
        let fenced = matches!(self, Self::Fenced);
        let shared = matches!(fence.log, FenceLog::Shared { .. });
        let applies = match op {
            ProjectionOp::Read => return Ok(fenced && shared),
            ProjectionOp::Keep(run) => run == fence.run_id,
            // A direct rebuild cannot publish provisional events, and a
            // fenced rebuild cannot replace them with a committed-only view.
            ProjectionOp::Rebuild { shared_log } => {
                if shared && shared_log != fenced {
                    fence.poisoned = true;
                    return Err(TopologyRefusal::MixedStoreHandles.into());
                }
                identity.store_id == Some(fence.store_id)
            }
        };
        if applies {
            fence.check_writer(identity)?;
        }
        if (fenced && !applies) || (applies && shared && !fenced) {
            fence.poisoned |= shared;
            return Err(TopologyRefusal::MixedStoreHandles.into());
        }
        Ok(fenced && shared)
    }

    /// Include errors raised between queries (for example by a rebuild
    /// check) in the shared transaction's failure policy.
    pub(crate) fn execute<T>(
        client: &'a Mutex<PgClient>,
        identity: &PgHandleIdentity,
        op: ProjectionOp<'_>,
        f: impl FnOnce(Self) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let target = Self::for_handle(client, identity);
        // The direct transaction slot cannot be loaned twice.
        if matches!(op, ProjectionOp::Rebuild { .. })
            && matches!(target, Self::Direct(_))
            && REBUILD.with_borrow(Option::is_some)
        {
            return Err(TopologyRefusal::NestedRouteFence.into());
        }
        if !matches!(op, ProjectionOp::Read) {
            target.check_write(identity)?;
        }
        let shared = ACTIVE_FENCE_TX.with(|slot| {
            let mut active = slot.borrow_mut();
            let Some(fence) = active.as_mut() else {
                return Ok(false);
            };
            target.check_projection(fence, identity, op)
        })?;
        let result = f(target);
        if shared && result.is_err() {
            ACTIVE_FENCE_TX.with(|slot| {
                slot.borrow_mut()
                    .as_mut()
                    .expect("active projection fence")
                    .poisoned = true;
            });
        }
        result
    }

    pub(crate) fn keep(self, kept: &brokkr_core::page::Kept) -> Result<(), StoreError> {
        let write = |tx: &mut PgClient| crate::kept_runs::keep(tx, kept);
        match self {
            Self::Direct(client) => lock_unfenced(client)?.in_guarded_write(|tx| {
                Self::check_direct_write(tx)?;
                write(tx)
            }),
            Self::Fenced => ACTIVE_FENCE_TX.with_borrow_mut(|slot| {
                let fence = slot.as_mut().expect("fenced keep");
                fence.projections = ProjectionTables::Locked;
                run_in_shared_tx(fence, FenceOp::Read, write)
            }),
        }
    }

    pub(crate) fn with<T>(
        &self,
        f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        match self {
            Self::Direct(client) => read_client(client, None, f),
            Self::Fenced => with_fenced_client(f),
        }
    }
}

/// The second session must fail to acquire the nonce while the first
/// holds it, then succeed after release. Each probe releases its own lock
/// before returning, so neither session needs to borrow the other.
pub(super) fn cross_check(
    first: &mut PgClient,
    nonce: i64,
    mut probe: impl FnMut(&str) -> Result<bool, PgError>,
) -> Result<bool, PgError> {
    let key = nonce.to_string();
    let param = [Some(key.as_str())];
    if !super::query_bool(first, super::TRY_ADVISORY_LOCK_SQL, &param)? {
        return Ok(false);
    }
    let acquired = probe(&key);
    let unlocked = super::query_bool(first, super::ADVISORY_UNLOCK_SQL, &param);
    let acquired = acquired?;
    unlocked?;
    if acquired {
        return Ok(false);
    }
    probe(&key)
}

pub(super) fn probe_nonce(client: &mut PgClient, key: &str) -> Result<bool, PgError> {
    let param = [Some(key)];
    let acquired = super::query_bool(client, super::TRY_ADVISORY_LOCK_SQL, &param)?;
    if acquired {
        super::query_bool(client, super::ADVISORY_UNLOCK_SQL, &param)?;
    }
    Ok(acquired)
}

fn owner_token(owner: &mut PgClient, session: &PgSessionContext) -> Result<String, PgError> {
    if let Some(token) = &owner.event_binding {
        return Ok(token.clone());
    }
    // Read-only, standalone and lock-session handles have no cached
    // split binding. Require an existing colocated one on the owner.
    let binding = owner.query(super::SELECT_COORD_BINDING_SQL, &[])?;
    let row = binding
        .rows
        .first()
        .ok_or(TopologyRefusal::EventLogMismatch)?;
    super::existing_binding_token(row, session, 1)
}

/// Never create a binding on the reader. A copied database can carry
/// the right UUID, so also prove it shares the owner's live server.
/// Lock the owner only for its own queries, never during reader I/O.
pub(crate) fn verify_subscriber(
    reader: &mut PgClient,
    session: &PgSessionContext,
    owner: &Mutex<PgClient>,
) -> Result<(), PgError> {
    let token = owner_token(&mut crate::lock_client(owner), session)?;
    super::require_binding_token(reader, &token)?;
    let same = cross_check(reader, super::random_advisory_nonce(), |key| {
        probe_nonce(&mut crate::lock_client(owner), key)
    })?;
    if !same {
        return Err(TopologyRefusal::EventLogMismatch.into());
    }
    Ok(())
}
