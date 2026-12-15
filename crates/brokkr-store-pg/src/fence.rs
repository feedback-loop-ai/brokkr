//! Active PostgreSQL route-fence transaction sharing and live session-context
//! proofs (`#1463`).
//!
//! Sharing a fencing transaction is sound only when the event or projection
//! handle is proven to reach the exact same live PostgreSQL server, database,
//! schema, and role as the coordination fence. Static cluster/database
//! identifiers survive `pg_basebackup`, promotion, and restore, and addresses
//! can route across servers, so co-location is proved live via a random
//! session advisory-lock cross-check (`pg_try_advisory_lock` /
//! `pg_advisory_unlock`) plus matching `(current_database(), current_schema(),
//! current_user)`. Neither query requires privileges beyond normal login.
//!
//! Every route-lock acquisition bumps the route's epoch row in
//! `brokkr_fence_epochs` (see [`crate::fence_epochs`]) so any stale split
//! predecessor's `FOR SHARE` check refuses once any successor holds the route.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use brokkr_core::envelope::{ChainError, EventEnvelope};
use brokkr_store::ports::LockProofLost;
use brokkr_store::StoreError;
use serde_json::Value;

use crate::error::PgError;
use crate::fence_epochs::{
    bump_fence_epochs_with_state, check_epoch_states_clear, route_epoch_subject,
    route_epoch_subjects,
};
use crate::wire::{PgClient, PgRow};

pub(crate) const SELECT_SESSION_CONTEXT_SQL: &str =
    "SELECT current_database(), current_schema(), current_user";
const TRY_ADVISORY_LOCK_SQL: &str = "SELECT pg_try_advisory_lock($1::bigint)";
const ADVISORY_UNLOCK_SQL: &str = "SELECT pg_advisory_unlock($1::bigint)";
const PING_FENCE_SQL: &str = "SELECT 1 AS brokkr_fence_alive";

static NEXT_HANDLE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_LIVE_GROUP: AtomicU64 = AtomicU64::new(1);

/// Server-reported session context of one live PostgreSQL connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PgSessionContext {
    pub(crate) database: String,
    pub(crate) schema: String,
    pub(crate) user: String,
}

/// Per-handle identity carrying its own connection's session context, a
/// connect-time live-server group token (shared only when proved live), and a
/// cache of live cross-checks against separately constructed peer handles.
pub(crate) struct PgHandleIdentity {
    pub(crate) handle_id: u64,
    pub(crate) live_group: u64,
    pub(crate) session: PgSessionContext,
    proven_peers: Mutex<BTreeMap<u64, bool>>,
}

impl PgHandleIdentity {
    pub(crate) fn new(session: PgSessionContext) -> Arc<Self> {
        let live_group = NEXT_LIVE_GROUP.fetch_add(1, Ordering::Relaxed);
        Self::in_group(live_group, session)
    }

    pub(crate) fn in_group(live_group: u64, session: PgSessionContext) -> Arc<Self> {
        Arc::new(Self {
            handle_id: NEXT_HANDLE_ID.fetch_add(1, Ordering::Relaxed),
            live_group,
            session,
            proven_peers: Mutex::new(BTreeMap::new()),
        })
    }

    pub(crate) fn cached_shared_with(&self, other: &Self) -> Option<bool> {
        if self.session != other.session {
            return Some(false);
        }
        if self.live_group == other.live_group {
            return Some(true);
        }
        self.proven_peers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&other.handle_id)
            .copied()
    }

    pub(crate) fn record_peer_proof(&self, other_handle_id: u64, shared: bool) {
        self.proven_peers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(other_handle_id, shared);
    }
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

