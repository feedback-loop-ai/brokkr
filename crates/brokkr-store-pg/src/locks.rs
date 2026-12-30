//! PostgreSQL session and transaction advisory locks for per-run drivers,
//! per-store dispatchers, and route-cooldown fencing (`#1455` Slice 2B).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use brokkr_store::ports::{
    CoordinationStore, EventLog, PortLock, PortLockOutcome, ProjectionStore, SessionPorts,
};
use brokkr_store::StoreError;
use sha2::{Digest, Sha256};

use crate::config::PgConfig;
use crate::error::PgError;
use crate::fence;
use crate::wire::{PgClient, PgRow, QueryResult};

const TRY_ADVISORY_LOCK_SQL: &str = "SELECT pg_try_advisory_lock($1::bigint)";
const ADVISORY_UNLOCK_SQL: &str = "SELECT pg_advisory_unlock($1::bigint)";
const ADVISORY_XACT_LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1::bigint)";
const TRY_ADVISORY_XACT_LOCK_SQL: &str = "SELECT pg_try_advisory_xact_lock($1::bigint)";
pub(crate) const CHECK_ADVISORY_LOCK_SQL: &str = "SELECT EXISTS (SELECT 1 FROM pg_locks     WHERE locktype = 'advisory' AND pid = pg_backend_pid()     AND ((classid::bigint << 32) | objid::bigint) = $1::bigint     AND objsubid = 1 AND granted)";

pub(crate) const CHECK_PEER_LOCK_SQL: &str = "SELECT EXISTS (SELECT 1 FROM pg_locks
    WHERE locktype = 'advisory' AND pid = $2::integer
    AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
    AND ((classid::bigint << 32) | objid::bigint) = $1::bigint AND objsubid = 1 AND granted)";

pub(crate) const BUMP_LOCK_FENCE_SQL: &str = "INSERT INTO brokkr_lock_fences (lock_key, epoch)
    VALUES ($1::bigint, 1)
    ON CONFLICT (lock_key) DO UPDATE SET epoch = brokkr_lock_fences.epoch + 1
    RETURNING epoch";

pub(crate) const CHECK_PEER_FENCE_SQL: &str =
    "SELECT epoch FROM brokkr_lock_fences WHERE lock_key = $1::bigint FOR SHARE";

pub(crate) fn pg_bool(res: &QueryResult) -> bool {
    first_row_bool(&res.rows)
}

/// Derive a deterministic 64-bit PostgreSQL advisory lock key scoped by
/// `namespace` and `subject`.
pub fn advisory_key(namespace: &str, subject: &str) -> i64 {
    let mut hasher = Sha256::new();
    hasher.update(b"brokkr:pg-lock:v1:");
    hasher.update(namespace.as_bytes());
    hasher.update([0u8]);
    hasher.update(subject.as_bytes());
    let digest = hasher.finalize();
    let bytes: [u8; 8] = digest[..8].try_into().expect("sha256 has 32 bytes");
    i64::from_be_bytes(bytes)
}

/// Derive the deterministic PostgreSQL route-cooldown transaction advisory
/// lock key for `(provider, route)`.
pub(crate) fn route_key(provider: &str, route: &str) -> i64 {
    let subject = format!("{provider}\0{route}");
    advisory_key("route", &subject)
}

/// Acquire a transaction-scoped advisory lock for `(provider, route)` inside
/// an active PostgreSQL transaction.
pub(crate) fn lock_route_xact(
    tx: &mut PgClient,
    provider: &str,
    route: &str,
) -> Result<(), StoreError> {
    lock_advisory_xact(tx, route_key(provider, route))
}

pub(crate) fn lock_advisory_xact(tx: &mut PgClient, key: i64) -> Result<(), StoreError> {
    let key = key.to_string();
    tx.query(ADVISORY_XACT_LOCK_SQL, &[Some(key.as_str())])
        .map_err(PgError::into_store_error)?;
    Ok(())
}

