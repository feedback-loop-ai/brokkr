//! Direct checks on the mock server's parsers, lock tables, hooks, and wire
//! branches that ordinary store tests do not need to provoke.

use std::io::Read;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use super::fence_sql::{self, EpochLockTable, MultiTargetProxy};
use super::{MockDb, MockPgServer, MockSearchPath};

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else {
        panic!("panic payload was neither String nor &str");
    }
}

fn cstr(parts: &[&[u8]]) -> Vec<u8> {
    let mut body = vec![0, 0, 0, 0];
    for part in parts {
        body.extend_from_slice(part);
        body.push(0);
    }
    body.push(0);
    body
}

fn failing_frame_sender(fail_at: usize, sent: &mut Vec<u8>) -> impl FnMut(u8, &[u8]) -> bool + '_ {
    let mut call = 0;
    move |tag, _| {
        sent.push(tag);
        let ok = call != fail_at;
        call += 1;
        ok
    }
}

#[test]
fn startup_parameter_parsing_handles_short_truncated_and_unknown_fields() {
    let short = fence_sql::parse_startup_params(b"abc");
    assert_eq!(
        (short.user.as_str(), short.database.as_str(), short.options),
        ("brokkr", "brokkr", None)
    );
    let empty = fence_sql::parse_startup_params(&[0, 0, 0, 0]);
    assert_eq!(empty.user, "brokkr");
    let no_key_terminator = fence_sql::parse_startup_params(&[0, 0, 0, 0, b'u', b's', b'e', b'r']);
    assert_eq!(no_key_terminator.user, "brokkr");
    let bad_key = fence_sql::parse_startup_params(&[0, 0, 0, 0, 0xff, 0, b'x', 0]);
    assert_eq!(bad_key.user, "brokkr");
    let no_value = fence_sql::parse_startup_params(&[0, 0, 0, 0, b'u', b's', b'e', b'r', 0]);
    assert_eq!(no_value.user, "brokkr");
    let bad_value =
        fence_sql::parse_startup_params(&[0, 0, 0, 0, b'u', b's', b'e', b'r', 0, 0xff, 0]);
    assert_eq!(bad_value.user, "brokkr");

    let unknown = fence_sql::parse_startup_params(&cstr(&[b"other", b"value"]));
    assert_eq!(unknown.user, "brokkr");
    let all = fence_sql::parse_startup_params(&cstr(&[
        b"user",
        b"alice",
        b"database",
        b"fleet",
        b"options",
        b"-c search_path=s1",
    ]));
    assert_eq!(
        (
            all.user.as_str(),
            all.database.as_str(),
            all.options.as_deref()
        ),
        ("alice", "fleet", Some("-c search_path=s1"))
    );
}

#[test]
fn role_acl_refuses_each_denied_ddl_prefix_and_table_insert() {
    let mut db = MockDb::default();
    db.denied_ddl_roles.insert("bob".into());
    db.denied_insert_roles
        .insert(("bob".into(), "brokkr_events".into()));
    db.denied_insert_roles
        .insert(("bob".into(), "brokkr_projected_events".into()));
    for sql in [
        "CREATE TABLE x (a int)",
        "ALTER TABLE x ADD COLUMN b int",
        "DROP TABLE x",
        "LOCK TABLE x",
    ] {
        let refused = fence_sql::check_role_acl(&db, "bob", sql)
            .unwrap()
            .unwrap_err();
        assert_eq!(refused.0, "42501");
        assert_eq!(fence_sql::check_role_acl(&db, "alice", sql), None);
    }
    for sql in [
        "INSERT INTO brokkr_events VALUES ($1)",
        "INSERT INTO brokkr_projected_events VALUES ($1)",
        "INSERT INTO brokkr_runs VALUES ($1)",
    ] {
        let denied = fence_sql::check_role_acl(&db, "bob", sql);
        if sql.contains("brokkr_events") || sql.contains("brokkr_projected_events") {
            assert_eq!(denied.unwrap().unwrap_err().0, "42501");
        } else {
            assert_eq!(denied, None);
        }
    }
}

#[test]
fn try_advisory_xact_lock_reports_contention_from_another_connection() {
    let mut db = MockDb::default();
    let locks = (
        Mutex::new(super::lock_table::LockTable::default()),
        Condvar::new(),
    );
    let first = fence_sql::exec_try_advisory_xact(&mut db, &locks, 1, 77);
    assert_eq!(first.unwrap().0[0][0].as_deref(), Some("t"));
    let again = fence_sql::exec_try_advisory_xact(&mut db, &locks, 1, 77);
    assert_eq!(again.unwrap().0[0][0].as_deref(), Some("t"));
    let second = fence_sql::exec_try_advisory_xact(&mut db, &locks, 2, 77);
    assert_eq!(second.unwrap().0[0][0].as_deref(), Some("f"));
    assert_eq!(db.advisory_xact_locks, vec![(1, 77), (1, 77)]);
}

