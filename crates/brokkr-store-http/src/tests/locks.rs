//! Locks over HTTP, each held for as long as its connection stands.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use brokkr_store::ports::{CoordinationStore, EventLog, PortLock, PortLockOutcome};
use brokkr_store::StoreError;

use super::{config, http_refusal, Served};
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
    let reply = outcome(&leases, Ok(PortLockOutcome::Acquired(lock)), "run:a".into()).unwrap();
    assert!(matches!(reply, Reply::Held(_)));
    drop(reply);
    assert!(released.load(Ordering::SeqCst));
    let reply = outcome(&leases, Ok(PortLockOutcome::Contended), "run:a".into()).unwrap();
    assert_eq!(whole(reply), (Status::Ok, "\"contended\"".to_string()));
    let err = outcome(
        &leases,
        Err(StoreError::RunNotFound("a".into())),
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

fn pause_request(
    server: &crate::Server<super::Split>,
    mut stream: std::net::TcpStream,
    expected_path: &str,
    seen: std::sync::mpsc::Sender<()>,
    proceed: std::sync::mpsc::Receiver<()>,
) {
    let request = crate::server::http::read_request(&mut stream, 1 << 20).unwrap();
    assert_eq!(request.path, expected_path);
    seen.send(()).unwrap();
    proceed.recv().unwrap();
    let Reply::Whole(status, body) = server.answer(&request, uuid::Uuid::new_v4()) else {
        panic!("expected a whole response");
    };
    crate::server::http::write_answer(&mut stream, status, &body).unwrap();
}

fn serve_pausing_fourth(
    listener: std::net::TcpListener,
    stopping: Arc<AtomicBool>,
    apply_path: String,
    seen: std::sync::mpsc::Sender<()>,
    proceed: std::sync::mpsc::Receiver<()>,
) {
    let server =
        crate::Server::with_ports(super::Split::new(), super::split_ports, super::config())
            .unwrap();
    let mut paused = Some((seen, proceed));
    let mut seen_count = 0usize;
    thread::scope(|scope| {
        let server = &server;
        for stream in listener.incoming().flatten() {
            if stopping.load(Ordering::SeqCst) {
                break;
            }
            seen_count += 1;
            if seen_count == 4 {
                let (seen, proceed) = paused.take().unwrap();
                let path = apply_path.clone();
                scope.spawn(move || pause_request(server, stream, &path, seen, proceed));
            } else {
                scope.spawn(move || server.connection(stream));
            }
        }
    });
}

#[test]
fn a_clone_dropping_its_lock_does_not_fail_another_clones_request() {
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc;

    use brokkr_store::ports::ProjectionStore;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://127.0.0.1:{}", addr.port());
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let (apply_seen, seen_apply) = mpsc::channel();
    let (lock_released, proceed_apply) = mpsc::channel();
    let apply_path = crate::op::Op::Projection(crate::op::ProjectionOp::ApplyEnvelopes).path();

    let serving = thread::spawn(move || {
        serve_pausing_fourth(listener, stopping, apply_path, apply_seen, proceed_apply);
    });

    let base = HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
    let event = super::start(&super::journal(&base), "run-b");
    let clone_a = base.clone();
    let clone_b = base.clone();
    let (a_locked, lock_a_ready) = mpsc::channel();
    let (drop_a, release_a) = mpsc::channel();

    let thread_a = thread::spawn(move || {
        let held_a = acquired(|| clone_a.try_lock_run("run-a").unwrap());
        a_locked.send(()).unwrap();
        release_a.recv().unwrap();
        drop(held_a);
    });
    lock_a_ready.recv().unwrap();

    let thread_b = thread::spawn(move || {
        let held_b = acquired(|| clone_b.try_lock_run("run-b").unwrap());
        clone_b
            .apply_envelopes("run-b", Some(&super::manifest("feat")), &[event])
            .unwrap();
        drop(held_b);
    });

    seen_apply.recv().unwrap();
    drop_a.send(()).unwrap();
    thread_a.join().unwrap();

    let peer = HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
    let reacquired = acquired(|| peer.try_lock_run("run-a").unwrap());
    lock_released.send(()).unwrap();
    thread_b.join().unwrap();
    drop(reacquired);

    let listed = base.list_runs().unwrap();
    stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(addr);
    serving.join().unwrap();

    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].0, "run-b");
}

#[test]
fn a_lost_upstream_lock_through_a_proxy_fences_only_its_holder() {
    let (control_tx, control_rx) = std::sync::mpsc::channel();
    let upstream = Served::split_first(Some(Box::new(move |server, stream| {
        control_tx.send(stream.try_clone().unwrap()).unwrap();
        server.connection(stream);
    })));
    let proxy_server = crate::Server::new(upstream.client(Scope::Admin), config()).unwrap();
    let proxy = Served::serving(proxy_server, (), std::path::PathBuf::new(), None);

    let holder = proxy.client(Scope::Worker);
    let peer = proxy.client(Scope::Worker);
    let held_a = acquired(|| holder.try_lock_run("run-a").unwrap());
    let held_b = acquired(|| peer.try_lock_run("run-b").unwrap());

    let upstream_conn = control_rx.recv().unwrap();
    upstream_conn.shutdown(std::net::Shutdown::Both).unwrap();

    let direct = upstream.client(Scope::Worker);
    let taken = acquired(|| direct.try_lock_run("run-a").unwrap());

    assert_eq!(peer.list_run_ids().unwrap(), Vec::<String>::new());
    peer.create_run("run-b", &super::manifest("b")).unwrap();

    let err = holder
        .create_run("run-a", &super::manifest("a"))
        .unwrap_err();
    assert!(
        matches!(
            http_refusal(&err),
            Some(HttpStoreError::LockLost("create-run"))
        ),
        "{err:?}"
    );

    drop(held_a);
    assert_eq!(holder.list_run_ids().unwrap(), vec!["run-b".to_string()]);
    drop((held_b, taken));
}
