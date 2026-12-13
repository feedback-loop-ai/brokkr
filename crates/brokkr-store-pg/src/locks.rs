//! PostgreSQL session and transaction advisory locks for per-run drivers,
//! per-store dispatchers, and route-cooldown fencing (`#1455` Slice 2B).

use std::sync::{Arc, Mutex, PoisonError};

use brokkr_store::ports::{
    CoordinationStore, EventLog, PortLock, PortLockOutcome, ProjectionStore, SessionPorts,
};
use brokkr_store::StoreError;
use sha2::{Digest, Sha256};

use crate::config::PgConfig;
use crate::error::PgError;
use crate::wire::{PgClient, QueryResult};

const TRY_ADVISORY_LOCK_SQL: &str = "SELECT pg_try_advisory_lock($1::bigint)";
const ADVISORY_UNLOCK_SQL: &str = "SELECT pg_advisory_unlock($1::bigint)";
const ADVISORY_XACT_LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1::bigint)";
pub(crate) const CHECK_ADVISORY_LOCK_SQL: &str = "SELECT EXISTS (SELECT 1 FROM pg_locks     WHERE locktype = 'advisory' AND pid = pg_backend_pid()     AND ((classid::bigint << 32) | objid::bigint) = $1::bigint     AND objsubid = 1 AND granted)";

pub(crate) fn pg_bool(res: &QueryResult) -> bool {
    res.rows
        .first()
        .and_then(|row| row.get_str(0).ok())
        .is_some_and(|v| v == "t")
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
    let key = route_key(provider, route).to_string();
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
    colocated: bool,
    namespace: &str,
    subject: &str,
) -> Result<PortLockOutcome, StoreError> {
    let mut client = PgClient::connect(config).map_err(PgError::into_store_error)?;
    let key = advisory_key(namespace, subject).to_string();
    let res = client
        .query(TRY_ADVISORY_LOCK_SQL, &[Some(key.as_str())])
        .map_err(PgError::into_store_error)?;
    if !pg_bool(&res) {
        return Ok(PortLockOutcome::Contended);
    }
    client.set_advisory_lock_guard(key.clone());
    let shared = Arc::new(Mutex::new(client));
    let session = SessionPorts {
        event_log: colocated.then(|| {
            Box::new(crate::PgEventLog::from_shared(Arc::clone(&shared), true))
                as Box<dyn EventLog + Send>
        }),
        projections: colocated.then(|| {
            Box::new(crate::PgProjectionStore::from_shared(Arc::clone(&shared)))
                as Box<dyn ProjectionStore + Send>
        }),
        coordination: Some(Box::new(crate::PgCoordinationStore::from_shared(
            Arc::clone(&shared),
            config.clone(),
            colocated,
        )) as Box<dyn CoordinationStore + Send>),
    };
    let release_client = Arc::clone(&shared);
    let release_key = key.clone();
    Ok(PortLockOutcome::Acquired(PortLock::with_session(
        move || {
            let mut client = release_client
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let _ = client.query(ADVISORY_UNLOCK_SQL, &[Some(release_key.as_str())]);
        },
        move || {
            let mut client = shared.lock().unwrap_or_else(PoisonError::into_inner);
            client
                .query(CHECK_ADVISORY_LOCK_SQL, &[Some(key.as_str())])
                .ok()
                .is_some_and(|res| pg_bool(&res))
        },
        session,
    )))
}

#[cfg(test)]
mod tests {
    use brokkr_store::ports::{CoordinationStore, PortLockOutcome};
    use brokkr_store::StoreError;

    use crate::error::PgError;
    use crate::test_support::{sample_manifest, MockPgServer};
    use crate::{PgCoordinationStore, PgStore};

