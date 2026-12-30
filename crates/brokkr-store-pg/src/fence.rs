//! Active PostgreSQL route-fence transaction sharing and live session-context
//! proofs (`#1463`).
//!
//! Sharing a fencing transaction is sound only when the event or projection
//! handle belongs to the same [`crate::PgStore`] instance and is proven to
//! reach the exact same live PostgreSQL server, database, schema, and role as
//! the coordination fence. Static cluster/database identifiers survive
//! `pg_basebackup`, promotion, and restore, and addresses can route across
//! servers, so co-location is proved live via a random session advisory-lock
//! cross-check (`pg_try_advisory_lock` / `pg_advisory_unlock`) plus matching
//! `(current_database(), current_schema(), current_user)`. Neither query
//! requires privileges beyond normal login.
//!
//! Under the 2026-12-15 operator ruling (decision 0156), only one `PgStore`'s
//! own components (including split schemas, roles, or servers opened via
//! `PgStore::connect_split`) participate in a fenced append; mixed handles and
//! nested route fences on one thread are refused with
//! [`brokkr_store::TopologyRefusal`].
//!
//! Every route-lock acquisition bumps the route's epoch row in
//! `brokkr_fence_epochs` (see [`crate::fence_epochs`]) before any callback runs
//! or any cooldown commits, so any stale split predecessor's `FOR SHARE` check
//! refuses once any successor holds the route.

mod client;
pub(crate) use client::{
    check_unfenced, lock_new_run, lock_unfenced, probe_client, read_client, read_log,
    reads_shared_log, set_peer_guard, verify_rebuild, verify_subscriber, FencedRebuild,
    ProjectionClient, ProjectionOp,
};

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use brokkr_core::envelope::{ChainError, EventEnvelope};
use brokkr_store::ports::{validate_projection_apply, LockProofLost, PortStoreIdentity};
use brokkr_store::{StoreError, TopologyRefusal};
use serde_json::Value;
use uuid::Uuid;

use crate::error::PgError;
use crate::fence_epochs::{require_shared_fence_epochs_clear_tx, FenceEpochState};
use crate::wire::{PgClient, PgRow};

pub(crate) const SELECT_SESSION_CONTEXT_SQL: &str =
    "SELECT current_database(), current_schema(), current_user";
const TRY_ADVISORY_LOCK_SQL: &str = "SELECT pg_try_advisory_lock($1::bigint)";
const ADVISORY_UNLOCK_SQL: &str = "SELECT pg_advisory_unlock($1::bigint)";
pub(crate) const PING_FENCE_SQL: &str = "SELECT 1 AS brokkr_fence_alive";
/// Fixed 64-bit PostgreSQL transaction advisory lock key (`"brokbind"`)
/// serializing first-time binding of a coordination store to its event log.
const COORD_BINDING_LOCK_KEY: i64 = 0x6272_6f6b_6269_6e64;
const ACQUIRE_BINDING_LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1::bigint)";
const SELECT_COORD_BINDING_SQL: &str = "SELECT token, event_database, event_schema, same_live_server FROM brokkr_coordination_binding WHERE singleton = 1";
const INSERT_COORD_BINDING_SQL: &str = "INSERT INTO brokkr_coordination_binding (singleton, token, event_database, event_schema, same_live_server) VALUES (1, $1, $2, $3, $4::integer)";
const INSERT_EVENT_LOG_BINDING_SQL: &str =
    "INSERT INTO brokkr_event_log_bindings (token) VALUES ($1) ON CONFLICT (token) DO NOTHING";
const SELECT_EVENT_LOG_BINDING_SQL: &str =
    "SELECT 1 FROM brokkr_event_log_bindings WHERE token = $1";

static NEXT_LIVE_GROUP: AtomicU64 = AtomicU64::new(1);

/// Server-reported session context of one live PostgreSQL connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PgSessionContext {
    pub(crate) database: String,
    pub(crate) schema: String,
    pub(crate) user: String,
}

impl PgSessionContext {
    fn same_tables(&self, other: &Self) -> bool {
        self.database == other.database && self.schema == other.schema
    }
}

