//! A journal with a symlinked alias, for lock and dispatch retarget tests.

use std::path::{Path, PathBuf};

use brokkr_store::Store;

/// Temp directory holding `a.db`, `b.db` and `alias.db -> a.db`, with `a.db`
/// opened once; returns `(dir, a, b, alias)`.
pub(crate) fn aliased_journals() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.db");
    let b = dir.path().join("b.db");
    let alias = dir.path().join("alias.db");
    drop(Store::open(&a).unwrap());
    std::os::unix::fs::symlink(&a, &alias).unwrap();
    (dir, a, b, alias)
}

/// Point the symlink at `alias` from its old target to `to`.
pub(crate) fn retarget_alias(alias: &Path, to: &Path) {
    std::fs::remove_file(alias).unwrap();
    std::os::unix::fs::symlink(to, alias).unwrap();
}
