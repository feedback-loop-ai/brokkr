//! Focused checks on the session chosen for a request.

use std::io::{Read, Write};

use brokkr_store::ports::SessionPorts;

use super::*;
use crate::op::LogOp;
use crate::tests::{manifest, started, Local};

#[test]
fn fenced_append_errors_preserve_the_underlying_session_fault() {
    let landed = StoreError::FencedAppendLanded {
        envelope: Box::new(started("r", &manifest("landed"))),
        source: Box::new(StoreError::CommitIndeterminate("commit".into())),
    };
    assert!(session::is_session_fault(&landed));
    let rolled_back = |source| StoreError::FencedAppendRolledBack {
        run_id: "r".into(),
        source: Box::new(source),
    };
    assert!(session::is_session_fault(&rolled_back(
        StoreError::LockLost
    )));
    assert!(!session::is_session_fault(&rolled_back(
        StoreError::UnknownHead { seq: 1 }
    )));
}

#[test]
fn a_lock_carrying_only_part_of_the_journal_cannot_be_granted() {
    let local = Local::new();
    let ports = SessionPorts {
        event_log: Some(Box::new(local.ports)),
        projections: None,
        coordination: None,
    };
    let lock = PortLock::with_session(|| {}, || true, ports);
    assert!(matches!(
        lock::appending(Some(lock)),
        Err(StoreError::SplitSessionUnsupported)
    ));
}

#[test]
fn a_fenced_append_binds_both_ports_and_requires_the_second_one() {
    let base = Local::new();
    for complete in [true, false] {
        let log = Local::new();
        let coord = Local::new();
        let mut bound = SessionPorts {
            event_log: Some(Box::new(log.ports)),
            coordination: Some(Box::new(coord.ports)),
            projections: None,
        };
        if !complete {
            bound.coordination = None;
        }
        let run = PortLock::with_session(|| {}, || true, bound);
        let locks = ActiveLocks {
            run_session: Some(&run),
            run_lock: Some(&run),
            dispatch_session: None,
            dispatch_lock: None,
            cooldown_lock: None,
        };
        let work = WorkOp::Log(LogOp::AppendEnvelopes);
        let subjects = RequestSubjects::default();
        let routed = session::route_ports(every_port(&base.ports), &work, &subjects, &locks);
        if !complete {
            assert!(matches!(routed, Err(StoreError::SplitSessionUnsupported)));
            break;
        }
        let (ports, peer) = routed.unwrap();
        assert!(peer.is_none());
        let session = run.session_ports().unwrap();
        assert!(std::ptr::eq(
            ports.event_log,
            session.event_log.as_deref().unwrap()
        ));
        assert!(std::ptr::eq(
            ports.coordination,
            session.coordination.as_deref().unwrap()
        ));
    }
}

