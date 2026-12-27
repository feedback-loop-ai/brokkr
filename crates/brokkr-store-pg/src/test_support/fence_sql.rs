//! Fence-epoch row locking, startup parameter parsing, role ACL simulation,
//! and multi-target TCP routing proxy for `MockPgServer`.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::{pstr, MockDb, SqlRes};

pub(super) fn is_epoch_query(norm: &str) -> bool {
    is_bump_epoch_sql(norm) || is_update_epoch_cooldown_sql(norm) || is_lock_epoch_share_sql(norm)
}

#[derive(Clone, Debug)]
pub(super) struct StartupParams {
    pub(super) user: String,
    pub(super) database: String,
    pub(super) options: Option<String>,
}

pub(super) fn parse_startup_params(body: &[u8]) -> StartupParams {
    let mut user = "brokkr".to_string();
    let mut database = "brokkr".to_string();
    let mut options = None;
    let Some(mut rest) = body.get(4..) else {
        return StartupParams {
            user,
            database,
            options,
        };
    };
    while !rest.is_empty() && rest[0] != 0 {
        let Some(key_end) = rest.iter().position(|&b| b == 0) else {
            break;
        };
        let Ok(key) = std::str::from_utf8(&rest[..key_end]) else {
            break;
        };
        rest = &rest[key_end + 1..];
        let Some(val_end) = rest.iter().position(|&b| b == 0) else {
            break;
        };
        let Ok(val) = std::str::from_utf8(&rest[..val_end]) else {
            break;
        };
        rest = &rest[val_end + 1..];
        match key {
            "user" => user = val.to_string(),
            "database" => database = val.to_string(),
            "options" => options = Some(val.to_string()),
            _ => {}
        }
    }
    StartupParams {
        user,
        database,
        options,
    }
}

pub(super) fn check_role_acl(db: &MockDb, user: &str, norm: &str) -> Option<SqlRes> {
    if db.denied_ddl_roles.contains(user)
        && (norm.starts_with("CREATE ")
            || norm.starts_with("ALTER ")
            || norm.starts_with("DROP ")
            || norm.starts_with("LOCK TABLE"))
    {
        return Some(Err((
            "42501".into(),
            format!("permission denied for schema DDL by role {user}"),
        )));
    }
    let table = if norm.starts_with("INSERT INTO brokkr_events") {
        "brokkr_events"
    } else if norm.starts_with("INSERT INTO brokkr_projected_events") {
        "brokkr_projected_events"
    } else {
        return None;
    };
    if db
        .denied_insert_roles
        .contains(&(user.to_string(), table.to_string()))
    {
        return Some(Err((
            "42501".into(),
            format!("permission denied for table {table}"),
        )));
    }
    None
}

pub(super) fn exec_try_advisory_xact(
    db: &mut MockDb,
    locks: &(Mutex<super::LockTable>, Condvar),
    conn_id: u64,
    key: i64,
) -> SqlRes {
    let (lock, _) = locks;
    let mut table = lock.lock().unwrap();
    let ok = if matches!(table.held.get(&key), Some(&(o, _)) if o != conn_id) {
        false
    } else {
        table
            .held
            .entry(key)
            .and_modify(|(_, count)| *count += 1)
            .or_insert((conn_id, 1));
        true
    };
    drop(table);
    if ok {
        db.advisory_xact_locks.push((conn_id, key));
    }
    Ok((
        vec![vec![Some(if ok { "t" } else { "f" }.into())]],
        "SELECT 1".into(),
    ))
}

enum EpochLockMode {
    Shared(BTreeMap<u64, usize>),
    Exclusive(u64, usize),
}

#[derive(Default)]
pub(super) struct EpochLockTable {
    held: BTreeMap<(String, String), EpochLockMode>,
    waiters: BTreeMap<(String, String), usize>,
}

impl EpochLockTable {
    pub(super) fn conflicts(&self, key: &(String, String), conn_id: u64, exclusive: bool) -> bool {
        match self.held.get(key) {
            None => false,
            Some(EpochLockMode::Exclusive(owner, _)) => *owner != conn_id,
            Some(EpochLockMode::Shared(holders)) => {
                exclusive && holders.keys().any(|&owner| owner != conn_id)
            }
        }
    }