fn query_bool(client: &mut PgClient, sql: &str, params: &[Option<&str>]) -> Result<bool, PgError> {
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
    peer: &mut PgClient,
    peer_session: PgSessionContext,
    coord: &mut PgClient,
    coord_id: &PgHandleIdentity,
) -> Result<(Arc<PgHandleIdentity>, bool), PgError> {
    if peer_session == coord_id.session && prove_same_live_server(peer, coord)? {
        return Ok((
            PgHandleIdentity::in_group(coord_id.live_group, peer_session),
            true,
        ));
    }
    let separate = PgHandleIdentity::new(peer_session);
    separate.record_peer_proof(coord_id.handle_id, false);
    Ok((separate, false))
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
    routes: BTreeSet<(String, String)>,
    clear_at: i64,
    coord_identity: Arc<PgHandleIdentity>,
    tx: PgClient,
    poisoned: bool,
    prepared_epochs: BTreeMap<u64, BTreeMap<String, i64>>,
    shared_event_written: bool,
    split_event_committed: bool,
    deferred_projections: Vec<DeferredProjection>,
}

thread_local! {
    static ACTIVE_FENCE_TXS: RefCell<Vec<ActiveFenceTx>> = const { RefCell::new(Vec::new()) };
}

pub(crate) struct ActiveFenceTxGuard<'a> {
    slot: &'a mut PgClient,
}