#[test]
fn route_ports_without_session_ports_keeps_the_base_ports() {
    let base = Local::new();
    let plain = PortLock::new(|| {});
    let locks = ActiveLocks {
        run_session: Some(&plain),
        run_lock: Some(&plain),
        dispatch_session: None,
        dispatch_lock: None,
        cooldown_lock: None,
    };
    let work = WorkOp::Log(LogOp::Head);
    let subjects = RequestSubjects::default();
    let (ports, peer) = session::route_ports(every_port(&base.ports), &work, &subjects, &locks)
        .expect("a lock with no session ports routes to the base ports");
    assert!(peer.is_none());
    assert_eq!(
        ports.event_log.list_run_ids().unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn a_lost_dispatch_guard_refuses_an_already_held_dispatch_proof() {
    let server = Server::new(Local::new().ports, crate::tests::config()).unwrap();
    let alive = Arc::new(AtomicBool::new(true));
    let (proof, _closed) = server.insert_checked_dispatch_for_test(alive);
    server.backend().dispatch_guard = DispatchGuard::Lost;
    let subjects = RequestSubjects {
        dispatch: true,
        cooldown: false,
        any_run: false,
        runs: Vec::new(),
        entry_pin: None,
    };
    assert!(!server.backend().verify_one_proof(proof.proof.0, &subjects));
    assert!(!server.has_active_proof_for_test(&proof));
}

#[test]
fn serve_connections_stops_and_reports_an_accept_error() {
    let server = Server::new(Local::new().ports, crate::tests::config()).unwrap();
    let stop = AtomicBool::new(false);
    let err = server
        .serve_connections(|| Err(std::io::Error::other("accept failed")), None, &stop)
        .unwrap_err();
    assert_eq!(err.to_string(), "accept failed");
    assert!(stop.load(Ordering::SeqCst));
}

#[test]
fn transport_accept_handles_would_block_interrupt_and_other_errors() {
    let stop = AtomicBool::new(false);
    let mut calls = 0;
    let accepted = transport::accept_with(
        || {
            calls += 1;
            match calls {
                1 => Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
                2 => Err(std::io::Error::from(std::io::ErrorKind::Interrupted)),
                _ => {
                    stop.store(true, Ordering::SeqCst);
                    Err(std::io::Error::other("listener broke"))
                }
            }
        },
        &stop,
    )
    .unwrap_err();
    assert_eq!(accepted.to_string(), "listener broke");
    assert_eq!(calls, 3);

    let stop = AtomicBool::new(true);
    assert!(
        transport::accept_with(|| panic!("accept must not be called after stop"), &stop)
            .unwrap()
            .is_none()
    );
}

#[test]
fn an_expired_transport_deadline_refuses_read_and_write() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let mut transport =
        transport::Transport::new(stream, None, Instant::now() - Duration::from_millis(1)).unwrap();
    let mut byte = [0u8; 1];
    let read = transport.read(&mut byte).unwrap_err();
    assert_eq!(read.kind(), std::io::ErrorKind::TimedOut);
    let write = transport.write(&byte).unwrap_err();
    assert_eq!(write.kind(), std::io::ErrorKind::TimedOut);
    drop(client);
}

#[test]
fn hold_until_reads_bytes_times_out_and_returns_reset_errors() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let client = TcpStream::connect(addr).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let mut transport =
        transport::Transport::new(stream, None, Instant::now() + Duration::from_secs(1)).unwrap();
    let writer = std::thread::spawn(move || {
        let mut client = client;
        client.write_all(b"x").unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
    });
    transport.hold_until(|| false).unwrap();
    writer.join().unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let client = TcpStream::connect(addr).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let mut transport =
        transport::Transport::new(stream, None, Instant::now() + Duration::from_secs(1)).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stopper = Arc::clone(&stop);
    let idle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(35));
        stopper.store(true, Ordering::SeqCst);
    });
    transport
        .hold_until(|| stop.load(Ordering::SeqCst))
        .unwrap();
    idle.join().unwrap();
    drop(client);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let client = TcpStream::connect(addr).unwrap();
    let (mut server_stream, _) = listener.accept().unwrap();
    server_stream
        .set_write_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let big = vec![0u8; 1024 * 1024];
    for _ in 0..8 {
        if server_stream.write(&big).is_err() {
            break;
        }
    }
    drop(client);
    std::thread::sleep(Duration::from_millis(20));
    let mut transport =
        transport::Transport::new(server_stream, None, Instant::now() + Duration::from_secs(1))
            .unwrap();
    let err = transport.hold_until(|| false).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset);
}

#[derive(Debug)]
struct NoCert;

impl rustls::server::ResolvesServerCert for NoCert {
    fn resolve(
        &self,
        _: rustls::server::ClientHello<'_>,
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        None
    }
}

fn broken_tls() -> Arc<rustls::ServerConfig> {
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_cert_resolver(Arc::new(NoCert));
    config.max_fragment_size = Some(16);
    Arc::new(config)
}

fn assert_closed_without_plaintext(mut client: TcpStream) {
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut byte = [0u8; 1];
    match client.read(&mut byte) {
        Ok(0) => {}
        Ok(n) => panic!("a refused TLS connection replied with {n} plaintext bytes"),
        Err(err) => panic!("a refused TLS connection was not closed: {err}"),
    }
}

#[test]
fn broken_tls_configs_refuse_connections_and_turn_aways_cleanly() {
    let server = Server::new(Local::new().ports, crate::tests::config()).unwrap();
    let tls = broken_tls();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let client = TcpStream::connect(addr).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let err =
        transport::Transport::new(stream, Some(&tls), Instant::now() + Duration::from_secs(1))
            .err()
            .expect("a broken TLS config must refuse to build a transport");
    assert_eq!(err.kind(), std::io::ErrorKind::Other);
    assert_eq!(
        err.to_string(),
        "the supplied max_fragment_size was too small or large"
    );
    drop(client);

    let client = TcpStream::connect(addr).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let requests = server.request_counter_for_test();
    assert_eq!(requests.load(Ordering::SeqCst), 0);
    server.connection_with(
        stream,
        Some(&tls),
        &AtomicBool::new(false),
        Active::new(&server.requesting),
    );
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    assert_closed_without_plaintext(client);

    let client = TcpStream::connect(addr).unwrap();
    let (stream, _) = listener.accept().unwrap();
    turn_away(stream, Some(&tls));
    assert_closed_without_plaintext(client);
}