/// Per-handle identity carrying its owning [`crate::PgStore`] instance id (or
/// `None` for standalone port handles), its connect-time live-server group
/// token (shared only when proved live), and its session context.
#[derive(Clone)]
pub(crate) struct PgHandleIdentity {
    // All ports of one dedicated advisory lock share its proof. The base
    // store has no such proof, even when it reaches the same database.
    lock_session_id: Option<Uuid>,
    pub(crate) store_id: Option<Uuid>,
    pub(crate) live_group: u64,
    pub(crate) session: PgSessionContext,
}

impl PgHandleIdentity {
    pub(crate) fn standalone(session: PgSessionContext) -> Arc<Self> {
        let live_group = NEXT_LIVE_GROUP.fetch_add(1, Ordering::Relaxed);
        Arc::new(Self {
            lock_session_id: None,
            store_id: None,
            live_group,
            session,
        })
    }

    pub(crate) fn for_store(store_id: Uuid, session: PgSessionContext) -> Arc<Self> {
        let live_group = NEXT_LIVE_GROUP.fetch_add(1, Ordering::Relaxed);
        Self::in_group_for_store(store_id, live_group, session)
    }

    pub(crate) fn in_group_for_store(
        store_id: Uuid,
        live_group: u64,
        session: PgSessionContext,
    ) -> Arc<Self> {
        Arc::new(Self {
            lock_session_id: None,
            store_id: Some(store_id),
            live_group,
            session,
        })
    }

    pub(crate) fn for_lock_session(&self) -> Arc<Self> {
        Arc::new(Self {
            lock_session_id: Some(Uuid::new_v4()),
            ..self.clone()
        })
    }

    pub(crate) fn is_shared_tx_with(&self, other: &Self) -> bool {
        self.is_same_database_as(other) && self.lock_session_id == other.lock_session_id
    }

    pub(crate) fn is_same_database_as(&self, other: &Self) -> bool {
        self.store_id.is_some()
            && self.store_id == other.store_id
            && self.live_group == other.live_group
            && self.session == other.session
    }

    pub(crate) fn port_store_identity(&self) -> PortStoreIdentity {
        match self.store_id {
            Some(id) => PortStoreIdentity::Owned(id),
            None => PortStoreIdentity::Standalone,
        }
    }
}

/// Link from a store-owned coordination handle back to its owning store's
/// event-log connection so split-topology acquisitions and cooldown writers
/// bump the event log's `brokkr_fence_epochs` inside their tenure.
#[derive(Clone)]
pub(crate) struct OwnedEventLogLink {
    pub(crate) store_id: Uuid,
    pub(crate) client: Arc<Mutex<PgClient>>,
    /// True when coordination and event-log `brokkr_fence_epochs` are the same
    /// physical table (same live server, database, and schema, even across roles).
    pub(crate) same_epoch_table: bool,
}

/// Expected epoch token recorded at fence acquisition for one fenced route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExpectedRouteEpoch {
    pub(crate) epoch: i64,
    pub(crate) provider: String,
    pub(crate) route: String,
}

pub(crate) fn parse_session_context(rows: &[PgRow]) -> Result<PgSessionContext, PgError> {
    let [row] = rows else {
        return Err(PgError::Protocol(format!(
            "expected exactly 1 session context row, got {}",
            rows.len()
        )));
    };
    Ok(PgSessionContext {
        database: row.get_str(0)?.to_string(),
        schema: row.get_str(1)?.to_string(),
        user: row.get_str(2)?.to_string(),
    })
}

pub(crate) fn read_session_context(client: &mut PgClient) -> Result<PgSessionContext, PgError> {
    let res = client.query(SELECT_SESSION_CONTEXT_SQL, &[])?;
    parse_session_context(&res.rows)
}

fn random_advisory_nonce() -> i64 {
    let bytes: [u8; 8] = uuid::Uuid::new_v4().as_bytes()[..8]
        .try_into()
        .expect("uuid has 16 bytes");
    i64::from_be_bytes(bytes)
}

pub(crate) fn query_bool(
    client: &mut PgClient,
    sql: &str,
    params: &[Option<&str>],
) -> Result<bool, PgError> {
    let res = client.query(sql, params)?;
    let Some(row) = res.rows.first() else {
        return Err(PgError::Protocol(format!(
            "expected boolean row from '{sql}', got 0 rows"
        )));
    };
    match row.get_str(0)? {
        "t" | "true" => Ok(true),
        "f" | "false" => Ok(false),
        other => Err(PgError::Protocol(format!(
            "expected boolean value from '{sql}', got '{other}'"
        ))),
    }
}

