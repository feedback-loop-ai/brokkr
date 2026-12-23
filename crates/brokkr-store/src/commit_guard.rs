//! Check dispatcher ownership at SQLite's commit boundary (0156 R7).

use std::cell::RefCell;

use rusqlite::Connection;

use crate::{Store, StoreError};

type CommitCheck = Box<dyn Fn() -> bool>;

thread_local! {
    static CHECKS: RefCell<Vec<CommitCheck>> = RefCell::default();
}

struct ScopedCheck;

impl Drop for ScopedCheck {
    fn drop(&mut self) {
        CHECKS.with_borrow_mut(|checks| checks.pop());
    }
}

/// Check `held` at each SQLite commit made by this thread while `write` runs.
/// Nested operations retain the checks of their callers.
pub fn with_sqlite_commit_guard<T>(
    held: impl Fn() -> bool + 'static,
    write: impl FnOnce() -> T,
) -> T {
    CHECKS.with_borrow_mut(|checks| checks.push(Box::new(held)));
    let _scope = ScopedCheck;
    write()
}

fn call_safe(check: impl FnOnce() -> bool) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(check)).unwrap_or(false)
}

/// Fail closed with [`StoreError::LockLost`] when any dispatch commit guard
/// active on the current thread reports lost or panics.
pub(crate) fn check_current_thread() -> Result<(), StoreError> {
    let ok = call_safe(|| CHECKS.with_borrow(|checks| checks.iter().all(call_safe)));
    if ok {
        Ok(())
    } else {
        Err(StoreError::LockLost)
    }
}

pub(crate) fn install(
    conn: &mut Connection,
    held: impl Fn() -> bool + Send + 'static,
) -> Result<(), StoreError> {
    conn.commit_hook(Some(move || {
        !call_safe(&held) || check_current_thread().is_err()
    }))?;
    Ok(())
}

impl Store {
    /// Check `held` before committing a write through this store's connection.
    /// The caller can deactivate the check by releasing its dispatch guard.
    pub fn guard_dispatch_commits(
        &mut self,
        held: impl Fn() -> bool + Send + 'static,
    ) -> Result<(), StoreError> {
        install(&mut self.conn, held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_manifest() -> serde_json::Value {
        json!({
            "schema_version": "run-manifest/v14",
            "engine": "0.18.0",
            "feature": "guard-panic",
            "bundle_name": "b",
            "created_at": "2026-12-14T00:00:00Z"
        })
    }

    #[test]
    fn panicking_commit_guards_fail_closed_and_roll_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("panic-store.db");
        let mut store = Store::open(&path).unwrap();
        store
            .guard_dispatch_commits(|| panic!("store commit guard panicked"))
            .unwrap();
        let err = store
            .create_run("r-panic-1", "guard-panic", "b", &sample_manifest())
            .unwrap_err();
        assert!(matches!(err, StoreError::LockLost), "got {err:?}");
        assert!(store.list_runs().unwrap().is_empty());

        let path2 = dir.path().join("panic-tls.db");
        let mut store2 = Store::open(&path2).unwrap();
        let err2 = with_sqlite_commit_guard(
            || panic!("thread-local commit guard panicked"),
            || store2.create_run("r-panic-2", "guard-panic", "b", &sample_manifest()),
        )
        .unwrap_err();
        assert!(matches!(err2, StoreError::LockLost), "got {err2:?}");
        assert!(store2.list_runs().unwrap().is_empty());
    }
}
