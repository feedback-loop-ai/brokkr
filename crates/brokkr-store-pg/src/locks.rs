//! PostgreSQL session and transaction advisory locks for per-run drivers,
//! per-store dispatchers, and route-cooldown fencing (`#1455` Slice 2B).

use brokkr_store::ports::{PortLock, PortLockOutcome};
use brokkr_store::StoreError;
use sha2::{Digest, Sha256};

use crate::config::PgConfig;
use crate::error::PgError;
use crate::wire::PgClient;

const TRY_ADVISORY_LOCK_SQL: &str = "SELECT pg_try_advisory_lock($1::bigint)";
const ADVISORY_UNLOCK_SQL: &str = "SELECT pg_advisory_unlock($1::bigint)";
const ADVISORY_XACT_LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1::bigint)";

/// Derive a deterministic 64-bit PostgreSQL advisory lock key scoped by
/// `namespace` and `subject`.
pub(crate) fn advisory_key(namespace: &str, subject: &str) -> i64 {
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

/// Acquire a non-blocking PostgreSQL session advisory lock on a dedicated
/// connection; dropping the returned [`PortLock`] explicitly unlocks and
/// closes the connection (and process crash releases the lock when the OS
/// closes the TCP socket).
pub(crate) fn try_acquire_session_lock(
    config: &PgConfig,
    namespace: &str,
    subject: &str,
) -> Result<PortLockOutcome, StoreError> {
    let mut client = PgClient::connect(config).map_err(PgError::into_store_error)?;
    let key = advisory_key(namespace, subject).to_string();
    let res = client
        .query(TRY_ADVISORY_LOCK_SQL, &[Some(key.as_str())])
        .map_err(PgError::into_store_error)?;
    let acquired = res
        .rows
        .first()
        .and_then(|row| row.get_str(0).ok())
        .is_some_and(|v| v == "t" || v == "true");
    if !acquired {
        return Ok(PortLockOutcome::Contended);
    }
    Ok(PortLockOutcome::Acquired(PortLock::new(move || {
        let _ = client.query(ADVISORY_UNLOCK_SQL, &[Some(key.as_str())]);
        drop(client);
    })))
}