#[test]
fn epoch_lock_table_grant_conflict_and_release_cover_every_mode() {
    let mut table = EpochLockTable::default();
    let key = ("s".to_string(), "k".to_string());
    assert!(!table.conflicts(&key, 1, false));
    table.grant(key.clone(), 1, true);
    assert!(table.conflicts(&key, 2, false));
    table.grant(key.clone(), 1, true);
    assert!(table.conflicts(&key, 2, true));
    table.grant(key.clone(), 2, true);
    assert!(table.conflicts(&key, 1, true));
    table.release_conn(2);
    assert!(!table.conflicts(&key, 2, true));
    table.release_conn(1);
    assert!(!table.has_waiter(&key));

    let shared = ("s".to_string(), "shared".to_string());
    table.grant(shared.clone(), 1, false);
    table.grant(shared.clone(), 1, false);
    table.grant(shared.clone(), 2, false);
    assert!(!table.conflicts(&shared, 1, false));
    assert!(table.conflicts(&shared, 1, true));
    table.grant(shared.clone(), 1, true);
    assert!(table.conflicts(&shared, 2, false));
    table.release_conn(1);
    table.release_conn(2);
    assert!(!table.conflicts(&shared, 1, false));
}

#[test]
fn epoch_lock_timeouts_and_waiters_are_covered() {
    let fresh = || {
        Arc::new((
            Mutex::new(super::lock_table::LockTable::default()),
            Condvar::new(),
        ))
    };
    let locks = fresh();
    let key = ("public".to_string(), "subject".to_string());
    fence_sql::acquire_epoch_lock(&locks, 1, key.clone(), true, Duration::from_secs(1));
    let timed_out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fence_sql::acquire_epoch_lock(&locks, 2, key.clone(), true, Duration::from_millis(5));
    }));
    assert_eq!(
        panic_message(timed_out.expect_err("a contended epoch lock must time out")),
        "timed out waiting for mock fence epoch lock"
    );
    drop(locks);

    let locks = fresh();
    let no_waiter = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fence_sql::wait_for_epoch_waiter(&locks, "public", "none", Duration::from_millis(5));
    }));
    assert_eq!(
        panic_message(no_waiter.expect_err("an unregistered waiter must time out")),
        "timed out waiting for mock fence epoch waiter on public.none"
    );
    drop(locks);

    let locks = fresh();
    fence_sql::acquire_epoch_lock(&locks, 1, key.clone(), true, Duration::from_secs(1));
    let waiter_locks = Arc::clone(&locks);
    let waiter_key = key.clone();
    let waiter = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        fence_sql::acquire_epoch_lock(&waiter_locks, 2, waiter_key, true, Duration::from_secs(1));
    });
    fence_sql::wait_for_epoch_waiter(&locks, "public", "subject", Duration::from_secs(1));
    locks.0.lock().unwrap().epochs.release_conn(1);
    locks.1.notify_all();
    waiter.join().unwrap();
}

#[test]
fn update_epoch_cooldown_reports_missing_rows_and_inserts_when_missing() {
    let mut db = MockDb::default();
    let missing = fence_sql::apply_update_epoch_cooldown(
        &mut db,
        "public",
        &[Some("s".into()), Some("0".into())],
    );
    assert_eq!(missing, Ok((vec![], "UPDATE 0".into())));
    db.fence_epochs.insert(("public".into(), "s".into()), 1);
    db.fence_seeded.insert(("public".into(), "s".into()), false);
    let updated = fence_sql::apply_update_epoch_cooldown(
        &mut db,
        "public",
        &[Some("s".into()), Some("0".into())],
    );
    assert_eq!(updated, Ok((vec![], "UPDATE 1".into())));
    assert_eq!(
        db.fence_seeded.get(&("public".into(), "s".into())),
        Some(&true)
    );
}

#[test]
fn schema_alter_clears_zero_cooldowns_with_default_and_schema_checks() {
    let mut db = MockDb {
        search_path: MockSearchPath::Schemas(Vec::new()),
        ..MockDb::default()
    };
    db.fence_cooldown_until
        .insert(("public".into(), "zero".into()), Some(0));
    db.fence_cooldown_until
        .insert(("public".into(), "other".into()), Some(5));
    db.fence_cooldown_until
        .insert(("elsewhere".into(), "zero".into()), Some(0));
    let res = super::schema_sql::exec_schema(
        &mut db,
        None,
        "db",
        "user",
        "UPDATE brokkr_fence_epochs SET cooldown_until = NULL WHERE cooldown_until = 0",
        &[],
    )
    .unwrap();
    assert_eq!(res, Ok((vec![], "UPDATE 1".into())));
    assert_eq!(
        db.fence_cooldown_until
            .get(&("public".into(), "zero".into())),
        Some(&None)
    );
    assert_eq!(
        db.fence_cooldown_until
            .get(&("public".into(), "other".into())),
        Some(&Some(5))
    );
    assert_eq!(
        db.fence_cooldown_until
            .get(&("elsewhere".into(), "zero".into())),
        Some(&Some(0))
    );
}

