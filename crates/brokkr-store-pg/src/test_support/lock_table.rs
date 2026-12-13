//! Mock PostgreSQL advisory lock table shared across mock connections.

use std::collections::BTreeMap;
use std::net::TcpStream;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::pi64;

pub(super) const MOCK_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct LockTable {
    pub(super) held: BTreeMap<i64, (u64, usize)>,
    pub(super) session_held: BTreeMap<i64, (u64, usize)>,
    pub(super) session_streams: BTreeMap<u64, TcpStream>,
    pub(super) waiters: BTreeMap<i64, usize>,
    pub(super) kill_after_check: BTreeMap<i64, Box<dyn FnOnce() + Send>>,
}

pub(super) fn wait_lock_table_until<'a>(
    cvar: &Condvar,
    mut table: MutexGuard<'a, LockTable>,
    limit: Duration,
    ready: &mut dyn FnMut(&LockTable) -> bool,
) -> (MutexGuard<'a, LockTable>, bool) {
    let deadline = Instant::now() + limit;
    while !ready(&table) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let (guard, res) = cvar.wait_timeout(table, remaining).unwrap();
        table = guard;
        if res.timed_out() {
            let ok = ready(&table);
            return (table, ok);
        }
    }
    (table, true)
}

pub(super) fn acquire_advisory_lock(locks: &(Mutex<LockTable>, Condvar), conn_id: u64, key: i64) {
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

pub(super) fn try_acquire_session_lock(
    locks: &(Mutex<LockTable>, Condvar),
    conn_id: u64,
    key: i64,
) -> bool {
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

pub(super) fn release_session_lock(
    locks: &(Mutex<LockTable>, Condvar),
    conn_id: u64,
    key: i64,
) -> bool {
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

pub(super) fn release_conn_locks(locks: &(Mutex<LockTable>, Condvar), conn_id: u64) {
    let (lock, cvar) = locks;
    let mut table = lock.lock().unwrap();
    table.held.retain(|_, (owner, _)| *owner != conn_id);
    cvar.notify_all();
}

pub(super) fn release_all_conn_locks(locks: &(Mutex<LockTable>, Condvar), conn_id: u64) {
    let (lock, cvar) = locks;
    let mut table = lock.lock().unwrap();
    table.held.retain(|_, (owner, _)| *owner != conn_id);
    table.session_held.retain(|_, (owner, _)| *owner != conn_id);
    table.session_streams.remove(&conn_id);
    cvar.notify_all();
}

pub(super) fn take_kill_after_check_hook(
    locks: &(Mutex<LockTable>, Condvar),
    tx_active: bool,
    sql: &str,
    params: &[Option<String>],
    rows: &[Vec<Option<String>>],
) -> Option<Box<dyn FnOnce() + Send>> {
    if tx_active
        || rows
            .first()
            .and_then(|r| r.first())
            .and_then(|c| c.as_deref())
            != Some("t")
    {
        return None;
    }
    let norm_check: String = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let norm_target: String = crate::locks::CHECK_ADVISORY_LOCK_SQL
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if norm_check != norm_target {
        return None;
    }
    let key = pi64(params, 0);
    locks.0.lock().unwrap().kill_after_check.remove(&key)
}
