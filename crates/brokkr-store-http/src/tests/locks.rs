//! Locks over HTTP, each held for as long as its connection stands.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use brokkr_store::ports::{
    CooldownLockCheck, CoordinationLocks, CoordinationStore, EventLog, PortLock, PortLockOutcome,
    QueuePorts,
};
use brokkr_store::StoreError;

use super::{config, http_refusal, Served};
use crate::lock_subject::LockSubject;
use crate::server::http::Status;
use crate::server::lock::{appending, outcome, LockAnswer};
use crate::server::{Leases, Reply};
use crate::{HttpStore, HttpStoreError, Scope};

/// Ask `ask` until it acquires, within five seconds.
pub(super) fn acquired(ask: impl Fn() -> PortLockOutcome) -> PortLock {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match ask() {
            PortLockOutcome::Acquired(lock) => return lock,
            _ if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => panic!("the lock was never released"),
        }
    }
}

pub(super) fn contended(outcome: PortLockOutcome) -> bool {
    matches!(outcome, PortLockOutcome::Contended)
}

#[test]
fn a_run_lock_is_held_until_its_holder_drops_it() {
    let served = Served::start();
    let (one, two) = (served.client(Scope::Worker), served.client(Scope::Worker));
    let held = acquired(|| QueuePorts::new(&one).try_lock_run("run-l").unwrap());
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
    let held = acquired(|| QueuePorts::new(&one).try_lock_dispatch().unwrap());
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

pub(super) fn whole(reply: Reply) -> (Status, String) {
    match reply {
        Reply::Whole(status, body) => (status, String::from_utf8(body).unwrap()),
        Reply::Held(_) | Reply::Stream(..) => panic!("a held reply"),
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
    assert!(matches!(reply, LockAnswer::Held(_)));
    drop(reply);
    assert!(released.load(Ordering::SeqCst));
    let reply = outcome(
        &leases,
        Ok(PortLockOutcome::Contended),
        LockSubject::Run("a".into()),
        "run:a".into(),
    )
    .unwrap();
    let LockAnswer::Immediate(reply) = reply else {
        panic!("expected contention")
    };
    assert_eq!(whole(reply), (Status::Ok, "\"contended\"".to_string()));
    let err = outcome(
        &leases,
        Err(StoreError::RunNotFound("a".into())),
        LockSubject::Run("a".into()),
        "run:a".into(),
    );
    assert!(matches!(err, Err(StoreError::RunNotFound(_))));
    let LockAnswer::Immediate(reply) = appending(None).unwrap() else {
        panic!("expected no lock")
    };
    assert_eq!(whole(reply), (Status::Ok, "\"unneeded\"".to_string()));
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
    let request = crate::server::http::read_request(&mut stream, 1 << 20, |_| true).unwrap();
    assert_eq!(request.path, expected_path);
    seen.send(()).unwrap();
    proceed.recv().unwrap();
    let Reply::Whole(status, body) = server.answer(&request, uuid::Uuid::new_v4()) else {
        panic!("expected a whole response");
    };
    crate::server::http::write_answer(&mut stream, status, &body, None).unwrap();
}

fn serve_pausing_fourth(
    listener: std::net::TcpListener,
    stopping: Arc<AtomicBool>,
    apply_path: String,
    seen: std::sync::mpsc::Sender<()>,
    proceed: std::sync::mpsc::Receiver<()>,
) {
    let server = super::split_server(super::Split::new());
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

fn assert_lock_lost(err: &StoreError, expected_op: &str) {
    assert!(
        matches!(http_refusal(err), Some(HttpStoreError::LockLost(op)) if *op == expected_op),
        "expected LockLost({expected_op:?}), got {err:?}"
    );
}

type CaptureHook<B> = Box<dyn FnOnce(&crate::Server<B>, std::net::TcpStream) + Send>;

fn capture_hook<B: Send + 'static>() -> (
    CaptureHook<B>,
    std::sync::mpsc::Receiver<std::net::TcpStream>,
    std::sync::mpsc::Receiver<()>,
) {
    let (conn_tx, conn_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let hook = Box::new(
        move |server: &crate::Server<B>, stream: std::net::TcpStream| {
            conn_tx.send(stream.try_clone().unwrap()).unwrap();
            server.connection(stream);
            let _ = done_tx.send(());
        },
    );
    (hook, conn_rx, done_rx)
}

type Captured = (
    Served,
    std::sync::mpsc::Receiver<std::net::TcpStream>,
    std::sync::mpsc::Receiver<()>,
);

struct CapturedSplit<P, C> {
    log: brokkr_store::ports::FsEventLog,
    projections: P,
    coordination: C,
}

impl<P, C> CapturedSplit<P, C>
where
    P: brokkr_store::ports::ProjectionStore + Send + 'static,
    C: CoordinationStore + Send + 'static,
{
    fn serve(self, dir: tempfile::TempDir, path: std::path::PathBuf, skip: usize) -> Captured {
        let (hook, conn_rx, done_rx) = capture_hook();
        let server = crate::Server::with_ports(
            self,
            |b| crate::Ports {
                event_log: &b.log,
                projections: &b.projections,
                coordination: &b.coordination,
            },
            config(),
        )
        .unwrap();
        (
            Served::serving(server, dir, path, Some((skip, hook))),
            conn_rx,
            done_rx,
        )
    }
}

fn split_capturing_after(skip: usize) -> Captured {
    let (hook, conn_rx, done_rx) = capture_hook();
    (Served::split_after(Some((skip, hook))), conn_rx, done_rx)
}

fn seed_pending_wait(client: &HttpStore, run_id: &str) {
    let ev = super::start(&super::journal(client), run_id);
    let wait = super::cooldowns::wait_after(&ev);
    client
        .append_envelopes(run_id, (ev.seq, &ev.event_hash), &[wait])
        .unwrap();
    client.mark_cooldown_pending(run_id, 2).unwrap();
}

fn cut_and_wait(
    conn_rx: std::sync::mpsc::Receiver<std::net::TcpStream>,
    done_rx: std::sync::mpsc::Receiver<()>,
) {
    conn_rx
        .recv()
        .unwrap()
        .shutdown(std::net::Shutdown::Both)
        .unwrap();
    done_rx.recv().unwrap();
}

fn hand_off_run_a(
    served: &Served,
    owner: &HttpStore,
    conn_rx: std::sync::mpsc::Receiver<std::net::TcpStream>,
    done_rx: std::sync::mpsc::Receiver<()>,
) -> (PortLock, HttpStore, PortLock) {
    let old = acquired(|| owner.try_lock_run("run-a").unwrap());
    cut_and_wait(conn_rx, done_rx);
    let successor = served.client(Scope::Worker);
    let new = acquired(|| successor.try_lock_run("run-a").unwrap());
    (old, successor, new)
}

fn apply_one(
    client: &HttpStore,
    event: &brokkr_core::envelope::EventEnvelope,
) -> Result<(), StoreError> {
    use brokkr_store::ports::ProjectionStore;
    client.apply_envelopes(
        &event.run_id,
        Some(&super::manifest("feat")),
        std::slice::from_ref(event),
    )
}

fn append_done(
    client: &HttpStore,
    prev: &brokkr_core::envelope::EventEnvelope,
) -> Result<(), StoreError> {
    use brokkr_core::envelope::EventType;
    let next_ev = super::next(
        prev,
        EventType::RunCompleted,
        serde_json::json!({"outcome": "ok"}),
    );
    client.append_envelopes(&prev.run_id, (prev.seq, &prev.event_hash), &[next_ev])
}

fn run_moved_after_disconnect(
    conn_rx: std::sync::mpsc::Receiver<std::net::TcpStream>,
    done_rx: std::sync::mpsc::Receiver<()>,
    retake: impl FnOnce() -> PortLock,
    on_worker: impl FnOnce() + Send + 'static,
) {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        ready_tx.send(()).unwrap();
        go_rx.recv().unwrap();
        on_worker();
    });
    ready_rx.recv().unwrap();
    cut_and_wait(conn_rx, done_rx);
    let peer = retake();
    go_tx.send(()).unwrap();
    worker.join().unwrap();
    drop(peer);
}

#[test]
fn a_moved_run_lock_guard_is_refused_on_another_thread_after_disconnect() {
    use brokkr_core::envelope::EventType;
    let (served, conn_rx, done_rx) = split_capturing_after(1);
    let one = served.client(Scope::Worker);
    let first = super::start(&super::journal(&one), "run-m");
    let held = acquired(|| one.try_lock_run("run-m").unwrap());

    run_moved_after_disconnect(
        conn_rx,
        done_rx,
        || acquired(|| served.client(Scope::Worker).try_lock_run("run-m").unwrap()),
        move || {
            assert_lock_lost(&append_done(&one, &first).unwrap_err(), "append-envelopes");
            assert_lock_lost(&apply_one(&one, &first).unwrap_err(), "apply-envelopes");
            let cd = super::next(&first, EventType::RunCompleted, serde_json::json!({}));
            assert_lock_lost(&one.apply_cooldowns("run-m", &[cd]).unwrap_err(), "apply");
            one.create_run("run-other", &super::manifest("other"))
                .unwrap();
            drop(held);
            assert_eq!(one.head("run-m").unwrap().0, 1);
        },
    );
}

#[test]
fn a_moved_dispatch_lock_guard_refuses_claim_steps_on_another_thread() {
    use brokkr_store::ports::{ClaimRequest, Judgement};
    use brokkr_store::{EntryId, Generation};

    let (served, conn_rx, done_rx) = split_capturing_after(0);
    let one = served.client(Scope::Worker);
    let held = acquired(|| one.try_lock_dispatch().unwrap());

    run_moved_after_disconnect(
        conn_rx,
        done_rx,
        || acquired(|| served.client(Scope::Worker).try_lock_dispatch().unwrap()),
        move || {
            assert_lock_lost(&one.dispatch_hold(1).unwrap_err(), "dispatch-hold");
            let ask = ClaimRequest {
                worker: "w1",
                generation: Generation(1),
                now: "2026-12-13T00:00:00Z",
            };
            assert_lock_lost(
                &one.claim_next(&ask, &mut |_| Judgement::Defer).unwrap_err(),
                "claim-candidates",
            );
            assert_lock_lost(
                &one.queue_spawn_port(EntryId(1), "w1", Generation(1), "go")
                    .unwrap_err(),
                "spawn-port",
            );
            one.create_run("run-other", &super::manifest("other"))
                .unwrap();
            drop(held);
            assert_eq!(one.dispatch_holder().unwrap(), None);
        },
    );
}

#[test]
fn a_lost_cooldown_append_lock_refuses_pending_writes_only() {
    let (served, conn_rx, done_rx) = split_capturing_after(0);
    let one = served.client(Scope::Worker);
    let held = one.lock_cooldown_append().unwrap().unwrap();
    cut_and_wait(conn_rx, done_rx);

    thread::spawn(move || {
        assert_lock_lost(
            &one.mark_cooldown_pending_writer("run-cd", 1, "w1")
                .unwrap_err(),
            "mark-pending-writer",
        );
        one.create_run("run-cd", &super::manifest("cd")).unwrap();
        drop(held);
        one.mark_cooldown_pending_writer("run-cd", 1, "w1").unwrap();
    })
    .join()
    .unwrap();
}

#[test]
fn two_clones_on_one_thread_serve_b_and_refuse_a_after_a_drops() {
    let (served, conn_rx, done_rx) = split_capturing_after(2);
    let base = served.client(Scope::Worker);
    let ev_a = super::start(&super::journal(&base), "run-a");
    let ev_b = super::start(&super::journal(&base), "run-b");
    let clone_a = base.clone();
    let clone_b = base.clone();

    let held_a = acquired(|| clone_a.try_lock_run("run-a").unwrap());
    let held_b = acquired(|| clone_b.try_lock_run("run-b").unwrap());
    cut_and_wait(conn_rx, done_rx);
    let peer = acquired(|| served.client(Scope::Worker).try_lock_run("run-a").unwrap());

    apply_one(&clone_b, &ev_b).unwrap();
    apply_one(&clone_a, &ev_b).unwrap();
    assert_lock_lost(&apply_one(&clone_a, &ev_a).unwrap_err(), "apply-envelopes");
    assert_lock_lost(&apply_one(&clone_b, &ev_a).unwrap_err(), "apply-envelopes");
    drop((held_a, held_b, peer));
}

#[test]
fn a_proxy_forwards_and_checks_locks_by_subject_across_threads_and_clones() {
    let (upstream, conn_rx, done_rx) = split_capturing_after(2);
    let upstream_direct = upstream.client(Scope::Admin);
    let proxy_server = crate::Server::new(upstream_direct.clone(), config()).unwrap();
    let proxy = Served::serving(proxy_server, (), std::path::PathBuf::new(), None);

    let holder = proxy.client(Scope::Worker);
    let holder_b = holder.clone();
    let ev_a = super::start(&super::journal(&holder), "run-a");
    let ev_b = super::start(&super::journal(&holder), "run-b");

    let held_a = acquired(|| holder.try_lock_run("run-a").unwrap());
    let held_b = acquired(|| holder_b.try_lock_run("run-b").unwrap());
    cut_and_wait(conn_rx, done_rx);
    let peer = acquired(|| {
        upstream
            .client(Scope::Worker)
            .try_lock_run("run-a")
            .unwrap()
    });

    apply_one(&holder_b, &ev_b).unwrap();
    assert_lock_lost(&apply_one(&holder, &ev_a).unwrap_err(), "apply-envelopes");
    assert_eq!(upstream_direct.head("run-a").unwrap().0, 1);

    thread::spawn(move || {
        assert_lock_lost(&apply_one(&holder, &ev_a).unwrap_err(), "apply-envelopes");
        assert_lock_lost(
            &append_done(&holder, &ev_a).unwrap_err(),
            "append-envelopes",
        );
        drop(held_a);
        assert_eq!(holder.head("run-a").unwrap().0, 1);
    })
    .join()
    .unwrap();
    drop((held_b, peer));
}

#[test]
fn a_lost_run_lock_refuses_projection_rebuild_and_pending_cooldown_sync() {
    use brokkr_store::ports::ProjectionStore;

    let (served, conn_rx, done_rx) = split_capturing_after(3);
    let admin = served.client(Scope::Admin);
    let clone = admin.clone();
    let ev = super::start(&super::journal(&admin), "run-a");
    let wait = super::cooldowns::wait_after(&ev);
    admin
        .append_envelopes("run-a", (ev.seq, &ev.event_hash), &[wait])
        .unwrap();
    admin.mark_cooldown_pending("run-a", 2).unwrap();

    let held = acquired(|| admin.try_lock_run("run-a").unwrap());
    cut_and_wait(conn_rx, done_rx);
    let peer_client = served.client(Scope::Worker);
    let peer = acquired(|| peer_client.try_lock_run("run-a").unwrap());

    assert_lock_lost(
        &super::journal(&clone).reindex().unwrap_err(),
        "rebuild-from",
    );
    let local = super::Local::new();
    assert_eq!(clone.rebuild_from(&local.ports).unwrap(), 0);
    super::start(&super::journal(&local.ports), "run-a");
    assert_lock_lost(
        &clone.rebuild_from(&local.ports).unwrap_err(),
        "rebuild-from",
    );
    assert_lock_lost(
        &super::journal(&clone).sync_pending_cooldowns().unwrap_err(),
        "sync-pending",
    );
    assert_eq!(
        peer_client.pending_cooldown_runs().unwrap(),
        vec![("run-a".to_string(), 2)]
    );
    assert_eq!(peer_client.list_runs().unwrap(), Vec::new());

    drop(held);
    assert_eq!(super::journal(&clone).reindex().unwrap(), 2);
    assert_eq!(super::journal(&clone).sync_pending_cooldowns().unwrap(), 1);
    assert_eq!(clone.pending_cooldown_runs().unwrap(), Vec::new());
    drop(peer);
}

#[test]
fn a_proxy_carries_its_backend_clones_direct_lock_proofs() {
    use brokkr_store::ports::ProjectionStore;

    let (upstream, conn_rx, done_rx) = split_capturing_after(2);
    let backend = upstream.client(Scope::Admin);
    let server = crate::Server::new(backend.clone(), config()).unwrap();
    let proxy = Served::serving(server, (), std::path::PathBuf::new(), None);
    let ev_a = super::start(&super::journal(&backend), "run-a");
    let ev_b = super::start(&super::journal(&backend), "run-b");

    let held_a = acquired(|| backend.try_lock_run("run-a").unwrap());
    cut_and_wait(conn_rx, done_rx);
    let upstream_peer = upstream.client(Scope::Worker);
    let peer = acquired(|| upstream_peer.try_lock_run("run-a").unwrap());

    let downstream = proxy.client(Scope::Worker);
    assert_lock_lost(
        &apply_one(&downstream, &ev_a).unwrap_err(),
        "apply-envelopes",
    );
    apply_one(&downstream, &ev_b).unwrap();
    let runs: Vec<String> = upstream_peer
        .list_runs()
        .unwrap()
        .into_iter()
        .map(|row| row.0)
        .collect();
    assert_eq!(runs, vec!["run-b"]);

    drop(held_a);
    apply_one(&downstream, &ev_a).unwrap();
    drop((peer, proxy));
}

#[test]
fn a_lost_cooldown_append_lock_allows_plain_append_on_a_live_run() {
    let (served, conn_rx, done_rx) = split_capturing_after(2);
    let clone_a = served.client(Scope::Worker);
    let clone_b = clone_a.clone();
    let ev_a = super::start(&super::journal(&clone_a), "run-a");
    let ev_b = super::start(&super::journal(&clone_b), "run-b");

    let held_cd = clone_a.lock_cooldown_append().unwrap().unwrap();
    let held_b = acquired(|| clone_b.try_lock_run("run-b").unwrap());
    cut_and_wait(conn_rx, done_rx);

    append_done(&clone_b, &ev_b).unwrap();
    let wait = super::cooldowns::wait_after(&ev_a);
    assert_lock_lost(
        &clone_b
            .append_envelopes(
                "run-a",
                (ev_a.seq, &ev_a.event_hash),
                std::slice::from_ref(&wait),
            )
            .unwrap_err(),
        "append-envelopes",
    );
    assert_eq!(
        super::journal(&clone_b).sync_pending_cooldowns().unwrap(),
        0
    );

    let peer = served.client(Scope::Worker);
    seed_pending_wait(&peer, "run-c");
    assert_lock_lost(
        &super::journal(&clone_b)
            .sync_pending_cooldowns()
            .unwrap_err(),
        "sync-pending",
    );
    assert_eq!(
        peer.pending_cooldown_runs().unwrap(),
        vec![("run-c".to_string(), 2)]
    );
    assert_eq!(
        peer.active_cooldowns("2026-12-10T00:00:00Z").unwrap(),
        Vec::new()
    );

    drop(held_cd);
    assert_eq!(
        super::journal(&clone_b).sync_pending_cooldowns().unwrap(),
        1
    );
    assert_eq!(peer.pending_cooldown_runs().unwrap(), Vec::new());
    clone_b
        .append_envelopes("run-a", (ev_a.seq, &ev_a.event_hash), &[wait])
        .unwrap();
    drop(held_b);
}

fn assert_fenced_refuses_then_passes(
    clone_b: &HttpStore,
    observer: &HttpStore,
    unblock: impl FnOnce(),
) {
    let clear = ("anthropic", "messages");
    assert_lock_lost(
        &super::cooldowns::fenced_append_route(&super::journal(clone_b), "run-b", clear)
            .unwrap_err(),
        "append-envelopes",
    );
    assert_eq!(
        observer.pending_cooldown_runs().unwrap(),
        vec![("run-a".to_string(), 2)]
    );
    assert_eq!(observer.head("run-b").unwrap().0, 1);
    assert!(super::journal(observer).list_runs().unwrap().is_empty());
    unblock();
    assert_eq!(
        super::cooldowns::fenced_append_route(&super::journal(clone_b), "run-b", clear).unwrap(),
        2
    );
    assert_eq!(observer.head("run-b").unwrap().0, 2);
}

fn seed_pending_a_and_b_with_lost_a_lock(
    target: &Served,
    lock_b: bool,
    conn_rx: std::sync::mpsc::Receiver<std::net::TcpStream>,
    done_rx: std::sync::mpsc::Receiver<()>,
) -> (HttpStore, PortLock, Option<PortLock>) {
    let clone_a = target.client(Scope::Worker);
    let clone_b = clone_a.clone();
    seed_pending_wait(&clone_a, "run-a");
    super::start(&super::journal(&clone_b), "run-b");
    let held_a = acquired(|| clone_a.try_lock_run("run-a").unwrap());
    let held_b = lock_b.then(|| acquired(|| clone_b.try_lock_run("run-b").unwrap()));
    cut_and_wait(conn_rx, done_rx);
    (clone_b, held_a, held_b)
}

#[test]
fn a_fenced_append_refuses_when_reconciling_a_lost_run_guard_and_passes_without_markers() {
    let (served, conn_rx, done_rx) = split_capturing_after(4);
    let (clone_b, held_a, held_b) =
        seed_pending_a_and_b_with_lost_a_lock(&served, true, conn_rx, done_rx);
    let peer_client = served.client(Scope::Worker);
    let peer = acquired(|| peer_client.try_lock_run("run-a").unwrap());

    assert_fenced_refuses_then_passes(&clone_b, &peer_client, || {
        assert_eq!(
            peer_client
                .active_cooldowns("2026-12-10T00:00:00Z")
                .unwrap(),
            Vec::new()
        );
        assert_eq!(
            super::journal(&peer_client)
                .sync_pending_cooldowns()
                .unwrap(),
            1
        );
    });
    drop((held_a, held_b, peer));
}

#[test]
fn a_fenced_append_refuses_when_a_lost_cooldown_append_guard_is_retained() {
    let (served, conn_rx, done_rx) = split_capturing_after(2);
    let clone_a = served.client(Scope::Worker);
    let clone_b = clone_a.clone();
    super::start(&super::journal(&clone_a), "run-a");
    super::start(&super::journal(&clone_b), "run-b");

    let held_cd = clone_a.lock_cooldown_append().unwrap().unwrap();
    clone_a
        .mark_cooldown_pending_writer("run-a", 2, "w1")
        .unwrap();
    let held_b = acquired(|| clone_b.try_lock_run("run-b").unwrap());
    cut_and_wait(conn_rx, done_rx);

    let peer = served.client(Scope::Worker);
    assert_fenced_refuses_then_passes(&clone_b, &peer, || drop(held_cd));
    drop(held_b);
}

#[test]
fn a_lost_run_lock_allows_pending_cooldown_sync_when_only_another_run_is_marked() {
    let (served, conn_rx, done_rx) = split_capturing_after(4);
    let clone_a = served.client(Scope::Worker);
    let clone_b = clone_a.clone();
    super::start(&super::journal(&clone_a), "run-a");
    seed_pending_wait(&clone_b, "run-b");

    let (held_a, peer_client, peer) = hand_off_run_a(&served, &clone_a, conn_rx, done_rx);

    assert_eq!(
        super::journal(&clone_b).sync_pending_cooldowns().unwrap(),
        1
    );
    assert_eq!(peer_client.pending_cooldown_runs().unwrap(), Vec::new());
    assert_eq!(
        peer_client
            .active_cooldowns("2026-12-10T00:00:00Z")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        super::journal(&clone_b).sync_pending_cooldowns().unwrap(),
        0
    );
    drop((held_a, peer));
}

#[test]
fn five_hundred_live_run_guards_reindex_without_header_too_large() {
    let mut cfg = config();
    cfg.connections_max = 512;
    let server = crate::Server::with_ports(super::Split::new(), super::split_ports, cfg).unwrap();
    let served = Served::serving(server, (), std::path::PathBuf::new(), None);
    let admin = served.client(Scope::Admin);
    super::start(&super::journal(&admin), "run-live");

    let guards: Vec<PortLock> = (0..500)
        .map(|i| acquired(|| admin.try_lock_run(&format!("run-guard-{i:03}")).unwrap()))
        .collect();
    assert_eq!(super::journal(&admin).reindex().unwrap(), 1);
    drop(guards);
}

#[test]
fn a_proxy_forwards_a_lost_downstream_lock_to_upstream_reconciliation() {
    let upstream = Served::split();
    let (hook, conn_rx, done_rx) = capture_hook();
    let proxy_server = crate::Server::new(upstream.client(Scope::Admin), config()).unwrap();
    let proxy = Served::serving(proxy_server, (), std::path::PathBuf::new(), Some((4, hook)));

    let (clone_b, held_a, _) =
        seed_pending_a_and_b_with_lost_a_lock(&proxy, false, conn_rx, done_rx);

    let direct = upstream.client(Scope::Worker);
    assert_fenced_refuses_then_passes(&clone_b, &direct, || {
        assert_eq!(super::journal(&direct).sync_pending_cooldowns().unwrap(), 1);
    });
    drop((held_a, proxy));
}

#[test]
fn a_lost_run_lock_allows_rebuild_when_that_run_is_in_neither_log_nor_projection() {
    use brokkr_store::ports::ProjectionStore;

    let (served, conn_rx, done_rx) = split_capturing_after(1);
    let admin = served.client(Scope::Admin);
    let clone = admin.clone();
    super::start(&super::journal(&admin), "run-b");

    let (held_a, peer_client, peer) = hand_off_run_a(&served, &admin, conn_rx, done_rx);

    assert_eq!(super::journal(&clone).reindex().unwrap(), 1);
    let listed = |client: &HttpStore| -> Vec<String> {
        client
            .list_runs()
            .unwrap()
            .into_iter()
            .map(|row| row.0)
            .collect()
    };
    assert_eq!(listed(&peer_client), vec!["run-b"]);

    let local_c = super::Local::new();
    super::start(&super::journal(&local_c.ports), "run-c");
    assert_eq!(clone.rebuild_from(&local_c.ports).unwrap(), 1);
    assert_eq!(listed(&peer_client), vec!["run-c"]);

    let local_a = super::Local::new();
    super::start(&super::journal(&local_a.ports), "run-a");
    assert_lock_lost(
        &clone.rebuild_from(&local_a.ports).unwrap_err(),
        "rebuild-from",
    );
    assert_eq!(listed(&peer_client), vec!["run-c"]);

    apply_one(
        &peer_client,
        &super::started("run-a", &super::manifest("feat")),
    )
    .unwrap();
    assert_lock_lost(
        &clone.rebuild_from(&local_c.ports).unwrap_err(),
        "rebuild-from",
    );
    assert_lock_lost(
        &super::journal(&clone).reindex().unwrap_err(),
        "rebuild-from",
    );
    assert_eq!(listed(&peer_client), vec!["run-c", "run-a"]);

    drop(held_a);
    assert_eq!(super::journal(&clone).reindex().unwrap(), 1);
    assert_eq!(listed(&peer_client), vec!["run-b"]);
    drop(peer);
}

type RebuildHook = Arc<std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>>;

struct WindowProjection {
    inner: brokkr_store::ports::SqliteProjectionStore,
    on_rebuild: RebuildHook,
}

impl WindowProjection {
    fn new(inner: brokkr_store::ports::SqliteProjectionStore) -> (Self, RebuildHook) {
        let on_rebuild: RebuildHook = Arc::new(std::sync::Mutex::new(None));
        (
            Self {
                inner,
                on_rebuild: Arc::clone(&on_rebuild),
            },
            on_rebuild,
        )
    }

    fn run_hook(&self) {
        if let Some(hook) = self.on_rebuild.lock().unwrap().take() {
            hook();
        }
    }
}

impl brokkr_store::ports::ProjectionStore for WindowProjection {
    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError> {
        self.run_hook();
        self.inner.rebuild_from(log)
    }

    fn rebuild_from_checked(
        &self,
        log: &dyn EventLog,
        check: brokkr_store::ports::RebuildCheck<'_>,
    ) -> Result<u64, StoreError> {
        self.run_hook();
        self.inner.rebuild_from_checked(log, check)
    }

    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&serde_json::Value>,
        envelopes: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        self.inner.apply_envelopes(run_id, manifest, envelopes)
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        self.inner.list_runs()
    }
}

