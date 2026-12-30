//! Mock advisory-lock and fence SQL handlers kept beside `test_support/mod.rs`.

use std::sync::{Condvar, Mutex};

use super::lock_table::{
    acquire_advisory_lock, bump_fence_epoch, check_fence_share, parse_fence_read,
    release_session_lock, try_acquire_session_lock, LockTable,
};
use super::{capture_rr_snapshot, norm_eq, pi64, ConnTx, MockDb, SessionAction, SqlRes};

fn lock_result(ok: bool) -> SqlRes {
    Ok((
        vec![vec![Some(if ok { "t" } else { "f" }.into())]],
        "SELECT 1".into(),
    ))
}

pub(super) fn exec_lock_sql<'a>(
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
