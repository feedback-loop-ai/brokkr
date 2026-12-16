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
fn session_ports_guard_writes_preserve_domain_errors_and_catch_unlocked_or_terminated_sessions() {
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
    let PortLockOutcome::Acquired(run_lock2) = store.try_lock_run("sess-unlock").unwrap() else {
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

fn held_run(id: &str) -> (MockPgServer, PgStore, brokkr_store::ports::PortLock) {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    let PortLockOutcome::Acquired(guard) = store.try_lock_run(id).unwrap() else {
        panic!("expected run lock");
    };
    (srv, store, guard)
}

/// Low 1 (0156 R4): an I/O error while reading the COMMIT reply on a
/// guarded session must report `StoreError::CommitIndeterminate` (never
/// `LockLost` "nothing was written") when PostgreSQL committed, while
/// closing the session so exclusion stays fail-closed on subsequent writes.
#[test]
fn commit_reply_io_error_reports_commit_indeterminate_and_keeps_exclusion_fail_closed() {
    use brokkr_store::ports::EventLog;
    let (srv, store, mut run_lock) = held_run("commit-indet");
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
    let (_srv, store, run_lock) = held_run("co-guard");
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

#[test]
fn session_lock_refuses_a_moved_session_context_and_a_different_live_server() {
    use crate::test_support::{MockPgServer, MultiTargetProxy};

    let srv = MockPgServer::start();
    let coord = PgCoordinationStore::connect(&srv.config()).unwrap();
    srv.db.lock().unwrap().search_path =
        crate::test_support::MockSearchPath::Schemas(vec!["other".into()]);
    let err = coord.try_lock_run("run-moved-context").unwrap_err();
    assert!(
        matches!(err, StoreError::SplitSessionUnsupported),
        "{err:?}"
    );

    let a = MockPgServer::start();
    let b = MockPgServer::start();
    let proxy = MultiTargetProxy::start(vec![a.port, b.port]);
    let coord =
        PgCoordinationStore::connect(&crate::PgConfig::parse(&proxy.url()).unwrap()).unwrap();
    let err = coord.try_lock_run("run-other-server").unwrap_err();
    assert!(
        matches!(err, StoreError::SplitSessionUnsupported),
        "{err:?}"
    );
}

#[test]
fn bump_lock_fence_missing_row_is_a_protocol_error() {
    let srv = MockPgServer::start();
    let store = PgStore::connect(&srv.config()).unwrap();
    srv.db.lock().unwrap().force_empty_returning = true;
    let err = store.try_lock_run("run-missing-fence").unwrap_err();
    assert!(
        matches!(
            err,
            StoreError::Io(ref io)
                if io.get_ref().and_then(|s| s.downcast_ref::<PgError>()).is_some_and(
                    |pg| matches!(pg, PgError::Protocol(msg) if msg.contains("missing lock fence epoch row"))
                )
        ),
        "{err:?}"
    );
    assert!(!srv.db.lock().unwrap().force_empty_returning);
}

#[test]
fn non_inverting_route_transaction_maps_begin_failure() {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use crate::test_support::MockPgServer;
    use crate::PgClient;

    let srv = MockPgServer::start();
    let client = Mutex::new(PgClient::connect(&srv.config()).unwrap());
    srv.db.lock().unwrap().force_next_error = Some(("57P01".into(), "begin failed".into()));
    let routes = BTreeSet::new();
    let err =
        crate::locks::run_with_non_inverting_routes(&client, &srv.config(), &routes, |_| Ok(()))
            .unwrap_err();
    assert!(
        matches!(
            err,
            StoreError::Io(ref io)
                if io.get_ref().and_then(|s| s.downcast_ref::<PgError>()).is_some_and(
                    |pg| matches!(pg, PgError::Server { sqlstate, .. } if sqlstate == "57P01")
                )
        ),
        "{err:?}"
    );
}

#[test]
fn backend_pid_without_backend_key_is_a_protocol_error() {
    let closed = crate::PgClient::closed_placeholder();
    let err = closed.backend_pid().unwrap_err();
    assert!(
        matches!(err, PgError::Protocol(ref msg) if msg.contains("missing PostgreSQL backend key data")),
        "{err:?}"
    );
}
