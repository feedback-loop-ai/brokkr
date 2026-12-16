//! One dispatcher per journal (decision 0095 ruling 2): a second is
//! refused at the lock, naming the holder, the lock goes with the process
//! that held it, a lock file that is not this user's own single file
//! refuses, and a dispatcher whose lock file was removed under it is
//! fenced out of the journal by the next.

use std::path::{Path, PathBuf};
use std::time::Duration;

use brokkr_store::{Attribution, Generation, NewEntry, QueueRefusal, Store, StoreError};
use rustix::fs::{flock, FlockOperation, CWD};

use super::lock::{take_dispatch_with, take_port_dispatch_with};
use super::*;
use crate::lock_file;

/// Set, to the journal's path, in a re-executed test binary that is to
/// hold the journal as its dispatcher until it is killed.
const CHILD: &str = "BROKKR_TEST_DISPATCH_CHILD";

/// A new journal in `dir`, and a store on it.
fn journal(dir: &Path) -> (PathBuf, Store) {
    let path = dir.join("forge.db");
    let store = Store::open(&path).unwrap();
    (path, store)
}

/// When the journal at `path` recorded the holder of `generation`.
fn since(path: &Path, generation: i64) -> String {
    let conn = rusqlite::Connection::open(path).unwrap();
    let query = "SELECT started_at FROM dispatch_holders WHERE generation = ?1";
    conn.query_row(query, [generation], |row| row.get(0))
        .unwrap()
}

/// The holder rows the journal at `path` holds.
fn holders(path: &Path) -> i64 {
    let conn = rusqlite::Connection::open(path).unwrap();
    let query = "SELECT COUNT(*) FROM dispatch_holders";
    conn.query_row(query, [], |row| row.get(0)).unwrap()
}

/// A claim's judge that refuses nothing: written as a function, not a
/// closure, so every reference argument keeps its own lifetime.
fn concede(_facts: brokkr_store::ClaimFacts<'_>) -> Result<(), ()> {
    Ok(())
}

/// The refusal of a dispatcher of `path`, which `holder` holds.
fn dispatched(path: &Path, holder: &str) -> String {
    format!(
        "dispatch: the journal {} is dispatched by {holder}; one dispatcher per journal \
         (decision 0095)",
        path.display()
    )
}

/// A second dispatcher of a journal, through another store and another
/// open of its lock, is refused at once by the holder the journal's latest
/// row names, recording nothing; with the first dropped, it takes the
/// journal as the next generation, though a copy of the first's lock
/// outlives it. A lock held by a process that has not
/// recorded itself yet is refused as that.
#[test]
fn a_second_dispatcher_is_refused_naming_the_one_that_holds_the_journal() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut first) = journal(dir.path());
    let held = take_dispatch(&mut first).unwrap().unwrap();
    assert_eq!(held.generation, Generation(1));
    let mut second = Store::open(&path).unwrap();
    let refused = take_dispatch(&mut second).unwrap().unwrap_err();
    let holder = format!(
        "generation 1 (pid {} on this host since {})",
        std::process::id(),
        since(&path, 1)
    );
    assert!(matches!(&refused, DispatcherError::Dispatched(at, Some(_)) if at == &path));
    assert_eq!(refused.to_string(), dispatched(&path, &holder));
    assert_eq!(holders(&path), 1, "the refused one recorded nothing");
    // A copy of the lock's descriptor, as a process forked while it was
    // held keeps one until it execs, does not keep the lock past the drop.
    let forked = held._held.try_clone().unwrap();
    drop(held);
    let next = take_dispatch(&mut second).unwrap().unwrap();
    assert_eq!(next.generation, Generation(2));
    drop((next, forked));

    let fresh = tempfile::tempdir().unwrap();
    let (path, mut unrecorded) = journal(fresh.path());
    let lock = lock_file::opened(CWD, beside(&path)).unwrap();
    flock(&lock, FlockOperation::NonBlockingLockExclusive).unwrap();
    let refused = take_dispatch(&mut unrecorded).unwrap().unwrap_err();
    assert_eq!(refused, DispatcherError::Dispatched(path.clone(), None));
    let named = "a dispatcher that has not recorded itself yet";
    assert_eq!(refused.to_string(), dispatched(&path, named));
    assert_eq!(holders(&path), 0);
}