/// Link `peer` to `coord_id.live_group` only when their session contexts match
/// and a live advisory-lock cross-check proves they share one live server.
pub(crate) fn link_live_identity(
    store_id: Uuid,
    peer: &mut PgClient,
    peer_session: PgSessionContext,
    coord: &mut PgClient,
    coord_id: &PgHandleIdentity,
) -> Result<(Arc<PgHandleIdentity>, bool), PgError> {
    if peer_session == coord_id.session && prove_same_live_server(peer, coord)? {
        return Ok((
            PgHandleIdentity::in_group_for_store(store_id, coord_id.live_group, peer_session),
            true,
        ));
    }
    Ok((PgHandleIdentity::for_store(store_id, peer_session), false))
}

pub(crate) fn prove_same_live_server(
    client_a: &mut PgClient,
    client_b: &mut PgClient,
) -> Result<bool, PgError> {
    prove_same_live_server_with_nonce(client_a, client_b, random_advisory_nonce())
}

pub(crate) fn prove_same_live_server_with_nonce(
    client_a: &mut PgClient,
    client_b: &mut PgClient,
    nonce: i64,
) -> Result<bool, PgError> {
    client::cross_check(client_a, nonce, |key| client::probe_nonce(client_b, key))
}

fn existing_binding_token(
    row: &PgRow,
    event_session: &PgSessionContext,
    same_server_flag: i64,
) -> Result<String, PgError> {
    let bound_token = row.get_str(0)?;
    let bound_db = row.get_str(1)?;
    let bound_schema = row.get_str(2)?;
    let bound_same = row.get_i64(3)?;
    if bound_db != event_session.database
        || bound_schema != event_session.schema
        || bound_same != same_server_flag
    {
        return Err(TopologyRefusal::EventLogMismatch.into());
    }
    Ok(bound_token.to_owned())
}

fn require_binding_token(event_log: &mut PgClient, token: &str) -> Result<(), PgError> {
    let present = event_log.query(SELECT_EVENT_LOG_BINDING_SQL, &[Some(token)])?;
    if present.rows.is_empty() {
        return Err(TopologyRefusal::EventLogMismatch.into());
    }
    Ok(())
}

/// Bind `coordination` to the single event log `event_log` on first link, or
/// verify that `event_log` is the exact event log `coordination` already serves
/// (decision 0156, 2026-12-15 second ruling).
pub(crate) fn bind_or_verify_event_log(
    event_log: &mut PgClient,
    event_session: &PgSessionContext,
    coordination: &mut PgClient,
    same_live_server: bool,
) -> Result<(), PgError> {
    let lock_key = COORD_BINDING_LOCK_KEY.to_string();
    let same_server_flag = i64::from(same_live_server);
    let same_server_str = same_server_flag.to_string();
    let binding = coordination.in_transaction(
        |tx| {
            tx.query(ACQUIRE_BINDING_LOCK_SQL, &[Some(lock_key.as_str())])?;
            let existing = tx.query(SELECT_COORD_BINDING_SQL, &[])?;
            if let Some(row) = existing.rows.first() {
                let token = existing_binding_token(row, event_session, same_server_flag)?;
                require_binding_token(event_log, &token)?;
                return Ok(token);
            }
            let token = Uuid::new_v4().to_string();
            event_log.query(INSERT_EVENT_LOG_BINDING_SQL, &[Some(token.as_str())])?;
            tx.query(
                INSERT_COORD_BINDING_SQL,
                &[
                    Some(token.as_str()),
                    Some(event_session.database.as_str()),
                    Some(event_session.schema.as_str()),
                    Some(same_server_str.as_str()),
                ],
            )?;
            Ok(token)
        },
        |err| err,
    )?;
    event_log.event_binding = Some(binding);
    Ok(())
}

