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

pub(crate) fn install(
    conn: &mut Connection,
    held: impl Fn() -> bool + Send + 'static,
) -> Result<(), StoreError> {
    conn.commit_hook(Some(move || {
        !held() || CHECKS.with_borrow(|checks| checks.iter().any(|check| !check()))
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