/// A dispatcher whose holder row the journal refuses to record lets its
/// lock go as it fails, though a copy of the lock's descriptor, as a
/// process forked while it was held keeps one until it execs, outlives
/// it: the next takes the journal as its first generation.
#[test]
fn a_holder_row_not_recorded_lets_the_lock_go() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut first) = journal(dir.path());
    let refuse = "CREATE TRIGGER refused BEFORE INSERT ON dispatch_holders \
                  BEGIN SELECT RAISE(ABORT, 'refused'); END";
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(refuse).unwrap();
    let mut forked = None;
    let failed = take_dispatch_with(&mut first, |at| {
        let lock = lock_file::opened(CWD, at)?;
        forked = Some(lock.try_clone().unwrap());
        Some(lock)
    });
    assert!(
        matches!(
            &failed,
            Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(_, Some(m)))) if m == "refused"
        ),
        "{failed:?}"
    );
    assert_eq!(first.dispatch_holder().unwrap(), None);
    conn.execute_batch("DROP TRIGGER refused").unwrap();
    let mut second = Store::open(&path).unwrap();
    let next = take_dispatch(&mut second).unwrap().unwrap();
    assert_eq!(next.generation, Generation(1));
    drop((next, forked));
}

/// The dispatch lock of the journal at `path`, by the name it is given.
fn beside(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.dispatch.lock", path.display()))
}

/// The child's side: hold the journal at `journal` as its dispatcher, say
/// so by `held` beside it, and wait to be killed.
fn hold_until_killed(journal: &Path) {
    let mut store = Store::open(journal).unwrap();
    let _dispatcher = take_dispatch(&mut store).unwrap().unwrap();
    std::fs::write(journal.with_file_name("held"), "").unwrap();
    std::thread::sleep(Duration::from_secs(300));
}

/// Liveness is the lock: a dispatcher in another process holds the
/// journal, and a second is refused naming that process; once it is
/// killed, with no lease to expire and nothing else done, the next takes
/// the journal as the next generation.
#[test]
fn a_killed_dispatchers_lock_lets_the_next_take_the_journal() {
    if let Some(journal) = std::env::var_os(CHILD) {
        return hold_until_killed(Path::new(&journal));
    }
    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal(dir.path());
    let mut child = crate::child::spawn_holding(
        "dispatch::tests::a_killed_dispatchers_lock_lets_the_next_take_the_journal",
        &[(CHILD, path.as_os_str())],
        &dir.path().join("held"),
    );
    let refused = take_dispatch(&mut store).unwrap().unwrap_err();
    let holder = format!(
        "generation 1 (pid {} on this host since {})",
        child.id(),
        since(&path, 1)
    );
    assert_eq!(refused.to_string(), dispatched(&path, &holder));
    child.kill().unwrap();
    child.wait().unwrap();
    let next = take_dispatch(&mut store).unwrap().unwrap();
    assert_eq!(next.generation, Generation(2));
}

/// A dispatch lock that is a symlink, of two links, or one others may
/// read refuses the dispatcher by the lock's own path, recording nothing.
#[test]
fn a_lock_that_is_not_this_users_own_single_file_refuses_the_dispatcher() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal(dir.path());
    let lock = beside(&path);
    let canonical_lock = beside(&crate::dispatch::resolve_lock_root(&path).unwrap());
    let refused = || {
        let text = format!(
            "dispatch: the lock {} is not this user's own single file, so the journal was not \
             dispatched (decision 0095)",
            canonical_lock.display()
        );
        (DispatcherError::Lock(canonical_lock.clone()), text)
    };
    // A link to a file that is this user's alone, so only the link refuses.
    let elsewhere = dir.path().join("elsewhere");
    std::fs::write(&elsewhere, "").unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &lock).unwrap();
    let symlinked = take_dispatch(&mut store).unwrap().unwrap_err();
    assert_eq!((symlinked.clone(), symlinked.to_string()), refused());
    std::fs::remove_file(&lock).unwrap();
    std::fs::write(&lock, "").unwrap();
    std::fs::hard_link(&lock, dir.path().join("second")).unwrap();
    let linked = take_dispatch(&mut store).unwrap().unwrap_err();
    assert_eq!((linked.clone(), linked.to_string()), refused());
    std::fs::remove_file(dir.path().join("second")).unwrap();
    std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o644)).unwrap();
    let shared = take_dispatch(&mut store).unwrap().unwrap_err();
    assert_eq!((shared.clone(), shared.to_string()), refused());
    assert_eq!(holders(&path), 0);
}

