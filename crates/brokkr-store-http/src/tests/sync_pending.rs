//! Chunked cool-down sync recovery, adaptive preflight, and partial-commit
//! tests (decision 0156 rulings 4 and 5).

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use brokkr_store::ports::{
    CoordinationStore, FsEventLog, PortLock, PortLockOutcome, SqliteCoordinationStore,
    SqliteProjectionStore,
};
use brokkr_store::StoreError;

use super::cooldowns::{seed_wait_pending_ports, seed_wait_pending_runs};
use crate::body::Refusal;
use crate::server::{http, Reply, Server};
use crate::{HttpStore, HttpStoreError, Scope};

mod recovery;

type SharedSplit = (FsEventLog, SqliteProjectionStore, SqliteCoordinationStore);

fn shared_ports(s: &SharedSplit) -> crate::Ports<'_> {
    crate::Ports {
        event_log: &s.0,
        projections: &s.1,
        coordination: &s.2,
    }
}

fn always_lock(_: &SharedSplit, _: &str) -> Result<PortLockOutcome, StoreError> {
    Ok(PortLockOutcome::Acquired(PortLock::checked(|| {}, || true)))
}

fn strip_body_max_header(head: &[u8]) -> String {
    let mut filtered = String::new();
    for line in String::from_utf8_lossy(head).split_inclusive("\r\n") {
        if !line.to_ascii_lowercase().starts_with("x-brokkr-body-max:") {
            filtered.push_str(line);
        }
    }
    filtered
}

fn proxy_one_connection(client: TcpStream, upstream: SocketAddr) {
    let Ok(up) = TcpStream::connect(upstream) else {
        return;
    };
    let (mut c_r, mut c_w) = (client.try_clone().unwrap(), client);
    let (mut u_r, mut u_w) = (up.try_clone().unwrap(), up);
    let forward = thread::spawn(move || {
        let _ = std::io::copy(&mut c_r, &mut u_w);
        let _ = u_w.shutdown(Shutdown::Write);
    });
    if let Some((head, rest)) = super::read_head(&mut u_r) {
        let _ = c_w.write_all(strip_body_max_header(&head).as_bytes());
        let _ = c_w.write_all(&rest);
        let _ = std::io::copy(&mut u_r, &mut c_w);
    }
    let _ = c_w.shutdown(Shutdown::Both);
    let _ = forward.join();
}

pub(super) fn spawn_tcp_loop(
    handler: impl Fn(TcpStream) + Send + Sync + 'static,
) -> (SocketAddr, Arc<AtomicBool>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let handler = Arc::new(handler);
    let handle = thread::spawn(move || {
        let mut conns = Vec::new();
        for incoming in listener.incoming() {
            if stop_srv.load(Ordering::SeqCst) {
                break;
            }
            let Ok(client) = incoming else { break };
            let h = Arc::clone(&handler);
            conns.push(thread::spawn(move || h(client)));
        }
        for conn in conns {
            let _ = conn.join();
        }
    });
    (addr, stop, handle)
}

fn spawn_header_stripping_proxy(
    upstream: SocketAddr,
) -> (SocketAddr, Arc<AtomicBool>, JoinHandle<()>) {
    spawn_tcp_loop(move |client| proxy_one_connection(client, upstream))
}

pub(super) fn serve_headerless<B: Send>(
    server: &Server<B>,
    mut stream: TcpStream,
    body_max: usize,
) {
    let Some((head, body)) = super::read_request(&mut stream) else {
        return;
    };
    let mut whole = head;
    whole.extend_from_slice(&body);
    let mut bytes = whole.as_slice();
    match http::read_request(&mut bytes, body_max, |_| false) {
        Ok(req) => match server.answer(&req, uuid::Uuid::new_v4()) {
            Reply::Whole(status, body) => {
                let _ = http::write_answer(&mut stream, status, &body, None);
            }
            Reply::Held(_) | Reply::Stream(..) => unreachable!(),
        },
        Err(unread) => {
            let (status, text) = unread.answer();
            let body = serde_json::to_vec(&Refusal {
                refusal: text.to_owned(),
            })
            .unwrap();
            let _ = http::write_answer(&mut stream, status, &body, None);
        }
    }
}

