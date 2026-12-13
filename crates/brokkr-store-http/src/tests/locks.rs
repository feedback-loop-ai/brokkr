//! Locks over HTTP, each held for as long as its connection stands.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use brokkr_store::ports::{CoordinationStore, EventLog, PortLock, PortLockOutcome};
use brokkr_store::StoreError;

use super::{config, http_refusal, Served};
use crate::lock_subject::LockSubject;
use crate::server::http::Status;
use crate::server::lock::{appending, outcome};
use crate::server::{Leases, Reply};
use crate::{HttpStore, HttpStoreError, Scope};

/// Ask `ask` until it acquires, within five seconds.
fn acquired(ask: impl Fn() -> PortLockOutcome) -> PortLock {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match ask() {
            PortLockOutcome::Acquired(lock) => return lock,
            _ if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => panic!("the lock was never released"),
        }
    }
}

fn contended(outcome: PortLockOutcome) -> bool {
    matches!(outcome, PortLockOutcome::Contended)
}

#[test]
fn a_run_lock_is_held_until_its_holder_drops_it() {
    let served = Served::start();
    let (one, two) = (served.client(Scope::Worker), served.client(Scope::Worker));
    let held = acquired(|| one.try_lock_run("run-l").unwrap());
    assert!(contended(two.try_lock_run("run-l").unwrap()));
    let other = acquired(|| two.try_lock_run("run-m").unwrap());
    drop(held);
    let again = acquired(|| two.try_lock_run("run-l").unwrap());
    assert!(contended(one.try_lock_run("run-l").unwrap()));
    drop((other, again));
}

#[test]
fn the_dispatch_lock_is_held_until_its_holder_drops_it() {
    let served = Served::split();
    let (one, two) = (served.client(Scope::Worker), served.client(Scope::Worker));
    let held = acquired(|| one.try_lock_dispatch().unwrap());
    assert!(contended(two.try_lock_dispatch().unwrap()));
    drop(held);
    drop(acquired(|| two.try_lock_dispatch().unwrap()));
}

#[test]
fn a_cool_down_append_lock_is_the_backends_and_held_by_its_connection() {
    let served = Served::start();
    let client = served.client(Scope::Worker);
    let lock = client.lock_cooldown_append().unwrap();
    assert!(lock.is_some());
    drop(lock);
    assert!(client.lock_cooldown_append().unwrap().is_some());
}

#[test]
fn a_lock_needs_a_worker_token() {
    let served = Served::start();
    let err = served
        .client(Scope::Read)
        .try_lock_run("run-l")
        .unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Forbidden("run"))
    ));
}

#[test]
fn a_server_serving_all_its_connections_answers_busy() {
    let mut bounded = config();
    bounded.connections_max = 1;
    let served = Served::with(bounded);
    let client = served.client(Scope::Worker);
    let held = acquired(|| client.try_lock_run("run-l").unwrap());
    let err = client.list_run_ids().unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Status { status: 503, refusal, .. })
            if refusal == "the store is serving all the connections it may"
    ));
    drop(held);
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.list_run_ids().is_err() {
        assert!(
            Instant::now() < deadline,
            "the held connection never closed"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn whole(reply: Reply) -> (Status, String) {
    match reply {
        Reply::Whole(status, body) => (status, String::from_utf8(body).unwrap()),
        Reply::Held(_) => panic!("a held reply"),
    }
}

#[test]
fn a_backends_own_lock_is_held_and_its_contention_answered() {
    let leases = Leases::default();
    let released = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&released);
    let lock = PortLock::new(move || flag.store(true, Ordering::SeqCst));
    let reply = outcome(
        &leases,
        Ok(PortLockOutcome::Acquired(lock)),
        LockSubject::Run("a".into()),
        "run:a".into(),
    )
    .unwrap();
    assert!(matches!(reply, Reply::Held(_)));
    drop(reply);
    assert!(released.load(Ordering::SeqCst));
    let reply = outcome(
        &leases,
        Ok(PortLockOutcome::Contended),
        LockSubject::Run("a".into()),
        "run:a".into(),
    )
    .unwrap();
    assert_eq!(whole(reply), (Status::Ok, "\"contended\"".to_string()));
    let err = outcome(
        &leases,
        Err(StoreError::RunNotFound("a".into())),
        LockSubject::Run("a".into()),
        "run:a".into(),
    );
    assert!(matches!(err, Err(StoreError::RunNotFound(_))));
    assert_eq!(
        whole(appending(None)),
        (Status::Ok, "\"unneeded\"".to_string())
    );
}

#[test]
fn a_store_unreachable_for_a_lock_is_a_transport_refusal() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let url = format!("http://127.0.0.1:{port}");
    let client = HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
    let err = client.try_lock_dispatch().unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Transport { op: "dispatch", .. })
    ));
}