/// A lock file removed and made again under a live dispatcher admits a
/// second, but not past the journal: the second's holder row fences the
/// first out, whose claim is refused by variant with nothing written,
/// while the second's lands.
#[test]
fn a_dispatcher_whose_lock_file_was_removed_is_fenced_out_by_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal(dir.path());
    let by = Attribution {
        operator: "vy",
        reason: "w",
    };
    let new = NewEntry {
        payload: "launch",
        priority: 0,
        waits: &[],
    };
    let entry = store.queue_add(new, by).unwrap();
    let mut first = take_dispatch(&mut store).unwrap().unwrap();
    // Simulate a lost OS lock (both lock files cleared) to prove the journal's
    // monotonic generation still fences out `first`.
    first.drop_identity_lock_for_test();
    std::fs::remove_file(beside(&path)).unwrap();
    let mut other = Store::open(&path).unwrap();
    let second = take_dispatch(&mut other).unwrap().unwrap();
    assert_eq!(
        (first.generation, second.generation),
        (Generation(1), Generation(2))
    );
    let read = store.queue_entry(entry).unwrap();
    let judge = concede;
    let over = |generation| brokkr_store::Claiming {
        entry: &read,
        high_water: 0,
        digest: "d",
        generation,
        now: time::OffsetDateTime::now_utc(),
    };
    let fenced = store.queue_claim_with(&over(first.generation), "r", judge);
    let refused = QueueRefusal::Superseded(Generation(1));
    assert!(matches!(&fenced, Err(StoreError::Queue(q)) if q == &refused));
    assert_eq!(store.queue_entry(entry).unwrap(), read, "nothing written");
    let claimed = other.queue_claim_with(&over(second.generation), "r", judge);
    assert!(matches!(claimed, Ok(Ok(_))), "{claimed:?}");
}

/// Decision 0110 ruling 6: status's probe reads a held lock as held, a
/// lock let go or never made as free, and makes no lock file of its own.
#[test]
fn the_probe_reads_a_held_lock_held_and_makes_no_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal(dir.path());
    let lock = dir.path().join("forge.db.dispatch.lock");
    let probe = super::dispatched;
    assert!(!probe(&path));
    assert!(!lock.exists(), "the probe made no lock file");
    let held = take_dispatch(&mut store).unwrap().unwrap();
    assert!(probe(&path));
    // The probe let its own hold go: the dispatcher's lock is still its.
    assert!(probe(&path));
    drop(held);
    assert!(!probe(&path));
}

/// The probe tries the lock shared: a second reader probing at once, here
/// a shared hold the test keeps, still reads the journal free, where an
/// exclusive try would read it held.
#[test]
fn a_probe_beside_another_probe_reads_the_lock_free() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal(dir.path());
    drop(take_dispatch(&mut store).unwrap().unwrap());
    let lock = std::fs::File::open(dir.path().join("forge.db.dispatch.lock")).unwrap();
    flock(&lock, FlockOperation::NonBlockingLockShared).unwrap();
    assert!(!super::dispatched(&path));
}

/// A FIFO where the lock file belongs, with no writer, neither blocks the
/// probe in its open nor reads as held: it is no lock a dispatcher takes
/// (#430 slice 6b review, R3).
#[test]
fn a_fifo_in_the_locks_place_reads_free_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _store) = journal(dir.path());
    let lock = dir.path().join("forge.db.dispatch.lock");
    // By the POSIX utility: rustix offers `mknodat` on Linux only.
    let made = std::process::Command::new("mkfifo").arg(&lock).status();
    assert!(made.unwrap().success(), "mkfifo {}", lock.display());
    let (sent, said) = std::sync::mpsc::channel();
    std::thread::spawn(move || sent.send(super::dispatched(&path)).unwrap());
    let read = said.recv_timeout(Duration::from_secs(10));
    assert_eq!(read, Ok(false), "the probe answered at once, and free");
}

/// A lock file the shared home would refuse a dispatcher, here one its
/// group can read, is no dispatcher's lock: held by whatever process, the
/// probe reads it free, by the one judgment `take_dispatch` refuses by.
#[test]
fn a_held_lock_file_no_dispatcher_takes_reads_free() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (path, _store) = journal(dir.path());
    let lock = dir.path().join("forge.db.dispatch.lock");
    let file = std::fs::File::create(&lock).unwrap();
    file.set_permissions(std::fs::Permissions::from_mode(0o640))
        .unwrap();
    flock(&file, FlockOperation::NonBlockingLockExclusive).unwrap();
    assert!(!super::dispatched(&path));
}