/// Projection apply deferred until the shared event transaction commits, so a
/// projection on another role or server never publishes uncommitted events.
pub(crate) struct DeferredProjection {
    pub(crate) client: Arc<Mutex<PgClient>>,
    pub(crate) run_id: String,
    pub(crate) manifest: Option<Value>,
    pub(crate) envelopes: Vec<EventEnvelope>,
}

/// A callback can return any envelope. Only successful log writes establish
/// the tip we can report if a projection or coordination commit fails.
pub(crate) struct DeferredBatch {
    pub(crate) tip: Option<(u64, String)>,
    pub(crate) projections: Vec<DeferredProjection>,
}

enum FenceLog {
    Shared {
        tip: Option<(u64, String)>,
        projections: Vec<DeferredProjection>,
    },
    Split {
        committed: Option<Box<EventEnvelope>>,
        projection_failed: bool,
        pending_keep: bool,
    },
}

impl FenceLog {
    fn record_append(&mut self, tip: &EventEnvelope) {
        match self {
            Self::Shared { tip: head, .. } => *head = Some((tip.seq, tip.event_hash.clone())),
            Self::Split {
                committed,
                pending_keep,
                ..
            } => {
                *committed = Some(Box::new(tip.clone()));
                *pending_keep = true;
            }
        }
    }
}

#[derive(PartialEq, Eq)]
enum ProjectionTables {
    Separate,
    Colocated,
    Locked,
    Rebuilding,
}

enum ProjectionUpdate<'a> {
    Failed,
    Applied(&'a [EventEnvelope]),
    Rebuilt,
}

struct ActiveFenceTx {
    run_id: String,
    store_id: Uuid,
    routes: BTreeSet<(String, String)>,
    clear_at: i64,
    coord_identity: Arc<PgHandleIdentity>,
    // Compared only while the guard holds this mutex. Dedicated lock
    // sessions share the store identity, but each has its own client.
    client_ptr: *const Mutex<PgClient>,
    tx: PgClient,
    poisoned: bool,
    epochs_locked: bool,
    projections: ProjectionTables,
    expected_epochs: BTreeMap<String, ExpectedRouteEpoch>,
    log: FenceLog,
}

impl ActiveFenceTx {
    /// Only a verified projection through the durable split tip repairs a
    /// previous failure. Rebuilds check the full snapshot before writing.
    fn record_projection(&mut self, run_id: &str, update: ProjectionUpdate<'_>) {
        let FenceLog::Split {
            committed,
            projection_failed,
            pending_keep,
        } = &mut self.log
        else {
            self.poisoned |= matches!(update, ProjectionUpdate::Failed);
            return;
        };
        let Some(tip) = committed.as_ref().filter(|tip| tip.run_id == run_id) else {
            return;
        };
        match update {
            ProjectionUpdate::Failed => *projection_failed = true,
            ProjectionUpdate::Applied(events) => {
                if events.iter().any(|e| e.event_hash == tip.event_hash) {
                    *projection_failed = false;
                }
            }
            ProjectionUpdate::Rebuilt => {
                *projection_failed = false;
                *pending_keep = false;
            }
        }
    }

    fn holds(&self, client: &Mutex<PgClient>) -> bool {
        std::ptr::eq(client, self.client_ptr)
    }

    // A poisoned or dead fence cannot prove a different lock namespace.
    // Refuse the potential self-wait without passing its errors to the waiter.
    fn check_wait(&mut self, tx: &mut PgClient) -> Result<(), StoreError> {
        if self.poisoned {
            return Err(TopologyRefusal::NestedRouteFence.into());
        }
        client::check_lock_namespace(tx, &mut self.tx)
    }

    fn check_table_wait(&mut self, tx: &mut PgClient) -> Result<(), StoreError> {
        let session = read_session_context(tx).map_err(PgError::into_store_error)?;
        let owner = &self.coord_identity.session;
        if session.same_tables(owner) {
            self.check_wait(tx)?;
        }
        Ok(())
    }

    fn check_projection_wait(&mut self, tx: &mut PgClient) -> Result<(), StoreError> {
        if matches!(
            self.projections,
            ProjectionTables::Locked | ProjectionTables::Rebuilding
        ) {
            self.check_table_wait(tx)?;
        }
        Ok(())
    }

