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

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use brokkr_core::envelope::{ChainError, EventEnvelope};
use brokkr_store::ports::{LockProofLost, PortStoreIdentity};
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

/// Per-handle identity carrying its owning [`crate::PgStore`] instance id (or
/// `None` for standalone port handles), its connect-time live-server group
/// token (shared only when proved live), and its session context.
pub(crate) struct PgHandleIdentity {
    pub(crate) store_id: Option<Uuid>,
    pub(crate) live_group: u64,
    pub(crate) session: PgSessionContext,
}

impl PgHandleIdentity {
    pub(crate) fn standalone(session: PgSessionContext) -> Arc<Self> {
        let live_group = NEXT_LIVE_GROUP.fetch_add(1, Ordering::Relaxed);
        Arc::new(Self {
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
            store_id: Some(store_id),
            live_group,
            session,
        })
    }

    pub(crate) fn is_shared_with(&self, other: &Self) -> bool {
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
    let key = nonce.to_string();
    let param = [Some(key.as_str())];
    if !query_bool(client_a, TRY_ADVISORY_LOCK_SQL, &param)? {
        return Ok(false);
    }
    let b_acquired = query_bool(client_b, TRY_ADVISORY_LOCK_SQL, &param);
    let unlock_a = query_bool(client_a, ADVISORY_UNLOCK_SQL, &param);
    let b_acquired = b_acquired?;
    unlock_a?;
    if b_acquired {
        query_bool(client_b, ADVISORY_UNLOCK_SQL, &param)?;
        return Ok(false);
    }
    let confirmed = query_bool(client_b, TRY_ADVISORY_LOCK_SQL, &param)?;
    if confirmed {
        query_bool(client_b, ADVISORY_UNLOCK_SQL, &param)?;
    }
    Ok(confirmed)
}

fn verify_existing_event_log_binding(
    row: &PgRow,
    event_log: &mut PgClient,
    event_session: &PgSessionContext,
    same_server_flag: i64,
) -> Result<(), PgError> {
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
    let present = event_log.query(SELECT_EVENT_LOG_BINDING_SQL, &[Some(bound_token)])?;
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
    coordination.in_transaction(
        |tx| {
            tx.query(ACQUIRE_BINDING_LOCK_SQL, &[Some(lock_key.as_str())])?;
            let existing = tx.query(SELECT_COORD_BINDING_SQL, &[])?;
            if let Some(row) = existing.rows.first() {
                return verify_existing_event_log_binding(
                    row,
                    event_log,
                    event_session,
                    same_server_flag,
                );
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
            Ok(())
        },
        |err| err,
    )
}

/// Projection apply deferred until the shared event transaction commits, so a
/// projection on another role or server never publishes uncommitted events.
pub(crate) struct DeferredProjection {
    pub(crate) client: Arc<Mutex<PgClient>>,
    pub(crate) run_id: String,
    pub(crate) manifest: Option<Value>,
    pub(crate) envelopes: Vec<EventEnvelope>,
}

struct ActiveFenceTx {
    run_id: String,
    store_id: Uuid,
    routes: BTreeSet<(String, String)>,
    clear_at: i64,
    coord_identity: Arc<PgHandleIdentity>,
    tx: PgClient,
    poisoned: bool,
    expected_epochs: BTreeMap<String, ExpectedRouteEpoch>,
    shared_event_written: bool,
    split_event_committed: bool,
    deferred_projections: Vec<DeferredProjection>,
}

thread_local! {
    static ACTIVE_FENCE_TX: RefCell<Option<ActiveFenceTx>> = const { RefCell::new(None) };
}

/// Whether the current thread already holds an active PostgreSQL route fence.
pub(crate) fn has_active_fence_on_thread() -> bool {
    ACTIVE_FENCE_TX.with(|slot| slot.borrow().is_some())
}

pub(crate) struct ActiveFenceTxGuard<'a> {
    slot: &'a mut PgClient,
}

impl<'a> ActiveFenceTxGuard<'a> {
    pub(crate) fn enter(
        run_id: &str,
        store_id: Uuid,
        routes: &BTreeSet<(&str, &str)>,
        clear_at: i64,
        coord_identity: Arc<PgHandleIdentity>,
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
                tx,
                poisoned: false,
                expected_epochs,
                shared_event_written: false,
                split_event_committed: false,
                deferred_projections: Vec::new(),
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
        deferred_out: &mut Vec<DeferredProjection>,
        split_committed_out: &mut Option<EventEnvelope>,
    ) -> Result<EventEnvelope, StoreError> {
        let (poisoned, split_only) = ACTIVE_FENCE_TX.with(|active| {
            let mut guard = active.borrow_mut();
            let fence = guard.as_mut().expect("active fence present on finish");
            let poisoned = fence.poisoned;
            let split_only = fence.split_event_committed && !fence.shared_event_written;
            if outcome.is_ok() && !poisoned {
                *deferred_out = std::mem::take(&mut fence.deferred_projections);
            }
            (poisoned, split_only)
        });
        drop(self);
        if outcome.is_ok() && poisoned {
            return Err(PgError::TransactionAborted.into_store_error());
        }
        if let Ok(ref env) = outcome {
            if split_only {
                *split_committed_out = Some(env.clone());
            }
        }
        outcome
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
    poison: PoisonPolicy,
    f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    if fence.poisoned {
        return Err(PgError::TransactionAborted.into_store_error());
    }
    let res = f(&mut fence.tx);
    match &res {
        Ok(_) if matches!(poison, PoisonPolicy::OnAnyErr) => fence.shared_event_written = true,
        Err(err) if poison.should_poison(err) => fence.poisoned = true,
        _ => {}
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
        if identity.store_id != Some(fence.store_id) {
            fence.poisoned = true;
            return Err(TopologyRefusal::MixedStoreHandles.into());
        }
        if fence.poisoned {
            return Err(PgError::TransactionAborted.into_store_error());
        }
        Ok(())
    })
}

/// Whether `identity` is currently executing appends for `run_id` inside an
/// uncommitted shared fencing transaction on this thread.
pub(crate) fn in_shared_fence_tx_for_handle(identity: &PgHandleIdentity, run_id: &str) -> bool {
    ACTIVE_FENCE_TX.with(|active| {
        active.borrow().as_ref().is_some_and(|fence| {
            fence.run_id == run_id
                && !fence.split_event_committed
                && identity.is_shared_with(&fence.coord_identity)
        })
    })
}

/// Poison the active shared fencing transaction for `run_id` so `COMMIT`
/// refuses even if the callback catches a rolled-back error.
pub(crate) fn poison_shared_fence_for_handle(identity: &PgHandleIdentity, run_id: &str) {
    ACTIVE_FENCE_TX.with(|active| {
        if let Some(fence) = active.borrow_mut().as_mut() {
            if fence.run_id == run_id && identity.is_shared_with(&fence.coord_identity) {
                fence.poisoned = true;
            }
        }
    });
}

/// Advance the active fence's expected route epochs after the fence's own wait
/// append bumped them, so a subsequent append in the same callback accepts the
/// fence's own bump rather than mistaking it for peer proof loss.
pub(crate) fn advance_active_expected_epochs(
    run_id: &str,
    bumped: &BTreeMap<String, FenceEpochState>,
) {
    ACTIVE_FENCE_TX.with(|active| {
        let mut guard = active.borrow_mut();
        let fence = guard
            .as_mut()
            .expect("active fence present after fenced append");
        debug_assert_eq!(fence.run_id, run_id);
        for (subject, state) in bumped {
            fence
                .expected_epochs
                .get_mut(subject)
                .expect("covered fenced route present in expected_epochs")
                .epoch = state.epoch;
        }
    });
}

/// Record that a split-topology event append durably committed for `run_id`
/// during the active fence.
pub(crate) fn mark_split_event_committed(run_id: &str) {
    ACTIVE_FENCE_TX.with(|active| {
        if let Some(fence) = active.borrow_mut().as_mut() {
            if fence.run_id == run_id {
                fence.split_event_committed = true;
            }
        }
    });
}

#[derive(Clone, Copy)]
pub(crate) enum PoisonPolicy {
    Never,
    OnAnyErr,
    OnProjectionWriteErr,
}

impl PoisonPolicy {
    fn should_poison(&self, err: &StoreError) -> bool {
        match self {
            Self::Never => false,
            Self::OnAnyErr => true,
            // Only intermediate SeqGap catchup is exempt while retrying;
            // DivergentEventLog and every other error poison immediately.
            Self::OnProjectionWriteErr => {
                !matches!(err, StoreError::Chain(ChainError::SeqGap { .. }))
            }
        }
    }
}

pub(crate) struct FenceCall<'a> {
    pub(crate) identity: &'a PgHandleIdentity,
    pub(crate) run_id: &'a str,
    pub(crate) routes: &'a BTreeSet<(&'a str, &'a str)>,
    pub(crate) poison: PoisonPolicy,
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
    let is_write = matches!(call.poison, PoisonPolicy::OnAnyErr);
    ACTIVE_FENCE_TX.with(|active| {
        let mut guard = active.borrow_mut();
        let Some(fence) = guard.as_mut().filter(|f| f.run_id == call.run_id) else {
            return FenceDispatch::NoFence;
        };
        if call.identity.store_id != Some(fence.store_id) {
            if !is_write {
                return FenceDispatch::NoFence;
            }
            fence.poisoned = true;
            return FenceDispatch::Handled(Err(TopologyRefusal::MixedStoreHandles.into()));
        }
        if is_write && !routes_covered(fence, call.routes) {
            return FenceDispatch::Handled(Err(LockProofLost.into()));
        }
        if !call.identity.is_shared_with(&fence.coord_identity) {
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
            let expected = fence.expected_epochs.clone();
            let clear_at = fence.clear_at;
            let run_id = fence.run_id.clone();
            return FenceDispatch::Handled(run_in_shared_tx(fence, call.poison, |tx| {
                require_shared_fence_epochs_clear_tx(tx, &run_id, clear_at, &expected)?;
                f(tx)
            }));
        }
        FenceDispatch::Handled(run_in_shared_tx(fence, call.poison, f))
    })
}