/// Try to acquire a transaction-scoped advisory lock for `(provider, route)`
/// without blocking; returns `Ok(true)` if acquired, `Ok(false)` if held by
/// another session.
pub(crate) fn try_lock_route_xact(
    tx: &mut PgClient,
    provider: &str,
    route: &str,
) -> Result<bool, StoreError> {
    let key = route_key(provider, route);
    let res = tx
        .query(TRY_ADVISORY_XACT_LOCK_SQL, &[Some(&key.to_string())])
        .map_err(PgError::into_store_error)?;
    let acquired = pg_bool(&res);
    if !acquired {
        fence::check_route_wait(tx, key)?;
    }
    Ok(acquired)
}

fn first_row_bool(rows: &[PgRow]) -> bool {
    rows.first()
        .and_then(|row| row.get_str(0).ok())
        .is_some_and(|v| v == "t" || v == "true")
}

pub(crate) enum RouteTryErr {
    Contended(i64),
    Store(StoreError),
}

/// Try to acquire every route advisory lock in `routes` (sorted order) without
/// blocking, returning `RouteTryErr::Contended(key)` on the first busy route so
/// the caller can release any local mutex before waiting in PostgreSQL.
pub(crate) fn try_lock_routes_xact(
    tx: &mut PgClient,
    routes: &BTreeSet<(&str, &str)>,
) -> Result<(), RouteTryErr> {
    for &(provider, route) in routes {
        if !try_lock_route_xact(tx, provider, route).map_err(RouteTryErr::Store)? {
            return Err(RouteTryErr::Contended(route_key(provider, route)));
        }
    }
    Ok(())
}

/// Block on a dedicated PostgreSQL connection until advisory lock `key` is
/// released, without holding any handle mutex on the calling thread.
pub(crate) fn wait_for_route_release(config: &PgConfig, key: i64) -> Result<(), StoreError> {
    let mut waiter = PgClient::connect(config).map_err(PgError::into_store_error)?;
    waiter.in_transaction(|tx| lock_advisory_xact(tx, key), PgError::into_store_error)
}

/// Run `body` inside a transaction on `client` holding every route advisory
/// lock in `routes` without ever blocking on a route lock while holding
/// `client`'s mutex.
pub(crate) fn run_with_non_inverting_routes(
    client: &Mutex<PgClient>,
    config: &PgConfig,
    routes: &BTreeSet<(&str, &str)>,
    mut body: impl FnMut(&mut PgClient) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    loop {
        let attempt = fence::lock_unfenced(client)?.in_transaction(
            |tx| {
                try_lock_routes_xact(tx, routes)?;
                body(tx).map_err(RouteTryErr::Store)
            },
            |err| RouteTryErr::Store(PgError::into_store_error(err)),
        );
        match attempt {
            Ok(()) => return Ok(()),
            Err(RouteTryErr::Store(err)) => return Err(err),
            Err(RouteTryErr::Contended(key)) => {
                wait_for_route_release(config, key)?;
            }
        }
    }
}

fn verify_session(
    client: &mut PgClient,
    owner: &mut PgClient,
    identity: &crate::PgHandleIdentity,
) -> Result<(), StoreError> {
    // The endpoint may have moved since connect. Only lend the original
    // store's identity to a session proved to reach the same live database.
    if crate::fence::read_session_context(client).map_err(PgError::into_store_error)?
        != identity.session
        || !crate::fence::prove_same_live_server(client, owner)
            .map_err(PgError::into_store_error)?
    {
        return Err(StoreError::SplitSessionUnsupported);
    }
    Ok(())
}

