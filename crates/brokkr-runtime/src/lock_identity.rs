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

use brokkr_store::{canonical_worktree_path, StoreError};
use rustix::fs::{flock, fstat, openat, FileType, FlockOperation, Mode, OFlags, CWD};
use rustix::io::Errno;
use rustix::path::Arg;

use crate::lock_file;

/// Canonical path of a verified single-link local journal or split-store root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockIdentity {
    pub(crate) canonical: PathBuf,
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
    /// Resolve `path` to its canonical lock root and, when a regular file
    /// stands there, open it without following links and refuse `st_nlink > 1`
    /// via `fstat` on the opened descriptor (decision 0156 ruling 7).
    pub(crate) fn of(path: &Path) -> Result<Self, StoreError> {
        let canonical = resolve_lock_root(path)?;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        match openat(CWD, &canonical, flags, Mode::empty()) {
            Ok(fd) => {
                let stat = fstat(&fd).map_err(std::io::Error::from)?;
                if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile {
                    let links = lock_file::widened(stat.st_nlink);
                    if links > 1 {
                        return Err(StoreError::HardLinkRefused {
                            path: path.to_path_buf(),
                            links,
                        });
                    }
                }
            }
            Err(Errno::NOENT) => {}
            Err(err) => return Err(StoreError::Io(err.into())),
        }
        Ok(Self { canonical })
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
            Err(run_lock::RunLockError::Directory(_))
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
}
