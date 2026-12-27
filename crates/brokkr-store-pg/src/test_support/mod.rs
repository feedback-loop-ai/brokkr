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

mod connection;
mod cooldown_sql;
pub(crate) mod dispatch_sql;
mod fence_sql;
pub mod fixtures;
pub use fence_sql::MultiTargetProxy;
mod kept_sql;
pub use kept_sql::LatchDbRow;
mod lock_table;
mod realm_sql;
pub(crate) mod schema_sql;
mod store_sql;
pub(crate) mod wire_frame;
pub(crate) mod worktree_sql;

#[cfg(test)]
mod tests;

use crate::PgConfig;
use connection::{accept_loop, bind_alias_with};
use lock_table::{
    acquire_advisory_lock, bump_fence_epoch, check_fence_share, parse_fence_read,
    release_conn_locks, release_session_lock, try_acquire_session_lock, wait_lock_table_until,
    LockTable, MOCK_LOCK_TIMEOUT,
};
use schema_sql::{exec_ddl_or_lock, exec_emptiness_probe, exec_schema};
use store_sql::exec_event_log;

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
    pub(crate) kept_runs: BTreeMap<String, kept_sql::KeptDbRow>,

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
    pub close_after_next_commit: usize,
    pub force_insert_event_error: Option<(String, String)>,
    pub force_coord_binding_error: Option<(String, String)>,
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
        let listener =
            bind_alias_with(|| TcpListener::bind("[::1]:0")).expect("bind mock pg alias");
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
                let stream = table.session_streams.get(owner).expect("stream registered");
                let _ = stream.shutdown(Shutdown::Both);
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
        for (addr, handle) in self.alias_handles.lock().unwrap().drain(..) {
            let _ = TcpStream::connect(addr);
            let _ = handle.join();
        }
    }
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
        schema_sql::resolved_schema(db, schema_override).unwrap_or("public".to_owned());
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

fn norm_eq(norm: &str, target: &str) -> bool {
    norm == target.split_whitespace().collect::<Vec<_>>().join(" ")
}

type SessionAction = fn(&(Mutex<LockTable>, Condvar), u64, i64) -> bool;

fn lock_result(ok: bool) -> SqlRes {
    Ok((
        vec![vec![Some(if ok { "t" } else { "f" }.into())]],
        "SELECT 1".into(),
    ))
}

fn exec_lock_sql<'a>(
    mut db: std::sync::MutexGuard<'a, MockDb>,
    locks: &(Mutex<LockTable>, Condvar),
    conn_id: u64,
    tx: &mut ConnTx,
    norm: &str,
    params: &[Option<String>],
) -> Result<SqlRes, std::sync::MutexGuard<'a, MockDb>> {
    if norm == "SELECT pg_advisory_xact_lock($1::bigint)" {
        capture_rr_snapshot(&db, tx, false);
        let key = pi64(params, 0);
        db.advisory_xact_locks.push((conn_id, key));
        drop(db);
        acquire_advisory_lock(locks, conn_id, key);
        return Ok(Ok((vec![vec![Some(String::new())]], "SELECT 1".into())));
    }
    if let Some(action) = match norm {
        "SELECT pg_try_advisory_lock($1::bigint)" => {
            Some(try_acquire_session_lock as SessionAction)
        }
        "SELECT pg_advisory_unlock($1::bigint)" => Some(release_session_lock as SessionAction),
        _ => None,
    } {
        drop(db);
        return Ok(lock_result(action(locks, conn_id, pi64(params, 0))));
    }
    if norm_eq(norm, crate::locks::BUMP_LOCK_FENCE_SQL) {
        if db.force_empty_returning {
            db.force_empty_returning = false;
            return Ok(Ok((vec![], "INSERT 0 0".into())));
        }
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
        return Ok(lock_result(ok));
    }
    Err(db)
}

fn before_commit(locks: &(Mutex<LockTable>, Condvar), norm: &str) {
    if norm == "COMMIT" {
        let pause = locks.0.lock().unwrap().pause_next_commit.take();
        if let Some(hook) = pause {
            hook();
        }
    }
}

fn is_epoch_query(norm: &str) -> bool {
    fence_sql::is_bump_epoch_sql(norm)
        || fence_sql::is_update_epoch_cooldown_sql(norm)
        || fence_sql::is_lock_epoch_share_sql(norm)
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
    before_commit(locks, &norm);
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
    if norm == "SELECT pg_try_advisory_xact_lock($1::bigint)" {
        return fence_sql::exec_try_advisory_xact(&mut db, locks, conn_id, pi64(params, 0));
    }
    let mut db = match exec_lock_sql(db, locks, conn_id, tx, &norm, params) {
        Ok(res) => return res,
        Err(db) => db,
    };
    if is_epoch_query(&norm) {
        let schema = schema_sql::resolved_schema(&db, tx.schema_override.as_deref())
            .unwrap_or("public".to_owned());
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
    if let Some(res) = kept_sql::exec_kept_runs(read_view, norm, params) {
        return res;
    }
    let res = exec_event_log(read_view, norm, params);
    if tx.active {
        note_candidate_lock(locks, conn_id, norm, &res);
    }
    res
}
