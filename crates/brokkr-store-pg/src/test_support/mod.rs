//! Stateful in-process PostgreSQL v3 wire-protocol mock server for offline tests.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::ports::{
    ClaimCandidate, ClaimOutcome, ClaimRequest, CoordinationStore, Judgement, NewEvent,
};
use brokkr_store::{Generation, StoreError};
use serde_json::{json, Value};

mod cooldown_sql;
pub(crate) mod dispatch_sql;
mod fence_sql;
pub use fence_sql::MultiTargetProxy;
mod realm_sql;
pub(crate) mod schema_sql;
mod store_sql;
pub(crate) mod wire_frame;
pub(crate) mod worktree_sql;

use crate::PgConfig;
use schema_sql::{exec_ddl_or_lock, exec_emptiness_probe, exec_schema};
use store_sql::exec_event_log;
use wire_frame::{
    data_row_payload, error_payload, read_client_frame, read_startup, row_description_payload,
    send_frame, try_send_frame,
};

pub fn route_advisory_key(provider: &str, route: &str) -> i64 {
    crate::locks::route_key(provider, route)
}

pub fn route_epoch_subject(provider: &str, route: &str) -> String {
    crate::fence_epochs::route_epoch_subject(provider, route)
}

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

/// Claim the first pending entry as `worker` under lease generation 1,
/// the judge admitting whatever it is offered: the claim of a test that
/// is not about admission.
pub fn claim_admitting(
    store: &dyn CoordinationStore,
    worker: &str,
    now: &str,
) -> Result<ClaimOutcome, StoreError> {
    let ask = ClaimRequest {
        worker,
        generation: Generation(1),
        now,
    };
    store.claim_next(&ask, &mut |_: &ClaimCandidate<'_>| Judgement::Admit)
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
    Option<i64>,
    Option<i64>,
);
pub type EventDbRow = (String, String, String, String, String);
pub type WorktreeDbRow = (String, String, String, String, String, String);
pub type LatchDbRow = (
    i64,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);
pub type QueryHook = Arc<dyn Fn(&mut MockDb) + Send + Sync>;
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
    pub run_claim_leases: BTreeMap<String, String>,
    pub events: BTreeMap<(String, i64), EventDbRow>,
    pub events_jsonb: BTreeMap<(String, i64), Option<String>>,
    pub proj_runs: BTreeMap<String, (String, String, String, i64, String)>,
    pub proj_events: BTreeMap<(String, i64), ProjEventRow>,
    pub proj_events_jsonb: BTreeMap<(String, i64), Option<String>>,
    pub schema_meta: BTreeMap<String, i64>,
    pub search_path: MockSearchPath,
    pub indexes: BTreeMap<(String, String), String>,
    pub index_defs: BTreeMap<(String, String), String>,
    pub omit_tables: BTreeSet<String>,
    pub denied_tables: BTreeSet<String>,
    pub column_select_grants: BTreeMap<String, BTreeSet<String>>,
    pub table_reference_grants: BTreeSet<String>,
    pub table_insert_grants: BTreeSet<String>,
    pub omit_columns: BTreeSet<(String, String)>,
    pub override_column_meta: BTreeMap<(String, String), (String, String)>,
    pub column_domain_types: BTreeMap<(String, String), String>,
    pub omit_checks: BTreeSet<(String, String)>,
    pub override_check_defs: BTreeMap<(String, String), String>,
    pub force_checkpoint_extra_rows: Vec<(i64, String)>,
    pub queue_next_id: i64,
    pub queue_entries: BTreeMap<i64, QueueRow>,
    pub queue_spawned_at: BTreeMap<i64, String>,
    /// Each entry's realm, where its launch selected one (decision 0152).
    pub queue_realms: BTreeMap<i64, String>,
    /// Each claimed entry's latest claim mark.
    pub queue_claim_marks: BTreeMap<i64, i64>,
    pub queue_waits: BTreeMap<(i64, i64), String>,
    pub queue_merges: BTreeMap<i64, Vec<(String, String, String)>>,
    pub cooldown_next_seq: i64,
    pub cooldowns: BTreeMap<i64, CooldownDbRow>,
    pub worktrees: BTreeMap<(String, String), WorktreeDbRow>,
    pub error_constraint: Option<String>,
    pub dispatch_next_gen: i64,
    pub dispatch_holders: BTreeMap<i64, (i32, String)>,
    pub queue_refusal_next_seq: i64,
    pub queue_refusals: BTreeMap<i64, (i64, String, String)>,
    pub queue_latch_next_seq: i64,
    pub queue_latches: BTreeMap<i64, LatchDbRow>,
    pub queue_repin_next_seq: i64,
    pub queue_repins: BTreeMap<i64, (i64, String, String, String, String)>,
    pub locked_queue_ids: BTreeSet<i64>,
    pub queries: Vec<String>,
    pub conn_queries: Vec<(u64, String)>,
    pub advisory_xact_locks: Vec<(u64, i64)>,
    pub force_next_error: Option<(String, String)>,
    pub force_insert_event_error: Option<(String, String)>,
    pub force_empty_returning: bool,
    pub force_zero_cooldown_insert: bool,
    pub default_repeatable_read: bool,
    pub committed_base: Option<Box<MockDb>>,
    pub created_tables: BTreeSet<String>,
    pub startup_options: Vec<String>,
    pub on_query: Option<(String, QueryHook)>,
    pub on_query_unlocked: Option<(String, Arc<dyn Fn() + Send + Sync>)>,
    pub fence_epochs: BTreeMap<(String, String), i64>,
    pub(crate) fence_cooldown_until: BTreeMap<(String, String), Option<i64>>,
    pub(crate) fence_seeded: BTreeMap<(String, String), bool>,
    pub(crate) event_log_bindings: BTreeSet<(String, String)>,
    pub(crate) coord_binding: BTreeMap<String, (String, String, String, i64)>,
    pub denied_insert_roles: BTreeSet<(String, String)>,
    pub(crate) denied_ddl_roles: BTreeSet<String>,
    pub system_identifier: String,
    pub database_oid: u32,
}

