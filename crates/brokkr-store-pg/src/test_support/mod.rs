//! Stateful in-process PostgreSQL v3 wire-protocol mock server for offline tests.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::ports::{
    ClaimCandidate, ClaimOutcome, ClaimRequest, CoordinationStore, Judgement, NewEvent,
};
use brokkr_store::{Generation, StoreError};
use serde_json::{json, Value};

pub(crate) mod dispatch_sql;
mod lock_table;
pub(crate) mod schema_sql;
mod store_sql;
pub(crate) mod wire_frame;
pub(crate) mod worktree_sql;

use crate::PgConfig;
use lock_table::{
    acquire_advisory_lock, bump_fence_epoch, check_fence_share, parse_fence_read,
    release_all_conn_locks, release_conn_locks, release_session_lock, take_kill_after_check_hook,
    try_acquire_session_lock, wait_lock_table_until, LockTable, MOCK_LOCK_TIMEOUT,
};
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
    pub omit_columns: BTreeSet<(String, String)>,
    pub override_column_meta: BTreeMap<(String, String), (String, String)>,
    pub omit_checks: BTreeSet<(String, String)>,
    pub override_check_defs: BTreeMap<(String, String), String>,
    pub force_checkpoint_extra_rows: Vec<(i64, String)>,
    pub queue_next_id: i64,
    pub queue_entries: BTreeMap<i64, QueueRow>,
    pub queue_spawned_at: BTreeMap<i64, String>,
    pub queue_waits: BTreeMap<(i64, i64), String>,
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
    pub force_next_error: Option<(String, String)>,
    pub close_after_next_commit: usize,
    pub force_insert_event_error: Option<(String, String)>,
    pub force_empty_returning: bool,
    pub force_zero_cooldown_insert: bool,
    pub default_repeatable_read: bool,
    pub committed_base: Option<Box<MockDb>>,
    pub created_tables: BTreeSet<String>,
    pub startup_options: Vec<String>,
    pub on_query: Option<(String, QueryHook)>,
}

#[derive(Default)]
struct ConnTx {
    active: bool,
    repeatable_read: bool,
    rr_snapshot: Option<MockDb>,
    rollback_base: Option<MockDb>,
}

pub struct MockPgServer {
    pub port: u16,
    pub db: Arc<Mutex<MockDb>>,
    locks: Arc<(Mutex<LockTable>, Condvar)>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockPgServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock pg");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().unwrap().port();
        let db = Arc::new(Mutex::new(MockDb::default()));
        let locks = Arc::new((Mutex::new(LockTable::default()), Condvar::new()));
        let next_conn_id = Arc::new(AtomicU64::new(1));
        let stop = Arc::new(AtomicBool::new(false));
        let db_bg = Arc::clone(&db);
        let locks_bg = Arc::clone(&locks);
        let stop_bg = Arc::clone(&stop);
        let handle =
            thread::spawn(move || accept_loop(listener, db_bg, locks_bg, next_conn_id, stop_bg));
        Self {
            port,
            db,
            locks,
            stop,
            handle: Some(handle),
        }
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

    pub fn url(&self) -> String {
        format!("postgres://brokkr:pw@127.0.0.1:{}/brokkr", self.port)
    }

    pub fn config(&self) -> PgConfig {
        PgConfig::parse(&self.url()).unwrap()
    }

    /// Close only the TCP connections currently holding PostgreSQL session
    /// advisory locks, leaving all journal query connections live, and wait
    /// until the server releases their session locks.
    pub fn close_advisory_lock_sessions(&self) {
        self.close_advisory_lock_owners(|_| true);
    }

    /// Close only the TCP connection holding the PostgreSQL session advisory
    /// lock for `(namespace, subject)`, leaving all other lock and query
    /// sessions live.
    #[cfg(test)]
    pub(crate) fn clear_session_lock_without_closing(&self, namespace: &str, subject: &str) {
        let target = crate::locks::advisory_key(namespace, subject);
        let mut table = self.locks.0.lock().unwrap();
        table.session_held.remove(&target);
    }

    pub fn close_advisory_lock_session_for(&self, namespace: &str, subject: &str) {
        let target = crate::locks::advisory_key(namespace, subject);
        self.close_advisory_lock_owners(|key| key == target);
    }

