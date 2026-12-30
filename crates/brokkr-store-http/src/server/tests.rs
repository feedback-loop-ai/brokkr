//! Focused checks on the session chosen for a request.

use std::io::{Read, Write};

use brokkr_store::ports::SessionPorts;

use super::*;
use crate::op::LogOp;
use crate::tests::{manifest, started, Local};

fn tcp_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let client = TcpStream::connect(addr).unwrap();
    let (server, _) = listener.accept().expect("accept test peer");
    (client, server)
}

fn plain_transport(stream: TcpStream, deadline: Instant) -> transport::Transport {
    transport::Transport::new(stream, None, deadline).unwrap()
}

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
    let (client, stream) = tcp_pair();
    let mut transport = plain_transport(stream, Instant::now() - Duration::from_millis(1));
    let mut byte = [0u8; 1];
    let read = transport.read(&mut byte).unwrap_err();
    assert_eq!(read.kind(), std::io::ErrorKind::TimedOut);
    let write = transport.write(&byte).unwrap_err();
    assert_eq!(write.kind(), std::io::ErrorKind::TimedOut);
    drop(client);
}

fn hold_until_three_polls(client: TcpStream, stream: TcpStream) {
    let mut transport = plain_transport(stream, Instant::now() + Duration::from_secs(1));
    let calls = AtomicUsize::new(0);
    transport
        .hold_until(|| calls.fetch_add(1, Ordering::SeqCst) + 1 >= 3)
        .unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "hold_until must continue past available bytes and read timeouts until stop"
    );
    drop(client);
}

#[test]
fn hold_until_reads_bytes_times_out_and_returns_reset_errors() {
    let (mut client, stream) = tcp_pair();
    client.write_all(b"x").unwrap();
    hold_until_three_polls(client, stream);

    let (client, stream) = tcp_pair();
    hold_until_three_polls(client, stream);

    let (client, mut server_stream) = tcp_pair();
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
    let mut transport = plain_transport(server_stream, Instant::now() + Duration::from_secs(1));
    let polls = AtomicUsize::new(0);
    let outcome = transport.hold_until(|| polls.fetch_add(1, Ordering::SeqCst) + 1 >= 8);
    match outcome {
        Ok(()) => assert_eq!(
            polls.load(Ordering::SeqCst),
            1,
            "hold_until may end cleanly only on a FIN before its next poll"
        ),
        Err(err) => assert!(
            matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::InvalidInput
                    | std::io::ErrorKind::BrokenPipe
            ),
            "expected the reset hold to end with a connection error, got {err:?}"
        ),
    }
}

#[test]
fn a_held_connection_whose_peer_resets_ends_the_hold_and_invalidates_its_proof() {
    let server = Server::new(Local::new().ports, crate::tests::config()).unwrap();
    let released = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&released);
    let held = HeldLock {
        subject: LockSubject::Dispatch,
        hold: Hold::Backend {
            held: PortLock::new(move || flag.store(true, Ordering::SeqCst)),
        },
    };
    let proof = Uuid::new_v4();
    let reply = Reply::Held(server.backend().insert_lock(proof, held));
    let (mut client, stream) = tcp_pair();
    let stop = Arc::new(AtomicBool::new(false));
    let unblock = Arc::clone(&stop);
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let watchdog = std::thread::spawn(move || {
        let _ = done_rx.recv_timeout(Duration::from_secs(2));
        unblock.store(true, Ordering::SeqCst);
    });
    let (read_tx, read_rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut byte = [0u8; 1];
        let _ = client.read(&mut byte);
        drop(client);
        let _ = read_tx.send(());
    });
    let mut transport = plain_transport(stream, Instant::now() + Duration::from_secs(1));
    let result = send(
        &server,
        &mut transport,
        reply,
        proof,
        &stop,
        Active::new(&server.requesting),
    );
    read_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    reader.join().unwrap();
    let _ = done_tx.send(());
    watchdog.join().unwrap();
    assert!(
        result.is_err(),
        "a reset held connection must end the hold: {result:?}"
    );
    assert!(!server.backend().locks.contains_key(&proof));
    assert!(released.load(Ordering::SeqCst));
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
fn broken_tls_configs_refuse_connections_and_turn_away_cleanly() {
    let server = Server::new(Local::new().ports, crate::tests::config()).unwrap();
    let tls = broken_tls();

    let (client, stream) = tcp_pair();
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

    let (client, stream) = tcp_pair();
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

    let (client, stream) = tcp_pair();
    turn_away(stream, Some(&tls));
    assert_closed_without_plaintext(client);
}