    fn check_writer(&mut self, identity: &PgHandleIdentity) -> Result<(), StoreError> {
        if identity.store_id != Some(self.store_id)
            || (identity.is_same_database_as(&self.coord_identity)
                && identity.lock_session_id != self.coord_identity.lock_session_id)
        {
            self.poisoned = true;
            return Err(TopologyRefusal::MixedStoreHandles.into());
        }
        if self.projections == ProjectionTables::Rebuilding {
            return Err(TopologyRefusal::NestedRouteFence.into());
        }
        Ok(())
    }

    // Refuse a foreign append before it commits independently of a
    // projection that would roll back here. Other lock sessions retain
    // their own clients and lock proofs. A split log has no session port.
    fn would_split_projection(&self, log: &PgHandleIdentity) -> bool {
        self.projections != ProjectionTables::Separate
            && log.store_id == Some(self.store_id)
            && (log.is_shared_tx_with(&self.coord_identity)
                || matches!(self.log, FenceLog::Split { .. }))
    }

    fn for_call<'a>(
        active: Option<&'a mut Self>,
        client: &Mutex<PgClient>,
        run_id: &str,
        identity: &PgHandleIdentity,
        op: FenceOp<'_>,
    ) -> Result<Option<&'a mut Self>, StoreError> {
        let Some(fence) = active else {
            return Ok(None);
        };
        if let FenceOp::Append(batch) = op {
            if run_id == fence.run_id {
                fence.check_writer(identity)?;
            } else if let Some(event) = batch.iter().find(|e| e.run_id == fence.run_id) {
                // Refuse a mixed session even when the batch is mislabeled.
                fence.check_writer(identity)?;
                if matches!(fence.log, FenceLog::Shared { .. }) {
                    fence.poisoned = true;
                    return Err(ChainError::ForeignRun { seq: event.seq }.into());
                }
            }
        }
        // Rebuilds read every run. Only writes need run-specific authority.
        if run_id == fence.run_id || matches!(op, FenceOp::Read) {
            return Ok(Some(fence));
        }
        // An unrelated write needs its own session and its own lock checks.
        if fence.holds(client) {
            fence.poisoned |= matches!(fence.log, FenceLog::Shared { .. });
            return Err(TopologyRefusal::MixedStoreHandles.into());
        }
        Ok(None)
    }
}

thread_local! {
    static ACTIVE_FENCE_TX: RefCell<Option<ActiveFenceTx>> = const { RefCell::new(None) };
}

/// Whether the current thread already holds an active PostgreSQL route fence.
pub(crate) fn has_active_fence_on_thread() -> bool {
    ACTIVE_FENCE_TX.with(|slot| slot.borrow().is_some())
}

/// Route advisory locks span stores, roles and schemas. Probe the actual
/// connections for the same PostgreSQL lock namespace, independently of
/// whether the handles are allowed to share a transaction.
pub(crate) fn check_route_wait(tx: &mut PgClient, key: i64) -> Result<(), StoreError> {
    ACTIVE_FENCE_TX.with(|slot| {
        let mut active = slot.borrow_mut();
        let Some(fence) = active.as_mut() else {
            return Ok(());
        };
        if fence
            .routes
            .iter()
            .any(|(p, r)| crate::locks::route_key(p, r) == key)
        {
            fence.check_wait(tx)?;
        }
        Ok(())
    })
}

/// A standalone or split writer can reach the same epoch table without
/// acquiring the coordination advisory lock. Check before its first upsert.
pub(crate) fn check_epoch_wait(
    tx: &mut PgClient,
    mut subjects: impl Iterator<Item = impl AsRef<str>>,
) -> Result<(), StoreError> {
    ACTIVE_FENCE_TX.with(|slot| {
        if let Some(fence) = slot.borrow_mut().as_mut() {
            if fence.epochs_locked
                && subjects.any(|s| fence.expected_epochs.contains_key(s.as_ref()))
            {
                fence.check_table_wait(tx)?;
            }
        }
        Ok(())
    })
}

pub(crate) struct ActiveFenceTxGuard<'a> {
    slot: &'a mut PgClient,
}