#[test]
fn proxy_closes_a_client_when_its_target_is_unreachable() {
    // Port 0 is never a listening TCP port, so no other test can rebind it
    // between the proxy starting and its connect attempt.
    let proxy = MultiTargetProxy::start(vec![0]);
    let mut client = TcpStream::connect(("127.0.0.1", proxy.port)).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut buf = [0u8; 8];
    assert_eq!(client.read(&mut buf).unwrap(), 0);
}

#[test]
fn mock_server_helper_branches_behave() {
    let srv = MockPgServer::start();
    srv.kill_connection(999);
    assert!(srv.conns.lock().unwrap().is_empty());
    let alias =
        super::connection::bind_alias_with(|| Err(std::io::Error::other("no ipv6"))).unwrap();
    assert!(alias.local_addr().unwrap().ip().is_loopback());
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        srv.last_query_connection("no such sql prefix")
    }));
    assert_eq!(
        panic_message(panicked.expect_err("an unknown query prefix must panic")),
        "no mock query starting with no such sql prefix"
    );
}

#[test]
fn send_start_and_rows_helpers_short_circuit_on_write_failure() {
    let mut sent = Vec::new();
    assert!(!super::connection::send_start_with(
        &mut failing_frame_sender(0, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"1");
    sent.clear();
    assert!(!super::connection::send_start_with(
        &mut failing_frame_sender(1, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"12");
    sent.clear();
    assert!(super::connection::send_start_with(
        &mut failing_frame_sender(usize::MAX, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"12");

    let rows = vec![vec![Some("v".to_string())]];
    let mut sent = Vec::new();
    assert!(super::connection::send_rows_with(
        &[],
        &mut failing_frame_sender(usize::MAX, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"n");
    sent.clear();
    assert!(!super::connection::send_rows_with(
        &rows,
        &mut failing_frame_sender(0, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"T");
    sent.clear();
    assert!(!super::connection::send_rows_with(
        &rows,
        &mut failing_frame_sender(1, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"TD");
    sent.clear();
    assert!(super::connection::send_rows_with(
        &rows,
        &mut failing_frame_sender(usize::MAX, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"TD");
}

#[test]
fn send_tail_and_error_helpers_short_circuit_on_write_failure() {
    let ctag = b"SELECT\0";
    let mut sent = Vec::new();
    assert!(!super::connection::send_tail_with(
        false,
        ctag,
        false,
        &mut failing_frame_sender(usize::MAX, &mut sent)
    ));
    assert!(sent.is_empty());
    assert!(!super::connection::send_tail_with(
        true,
        ctag,
        false,
        &mut failing_frame_sender(0, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"C");
    sent.clear();
    assert!(!super::connection::send_tail_with(
        true,
        ctag,
        false,
        &mut failing_frame_sender(1, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"CZ");
    sent.clear();
    assert!(super::connection::send_tail_with(
        true,
        ctag,
        true,
        &mut failing_frame_sender(usize::MAX, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"CZ");

    let mut sent = Vec::new();
    assert!(!super::connection::send_error_with(
        "42P01",
        "missing",
        None,
        false,
        &mut failing_frame_sender(0, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"E");
    sent.clear();
    assert!(!super::connection::send_error_with(
        "42P01",
        "missing",
        None,
        false,
        &mut failing_frame_sender(1, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"EZ");
    sent.clear();
    assert!(super::connection::send_error_with(
        "42P01",
        "missing",
        Some("c"),
        true,
        &mut failing_frame_sender(usize::MAX, &mut sent)
    ));
    assert_eq!(sent.as_slice(), b"EZ");
}

#[test]
fn sending_a_result_on_a_closed_stream_reports_false() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    let _ = server.shutdown(Shutdown::Both);
    drop(client);
    let db = Mutex::new(MockDb::default());
    let locks = (
        Mutex::new(super::lock_table::LockTable::default()),
        Condvar::new(),
    );
    let sent = super::connection::send_result(
        &mut server,
        &db,
        &locks,
        1,
        false,
        ("", &[]),
        Ok((Vec::new(), "SELECT".into())),
    );
    assert!(!sent);
}

#[test]
fn notify_listeners_skips_disconnected_listener_sessions() {
    let srv = MockPgServer::start();
    let mut listener = crate::PgClient::connect(&srv.config()).unwrap();
    listener.listen().unwrap();
    drop(listener);

    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !srv.conns.lock().unwrap().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "disconnected listener session was not removed"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    let mut notifier = crate::PgClient::connect(&srv.config()).unwrap();
    notifier.query(crate::subscription::NOTIFY, &[]).unwrap();
    let db = srv.db.lock().unwrap();
    assert!(db
        .conn_queries
        .iter()
        .any(|(_, sql)| sql == crate::subscription::LISTEN));
    assert!(db
        .conn_queries
        .iter()
        .any(|(_, sql)| sql == crate::subscription::NOTIFY));
}
