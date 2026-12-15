//! Lifecycle and wire responses of each mock server connection.

use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use super::lock_table::{release_all_conn_locks, take_kill_after_check_hook, LockTable};
use super::wire_frame::{
    data_row_payload, error_payload, read_client_frame, read_startup, row_description_payload,
    send_frame, try_send_frame,
};
use super::{exec_sql, fence_sql, rollback_mock_tx, ConnStreams, ConnTx, MockDb, MockSearchPath};

pub(super) fn accept_loop(
    listener: TcpListener,
    db: Arc<Mutex<MockDb>>,
    locks: Arc<(Mutex<LockTable>, Condvar)>,
    streams: ConnStreams,
    next_conn_id: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
) {
    let mut conns = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        let Ok((stream, _)) = listener.accept() else {
            thread::sleep(std::time::Duration::from_millis(2));
            continue;
        };
        stream.set_nonblocking(false).expect("blocking conn");
        stream.set_nodelay(true).expect("nodelay");
        let db_c = Arc::clone(&db);
        let locks_c = Arc::clone(&locks);
        let streams_c = Arc::clone(&streams);
        let conn_id = next_conn_id.fetch_add(1, Ordering::Relaxed);
        if let Ok(cloned) = stream.try_clone() {
            streams_c.lock().unwrap().insert(conn_id, cloned);
        }
        conns.push(thread::spawn(move || {
            serve_conn(stream, db_c, locks_c, streams_c, conn_id)
        }));
    }
    for c in conns {
        let _ = c.join();
    }
}

fn start_session(stream: &mut TcpStream, db: &Mutex<MockDb>, conn_id: u64) -> ConnTx {
    let startup_body = read_startup(stream);
    let startup = fence_sql::parse_startup_params(&startup_body);
    let mut tx = ConnTx {
        user: startup.user,
        database: startup.database,
        ..ConnTx::default()
    };
    if let Some(opt) = startup.options {
        let mut locked = db.lock().unwrap();
        locked.startup_options.push(opt.clone());
        let schema = opt
            .strip_prefix("-c search_path=")
            .expect("mock startup options carry search_path");
        tx.schema_override = Some(schema.to_string());
        locked.search_path = MockSearchPath::Schemas(vec![schema.to_string()]);
    }
    send_frame(stream, b'R', &0i32.to_be_bytes());
    let mut backend_key = [0; 8];
    backend_key[..4].copy_from_slice(&i32::try_from(conn_id).unwrap().to_be_bytes());
    send_frame(stream, b'K', &backend_key);
    send_frame(stream, b'Z', b"I");

    tx
}

fn serve_conn(
    mut stream: TcpStream,
    db: Arc<Mutex<MockDb>>,
    locks: Arc<(Mutex<LockTable>, Condvar)>,
    streams: ConnStreams,
    conn_id: u64,
) {
    if let Ok(cloned) = stream.try_clone() {
        locks
            .0
            .lock()
            .unwrap()
            .session_streams
            .insert(conn_id, cloned);
    }
    let mut tx = start_session(&mut stream, &db, conn_id);
    let mut pending_sql = String::new();
    let mut pending_params: Vec<Option<String>> = Vec::new();

    while let Some((tag, body)) = read_client_frame(&mut stream) {
        match tag {
            b'X' => break,
            b'P' => {
                let rest = &body[1..];
                let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
                pending_sql = String::from_utf8_lossy(&rest[..end]).into_owned();
            }
            b'B' => pending_params = decode_bind_params(&body),
            b'S' => {
                let res = exec_sql(&db, &locks, conn_id, &mut tx, &pending_sql, &pending_params);
                if !try_send_frame(&mut stream, b'1', b"")
                    || !try_send_frame(&mut stream, b'2', b"")
                {
                    break;
                }
                let ok = match res {
                    Ok((rows, cmd)) => {
                        let head_ok = if let Some(first) = rows.first() {
                            try_send_frame(&mut stream, b'T', &row_description_payload(first.len()))
                        } else {
                            try_send_frame(&mut stream, b'n', b"")
                        };
                        let rows_ok = head_ok
                            && rows.iter().all(|row| {
                                let refs: Vec<Option<&str>> =
                                    row.iter().map(|c| c.as_deref()).collect();
                                try_send_frame(&mut stream, b'D', &data_row_payload(&refs))
                            });
                        if let Some(on_killed) = take_kill_after_check_hook(
                            &locks,
                            tx.active,
                            &pending_sql,
                            &pending_params,
                            &rows,
                        ) {
                            release_all_conn_locks(&locks, conn_id);
                            on_killed();
                            let mut ctag = cmd.into_bytes();
                            ctag.push(0);
                            send_frame(&mut stream, b'C', &ctag);
                            send_frame(&mut stream, b'Z', b"I");
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                            break;
                        }
                        let mut ctag = cmd.into_bytes();
                        ctag.push(0);
                        if should_close_after_commit(&db, &ctag) {
                            break;
                        }
                        rows_ok
                            && try_send_frame(&mut stream, b'C', &ctag)
                            && try_send_frame(
                                &mut stream,
                                b'Z',
                                if tx.active { b"T" } else { b"I" },
                            )
                    }
                    Err((code, msg)) => {
                        let constraint = db.lock().unwrap().error_constraint.take();
                        try_send_frame(
                            &mut stream,
                            b'E',
                            &error_payload(&code, &msg, constraint.as_deref()),
                        ) && try_send_frame(&mut stream, b'Z', if tx.active { b"E" } else { b"I" })
                    }
                };
                if !ok {
                    break;
                }
            }
            _ => {}
        }
    }
    if tx.active {
        let mut locked = db.lock().unwrap();
        rollback_mock_tx(&mut locked, &mut tx);
        drop(locked);
    }
    streams.lock().unwrap().remove(&conn_id);
    release_all_conn_locks(&locks, conn_id);
}

fn should_close_after_commit(db: &Mutex<MockDb>, ctag: &[u8]) -> bool {
    if ctag != b"COMMIT\0" {
        return false;
    }
    let mut locked = db.lock().unwrap();
    if locked.close_after_next_commit == 0 {
        return false;
    }
    locked.close_after_next_commit -= 1;
    true
}

fn decode_bind_params(body: &[u8]) -> Vec<Option<String>> {
    let mut off = 2;
    let fmt_count = i16::from_be_bytes([body[off], body[off + 1]]) as usize;
    off += 2 + fmt_count * 2;
    let count = i16::from_be_bytes([body[off], body[off + 1]]) as usize;
    off += 2;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let len = i32::from_be_bytes([body[off], body[off + 1], body[off + 2], body[off + 3]]);
        off += 4;
        if len == -1 {
            out.push(None);
        } else {
            let end = off + len as usize;
            out.push(Some(String::from_utf8_lossy(&body[off..end]).into_owned()));
            off = end;
        }
    }
    out
}