impl<'a> ActiveFenceTxGuard<'a> {
    pub(crate) fn enter(
        run_id: &str,
        store_id: Uuid,
        (routes, clear_at): (&BTreeSet<(&str, &str)>, i64),
        colocated: crate::claim::ColocatedPorts,
        (coord_identity, client_ptr): (Arc<PgHandleIdentity>, *const Mutex<PgClient>),
        expected_epochs: BTreeMap<String, ExpectedRouteEpoch>,
        slot: &'a mut PgClient,
    ) -> Self {
        let tx = std::mem::replace(slot, PgClient::closed_placeholder());
        let owned_routes = routes
            .iter()
            .map(|&(p, r)| (p.to_string(), r.to_string()))
            .collect();
        ACTIVE_FENCE_TX.with(|active| {
            let mut guard = active.borrow_mut();
            debug_assert!(guard.is_none(), "nested route fence refused before enter");
            *guard = Some(ActiveFenceTx {
                run_id: run_id.to_string(),
                store_id,
                routes: owned_routes,
                clear_at,
                coord_identity,
                client_ptr,
                tx,
                poisoned: false,
                epochs_locked: false,
                projections: if colocated.projections {
                    ProjectionTables::Colocated
                } else {
                    ProjectionTables::Separate
                },
                expected_epochs,
                log: if colocated.event_log {
                    FenceLog::Shared {
                        tip: None,
                        projections: Vec::new(),
                    }
                } else {
                    FenceLog::Split {
                        committed: None,
                        projection_failed: false,
                        pending_keep: false,
                    }
                },
            });
        });
        Self { slot }
    }

    /// Consume the guard after the fenced callback finishes: refuses `COMMIT`
    /// when poisoned, exports any deferred projections for post-commit apply,
    /// and records a committed split envelope so a subsequent coordination
    /// `COMMIT` failure reports `FencedAppendLanded` rather than generic I/O.
    pub(crate) fn finish_outcome(
        self,
        outcome: Result<EventEnvelope, StoreError>,
        deferred_out: &mut Option<DeferredBatch>,
        split_committed_out: &mut Option<Box<EventEnvelope>>,
    ) -> Result<EventEnvelope, StoreError> {
        let abort = ACTIVE_FENCE_TX.with(|active| {
            let mut guard = active.borrow_mut();
            let fence = guard.as_mut().expect("active fence present on finish");
            match &mut fence.log {
                FenceLog::Shared { tip, projections } => {
                    // A projection may catch up an earlier commit even when
                    // this callback appended nothing.
                    if !projections.is_empty() {
                        *deferred_out = Some(DeferredBatch {
                            tip: tip.take(),
                            projections: std::mem::take(projections),
                        });
                    }
                    fence.poisoned
                }
                FenceLog::Split {
                    committed,
                    projection_failed,
                    ..
                } => {
                    // The event is already durable even if the callback itself
                    // failed or the coordination transaction must roll back.
                    *split_committed_out = committed.take();
                    fence.poisoned || *projection_failed
                }
            }
        });
        drop(self);
        let envelope = outcome?;
        if abort {
            return Err(PgError::TransactionAborted.into_store_error());
        }
        Ok(envelope)
    }
}

impl Drop for ActiveFenceTxGuard<'_> {
    fn drop(&mut self) {
        let active = ACTIVE_FENCE_TX.with(|slot| {
            slot.borrow_mut()
                .take()
                .expect("active fence transaction balanced on drop")
        });
        *self.slot = active.tx;
    }
}

fn run_in_shared_tx<T>(
    fence: &mut ActiveFenceTx,
    op: FenceOp<'_>,
    f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    if fence.poisoned {
        return Err(PgError::TransactionAborted.into_store_error());
    }
    let res = f(&mut fence.tx);
    if res.is_err() && matches!(op, FenceOp::Append(_)) {
        fence.poisoned = true;
    }
    res
}

/// Verify `identity` belongs to the active fence's owning store when a fence for
/// `run_id` is open on this thread. Event-log route epochs are bumped at
/// coordination acquisition before the callback runs.
pub(crate) fn prepare_route_fence_for_handle(
    identity: &PgHandleIdentity,
    run_id: &str,
) -> Result<(), StoreError> {
    ACTIVE_FENCE_TX.with(|active| {
        let mut guard = active.borrow_mut();
        let Some(fence) = guard.as_mut().filter(|f| f.run_id == run_id) else {
            return Ok(());
        };
        fence.check_writer(identity)?;
        if fence.poisoned {
            return Err(PgError::TransactionAborted.into_store_error());
        }
        Ok(())
    })
}

