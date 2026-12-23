//! Mock PostgreSQL advisory lock table shared across mock connections.

use std::collections::{BTreeMap, BTreeSet};
use std::net::TcpStream;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::pi64;

pub(super) const MOCK_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct LockTable {
    pub(super) epochs: super::fence_sql::EpochLockTable,
    pub(super) candidate_rows: BTreeMap<u64, BTreeSet<i64>>,
    pub(super) held: BTreeMap<i64, (u64, usize)>,
    pub(super) session_held: BTreeMap<i64, (u64, usize)>,
    pub(super) session_streams: BTreeMap<u64, TcpStream>,
    pub(super) waiters: BTreeMap<i64, usize>,
    pub(super) kill_after_check: BTreeMap<i64, Box<dyn FnOnce() + Send>>,
    pub(super) fence_epochs: BTreeMap<i64, i64>,
    pub(super) fence_share_holders: BTreeMap<i64, BTreeSet<u64>>,
    pub(super) fence_bump_waiters: BTreeMap<i64, usize>,
    pub(super) pause_next_commit: Option<Box<dyn FnOnce() + Send>>,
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

fn release_fence_shares(table: &mut LockTable, conn_id: u64) {
    for holders in table.fence_share_holders.values_mut() {
        holders.remove(&conn_id);
    }
    table
        .fence_share_holders
        .retain(|_, holders| !holders.is_empty());
}

/// Parse a fence epoch query against `brokkr_lock_fences`, returning
/// `Some(true)` only when the SQL itself requests a row lock that blocks
/// PostgreSQL's non-key `epoch` upsert (`FOR SHARE`), and `Some(false)` for an
/// unlocked read or `FOR KEY SHARE` (which does not conflict with
/// `FOR NO KEY UPDATE` on a non-key column).
pub(super) fn parse_fence_read(norm: &str) -> Option<bool> {
    let rest =
        norm.strip_prefix("SELECT epoch FROM brokkr_lock_fences WHERE lock_key = $1::bigint")?;
    match rest.trim() {
        "" | "FOR KEY SHARE" => Some(false),
        "FOR SHARE" => Some(true),
        _ => None,
    }
}

pub(super) fn check_fence_share(
    locks: &(Mutex<LockTable>, Condvar),
    conn_id: u64,
    key: i64,
    take_share: bool,
) -> Option<i64> {
    let (lock, _) = locks;
    let mut table = lock.lock().unwrap();
    let epoch = table.fence_epochs.get(&key).copied();
    if take_share && epoch.is_some() {
        table
            .fence_share_holders
            .entry(key)
            .or_default()
            .insert(conn_id);
    }
    epoch
}

pub(super) fn bump_fence_epoch(locks: &(Mutex<LockTable>, Condvar), conn_id: u64, key: i64) -> i64 {
    let (lock, cvar) = locks;
    let mut table = lock.lock().unwrap();
    let blocked = |t: &LockTable| {
        t.fence_share_holders
            .get(&key)
            .is_some_and(|holders| holders.iter().any(|&o| o != conn_id))
    };
    if blocked(&table) {
        *table.fence_bump_waiters.entry(key).or_insert(0) += 1;
        cvar.notify_all();
        let (guard, clear) =
            wait_lock_table_until(cvar, table, MOCK_LOCK_TIMEOUT, &mut |t| !blocked(t));
        table = guard;
        *table
            .fence_bump_waiters
            .get_mut(&key)
            .expect("waiter registered") -= 1;
        assert!(clear, "timed out waiting for mock fence FOR SHARE holders");
    }
    let entry = table.fence_epochs.entry(key).or_insert(0);
    *entry += 1;
    let epoch = *entry;
    cvar.notify_all();
    epoch
}

fn release_locks(locks: &(Mutex<LockTable>, Condvar), conn_id: u64, include_session: bool) {
    let (lock, cvar) = locks;
    let mut table = lock.lock().unwrap();
    table.held.retain(|_, (owner, _)| *owner != conn_id);
    release_fence_shares(&mut table, conn_id);
    table.epochs.release_conn(conn_id);
    table.candidate_rows.remove(&conn_id);
    if include_session {
        table.session_streams.remove(&conn_id);
        table.session_held.retain(|_, (owner, _)| *owner != conn_id);
    }
    cvar.notify_all();
}

pub(super) fn release_conn_locks(locks: &(Mutex<LockTable>, Condvar), conn_id: u64) {
    release_locks(locks, conn_id, false);
}

pub(super) fn release_all_conn_locks(locks: &(Mutex<LockTable>, Condvar), conn_id: u64) {
    release_locks(locks, conn_id, true);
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
