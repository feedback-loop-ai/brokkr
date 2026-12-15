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
//! When sharing is not proven (another schema, role, server, or cloned
//! cluster), the event write runs on the event-log connection fenced by an
//! epoch row in `brokkr_fence_epochs` (see [`crate::fence_epochs`]).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use brokkr_core::envelope::ChainError;
use brokkr_store::StoreError;

use crate::error::PgError;
use crate::fence_epochs::{bump_fence_epochs, route_epoch_subjects};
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

/// Prove live that two distinct open PostgreSQL connections are attached to
/// the exact same live server and database advisory-lock namespace.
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

struct ActiveFenceTx {
    run_id: String,
    routes: BTreeSet<(String, String)>,
    coord_identity: Arc<PgHandleIdentity>,
    tx: PgClient,
    poisoned: bool,
    prepared_epochs: BTreeMap<u64, BTreeMap<String, i64>>,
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
                coord_identity,
                tx,
                poisoned: false,
                prepared_epochs: BTreeMap::new(),
            });
        });
        Self { slot }
    }

    /// Consume the guard after the fenced callback finishes. If any shared
    /// write inside the fence refused and poisoned the fence, refuse `COMMIT`
    /// even when the callback swallowed the error and returned `Ok`.
    pub(crate) fn finish<T>(self, outcome: Result<T, StoreError>) -> Result<T, StoreError> {
        let poisoned = ACTIVE_FENCE_TXS.with(|fences| {
            fences
                .borrow()
                .last()
                .expect("active fence present on finish")
                .poisoned
        });
        drop(self);
        if outcome.is_ok() && poisoned {
            return Err(PgError::TransactionAborted.into_store_error());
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

/// Select the active fence matching `run_id` (and covering `required_routes`
/// when nested fences exist for the same run). Never selects a fence owned by
/// another run.
fn find_active_tx_index(
    fences: &[ActiveFenceTx],
    run_id: &str,
    required_routes: &BTreeSet<(&str, &str)>,
) -> Option<usize> {
    if !required_routes.is_empty() {
        if let Some(idx) = fences.iter().rposition(|fence| {
            fence.run_id == run_id
                && required_routes
                    .iter()
                    .all(|&(p, r)| fence.routes.iter().any(|(fp, fr)| fp == p && fr == r))
        }) {
            return Some(idx);
        }
    }
    fences.iter().rposition(|fence| fence.run_id == run_id)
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

/// Prepare `identity`'s event log immediately after an active route fence on
/// this thread has acquired its coordination locks and before the callback
/// acts:
/// - If sharing the fencing transaction is proven live, nothing extra is
///   needed.
/// - Otherwise (split schema, role, server, or cloned cluster), bump the
///   route's epoch rows in this event log's `brokkr_fence_epochs`, verify the
///   coordination fence is still alive, and record the expected epochs on the
///   active fence.
pub(crate) fn prepare_route_fence_for_handle(
    client: &Mutex<PgClient>,
    identity: &PgHandleIdentity,
    run_id: &str,
    routes: &[(&str, &str)],
) -> Result<(), StoreError> {
    let required: BTreeSet<(&str, &str)> = routes.iter().copied().collect();
    ACTIVE_FENCE_TXS.with(|fences| {
        let mut guard = fences.borrow_mut();
        let Some(idx) = find_active_tx_index(&guard, run_id, &required) else {
            return Ok(());
        };
        if resolve_fence_sharing(client, identity, &mut guard[idx])? {
            return Ok(());
        }
        let subjects = route_epoch_subjects(routes);
        let epochs = bump_fence_epochs(&mut crate::lock_client(client), &subjects)?;
        guard[idx]
            .tx
            .query(PING_FENCE_SQL, &[])
            .map_err(PgError::into_store_error)?;
        guard[idx]
            .prepared_epochs
            .insert(identity.handle_id, epochs);
        Ok(())
    })
}

/// Whether `identity` is currently executing appends for `run_id` inside an
/// uncommitted shared fencing transaction on this thread.
pub(crate) fn in_shared_fence_tx_for_handle(identity: &PgHandleIdentity, run_id: &str) -> bool {
    let empty = BTreeSet::new();
    ACTIVE_FENCE_TXS.with(|fences| {
        let guard = fences.borrow();
        let Some(idx) = find_active_tx_index(&guard, run_id, &empty) else {
            return false;
        };
        identity.cached_shared_with(&guard[idx].coord_identity) == Some(true)
    })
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
            Self::OnProjectionWriteErr => !matches!(
                err,
                StoreError::Chain(ChainError::SeqGap { .. }) | StoreError::DivergentEventLog { .. }
            ),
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

pub(crate) enum FenceDispatch<T> {
    NoFence,
    Handled(Result<T, StoreError>),
    Split {
        expected_epochs: Option<BTreeMap<String, i64>>,
    },
}

/// Dispatch `f` against the active fencing transaction for `call.run_id` when
/// sharing is proven live; otherwise signal whether no fence is active or a
/// split-topology fence is active (with any prepared epoch tokens).
pub(crate) fn try_with_active_tx<T>(
    call: &FenceCall<'_>,
    f: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
) -> FenceDispatch<T> {
    ACTIVE_FENCE_TXS.with(|fences| {
        let mut guard = fences.borrow_mut();
        let Some(idx) = find_active_tx_index(&guard, call.run_id, call.routes) else {
            return FenceDispatch::NoFence;
        };
        if matches!(call.poison, PoisonPolicy::OnProjectionWriteErr)
            && !guard[idx].prepared_epochs.is_empty()
        {
            return FenceDispatch::NoFence;
        }
        let shared = match resolve_fence_sharing(call.client, call.identity, &mut guard[idx]) {
            Ok(shared) => shared,
            Err(err) => {
                guard[idx].poisoned = true;
                return FenceDispatch::Handled(Err(err));
            }
        };
        if !shared {
            let expected_epochs = guard[idx]
                .prepared_epochs
                .get(&call.identity.handle_id)
                .cloned();
            return FenceDispatch::Split { expected_epochs };
        }
        if guard[idx].poisoned {
            return FenceDispatch::Handled(Err(PgError::TransactionAborted.into_store_error()));
        }
        let res = f(&mut guard[idx].tx);
        if let Err(ref err) = res {
            if call.poison.should_poison(err) {
                guard[idx].poisoned = true;
            }
        }
        FenceDispatch::Handled(res)
    })
}
