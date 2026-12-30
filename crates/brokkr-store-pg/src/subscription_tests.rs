//! Offline PostgreSQL journal subscription tests split from `ports_tests.rs`.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::EventType;
use brokkr_store::ports::EventLog;
use brokkr_store::StoreError;
use serde_json::json;

use crate::test_support::{sample_manifest, sealed_env, MockPgServer};
use crate::PgStore;

#[test]
fn postgres_subscription_leaves_the_append_mutex_free_during_reader_verification() {
    use std::sync::{mpsc, Arc};
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let owner = Arc::clone(&store.event_log);
    let (send, observed) = mpsc::channel();
    server.db.lock().unwrap().on_query = Some((
        "SELECT 1 FROM brokkr_event_log_bindings WHERE token = $1".into(),
        Arc::new(move |_| send.send(owner.try_lock().is_ok()).unwrap()),
    ));
    drop(store.subscriber().unwrap()().unwrap());
    assert_eq!(observed.try_recv(), Ok(true));
}

#[test]
fn postgres_subscription_requires_the_owner_token_and_live_server() {
    use crate::test_support::MultiTargetProxy;
    let home = MockPgServer::start();
    let foreign = MockPgServer::start();
    let _other = PgStore::connect(&foreign.config()).unwrap();
    let proxy = MultiTargetProxy::start(vec![home.port, foreign.port]);
    let log = crate::PgConfig::parse(&proxy.url()).unwrap();
    let store = PgStore::connect_split(&log, &home.config(), &home.config()).unwrap();
    let refused = |log: &dyn EventLog| {
        assert!(matches!(
            log.subscriber().unwrap()(),
            Err(StoreError::UnsupportedTopology(
                brokkr_store::TopologyRefusal::EventLogMismatch
            ))
        ));
    };
    refused(&store);
    let tokens = home.db.lock().unwrap().event_log_bindings.clone();
    foreign.db.lock().unwrap().event_log_bindings = tokens;
    refused(&store);
    let local = PgStore::connect(&home.config()).unwrap();
    let read = PgStore::connect_read_only(&home.config()).unwrap();
    drop(read.subscriber().unwrap()().unwrap());
    home.db.lock().unwrap().event_log_bindings.clear();
    refused(&local);
    home.db.lock().unwrap().coord_binding.clear();
    refused(&read);
    assert!(!foreign
        .db
        .lock()
        .unwrap()
        .queries
        .iter()
        .any(|q| q.starts_with("LISTEN")));
}

#[test]
fn postgres_subscription_notify_failure_leaves_the_append_committed() {
    use std::time::{Duration, Instant};
    let server = MockPgServer::start();
    let store = PgStore::connect(&server.config()).unwrap();
    let manifest = sample_manifest("wake");
    store.create_run("wake", &manifest).unwrap();
    let first = sealed_env(
        "wake",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature":"wake","manifest": manifest}),
        "2026-11-28T10:00:00Z",
    );
    {
        let mut db = server.db.lock().unwrap();
        db.queries.clear();
        db.force_notify_error = Some(("54000".into(), "notification queue full".into()));
    }
    store
        .append_envelopes("wake", (0, ZERO_HASH), std::slice::from_ref(&first))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let db = server.db.lock().unwrap();
        if db.force_notify_error.is_none() {
            let mut trace = db.conn_queries.iter().rev();
            let (publisher, notify) = trace.next().unwrap();
            let (writer, commit) = trace.next().unwrap();
            assert_eq!(notify, "SELECT pg_catalog.pg_notify('brokkr_journal', '')");
            assert_eq!(commit, "COMMIT");
            assert_ne!(publisher, writer);
            assert!(!db
                .queries
                .iter()
                .any(|q| q.starts_with("INSERT") && q.contains("pg_notify")));
            break;
        }
        assert!(Instant::now() < deadline, "no post-commit notification");
        drop(db);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(store.head("wake").unwrap(), (1, first.event_hash));
}

#[test]
fn decode_rows_refuses_before_chain_seq_gap_and_bad_hash() {
    use crate::PgRow;
    use brokkr_core::envelope::ChainError;

    let manifest = sample_manifest("decode");
    let valid = sealed_env(
        "r-dec",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "decode", "manifest": manifest}),
        "2026-11-28T10:00:00Z",
    );
    let raw = serde_json::to_string(&valid).unwrap();
    let row = |seq: &str, hash: &str| PgRow {
        columns: vec![Some(seq.into()), Some(hash.into()), Some(raw.clone())],
    };

    let decoded = crate::event_log::decode_rows("r-dec", &[row("1", &valid.event_hash)]).unwrap();
    assert_eq!(decoded.len(), 1);
    assert_eq!(
        (decoded[0].seq, decoded[0].event_hash.as_str()),
        (valid.seq, valid.event_hash.as_str())
    );
    assert!(matches!(
        crate::event_log::decode_rows("r-dec", &[row("0", &valid.event_hash)]),
        Err(StoreError::RowBeforeChain { ref run_id, seq: 0 }) if run_id == "r-dec"
    ));
    assert!(matches!(
        crate::event_log::decode_rows("r-dec", &[row("2", &valid.event_hash)]),
        Err(StoreError::Chain(ChainError::SeqGap {
            seq: 1,
            expected: 2
        }))
    ));
    assert!(matches!(
        crate::event_log::decode_rows("r-dec", &[row("1", "wrong-hash")]),
        Err(StoreError::Chain(ChainError::BadHash { seq: 1 }))
    ));
}

#[test]
fn wire_rejects_notification_frame_when_notifications_are_off() {
    use crate::test_support::wire_frame::{read_client_frame, read_startup, send_frame};
    use crate::{PgClient, PgConfig, PgError};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = read_startup(&mut socket);
        send_frame(&mut socket, b'R', &0i32.to_be_bytes());
        send_frame(&mut socket, b'Z', b"I");
        for _ in 0..5 {
            let _ = read_client_frame(&mut socket);
        }
        send_frame(&mut socket, b'A', b"\0\0\0\x01brokkr_journal\0\0");
        let _ = read_client_frame(&mut socket);
    });

    let cfg = PgConfig::parse(&format!("postgres://u@127.0.0.1:{port}/db")).unwrap();
    let mut client = PgClient::connect(&cfg).unwrap();
    let err = client.query("SELECT 1", &[]).unwrap_err();
    assert!(
        matches!(err, PgError::Protocol(ref msg) if msg == "unexpected query message tag 0x41"),
        "expected protocol error for unsolicited notification frame, got {err:?}"
    );
    assert!(matches!(
        client.query("SELECT 1", &[]),
        Err(PgError::ConnectionClosed)
    ));
    server.join().unwrap();
}