#[derive(Default)]
struct LockTable {
    held: BTreeMap<i64, (u64, usize)>,
    session_held: BTreeMap<i64, (u64, usize)>,
    waiters: BTreeMap<i64, usize>,
    epochs: fence_sql::EpochLockTable,
    candidate_rows: BTreeMap<u64, BTreeSet<i64>>,
}

#[derive(Default)]
pub(super) struct ConnTx {
    active: bool,
    repeatable_read: bool,
    rr_snapshot: Option<MockDb>,
    rollback_base: Option<MockDb>,
    schema_override: Option<String>,
    user: String,
    database: String,
}

static NEXT_MOCK_SYSTEM_ID: AtomicU64 = AtomicU64::new(1);

type ConnStreams = Arc<Mutex<BTreeMap<u64, TcpStream>>>;

pub struct MockPgServer {
    pub port: u16,
    pub db: Arc<Mutex<MockDb>>,
    locks: Arc<(Mutex<LockTable>, Condvar)>,
    conns: ConnStreams,
    next_conn_id: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
    alias_handles: Mutex<Vec<(SocketAddr, thread::JoinHandle<()>)>>,
}

impl MockPgServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock pg");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().unwrap().port();
        let sys_id = NEXT_MOCK_SYSTEM_ID.fetch_add(1, Ordering::Relaxed);
        let db = Arc::new(Mutex::new(MockDb {
            system_identifier: format!("700000000000000{sys_id:04}"),
            database_oid: 16384,
            ..MockDb::default()
        }));
        let locks = Arc::new((Mutex::new(LockTable::default()), Condvar::new()));
        let conns: ConnStreams = Arc::new(Mutex::new(BTreeMap::new()));
        let next_conn_id = Arc::new(AtomicU64::new(1));
        let stop = Arc::new(AtomicBool::new(false));
        let db_bg = Arc::clone(&db);
        let locks_bg = Arc::clone(&locks);
        let conns_bg = Arc::clone(&conns);
        let next_bg = Arc::clone(&next_conn_id);
        let stop_bg = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            accept_loop(listener, db_bg, locks_bg, conns_bg, next_bg, stop_bg)
        });
        Self {
            port,
            db,
            locks,
            conns,
            next_conn_id,
            stop,
            handle: Some(handle),
            alias_handles: Mutex::new(Vec::new()),
        }
    }

    pub fn advisory_lock_holder(&self, key: i64) -> Option<u64> {
        self.locks.0.lock().unwrap().held.get(&key).map(|&(c, _)| c)
    }

    pub fn kill_connection(&self, conn_id: u64) {
        if let Some(stream) = self.conns.lock().unwrap().remove(&conn_id) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn wait_for_advisory_release(&self, key: i64) {
        let (lock, cvar) = &*self.locks;
        let table = lock.lock().unwrap();
        let released = wait_lock_table_until(cvar, table, MOCK_LOCK_TIMEOUT, &mut |t| {
            !t.held.contains_key(&key)
        })
        .1;
        assert!(released, "timed out waiting for mock advisory lock release");
    }

    pub fn alias_url(&self) -> String {
        let listener = TcpListener::bind("[::1]:0")
            .or_else(|_| TcpListener::bind("127.0.0.1:0"))
            .expect("bind mock pg alias");
        listener.set_nonblocking(true).expect("nonblocking alias");
        let addr = listener.local_addr().unwrap();
        let db_bg = Arc::clone(&self.db);
        let locks_bg = Arc::clone(&self.locks);
        let conns_bg = Arc::clone(&self.conns);
        let next_bg = Arc::clone(&self.next_conn_id);
        let stop_bg = Arc::clone(&self.stop);
        let handle = thread::spawn(move || {
            accept_loop(listener, db_bg, locks_bg, conns_bg, next_bg, stop_bg)
        });
        self.alias_handles.lock().unwrap().push((addr, handle));
        format!("postgres://brokkr:pw@{addr}/brokkr")
    }

    pub fn fence_lock_connections(&self) -> (u64, u64, Vec<(u64, i64)>) {
        let db = self.db.lock().unwrap();
        let coord = db
            .conn_queries
            .iter()
            .rev()
            .find(|(_, sql)| sql.contains("FROM brokkr_provider_cooldowns WHERE until_at >"))
            .map(|(conn, _)| *conn)
            .expect("coordination fence query");
        let event = db
            .conn_queries
            .iter()
            .rev()
            .find(|(_, sql)| sql.starts_with("INSERT INTO brokkr_events"))
            .map(|(conn, _)| *conn)
            .expect("event insert query");
        (coord, event, db.advisory_xact_locks.clone())
    }

    pub fn last_query_connection(&self, prefix: &str) -> u64 {
        self.db
            .lock()
            .unwrap()
            .conn_queries
            .iter()
            .rev()
            .find(|(_, sql)| sql.starts_with(prefix))
            .map(|(conn, _)| *conn)
            .unwrap_or_else(|| panic!("no mock query starting with {prefix}"))
    }

    pub fn wait_for_epoch_waiter(&self, schema: &str, subject: &str) {
        fence_sql::wait_for_epoch_waiter(&self.locks, schema, subject, MOCK_LOCK_TIMEOUT);
    }

    /// A server whose three schema components stand at `version`, the
    /// rest of its state as `configure` seeds it.
    #[cfg(test)]
    pub(crate) fn seeded(version: i64, configure: impl FnOnce(&mut MockDb)) -> Self {
        let srv = Self::start();
        {
            let mut db = srv.db.lock().unwrap();
            for component in ["event_log", "projection", "coordination"] {
                db.schema_meta.insert(component.into(), version);
            }
            configure(&mut db);
        }
        srv
    }

    pub fn wait_for_advisory_waiter(&self, key: i64) {
        assert!(
            self.wait_for_advisory_waiter_within(key, MOCK_LOCK_TIMEOUT),
            "timed out waiting for mock advisory lock waiter"
        );
    }

    pub fn wait_for_advisory_waiter_within(&self, key: i64, limit: std::time::Duration) -> bool {
        let (lock, cvar) = &*self.locks;
        let table = lock.lock().unwrap();
        wait_lock_table_until(cvar, table, limit, &mut |t| {
            t.waiters.get(&key).copied().unwrap_or(0) > 0
        })
        .1
    }

    #[cfg(test)]
    pub(crate) fn locked_candidates(&self) -> Vec<i64> {
        self.locks
            .0
            .lock()
            .unwrap()
            .candidate_rows
            .values()
            .flatten()
            .copied()
            .collect()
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
        for (addr, handle) in self.alias_handles.lock().unwrap().drain(..) {
            let _ = TcpStream::connect(addr);
            let _ = handle.join();
        }
    }
}