#[test]
fn a_disconnected_holder_is_fenced_out_after_a_peer_takes_the_lock() {
    let (control, connected) = std::sync::mpsc::channel();
    let served = Served::split_first(Some(Box::new(move |server, stream| {
        control.send(stream.try_clone().unwrap()).unwrap();
        server.connection(stream);
    })));
    let one = served.client(Scope::Worker);
    let held = acquired(|| one.try_lock_run("run-l").unwrap());
    let control = connected.recv().unwrap();
    control.shutdown(std::net::Shutdown::Both).unwrap();
    let two = served.client(Scope::Worker);
    let peer = acquired(|| two.try_lock_run("run-l").unwrap());
    let err = one
        .clone()
        .create_run("run-l", &super::manifest("f"))
        .unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::LockLost("create-run"))
    ));
    drop(held);
    assert_eq!(one.list_run_ids().unwrap(), Vec::<String>::new());
    drop(peer);
}

#[test]
fn for_journal_uses_real_run_lock_hook_and_refuses_lost_dispatch_lock() {
    use std::net::TcpListener;
    use std::sync::Mutex;

    use crate::{Ports, Server, TokenDigests};

    struct HookBackend {
        local: super::Local,
        held: Mutex<Option<String>>,
        return_local: AtomicBool,
    }

    fn hook_ports(b: &HookBackend) -> Ports<'_> {
        Ports {
            event_log: &b.local.ports,
            projections: &b.local.ports,
            coordination: &b.local.ports,
        }
    }

    fn hook_run_lock(b: &HookBackend, run_id: &str) -> Result<PortLockOutcome, StoreError> {
        if b.return_local.load(Ordering::SeqCst) {
            return Ok(PortLockOutcome::LocalFilesystem);
        }
        let mut guard = b.held.lock().unwrap();
        if guard.as_deref() == Some(run_id) {
            return Ok(PortLockOutcome::Contended);
        }
        *guard = Some(run_id.to_owned());
        Ok(PortLockOutcome::Acquired(PortLock::new(|| {})))
    }

    let alive = Arc::new(AtomicBool::new(true));
    let check = Arc::clone(&alive);
    let dispatch_guard = PortLock::checked(|| {}, move || check.load(Ordering::SeqCst));
    let digests =
        TokenDigests::parse(&super::token(Scope::Worker).digest_line(Scope::Worker)).unwrap();
    let backend = HookBackend {
        local: super::Local::new(),
        held: Mutex::new(Some("pre-held".to_owned())),
        return_local: AtomicBool::new(false),
    };
    let server = Server::for_journal(backend, hook_ports, digests, dispatch_guard, hook_run_lock);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let stop = Arc::new(AtomicBool::new(false));

    struct StopOnDrop<'a>(&'a AtomicBool);
    impl Drop for StopOnDrop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    thread::scope(|scope| {
        let stop_ref = &stop;
        let server_ref = &server;
        let listener_ref = &listener;
        scope.spawn(move || server_ref.serve(listener_ref, stop_ref));
        let _stop_guard = StopOnDrop(&stop);

        let client = HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
        // A run already held outside the HTTP server must contend via the hook.
        assert!(contended(client.try_lock_run("pre-held").unwrap()));
        let run_lock = acquired(|| client.try_lock_run("r1").unwrap());
        assert!(contended(client.try_lock_run("r1").unwrap()));
        drop(run_lock);

        let lease = acquired(|| client.try_lock_dispatch().unwrap());
        assert!(contended(client.try_lock_dispatch().unwrap()));
        drop(lease);

        // Wait until the server releases the previous lease, then drop the
        // underlying dispatch guard session and confirm the server refuses
        // subsequent dispatch leases rather than assuming it still holds it.
        let lease2 = acquired(|| client.try_lock_dispatch().unwrap());
        drop(lease2);
        alive.store(false, Ordering::SeqCst);
        for _ in 0..2 {
            let err = client.try_lock_dispatch().unwrap_err();
            assert!(
                matches!(
                    http_refusal(&err),
                    Some(HttpStoreError::Status { status: 503, refusal, .. })
                        if refusal == "the server lost its journal dispatch lock"
                ),
                "{err:?}"
            );
        }

        stop.store(true, Ordering::SeqCst);
    });

    // `lock_from_backend` fails closed if a served backend returns LocalFilesystem.
    let err = crate::server::lock::lock_from_backend(
        LockSubject::Run("r".into()),
        Ok(PortLockOutcome::LocalFilesystem),
    )
    .err()
    .expect("LocalFilesystem must fail closed for served journals");
    assert!(err.to_string().contains("does not hold its own run locks"));
}