/// Dispatch a projection apply against an active fence for `run_id`:
/// - Returns `Ok(false)` when no shared uncommitted event is in-flight so the
///   caller applies directly on `client` (normal or split-committed path).
/// - Refuses projections belonging to another store with
///   [`TopologyRefusal::MixedStoreHandles`], poisoning the shared fence.
/// - Runs inside the shared fencing transaction when proven shared.
/// - Defers until after `COMMIT` when an uncommitted shared event exists on the
///   same store but the projection handle is on another schema, role, or server.
pub(crate) fn try_projection_with_active_tx(
    client: &Arc<Mutex<PgClient>>,
    identity: &PgHandleIdentity,
    run_id: &str,
    manifest: Option<&Value>,
    envelopes: &[EventEnvelope],
    f: impl FnOnce(&mut PgClient) -> Result<(), StoreError>,
) -> Result<bool, StoreError> {
    ACTIVE_FENCE_TX.with(|active| {
        let mut guard = active.borrow_mut();
        let Some(fence) = guard.as_mut().filter(|f| f.run_id == run_id) else {
            return Ok(false);
        };
        if identity.store_id != Some(fence.store_id) {
            fence.poisoned = true;
            return Err(TopologyRefusal::MixedStoreHandles.into());
        }
        if !fence.shared_event_written {
            return Ok(false);
        }
        if !identity.is_shared_with(&fence.coord_identity) {
            fence.deferred_projections.push(DeferredProjection {
                client: Arc::clone(client),
                run_id: run_id.to_string(),
                manifest: manifest.cloned(),
                envelopes: envelopes.to_vec(),
            });
            return Ok(true);
        }
        run_in_shared_tx(fence, PoisonPolicy::OnProjectionWriteErr, f).map(|()| true)
    })
}