fn accept_loop(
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

pub(super) const MOCK_LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

fn wait_lock_table_until<'a>(
    cvar: &Condvar,
    mut table: std::sync::MutexGuard<'a, LockTable>,
    limit: std::time::Duration,
    ready: &mut dyn FnMut(&LockTable) -> bool,
) -> (std::sync::MutexGuard<'a, LockTable>, bool) {
    let deadline = std::time::Instant::now() + limit;
    while !ready(&table) {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let (guard, res) = cvar.wait_timeout(table, remaining).unwrap();
        table = guard;
        if res.timed_out() {
            let ok = ready(&table);
            return (table, ok);
        }
    }
    (table, true)
}

fn acquire_advisory_lock(locks: &(Mutex<LockTable>, Condvar), conn_id: u64, key: i64) {
    let (lock, cvar) = locks;
    let mut table = lock.lock().unwrap();
    let is_held_by_other =
        |t: &LockTable| matches!(t.held.get(&key), Some(&(o, _)) if o != conn_id);
    if is_held_by_other(&table) {
        *table.waiters.entry(key).or_insert(0) += 1;
        cvar.notify_all();
        let (guard, acquired) = wait_lock_table_until(cvar, table, MOCK_LOCK_TIMEOUT, &mut |t| {
            !is_held_by_other(t)
        });
        table = guard;
        *table.waiters.get_mut(&key).expect("waiter registered") -= 1;
        assert!(acquired, "timed out waiting for mock advisory lock");
    }
    table
        .held
        .entry(key)
        .and_modify(|(_, count)| *count += 1)
        .or_insert((conn_id, 1));
}