struct LivenessBackend {
    local: super::Local,
    run_alive: std::sync::Mutex<std::collections::BTreeMap<String, Arc<AtomicBool>>>,
    held: std::sync::Mutex<std::collections::BTreeMap<String, bool>>,
}

fn liveness_ports(b: &LivenessBackend) -> crate::Ports<'_> {
    crate::Ports {
        event_log: &b.local.ports,
        projections: &b.local.ports,
        coordination: &b.local.ports,
    }
}

fn liveness_run_lock(b: &LivenessBackend, run_id: &str) -> Result<PortLockOutcome, StoreError> {
    let mut held = b.held.lock().unwrap();
    if held.get(run_id).copied().unwrap_or(false) {
        return Ok(PortLockOutcome::Contended);
    }
    held.insert(run_id.to_owned(), true);
    let alive = Arc::clone(
        b.run_alive
            .lock()
            .unwrap()
            .entry(run_id.to_owned())
            .or_insert_with(|| Arc::new(AtomicBool::new(true))),
    );
    let release_alive = Arc::clone(&alive);
    Ok(PortLockOutcome::Acquired(PortLock::checked(
        move || release_alive.store(false, Ordering::SeqCst),
        move || alive.load(Ordering::SeqCst),
    )))
}

struct StopOnDrop<'a>(&'a AtomicBool);
impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn live_dispatch_lease_and_run_lock_check_backend_liveness_by_subject() {
    use std::collections::BTreeMap;
    use std::net::TcpListener;
    use std::sync::Mutex;

    use brokkr_store::ports::{ClaimCandidate, ClaimRequest, Judgement};
    use brokkr_store::Generation;

    use crate::{Server, TokenDigests};

    let dispatch_alive = Arc::new(AtomicBool::new(true));
    let dispatch_check = Arc::clone(&dispatch_alive);
    let dispatch_guard = PortLock::checked(|| {}, move || dispatch_check.load(Ordering::SeqCst));
    let digests =
        TokenDigests::parse(&super::token(Scope::Worker).digest_line(Scope::Worker)).unwrap();
    let run_a_alive = Arc::new(AtomicBool::new(true));
    let run_b_alive = Arc::new(AtomicBool::new(true));
    let map = BTreeMap::from([
        ("run-a".to_owned(), Arc::clone(&run_a_alive)),
        ("run-b".to_owned(), Arc::clone(&run_b_alive)),
    ]);
    let backend = LivenessBackend {
        local: super::Local::new(),
        run_alive: Mutex::new(map),
        held: Mutex::new(BTreeMap::new()),
    };
    let server = Server::for_journal(
        backend,
        liveness_ports,
        digests,
        dispatch_guard,
        liveness_run_lock,
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let stop = Arc::new(AtomicBool::new(false));

    thread::scope(|scope| {
        scope.spawn(|| server.serve(&listener, &stop));
        let _stop_guard = StopOnDrop(&stop);

        let client = HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
        let dispatch_lease = acquired(|| client.try_lock_dispatch().unwrap());
        let run_a_lock = acquired(|| client.try_lock_run("run-a").unwrap());
        let run_b_lock = acquired(|| client.try_lock_run("run-b").unwrap());

        assert_eq!(client.dispatch_hold(1).unwrap(), Generation(1));
        client.create_run("run-b", &super::manifest("b")).unwrap();

        // Drop ONLY the server's dispatch guard while `dispatch_lease` stays OPEN.
        dispatch_alive.store(false, Ordering::SeqCst);
        let ask = ClaimRequest {
            worker: "w1",
            generation: Generation(1),
            now: "2026-12-13T12:00:00Z",
        };
        let err = client
            .claim_next(&ask, &mut |_: &ClaimCandidate<'_>| Judgement::Admit)
            .unwrap_err();
        assert!(matches!(
            http_refusal(&err),
            Some(HttpStoreError::LockLost(_))
        ));
        let err2 = client.dispatch_hold(2).unwrap_err();
        assert!(matches!(
            http_refusal(&err2),
            Some(HttpStoreError::LockLost("dispatch-hold"))
        ));
        // Unrelated subjects still pass.
        assert_eq!(client.list_run_ids().unwrap(), vec!["run-b".to_owned()]);
        assert_eq!(client.head("run-b").unwrap().0, 0);

        // Drop ONLY run-a's backend lock while both run locks stay OPEN.
        run_a_alive.store(false, Ordering::SeqCst);
        let err_a = client
            .create_run("run-a", &super::manifest("a"))
            .unwrap_err();
        assert!(matches!(
            http_refusal(&err_a),
            Some(HttpStoreError::LockLost("create-run"))
        ));
        assert_eq!(client.head("run-b").unwrap().0, 0);
        let err_new = client.try_lock_dispatch().unwrap_err();
        assert!(matches!(
            http_refusal(&err_new),
            Some(HttpStoreError::Status { status: 503, refusal, .. })
                if refusal == "the server lost its journal dispatch lock"
        ));

        drop((dispatch_lease, run_a_lock, run_b_lock));
        stop.store(true, Ordering::SeqCst);
    });
}

#[test]
fn lock_subjects_classify_every_operation_for_client_and_server() {
    use crate::lock_subject::subjects_of;
    use crate::op::Op;

    let run_body = br#"{"run_id":"r1"}"#;
    let fenced_body = br#"{"stream":{"run_id":"r2"}}"#;
    let mark_body = br#"{"mark":{"run_id":"r3"}}"#;
    let site_body = br#"{"site":{"run_id":"r4"}}"#;
    let grants_body = br#"{"grants":[{"run_id":"r5"}]}"#;

    for op in Op::all() {
        let body: &[u8] = match op {
            Op::Log(crate::op::LogOp::CreateRunWithEventsFenced) => fenced_body,
            Op::Cooldown(crate::op::CooldownOp::MarkPendingWriter) => mark_body,
            Op::Cooldown(crate::op::CooldownOp::AppendRound) => site_body,
            Op::Lift(crate::op::LiftOp::GrantLifts) => grants_body,
            _ => run_body,
        };
        let subjects = subjects_of(op, body);
        let _ = subjects.covers(&LockSubject::Dispatch);
        let _ = subjects.covers(&LockSubject::CooldownAppend);
        let _ = subjects.covers(&LockSubject::Run("r1".into()));
    }
    let fenced = subjects_of(
        Op::Log(crate::op::LogOp::CreateRunWithEventsFenced),
        fenced_body,
    );
    assert!(fenced.covers(&LockSubject::Dispatch));
    assert!(fenced.covers(&LockSubject::Run("r2".into())));
    assert!(!fenced.covers(&LockSubject::Run("other".into())));
    let list = subjects_of(Op::Log(crate::op::LogOp::ListRunIds), b"{}");
    assert!(!list.covers(&LockSubject::Dispatch));
    assert!(!list.covers(&LockSubject::Run("r1".into())));
}

#[test]
fn server_answer_proof_verification_covers_unknown_unrelated_and_direct_dispatch_locks() {
    use crate::server::http::{Request, Status};
    use crate::server::Server;
    use crate::wire::WireError;

    let local = super::Local::new();
    let server = Server::new(local.ports, config()).unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());

    // 1. Direct backend dispatch lock (`DispatchGuard::None`) checks `is_held()` on claim steps
    //    and closes + invalidates its proof when the backend lock drops.
    let alive = Arc::new(AtomicBool::new(true));
    let (disp_proof, disp_closed) = server.insert_checked_dispatch_for_test(Arc::clone(&alive));
    let (status, _) = whole(server.answer(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: br#"{"pid":1}"#.to_vec(),
    }));
    assert_eq!(status, Status::Ok);
    assert!(!disp_closed.load(Ordering::SeqCst));

    alive.store(false, Ordering::SeqCst);
    let (status, body) = whole(server.answer(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: br#"{"pid":2}"#.to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::LockLost
    );
    assert!(disp_closed.load(Ordering::SeqCst));
    assert!(!server.has_active_proof_for_test(disp_proof));

    // 2. Lost dispatch proof sent on an unrelated subject (`list-run-ids`) passes; unknown proof
    //    fails closed.
    let (status, _) = whole(server.answer(&Request {
        path: "/v1/event-log/list-run-ids".into(),
        token: tok.clone(),
        locks: vec![disp_proof],
        body: b"{}".to_vec(),
    }));
    assert_eq!(status, Status::Ok);

    let (status, body) = whole(server.answer(&Request {
        path: "/v1/event-log/list-run-ids".into(),
        token: tok.clone(),
        locks: vec![uuid::Uuid::new_v4()],
        body: b"{}".to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::LockLost
    );

    // 3. Active proof sent on an unrelated subject passes.
    let live = Arc::new(AtomicBool::new(true));
    let (live_proof, _) = server.insert_checked_dispatch_for_test(live);
    let (status, _) = whole(server.answer(&Request {
        path: "/v1/event-log/list-run-ids".into(),
        token: tok,
        locks: vec![live_proof],
        body: b"{}".to_vec(),
    }));
    assert_eq!(status, Status::Ok);

    // 4. Lost-locks ring evicts cleanly past capacity.
    server.fill_lost_locks_for_test();
}