/// Whether this handle shares the provisional event log for this run.
/// A split log has already committed its own writes.
pub(crate) fn in_shared_log_transaction(identity: &PgHandleIdentity, run_id: &str) -> bool {
    ACTIVE_FENCE_TX.with(|active| {
        active.borrow().as_ref().is_some_and(|fence| {
            run_id == fence.run_id
                && matches!(fence.log, FenceLog::Shared { .. })
                && identity.is_shared_tx_with(&fence.coord_identity)
        })
    })
}

/// Poison the active shared fencing transaction for `run_id` so `COMMIT`
/// refuses even if the callback catches a rolled-back error.
pub(crate) fn poison_shared_fence_for_handle(identity: &PgHandleIdentity, run_id: &str) {
    ACTIVE_FENCE_TX.with(|active| {
        if let Some(fence) = active.borrow_mut().as_mut() {
            if fence.run_id == run_id && identity.is_shared_tx_with(&fence.coord_identity) {
                fence.poisoned = true;
            }
        }
    });
}

/// Advance the active fence's expected route epochs after the fence's own wait
/// append bumped them, so a subsequent append in the same callback accepts the
/// fence's own bump rather than mistaking it for peer proof loss.
pub(crate) fn record_fenced_append(
    envelopes: &[EventEnvelope],
    bumped: &BTreeMap<String, FenceEpochState>,
) {
    ACTIVE_FENCE_TX.with(|active| {
        let mut guard = active.borrow_mut();
        let fence = guard
            .as_mut()
            .expect("active fence present after fenced append");
        if let Some(tip) = envelopes.last().filter(|e| e.run_id == fence.run_id) {
            fence.log.record_append(tip);
        }
        for (subject, state) in bumped {
            fence
                .expected_epochs
                .get_mut(subject)
                .expect("covered fenced route present in expected_epochs")
                .epoch = state.epoch;
        }
    });
}

#[derive(Clone, Copy)]
pub(crate) enum FenceOp<'a> {
    Read,
    Append(&'a [EventEnvelope]),
}

pub(crate) struct FenceCall<'a> {
    pub(crate) client: &'a Mutex<PgClient>,
    pub(crate) identity: &'a PgHandleIdentity,
    pub(crate) run_id: &'a str,
    pub(crate) routes: &'a BTreeSet<(&'a str, &'a str)>,
    pub(crate) op: FenceOp<'a>,
}

pub(crate) struct SplitFenceCheck {
    pub(crate) expected_epochs: BTreeMap<String, i64>,
}

pub(crate) enum FenceDispatch<T> {
    NoFence,
    Handled(Result<T, StoreError>),
    Split(SplitFenceCheck),
}

fn routes_covered(fence: &ActiveFenceTx, required: &BTreeSet<(&str, &str)>) -> bool {
    required
        .iter()
        .all(|&(p, r)| fence.routes.iter().any(|(fp, fr)| fp == p && fr == r))
}