    /// Arm a one-shot hook that fires immediately AFTER the next
    /// `CHECK_ADVISORY_LOCK_SQL` for `(namespace, subject)` answers `"t"`:
    /// it releases the session lock, closes the advisory session TCP socket,
    /// and invokes `on_killed` so a local peer can take the lock before any
    /// subsequent write on that session runs.
    pub fn kill_session_after_next_advisory_check(
        &self,
        namespace: &str,
        subject: &str,
        on_killed: impl FnOnce() + Send + 'static,
    ) {
        let target = crate::locks::advisory_key(namespace, subject);
        let mut table = self.locks.0.lock().unwrap();
        table.kill_after_check.insert(target, Box::new(on_killed));
    }

    /// Arm a one-shot hook that pauses the next `COMMIT` statement BEFORE it
    /// commits or releases transaction row locks (`FOR SHARE`).
    pub fn pause_next_commit(&self, on_pause: impl FnOnce() + Send + 'static) {
        let mut table = self.locks.0.lock().unwrap();
        table.pause_next_commit = Some(Box::new(on_pause));
    }

    /// Wait until a new session lock holder is blocked trying to bump the
    /// fence epoch for `(namespace, subject)` behind an active `FOR SHARE`.
    pub fn wait_for_fence_bump_waiter(
        &self,
        namespace: &str,
        subject: &str,
        limit: std::time::Duration,
    ) -> bool {
        let target = crate::locks::advisory_key(namespace, subject);
        let (lock, cvar) = &*self.locks;
        let table = lock.lock().unwrap();
        wait_lock_table_until(cvar, table, limit, &mut |t| {
            t.fence_bump_waiters.get(&target).copied().unwrap_or(0) > 0
        })
        .1
    }

    /// Return the current committed fence epoch for `(namespace, subject)`.
    pub fn fence_epoch(&self, namespace: &str, subject: &str) -> Option<i64> {
        let target = crate::locks::advisory_key(namespace, subject);
        self.locks
            .0
            .lock()
            .unwrap()
            .fence_epochs
            .get(&target)
            .copied()
    }

    /// Remove only the `brokkr_lock_fences` row for `(namespace, subject)`
    /// while leaving any live advisory-lock session intact.
    #[cfg(test)]
    pub(crate) fn clear_fence_epoch_for(&self, namespace: &str, subject: &str) {
        let target = crate::locks::advisory_key(namespace, subject);
        self.locks.0.lock().unwrap().fence_epochs.remove(&target);
        self.locks.1.notify_all();
    }

    fn close_advisory_lock_owners(&self, matches: impl Fn(i64) -> bool) {
        let (lock, cvar) = &*self.locks;
        let dropped: BTreeSet<u64> = {
            let table = lock.lock().unwrap();
            let owners: BTreeSet<u64> = table
                .session_held
                .iter()
                .filter(|&(&key, _)| matches(key))
                .map(|(_, &(owner, _))| owner)
                .collect();
            for owner in &owners {
                if let Some(stream) = table.session_streams.get(owner) {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                }
            }
            owners
        };
        assert!(
            !dropped.is_empty(),
            "expected at least one held advisory lock session to close"
        );
        let table = lock.lock().unwrap();
        let (_table, cleared) = wait_lock_table_until(cvar, table, MOCK_LOCK_TIMEOUT, &mut |t| {
            !t.session_held
                .values()
                .any(|(owner, _)| dropped.contains(owner))
        });
        assert!(
            cleared,
            "timed out waiting for closed advisory lock session"
        );
    }
}

impl Drop for MockPgServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        let _ = self.handle.take().expect("mock server thread").join();
    }
}

fn accept_loop(
    listener: TcpListener,
    db: Arc<Mutex<MockDb>>,
    locks: Arc<(Mutex<LockTable>, Condvar)>,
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
        let conn_id = next_conn_id.fetch_add(1, Ordering::Relaxed);
        conns.push(thread::spawn(move || {
            serve_conn(stream, db_c, locks_c, conn_id)
        }));
    }
    for c in conns {
        let _ = c.join();
    }
}

fn parse_startup_options(body: &[u8]) -> Option<String> {
    let mut rest = body.get(4..)?;
    while !rest.is_empty() && rest[0] != 0 {
        let key_end = rest.iter().position(|&b| b == 0)?;
        let key = std::str::from_utf8(&rest[..key_end]).ok()?;
        rest = &rest[key_end + 1..];
        let val_end = rest.iter().position(|&b| b == 0)?;
        let val = std::str::from_utf8(&rest[..val_end]).ok()?;
        rest = &rest[val_end + 1..];
        if key == "options" {
            return Some(val.to_string());
        }
    }
    None
}