#[test]
fn a_port_pass_latch_lost_to_a_moved_entry_is_no_error_but_a_store_failure_is() {
    let lost = StoreError::Queue(QueueRefusal::Unmeasured {
        entry: brokkr_store::EntryId(4),
    });
    assert!(matches!(
        super::port_pass::latched_or_lost(Err(lost)),
        Ok(())
    ));
    assert!(matches!(super::port_pass::latched_or_lost(Ok(())), Ok(())));
    let failed =
        super::port_pass::latched_or_lost(Err(StoreError::Io(std::io::Error::other("disk gone"))));
    assert!(matches!(failed, Err(StoreError::Io(err)) if err.to_string() == "disk gone"));
}

fn verify_second_dispatch_refused(path: &Path) -> Store {
    let mut store = Store::open(path).unwrap();
    let refused = take_dispatch(&mut store).unwrap().unwrap_err();
    assert!(
        matches!(
            refused,
            DispatcherError::Dispatched(_, Some((Generation(1), _, _)))
        ),
        "expected the original dispatch holder for {path:?}, got {refused:?}"
    );
    store
}

/// High 4 (removal): removing `<journal>.dispatch.lock` under a live dispatcher
/// still refuses a second dispatcher (via the journal-identity lock), keeps
/// `dispatched` reporting true, and causes `serve`'s `PortLock::is_held()` to
/// report lost immediately.
#[test]
fn removing_dispatch_lock_file_still_refuses_second_dispatcher_and_invalidates_guard() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut first_store) = journal(dir.path());
    let first = take_dispatch(&mut first_store).unwrap().unwrap();
    let mut guard = first.into_lock();
    assert!(guard.is_held());

    std::fs::remove_file(beside(&path)).unwrap();
    assert!(
        !guard.is_held(),
        "serve's file guard must report lost once .dispatch.lock is removed"
    );
    assert!(
        super::dispatched(&path),
        "journal-identity lock still reports the journal dispatched"
    );

    let mut second_store = verify_second_dispatch_refused(&path);
    drop(guard);
    assert!(
        take_dispatch(&mut second_store).unwrap().is_ok(),
        "dropping the guard releases both locks"
    );
}

/// High 4 (rename): renaming a journal within its directory still refuses a
/// second dispatcher on the new name (keyed by `(dev, ino)`), and renaming
/// either within or across directories immediately invalidates `serve`'s file
/// dispatch guard.
#[test]
fn renaming_journal_refuses_second_dispatcher_and_invalidates_guard() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forge.db");
    // Close the initial creator so the schema is checkpointed into `forge.db`
    // before another store opens it and holds the dispatch lock across rename.
    drop(Store::open(&path).unwrap());
    let mut first_store = Store::open(&path).unwrap();
    let first = take_dispatch(&mut first_store).unwrap().unwrap();
    let mut guard = first.into_lock();
    drop(first_store);
    assert!(guard.is_held());

    let renamed = dir.path().join("renamed.db");
    std::fs::rename(&path, &renamed).unwrap();
    assert!(
        !guard.is_held(),
        "serve's file guard must report lost once journal is renamed"
    );
    assert!(
        super::dispatched(&renamed),
        "journal-identity lock must report renamed journal dispatched"
    );

    let mut second_store = verify_second_dispatch_refused(&renamed);
    drop(guard);
    assert!(take_dispatch(&mut second_store).unwrap().is_ok());

    // Cross-directory rename also immediately invalidates serve's guard.
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let (path_a, mut store_a) = journal(dir_a.path());
    let mut guard_a = take_dispatch(&mut store_a).unwrap().unwrap().into_lock();
    assert!(guard_a.is_held());
    std::fs::rename(&path_a, dir_b.path().join("moved.db")).unwrap();
    assert!(!guard_a.is_held());

    // Hard-linking the journal while held also invalidates serve's guard.
    let dir_h = tempfile::tempdir().unwrap();
    let (path_h, mut store_h) = journal(dir_h.path());
    let mut guard_h = take_dispatch(&mut store_h).unwrap().unwrap().into_lock();
    assert!(guard_h.is_held());
    std::fs::hard_link(&path_h, dir_h.path().join("alias.db")).unwrap();
    assert!(!guard_h.is_held());
    drop(guard_h);

    // Directory target (`fs:<dir>`) and absent target paths exercise both
    // non-file target_still_matches and identity_lock == None paths.
    let fs_dir = tempfile::tempdir().unwrap();
    let fs_store = fs_dir.path().join("fs-store");
    std::fs::create_dir_all(&fs_store).unwrap();
    let fs_journal: brokkr_store::ports::DynJournal = brokkr_store::ports::DynJournal::new(
        Box::new(brokkr_store::ports::FsEventLog::open(fs_store.join("events")).unwrap()),
        Box::new(
            brokkr_store::ports::SqliteProjectionStore::open(fs_store.join("index.db")).unwrap(),
        ),
        Box::new(
            brokkr_store::ports::SqliteCoordinationStore::open(fs_store.join("queue.db")).unwrap(),
        ),
    )
    .unwrap();
    let mut fs_guard = take_port_dispatch(&fs_journal, Some(&fs_store))
        .unwrap()
        .unwrap()
        .into_lock();
    assert!(fs_guard.is_held());
    drop(fs_guard);
    let absent_root = fs_dir.path().join("not-yet-created");
    let mut absent_guard = take_port_dispatch(&fs_journal, Some(&absent_root))
        .unwrap()
        .unwrap()
        .into_lock();
    assert!(absent_guard.is_held());
    drop(absent_guard);
}