/// Dispatch `f` against the active fencing transaction for `call.run_id`.
///
/// Refuses mixed-store writes with [`TopologyRefusal::MixedStoreHandles`] and
/// uncovered wait batches with [`LockProofLost`] on both shared and split
/// fences. Shared writes re-verify `brokkr_fence_epochs` `FOR SHARE` inside the
/// event transaction before calling `f`.
pub(crate) fn try_with_active_tx<T>(
    call: &FenceCall<'_>,
    f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> FenceDispatch<T> {
    let is_write = matches!(call.op, FenceOp::Append(_));
    if is_write {
        if let Err(err) = client::check_rebuild_append(call.client, call.identity) {
            return FenceDispatch::Handled(Err(err));
        }
    } else if client::rebuilding(call.client) {
        return FenceDispatch::Handled(read_client(call.client, None, f));
    }
    ACTIVE_FENCE_TX.with(|active| {
        let mut guard = active.borrow_mut();
        let fence = match ActiveFenceTx::for_call(
            guard.as_mut(),
            call.client,
            call.run_id,
            call.identity,
            call.op,
        ) {
            Ok(Some(fence)) => fence,
            Ok(None) => {
                if guard
                    .as_ref()
                    .is_some_and(|f| f.would_split_projection(call.identity))
                {
                    return FenceDispatch::Handled(Err(TopologyRefusal::MixedStoreHandles.into()));
                }
                return FenceDispatch::NoFence;
            }
            Err(err) => return FenceDispatch::Handled(Err(err)),
        };
        if is_write && !routes_covered(fence, call.routes) {
            return FenceDispatch::Handled(Err(LockProofLost.into()));
        }
        if !call.identity.is_shared_tx_with(&fence.coord_identity) {
            if !is_write {
                return FenceDispatch::NoFence;
            }
            if fence.poisoned {
                return FenceDispatch::Handled(Err(PgError::TransactionAborted.into_store_error()));
            }
            let expected_epochs = fence
                .expected_epochs
                .iter()
                .map(|(k, v)| (k.clone(), v.epoch))
                .collect();
            return FenceDispatch::Split(SplitFenceCheck { expected_epochs });
        }
        if is_write {
            fence.epochs_locked = true;
            let expected = fence.expected_epochs.clone();
            let clear_at = fence.clear_at;
            let run_id = fence.run_id.clone();
            return FenceDispatch::Handled(run_in_shared_tx(fence, call.op, |tx| {
                require_shared_fence_epochs_clear_tx(tx, &run_id, clear_at, &expected)?;
                f(tx)
            }));
        }
        FenceDispatch::Handled(run_in_shared_tx(fence, call.op, f))
    })
}

fn apply_direct(
    client: &Mutex<PgClient>,
    active: Option<&mut ActiveFenceTx>,
    write: impl FnOnce(&mut PgClient) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    crate::lock_client(client).in_transaction(
        |tx| {
            if let Some(fence) = active {
                fence.check_projection_wait(tx)?;
            }
            write(tx)
        },
        PgError::into_store_error,
    )
}

/// Validation and the database write share one failure policy. Even before
/// the first append a shared fence must abort on a caught projection error.
/// A split writer may repair the projection through the durable tip.
pub(crate) fn apply_fenced_projection(
    client: &Arc<Mutex<PgClient>>,
    identity: &PgHandleIdentity,
    run_id: &str,
    manifest: Option<&Value>,
    envelopes: &[EventEnvelope],
    apply: impl FnOnce(&mut PgClient) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let target = ProjectionClient::for_handle(client, identity);
    target.check_write(identity)?;
    ACTIVE_FENCE_TX.with(|active| {
        let mut guard = active.borrow_mut();
        let validate = || validate_projection_apply(run_id, manifest, envelopes);
        let for_run = ActiveFenceTx::for_call(
            guard.as_mut(),
            client,
            run_id,
            identity,
            FenceOp::Append(envelopes),
        )?
        .is_some();
        if !for_run && matches!(target, ProjectionClient::Direct(_)) {
            validate()?;
            return apply_direct(client, guard.as_mut(), apply);
        }
        let fence = guard
            .as_mut()
            .expect("active run or projection transaction");
        if fence.poisoned {
            return Err(PgError::TransactionAborted.into_store_error());
        }
        let result = validate().and_then(|()| {
            // The projection can share the locked coordination session
            // independently of where the event log commits.
            if matches!(target, ProjectionClient::Fenced) {
                if !for_run {
                    return Err(TopologyRefusal::MixedStoreHandles.into());
                }
                fence.projections = ProjectionTables::Locked;
                return apply(&mut fence.tx);
            }
            match &mut fence.log {
                FenceLog::Split { .. } => apply_direct(client, Some(fence), apply),
                FenceLog::Shared { projections, .. } => {
                    projections.push(DeferredProjection {
                        client: Arc::clone(client),
                        run_id: run_id.to_string(),
                        manifest: manifest.cloned(),
                        envelopes: envelopes.to_vec(),
                    });
                    Ok(())
                }
            }
        });
        let update = match result {
            Ok(()) => ProjectionUpdate::Applied(envelopes),
            Err(_) => ProjectionUpdate::Failed,
        };
        fence.record_projection(run_id, update);
        result
    })
}