    #[test]
    fn pg_error_session_loss_classification_and_conversion() {
        assert!(PgError::ConnectionClosed.is_session_lost());
        assert!(PgError::LockLost.is_session_lost());
        assert!(PgError::Io(std::io::Error::other("eof")).is_session_lost());
        for state in ["57P01", "57P02", "57P03", "08006"] {
            assert!(PgError::Server {
                sqlstate: state.into(),
                message: "down".into(),
                constraint: None,
            }
            .is_session_lost());
        }
        assert!(!PgError::Server {
            sqlstate: "23505".into(),
            message: "dup".into(),
            constraint: None,
        }
        .is_session_lost());
        assert!(!PgError::InvalidUrl("bad").is_session_lost());
        assert!(!PgError::Protocol("bad".into()).is_session_lost());
        assert!(!PgError::Auth("bad".into()).is_session_lost());
        assert!(!PgError::TransactionAborted.is_session_lost());
        assert!(!PgError::IncompatibleSchema("bad".into()).is_session_lost());
        assert_eq!(PgError::LockLost.sqlstate(), None);
        assert!(PgError::LockLost
            .to_string()
            .contains("advisory lock session lost"));
        assert!(matches!(
            PgError::LockLost.into_store_error(),
            StoreError::LockLost
        ));
    }

    #[test]
    fn session_ports_guard_writes_preserve_domain_errors_and_catch_unlocked_or_terminated_sessions()
    {
        let srv = MockPgServer::start();
        let cfg = srv.config();
        let store = PgStore::connect(&cfg).unwrap();
        let standalone = PgCoordinationStore::connect(&cfg).unwrap();

        // Standalone PgCoordinationStore provides coordination session port only.
        let PortLockOutcome::Acquired(standalone_lock) =
            standalone.try_lock_run("standalone-r").unwrap()
        else {
            panic!("expected standalone lock");
        };
        let sp = standalone_lock.session_ports().unwrap();
        assert!(sp.event_log.is_none());
        assert!(sp.projections.is_none());
        assert!(sp.coordination.is_some());
        drop(standalone_lock);

        // Co-located PgStore provides all three session ports.
        let PortLockOutcome::Acquired(mut run_lock) = store.try_lock_run("sess-r").unwrap() else {
            panic!("expected run lock");
        };
        let ports = run_lock.session_ports().unwrap();
        let log = ports.event_log.as_deref().unwrap();
        let proj = ports.projections.as_deref().unwrap();
        let coord = ports.coordination.as_deref().unwrap();

        let manifest = sample_manifest("sess");
        log.create_run("sess-r", &manifest).unwrap();
        // Domain error (23505 RunExists) on guarded session is preserved, not turned into LockLost.
        assert!(matches!(
            log.create_run("sess-r", &manifest),
            Err(StoreError::RunExists(ref id)) if id == "sess-r"
        ));
        proj.apply_envelopes("sess-r", Some(&manifest), &[])
            .unwrap();
        let _gen = coord.dispatch_hold(42).unwrap();

        // Server-side termination (57P01) mid-transaction maps to StoreError::LockLost.
        srv.db.lock().unwrap().force_next_error = Some(("57P01".into(), "terminating".into()));
        assert!(matches!(
            log.create_run("sess-r-57p01", &manifest),
            Err(StoreError::LockLost)
        ));
        // Subsequent call on the now-closed session hits stream.is_none() -> StoreError::LockLost.
        assert!(matches!(
            log.create_run("sess-r-closed", &manifest),
            Err(StoreError::LockLost)
        ));
        assert!(!run_lock.is_held());
        drop(run_lock);

        // Advisory lock unlocked in pg_locks without closing socket -> CHECK_ADVISORY_LOCK_SQL
        // returns false inside BEGIN, rolls back, and returns StoreError::LockLost.
        let PortLockOutcome::Acquired(run_lock2) = store.try_lock_run("sess-unlock").unwrap()
        else {
            panic!("expected second run lock");
        };
        srv.clear_session_lock_without_closing("run", "sess-unlock");
        let log2 = run_lock2
            .session_ports()
            .unwrap()
            .event_log
            .as_deref()
            .unwrap();
        assert!(matches!(
            log2.create_run("sess-unlock", &manifest),
            Err(StoreError::LockLost)
        ));
    }
}