/// High 4 (acquire verification): if `.dispatch.lock` is unlinked while
/// acquiring, `take_dispatch` retries when the race clears and refuses with
/// `DispatcherError::Lock` if the path keeps changing.
#[test]
fn acquire_verifies_locked_inode_still_stands_at_lock_path() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal(dir.path());

    // Unlink once right after opening: retry succeeds on attempt 2.
    let mut attempts = 0usize;
    let recovered = take_dispatch_with(&mut store, |at| {
        attempts += 1;
        let fd = lock_file::opened(CWD, at)?;
        if attempts == 1 {
            std::fs::remove_file(at).unwrap();
        }
        Some(fd)
    })
    .unwrap();
    assert!(
        recovered.is_ok(),
        "retry after transient unlink must succeed"
    );
    assert_eq!(attempts, 2);
    drop(recovered);

    // Unlink on every attempt: retries exhaust and refuse with DispatcherError::Lock.
    let refused = take_dispatch_with(&mut store, |at| {
        let fd = lock_file::opened(CWD, at)?;
        std::fs::remove_file(at).unwrap();
        Some(fd)
    })
    .unwrap()
    .unwrap_err();
    assert_eq!(
        refused,
        DispatcherError::Lock(beside(&crate::dispatch::resolve_lock_root(&path).unwrap()))
    );
}

#[test]
fn hard_link_added_during_dispatch_acquisition_refuses_holder() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal(dir.path());
    let refused = take_dispatch_with(&mut store, |sidecar| {
        std::fs::hard_link(&path, dir.path().join("alias.db")).unwrap();
        crate::lock_file::opened(rustix::fs::CWD, sidecar)
    });
    assert!(matches!(
        refused,
        Err(StoreError::HardLinkRefused { links: 2, .. })
    ));
    assert_eq!(store.dispatch_holder().unwrap(), None);
}

#[test]
fn symlink_alias_retargeted_during_dispatch_acquisition_refuses_holder() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.db");
    let b = dir.path().join("b.db");
    let alias = dir.path().join("alias.db");
    drop(Store::open(&a).unwrap());
    let mut store_b = Store::open(&b).unwrap();
    let _held_b = take_dispatch(&mut store_b).unwrap().unwrap();
    std::os::unix::fs::symlink(&a, &alias).unwrap();

    let mut store_alias = Store::open(&alias).unwrap();
    let refused = take_dispatch_with(&mut store_alias, |sidecar| {
        std::fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&b, &alias).unwrap();
        crate::lock_file::opened(rustix::fs::CWD, sidecar)
    });
    assert!(
        matches!(refused, Err(StoreError::JournalIdentityChanged(ref p)) if p == &alias),
        "expected JournalIdentityChanged when dispatch alias retargets to B, got: {refused:?}"
    );
    assert_eq!(store_alias.dispatch_holder().unwrap(), None);
}