fn try_acquire_session_lock(locks: &(Mutex<LockTable>, Condvar), conn_id: u64, key: i64) -> bool {
    let (lock, _) = locks;
    let mut table = lock.lock().unwrap();
    if matches!(table.session_held.get(&key), Some(&(o, _)) if o != conn_id) {
        return false;
    }
    table
        .session_held
        .entry(key)
        .and_modify(|(_, count)| *count += 1)
        .or_insert((conn_id, 1));
    true
}

fn release_session_lock(locks: &(Mutex<LockTable>, Condvar), conn_id: u64, key: i64) -> bool {
    let (lock, cvar) = locks;
    let mut table = lock.lock().unwrap();
    let unlocked = match table.session_held.get_mut(&key) {
        Some((owner, count)) if *owner == conn_id => {
            *count -= 1;
            if *count == 0 {
                table.session_held.remove(&key);
            }
            true
        }
        _ => false,
    };
    cvar.notify_all();
    unlocked
}

fn release_locks(locks: &(Mutex<LockTable>, Condvar), conn_id: u64, include_session: bool) {
    let (lock, cvar) = locks;
    let mut table = lock.lock().unwrap();
    table.held.retain(|_, (owner, _)| *owner != conn_id);
    table.epochs.release_conn(conn_id);
    table.candidate_rows.remove(&conn_id);
    if include_session {
        table.session_held.retain(|_, (owner, _)| *owner != conn_id);
    }
    cvar.notify_all();
}

fn release_conn_locks(locks: &(Mutex<LockTable>, Condvar), conn_id: u64) {
    release_locks(locks, conn_id, false);
}

fn release_all_conn_locks(locks: &(Mutex<LockTable>, Condvar), conn_id: u64) {
    release_locks(locks, conn_id, true);
}