fn serve_conn(
    mut stream: TcpStream,
    db: Arc<Mutex<MockDb>>,
    locks: Arc<(Mutex<LockTable>, Condvar)>,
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
    let startup_body = read_startup(&mut stream);
    if let Some(opt) = parse_startup_options(&startup_body) {
        let mut locked = db.lock().unwrap();
        locked.startup_options.push(opt.clone());
        let schema = opt
            .strip_prefix("-c search_path=")
            .expect("mock startup options carry search_path");
        locked.search_path = MockSearchPath::Schemas(vec![schema.to_string()]);
    }
    send_frame(&mut stream, b'R', &0i32.to_be_bytes());
    let mut backend_key = [0; 8];
    backend_key[..4].copy_from_slice(&i32::try_from(conn_id).unwrap().to_be_bytes());
    send_frame(&mut stream, b'K', &backend_key);
    send_frame(&mut stream, b'Z', b"I");

    let mut pending_sql = String::new();
    let mut pending_params: Vec<Option<String>> = Vec::new();
    let mut tx = ConnTx::default();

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
                        send_frame(&mut stream, b'C', &ctag);
                        send_frame(&mut stream, b'Z', if tx.active { b"T" } else { b"I" });
                    }
                    Err((code, msg)) => {
                        let constraint = db.lock().unwrap().error_constraint.take();
                        send_frame(
                            &mut stream,
                            b'E',
                            &error_payload(&code, &msg, constraint.as_deref()),
                        );
                        send_frame(&mut stream, b'Z', if tx.active { b"E" } else { b"I" });
                    }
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

fn capture_rollback_base(db: &mut MockDb, tx: &mut ConnTx, is_read_only: bool) {
    if tx.active && !is_read_only && tx.rollback_base.is_none() {
        let mut snap = db.clone();
        snap.committed_base = None;
        snap.on_query = None;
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

fn norm_eq(norm: &str, target: &str) -> bool {
    norm == target.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn exec_lock_sql<'a>(
    db: std::sync::MutexGuard<'a, MockDb>,
    locks: &(Mutex<LockTable>, Condvar),
    conn_id: u64,
    tx: &mut ConnTx,
    norm: &str,
    params: &[Option<String>],
) -> Result<SqlRes, std::sync::MutexGuard<'a, MockDb>> {
    if norm == "SELECT pg_advisory_xact_lock($1::bigint)" {
        capture_rr_snapshot(&db, tx, false);
        drop(db);
        acquire_advisory_lock(locks, conn_id, pi64(params, 0));
        return Ok(Ok((vec![vec![Some(String::new())]], "SELECT 1".into())));
    }
    if norm == "SELECT pg_try_advisory_lock($1::bigint)" {
        drop(db);
        let ok = try_acquire_session_lock(locks, conn_id, pi64(params, 0));
        return Ok(Ok((
            vec![vec![Some(if ok { "t" } else { "f" }.into())]],
            "SELECT 1".into(),
        )));
    }
    if norm == "SELECT pg_advisory_unlock($1::bigint)" {
        drop(db);
        let ok = release_session_lock(locks, conn_id, pi64(params, 0));
        return Ok(Ok((
            vec![vec![Some(if ok { "t" } else { "f" }.into())]],
            "SELECT 1".into(),
        )));
    }
    if norm_eq(norm, crate::locks::BUMP_LOCK_FENCE_SQL) {
        drop(db);
        let epoch = bump_fence_epoch(locks, conn_id, pi64(params, 0));
        return Ok(Ok((
            vec![vec![Some(epoch.to_string())]],
            "INSERT 0 1".into(),
        )));
    }
    if let Some(take_share) = parse_fence_read(norm) {
        drop(db);
        let rows = check_fence_share(locks, conn_id, pi64(params, 0), take_share)
            .map(|epoch| vec![vec![Some(epoch.to_string())]])
            .unwrap_or_default();
        return Ok(Ok((rows, "SELECT 1".into())));
    }
    let self_check = norm_eq(norm, crate::locks::CHECK_ADVISORY_LOCK_SQL);
    let peer_check = norm_eq(norm, crate::locks::CHECK_PEER_LOCK_SQL);
    if self_check || peer_check {
        let pid = if peer_check {
            pi64(params, 1) as u64
        } else {
            conn_id
        };
        let key = pi64(params, 0);
        drop(db);
        let ok = locks
            .0
            .lock()
            .unwrap()
            .session_held
            .get(&key)
            .is_some_and(|&(owner, _)| owner == pid);
        return Ok(Ok((
            vec![vec![Some(if ok { "t" } else { "f" }.into())]],
            "SELECT 1".into(),
        )));
    }
    Err(db)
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
    if norm == "COMMIT" {
        let pause = locks.0.lock().unwrap().pause_next_commit.take();
        if let Some(hook) = pause {
            hook();
        }
    }
    let mut db = db_arc.lock().unwrap();
    db.queries.push(norm.clone());

    if let Some((res, release_locks)) = exec_tx_control(&mut db, tx, &norm) {
        drop(db);
        if release_locks {
            release_conn_locks(locks, conn_id);
        }
        return res;
    }
    if has_nul_param(params) {
        return Err((
            "22P05".into(),
            "invalid byte sequence for encoding \"UTF8\": 0x00".into(),
        ));
    }
    let mut db = match exec_lock_sql(db, locks, conn_id, tx, &norm, params) {
        Ok(res) => return res,
        Err(db) => db,
    };
    let is_read_only = norm.starts_with("SELECT ") && !norm.contains("FOR UPDATE");
    capture_rollback_base(&mut db, tx, is_read_only);
    if let Some(res) = exec_ddl_or_lock(&mut db, &norm) {
        return res;
    }
    if tx.active {
        capture_rr_snapshot(&db, tx, true);
    }
    run_on_query_hook(&mut db, &norm);
    let read_view: &mut MockDb = if is_read_only {
        tx.rr_snapshot.as_mut().unwrap_or(&mut db)
    } else {
        &mut db
    };
    if let Some(res) = exec_emptiness_probe(read_view, &norm) {
        return res;
    }
    if let Some(res) = exec_schema(read_view, &norm, params) {
        return res;
    }
    exec_event_log(read_view, &norm, params)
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
        "SELECT 1 FROM brokkr_worktrees LIMIT 1" => !db.worktrees.is_empty(),
        "SELECT 1 FROM brokkr_queue_latches LIMIT 1" => !db.queue_latches.is_empty(),
        _ => return None,
    };
    let rows = if non_empty {
        vec![vec![Some("1".into())]]
    } else {
        vec![]
    };
    Some(Ok((rows, "SELECT".into())))
}

