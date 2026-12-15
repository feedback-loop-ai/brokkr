//! PostgreSQL session and transaction advisory locks for per-run drivers,
//! per-store dispatchers, and route-cooldown fencing (`#1455` Slice 2B).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use brokkr_store::ports::{
    CoordinationStore, EventLog, PortLock, PortLockOutcome, ProjectionStore, SessionPorts,
};
use brokkr_store::StoreError;
use sha2::{Digest, Sha256};

use crate::config::PgConfig;
use crate::error::PgError;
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
    let key = route_key(provider, route).to_string();
    let res = tx
        .query(TRY_ADVISORY_XACT_LOCK_SQL, &[Some(key.as_str())])
        .map_err(PgError::into_store_error)?;
    Ok(first_row_bool(&res.rows))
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
        let attempt = crate::lock_client(client).in_transaction(
            |tx| {
                try_lock_routes_xact(tx, routes)?;
                body(tx).map_err(RouteTryErr::Store)
            },
            |err| RouteTryErr::Store(PgError::into_store_error(err)),
        );
        match attempt {
            Ok(()) => return Ok(()),
            Err(RouteTryErr::Store(err)) => return Err(err),
            Err(RouteTryErr::Contended(key)) => wait_for_route_release(config, key)?,
        }
    }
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
    let config = coord.config();
    let colocated = coord.colocated();
    let mut client = PgClient::connect(config).map_err(PgError::into_store_error)?;
    // The endpoint may have moved since connect. Only lend the original
    // store's identity to a session proved to reach the same live database.
    if crate::fence::read_session_context(&mut client).map_err(PgError::into_store_error)?
        != identity.session
        || !crate::fence::prove_same_live_server(&mut client, &mut *coord.lock()?)
            .map_err(PgError::into_store_error)?
    {
        return Err(StoreError::SplitSessionUnsupported);
    }
    let advisory = advisory_key(namespace, subject);
    let key = advisory.to_string();
    let res = client
        .query(TRY_ADVISORY_LOCK_SQL, &[Some(key.as_str())])
        .map_err(PgError::into_store_error)?;
    if !pg_bool(&res) {
        return Ok(PortLockOutcome::Contended);
    }
    let pid = client.backend_pid().map_err(PgError::into_store_error)?;
    client.set_advisory_lock_guard(key.clone());
    let epoch = bump_lock_fence(&mut client, &key).map_err(PgError::into_store_error)?;
    let shared = Arc::new(Mutex::new(client));
    let session = SessionPorts {
        event_log: colocated.event_log.then(|| {
            Box::new(crate::PgEventLog::from_store(
                Arc::clone(&shared),
                Box::new(config.clone()),
                Arc::clone(identity),
                true,
            )) as Box<dyn EventLog + Send>
        }),
        projections: colocated.projections.then(|| {
            Box::new(crate::PgProjectionStore::from_store(
                Arc::clone(&shared),
                Arc::clone(identity),
            )) as Box<dyn ProjectionStore + Send>
        }),
        coordination: Some(Box::new(crate::PgCoordinationStore::from_store(
            crate::CoordinationClient::new(Arc::clone(&shared), config.clone(), colocated),
            Arc::clone(identity),
            link.cloned(),
        )) as Box<dyn CoordinationStore + Send>),
    };
    let release_client = Arc::clone(&shared);
    let hook_client = Arc::clone(&shared);
    let release_key = key.clone();
    Ok(PortLockOutcome::Acquired(
        PortLock::with_session(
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
        )
        .with_postgres_advisory_lock(pid, advisory, epoch)
        .with_co_guard_hook(move |guard| {
            hook_client
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .set_peer_guard(guard);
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
        assert!(!PgError::CommitIndeterminate("eof".into()).is_session_lost());
        assert_eq!(PgError::CommitIndeterminate("eof".into()).sqlstate(), None);
        assert!(PgError::CommitIndeterminate("eof".into())
            .to_string()
            .contains("indeterminate"));
        assert!(matches!(
            PgError::CommitIndeterminate("eof".into()).into_store_error(),
            StoreError::CommitIndeterminate(ref msg) if msg == "eof"
        ));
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

    /// Low 1 (0156 R4): an I/O error while reading the COMMIT reply on a
    /// guarded session must report `StoreError::CommitIndeterminate` (never
    /// `LockLost` "nothing was written") when PostgreSQL committed, while
    /// closing the session so exclusion stays fail-closed on subsequent writes.
    #[test]
    fn commit_reply_io_error_reports_commit_indeterminate_and_keeps_exclusion_fail_closed() {
        use brokkr_store::ports::EventLog;

        let srv = MockPgServer::start();
        let cfg = srv.config();
        let store = PgStore::connect(&cfg).unwrap();
        let PortLockOutcome::Acquired(mut run_lock) = store.try_lock_run("commit-indet").unwrap()
        else {
            panic!("expected run lock");
        };
        let manifest = sample_manifest("indet");
        let log = run_lock
            .session_ports()
            .unwrap()
            .event_log
            .as_deref()
            .unwrap();

        srv.db.lock().unwrap().close_after_next_commit = 1;
        let err = log.create_run("commit-indet", &manifest).unwrap_err();
        assert!(
            matches!(err, StoreError::CommitIndeterminate(_)),
            "expected CommitIndeterminate, got {err:?}"
        );
        // The write actually committed in PostgreSQL.
        assert_eq!(store.head("commit-indet").unwrap().0, 0);
        // Subsequent writes on the now-closed session fail closed as LockLost.
        assert!(matches!(
            log.create_run("commit-indet-after", &manifest),
            Err(StoreError::LockLost)
        ));
        assert!(!run_lock.is_held());
    }

    /// Co-guard hook rolls back and returns `LockLost` when the peer lock check
    /// fails inside the transaction before `COMMIT`.
    #[test]
    fn co_guard_hook_rolls_back_when_peer_lock_is_lost_before_commit() {
        use brokkr_store::ports::EventLog;

        let srv = MockPgServer::start();
        let cfg = srv.config();
        let store = PgStore::connect(&cfg).unwrap();
        let PortLockOutcome::Acquired(run_lock) = store.try_lock_run("co-guard").unwrap() else {
            panic!("expected run lock");
        };
        let dead = brokkr_store::ports::PortLock::checked(|| {}, || false);
        assert!(run_lock.set_peer_guard(dead.liveness_probe()));
        let log = run_lock
            .session_ports()
            .unwrap()
            .event_log
            .as_deref()
            .unwrap();
        let err = log
            .create_run("co-guard", &sample_manifest("co"))
            .unwrap_err();
        assert!(matches!(err, StoreError::LockLost), "{err:?}");
        assert!(matches!(
            store.head("co-guard"),
            Err(StoreError::RunNotFound(_))
        ));
        let alive = brokkr_store::ports::PortLock::checked(|| {}, || true);
        assert!(run_lock.set_peer_guard(alive.liveness_probe()));
        log.create_run("co-guard", &sample_manifest("co")).unwrap();
        assert!(run_lock.set_peer_guard(None));
        assert_eq!(store.head("co-guard").unwrap().0, 0);
    }

    #[test]
    fn pg_peer_fence_serializes_new_holder_until_after_commit() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Condvar, Mutex};
        use std::time::Duration;

        use brokkr_store::ports::{ClaimOutcome, ClaimRequest, Judgement};
        use brokkr_store::NewEntry;

        struct ReleaseGate(Arc<(Mutex<(bool, bool)>, Condvar)>);
        impl Drop for ReleaseGate {
            fn drop(&mut self) {
                let (lock, cvar) = &*self.0;
                lock.lock().unwrap().1 = true;
                cvar.notify_all();
            }
        }

        let srv = MockPgServer::start();
        let cfg = srv.config();
        let store = PgStore::connect(&cfg).unwrap();
        let gen1 = store.dispatch_hold(42).unwrap();
        let entry = store
            .enqueue(
                &NewEntry {
                    payload: "fence",
                    priority: 0,
                    waits: &[],
                },
                "2026-12-14T00:00:00Z",
            )
            .unwrap();
        let claimed = store
            .claim_next(
                &ClaimRequest {
                    worker: "w1",
                    generation: gen1,
                    now: "2026-12-14T00:00:01Z",
                },
                &mut |_| Judgement::Admit,
            )
            .unwrap();
        assert!(matches!(claimed, ClaimOutcome::Claimed(c) if c.id == entry));
        store
            .queue_link_port(entry, "w1", gen1, "run-fence", "link")
            .unwrap();

        let PortLockOutcome::Acquired(dispatch_lock) = store.try_lock_dispatch().unwrap() else {
            panic!("expected dispatch lock");
        };
        let PortLockOutcome::Acquired(run_lock_1) = store.try_lock_run("run-fence").unwrap() else {
            panic!("expected run lock 1");
        };
        assert_eq!(srv.fence_epoch("run", "run-fence"), Some(1));
        assert!(dispatch_lock.set_peer_guard(run_lock_1.liveness_probe()));

        let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let release_on_unwind = ReleaseGate(Arc::clone(&gate));
        let gate_hook = Arc::clone(&gate);
        srv.pause_next_commit(move || {
            let (lock, cvar) = &*gate_hook;
            let mut st = lock.lock().unwrap();
            st.0 = true;
            cvar.notify_all();
            while !st.1 {
                st = cvar.wait(st).unwrap();
            }
        });

        let dispatch_handle = std::thread::spawn(move || {
            let coord = dispatch_lock
                .session_ports()
                .unwrap()
                .coordination
                .as_deref()
                .unwrap();
            coord.queue_spawn_port(entry, "w1", gen1, "spawn")
        });
        {
            let (lock, cvar) = &*gate;
            let mut st = lock.lock().unwrap();
            while !st.0 {
                st = cvar.wait(st).unwrap();
            }
        }

        srv.close_advisory_lock_session_for("run", "run-fence");
        let h2_acquired = Arc::new(AtomicBool::new(false));
        let h2_acquired_t = Arc::clone(&h2_acquired);
        let cfg_h2 = cfg.clone();
        let h2_handle = std::thread::spawn(move || {
            let coord = PgCoordinationStore::connect(&cfg_h2).unwrap();
            let outcome = coord.try_lock_run("run-fence").unwrap();
            h2_acquired_t.store(true, Ordering::SeqCst);
            (outcome, coord.queue_entry_spawned(entry).unwrap())
        });

        assert!(
            srv.wait_for_fence_bump_waiter("run", "run-fence", Duration::from_millis(250)),
            "new holder must block on FOR SHARE fence row while committing write is paused before COMMIT"
        );
        assert!(!h2_acquired.load(Ordering::SeqCst));
        assert_eq!(srv.fence_epoch("run", "run-fence"), Some(1));

        drop(release_on_unwind);
        dispatch_handle.join().unwrap().unwrap();
        let (h2_outcome, spawned_visible_to_h2) = h2_handle.join().unwrap();
        assert!(matches!(h2_outcome, PortLockOutcome::Acquired(_)));
        assert!(spawned_visible_to_h2);
        assert_eq!(srv.fence_epoch("run", "run-fence"), Some(2));
        drop(run_lock_1);
    }

    #[test]
    fn pg_peer_fence_refuses_stale_epoch_and_missing_fence_row() {
        use brokkr_store::ports::EventLog;

        let srv = MockPgServer::start();
        let store = PgStore::connect(&srv.config()).unwrap();
        let PortLockOutcome::Acquired(dispatch_lock) = store.try_lock_dispatch().unwrap() else {
            panic!("expected dispatch lock");
        };
        let acquire_stale_run = || match store.try_lock_run("run-stale").unwrap() {
            PortLockOutcome::Acquired(lock) => lock,
            other => panic!("expected acquired run lock, got {other:?}"),
        };
        // Bump the fence row to valid epoch 2 so the stale proof carries valid
        // positive epoch 1 (not 0, which PostgreSQL never issues).
        let run_lock_1 = acquire_stale_run();
        assert_eq!(srv.fence_epoch("run", "run-stale"), Some(1));
        drop(run_lock_1);
        let run_lock_2 = acquire_stale_run();
        assert_eq!(srv.fence_epoch("run", "run-stale"), Some(2));
        let (peer_pid, peer_key, peer_epoch) = run_lock_2
            .liveness_probe()
            .unwrap()
            .postgres_advisory_lock()
            .unwrap();
        assert_eq!(peer_epoch, 2);
        let log = dispatch_lock
            .session_ports()
            .unwrap()
            .event_log
            .as_deref()
            .unwrap();

        // Control: live peer advisory lock + matching fence epoch 2 commits cleanly.
        assert!(dispatch_lock.set_peer_guard(run_lock_2.liveness_probe()));
        log.create_run("run-fence-live", &sample_manifest("live"))
            .unwrap();
        assert_eq!(store.head("run-fence-live").unwrap().0, 0);

        // Stale valid epoch 1 against current epoch 2 while `run_lock_2`'s
        // advisory lock stays LIVE in `pg_locks`: only exact epoch equality can
        // refuse this write.
        let stale = brokkr_store::ports::PortLock::checked(|| {}, || true)
            .with_postgres_advisory_lock(peer_pid, peer_key, 1);
        assert!(dispatch_lock.set_peer_guard(stale.liveness_probe()));
        let refused = log
            .create_run("run-fence-stale", &sample_manifest("stale"))
            .unwrap_err();
        assert!(matches!(refused, StoreError::LockLost), "{refused:?}");
        assert!(matches!(
            store.head("run-fence-stale"),
            Err(StoreError::RunNotFound(_))
        ));

        // Live-row FOR KEY SHARE control: with the fence row present at epoch 2,
        // unlocked and FOR KEY SHARE reads return epoch 2 without blocking a
        // concurrent non-key epoch bump to 3, and unknown clauses are refused.
        drop(run_lock_2);
        let mut raw = crate::wire::PgClient::connect(&srv.config()).unwrap();
        let key_s = peer_key.to_string();
        raw.query("BEGIN", &[]).unwrap();
        for suffix in ["", " FOR KEY SHARE"] {
            let sql =
                format!("SELECT epoch FROM brokkr_lock_fences WHERE lock_key = $1::bigint{suffix}");
            let res = raw.query(&sql, &[Some(key_s.as_str())]).unwrap();
            assert_eq!(res.rows[0].get_i64(0).unwrap(), 2, "suffix={suffix:?}");
        }
        let run_lock_3 = acquire_stale_run();
        assert_eq!(srv.fence_epoch("run", "run-stale"), Some(3));
        raw.query("ROLLBACK", &[]).unwrap();
        let err = raw
            .query(
                "SELECT epoch FROM brokkr_lock_fences WHERE lock_key = $1::bigint FOR UPDATE",
                &[Some(key_s.as_str())],
            )
            .unwrap_err();
        assert!(
            matches!(&err, crate::PgError::Server { sqlstate, .. } if sqlstate == "42601"),
            "{err:?}"
        );

        // Missing fence row while `run_lock_3`'s advisory lock stays LIVE in `pg_locks`:
        // only the fence row check can refuse this write.
        assert!(dispatch_lock.set_peer_guard(run_lock_3.liveness_probe()));
        srv.clear_fence_epoch_for("run", "run-stale");
        let missing_err = log
            .create_run("run-fence-missing", &sample_manifest("missing"))
            .unwrap_err();
        assert!(
            matches!(missing_err, StoreError::LockLost),
            "{missing_err:?}"
        );
        assert!(matches!(
            store.head("run-fence-missing"),
            Err(StoreError::RunNotFound(_))
        ));

        drop(run_lock_3);
        drop(dispatch_lock);
    }
}