#[test]
fn idle_subscription_refreshes_the_deadline_for_tls_close_notify() {
    use brokkr_store::ports::subscription::Cursor;
    use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};

    let dir = tempfile::tempdir().unwrap();
    let cert = dir.path().join("cert.pem");
    let key = dir.path().join("key.pem");
    let cfg = dir.path().join("test.cnf");
    std::fs::write(&cfg, "[req]\ndistinguished_name=dn\nprompt=no\nx509_extensions=ext\n[dn]\nCN=localhost\n[ext]\nsubjectAltName=DNS:localhost\nbasicConstraints=critical,CA:FALSE\n").unwrap();
    let made = std::process::Command::new("openssl")
        .args(["req", "-x509", "-nodes", "-newkey", "rsa:2048", "-config"])
        .arg(cfg)
        .arg("-out")
        .arg(&cert)
        .arg("-keyout")
        .arg(&key)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let cert = CertificateDer::from_pem_file(cert).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.clone()).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], PrivateKeyDer::from_pem_file(key).unwrap())
        .unwrap();
    let client = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let session =
        rustls::ClientConnection::new(Arc::new(client), "localhost".try_into().unwrap()).unwrap();
    let (peer, socket) = tcp_pair();
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut reader = rustls::StreamOwned::new(session, peer);
    let local = Local::new();
    let open = local.ports.subscriber().unwrap();
    let mut config = crate::tests::config();
    config.read_wait = Duration::from_millis(150);
    let server = Server::new(local.ports, config).unwrap();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let mut stream = Transport::new(socket, Some(&Arc::new(tls)), Instant::now()).unwrap();
            let cursor = Cursor {
                run_id: "idle".into(),
                after: 0,
                event_type: None,
            };
            server
                .stream_events(&mut stream, cursor, open, &stop)
                .unwrap();
            stream.finish();
        });
        let mut bytes = Vec::new();
        let mut byte = [0];
        while !bytes.ends_with(b": waiting\n\n") {
            reader.read_exact(&mut byte).unwrap();
            bytes.push(byte[0]);
        }
        thread::sleep(Duration::from_millis(180));
        stop.store(true, Ordering::SeqCst);
        handle.join().unwrap();
        // rustls reports UnexpectedEof if the peer omitted close_notify.
        assert_eq!(reader.read(&mut byte).unwrap(), 0);
    });
}

#[test]
fn stream_ready_wakes_on_heartbeat_and_send_page_propagates_cursor_write_error() {
    use brokkr_store::ports::subscription::{Cursor, Delivery, EventSubscription};

    struct QuietReader;
    impl EventSubscription for QuietReader {
        fn catch_up(&mut self, _: &Cursor) -> Result<Delivery, StoreError> {
            unreachable!("ready_with does not call catch_up")
        }
        fn wait(&mut self, _: Duration) -> Result<bool, StoreError> {
            Ok(false)
        }
    }

    struct FailingWriter;
    impl Write for FailingWriter {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "closed",
            ))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let stop = AtomicBool::new(false);
    assert!(stream::ready_with(&mut QuietReader, &stop, Duration::ZERO).unwrap());

    let mut cursor = Cursor {
        run_id: "r-stream".into(),
        after: 0,
        event_type: None,
    };
    let page = Delivery {
        events: Vec::new(),
        through: 2,
        lagged: false,
    };
    let err = stream::send_page(&mut FailingWriter, &mut cursor, page).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::BrokenPipe);
    assert_eq!(cursor.after, 0);

    for (index, (op, _, _)) in LogOp::SPECS.iter().enumerate() {
        assert_eq!(*op as usize, index);
    }
    for (index, (op, _)) in dispatch::LOG_RUN_READS.iter().enumerate() {
        assert_eq!(*op as usize - LogOp::Arrival as usize, index);
    }
}