#[test]
fn in_flight_claim_rolls_back_after_move_or_both_sidecars_removed() {
    for move_journal in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let (path, mut store) = journal(dir.path());
        let entry = store
            .queue_add(
                NewEntry {
                    payload: "job",
                    priority: 0,
                    waits: &[],
                },
                Attribution {
                    operator: "op",
                    reason: "enqueue",
                },
            )
            .unwrap();
        let held = take_dispatch(&mut store).unwrap().unwrap();
        let sidecars: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "lock"))
            .collect();
        assert_eq!(sidecars.len(), 2);
        let read = store.queue_entry(entry).unwrap();
        let claiming = brokkr_store::Claiming {
            entry: &read,
            high_water: 0,
            digest: "d",
            generation: held.generation,
            now: time::OffsetDateTime::now_utc(),
        };
        let result = store.queue_claim_with(&claiming, "claim", |facts| {
            if move_journal {
                std::fs::rename(&path, other.path().join("moved.db")).unwrap();
            } else {
                for file in &sidecars {
                    std::fs::remove_file(file).unwrap();
                }
            }
            concede(facts)
        });
        assert!(matches!(result, Err(StoreError::LockLost)), "{result:?}");
        assert_eq!(store.queue_entry(entry).unwrap(), read);
    }
}

#[test]
fn symlink_alias_retargeted_during_port_dispatch_acquisition_refuses_holder() {
    use brokkr_store::ports::{
        DynJournal, FsEventLog, SqliteCoordinationStore, SqliteProjectionStore,
    };

    let open_split = |root: &Path| {
        std::fs::create_dir_all(root).unwrap();
        let events = FsEventLog::open(root.join("events")).unwrap();
        let projections = SqliteProjectionStore::open(root.join("index.db")).unwrap();
        let coordination = SqliteCoordinationStore::open(root.join("queue.db")).unwrap();
        DynJournal::new(
            Box::new(events),
            Box::new(projections),
            Box::new(coordination),
        )
        .unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let dir_a = dir.path().join("split-a");
    let dir_b = dir.path().join("split-b");
    let alias = dir.path().join("split-alias");
    let journal_a = open_split(&dir_a);
    let journal_b = open_split(&dir_b);
    let _held_b = take_port_dispatch(&journal_b, Some(&dir_b))
        .unwrap()
        .unwrap();
    std::os::unix::fs::symlink(&dir_a, &alias).unwrap();

    let refused = take_port_dispatch_with(&journal_a, Some(&alias), |sidecar| {
        std::fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&dir_b, &alias).unwrap();
        lock_file::opened(CWD, sidecar)
    });
    assert!(
        matches!(refused, Err(StoreError::JournalIdentityChanged(ref p)) if p == &alias),
        "expected JournalIdentityChanged when port-dispatch alias retargets to B, got: {refused:?}"
    );
    assert_eq!(journal_a.coordination().dispatch_holder().unwrap(), None);
}

/// Every way a live dispatch guard's lock path can stop naming the locked
/// inode — a directory or link in its place, a replacement file, or a removed
/// identity lock — makes the guard report lost.
#[test]
fn dispatch_guard_detects_non_file_extra_link_replacement_and_identity_removal() {
    let dir = tempfile::tempdir().unwrap();
    for case in ["directory", "hard-link", "replaced"] {
        let case_dir = dir.path().join(case);
        std::fs::create_dir(&case_dir).unwrap();
        let (path, mut store) = journal(&case_dir);
        let mut guard = take_dispatch(&mut store).unwrap().unwrap().into_lock();
        assert!(guard.is_held(), "{case}");
        let lock = beside(&path);
        match case {
            "directory" => {
                std::fs::remove_file(&lock).unwrap();
                std::fs::create_dir(&lock).unwrap();
            }
            "hard-link" => {
                std::fs::hard_link(&lock, case_dir.join("second")).unwrap();
            }
            "replaced" => {
                std::fs::remove_file(&lock).unwrap();
                std::fs::write(&lock, "").unwrap();
            }
            _ => unreachable!(),
        }
        assert!(
            !guard.is_held(),
            "{case} must invalidate the dispatch guard"
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let (path, mut store) = journal(dir.path());
    let mut guard = take_dispatch(&mut store).unwrap().unwrap().into_lock();
    assert!(guard.is_held());
    let identity = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(".brokkr-dispatch-"))
        })
        .expect("identity dispatch lock beside the journal");
    std::fs::remove_file(identity).unwrap();
    assert!(
        !guard.is_held(),
        "removing the identity dispatch lock must invalidate the guard"
    );
    assert!(
        super::dispatched(&path),
        "the still-held path lock keeps the journal dispatched"
    );
}