struct SwitchingSyncHarness {
    dir: tempfile::TempDir,
    addr: SocketAddr,
    mode: Arc<AtomicUsize>,
    drop_next: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SwitchingSyncHarness {
    fn open_ports(dir: &std::path::Path) -> SharedSplit {
        (
            FsEventLog::open(dir.join("runs")).unwrap(),
            SqliteProjectionStore::open(dir.join("index.db")).unwrap(),
            SqliteCoordinationStore::open(dir.join("queue.db")).unwrap(),
        )
    }

    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let make = |body_max: Option<usize>, lock: bool| {
            let cfg = match body_max {
                Some(b) => super::config().with_body_max(b).unwrap(),
                None => super::config(),
            };
            let srv = Server::with_ports(Self::open_ports(dir.path()), shared_ports, cfg).unwrap();
            Arc::new(if lock {
                srv.with_run_lock_for_test(always_lock)
            } else {
                srv
            })
        };
        let servers = [
            make(None, true),
            make(Some(128 * 1024), false),
            make(Some(128), true),
            make(Some(64), true),
            make(Some(64), false),
            make(Some(224), true),
            make(Some(176), true),
        ];
        let mode = Arc::new(AtomicUsize::new(0));
        let drop_next = Arc::new(AtomicBool::new(false));
        let mode_srv = Arc::clone(&mode);
        let drop_srv = Arc::clone(&drop_next);
        let (addr, stop, handle) = spawn_tcp_loop(move |stream| {
            if drop_srv.swap(false, Ordering::SeqCst) {
                return;
            }
            let current = mode_srv.load(Ordering::SeqCst);
            match (current, servers.get(current)) {
                (4, Some(srv)) => serve_headerless(srv, stream, 64),
                (_, Some(srv)) => srv.connection(stream),
                (_, None) => super::serve_bare_413(stream, "bare probe 413"),
            }
        });
        Self {
            dir,
            addr,
            mode,
            drop_next,
            stop,
            handle: Some(handle),
        }
    }

    fn connect(&self) -> HttpStore {
        HttpStore::connect(
            &format!("http://127.0.0.1:{}", self.addr.port()),
            super::token(Scope::Worker),
        )
        .unwrap()
    }

    fn ports(&self) -> SharedSplit {
        Self::open_ports(self.dir.path())
    }
}

impl Drop for SwitchingSyncHarness {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Drive a one-shot server with a request whose body arrives in two writes,
/// proving it consumes the whole request before it replies.
fn assert_consumes_whole_request_before_reply(serve: impl FnOnce(TcpStream) + Send + 'static) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        serve(stream);
    });
    let mut client = TcpStream::connect(addr).unwrap();
    client
        .set_read_timeout(Some(std::time::Duration::from_millis(100)))
        .unwrap();
    let body = "x".repeat(1024);
    let head = format!(
        "POST /v1/cooldown/sync-pending HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    client.write_all(head.as_bytes()).unwrap();
    client.write_all(&body.as_bytes()[..512]).unwrap();
    let mut buf = [0u8; 64];
    let early = client.read(&mut buf).unwrap_err();
    assert!(
        matches!(
            early.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
        "the server replied before consuming the whole request: {early:?}"
    );
    client.write_all(&body.as_bytes()[512..]).unwrap();
    let response = read_reply(&mut client);
    assert!(
        response.starts_with(b"HTTP/1.1 413 "),
        "{}",
        String::from_utf8_lossy(&response)
    );
    serving.join().unwrap();
}

/// Reads the server's whole reply, waiting at most two seconds for each read.
fn read_reply(client: &mut TcpStream) -> Vec<u8> {
    client
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let mut response = Vec::new();
    client.read_to_end(&mut response).unwrap();
    response
}

#[test]
fn a_bare_413_server_consumes_the_whole_request_before_replying() {
    assert_consumes_whole_request_before_reply(|stream| super::serve_bare_413(stream, "bare 413"));
}

#[test]
fn a_headerless_413_server_consumes_the_whole_request_before_replying() {
    let local = super::Local::new();
    let server = Server::new(local.ports, super::config().with_body_max(64).unwrap()).unwrap();
    assert_consumes_whole_request_before_reply(move |stream| serve_headerless(&server, stream, 64));
}

#[test]
fn a_bare_413_server_leaves_a_truncated_request_unanswered() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        super::serve_bare_413(stream, "bare 413");
    });
    let mut client = TcpStream::connect(addr).unwrap();
    client
        .write_all(
            b"POST /v1/cooldown/sync-pending HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 10\r\n\r\nshort",
        )
        .unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    let response = read_reply(&mut client);
    assert!(
        response.is_empty(),
        "{}",
        String::from_utf8_lossy(&response)
    );
    serving.join().unwrap();
}