    pub(super) fn grant(&mut self, key: (String, String), conn_id: u64, exclusive: bool) {
        match self.held.get_mut(&key) {
            Some(EpochLockMode::Exclusive(owner, count)) if *owner == conn_id => *count += 1,
            Some(EpochLockMode::Shared(holders)) => {
                if exclusive {
                    let prev = holders.remove(&conn_id).unwrap_or(0);
                    self.held
                        .insert(key, EpochLockMode::Exclusive(conn_id, prev + 1));
                } else {
                    *holders.entry(conn_id).or_insert(0) += 1;
                }
            }
            _ if exclusive => {
                self.held.insert(key, EpochLockMode::Exclusive(conn_id, 1));
            }
            _ => {
                let mut holders = BTreeMap::new();
                holders.insert(conn_id, 1);
                self.held.insert(key, EpochLockMode::Shared(holders));
            }
        }
    }

    pub(super) fn release_conn(&mut self, conn_id: u64) {
        let keys: Vec<_> = self.held.keys().cloned().collect();
        for key in keys {
            let remove = self.held.get_mut(&key).is_some_and(|mode| match mode {
                EpochLockMode::Exclusive(owner, _) => *owner == conn_id,
                EpochLockMode::Shared(holders) => {
                    holders.remove(&conn_id);
                    holders.is_empty()
                }
            });
            if remove {
                self.held.remove(&key);
            }
        }
    }

    pub(super) fn has_waiter(&self, key: &(String, String)) -> bool {
        self.waiters.get(key).copied().unwrap_or(0) > 0
    }
}

pub(super) fn acquire_epoch_lock(
    locks: &(Mutex<super::LockTable>, Condvar),
    conn_id: u64,
    key: (String, String),
    exclusive: bool,
    limit: Duration,
) {
    let (lock, cvar) = locks;
    let mut table = lock.lock().unwrap();
    if table.epochs.conflicts(&key, conn_id, exclusive) {
        *table.epochs.waiters.entry(key.clone()).or_insert(0) += 1;
        cvar.notify_all();
        let deadline = Instant::now() + limit;
        let mut acquired = false;
        while table.epochs.conflicts(&key, conn_id, exclusive) {
            let rem = deadline.saturating_duration_since(Instant::now());
            let (guard, res) = cvar.wait_timeout(table, rem).unwrap();
            table = guard;
            if res.timed_out() {
                break;
            }
        }
        if !table.epochs.conflicts(&key, conn_id, exclusive) {
            acquired = true;
        }
        *table
            .epochs
            .waiters
            .get_mut(&key)
            .expect("epoch waiter registered") -= 1;
        assert!(acquired, "timed out waiting for mock fence epoch lock");
    }
    table.epochs.grant(key, conn_id, exclusive);
}

pub(super) fn wait_for_epoch_waiter(
    locks: &(Mutex<super::LockTable>, Condvar),
    schema: &str,
    subject: &str,
    limit: Duration,
) {
    let (lock, cvar) = locks;
    let key = (schema.to_string(), subject.to_string());
    let mut table = lock.lock().unwrap();
    let deadline = Instant::now() + limit;
    while !table.epochs.has_waiter(&key) {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            panic!("timed out waiting for mock fence epoch waiter on {schema}.{subject}");
        }
        let (guard, _res) = cvar.wait_timeout(table, rem).unwrap();
        table = guard;
    }
}

pub(super) fn is_bump_epoch_sql(norm: &str) -> bool {
    norm.starts_with("INSERT INTO brokkr_fence_epochs (subject, epoch")
}

pub(super) fn is_update_epoch_cooldown_sql(norm: &str) -> bool {
    norm.starts_with("UPDATE brokkr_fence_epochs SET cooldown_until = GREATEST")
}

pub(super) fn is_lock_epoch_share_sql(norm: &str) -> bool {
    norm == "SELECT epoch, cooldown_until, seeded FROM brokkr_fence_epochs WHERE subject = $1 FOR SHARE"
}

