//! One lock-root derivation and hard-link refusal for every local journal and
//! split store (decision 0156 ruling 7, decision 0071 ruling 5).
//!
//! Resolves symlinks left-to-right before any `..` step (including multi-hop
//! and dangling symlink chains, and macOS `/tmp` -> `/private/tmp` and
//! `/var` -> `/private/var`), and refuses any regular SQLite journal file with
//! `st_nlink > 1` checked on the opened descriptor (`fstat`). With hard links
//! refused, the canonical path is the single lock identity on both Linux and
//! macOS.

use std::ffi::CString;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use brokkr_store::{canonical_worktree_path, probe_sqlite_path, StoreError};
use rustix::fs::{flock, openat, FlockOperation, Mode, OFlags};
use rustix::path::Arg;

use crate::lock_file;

/// Canonical path and optional `(dev, ino)` identity of a verified single-link
/// local journal or split-store root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockIdentity {
    pub(crate) canonical: PathBuf,
    pub(crate) inode: Option<(u64, u64)>,
}

/// Resolve a journal or local-store path to its canonical lock root,
/// expanding symlinks left-to-right before `..` (including dangling symlink
/// chains and macOS `/tmp` / `/var` links) and refusing empty, NUL-bearing, or
/// cyclic paths.
pub fn resolve_lock_root(path: &Path) -> Result<PathBuf, StoreError> {
    if path.as_os_str().is_empty() || CString::new(path.as_os_str().as_encoded_bytes()).is_err() {
        return Err(StoreError::InvalidPath(path.to_path_buf()));
    }
    Ok(canonical_worktree_path(path)?)
}

impl LockIdentity {
    /// Resolve `path` to its canonical lock root and enforce the shared
    /// single-link rule (`brokkr_store::probe_sqlite_path`, decision
    /// 0156 ruling 7; one home per decision 0071 ruling 5) without opening or
    /// closing a descriptor on the journal inode.
    pub(crate) fn of(path: &Path) -> Result<Self, StoreError> {
        let canonical = resolve_lock_root(path)?;
        let inode = probe_sqlite_path(&canonical, path)?;
        Ok(Self { canonical, inode })
    }

    /// Re-resolve the caller's original `display_path` and re-probe its target
    /// after taking a lock `flock`, refusing hard links (`HardLinkRefused`),
    /// probe errors, symlink-alias retargeting, or any inode replacement
    /// (`JournalIdentityChanged`) (decision 0156 ruling 7).
    pub(crate) fn verify_unchanged(&self, display_path: &Path) -> Result<(), StoreError> {
        if Self::of(display_path)? != *self {
            return Err(StoreError::JournalIdentityChanged(
                display_path.to_path_buf(),
            ));
        }
        Ok(())
    }
}

/// Probe whether lock file `name` under `dir` is validly held right now,
/// without creating any file or following links.
pub(crate) fn probe_held(dir: impl AsFd, name: impl Arg) -> bool {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let Ok(lock) = openat(dir, name, flags, Mode::empty()) else {
        return false;
    };
    lock_file::judged(&lock, lock_file::user()).is_ok()
        && flock(&lock, FlockOperation::NonBlockingLockShared).is_err()
}

#[cfg(test)]
mod tests {
    use brokkr_store::{Store, StoreError, WorktreeRefusal};

    use super::*;
    use crate::dispatch::{dispatched, take_dispatch, try_lock_run_file};
    use crate::run_lock;