/// Acquire a non-blocking PostgreSQL session advisory lock on a dedicated
/// connection; dropping the returned [`PortLock`] explicitly unlocks and
/// closes the connection (and process crash releases the lock when the OS
/// closes the TCP socket).
pub(crate) fn try_acquire_session_lock(
    coord: &crate::CoordinationClient,
    identity: &Arc<crate::PgHandleIdentity>,
    link: Option<&crate::OwnedEventLogLink>,
    namespace: &str,
    subject: &str,
) -> Result<PortLockOutcome, StoreError> {
    coord.check_unfenced()?;
    let config = coord.config();
    let colocated = coord.colocated();
    let mut client = PgClient::connect(config).map_err(PgError::into_store_error)?;
    verify_session(&mut client, &mut *coord.lock()?, identity)?;
    let advisory = advisory_key(namespace, subject);
    let key = advisory.to_string();
    let res = client
        .query(TRY_ADVISORY_LOCK_SQL, &[Some(key.as_str())])
        .map_err(PgError::into_store_error)?;
    if !pg_bool(&res) {
        return Ok(PortLockOutcome::Contended);
    }
    // PortLock serializes its probes. Give the check its own proven peer
    // so it never waits on the lock owner while holding that serialization.
    let mut observer = PgClient::connect(config).map_err(PgError::into_store_error)?;
    verify_session(&mut observer, &mut client, identity)?;
    let pid = client.backend_pid().map_err(PgError::into_store_error)?;
    client.set_advisory_lock_guard(key.clone());
    let epoch = bump_lock_fence(&mut client, &key).map_err(PgError::into_store_error)?;
    let shared = Arc::new(Mutex::new(client));
    let identity = identity.for_lock_session();
    let session = SessionPorts {
        event_log: colocated.event_log.then(|| {
            Box::new(crate::PgEventLog::from_store(
                Arc::clone(&shared),
                Box::new(config.clone()),
                Arc::clone(&identity),
                true,
            )) as Box<dyn EventLog + Send>
        }),
        projections: colocated.projections.then(|| {
            Box::new(crate::PgProjectionStore::from_store(
                Arc::clone(&shared),
                Arc::clone(&identity),
            )) as Box<dyn ProjectionStore + Send>
        }),
        coordination: Some(Box::new(crate::PgCoordinationStore::from_store(
            crate::CoordinationClient::new(Arc::clone(&shared), config.clone(), colocated),
            Arc::clone(&identity),
            link.cloned(),
        )) as Box<dyn CoordinationStore + Send>),
    };
    let release_client = Arc::clone(&shared);
    let hook_client = Arc::clone(&shared);
    let release_key = key.clone();
    Ok(PortLockOutcome::Acquired(
        PortLock::with_session(
            move || {
                let mut client = fence::lock_unfenced(&release_client)
                    .expect("PortLock outlives every borrow of its session ports");
                let _ = client.query(ADVISORY_UNLOCK_SQL, &[Some(release_key.as_str())]);
            },
            move || {
                let busy = || {
                    observer
                        .in_transaction(
                            |tx| tx.peer_lock_held((pid, advisory, epoch)),
                            std::convert::identity,
                        )
                        .unwrap_or(false)
                };
                fence::probe_client(&shared, busy, |client| {
                    client
                        .query(CHECK_ADVISORY_LOCK_SQL, &[Some(key.as_str())])
                        .map(|res| pg_bool(&res))
                        .map_err(PgError::into_store_error)
                })
            },
            session,
        )
        .with_postgres_advisory_lock(pid, advisory, epoch)
        .with_co_guard_hook(move |guard| {
            fence::set_peer_guard(&hook_client, guard);
        }),
    ))
}

fn bump_lock_fence(client: &mut PgClient, key: &str) -> Result<i64, PgError> {
    client.in_transaction(
        |tx| {
            let res = tx.query(BUMP_LOCK_FENCE_SQL, &[Some(key)])?;
            res.rows
                .first()
                .ok_or_else(|| PgError::Protocol("missing lock fence epoch row".into()))?
                .get_i64(0)
        },
        |err| err,
    )
}

#[cfg(test)]
pub(crate) mod tests;