fn pg_greatest(cur: Option<i64>, cand: Option<i64>) -> Option<i64> {
    match (cur, cand) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

pub(super) fn apply_bump_epoch(db: &mut MockDb, schema: &str, params: &[Option<String>]) -> SqlRes {
    if db.force_empty_returning {
        return Ok((Vec::new(), "INSERT 0 0".into()));
    }
    let subject = pstr(params, 0).to_string();
    let key = (schema.to_string(), subject);
    let cand = params
        .get(1)
        .and_then(|p| p.as_deref())
        .map(|raw| raw.parse::<i64>().expect("cooldown_until i64 param"));
    let (new_epoch, until_val, seeded) = if let Some(entry) = db.fence_epochs.get_mut(&key) {
        *entry += 1;
        let new_epoch = *entry;
        let seeded = *db.fence_seeded.entry(key.clone()).or_insert(false);
        let until_entry = db.fence_cooldown_until.entry(key).or_insert(None);
        *until_entry = pg_greatest(*until_entry, cand);
        (new_epoch, *until_entry, seeded)
    } else {
        db.fence_epochs.insert(key.clone(), 1);
        db.fence_seeded.insert(key.clone(), false);
        db.fence_cooldown_until.insert(key, cand);
        (1, cand, false)
    };
    Ok((
        vec![vec![
            Some(new_epoch.to_string()),
            until_val.map(|v| v.to_string()),
            Some(if seeded { "1" } else { "0" }.into()),
        ]],
        "INSERT 0 1".into(),
    ))
}

pub(super) fn apply_update_epoch_cooldown(
    db: &mut MockDb,
    schema: &str,
    params: &[Option<String>],
) -> SqlRes {
    let subject = pstr(params, 0).to_string();
    let cand = params
        .get(1)
        .and_then(|p| p.as_deref())
        .map(|raw| raw.parse::<i64>().expect("cooldown_until i64 param"));
    let key = (schema.to_string(), subject);
    if db.fence_epochs.contains_key(&key) {
        let entry = db.fence_cooldown_until.entry(key.clone()).or_insert(None);
        *entry = pg_greatest(*entry, cand);
        db.fence_seeded.insert(key, true);
        Ok((Vec::new(), "UPDATE 1".into()))
    } else {
        Ok((Vec::new(), "UPDATE 0".into()))
    }
}

pub(super) fn apply_lock_epoch_share(
    db: &MockDb,
    schema: &str,
    params: &[Option<String>],
) -> SqlRes {
    let subject = pstr(params, 0).to_string();
    let key = (schema.to_string(), subject);
    let rows = db
        .fence_epochs
        .get(&key)
        .map(|epoch| {
            let until = db.fence_cooldown_until.get(&key).copied().flatten();
            let seeded = db.fence_seeded.get(&key).copied().unwrap_or(false);
            vec![vec![
                Some(epoch.to_string()),
                until.map(|v| v.to_string()),
                Some(if seeded { "1" } else { "0" }.into()),
            ]]
        })
        .unwrap_or_default();
    Ok((rows, "SELECT".into()))
}

pub(super) fn exec_binding_query(
    db: &mut MockDb,
    schema: &str,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    if norm
        == "SELECT token, event_database, event_schema, same_live_server FROM brokkr_coordination_binding WHERE singleton = 1"
    {
        let rows = db
            .coord_binding
            .get(schema)
            .map(|(tok, edb, esch, same)| {
                vec![vec![
                    Some(tok.clone()),
                    Some(edb.clone()),
                    Some(esch.clone()),
                    Some(same.to_string()),
                ]]
            })
            .unwrap_or_default();
        return Some(Ok((rows, "SELECT".into())));
    }
    if norm.starts_with("INSERT INTO brokkr_coordination_binding ") {
        if let Some(err) = db.force_coord_binding_error.take() {
            return Some(Err(err));
        }
        let tok = pstr(params, 0).to_string();
        let edb = pstr(params, 1).to_string();
        let esch = pstr(params, 2).to_string();
        let same: i64 = pstr(params, 3).parse().expect("same_live_server i64");
        db.coord_binding
            .insert(schema.to_string(), (tok, edb, esch, same));
        return Some(Ok((Vec::new(), "INSERT 0 1".into())));
    }
    if norm.starts_with("INSERT INTO brokkr_event_log_bindings ") {
        let tok = pstr(params, 0).to_string();
        db.event_log_bindings.insert((schema.to_string(), tok));
        return Some(Ok((Vec::new(), "INSERT 0 1".into())));
    }
    if norm == "SELECT 1 FROM brokkr_event_log_bindings WHERE token = $1" {
        let tok = pstr(params, 0).to_string();
        let rows = if db.event_log_bindings.contains(&(schema.to_string(), tok)) {
            vec![vec![Some("1".into())]]
        } else {
            Vec::new()
        };
        return Some(Ok((rows, "SELECT".into())));
    }
    None
}

pub(super) fn select_wait_events(db: &MockDb) -> SqlRes {
    let rows = db
        .events
        .iter()
        .filter(|(_, (ev_type, _, _, _, _))| {
            ev_type == "effect/failed" || ev_type == "effect/indeterminate"
        })
        .map(|((run_id, seq), (_, _, _, _, env_json))| {
            vec![
                Some(run_id.clone()),
                Some(seq.to_string()),
                Some(env_json.clone()),
            ]
        })
        .collect();
    Ok((rows, "SELECT".into()))
}

/// Deterministic TCP forwarder that routes successive connections to a
/// scripted list of backend ports, modeling a multi-address target whose
/// event-log and coordination connections land on different PostgreSQL servers.
pub struct MultiTargetProxy {
    pub port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MultiTargetProxy {
    pub fn start(target_ports: Vec<u16>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind proxy");
        listener.set_nonblocking(true).expect("nonblocking proxy");
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let fallback = *target_ports.last().expect("at least one target port");
        let mut queue: VecDeque<u16> = target_ports.into();
        let handle = thread::spawn(move || {
            let mut workers = Vec::new();
            while !stop_bg.load(Ordering::Relaxed) {
                let Ok((client, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                };
                // BSD/macOS accept() inherits the listener's O_NONBLOCK; restore blocking.
                client.set_nonblocking(false).expect("blocking proxy conn");
                let target_port = queue.pop_front().unwrap_or(fallback);
                let target = SocketAddr::from(([127, 0, 0, 1], target_port));
                workers.push(thread::spawn(move || proxy_pair(client, target)));
            }
            for w in workers {
                let _ = w.join();
            }
        });
        Self {
            port,
            stop,
            handle: Some(handle),
        }
    }

    pub fn url(&self) -> String {
        format!("postgres://brokkr:pw@127.0.0.1:{}/brokkr", self.port)
    }
}

fn proxy_pair(client: TcpStream, target: SocketAddr) {
    let Ok(server) = TcpStream::connect(target) else {
        return;
    };
    let _ = client.set_nodelay(true);
    let _ = server.set_nodelay(true);
    let mut c_read = client.try_clone().expect("clone proxy client stream");
    let mut s_write = server.try_clone().expect("clone proxy target stream");
    let mut s_read = server;
    let mut c_write = client;
    let t = thread::spawn(move || {
        let _ = io::copy(&mut c_read, &mut s_write);
        let _ = s_write.shutdown(Shutdown::Both);
    });
    let _ = io::copy(&mut s_read, &mut c_write);
    let _ = c_write.shutdown(Shutdown::Both);
    let _ = t.join();
}

impl Drop for MultiTargetProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.handle.take().expect("proxy thread").join();
    }
}

pub(super) fn exec_fence_epoch_query(
    db_arc: &Arc<Mutex<MockDb>>,
    locks: &(Mutex<super::LockTable>, Condvar),
    conn_id: u64,
    tx: &mut super::ConnTx,
    schema: &str,
    norm: &str,
    params: &[Option<String>],
) -> SqlRes {
    let is_bump = is_bump_epoch_sql(norm);
    let is_update = is_update_epoch_cooldown_sql(norm);
    let exclusive = is_bump || is_update;
    let subject = pstr(params, 0).to_string();
    acquire_epoch_lock(
        locks,
        conn_id,
        (schema.to_string(), subject),
        exclusive,
        super::MOCK_LOCK_TIMEOUT,
    );
    let mut db = db_arc.lock().unwrap();
    super::capture_rollback_base(&mut db, tx, !exclusive);
    let res = if is_bump {
        apply_bump_epoch(&mut db, schema, params)
    } else if is_update {
        apply_update_epoch_cooldown(&mut db, schema, params)
    } else {
        apply_lock_epoch_share(&db, schema, params)
    };
    let hook = super::take_unlocked_hook(&mut db, norm);
    drop(db);
    if let Some(hook) = hook {
        hook();
    }
    res
}
