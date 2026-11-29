//! Stateful in-process PostgreSQL v3 wire-protocol mock server for offline tests.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::ports::NewEvent;
use serde_json::{json, Value};

pub(crate) mod schema_sql;
pub(crate) mod store_sql;
pub(crate) mod wire_frame;

use crate::PgConfig;
use schema_sql::{drop_mock_index, exec_schema};
use store_sql::exec_event_log;
use wire_frame::{
    data_row_payload, error_payload, read_client_frame, read_startup, row_description_payload,
    send_frame,
};

pub fn sample_manifest(feature: &str) -> Value {
    json!({ "engine": "0.15.2", "feature": feature, "bundle_name": "fast" })
}

pub fn sealed_env(
    run_id: &str,
    seq: u64,
    prev: &str,
    event_type: EventType,
    payload: Value,
    ts: &str,
) -> EventEnvelope {
    NewEvent {
        event_type,
        payload,
        causation_id: None,
        attempt_id: None,
        ts,
    }
    .seal(run_id, seq, format!("ev-{run_id}-{seq}"), prev)
}

pub type QueueRow = (
    String,
    i64,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
);
pub type CooldownDbRow = (
    String,
    i64,
    String,
    String,
    String,
    i64,
    String,
    Option<i64>,
    i64,
    i64,
);
pub type EventDbRow = (String, String, String, String, String);
pub type ProjEventRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
);

#[derive(Clone, Default)]
pub enum MockSearchPath {
    #[default]
    Public,
    Schemas(Vec<String>),
}

impl MockSearchPath {
    fn schemas(&self) -> Vec<&str> {
        match self {
            Self::Public => vec!["public"],
            Self::Schemas(list) => list.iter().map(String::as_str).collect(),
        }
    }

    fn current_schema(&self) -> Option<String> {
        self.schemas().first().map(|s| (*s).to_string())
    }
}

#[derive(Clone, Default)]
pub struct MockDb {
    pub run_next_order: i64,
    pub run_orders: BTreeMap<String, i64>,
    pub runs: BTreeMap<String, (String, String, String)>,
    pub runs_jsonb: BTreeMap<String, Option<String>>,
    pub events: BTreeMap<(String, i64), EventDbRow>,
    pub events_jsonb: BTreeMap<(String, i64), Option<String>>,
    pub proj_runs: BTreeMap<String, (String, String, String, i64, String)>,
    pub proj_events: BTreeMap<(String, i64), ProjEventRow>,
    pub proj_events_jsonb: BTreeMap<(String, i64), Option<String>>,
    pub schema_meta: BTreeMap<String, i64>,
    pub search_path: MockSearchPath,
    pub indexes: BTreeMap<(String, String), String>,
    pub omit_columns: BTreeSet<(String, String)>,
    pub override_column_meta: BTreeMap<(String, String), (String, String)>,
    pub omit_checks: BTreeSet<(String, String)>,
    pub override_check_defs: BTreeMap<(String, String), String>,
    pub queue_next_id: i64,
    pub queue_entries: BTreeMap<i64, QueueRow>,
    pub queue_waits: BTreeMap<(i64, i64), String>,
    pub cooldown_next_seq: i64,
    pub cooldowns: BTreeMap<i64, CooldownDbRow>,
    pub locked_queue_ids: BTreeSet<i64>,
    pub queries: Vec<String>,
    pub force_next_error: Option<(String, String)>,
    pub force_insert_event_error: Option<(String, String)>,
    pub force_empty_returning: bool,
    pub force_zero_cooldown_insert: bool,
}

pub struct MockPgServer {
    pub port: u16,
    pub db: Arc<Mutex<MockDb>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockPgServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock pg");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().unwrap().port();
        let db = Arc::new(Mutex::new(MockDb::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let db_bg = Arc::clone(&db);
        let stop_bg = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            let mut conns = Vec::new();
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false).expect("blocking conn");
                        stream.set_nodelay(true).expect("nodelay");
                        let db_c = Arc::clone(&db_bg);
                        conns.push(thread::spawn(move || serve_conn(stream, db_c)));
                    }
                    Err(_) => thread::sleep(std::time::Duration::from_millis(2)),
                }
            }
            for c in conns {
                let _ = c.join();
            }
        });
        Self {
            port,
            db,
            stop,
            handle: Some(handle),
        }
    }

    pub fn url(&self) -> String {
        format!("postgres://brokkr:pw@127.0.0.1:{}/brokkr", self.port)
    }

    pub fn config(&self) -> PgConfig {
        PgConfig::parse(&self.url()).unwrap()
    }
}

impl Drop for MockPgServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        let _ = self.handle.take().expect("mock server thread").join();
    }
}