#[test]
fn sync_pending_runs_recovers_stale_cached_body_max_on_shrink() {
    let harness = SwitchingSyncHarness::start();
    let (log, _, coord) = harness.ports();

    let huge_runs: Vec<String> = (0..100_000)
        .map(|i| format!("run-{i:06}-{}", "s".repeat(109)))
        .collect();
    assert_eq!(
        harness
            .connect()
            .sync_pending_cooldowns_for(Some(&[huge_runs[1].clone()]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        0
    );

    // Stale 64 MiB cache vs restarted 128 KiB server on a >12 MiB batch
    // (exceeds 64 KiB DRAIN_MAX so stale upload hits a transport reset).
    seed_wait_pending_ports(
        &log,
        &coord,
        &[huge_runs[0].as_str(), huge_runs[99_999].as_str()],
        "dead-shrink-huge",
    );
    let client_huge = harness.connect();
    let _ = client_huge.pending_cooldown_runs().unwrap();
    harness.mode.store(1, Ordering::SeqCst);
    assert_eq!(
        client_huge
            .sync_pending_cooldowns_for(Some(&huge_runs), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );
    assert_eq!(coord.pending_cooldown_runs().unwrap(), Vec::new());

    // Stale 128B cache vs restarted 64B server: small batch heals via 413
    // replan; oversized singleton returns typed BodyTooLarge; multi-chunk
    // locked preflight reprobes cleanly on 413.
    let run_a = format!("run-{}", "a".repeat(28));
    let run_b = format!("run-{}", "b".repeat(28));
    let run_c = format!("run-{}", "c".repeat(28));
    let run_d = format!("run-{}", "d".repeat(28));
    let oversized = "r".repeat(50);

    harness.mode.store(2, Ordering::SeqCst);
    seed_wait_pending_ports(&log, &coord, &[&run_a, &run_b], "dead-shrink-pair");
    let client_pair = harness.connect();
    let _ = client_pair.pending_cooldown_runs().unwrap();
    let client_single = harness.connect();
    let _ = client_single.pending_cooldown_runs().unwrap();
    // A held proof adds 112 bytes to each request.
    harness.mode.store(5, Ordering::SeqCst);
    let client_preflight = harness.connect();
    let _ = client_preflight.pending_cooldown_runs().unwrap();
    let lock_a = match client_preflight.try_lock_run(&run_a).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_a, got {other:?}"),
    };

    harness.mode.store(3, Ordering::SeqCst);
    assert_eq!(
        client_pair
            .sync_pending_cooldowns_for(Some(&[run_a.clone(), run_b.clone()]), &mut |_, _| {
                Ok(Vec::new())
            })
            .unwrap(),
        2
    );
    assert_eq!(coord.pending_cooldown_runs().unwrap(), Vec::new());

    let single_err = client_single
        .sync_pending_cooldowns_for(Some(&[oversized]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(
            super::http_refusal(&single_err),
            Some(HttpStoreError::BodyTooLarge {
                op: "sync-pending",
                bytes: 82,
                body_max: Some(64),
            })
        ),
        "{single_err:?}"
    );

    seed_wait_pending_ports(&log, &coord, &[&run_c], "dead-shrink-preflight");
    harness.mode.store(6, Ordering::SeqCst);
    let pf_err = client_preflight
        .sync_pending_cooldowns_for(Some(&[run_a, run_b, run_c.clone(), run_d]), &mut |_, _| {
            Ok(Vec::new())
        })
        .unwrap_err();
    assert!(
        matches!(
            super::http_refusal(&pf_err),
            Some(HttpStoreError::LockLost("sync-pending"))
        ),
        "{pf_err:?}"
    );
    assert_eq!(coord.pending_cooldown_runs().unwrap(), vec![(run_c, 2)]);
    drop(lock_a);
}

#[test]
fn sync_pending_runs_recovers_stale_cached_body_max_on_headerless_413() {
    let harness = SwitchingSyncHarness::start();
    let (log, _, coord) = harness.ports();
    let oversized = "r".repeat(50);

    let client_hl_pair = harness.connect();
    let _ = client_hl_pair.pending_cooldown_runs().unwrap();
    let client_hl_single = harness.connect();
    let _ = client_hl_single.pending_cooldown_runs().unwrap();
    let client_hl_reset = harness.connect();
    let _ = client_hl_reset.pending_cooldown_runs().unwrap();
    let client_dead_probe = harness.connect();
    let _ = client_dead_probe.pending_cooldown_runs().unwrap();

    harness.mode.store(4, Ordering::SeqCst);
    let run_h1 = format!("run-{}", "h".repeat(28));
    let run_h2 = format!("run-{}", "i".repeat(28));
    seed_wait_pending_ports(&log, &coord, &[&run_h1, &run_h2], "dead-hl-stale");
    assert_eq!(
        client_hl_pair
            .sync_pending_cooldowns_for(Some(&[run_h1.clone(), run_h2.clone()]), &mut |_, _| {
                Ok(Vec::new())
            })
            .unwrap(),
        2
    );

    let hl_single_err = client_hl_single
        .sync_pending_cooldowns_for(Some(&[oversized]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert!(matches!(
        super::http_refusal(&hl_single_err),
        Some(HttpStoreError::BodyTooLarge {
            op: "sync-pending",
            bytes: 82,
            body_max: None,
        })
    ));

    let run_r1 = format!("run-{}", "p".repeat(28));
    let run_r2 = format!("run-{}", "q".repeat(28));
    seed_wait_pending_ports(&log, &coord, &[&run_r1, &run_r2], "dead-hl-reset");
    harness.drop_next.store(true, Ordering::SeqCst);
    assert_eq!(
        client_hl_reset
            .sync_pending_cooldowns_for(Some(&[run_r1, run_r2]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );

    harness.mode.store(7, Ordering::SeqCst);
    harness.drop_next.store(true, Ordering::SeqCst);
    let dead_err = client_dead_probe
        .sync_pending_cooldowns_for(Some(&[run_h1, run_h2]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert!(matches!(
        super::http_refusal(&dead_err),
        Some(HttpStoreError::BodyTooLarge {
            op: "sync-pending",
            body_max: None,
            ..
        })
    ));
}

struct AdaptiveLockSplit {
    split: super::Split,
    alive_b: Arc<AtomicBool>,
    run_b: String,
}

fn adaptive_lock_ports(s: &AdaptiveLockSplit) -> crate::Ports<'_> {
    super::split_ports(&s.split)
}

fn adaptive_lock_run(s: &AdaptiveLockSplit, run_id: &str) -> Result<PortLockOutcome, StoreError> {
    let alive = if run_id == s.run_b {
        Arc::clone(&s.alive_b)
    } else {
        Arc::new(AtomicBool::new(true))
    };
    Ok(PortLockOutcome::Acquired(PortLock::checked(
        || {},
        move || alive.load(Ordering::SeqCst),
    )))
}

#[test]
fn sync_pending_runs_adaptive_preflights_locks_and_mixed_batch_before_writing() {
    let run_a = format!("run-{}", "a".repeat(28));
    let run_b = format!("run-{}", "b".repeat(28));
    let oversized = "\"".repeat(128);
    let alive_b = Arc::new(AtomicBool::new(true));
    let split = super::Split::new();
    let path = split._dir.as_ref().unwrap().path().join("queue.db");
    seed_wait_pending_runs(&split, &[&run_a, &run_b], "dead-adaptive-preflight");
    split
        .coordination
        .mark_cooldown_pending_writer(&oversized, 2, "dead-adaptive-preflight")
        .unwrap();

    let srv = Server::with_ports(
        AdaptiveLockSplit {
            split,
            alive_b: Arc::clone(&alive_b),
            run_b: run_b.clone(),
        },
        adaptive_lock_ports,
        super::config().with_body_max(278).unwrap(),
    )
    .unwrap()
    .with_run_lock_for_test(adaptive_lock_run);
    let served = super::Served::from_server(srv, path.clone());
    let (proxy_addr, proxy_stop, proxy_handle) = spawn_header_stripping_proxy(served.addr);
    let proxy_url = format!("http://127.0.0.1:{}", proxy_addr.port());

    let mut expected = vec![
        (run_a.clone(), 2),
        (run_b.clone(), 2),
        (oversized.clone(), 2),
    ];
    expected.sort();
    let check = SqliteCoordinationStore::open(&path).unwrap();

    let fresh = HttpStore::connect(&proxy_url, super::token(Scope::Worker)).unwrap();
    let mixed_err = fresh
        .sync_pending_cooldowns_for(
            Some(&[run_a.clone(), oversized.clone(), run_b.clone()]),
            &mut |_, _| Ok(Vec::new()),
        )
        .unwrap_err();
    assert!(matches!(
        super::http_refusal(&mixed_err),
        Some(HttpStoreError::BodyTooLarge {
            op: "sync-pending",
            bytes: 288,
            body_max: None,
        })
    ));
    let mut pending = check.pending_cooldown_runs().unwrap();
    pending.sort();
    assert_eq!(pending, expected);

    let locked = HttpStore::connect(&proxy_url, super::token(Scope::Worker)).unwrap();
    let _la = match locked.try_lock_run(&run_a).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_a, got {other:?}"),
    };
    let lb = match locked.try_lock_run(&run_b).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_b, got {other:?}"),
    };
    alive_b.store(false, Ordering::SeqCst);
    super::cooldowns::assert_lost_pair(&locked, &run_a, &run_b);
    let mut pending = check.pending_cooldown_runs().unwrap();
    pending.sort();
    assert_eq!(pending, expected);

    drop(lb);
    assert_eq!(
        locked
            .sync_pending_cooldowns_for(Some(&[run_a, run_b]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );
    assert_eq!(check.pending_cooldown_runs().unwrap(), vec![(oversized, 2)]);

    drop(_la);
    proxy_stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(proxy_addr);
    proxy_handle.join().unwrap();
}

struct FlakyLockSplit {
    split: super::Split,
    path: std::path::PathBuf,
    run_b: String,
}

fn flaky_lock_ports(s: &FlakyLockSplit) -> crate::Ports<'_> {
    super::split_ports(&s.split)
}

fn flaky_lock_run(s: &FlakyLockSplit, run_id: &str) -> Result<PortLockOutcome, StoreError> {
    if run_id == s.run_b {
        // Lose the second lock precisely when the first marker has
        // cleared. A relay may add any number of read-only checks.
        let observer = SqliteCoordinationStore::open(&s.path)?;
        Ok(PortLockOutcome::Acquired(PortLock::checked(
            || {},
            move || {
                observer
                    .pending_cooldown_runs()
                    .is_ok_and(|runs| runs.len() == 2)
            },
        )))
    } else {
        Ok(PortLockOutcome::Acquired(PortLock::checked(|| {}, || true)))
    }
}

fn start_flaky_partial_server(run_a: &str, run_b: &str, writer: &str) -> super::Served {
    let split = super::Split::new();
    let path = split._dir.as_ref().unwrap().path().join("queue.db");
    seed_wait_pending_runs(&split, &[run_a, run_b], writer);
    let srv = Server::with_ports(
        FlakyLockSplit {
            split,
            path: path.clone(),
            run_b: run_b.to_string(),
        },
        flaky_lock_ports,
        super::config().with_body_max(278).unwrap(),
    )
    .unwrap()
    .with_run_lock_for_test(flaky_lock_run);
    super::Served::from_server(srv, path)
}

fn assert_partial_lock_lost(err: &StoreError) {
    assert!(
        matches!(
            super::http_refusal(err),
            Some(HttpStoreError::PartialSync {
                committed: 1,
                chunks: 1,
                source,
            }) if matches!(
                super::http_refusal(source),
                Some(HttpStoreError::LockLost("sync-pending"))
            )
        ),
        "{err:?}"
    );
}

#[test]
fn sync_pending_runs_reports_partial_commit_when_later_chunk_fails_and_relays_it() {
    let run_a = format!("run-{}", "a".repeat(28));
    let run_b = format!("run-{}", "b".repeat(28));
    let upstream = start_flaky_partial_server(&run_a, &run_b, "dead-partial");

    let direct = upstream.client(Scope::Worker);
    let _ = direct.pending_cooldown_runs().unwrap();
    let _la = match direct.try_lock_run(&run_a).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_a, got {other:?}"),
    };
    let lb = match direct.try_lock_run(&run_b).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_b, got {other:?}"),
    };
    let err = direct
        .sync_pending_cooldowns_for(Some(&[run_a, run_b.clone()]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert_partial_lock_lost(&err);
    drop(lb);
    let check = SqliteCoordinationStore::open(&upstream.path).unwrap();
    assert_eq!(check.pending_cooldown_runs().unwrap(), vec![(run_b, 2)]);

    let run_c = format!("run-{}", "c".repeat(28));
    let run_d = format!("run-{}", "d".repeat(28));
    let up2 = start_flaky_partial_server(&run_c, &run_d, "dead-partial-relay");
    let up_client = up2.client(Scope::Worker);
    let _lc = match up_client.try_lock_run(&run_c).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_c, got {other:?}"),
    };
    let _ld = match up_client.try_lock_run(&run_d).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_d, got {other:?}"),
    };
    let relay = super::Served::from_server(
        Server::new(up_client, super::config()).unwrap(),
        up2.path.clone(),
    );
    let relayed_err = relay
        .client(Scope::Worker)
        .sync_pending_cooldowns_for(Some(&[run_c, run_d]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert_partial_lock_lost(&relayed_err);
}

fn proxy_bounded_connection(
    mut client: TcpStream,
    upstream: SocketAddr,
    limit: usize,
    reset: bool,
) {
    let Some((head, body)) = super::read_request(&mut client) else {
        return;
    };
    if body.len() > limit {
        if !reset {
            super::write_bare_413(client, "proxy body too large");
        }
        return;
    }
    let Ok(mut up) = TcpStream::connect(upstream) else {
        return;
    };
    let _ = up.write_all(&head);
    let _ = up.write_all(&body);
    let _ = up.shutdown(Shutdown::Write);
    let _ = std::io::copy(&mut up, &mut client);
    let _ = client.shutdown(Shutdown::Both);
}

fn assert_sync_transport_err(err: &StoreError) {
    assert!(
        matches!(
            super::http_refusal(err),
            Some(HttpStoreError::Transport {
                op: "sync-pending",
                ..
            })
        ),
        "{err:?}"
    );
}

fn assert_proxy_reset_cases(
    client: &HttpStore,
    proxy_url: &str,
    runs: &[String],
    oversized: &str,
    check: &SqliteCoordinationStore,
) {
    let _ = client.pending_cooldown_runs().unwrap();
    assert_eq!(
        client
            .sync_pending_cooldowns_for(Some(&runs[4..8]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        4
    );

    let fresh_reset = HttpStore::connect(proxy_url, super::token(Scope::Worker)).unwrap();
    assert_eq!(
        fresh_reset
            .sync_pending_cooldowns_for(Some(&runs[8..10]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );

    let _ = client.pending_cooldown_runs().unwrap();
    let single_err = client
        .sync_pending_cooldowns_for(Some(&[oversized.to_string()]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert_sync_transport_err(&single_err);

    let _ = client.pending_cooldown_runs().unwrap();
    let mixed_err = client
        .sync_pending_cooldowns_for(
            Some(&[runs[10].clone(), oversized.to_string()]),
            &mut |_, _| Ok(Vec::new()),
        )
        .unwrap_err();
    assert_sync_transport_err(&mixed_err);
    assert_eq!(
        check.pending_cooldown_runs().unwrap(),
        vec![(runs[10].clone(), 2)]
    );
}

#[test]
fn sync_pending_runs_adapts_behind_smaller_proxy_whose_origin_advertises_larger_bound() {
    let split = super::Split::new();
    let path = split._dir.as_ref().unwrap().path().join("queue.db");
    let runs: Vec<String> = (b'a'..=b'k')
        .map(|ch| format!("run-{}", (ch as char).to_string().repeat(28)))
        .collect();
    let run_refs: Vec<&str> = runs.iter().map(String::as_str).collect();
    let oversized = "r".repeat(50);

    seed_wait_pending_runs(&split, &run_refs, "dead-proxy-reprobe");
    // Origin advertises body_max=128 on every 200 (including the 30B probe),
    // while the proxy in front enforces 64B without x-brokkr-body-max.
    let origin = super::Served::from_server(
        Server::with_ports(
            split,
            super::split_ports,
            super::config().with_body_max(128).unwrap(),
        )
        .unwrap(),
        path.clone(),
    );
    let reset_mode = Arc::new(AtomicBool::new(false));
    let reset_srv = Arc::clone(&reset_mode);
    let upstream_addr = origin.addr;
    let (proxy_addr, proxy_stop, proxy_handle) = spawn_tcp_loop(move |client| {
        proxy_bounded_connection(client, upstream_addr, 64, reset_srv.load(Ordering::SeqCst));
    });
    let proxy_url = format!("http://127.0.0.1:{}", proxy_addr.port());
    let check = SqliteCoordinationStore::open(&path).unwrap();

    // 1. Cached origin bound (128B) behind 64B headerless-413 proxy must NOT
    // re-trust the origin's 128B probe header; both batches reconcile cleanly.
    let client = HttpStore::connect(&proxy_url, super::token(Scope::Worker)).unwrap();
    let _ = client.pending_cooldown_runs().unwrap();
    assert_eq!(
        client
            .sync_pending_cooldowns_for(Some(&runs[0..2]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );
    assert_eq!(
        client
            .sync_pending_cooldowns_for(Some(&runs[2..4]), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        2
    );

    // 2. Singleton exceeding the 64B proxy (82B <= origin 128B) returns typed
    // BodyTooLarge with body_max: None rather than looping or bare Status(413).
    let _ = client.pending_cooldown_runs().unwrap();
    let single_err = client
        .sync_pending_cooldowns_for(Some(std::slice::from_ref(&oversized)), &mut |_, _| {
            Ok(Vec::new())
        })
        .unwrap_err();
    let refusal = super::http_refusal(&single_err).unwrap();
    assert!(
        matches!(
            refusal,
            HttpStoreError::BodyTooLarge {
                op: "sync-pending",
                bytes: 82,
                body_max: None,
            }
        ),
        "{refusal:?}"
    );

    // 3. Switch proxy to TCP reset on >64B and verify adaptive transport recovery.
    reset_mode.store(true, Ordering::SeqCst);
    assert_proxy_reset_cases(&client, &proxy_url, &runs, &oversized, &check);

    proxy_stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(proxy_addr);
    proxy_handle.join().unwrap();
}

fn proxy_drop_after_commit(
    mut client: TcpStream,
    upstream: SocketAddr,
    write_count: &AtomicUsize,
    drop_at: &AtomicUsize,
    kill_lock: &AtomicBool,
    alive: &AtomicBool,
) {
    let Some((head, body)) = super::read_request(&mut client) else {
        return;
    };
    let is_non_empty_runs = matches!(
        serde_json::from_slice::<crate::body::RequestBody<crate::body::SyncPendingReq>>(&body),
        Ok(req) if matches!(&req.body.scope, crate::body::SyncPendingScope::Runs(runs) if !runs.is_empty())
    );
    let Ok(mut up) = TcpStream::connect(upstream) else {
        return;
    };
    let _ = up.write_all(&head);
    let _ = up.write_all(&body);
    if is_non_empty_runs {
        let n = write_count.fetch_add(1, Ordering::SeqCst) + 1;
        if n == drop_at.load(Ordering::SeqCst) {
            // Drain upstream's 200 response so SQLite has definitely committed,
            // then close the client socket without forwarding the answer.
            let mut sink = Vec::new();
            let _ = up.read_to_end(&mut sink);
            assert!(
                sink.starts_with(b"HTTP/1.1 200"),
                "{:?}",
                String::from_utf8_lossy(&sink)
            );
            if kill_lock.swap(false, Ordering::SeqCst) {
                alive.store(false, Ordering::SeqCst);
            }
            let _ = client.shutdown(Shutdown::Both);
            return;
        }
    }
    let mut c_r = client.try_clone().unwrap();
    let u_w = up.try_clone().unwrap();
    let watch = thread::spawn(move || {
        let mut sink = [0u8; 64];
        while matches!(c_r.read(&mut sink), Ok(n) if n > 0) {}
        let _ = u_w.shutdown(Shutdown::Both);
    });
    let _ = std::io::copy(&mut up, &mut client);
    let _ = client.shutdown(Shutdown::Both);
    let _ = watch.join();
}

#[test]
fn sync_pending_runs_does_not_resend_or_undercount_after_post_commit_transport_loss() {
    let runs: Vec<String> = (b'a'..=b'f')
        // The last write carries its own proof. Keep all six writes
        // singletons under the same bound, including the unlocked writes.
        .map(|ch| {
            format!(
                "run-{}",
                (ch as char)
                    .to_string()
                    .repeat(if ch == b'f' { 28 } else { 124 })
            )
        })
        .collect();
    let run_refs: Vec<&str> = runs.iter().map(String::as_str).collect();
    let alive_f = Arc::new(AtomicBool::new(true));

    let split = super::Split::new();
    let path = split._dir.as_ref().unwrap().path().join("queue.db");
    seed_wait_pending_runs(&split, &run_refs, "dead-commit-drop");
    let served = super::Served::from_server(
        Server::with_ports(
            AdaptiveLockSplit {
                split,
                alive_b: Arc::clone(&alive_f),
                run_b: runs[5].clone(),
            },
            adaptive_lock_ports,
            super::config().with_body_max(176).unwrap(),
        )
        .unwrap()
        .with_run_lock_for_test(adaptive_lock_run),
        path.clone(),
    );

    let write_count = Arc::new(AtomicUsize::new(0));
    let drop_on_write = Arc::new(AtomicUsize::new(0));
    let kill_lock = Arc::new(AtomicBool::new(false));
    let (wc_c, drop_c, kill_c, alive_c) = (
        Arc::clone(&write_count),
        Arc::clone(&drop_on_write),
        Arc::clone(&kill_lock),
        Arc::clone(&alive_f),
    );
    let upstream_addr = served.addr;
    let (addr, stop, handle) = spawn_tcp_loop(move |client| {
        proxy_drop_after_commit(client, upstream_addr, &wc_c, &drop_c, &kill_c, &alive_c);
    });

    let url = format!("http://127.0.0.1:{}", addr.port());
    let client = HttpStore::connect(&url, super::token(Scope::Worker)).unwrap();
    let _ = client.pending_cooldown_runs().unwrap();
    let check = SqliteCoordinationStore::open(&path).unwrap();

    // 1. Chunk 0 (run_a) commits then loses its response: surfaces Transport
    // honestly rather than resending run_a (returns 0) and returning Ok(1).
    drop_on_write.store(1, Ordering::SeqCst);
    let err1 = client
        .sync_pending_cooldowns_for(Some(&runs[0..2]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert_sync_transport_err(&err1);
    let pending_after_1 = check.pending_cooldown_runs().unwrap();
    assert!(!pending_after_1.iter().any(|(r, _)| r == &runs[0]));
    assert!(pending_after_1.iter().any(|(r, _)| r == &runs[1]));

    // 2. Chunk 0 succeeds; chunk 1 commits then loses its response: reports
    // PartialSync { committed: 1, chunks: 1, source: Transport }.
    drop_on_write.store(3, Ordering::SeqCst);
    let err2 = client
        .sync_pending_cooldowns_for(Some(&runs[2..5]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(
            super::http_refusal(&err2),
            Some(HttpStoreError::PartialSync {
                committed: 1,
                chunks: 1,
                source,
            }) if matches!(
                super::http_refusal(source),
                Some(HttpStoreError::Transport {
                    op: "sync-pending",
                    ..
                })
            )
        ),
        "{err2:?}"
    );
    let pending_after_2 = check.pending_cooldown_runs().unwrap();
    assert!(!pending_after_2
        .iter()
        .any(|(r, _)| r == &runs[2] || r == &runs[3]));
    assert!(pending_after_2.iter().any(|(r, _)| r == &runs[4]));

    // 3. Commit-then-drop followed by CheckLocks returning Err(LockLost).
    let _lock_f = match client.try_lock_run(&runs[5]).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_f, got {other:?}"),
    };
    kill_lock.store(true, Ordering::SeqCst);
    drop_on_write.store(4, Ordering::SeqCst);
    let err3 = client
        .sync_pending_cooldowns_for(Some(&runs[5..6]), &mut |_, _| Ok(Vec::new()))
        .unwrap_err();
    assert_sync_transport_err(&err3);
    drop(_lock_f);

    stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(addr);
    handle.join().unwrap();
}