fn exec_ddl_or_lock(db: &mut MockDb, norm: &str) -> Option<SqlRes> {
    if norm.starts_with("CREATE INDEX") {
        let missing_priority = norm.contains("brokkr_queue_entries")
            && db
                .omit_columns
                .contains(&("brokkr_queue_entries".into(), "priority".into()));
        if missing_priority {
            return Some(Err((
                "42703".into(),
                "column \"priority\" does not exist".into(),
            )));
        }
        let rest = norm
            .strip_prefix("CREATE INDEX IF NOT EXISTS ")
            .expect("mock CREATE INDEX uses IF NOT EXISTS");
        let name = rest
            .split_whitespace()
            .next()
            .expect("CREATE INDEX names an index");
        let schema = db
            .search_path
            .current_schema()
            .expect("mock search_path has a current schema");
        db.index_defs
            .insert((schema, name.to_string()), norm.to_string());
        return Some(Ok((vec![], "CREATE INDEX".into())));
    }
    if norm.starts_with("DROP INDEX") {
        drop_mock_index(db, norm);
        return Some(Ok((vec![], "DROP INDEX".into())));
    }
    if norm.starts_with("CREATE OR REPLACE FUNCTION ") {
        return Some(Ok((vec![], "CREATE FUNCTION".into())));
    }
    if norm.starts_with("DROP TRIGGER IF EXISTS ") {
        return Some(Ok((vec![], "DROP TRIGGER".into())));
    }
    if norm.starts_with("CREATE TRIGGER ") {
        return Some(Ok((vec![], "CREATE TRIGGER".into())));
    }
    if let Some(rest) = norm.strip_prefix("CREATE TABLE IF NOT EXISTS ") {
        let table_name = rest
            .split_whitespace()
            .next()
            .expect("CREATE TABLE names a table");
        db.created_tables.insert(table_name.to_string());
        db.omit_tables.remove(table_name);
        return Some(Ok((vec![], "CREATE TABLE".into())));
    }

    if norm.starts_with("LOCK TABLE ") {
        return Some(Ok((vec![], "LOCK TABLE".into())));
    }
    None
}