fn serve_conn(
    mut stream: TcpStream,
    db: Arc<Mutex<MockDb>>,
    locks: Arc<(Mutex<LockTable>, Condvar)>,
    streams: ConnStreams,
    conn_id: u64,
) {
    let mut tx = ConnTx::default();
    let startup_body = read_startup(&mut stream);
    let startup = fence_sql::parse_startup_params(&startup_body);
    tx.user = startup.user;
    tx.database = startup.database;
    if let Some(opt) = startup.options {
        let mut locked = db.lock().unwrap();
        locked.startup_options.push(opt.clone());
        let schema = opt
            .strip_prefix("-c search_path=")
            .expect("mock startup options carry search_path");
        tx.schema_override = Some(schema.to_string());
        locked.search_path = MockSearchPath::Schemas(vec![schema.to_string()]);
    }
    send_frame(&mut stream, b'R', &0i32.to_be_bytes());
    send_frame(&mut stream, b'Z', b"I");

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
                        let mut ctag = cmd.into_bytes();
                        ctag.push(0);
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

fn rollback_mock_tx(db: &mut MockDb, tx: &mut ConnTx) {
    assert!(tx.active, "mock rollback outside transaction");
    tx.active = false;
    tx.rr_snapshot = None;
    if let Some(snap) = tx.rollback_base.take() {
        let queries = std::mem::take(&mut db.queries);
        let run_next_order = db.run_next_order;
        *db = snap;
        db.queries = queries;
        db.run_next_order = run_next_order;
    }
    db.force_empty_returning = false;
    db.force_zero_cooldown_insert = false;
    db.force_next_error = None;
    db.force_insert_event_error = None;
}

fn exec_tx_control(db: &mut MockDb, tx: &mut ConnTx, norm: &str) -> Option<(SqlRes, bool)> {
    if norm == "ROLLBACK" {
        rollback_mock_tx(db, tx);
        return Some((Ok((vec![], "ROLLBACK".into())), true));
    }
    if let Some(err) = db.force_next_error.take() {
        return Some((Err(err), false));
    }
    if norm == "BEGIN"
        || norm == "BEGIN TRANSACTION ISOLATION LEVEL READ COMMITTED"
        || norm == "BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"
    {
        tx.active = true;
        tx.repeatable_read = norm == "BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"
            || (norm == "BEGIN" && db.default_repeatable_read);
        tx.rr_snapshot = None;
        tx.rollback_base = None;
        return Some((Ok((vec![], "BEGIN".into())), false));
    }
    if norm == "COMMIT" {
        tx.active = false;
        tx.rr_snapshot = None;
        tx.rollback_base = None;
        db.committed_base = None;
        return Some((Ok((vec![], "COMMIT".into())), true));
    }
    None
}

fn has_nul_param(params: &[Option<String>]) -> bool {
    params
        .iter()
        .any(|p| p.as_deref().is_some_and(|val| val.as_bytes().contains(&0)))
}

pub(super) fn capture_rollback_base(db: &mut MockDb, tx: &mut ConnTx, is_read_only: bool) {
    if tx.active && !is_read_only && tx.rollback_base.is_none() {
        let mut snap = db.clone();
        snap.committed_base = None;
        snap.on_query = None;
        snap.on_query_unlocked = None;
        tx.rollback_base = Some(snap.clone());
        db.committed_base = Some(Box::new(snap));
    }
}

fn capture_rr_snapshot(db: &MockDb, tx: &mut ConnTx, clear_hook: bool) {
    if tx.repeatable_read && tx.rr_snapshot.is_none() {
        let mut committed = db
            .committed_base
            .as_deref()
            .cloned()
            .unwrap_or_else(|| db.clone());
        if clear_hook {
            committed.on_query = None;
            committed.on_query_unlocked = None;
        }
        tx.rr_snapshot = Some(committed);
    }
}

fn run_on_query_hook(db: &mut MockDb, norm: &str) {
    if let Some((trigger, hook)) = db.on_query.take() {
        if norm == trigger {
            hook(db);
        } else {
            db.on_query = Some((trigger, hook));
        }
    }
}

pub(super) fn exec_binding_or_ddl(
    db: &mut MockDb,
    schema_override: Option<&str>,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    let active_schema =
        schema_sql::resolved_schema(db, schema_override).unwrap_or_else(|| "public".into());
    fence_sql::exec_binding_query(db, &active_schema, norm, params)
        .or_else(|| exec_ddl_or_lock(db, schema_override, norm))
}

fn take_unlocked_hook(db: &mut MockDb, norm: &str) -> Option<Arc<dyn Fn() + Send + Sync>> {
    if db
        .on_query_unlocked
        .as_ref()
        .is_some_and(|(t, _)| t == norm)
    {
        db.on_query_unlocked.take().map(|(_, h)| h)
    } else {
        None
    }
}

fn exec_candidate_savepoint(table: &Mutex<LockTable>, conn_id: u64, norm: &str) -> Option<SqlRes> {
    let tag = match norm {
        "SAVEPOINT queue_candidate" => "SAVEPOINT",
        "ROLLBACK TO SAVEPOINT queue_candidate" => {
            table.lock().unwrap().candidate_rows.remove(&conn_id);
            "ROLLBACK"
        }
        _ => return None,
    };
    Some(Ok((vec![], tag.into())))
}

fn note_candidate_lock(table: &Mutex<LockTable>, conn_id: u64, norm: &str, res: &SqlRes) {
    if !norm.ends_with("FOR UPDATE SKIP LOCKED LIMIT 1") {
        return;
    }
    if let Ok((rows, _)) = res {
        for row in rows {
            table
                .lock()
                .unwrap()
                .candidate_rows
                .entry(conn_id)
                .or_default()
                .insert(pi64(row, 0));
        }
    }
}

fn exec_sql(
    db_arc: &Arc<Mutex<MockDb>>,
    locks: &(Mutex<LockTable>, Condvar),
    conn_id: u64,
    tx: &mut ConnTx,
    sql: &str,
    params: &[Option<String>],
) -> SqlRes {
    let norm: String = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut db = db_arc.lock().unwrap();
    db.queries.push(norm.clone());
    db.conn_queries.push((conn_id, norm.clone()));

    if let Some((res, release_locks)) = exec_tx_control(&mut db, tx, &norm) {
        drop(db);
        if release_locks {
            release_conn_locks(locks, conn_id);
        }
        return res;
    }
    if let Some(res) = exec_candidate_savepoint(&locks.0, conn_id, &norm) {
        return res;
    }
    if has_nul_param(params) {
        return Err((
            "22P05".into(),
            "invalid byte sequence for encoding \"UTF8\": 0x00".into(),
        ));
    }
    if norm == "SELECT pg_advisory_xact_lock($1::bigint)" {
        capture_rr_snapshot(&db, tx, false);
        let key = pi64(params, 0);
        db.advisory_xact_locks.push((conn_id, key));
        drop(db);
        acquire_advisory_lock(locks, conn_id, key);
        return Ok((vec![vec![Some(String::new())]], "SELECT 1".into()));
    }
    if norm == "SELECT pg_try_advisory_xact_lock($1::bigint)" {
        return fence_sql::exec_try_advisory_xact(&mut db, locks, conn_id, pi64(params, 0));
    }
    if norm == "SELECT pg_try_advisory_lock($1::bigint)" {
        let key = pi64(params, 0);
        drop(db);
        let ok = try_acquire_session_lock(locks, conn_id, key);
        return Ok((
            vec![vec![Some(if ok { "t" } else { "f" }.into())]],
            "SELECT 1".into(),
        ));
    }
    if norm == "SELECT pg_advisory_unlock($1::bigint)" {
        let key = pi64(params, 0);
        drop(db);
        let ok = release_session_lock(locks, conn_id, key);
        return Ok((
            vec![vec![Some(if ok { "t" } else { "f" }.into())]],
            "SELECT 1".into(),
        ));
    }
    if fence_sql::is_bump_epoch_sql(&norm)
        || fence_sql::is_update_epoch_cooldown_sql(&norm)
        || fence_sql::is_lock_epoch_share_sql(&norm)
    {
        let schema = schema_sql::resolved_schema(&db, tx.schema_override.as_deref())
            .unwrap_or_else(|| "public".into());
        drop(db);
        return fence_sql::exec_fence_epoch_query(
            db_arc, locks, conn_id, tx, &schema, &norm, params,
        );
    }
    let is_read_only = norm.starts_with("SELECT ") && !norm.contains("FOR UPDATE");
    capture_rollback_base(&mut db, tx, is_read_only);
    if let Some(res) = fence_sql::check_role_acl(&db, &tx.user, &norm) {
        return res;
    }
    if norm
        == "SELECT run_id, seq, envelope_json FROM brokkr_events WHERE event_type IN ('effect/failed', 'effect/indeterminate')"
    {
        return fence_sql::select_wait_events(&db);
    }
    if let Some(res) = exec_binding_or_ddl(&mut db, tx.schema_override.as_deref(), &norm, params) {
        return res;
    }
    if tx.active {
        capture_rr_snapshot(&db, tx, true);
    }
    run_on_query_hook(&mut db, &norm);
    let unlocked_hook = take_unlocked_hook(&mut db, &norm);
    if let Some(hook) = unlocked_hook {
        drop(db);
        hook();
        db = db_arc.lock().unwrap();
    }
    exec_statement(&mut db, &locks.0, conn_id, tx, &norm, params, is_read_only)
}

fn exec_statement(
    db: &mut MockDb,
    locks: &Mutex<LockTable>,
    conn_id: u64,
    tx: &mut ConnTx,
    norm: &str,
    params: &[Option<String>],
    is_read_only: bool,
) -> SqlRes {
    let read_view: &mut MockDb = if is_read_only {
        tx.rr_snapshot.as_mut().unwrap_or(db)
    } else {
        db
    };
    if let Some(res) = exec_emptiness_probe(read_view, norm) {
        return res;
    }
    if let Some(res) = exec_schema(
        read_view,
        tx.schema_override.as_deref(),
        &tx.database,
        &tx.user,
        norm,
        params,
    ) {
        return res;
    }
    let res = exec_event_log(read_view, norm, params);
    if tx.active {
        note_candidate_lock(locks, conn_id, norm, &res);
    }
    res
}