    #[test]
    fn resolve_lock_root_handles_aliases_and_refuses_invalid_or_cyclic_paths() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            resolve_lock_root(Path::new("")),
            Err(StoreError::InvalidPath(_))
        ));
        assert!(matches!(
            resolve_lock_root(Path::new("bad\0path")),
            Err(StoreError::InvalidPath(_))
        ));

        let cyc_a = dir.path().join("cyc-a");
        let cyc_b = dir.path().join("cyc-b");
        std::os::unix::fs::symlink(&cyc_b, &cyc_a).unwrap();
        std::os::unix::fs::symlink(&cyc_a, &cyc_b).unwrap();
        assert!(matches!(
            resolve_lock_root(&cyc_a),
            Err(StoreError::Worktree(WorktreeRefusal::SymlinkCycle(_)))
        ));

        let c = dir.path().join("c.db");
        let b = dir.path().join("b.db");
        let a = dir.path().join("a.db");
        std::os::unix::fs::symlink("c.db", &b).unwrap();
        std::os::unix::fs::symlink("b.db", &a).unwrap();
        assert_eq!(
            resolve_lock_root(&a).unwrap(),
            resolve_lock_root(&c).unwrap()
        );

        let data_sub = dir.path().join("data/sub");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&data_sub).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::os::unix::fs::symlink(&data_sub, work.join("link")).unwrap();
        let via_dotdot = work.join("link/../journal.db");
        let expected = dir.path().join("data/journal.db");
        assert_eq!(
            resolve_lock_root(&via_dotdot).unwrap(),
            resolve_lock_root(&expected).unwrap()
        );
    }

    #[test]
    fn lock_identity_allows_absent_and_directories_and_refuses_notdir() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("absent.db");
        assert_eq!(
            LockIdentity::of(&missing).unwrap().canonical,
            resolve_lock_root(&missing).unwrap()
        );
        let store_dir = dir.path().join("fs-store");
        std::fs::create_dir_all(store_dir.join("sub")).unwrap();
        assert_eq!(
            LockIdentity::of(&store_dir).unwrap().canonical,
            resolve_lock_root(&store_dir).unwrap()
        );

        let file = dir.path().join("regular");
        std::fs::write(&file, "").unwrap();
        assert!(matches!(
            LockIdentity::of(&file.join("child.db")),
            Err(StoreError::Io(_))
        ));
        assert!(matches!(
            run_lock::held_at(&file.join("child.db"), "r1"),
            Err(run_lock::RunLockError::JournalProbe { .. })
        ));
    }

    /// Reviewers' cases A, B and C (operator ruling 2026-12-13, decision 0156 R7):
    /// any hard-linked SQLite journal (`st_nlink > 1`) is refused on both Linux
    /// and macOS at every open and lock acquisition.
    #[test]
    fn hard_link_cases_a_b_and_c_are_each_refused() {
        // Case A: Hold run R via journal.db (nlink 1), then hard-link archive.db.
        let dir_a = tempfile::tempdir().unwrap();
        let journal_a = dir_a.path().join("journal.db");
        let archive_a = dir_a.path().join("archive.db");
        let mut store_a = Store::open(&journal_a).unwrap();
        let held_a = try_lock_run_file(&journal_a, "run-a").unwrap();
        assert!(matches!(
            held_a,
            brokkr_store::ports::PortLockOutcome::Acquired(_)
        ));
        std::fs::hard_link(&journal_a, &archive_a).unwrap();

        assert!(matches!(
            try_lock_run_file(&archive_a, "run-a"),
            Err(StoreError::HardLinkRefused { ref path, links: 2 }) if path == &archive_a
        ));
        let run_lock_refused = run_lock::held_at(&archive_a, "run-a").unwrap_err();
        assert!(matches!(
            run_lock_refused,
            run_lock::RunLockError::HardLinkRefused { links: 2, .. }
        ));
        assert!(run_lock_refused.to_string().contains("WAL"));
        assert!(matches!(
            take_dispatch(&mut store_a),
            Err(StoreError::HardLinkRefused { ref path, links: 2 }) if path == &journal_a
        ));
        assert!(matches!(
            Store::open(&archive_a).err(),
            Some(StoreError::HardLinkRefused { ref path, links: 2 }) if path == &archive_a
        ));
        assert!(matches!(
            Store::open_read_only(&archive_a).err(),
            Some(StoreError::HardLinkRefused { ref path, links: 2 }) if path == &archive_a
        ));
        let sym_a = dir_a.path().join("sym.db");
        std::os::unix::fs::symlink(&archive_a, &sym_a).unwrap();
        assert!(matches!(
            try_lock_run_file(&sym_a, "run-a"),
            Err(StoreError::HardLinkRefused { links: 2, .. })
        ));
        drop(held_a);

        // Case B: journal.db and archive.db are already hard-linked.
        let dir_b = tempfile::tempdir().unwrap();
        let journal_b = dir_b.path().join("journal.db");
        let archive_b = dir_b.path().join("archive.db");
        drop(Store::open(&journal_b).unwrap());
        std::fs::hard_link(&journal_b, &archive_b).unwrap();
        for target in [&journal_b, &archive_b] {
            assert!(matches!(
                try_lock_run_file(target, "run-b"),
                Err(StoreError::HardLinkRefused { ref path, links: 2 }) if path == target
            ));
            assert!(matches!(
                Store::open(target).err(),
                Some(StoreError::HardLinkRefused { ref path, links: 2 }) if path == target
            ));
            assert!(!dispatched(target));
        }

        // Case C: holding run R via archive.db while hard-linked is refused before
        // any lock is acquired.
        let dir_c = tempfile::tempdir().unwrap();
        let journal_c = dir_c.path().join("journal.db");
        let archive_c = dir_c.path().join("archive.db");
        drop(Store::open(&journal_c).unwrap());
        std::fs::hard_link(&journal_c, &archive_c).unwrap();
        let refused_c = try_lock_run_file(&archive_c, "run-c").unwrap_err();
        let text_c = refused_c.to_string();
        assert!(
            matches!(refused_c, StoreError::HardLinkRefused { ref path, links: 2 } if path == &archive_c),
            "expected HardLinkRefused, got {refused_c:?}"
        );
        assert!(
            text_c.contains("WAL") && text_c.contains("corrupt"),
            "{text_c}"
        );
        std::fs::remove_file(&archive_c).unwrap();
        let single_c = try_lock_run_file(&journal_c, "run-c").unwrap();
        assert!(matches!(
            single_c,
            brokkr_store::ports::PortLockOutcome::Acquired(_)
        ));
        drop(single_c);
    }

    #[test]
    fn unreadable_single_link_journal_refuses_run_lock() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unreadable.db");
        drop(Store::open(&path).unwrap());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let result = try_lock_run_file(&path, "run");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let Err(StoreError::Io(err)) = result else {
            panic!("expected a probe refusal, got {result:?}");
        };
        assert!(matches!(
            err.get_ref()
                .and_then(|source| source.downcast_ref::<run_lock::RunLockError>()),
            Some(run_lock::RunLockError::JournalProbe { .. })
        ));
    }

    /// High 3 (EACCES fail-closed) and High 2 (POSIX record lock preservation):
    /// unreadable or unsearchable hard-linked journals must refuse run locks
    /// with a typed error (never falling back to `canonical_lock_root`), and
    /// `LockIdentity::of` must not open/close an extra descriptor on an inode
    /// holding live SQLite POSIX locks.
    #[test]
    fn lock_identity_fails_closed_on_eacces_and_preserves_sqlite_posix_locks() {
        use std::os::unix::fs::PermissionsExt;

        const CHILD_ENV: &str = "BROKKR_TEST_RUNTIME_POSIX_LOCK_CHILD";
        if let Some(path) = std::env::var_os(CHILD_ENV) {
            let mut conn = rusqlite::Connection::open(path).unwrap();
            conn.busy_timeout(std::time::Duration::ZERO).unwrap();
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate);
            match tx {
                Err(rusqlite::Error::SqliteFailure(err, _))
                    if err.code == rusqlite::ErrorCode::DatabaseBusy =>
                {
                    return;
                }
                other => {
                    panic!("expected SQLITE_BUSY from parent's live POSIX lock, got {other:?}")
                }
            }
        }

        let dir = tempfile::tempdir().unwrap();

        // EACCES case 1: mode-0000 hard-linked journal inside a readable dir.
        let j1 = dir.path().join("unreadable.db");
        let j1_alias = dir.path().join("unreadable-alias.db");
        drop(Store::open(&j1).unwrap());
        std::fs::hard_link(&j1, &j1_alias).unwrap();
        std::fs::set_permissions(&j1, std::fs::Permissions::from_mode(0o000)).unwrap();
        let err_run1 = run_lock::held_at(&j1, "r-eacces").unwrap_err();
        let err_try1 = try_lock_run_file(&j1, "r-eacces").unwrap_err();
        std::fs::set_permissions(&j1, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            matches!(
                err_run1,
                run_lock::RunLockError::HardLinkRefused { links: 2, .. }
            ),
            "expected HardLinkRefused, got {err_run1:?}"
        );
        assert!(
            matches!(err_try1, StoreError::HardLinkRefused { links: 2, .. }),
            "expected HardLinkRefused, got {err_try1:?}"
        );

        // EACCES case 2: mode-0000 parent directory prevents stat -> JournalProbe, no fallback.
        let locked_dir = dir.path().join("locked-dir");
        std::fs::create_dir(&locked_dir).unwrap();
        let j2 = locked_dir.join("journal.db");
        let j2_alias = dir.path().join("journal-alias.db");
        drop(Store::open(&j2).unwrap());
        std::fs::hard_link(&j2, &j2_alias).unwrap();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let err_run2 = run_lock::held_at(&j2, "r-eacces-dir").unwrap_err();
        let err_try2 = try_lock_run_file(&j2, "r-eacces-dir").unwrap_err();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            matches!(err_run2, run_lock::RunLockError::JournalProbe { .. }),
            "expected JournalProbe on unreadable parent dir, got {err_run2:?}"
        );
        assert!(
            err_run2.to_string().contains("cannot probe journal"),
            "{err_run2}"
        );
        assert!(matches!(err_try2, StoreError::Io(_)), "{err_try2:?}");

        // Live SQLite POSIX record lock preservation on Linux.
        let rollback_db = dir.path().join("rollback.db");
        let mut conn = rusqlite::Connection::open(&rollback_db).unwrap();
        conn.execute_batch("PRAGMA journal_mode = DELETE; CREATE TABLE t(x INT);")
            .unwrap();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let id = LockIdentity::of(&rollback_db).unwrap();
        assert!(id.inode.is_some());
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("lock_identity::tests::lock_identity_fails_closed_on_eacces_and_preserves_sqlite_posix_locks")
            .arg("--nocapture")
            .env(CHILD_ENV, &rollback_db)
            .status()
            .unwrap();
        assert!(
            status.success(),
            "child acquired conflicting write lock: LockIdentity::of dropped parent's POSIX lock"
        );
        drop(tx);
    }

    #[test]
    fn run_lock_reprobes_journal_after_flock_for_hard_links_and_replacement() {
        let dir = tempfile::tempdir().unwrap();

        // Hard link added between LockIdentity::of and the run-sidecar flock.
        let j1 = dir.path().join("race-link.db");
        let alias = dir.path().join("race-link-alias.db");
        drop(Store::open(&j1).unwrap());
        let err_link = run_lock::locked_at_with(&j1, "r-link-race", || {
            std::fs::hard_link(&j1, &alias).unwrap();
        })
        .unwrap_err();
        assert!(
            matches!(
                err_link,
                run_lock::RunLockError::HardLinkRefused { links: 2, .. }
            ),
            "expected HardLinkRefused after post-flock re-probe, got: {err_link:?}"
        );

        // Journal replaced between LockIdentity::of and the run-sidecar flock.
        let j2 = dir.path().join("race-swap.db");
        let j2_new = dir.path().join("race-swap-new.db");
        drop(Store::open(&j2).unwrap());
        drop(Store::open(&j2_new).unwrap());
        let err_swap = run_lock::locked_at_with(&j2, "r-swap-race", || {
            std::fs::rename(&j2_new, &j2).unwrap();
        })
        .unwrap_err();
        assert!(
            matches!(err_swap, run_lock::RunLockError::JournalIdentityChanged(ref p) if p == &j2),
            "expected JournalIdentityChanged after post-flock re-probe, got: {err_swap:?}"
        );
        assert!(
            err_swap.to_string().contains("changed identity"),
            "{err_swap}"
        );
    }

    #[test]
    fn run_lock_refuses_symlink_alias_retargeted_before_flock() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.db");
        let b = dir.path().join("b.db");
        let alias = dir.path().join("alias.db");
        drop(Store::open(&a).unwrap());
        drop(Store::open(&b).unwrap());
        std::os::unix::fs::symlink(&a, &alias).unwrap();

        // Hold the run lock on B, then start acquiring through alias -> A and
        // retarget alias -> B before the flock while leaving A intact.
        let held_b = try_lock_run_file(&b, "r-alias").unwrap();
        assert!(matches!(
            held_b,
            brokkr_store::ports::PortLockOutcome::Acquired(_)
        ));
        let err = run_lock::locked_at_with(&alias, "r-alias", || {
            std::fs::remove_file(&alias).unwrap();
            std::os::unix::fs::symlink(&b, &alias).unwrap();
        })
        .unwrap_err();
        assert!(
            matches!(
                err,
                run_lock::RunLockError::JournalIdentityChanged(ref p) if p == &alias
            ),
            "expected JournalIdentityChanged when alias retargets to B, got: {err:?}"
        );
        drop(held_b);
    }
}