impl<'a> ActiveFenceTxGuard<'a> {
    pub(crate) fn enter(
        run_id: &str,
        routes: &BTreeSet<(&str, &str)>,
        clear_at: i64,
        coord_identity: Arc<PgHandleIdentity>,
        slot: &'a mut PgClient,
    ) -> Self {
        let tx = std::mem::replace(slot, PgClient::closed_placeholder());
        let owned_routes = routes
            .iter()
            .map(|&(p, r)| (p.to_string(), r.to_string()))
            .collect();
        ACTIVE_FENCE_TXS.with(|fences| {
            fences.borrow_mut().push(ActiveFenceTx {
                run_id: run_id.to_string(),
                routes: owned_routes,
                clear_at,
                coord_identity,
                tx,
                poisoned: false,
                prepared_epochs: BTreeMap::new(),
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
        let (poisoned, split_only) = ACTIVE_FENCE_TXS.with(|fences| {
            let mut guard = fences.borrow_mut();
            let top = guard.last_mut().expect("active fence present on finish");
            let poisoned = top.poisoned;
            let split_only = top.split_event_committed && !top.shared_event_written;
            if outcome.is_ok() && !poisoned {
                *deferred_out = std::mem::take(&mut top.deferred_projections);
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
        let active = ACTIVE_FENCE_TXS.with(|fences| {
            fences
                .borrow_mut()
                .pop()
                .expect("active fence transaction balanced on drop")
        });
        *self.slot = active.tx;
    }
}

enum FenceSelection {
    NoFence,
    Uncovered {
        single_shared_candidate: Option<usize>,
    },
    Covered(Vec<usize>),
}

/// Select the active fences for `run_id` covering `required_routes`.
/// Never falls back to an unrelated fence when any route in `required_routes`
/// is not covered by an active fence for `run_id`.
fn select_covering_fences(
    fences: &[ActiveFenceTx],
    run_id: &str,
    required_routes: &BTreeSet<(&str, &str)>,
    all_for_empty: bool,
) -> FenceSelection {
    let run_indices: Vec<usize> = fences
        .iter()
        .enumerate()
        .filter_map(|(i, f)| (f.run_id == run_id).then_some(i))
        .collect();
    if run_indices.is_empty() {
        return FenceSelection::NoFence;
    }
    if required_routes.is_empty() {
        return if all_for_empty {
            FenceSelection::Covered(run_indices)
        } else {
            FenceSelection::Covered(vec![*run_indices.last().expect("non-empty")])
        };
    }
    let mut covering = BTreeSet::new();
    let mut uncovered = false;
    for &(p, r) in required_routes {
        if let Some(&idx) = run_indices
            .iter()
            .rev()
            .find(|&&i| fences[i].routes.iter().any(|(fp, fr)| fp == p && fr == r))
        {
            covering.insert(idx);
        } else {
            uncovered = true;
        }
    }
    if uncovered {
        let single_shared_candidate =
            (run_indices.len() == 1 && covering.is_empty()).then_some(run_indices[0]);
        return FenceSelection::Uncovered {
            single_shared_candidate,
        };
    }
    FenceSelection::Covered(covering.into_iter().collect())
}

fn resolve_fence_sharing(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    fence: &mut ActiveFenceTx,
) -> Result<bool, StoreError> {
    if let Some(shared) = identity.cached_shared_with(&fence.coord_identity) {
        return Ok(shared);
    }
    let mut handle_client = crate::lock_client(client);
    let shared = prove_same_live_server(&mut handle_client, &mut fence.tx)
        .map_err(PgError::into_store_error)?;
    identity.record_peer_proof(fence.coord_identity.handle_id, shared);
    Ok(shared)
}

fn prepare_fence_entry(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    fence: &mut ActiveFenceTx,
) -> Result<(), StoreError> {
    if fence.prepared_epochs.contains_key(&identity.handle_id) {
        return Ok(());
    }
    // Verify coordination fence is alive before bumping so a dead standalone
    // fence never bumps epochs.
    fence
        .tx
        .query(PING_FENCE_SQL, &[])
        .map_err(PgError::into_store_error)?;
    resolve_fence_sharing(client, identity, fence)?;
    let routes_vec: Vec<(&str, &str)> = fence
        .routes
        .iter()
        .map(|(p, r)| (p.as_str(), r.as_str()))
        .collect();
    let subjects = route_epoch_subjects(&routes_vec);
    let states = bump_fence_epochs_with_state(&mut crate::lock_client(client), &subjects)?;
    check_epoch_states_clear(&fence.run_id, fence.clear_at, &routes_vec, &states)?;
    fence
        .tx
        .query(PING_FENCE_SQL, &[])
        .map_err(PgError::into_store_error)?;
    let epochs = states.into_iter().map(|(k, v)| (k, v.epoch)).collect();
    fence.prepared_epochs.insert(identity.handle_id, epochs);
    Ok(())
}

/// Prepare `identity`'s event log immediately after an active route fence on
/// this thread has acquired its coordination locks and before the callback
/// acts. Bumps `brokkr_fence_epochs` once per acquisition for both shared and
/// split topologies and verifies no uncommitted non-colocated wait cools any
/// fenced route.
pub(crate) fn prepare_route_fence_for_handle(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    run_id: &str,
    routes: &[(&str, &str)],
) -> Result<(), StoreError> {
    let required: BTreeSet<(&str, &str)> = routes.iter().copied().collect();
    ACTIVE_FENCE_TXS.with(|fences| {
        let mut guard = fences.borrow_mut();
        let FenceSelection::Covered(indices) =
            select_covering_fences(&guard, run_id, &required, false)
        else {
            return Ok(());
        };
        for idx in indices {
            prepare_fence_entry(client, identity, &mut guard[idx])?;
        }
        Ok(())
    })
}

/// Whether `identity` is currently executing appends for `run_id` inside an
/// uncommitted shared fencing transaction on this thread.
pub(crate) fn in_shared_fence_tx_for_handle(identity: &PgHandleIdentity, run_id: &str) -> bool {
    let empty = BTreeSet::new();
    ACTIVE_FENCE_TXS.with(|fences| {
        let guard = fences.borrow();
        let FenceSelection::Covered(indices) =
            select_covering_fences(&guard, run_id, &empty, false)
        else {
            return false;
        };
        let idx = *indices.last().expect("non-empty");
        identity.cached_shared_with(&guard[idx].coord_identity) == Some(true)
    })
}

/// Poison the active shared fencing transaction(s) for `run_id` so `COMMIT`
/// refuses even if the callback catches a rolled-back error.
pub(crate) fn poison_shared_fence_for_handle(identity: &PgHandleIdentity, run_id: &str) {
    ACTIVE_FENCE_TXS.with(|fences| {
        let mut guard = fences.borrow_mut();
        for fence in guard.iter_mut().rev() {
            if fence.run_id == run_id
                && identity.cached_shared_with(&fence.coord_identity) == Some(true)
            {
                fence.poisoned = true;
            }
        }
    });
}

/// Record that a split-topology event append durably committed for `run_id`
/// during the active fence.
pub(crate) fn mark_split_event_committed(run_id: &str) {
    ACTIVE_FENCE_TXS.with(|fences| {
        let mut guard = fences.borrow_mut();
        for fence in guard.iter_mut().rev() {
            if fence.run_id == run_id {
                fence.split_event_committed = true;
            }
        }
    });
}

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
    pub(crate) client: &'a Mutex<PgClient>,
    pub(crate) identity: &'a PgHandleIdentity,
    pub(crate) run_id: &'a str,
    pub(crate) routes: &'a BTreeSet<(&'a str, &'a str)>,
    pub(crate) poison: PoisonPolicy,
}

pub(crate) struct SplitFenceCheck {
    pub(crate) expected_epochs: BTreeMap<String, i64>,
    pub(crate) clear_at: i64,
    pub(crate) subject_routes: BTreeMap<String, (String, String)>,
    pub(crate) same_advisory_ns: bool,
}

pub(crate) enum FenceDispatch<T> {
    NoFence,
    Handled(Result<T, StoreError>),
    Split(SplitFenceCheck),
}

fn collect_split_check(
    guard: &mut [ActiveFenceTx],
    indices: &[usize],
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
) -> Result<SplitFenceCheck, StoreError> {
    let mut expected_epochs = BTreeMap::new();
    let mut subject_routes = BTreeMap::new();
    let mut clear_at = i64::MIN;
    let mut same_advisory_ns = false;
    for &idx in indices {
        prepare_fence_entry(client, identity, &mut guard[idx])?;
        if identity.session != guard[idx].coord_identity.session {
            same_advisory_ns = true;
        }
        if let Some(epochs) = guard[idx].prepared_epochs.get(&identity.handle_id) {
            for (subj, &ep) in epochs {
                expected_epochs.insert(subj.clone(), ep);
            }
        }
        for (p, r) in &guard[idx].routes {
            subject_routes.insert(route_epoch_subject(p, r), (p.clone(), r.clone()));
        }
        if guard[idx].clear_at > clear_at {
            clear_at = guard[idx].clear_at;
        }
    }
    Ok(SplitFenceCheck {
        expected_epochs,
        clear_at,
        subject_routes,
        same_advisory_ns,
    })
}

fn dispatch_single_fence<T>(
    fence: &mut ActiveFenceTx,
    call: &FenceCall<'_>,
    f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> FenceDispatch<T> {
    let is_write = matches!(call.poison, PoisonPolicy::OnAnyErr);
    let shared = match resolve_fence_sharing(call.client, call.identity, fence) {
        Ok(shared) => shared,
        Err(err) => {
            fence.poisoned = true;
            return FenceDispatch::Handled(Err(err));
        }
    };
    if !shared {
        if !is_write {
            return FenceDispatch::NoFence;
        }
        let check = match collect_split_check(
            std::slice::from_mut(fence),
            &[0],
            call.client,
            call.identity,
        ) {
            Ok(check) => check,
            Err(err) => return FenceDispatch::Handled(Err(err)),
        };
        return FenceDispatch::Split(check);
    }
    if fence.poisoned {
        return FenceDispatch::Handled(Err(PgError::TransactionAborted.into_store_error()));
    }
    let res = f(&mut fence.tx);
    match &res {
        Ok(_) if is_write => fence.shared_event_written = true,
        Err(err) if call.poison.should_poison(err) => fence.poisoned = true,
        _ => {}
    }
    FenceDispatch::Handled(res)
}

fn dispatch_multi_fences<T>(
    guard: &mut [ActiveFenceTx],
    indices: &[usize],
    call: &FenceCall<'_>,
) -> FenceDispatch<T> {
    if indices.iter().any(|&i| guard[i].poisoned) {
        return FenceDispatch::Handled(Err(PgError::TransactionAborted.into_store_error()));
    }
    match collect_split_check(guard, indices, call.client, call.identity) {
        Ok(check) => FenceDispatch::Split(check),
        Err(err) => FenceDispatch::Handled(Err(err)),
    }
}

/// Dispatch `f` against the active fencing transaction(s) for `call.run_id`
/// covering `call.routes`.
pub(crate) fn try_with_active_tx<T>(
    call: &FenceCall<'_>,
    f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> FenceDispatch<T> {
    let is_write = matches!(call.poison, PoisonPolicy::OnAnyErr);
    ACTIVE_FENCE_TXS.with(|fences| {
        let mut guard = fences.borrow_mut();
        match select_covering_fences(&guard, call.run_id, call.routes, is_write) {
            FenceSelection::NoFence => FenceDispatch::NoFence,
            FenceSelection::Uncovered {
                single_shared_candidate: Some(idx),
            } => match resolve_fence_sharing(call.client, call.identity, &mut guard[idx]) {
                Ok(true) => dispatch_single_fence(&mut guard[idx], call, f),
                Ok(false) => FenceDispatch::Handled(Err(LockProofLost.into())),
                Err(err) => {
                    guard[idx].poisoned = true;
                    FenceDispatch::Handled(Err(err))
                }
            },
            FenceSelection::Uncovered {
                single_shared_candidate: None,
            } => FenceDispatch::Handled(Err(LockProofLost.into())),
            FenceSelection::Covered(indices) if indices.len() == 1 => {
                dispatch_single_fence(&mut guard[indices[0]], call, f)
            }
            FenceSelection::Covered(indices) => dispatch_multi_fences(&mut guard, &indices, call),
        }
    })
}

/// Dispatch a projection apply against an active fence for `run_id`:
/// - Returns `Ok(false)` when no shared uncommitted event is in-flight so the
///   caller applies directly on `client` (normal or split-committed path).
/// - Runs inside the shared fencing transaction when proven shared.
/// - Defers until after `COMMIT` when an uncommitted shared event exists but
///   the projection handle is on another role or server.
pub(crate) fn try_projection_with_active_tx(
    client: &Arc<Mutex<PgClient>>,
    identity: &PgHandleIdentity,
    run_id: &str,
    manifest: Option<&Value>,
    envelopes: &[EventEnvelope],
    f: impl FnOnce(&mut PgClient) -> Result<(), StoreError>,
) -> Result<bool, StoreError> {
    let empty = BTreeSet::new();
    ACTIVE_FENCE_TXS.with(|fences| {
        let mut guard = fences.borrow_mut();
        let FenceSelection::Covered(indices) =
            select_covering_fences(&guard, run_id, &empty, false)
        else {
            return Ok(false);
        };
        let fence = &mut guard[*indices.last().expect("non-empty")];
        if !fence.shared_event_written {
            return Ok(false);
        }
        let shared = match resolve_fence_sharing(client, identity, fence) {
            Ok(shared) => shared,
            Err(err) => {
                fence.poisoned = true;
                return Err(err);
            }
        };
        if !shared {
            fence.deferred_projections.push(DeferredProjection {
                client: Arc::clone(client),
                run_id: run_id.to_string(),
                manifest: manifest.cloned(),
                envelopes: envelopes.to_vec(),
            });
            return Ok(true);
        }
        if fence.poisoned {
            return Err(PgError::TransactionAborted.into_store_error());
        }
        let res = f(&mut fence.tx);
        if let Err(ref err) = res {
            if PoisonPolicy::OnProjectionWriteErr.should_poison(err) {
                fence.poisoned = true;
            }
        }
        res.map(|()| true)
    })
}

/// Bump event-log route epochs when `colocated` is false (a split cooldown
/// writer updated another schema/server's `brokkr_fence_epochs`).
pub(crate) fn bump_split_route_epochs(
    client: &Mutex<PgClient>,
    colocated: bool,
    routes: &[(&str, &str)],
) -> Result<(), StoreError> {
    if colocated || routes.is_empty() {
        return Ok(());
    }
    let subjects = route_epoch_subjects(routes);
    crate::fence_epochs::bump_fence_epochs(&mut crate::lock_client(client), &subjects).map(drop)
}