fn serve_conn(mut stream: TcpStream, db: Arc<Mutex<MockDb>>) {
    let _ = read_startup(&mut stream);
    send_frame(&mut stream, b'R', &0i32.to_be_bytes());
    send_frame(&mut stream, b'Z', b"I");

    let mut pending_sql = String::new();
    let mut pending_params: Vec<Option<String>> = Vec::new();
    let mut tx_snapshot: Option<MockDb> = None;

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
                let res = exec_sql(&db, &mut tx_snapshot, &pending_sql, &pending_params);
                send_frame(&mut stream, b'1', b"");
                send_frame(&mut stream, b'2', b"");
                match res {
                    Ok((rows, cmd)) => {
                        if let Some(first) = rows.first() {
                            send_frame(&mut stream, b'T', &row_description_payload(first.len()));
                        } else {
                            send_frame(&mut stream, b'n', b"");
                        }
                        for row in &rows {
                            let refs: Vec<Option<&str>> =
                                row.iter().map(|c| c.as_deref()).collect();
                            send_frame(&mut stream, b'D', &data_row_payload(&refs));
                        }
                        let mut ctag = cmd.into_bytes();
                        ctag.push(0);
                        send_frame(&mut stream, b'C', &ctag);
                        send_frame(
                            &mut stream,
                            b'Z',
                            if tx_snapshot.is_some() { b"T" } else { b"I" },
                        );
                    }
                    Err((code, msg)) => {
                        send_frame(&mut stream, b'E', &error_payload(&code, &msg, None));
                        send_frame(
                            &mut stream,
                            b'Z',
                            if tx_snapshot.is_some() { b"E" } else { b"I" },
                        );
                    }
                }
            }
            _ => {}
        }
    }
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

pub(super) type SqlRes = Result<(Vec<Vec<Option<String>>>, String), (String, String)>;

pub(super) fn pstr(params: &[Option<String>], idx: usize) -> &str {
    params[idx].as_deref().unwrap_or("")
}

pub(super) fn pi64(params: &[Option<String>], idx: usize) -> i64 {
    pstr(params, idx).parse().unwrap()
}

fn exec_sql(
    db_arc: &Arc<Mutex<MockDb>>,
    tx_snapshot: &mut Option<MockDb>,
    sql: &str,
    params: &[Option<String>],
) -> SqlRes {
    let norm: String = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut db = db_arc.lock().unwrap();
    db.queries.push(norm.clone());

    if norm == "ROLLBACK" {
        let snap = tx_snapshot
            .take()
            .expect("mock rollback outside transaction");
        let queries = std::mem::take(&mut db.queries);
        *db = snap;
        db.queries = queries;
        db.force_empty_returning = false;
        db.force_zero_cooldown_insert = false;
        db.force_next_error = None;
        db.force_insert_event_error = None;
        return Ok((vec![], "ROLLBACK".into()));
    }
    if let Some(err) = db.force_next_error.take() {
        return Err(err);
    }
    if norm == "BEGIN" {
        *tx_snapshot = Some(db.clone());
        return Ok((vec![], "BEGIN".into()));
    }
    if norm == "COMMIT" {
        *tx_snapshot = None;
        return Ok((vec![], "COMMIT".into()));
    }
    if params
        .iter()
        .any(|p| p.as_deref().is_some_and(|val| val.as_bytes().contains(&0)))
    {
        return Err((
            "22P05".into(),
            "invalid byte sequence for encoding \"UTF8\": 0x00".into(),
        ));
    }
    if norm == "SELECT pg_advisory_xact_lock($1::bigint)" {
        return Ok((vec![vec![Some(String::new())]], "SELECT 1".into()));
    }
    if norm.starts_with("CREATE INDEX") {
        let missing_priority = norm.contains("brokkr_queue_entries")
            && db
                .omit_columns
                .contains(&("brokkr_queue_entries".into(), "priority".into()));
        if missing_priority {
            return Err(("42703".into(), "column \"priority\" does not exist".into()));
        }
        return Ok((vec![], "CREATE INDEX".into()));
    }
    if norm.starts_with("DROP INDEX") {
        drop_mock_index(&mut db, &norm);
        return Ok((vec![], "DROP INDEX".into()));
    }
    if norm.starts_with("CREATE TABLE") {
        return Ok((vec![], "CREATE TABLE".into()));
    }
    if norm.starts_with("LOCK TABLE ") {
        return Ok((vec![], "LOCK TABLE".into()));
    }
    if let Some(res) = exec_emptiness_probe(&db, &norm) {
        return res;
    }
    if let Some(res) = exec_schema(&mut db, &norm, params) {
        return res;
    }
    exec_event_log(&mut db, &norm, params)
}

fn exec_emptiness_probe(db: &MockDb, norm: &str) -> Option<SqlRes> {
    let non_empty = match norm {
        "SELECT 1 FROM brokkr_runs LIMIT 1" => !db.runs.is_empty(),
        "SELECT 1 FROM brokkr_events LIMIT 1" => !db.events.is_empty(),
        "SELECT 1 FROM brokkr_projected_runs LIMIT 1" => !db.proj_runs.is_empty(),
        "SELECT 1 FROM brokkr_projected_events LIMIT 1" => !db.proj_events.is_empty(),
        "SELECT 1 FROM brokkr_queue_entries LIMIT 1" => !db.queue_entries.is_empty(),
        "SELECT 1 FROM brokkr_queue_waits LIMIT 1" => !db.queue_waits.is_empty(),
        "SELECT 1 FROM brokkr_provider_cooldowns LIMIT 1" => !db.cooldowns.is_empty(),
        _ => return None,
    };
    let rows = if non_empty {
        vec![vec![Some("1".into())]]
    } else {
        vec![]
    };
    Some(Ok((rows, "SELECT".into())))
}