struct CoordMode {
    db_path: std::path::PathBuf,
    armed: AtomicBool,
}

struct TestCoord<M> {
    inner: brokkr_store::ports::SqliteCoordinationStore,
    mode: M,
}

// These are the operations neither test double serves. Keep their signatures
// together so every test exercises the same CoordinationStore contract.
macro_rules! coord_stubs {
    ($fail:ident) => {
        super::locks::coord_stubs! { $fail;
            enqueue(e: &brokkr_store::NewEntry<'_>, n: &str) -> brokkr_store::EntryId;
            list_queue() -> Vec<brokkr_store::QueueEntry>;
            claim_next(a: &brokkr_store::ports::ClaimRequest<'_>, j: brokkr_store::ports::Judge<'_>) -> brokkr_store::ports::ClaimOutcome;
            dispatch_hold(p: u32) -> brokkr_store::Generation;
            dispatch_holder() -> Option<(brokkr_store::Generation, u32, String)>;
            queue_entry(i: brokkr_store::EntryId) -> brokkr_store::QueueEntry;
            queue_link_port(i: brokkr_store::EntryId, w: &str, g: brokkr_store::Generation, r: &str, y: &str) -> ();
            queue_reclaim_port(i: brokkr_store::EntryId, w: &str, g: brokkr_store::Generation, y: &str) -> ();
            claim_lease_stands(i: brokkr_store::EntryId, w: &str, g: brokkr_store::Generation) -> bool;
            queue_reconcile_link(i: brokkr_store::EntryId, w: &str, g: brokkr_store::Generation, r: &str, y: &str) -> ();
            queue_reconcile_reclaim(i: brokkr_store::EntryId, w: &str, g: brokkr_store::Generation, y: &str) -> ();
            queue_fail_port(i: brokkr_store::EntryId, w: &str, g: brokkr_store::Generation, f: Option<brokkr_store::StartRefusal>, b: std::num::NonZeroU32, y: &str) -> brokkr_store::Disposal;
            try_lock_dispatch() -> PortLockOutcome;
            cooldown_rounds(r: &str, s: u64, t: &str) -> Vec<brokkr_store::Cooldown>;
            cooldown_held_rounds(r: &str, s: u64, t: &str) -> std::collections::BTreeMap<u64, brokkr_core::Held>;
            effect_lifts(r: &str, e: &str) -> brokkr_store::EffectLifts;
            lift_high_water() -> Option<i64>;
            append_round(r: brokkr_store::CooldownRound<'_>, h: Option<brokkr_core::Held>) -> brokkr_store::RoundAppend;
            hold_probe(h: &brokkr_store::ProbeHold<'_>, g: Option<&brokkr_store::LiftGrant>, n: time::OffsetDateTime) -> brokkr_store::HeldProbe;
            end_probe(h: Option<brokkr_store::HeldProbe>, a: bool, n: time::OffsetDateTime) -> ();
            settle_probe_holds(r: &str, s: &[String], n: time::OffsetDateTime) -> ();
            queue_latch(i: brokkr_store::EntryId, f: &str, s: brokkr_store::Seen, b: brokkr_store::Attribution<'_>) -> ();
            queue_repin(i: brokkr_store::EntryId, p: &str, s: brokkr_store::Seen, b: brokkr_store::Attribution<'_>) -> ();
            queue_entry_claim_generation(i: brokkr_store::EntryId) -> Option<brokkr_store::Generation>;
            queue_entry_claim_lease(i: brokkr_store::EntryId) -> Option<(String, brokkr_store::Generation)>;
            queue_entry_spawned(i: brokkr_store::EntryId) -> bool;
            apply_cooldowns_counted(r: &str, e: &[brokkr_core::envelope::EventEnvelope]) -> brokkr_store::ports::CooldownApply;
            grant_lifts(g: &[brokkr_store::NewLiftGrant<'_>], n: time::OffsetDateTime) -> Vec<brokkr_store::LiftId>;
            mark_lift_handled(r: &str, c: &str) -> ();
            is_lift_handled(r: &str, c: &str) -> bool;
        }
    };
    ($fail:ident; $($name:ident ( $($arg:ident : $ty:ty),* ) -> $ret:ty;)*) => {
        $(fn $name(&self, $($arg: $ty),*) -> Result<$ret, StoreError> {
            let _ = ($($arg,)*);
            Err(self.$fail(stringify!($name)))
        })*
    };
}

pub(super) use coord_stubs;

impl<M> TestCoord<M> {
    fn unexpected(&self, method: &str) -> StoreError {
        unimplemented!("{method}")
    }
}

macro_rules! impl_test_coord {
    ($mode:ty, $($checked:item)*) => {
    impl CoordinationStore for TestCoord<$mode> {
    coord_stubs!(unexpected);
    coord_stubs! { unexpected;
        queue_adopt_port_pinned(i: brokkr_store::EntryId, w: &str, g: brokkr_store::Generation, e: &str, y: &str, pin: Option<&brokkr_store::ports::EntryPin>) -> ();
        queue_spawn_port_pinned(i: brokkr_store::EntryId, w: &str, g: brokkr_store::Generation, y: &str, pin: Option<&brokkr_store::ports::EntryPin>) -> ();
    }
    fn active_cooldowns(&self, now: &str) -> Result<Vec<brokkr_store::Cooldown>, StoreError> {
        self.inner.active_cooldowns(now)
    }
    fn apply_cooldowns(
        &self,
        r: &str,
        e: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<u64, StoreError> {
        self.inner.apply_cooldowns(r, e)
    }
    fn try_lock_run(&self, r: &str) -> Result<PortLockOutcome, StoreError> {
        self.inner.try_lock_run(r)
    }
    fn mark_cooldown_pending(&self, r: &str, s: u64) -> Result<(), StoreError> {
        self.inner.mark_cooldown_pending(r, s)
    }
    fn clear_cooldown_pending(&self, r: &str, s: u64) -> Result<(), StoreError> {
        self.inner.clear_cooldown_pending(r, s)
    }
    fn pending_cooldown_runs(&self) -> Result<Vec<(String, u64)>, StoreError> {
        self.inner.pending_cooldown_runs()
    }
    fn lock_cooldown_append(&self) -> Result<Option<PortLock>, StoreError> {
        self.inner.lock_cooldown_append()
    }
    fn append_clear_fenced(
        &self,
        r: &str,
        routes: &[(&str, &str)],
        now: time::OffsetDateTime,
        load: brokkr_store::ports::PendingEvents<'_>,
        append: brokkr_store::ports::ClearAppend<'_>,
    ) -> Result<brokkr_core::envelope::EventEnvelope, StoreError> {
        self.inner.append_clear_fenced(r, routes, now, load, append)
    }
    fn sync_pending_cooldowns(
        &self,
        load: brokkr_store::ports::PendingEvents<'_>,
    ) -> Result<u64, StoreError> {
        self.inner.sync_pending_cooldowns(load)
    }
    $($checked)*
    }
    };
}

impl_test_coord!((),);
impl_test_coord!(
    CoordMode,
    // This double binds HTTP dispatch wiring. The real SQLite window is
    // exercised by sync_pending_checked_refuses_lost_lock_when_marker_is_deleted_before_tx.
    fn sync_pending_cooldowns_checked(
        &self,
        runs: Option<&[String]>,
        load: brokkr_store::ports::PendingEvents<'_>,
        mut check_lock: CooldownLockCheck<'_>,
    ) -> Result<u64, StoreError> {
        let CoordMode { db_path, armed } = &self.mode;
        if armed.swap(false, Ordering::SeqCst) {
            let pending = self.inner.pending_cooldown_runs()?;
            if pending.is_empty() {
                return Ok(0);
            }
            let peer = brokkr_store::ports::SqliteCoordinationStore::open(db_path)?;
            for (run_id, seq) in pending {
                peer.clear_cooldown_pending(&run_id, seq)?;
            }
            check_lock.check()?;
            return self.inner.sync_pending_cooldowns(load);
        }
        self.inner
            .sync_pending_cooldowns_checked(runs, load, check_lock)
    }
);

fn serve_test_coord<M: Send + 'static>(
    make_mode: impl FnOnce(&std::path::Path) -> M,
    skip: usize,
) -> Captured
where
    TestCoord<M>: CoordinationStore,
{
    use brokkr_store::ports::{FsEventLog, SqliteCoordinationStore, SqliteProjectionStore};

    let dir = tempfile::tempdir().unwrap();
    let queue_db = dir.path().join("queue.db");
    let backend = CapturedSplit {
        log: FsEventLog::open(dir.path().join("runs")).unwrap(),
        projections: SqliteProjectionStore::open(dir.path().join("index.db")).unwrap(),
        coordination: TestCoord {
            inner: SqliteCoordinationStore::open(&queue_db).unwrap(),
            mode: make_mode(&queue_db),
        },
    };
    backend.serve(dir, queue_db, skip)
}

#[test]
fn a_rebuild_refuses_a_run_projected_or_created_after_outer_check_inside_tx() {
    use brokkr_store::ports::{
        FsEventLog, ProjectionStore, SqliteCoordinationStore, SqliteProjectionStore,
    };

    let dir = tempfile::tempdir().unwrap();
    let runs_dir = dir.path().join("runs");
    let index_db = dir.path().join("index.db");
    let queue_db = dir.path().join("queue.db");
    let (proj, on_rebuild) = WindowProjection::new(SqliteProjectionStore::open(&index_db).unwrap());
    let backend = CapturedSplit {
        log: FsEventLog::open(&runs_dir).unwrap(),
        projections: proj,
        coordination: SqliteCoordinationStore::open(&queue_db).unwrap(),
    };
    let (served, conn_rx, done_rx) = backend.serve(dir, queue_db, 2);

    let admin = served.client(Scope::Admin);
    let clone = admin.clone();
    let ev_b = super::start(&super::journal(&admin), "run-b");
    apply_one(&admin, &ev_b).unwrap();
    let held_a = acquired(|| admin.try_lock_run("run-a").unwrap());
    cut_and_wait(conn_rx, done_rx);
    let peer = served.client(Scope::Read);

    let index_for_shipped = index_db.clone();
    *on_rebuild.lock().unwrap() = Some(Box::new(move || {
        let external = SqliteProjectionStore::open(&index_for_shipped).unwrap();
        let mf = super::manifest("feat");
        external
            .apply_envelopes("run-a", Some(&mf), &[super::started("run-a", &mf)])
            .unwrap();
    }));
    let local_c = super::Local::new();
    super::start(&super::journal(&local_c.ports), "run-c");
    assert_lock_lost(
        &clone.rebuild_from(&local_c.ports).unwrap_err(),
        "rebuild-from",
    );
    let listed = || -> Vec<String> {
        peer.list_runs()
            .unwrap()
            .into_iter()
            .map(|row| row.0)
            .collect()
    };
    assert_eq!(listed(), vec!["run-b", "run-a"]);

    let local_b = super::Local::new();
    super::start(&super::journal(&local_b.ports), "run-b");
    SqliteProjectionStore::open(&index_db)
        .unwrap()
        .rebuild_from(&local_b.ports)
        .unwrap();

    let runs_for_served = runs_dir.clone();
    *on_rebuild.lock().unwrap() = Some(Box::new(move || {
        let external_log = FsEventLog::open(&runs_for_served).unwrap();
        let mf = super::manifest("feat");
        external_log
            .create_run_with_events("run-a", &mf, &[super::started("run-a", &mf)])
            .unwrap();
    }));
    assert_lock_lost(
        &super::journal(&clone).reindex().unwrap_err(),
        "rebuild-from",
    );
    assert_eq!(listed(), vec!["run-b"]);

    drop(held_a);
    assert_eq!(super::journal(&clone).reindex().unwrap(), 2);
}

#[test]
fn legacy_coordination_adapter_refuses_lost_lock_before_fence_and_sync() {
    let (served, conn_rx, done_rx) = serve_test_coord(|_| (), 4);
    let worker = served.client(Scope::Worker);
    seed_pending_wait(&worker, "run-a");
    super::start(&super::journal(&worker), "run-b");
    let held = worker.lock_cooldown_append().unwrap().unwrap();
    cut_and_wait(conn_rx, done_rx);

    let journal = super::journal(&worker);
    let fenced =
        super::cooldowns::fenced_append_route(&journal, "run-b", ("anthropic", "messages"));
    let synced = journal.sync_pending_cooldowns();
    assert_lock_lost(&fenced.unwrap_err(), "append-envelopes");
    assert_lock_lost(&synced.unwrap_err(), "sync-pending");
    assert_eq!(worker.head("run-b").unwrap().0, 1);
    assert_eq!(
        worker.pending_cooldown_runs().unwrap(),
        vec![("run-a".to_string(), 2)]
    );

    drop(held);
    let lost = worker.sync_pending_cooldowns_checked(
        None,
        &mut |_, _| unreachable!(),
        CooldownLockCheck::Lost,
    );
    assert_lock_lost(&lost.unwrap_err(), "sync-pending");
    let err = worker
        .sync_pending_cooldowns_checked(
            None,
            &mut |_, _| unreachable!(),
            CooldownLockCheck::Callback(&mut || Err(StoreError::UnknownHead { seq: 47 })),
        )
        .unwrap_err();
    super::assert_callback_unsupported(err);
    assert_eq!(journal.sync_pending_cooldowns().unwrap(), 1);
    assert_eq!(worker.pending_cooldown_runs().unwrap(), Vec::new());
}

#[test]
fn sync_pending_refuses_lost_cooldown_append_when_marker_deleted_before_tx() {
    let (served, conn_rx, done_rx) = serve_test_coord(
        |db| CoordMode {
            db_path: db.to_path_buf(),
            armed: AtomicBool::new(true),
        },
        3,
    );
    let client = served.client(Scope::Worker);
    let clone = client.clone();
    seed_pending_wait(&client, "run-a");
    let held_cd = client.lock_cooldown_append().unwrap().unwrap();
    cut_and_wait(conn_rx, done_rx);

    assert_lock_lost(
        &super::journal(&clone).sync_pending_cooldowns().unwrap_err(),
        "sync-pending",
    );
    drop(held_cd);
}

type FencedWaitOutcome = Result<(u64, u64, Vec<(u64, i64)>), StoreError>;

fn append_pg_fenced_wait(
    pg: &brokkr_store_pg::test_support::MockPgServer,
    store: &brokkr_store_pg::PgStore,
    coordination: &dyn CoordinationStore,
    run_id: &str,
    fence_routes: &[(&str, &str)],
) -> FencedWaitOutcome {
    use crate::body::{AppendReq, FenceReq, LockProof, LockSubject};
    use crate::server::dispatch::append;
    use crate::server::lock::LostLocks;
    use crate::wire::Text;

    let manifest = super::manifest("pg-fence");
    let started = super::started(run_id, &manifest);
    store
        .create_run_with_events(run_id, &manifest, std::slice::from_ref(&started))
        .unwrap();
    let wait = super::cooldowns::wait_after(&started);
    let stale = LockProof {
        subject: LockSubject::CooldownAppend,
        proof: Text(uuid::Uuid::nil()),
    };
    let (lost, _) = LostLocks::from_request(&[stale], &Default::default());
    {
        let mut db = pg.db.lock().unwrap();
        db.advisory_xact_locks.clear();
        db.cooldowns.clear();
    }
    append(
        crate::Ports {
            event_log: store,
            projections: store,
            coordination,
        },
        AppendReq {
            run_id: run_id.into(),
            head_seq: started.seq,
            head_hash: started.event_hash,
            envelopes: vec![wait.clone()],
            fence: Some(FenceReq {
                routes: fence_routes
                    .iter()
                    .map(|&(p, r)| (p.into(), r.into()))
                    .collect(),
                now: super::cooldowns::now(),
            }),
        },
        &lost,
    )?;
    assert_eq!(store.head(run_id).unwrap(), (wait.seq, wait.event_hash));
    let (coord, event, locks) = pg.fence_lock_connections();
    assert_eq!(coord, event);
    Ok((coord, event, locks))
}

#[test]
fn a_backend_whose_route_fence_skips_cooldown_append_passes_with_lost_cooldown_guard() {
    use brokkr_store::ports::LockProofLost;
    use brokkr_store_pg::test_support::{route_advisory_key, MockPgServer};
    use brokkr_store_pg::{PgCoordinationStore, PgStore};

    let pg = MockPgServer::start();
    let store = PgStore::connect(&pg.config()).unwrap();

    // Covered route batch passes on one PgStore even with a lost CooldownAppend guard.
    let (coord, event, same_locks) =
        append_pg_fenced_wait(&pg, &store, &store, "run-same", &[("openai", "responses")]).unwrap();
    assert_eq!(coord, event);
    assert_eq!(
        same_locks,
        vec![
            (coord, route_advisory_key("openai", "responses")),
            (coord, route_advisory_key("openai", "responses")),
        ]
    );

    // Uncovered wait route inside a shared fence refuses with LockProofLost and writes nothing.
    let err_uncovered = append_pg_fenced_wait(
        &pg,
        &store,
        &store,
        "run-uncovered",
        &[("anthropic", "messages")],
    )
    .unwrap_err();
    assert!(
        matches!(
            &err_uncovered,
            StoreError::Io(io) if io.get_ref().and_then(|s| s.downcast_ref::<LockProofLost>()).is_some()
        ),
        "expected LockProofLost for uncovered wait route, got: {err_uncovered:?}"
    );
    assert_eq!(store.head("run-uncovered").unwrap().0, 1);

    // Mixed standalone PgCoordinationStore refuses with MixedStoreHandles and writes nothing.
    let standalone_coord = PgCoordinationStore::connect(&pg.config()).unwrap();
    let err_mixed = append_pg_fenced_wait(
        &pg,
        &store,
        &standalone_coord,
        "run-mixed",
        &[("openai", "responses")],
    )
    .unwrap_err();
    assert!(matches!(
        err_mixed,
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::MixedStoreHandles)
    ));
    assert_eq!(store.head("run-mixed").unwrap().0, 1);
}

#[test]
fn split_server_with_http_coordination_refuses_fenced_wait_on_lost_cooldown_lock() {
    use brokkr_store::ports::{FsEventLog, SqliteProjectionStore};

    let upstream = Served::split();
    let dir = tempfile::tempdir().unwrap();
    let runs_dir = dir.path().join("runs");
    let backend = CapturedSplit {
        log: FsEventLog::open(&runs_dir).unwrap(),
        projections: SqliteProjectionStore::open(dir.path().join("index.db")).unwrap(),
        coordination: upstream.client(Scope::Worker),
    };
    let (served, conn_rx, done_rx) = backend.serve(dir, runs_dir.clone(), 1);
    let worker = served.client(Scope::Worker);
    let started = super::start(&super::journal(&worker), "run-split");
    let wait = super::cooldowns::wait_after(&started);

    let held_cd = worker.lock_cooldown_append().unwrap().unwrap();
    cut_and_wait(conn_rx, done_rx);

    let err = worker
        .append_clear_fenced(
            "run-split",
            &[("anthropic", "messages")],
            super::cooldowns::now(),
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                worker
                    .append_envelopes(
                        "run-split",
                        (started.seq, &started.event_hash),
                        std::slice::from_ref(&wait),
                    )
                    .map(|()| wait.clone())
            },
        )
        .unwrap_err();
    assert_lock_lost(&err, "append-envelopes");
    let fs_log = FsEventLog::open(&runs_dir).unwrap();
    assert_eq!(
        fs_log.head("run-split").unwrap(),
        (started.seq, started.event_hash)
    );
    drop(held_cd);
}

#[test]
fn synthetic_lost_cooldown_proof_does_not_leak_to_another_http_store() {
    let server_a = Served::split();
    let server_b = Served::split();
    let client_a = server_a.client(Scope::Worker);
    let client_a_clone = client_a.clone();
    let client_b = server_b.client(Scope::Worker);

    let started_a = super::start(&super::journal(&client_a), "run-a");
    let started_b = super::start(&super::journal(&client_b), "run-b");
    let wait_a = super::cooldowns::wait_after(&started_a);
    let wait_b = super::cooldowns::wait_after(&started_b);

    let mut b_append_ok = false;
    let err = client_a
        .append_clear_fenced_checked(
            "run-a",
            &[("anthropic", "messages")],
            super::cooldowns::now(),
            &mut |_, _| Ok(Vec::new()),
            CooldownLockCheck::Lost,
            &mut || {
                let b_lock = client_b.lock_cooldown_append().unwrap();
                assert!(b_lock.is_some());
                client_b
                    .append_envelopes(
                        "run-b",
                        (started_b.seq, &started_b.event_hash),
                        std::slice::from_ref(&wait_b),
                    )
                    .unwrap();
                drop(b_lock);
                assert_eq!(
                    client_b
                        .sync_pending_cooldowns(&mut |_, _| Ok(Vec::new()))
                        .unwrap(),
                    0
                );
                b_append_ok = true;
                client_a_clone
                    .append_envelopes(
                        "run-a",
                        (started_a.seq, &started_a.event_hash),
                        std::slice::from_ref(&wait_a),
                    )
                    .map(|()| wait_a.clone())
            },
        )
        .unwrap_err();
    assert!(b_append_ok);
    assert_eq!(
        client_b.head("run-b").unwrap(),
        (wait_b.seq, wait_b.event_hash)
    );
    assert_lock_lost(&err, "append-envelopes");
    assert_eq!(
        client_a.head("run-a").unwrap(),
        (started_a.seq, started_a.event_hash)
    );
}

struct MixedPgBackend {
    log: brokkr_store_pg::PgEventLog,
    projections: brokkr_store_pg::PgProjectionStore,
    coordination: brokkr_store_pg::PgCoordinationStore,
}

impl MixedPgBackend {
    fn ports(&self) -> crate::Ports<'_> {
        crate::Ports {
            event_log: &self.log,
            projections: &self.projections,
            coordination: &self.coordination,
        }
    }
}

fn split_pg() -> (
    brokkr_store_pg::test_support::MockPgServer,
    brokkr_store_pg::PgConfig,
    brokkr_store_pg::PgConfig,
) {
    use brokkr_store_pg::{test_support::MockPgServer, PgConfig};
    let pg = MockPgServer::start();
    let cfg_s1 = PgConfig::parse(&format!("{}?search_path=s1", pg.url())).unwrap();
    let cfg_s2 = PgConfig::parse(&format!("{}?search_path=s2", pg.url())).unwrap();
    (pg, cfg_s1, cfg_s2)
}

fn serve_pg(pg_store: brokkr_store_pg::PgStore) -> Served {
    let server = crate::Server::new(pg_store, config()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let runs_dir = dir.path().join("runs");
    Served::serving(server, dir, runs_dir, None)
}

#[test]
fn dispatch_reads_take_one_request_each_over_served_pg() {
    let pg = brokkr_store_pg::test_support::MockPgServer::start();
    let served = serve_pg(brokkr_store_pg::PgStore::connect(&pg.config()).unwrap());
    let admin = served.client(Scope::Admin);
    let lease = super::events::linked_dispatch_run(&admin);
    let entry = admin.queue_entry(lease.entry).unwrap();

    let read = served.client(Scope::Read);
    let before = served.requests();
    assert_eq!(read.list_active_run_ids().unwrap(), ["run-a"]);
    assert_eq!(read.find_run_by_claim_lease("1:worker").unwrap(), ["run-a"]);
    assert_eq!(read.list_active_queue().unwrap(), [entry]);
    assert_eq!(served.requests() - before, 3);
    admin
        .queue_spawn_port(lease.entry, lease.worker, lease.generation, "spawned")
        .unwrap();
    assert_eq!(read.list_active_queue().unwrap(), []);
}

#[test]
fn served_split_pg_store_fences_and_bumps_epochs_while_refusing_mixed_handles() {
    use brokkr_store::ports::{LockProofLost, NewEvent};
    use brokkr_store_pg::test_support::{route_advisory_key, route_epoch_subject};
    use brokkr_store_pg::PgStore;

    let (pg, cfg_s1, cfg_s2) = split_pg();

    // One split PgStore served over HTTP prepares route epochs and applies cooldowns
    // through the store-level operation that bumps the event-log epoch before COMMIT.
    let pg_store = PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_s1).unwrap();
    let served = serve_pg(pg_store);
    let client = served.client(Scope::Worker);
    let started = super::start(&super::journal(&client), "run-served-split");
    let phase = NewEvent {
        event_type: brokkr_core::envelope::EventType::PhaseEntered,
        payload: serde_json::json!({"phase": "served-split"}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:01Z",
    }
    .seal(
        "run-served-split",
        2,
        "ev-served-split-2".into(),
        &started.event_hash,
    );
    let client_for_cb = client.clone();
    let out = client
        .append_clear_fenced(
            "run-served-split",
            &[("openai", "responses")],
            super::cooldowns::now(),
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                client_for_cb
                    .append_envelopes(
                        "run-served-split",
                        (started.seq, &started.event_hash),
                        std::slice::from_ref(&phase),
                    )
                    .map(|()| phase.clone())
            },
        )
        .unwrap();
    assert_eq!(out.seq, 2);
    let subj = route_epoch_subject("openai", "responses");
    assert_eq!(
        pg.db
            .lock()
            .unwrap()
            .fence_epochs
            .get(&("s2".to_string(), subj)),
        Some(&1)
    );
    assert_eq!(client.head("run-served-split").unwrap().0, 2);

    // Served ApplyCooldowns with a durably committed pre-recorded wait (whose valid
    // window expired before clear_at) invalidates a dead split predecessor before
    // coordination COMMIT (removing the in-tenure event-log bump fails this test).
    let pred_store = PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_s1).unwrap();
    let pred_journal = super::journal(&pred_store);
    let _pred_started = super::start(&pred_journal, "run-served-cd");
    let pre_wait = append_expired_openai_wait(&pred_journal, "run-served-cd");
    assert_eq!(pre_wait.seq, 2);
    let route_key = route_advisory_key("openai", "responses");
    let pred_err = pred_journal
        .append_clear_fenced(
            "run-served-cd",
            &[("openai", "responses")],
            super::cooldowns::now(),
            &mut || {
                let conn = pg
                    .advisory_lock_holder(route_key)
                    .expect("predecessor holds route advisory lock");
                pg.kill_connection(conn);
                pg.wait_for_advisory_release(route_key);
                assert_eq!(
                    client
                        .apply_cooldowns("run-served-cd", std::slice::from_ref(&pre_wait))
                        .unwrap(),
                    1
                );
                pred_journal.append_event(
                    "run-served-cd",
                    NewEvent {
                        event_type: brokkr_core::envelope::EventType::PhaseEntered,
                        payload: serde_json::json!({"phase": "stale-after-served-cd"}),
                        causation_id: None,
                        attempt_id: None,
                        ts: "2026-12-10T00:00:02Z",
                    },
                )
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            &pred_err,
            StoreError::Io(io) if io.get_ref().and_then(|s| s.downcast_ref::<LockProofLost>()).is_some()
        ),
        "stale split predecessor must refuse after served ApplyCooldowns, got: {pred_err:?}"
    );
    assert_eq!(pred_journal.head("run-served-cd").unwrap().0, 2);
    drop(served);
}

fn append_expired_openai_wait<E, P, C>(
    journal: &brokkr_store::ports::Journal<E, P, C>,
    run_id: &str,
) -> brokkr_core::envelope::EventEnvelope
where
    E: EventLog,
    P: brokkr_store::ports::ProjectionStore,
    C: CoordinationStore,
{
    journal
        .append_event(
            run_id,
            brokkr_store::ports::NewEvent {
                event_type: brokkr_core::envelope::EventType::EffectFailed,
                payload: serde_json::json!({
                    "effect_id": "fx-pre",
                    "error": "rate limited",
                    "waits": [{
                        "provider": "openai",
                        "route": "responses",
                        "until": "2026-12-09T23:59:30Z",
                        "words": "limited",
                        "retry_after_seconds": 30,
                        "seconds": 30,
                        "rounds": 1
                    }]
                }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-09T23:59:00Z",
            },
        )
        .unwrap()
}

#[test]
fn served_mixed_handle_topology_is_refused() {
    use brokkr_store::TopologyRefusal;
    use brokkr_store_pg::{PgCoordinationStore, PgEventLog, PgProjectionStore};

    let (_pg, cfg_s1, cfg_s2) = split_pg();
    let mixed = MixedPgBackend {
        log: PgEventLog::connect(&cfg_s2).unwrap(),
        projections: PgProjectionStore::connect(&cfg_s2).unwrap(),
        coordination: PgCoordinationStore::connect(&cfg_s1).unwrap(),
    };
    let mixed_err = crate::Server::with_ports(mixed, MixedPgBackend::ports, config())
        .err()
        .expect("mixed PG handles must be refused by Server::with_ports");
    assert!(matches!(
        mixed_err,
        HttpStoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles)
    ));
}

#[test]
fn http_store_refuses_nested_route_fence_before_inner_write() {
    use brokkr_store::TopologyRefusal;
    use brokkr_store_pg::test_support::MockPgServer;
    use brokkr_store_pg::{PgConfig, PgStore};

    let pg = MockPgServer::start();
    let cfg = PgConfig::parse(&pg.url()).unwrap();
    let pg_store = PgStore::connect(&cfg).unwrap();
    let served = serve_pg(pg_store);
    let client = served.client(Scope::Worker);
    let client2 = served.client(Scope::Worker);
    let j = super::journal(&client);
    let started = super::start(&j, "run-http-nest");
    // Cool outer route X (`openai`/`responses`) while leaving inner route Y (`anthropic`/`messages`) clear.
    let cool_x = super::cooldowns::wait_after(&started);
    client
        .apply_cooldowns("run-http-nest", std::slice::from_ref(&cool_x))
        .unwrap();
    let phase = super::next(
        &started,
        brokkr_core::envelope::EventType::PhaseEntered,
        serde_json::json!({"phase": "nested-bypass"}),
    );

    let queries_before = pg.db.lock().unwrap().queries.len();
    let outer_err = client
        .append_clear_fenced(
            "run-http-nest",
            &[("openai", "responses")],
            super::cooldowns::now(),
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                // Same client nested call on Y must refuse NestedRouteFence before any request leaves.
                let inner_same = client
                    .append_clear_fenced(
                        "run-http-nest",
                        &[("anthropic", "messages")],
                        super::cooldowns::now(),
                        &mut |_, _| Ok(Vec::new()),
                        &mut || {
                            client
                                .append_envelopes(
                                    "run-http-nest",
                                    (started.seq, &started.event_hash),
                                    std::slice::from_ref(&phase),
                                )
                                .map(|()| phase.clone())
                        },
                    )
                    .unwrap_err();
                assert!(
                    matches!(
                        inner_same,
                        StoreError::UnsupportedTopology(TopologyRefusal::NestedRouteFence)
                    ),
                    "nested HttpStore fence on same client must refuse NestedRouteFence, got: {inner_same:?}"
                );
                // Second HttpStore handle on the same thread must also refuse NestedRouteFence.
                let inner_other = client2
                    .append_clear_fenced(
                        "run-http-nest",
                        &[("anthropic", "messages")],
                        super::cooldowns::now(),
                        &mut |_, _| Ok(Vec::new()),
                        &mut || unreachable!("inner nested callback must not run"),
                    )
                    .unwrap_err();
                assert!(
                    matches!(
                        inner_other,
                        StoreError::UnsupportedTopology(TopologyRefusal::NestedRouteFence)
                    ),
                    "nested HttpStore fence across handles must refuse NestedRouteFence, got: {inner_other:?}"
                );
                Err(inner_same)
            },
        )
        .unwrap_err();
    assert!(matches!(
        outer_err,
        StoreError::UnsupportedTopology(TopologyRefusal::NestedRouteFence)
    ));
    assert_eq!(
        pg.db.lock().unwrap().queries.len(),
        queries_before,
        "no HTTP request may reach the served PgStore when nesting is refused"
    );
    assert_eq!(client.head("run-http-nest").unwrap().0, 1);
    drop(served);
}
