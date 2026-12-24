use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::hands::tests::homed;
use crate::reaped::exited_pid;

/// What the reaper's probe answers for the tree at `tree`, opened as the
/// reaper opens one.
fn probed(tree: &Path) -> Probe {
    let held = rustix::fs::open(tree, DESCEND, Mode::empty()).unwrap();
    probe(held.as_fd(), flock)
}

/// A pid no process holds: a child that has exited and been waited for.
pub(super) fn dead_pid() -> u32 {
    exited_pid()
}

/// A tree named as a session names it, planted without an owner.
fn planted(tmp: &Path, label: &str, pid: &str) -> PathBuf {
    let tree = tmp.join(format!("{PREFIX}{label}-{pid}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tree).unwrap();
    tree
}

/// A tree named as a session names it, planted with a lock file no process
/// holds: what a dead owner leaves when its lock file outlives it. The
/// reaper reads it as free; a tree with no lock file at all is no longer
/// reaped (0.13.0).
pub(super) fn unheld(tmp: &Path, label: &str, pid: &str) -> PathBuf {
    let tree = planted(tmp, label, pid);
    std::fs::write(tree.join(LOCK), "").unwrap();
    tree
}

/// A live session whose tree is renamed to record `pid`, as a live owner
/// whose pid reads dead here looks: its lock still holds. The session is
/// returned so the lock lives as long as the caller keeps it.
pub(super) fn held_under(tmp: &Path, pid: &str) -> (Session, PathBuf) {
    let session = Session::create_in(tmp, "serve", flock, create_lock).unwrap();
    let tree = tmp.join(format!("{PREFIX}serve-{pid}-{}", uuid::Uuid::new_v4()));
    std::fs::rename(session.path(), &tree).unwrap();
    (session, tree)
}

thread_local! {
    /// Where `listing` looks, and every name it saw there.
    static LISTING: std::cell::RefCell<(PathBuf, Vec<String>)> = std::cell::RefCell::default();
}

/// A lock that lists the temporary directory the moment before it locks.
fn listing(fd: BorrowedFd<'_>) -> Result<(), Errno> {
    LISTING.with_borrow_mut(|(tmp, seen)| {
        let names = std::fs::read_dir(tmp).unwrap();
        seen.extend(names.map(|entry| entry.unwrap().file_name().into_string().unwrap()));
    });
    flock(fd)
}

/// A filesystem that refuses every lock.
fn refused(_: BorrowedFd<'_>) -> Result<(), Errno> {
    Err(Errno::NOLCK)
}

/// A filesystem that refuses the lock file's creation, as a full RAM
/// `/tmp` answers `ENOSPC`.
pub(super) fn no_space(_: BorrowedFd<'_>) -> std::io::Result<File> {
    Err(std::io::Error::from_raw_os_error(
        Errno::NOSPC.raw_os_error(),
    ))
}

/// The reaping of `tmp`, or a panic when it has not finished in a second.
fn reaped_within_a_second(tmp: &Path) -> Reaped {
    let (done, answer) = std::sync::mpsc::channel();
    let tmp = tmp.to_path_buf();
    std::thread::spawn(move || done.send(reap_dead_sessions_in(&tmp, flock)));
    answer
        .recv_timeout(std::time::Duration::from_secs(1))
        .expect("the reaper answered inside a second")
}

#[test]
fn a_session_is_locked_while_it_lives_and_removed_when_it_drops() {
    let tmp = tempfile::tempdir().unwrap();
    let session = Session::create_in(tmp.path(), "serve", flock, create_lock).unwrap();
    let tree = session.path().to_path_buf();
    let name = tree.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        owner_pid(name).map(|pid| pid.as_raw_nonzero().get()),
        Some(i32::try_from(std::process::id()).unwrap())
    );
    assert_eq!(probed(&tree), Probe::Held, "the owner holds the lock");
    assert_eq!(reap_dead_sessions_in(tmp.path(), flock), Reaped::default());
    assert!(tree.is_dir());
    drop(session);
    assert!(!tree.exists(), "dropping the session removes its tree");
    assert_eq!(
        Session::create_in(&tmp.path().join("absent/\0"), "serve", flock, create_lock)
            .unwrap_err()
            .to_string(),
        "hands session: file name contained an unexpected NUL byte"
    );
}

/// A session that cannot take its lock refuses, names the lock and the
/// errno, and leaves no tree to read as unowned.
#[test]
fn a_session_that_cannot_lock_refuses_and_leaves_no_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let error = Session::create_in(tmp.path(), "serve", refused, create_lock).unwrap_err();
    let SessionError::Lock { path, cause } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(cause.raw_os_error(), Some(Errno::NOLCK.raw_os_error()));
    assert_eq!(path.file_name().unwrap(), LOCK);
    assert_eq!(path.parent().unwrap().parent().unwrap(), tmp.path());
    // The tree it names is the one it would have become, never its
    // staged name.
    let tree = path
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    let final_name = format!("{PREFIX}serve-{}-", std::process::id());
    assert!(tree.starts_with(&final_name), "{tree}");
    assert_eq!(
        error.to_string(),
        format!(
            "hands session: cannot lock {}: {}",
            path.display(),
            said(Errno::NOLCK)
        )
    );
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
}

/// A session whose lock file cannot be created — `ENOSPC` on a full RAM
/// `/tmp`, `EMFILE`, a planted directory at `.owner.lock` — refuses with
/// that error and leaves no staging directory behind (#468): the tree
/// was made by this call, under a name `owner_pid` rejects, and would
/// otherwise sit there for want of an owner to collect.
#[test]
fn a_lock_file_that_cannot_be_created_leaves_no_staging_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let error = Session::create_in(tmp.path(), "serve", flock, no_space).unwrap_err();
    let SessionError::Io(cause) = &error else {
        panic!("{error:?}");
    };
    assert_eq!(cause.raw_os_error(), Some(Errno::NOSPC.raw_os_error()));
    assert_eq!(
        error.to_string(),
        format!("hands session: {}", said(Errno::NOSPC))
    );
    assert_eq!(
        std::fs::read_dir(tmp.path()).unwrap().count(),
        0,
        "the staging directory the create made is removed"
    );
}

/// A filesystem that plants a directory at the lock path first, as a
/// writer racing the create would leave it, and then makes the lock as
/// production does, which creates only a new file: `EEXIST` (#1091 ar4).
fn a_directory_at_the_lock(tree: BorrowedFd<'_>) -> std::io::Result<File> {
    rustix::fs::mkdirat(tree, LOCK, Mode::RWXU).map_err(said)?;
    create_lock(tree)
}

/// A planted directory at `.owner.lock` leaves the staging tree
/// non-empty, so `remove_dir` refuses it: the removal falls back to the
/// walk, which still leaves nothing behind (#468).
#[test]
fn a_planted_directory_at_the_lock_leaves_no_staging_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let error =
        Session::create_in(tmp.path(), "serve", flock, a_directory_at_the_lock).unwrap_err();
    let SessionError::Io(cause) = &error else {
        panic!("{error:?}");
    };
    assert_eq!(cause.raw_os_error(), Some(Errno::EXIST.raw_os_error()));
    assert_eq!(
        error.to_string(),
        format!("hands session: {}", said(Errno::EXIST))
    );
    assert_eq!(
        std::fs::read_dir(tmp.path()).unwrap().count(),
        0,
        "the staging directory the create made is removed"
    );
}

/// The env a parent test sets on this re-executed binary, as #403's
/// `role` is played, to exhaust its descriptors and create a session.
const EMFILE_ROLE: &str = "BROKKR_HANDS_TEST_EMFILE";

/// Played in a child of the test binary, which keeps the descriptor
/// exhaustion away from parallel tests: with every descriptor taken, the
/// lock file's create fails `EMFILE` for real — the case an injected
/// double that leaves descriptors free cannot plant. The child lowers its
/// own ceiling first, so the exhaustion costs a few dozen descriptors and
/// not the host's whole table beside parallel tests. What is left in the
/// temporary directory the parent handed over, the parent reads.
#[test]
#[ignore = "played only when a parent test re-executes this binary"]
fn emfile_role() {
    if std::env::var_os(EMFILE_ROLE).is_none() {
        return;
    }
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0,
        "{}",
        std::io::Error::last_os_error()
    );
    limit.rlim_cur = limit.rlim_cur.min(64);
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) },
        0,
        "{}",
        std::io::Error::last_os_error()
    );
    let mut held = Vec::new();
    loop {
        match File::open("/dev/null") {
            Ok(file) => held.push(file),
            Err(error) => {
                assert_eq!(error.raw_os_error(), Some(libc::EMFILE), "{error}");
                break;
            }
        }
    }
    assert!(!held.is_empty(), "no descriptor was free to exhaust");
    let error = Session::create("serve").unwrap_err();
    let SessionError::Io(error) = &error else {
        panic!("{error:?}");
    };
    assert_eq!(error.raw_os_error(), Some(libc::EMFILE), "{error}");
}

/// The real `EMFILE` case, in a child of this test binary so the
/// exhaustion does not reach parallel tests: a lock file that cannot be
/// created for want of a descriptor must leave no staging directory,
/// though the walk `remove_dir_all` needs would fail the same way —
/// `remove_dir` needs none.
#[test]
fn a_lock_create_that_fails_for_want_of_a_descriptor_leaves_no_staging_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let played = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "hands::session::tests::emfile_role", "--ignored"])
        .env("TMPDIR", tmp.path())
        .env(EMFILE_ROLE, "1")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(
        played.status.success(),
        "{}{}",
        String::from_utf8_lossy(&played.stdout),
        String::from_utf8_lossy(&played.stderr)
    );
    assert_eq!(
        std::fs::read_dir(tmp.path()).unwrap().count(),
        0,
        "the staging directory the create made is removed"
    );
}

/// Each tree's path is through `safe` before the lines are joined, so a
/// newline inside it cannot pose as one of the renderer's own (#468).
#[test]
fn a_hostile_name_is_sanitized_before_the_lines_are_joined() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = unheld(tmp.path(), "x\r\nforged line", &exited_pid().to_string());
    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    let said: String = tree
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let safe = |name: &str| name.chars().filter(|c| !c.is_control()).collect::<String>();
    assert_eq!(
        reaped.lines_with(safe),
        format!(
            "hands: reaped {}: its owner is dead and holds no lock\n",
            tmp.path().join(said).display()
        )
    );
}

/// A dead owner's tree whose lock cannot be read, opened or locked is
/// kept, and each is said: one line naming the tree and the reason. Linux
/// opens a tree `O_PATH`, which needs no bit, so its mode-000 tree opens and
/// the lock's stat is refused, while macOS's reap opens a tree to read it,
/// so the tree's own open is refused and, its lock out of reach, it is not
/// unsealed (`held::UNSEALING`).
#[test]
fn a_lock_that_cannot_be_probed_keeps_the_tree_and_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path, bits| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    let tmp = tempfile::tempdir().unwrap();
    let dead = exited_pid().to_string();
    let refusing = planted(tmp.path(), "serve", &dead);
    std::fs::write(refusing.join(LOCK), "").unwrap();
    let reaped = reap_dead_sessions_in(tmp.path(), refused);
    assert_eq!(
        reaped.to_string(),
        format!(
            "hands: kept {}: its lock cannot be probed: locking .owner.lock: {}\n",
            refusing.display(),
            said(Errno::NOLCK)
        )
    );
    let unopenable = planted(tmp.path(), "exec", &dead);
    std::fs::write(unopenable.join(LOCK), "").unwrap();
    mode(&unopenable.join(LOCK), 0o000);
    let unsearchable = planted(tmp.path(), "exec", &dead);
    mode(&unsearchable, 0o000);
    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    mode(&unsearchable, 0o700);
    let accessor: Vec<_> = reaped.kept().collect();
    assert_eq!(accessor.len(), 2);
    let mut kept = reaped.kept;
    kept.sort_by(|a, b| a.0.cmp(&b.0));
    #[cfg(target_os = "linux")]
    let shut = Kept::Unprobed(Unprobed::Stat(Errno::ACCESS));
    #[cfg(not(target_os = "linux"))]
    let shut = Kept::Unopened(Errno::ACCESS);
    let mut expected = vec![(unopenable, Kept::Unreadable(0o000)), (unsearchable, shut)];
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        (
            reaped
                .removed
                .iter()
                .map(|(tree, _)| tree.clone())
                .collect::<Vec<_>>(),
            kept,
        ),
        (vec![refusing], expected)
    );
    assert_eq!(
        [Unprobed::Stat(Errno::ACCESS), Unprobed::Open(Errno::ACCESS)].map(|why| why.to_string()),
        [
            format!("reading .owner.lock: {}", said(Errno::ACCESS)),
            format!("opening .owner.lock: {}", said(Errno::ACCESS)),
        ]
    );
    assert_eq!(
        Kept::Unreadable(0o000).to_string(),
        "its lock .owner.lock is mode 000, which no reaper can open to probe: a server made it \
         under a umask that masked its owner's read; remove the tree once its server is gone"
    );
}

/// #1091 ar4, A4: a session's lock is made in its tree's descriptor and
/// set to 0600 there whatever the umask, so a reaper can open it again
/// once its owner is dead. Under umask 0777, made in the role's own
/// process, the lock a session takes is 0600; its tree moved to a dead
/// pid's name and its lock released, as a SIGKILL leaves it, the reaper
/// removes the tree.
#[test]
#[ignore = "played only when a test re-executes this binary"]
fn lock_umask_role() {
    if std::env::var_os(LOCK_ROLE).is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    rustix::process::umask(Mode::from_bits_truncate(0o777));
    let made = Session::create_in(tmp.path(), "serve", flock, create_lock);
    rustix::process::umask(Mode::from_bits_truncate(0o022));
    // Off Linux the walk's open needs a read bit the umask masked, and it
    // sets no mode by name (#1091 ar7, B4): the session refuses, typed.
    // Unbuilt on this host.
    #[cfg(not(target_os = "linux"))]
    {
        let Err(SessionError::Io(cause)) = made else {
            panic!("the walk's refusal");
        };
        let unopened = matches!(unprivate(&cause), Some(Unprivate::Unopened { mode: 0, .. }));
        assert!(unopened, "{cause}");
    }
    #[cfg(target_os = "linux")]
    reaped_once_dead(made.unwrap(), tmp.path());
}

/// [`lock_umask_role`]'s session, made under umask 0777: its lock is
/// 0600, and its tree moved to a dead pid's name is reaped.
#[cfg(target_os = "linux")]
fn reaped_once_dead(session: Session, tmp: &Path) {
    let lock = session.path().join(LOCK);
    assert_eq!(mode_of(&lock), 0o600, "the lock is its owner's to read");
    let dead = tmp.join(format!(
        "{PREFIX}serve-{}-{}",
        dead_pid(),
        uuid::Uuid::new_v4()
    ));
    std::fs::rename(session.path(), &dead).unwrap();
    // Its drop finds nothing at its own name to remove, and closes the lock.
    drop(session);
    let reaped = reap_dead_sessions_in(tmp, flock);
    let removed: Vec<_> = reaped
        .removed()
        .map(|(tree, _)| tree.to_path_buf())
        .collect();
    assert_eq!((removed, reaped.kept), (vec![dead.clone()], Vec::new()));
    assert!(!dead.exists());
}

/// The part marker of [`lock_umask_role`].
const LOCK_ROLE: &str = "BROKKR_SESSION_LOCK_UMASK_ROLE";

#[test]
fn a_lock_made_under_umask_777_is_reaped_once_its_owner_is_dead() {
    // Alone in its own process, so the umask it sets races no other test;
    // libtest's "1 passed" proves the role ran, not only that none failed.
    let mut role = std::process::Command::new(std::env::current_exe().unwrap());
    role.env(LOCK_ROLE, "1");
    let role = role.args([
        "--ignored",
        "--exact",
        "hands::session::tests::lock_umask_role",
    ]);
    let seen = role.output().unwrap();
    let out = String::from_utf8_lossy(&seen.stdout);
    assert!(seen.status.success() && out.contains("1 passed"), "{out}");
}

/// A lock file that is a FIFO, or a symlink to one, neither hangs the
/// reaper nor reads as free.
#[test]
fn a_lock_that_is_not_a_regular_file_is_kept_without_blocking() {
    for through_a_symlink in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let tree = planted(tmp.path(), "serve", &exited_pid().to_string());
        let fifo = tmp.path().join("fifo");
        let at = if through_a_symlink {
            &fifo
        } else {
            &tree.join(LOCK)
        };
        // mkfifo(1), because rustix offers no FIFO call on macOS.
        let made = std::process::Command::new("mkfifo").arg(at).status();
        assert!(made.unwrap().success());
        if through_a_symlink {
            std::os::unix::fs::symlink(&fifo, tree.join(LOCK)).unwrap();
        }
        let started = std::time::Instant::now();
        let reaped = reaped_within_a_second(tmp.path());
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(
            reaped.to_string(),
            format!(
                "hands: kept {}: its lock cannot be probed: .owner.lock is not a regular file\n",
                tree.display()
            )
        );
    }
}

/// A zombie is dead: its parent has not waited for it, and it holds
/// nothing. Linux reads it from `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn a_zombie_owner_is_dead() {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = Pid::from_raw(i32::try_from(child.id()).unwrap()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !zombie(pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!alive(pid), "an unreaped child is a zombie, and dead");
    child.wait().unwrap();
    assert!(alive(
        Pid::from_raw(i32::try_from(std::process::id()).unwrap()).unwrap()
    ));
}

#[test]
fn only_a_tree_whose_owner_is_dead_and_unlocked_is_reaped() {
    let tmp = tempfile::tempdir().unwrap();
    let dead = exited_pid().to_string();
    let mine = std::process::id().to_string();
    let serve = unheld(tmp.path(), "serve", &dead);
    let exec = unheld(tmp.path(), "exec", &dead);
    let (_held, foreign) = held_under(tmp.path(), &dead);
    // A live owner holds its lock; a lockless tree is said whoever its
    // pid names, so a live name alone is not a fixture.
    let (_mine_owner, mine_tree) = held_under(tmp.path(), &mine);
    let (_one_owner, one_tree) = held_under(tmp.path(), "1");
    // A lock that cannot be opened is not an answer.
    let unreadable = planted(tmp.path(), "serve", &dead);
    std::os::unix::fs::symlink(LOCK, unreadable.join(LOCK)).unwrap();
    let kept = [
        foreign,
        unreadable.clone(),
        mine_tree,
        one_tree,
        planted(tmp.path(), "serve", "0"),
        planted(tmp.path(), "serve", "pid"),
        tmp.path()
            .join(format!("{PREFIX}{dead}-{}", uuid::Uuid::new_v4())),
        tmp.path().join(format!("{PREFIX}serve-{dead}-not-a-uuid")),
        tmp.path()
            .join(format!("other-serve-{dead}-{}", uuid::Uuid::new_v4())),
        tmp.path().join(format!("{PREFIX}x")),
    ];
    for tree in &kept[6..] {
        std::fs::create_dir_all(tree).unwrap();
    }
    let file = tmp
        .path()
        .join(format!("{PREFIX}serve-{dead}-{}", uuid::Uuid::new_v4()));
    std::fs::write(&file, "").unwrap();

    let mut reaped = reap_dead_sessions_in(tmp.path(), flock);
    reaped.removed.sort_by(|a, b| a.0.cmp(&b.0));
    let mut expected = vec![serve, exec];
    expected.sort();
    assert_eq!(
        reaped
            .removed
            .iter()
            .map(|(tree, _)| tree.clone())
            .collect::<Vec<_>>(),
        expected
    );
    // A file at a session's name cannot be opened as its tree: kept and
    // said, never dropped (#1091 ar11, R3).
    let mut said = vec![
        (unreadable, Kept::Unprobed(Unprobed::NotRegular)),
        (file.clone(), Kept::Unopened(Errno::NOTDIR)),
    ];
    said.sort_by(|a, b| a.0.cmp(&b.0));
    reaped.kept.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(reaped.kept, said);
    for tree in &expected {
        assert!(!tree.exists(), "{}", tree.display());
    }
    for tree in &kept {
        assert!(tree.is_dir(), "{}", tree.display());
    }
    assert!(file.is_file());
    assert_eq!(
        reap_dead_sessions_in(&tmp.path().join("absent"), flock),
        Reaped::default()
    );
}

/// A live owner's tree is never removed, even when its lock answers free:
/// a server that writes its lock file between the reaper's lockless read
/// and its probe leaves exactly that, and no planted tree can stand in for
/// the race. Only a dead owner's free tree is reapable.
#[test]
fn a_live_owner_s_free_tree_is_never_reapable() {
    assert!(!reapable(&Probe::Free, false));
    assert!(!reapable(&Probe::Held, true));
    assert!(!reapable(&Probe::Held, false));
    assert!(reapable(&Probe::Free, true));
}

/// The lockless transition's end, the operator's ruling of 2026-09-28:
/// a tree with no lock file is kept and said, never reaped, whatever its
/// pid reads: dead here, live here, or a foreign namespace's whose pid
/// collides with a live one here. A tree whose pid reads dead but whose
/// lock is held is kept.
#[test]
fn a_lockless_tree_is_kept_and_said_and_a_held_one_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let dead = exited_pid().to_string();
    let mine = std::process::id().to_string();
    let mut lockless = vec![
        planted(tmp.path(), "serve", &dead),
        planted(tmp.path(), "serve", &mine),
        // pid 1 is live here; a foreign namespace's tree can carry the
        // same number and be dead there, so the name is no evidence.
        planted(tmp.path(), "serve", "1"),
    ];
    let (_held, locked) = held_under(tmp.path(), &dead);
    for tree in &lockless {
        std::fs::write(tree.join("call"), "").unwrap();
    }
    let mut reaped = reap_dead_sessions_in(tmp.path(), flock);
    reaped.kept.sort_by(|a, b| a.0.cmp(&b.0));
    lockless.sort();
    let expected: Vec<_> = lockless
        .iter()
        .map(|tree| (tree.clone(), Kept::Unprobed(Unprobed::NoLock)))
        .collect();
    assert_eq!(
        reaped,
        Reaped {
            removed: Vec::new(),
            kept: expected,
        }
    );
    let lines: String = lockless
        .iter()
        .map(|tree| {
            format!(
                "hands: kept {}: its lock cannot be probed: it holds no lock file; \
                 trees from before #415 are no longer reaped (0.13.0)\n",
                tree.display()
            )
        })
        .collect();
    assert_eq!(reaped.to_string(), lines);
    for tree in &lockless {
        assert!(tree.join("call").is_file(), "{}", tree.display());
    }
    assert!(locked.join(LOCK).is_file());
}

/// The listing's kept half is the reaping's: a lockless tree is named with
/// the words the reaping keeps it with, beside the tree it would remove,
/// and the listing removes neither.
#[test]
fn the_listing_keeps_what_the_reaping_keeps_with_its_words() {
    let tmp = tempfile::tempdir().unwrap();
    let lockless = planted(tmp.path(), "serve", &exited_pid().to_string());
    let free = unheld(tmp.path(), "exec", &exited_pid().to_string());

    let listing = list_reapable_under(tmp.path());

    let kept: Vec<_> = listing.kept().collect();
    assert_eq!(
        kept,
        vec![(
            lockless.as_path(),
            "its lock cannot be probed: it holds no lock file; trees from before #415 are no \
             longer reaped (0.13.0)"
                .to_string()
        )]
    );
    let listed: Vec<_> = listing.reapable.iter().map(|listed| &listed.tree).collect();
    assert_eq!(listed, vec![&free]);
    assert!(lockless.is_dir() && free.join(LOCK).is_file());
    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    assert_eq!(reaped.kept().collect::<Vec<_>>(), kept);
    assert!(lockless.is_dir());
}

/// A tree mid-creation is never one a reaper reads: until its lock is
/// held it carries a name `owner_pid` rejects, and it takes its own name
/// only once locked.
#[test]
fn a_tree_mid_creation_is_never_reapable() {
    let tmp = tempfile::tempdir().unwrap();
    LISTING.set((tmp.path().to_path_buf(), Vec::new()));
    let session = Session::create_in(tmp.path(), "serve", listing, create_lock).unwrap();
    let (_, seen) = LISTING.take();
    let name = session.path().file_name().unwrap().to_str().unwrap();
    assert_eq!(seen, [format!("{STAGING}{name}")]);
    assert_eq!(owner_pid(&seen[0]), None);
    assert_eq!(probed(session.path()), Probe::Held);
    let now: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().collect();
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].as_ref().unwrap().file_name(), name);
}

fn set_mode(path: &Path, bits: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
}

/// A dead owner's unheld tree whose root cannot be unlinked from its
/// parent is kept and said, with the removal's error, so the start's
/// stderr names it (#620). The walk still unseals and empties the tree:
/// the error is the root's own unlink, and the empty root waits for the
/// next pass.
#[test]
fn a_free_tree_that_cannot_be_removed_is_kept_and_said() {
    let tmp = tempfile::tempdir().unwrap();
    let dead = exited_pid().to_string();
    let tree = unheld(tmp.path(), "exec", &dead);
    let sealed = tree.join("sealed");
    std::fs::create_dir(&sealed).unwrap();
    std::fs::write(sealed.join("call"), "").unwrap();
    set_mode(&sealed, 0o500);
    let unlistable = unheld(tmp.path(), "serve", &dead);
    set_mode(&unlistable, 0o300);
    set_mode(tmp.path(), 0o500);

    let mut reaped = reap_dead_sessions_in(tmp.path(), flock);
    set_mode(tmp.path(), 0o700);
    set_mode(&unlistable, 0o700);
    reaped.kept.sort_by(|a, b| a.0.cmp(&b.0));

    let denied = |path: &Path| {
        Unremovable(TreeError::Io {
            path: path.to_path_buf(),
            cause: said(Errno::ACCESS),
        })
    };
    let mut kept = vec![
        (tree.clone(), Kept::Unremovable(denied(&tree))),
        (unlistable.clone(), Kept::Unremovable(denied(&unlistable))),
    ];
    kept.sort_by(|a, b| a.0.cmp(&b.0));
    // The line is pinned exactly, never built from the reason's `Display`:
    // it is the words it had before the one walk, the cause alone after the
    // tree.
    let mut ordered = [tree.clone(), unlistable.clone()];
    ordered.sort();
    let lines: String = ordered
        .iter()
        .map(|tree| {
            format!(
                "hands: kept {}: it cannot be removed: {}\n",
                tree.display(),
                said(Errno::ACCESS)
            )
        })
        .collect();
    assert_eq!(reaped.to_string(), lines);
    assert_eq!(
        reaped,
        Reaped {
            removed: Vec::new(),
            kept
        }
    );
    assert!(!sealed.exists(), "the walk unsealed and emptied the tree");
    assert!(tree.is_dir() && unlistable.is_dir(), "the roots are left");
}

/// A layer's overlay work directory as overlayfs leaves it under `tree`:
/// `overlay/<n>/work/work` with no bit for its owner, holding a file.
fn sealed_overlay_work(tree: &Path, layer: &str) -> PathBuf {
    let work = tree.join("overlay").join(layer).join("work").join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("index"), "").unwrap();
    set_mode(&work, 0o000);
    work
}

/// A dead owner's tree whose overlay work directories were left at 0000
/// and 0200 is reaped whole (#620), and so is a live session's own tree
/// when it drops.
#[test]
fn a_tree_whose_overlay_work_is_sealed_is_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = unheld(tmp.path(), "exec", &exited_pid().to_string());
    sealed_overlay_work(&tree, "0");
    set_mode(&sealed_overlay_work(&tree, "1"), 0o200);
    std::fs::write(tree.join("overlay").join("2"), "").unwrap();

    assert_eq!(
        reap_dead_sessions_in(tmp.path(), flock).to_string(),
        format!(
            "hands: reaped {}: its owner is dead and holds no lock\n",
            tree.display()
        )
    );
    assert!(!tree.exists());

    let session = Session::create_under(tmp.path(), "serve").unwrap();
    let own = session.path().to_path_buf();
    sealed_overlay_work(&own, "0");
    drop(session);
    assert!(!own.exists(), "dropping the session removes its tree");
}

/// A dead owner's free tree is removed with the bytes its walk freed, and
/// a live owner's held tree is not.
#[test]
fn a_dead_owner_s_free_tree_reports_its_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = unheld(tmp.path(), "exec", &exited_pid().to_string());
    std::fs::write(tree.join("payload"), vec![9u8; 12_345]).unwrap();
    let (_held, live) = held_under(tmp.path(), &exited_pid().to_string());
    let expected = crate::tree::count_tree(&tree).unwrap().unwrap().bytes;

    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    let removed: Vec<_> = reaped.removed().collect();
    assert_eq!(removed, vec![(tree.as_path(), expected)]);
    assert!(!tree.exists());
    assert_eq!(reaped.kept().count(), 0);
    assert!(live.is_dir(), "a held tree is never removed");
}

/// The listing names the trees the reaping would remove, with the bytes a
/// removal would free, and removes nothing.
#[test]
fn the_listing_removes_nothing_and_counts_what_the_reaping_would() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = unheld(tmp.path(), "exec", &exited_pid().to_string());
    std::fs::write(tree.join("payload"), vec![3u8; 9_000]).unwrap();
    let (_held, live) = held_under(tmp.path(), &exited_pid().to_string());
    let expected = crate::tree::count_tree(&tree).unwrap().unwrap().bytes;

    assert_eq!(
        list_reapable_under(tmp.path()).reapable,
        vec![Listed {
            tree: tree.clone(),
            count: Ok(Some(crate::tree::Counted {
                bytes: expected,
                unreadable: None,
            })),
        }]
    );
    assert_eq!(
        list_reapable_under(tmp.path()).reapable[0].line_with(|path| path.to_owned()),
        format!("hands: listed {}: {expected} bytes\n", tree.display())
    );
    assert!(
        tree.join("payload").is_file(),
        "the listing removes nothing"
    );
    assert!(live.is_dir());
    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    assert_eq!(
        reaped.removed().collect::<Vec<_>>(),
        vec![(tree.as_path(), expected)]
    );
    assert!(!tree.exists());
}

/// The overlay walk follows no symlink: a link at `overlay/<n>/work/work`
/// to a directory outside the tree leaves that directory's mode alone,
/// and the link is removed with the tree, never its target.
#[test]
fn the_overlay_walk_follows_no_symlink_out_of_the_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("kept"), "").unwrap();
    set_mode(&outside, 0o500);
    let tree = unheld(tmp.path(), "exec", &exited_pid().to_string());
    let work = tree.join("overlay").join("0").join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::os::unix::fs::symlink(&outside, work.join("work")).unwrap();

    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    let mode = std::fs::metadata(&outside).unwrap().permissions().mode() & 0o777;
    set_mode(&outside, 0o700);

    assert_eq!(
        reaped.to_string(),
        format!(
            "hands: reaped {}: its owner is dead and holds no lock\n",
            tree.display()
        )
    );
    assert_eq!(mode, 0o500, "the link's target was not changed");
    assert!(outside.join("kept").is_file(), "nor removed");
}

/// What the next lock probe does to its own tree before answering: a tree
/// can vanish or become a link between the candidate read and the count,
/// and neither may be dropped.
enum OnProbe {
    Vanish(PathBuf),
    Link { tree: PathBuf, target: PathBuf },
}

thread_local! {
    static ON_PROBE: std::cell::RefCell<Option<OnProbe>> =
        const { std::cell::RefCell::new(None) };
}

fn changing(fd: BorrowedFd<'_>) -> Result<(), Errno> {
    match ON_PROBE.with_borrow_mut(|slot| slot.take()) {
        Some(OnProbe::Vanish(tree)) => std::fs::remove_dir_all(tree).unwrap(),
        Some(OnProbe::Link { tree, target }) => {
            std::fs::remove_dir_all(&tree).unwrap();
            std::os::unix::fs::symlink(target, tree).unwrap();
        }
        None => {}
    }
    flock(fd)
}

/// The renderer's `safe`: every control character removed.
fn stripped(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .collect()
}

/// Whether `line` is one line whose only control byte is its own newline.
fn one_clean_line(line: &str) -> bool {
    line.strip_suffix('\n')
        .is_some_and(|line| line.chars().all(|character| !character.is_control()))
}

/// A hostile reaping root holding one dead owner's tree, whose label is
/// hostile too.
fn hostile_listing_root(label: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("evil\n\u{1b}[31mlist");
    std::fs::create_dir(&root).unwrap();
    let tree = unheld(&root, label, &exited_pid().to_string());
    (tmp, root, tree)
}

/// A hostile name at the reaping root and below it never reaches a kept or
/// a removed line: the tree's path goes through `safe`, and the kept reason
/// carries the cause alone, never the removal's own path.
#[test]
fn a_hostile_name_never_reaches_a_kept_or_a_removed_line() {
    let tmp = tempfile::tempdir().unwrap();
    let dead = exited_pid().to_string();

    let removed_root = tmp.path().join("evil\n\u{1b}[31mremoved");
    std::fs::create_dir(&removed_root).unwrap();
    let removed = unheld(&removed_root, "exec\t\u{7}", &dead);
    std::fs::create_dir(removed.join("sub\n\u{1b}[32m")).unwrap();
    let removed_line = reap_dead_sessions_in(&removed_root, flock).lines_with(stripped);
    assert_eq!(
        removed_line,
        format!(
            "hands: reaped {}: its owner is dead and holds no lock\n",
            stripped(&removed.display().to_string())
        )
    );
    assert!(!removed.exists());

    let kept_root = tmp.path().join("evil\n\u{1b}[31mkept");
    std::fs::create_dir(&kept_root).unwrap();
    let kept = unheld(&kept_root, "serve\r\u{1b}[33m", &dead);
    std::fs::create_dir(kept.join("sub\n\u{1b}[34m")).unwrap();
    set_mode(&kept_root, 0o500);
    let kept_line = reap_dead_sessions_in(&kept_root, flock).lines_with(stripped);
    set_mode(&kept_root, 0o700);
    assert_eq!(
        kept_line,
        format!(
            "hands: kept {}: it cannot be removed: {}\n",
            stripped(&kept.display().to_string()),
            said(Errno::ACCESS)
        )
    );

    for line in [removed_line, kept_line] {
        assert!(one_clean_line(&line), "{line:?}");
    }
}

/// `Listed::line_with` passes every path it names through `safe`, on every
/// arm: the tree on all four, and the first unreadable directory on the
/// lower-bound one. A seat can name a directory with a newline and an ESC,
/// and 5c2's `--dry-run` paints these lines.
#[test]
fn a_listing_line_passes_every_named_path_through_safe() {
    let (_whole_tmp, whole_root, whole) = hostile_listing_root("exec\t\u{7}");
    let whole_line = list_reapable_in(&whole_root, flock).reapable[0].line_with(stripped);
    assert_eq!(
        whole_line,
        format!(
            "hands: listed {}: {} bytes\n",
            stripped(&whole.display().to_string()),
            crate::tree::count_tree(&whole).unwrap().unwrap().bytes
        )
    );

    let (_lower_tmp, lower_root, lower) = hostile_listing_root("exec\n\u{1b}[35m");
    let work = lower.join("overlay").join("work\n\u{1b}[32mwork");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("index"), "").unwrap();
    set_mode(&work, 0o000);
    let listed = list_reapable_in(&lower_root, flock).reapable;
    let counted = listed[0].count.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(counted.unreadable.as_deref(), Some(work.as_path()));
    let lower_line = listed[0].line_with(stripped);
    assert_eq!(
        lower_line,
        format!(
            "hands: listed {}: at least {} bytes; it cannot read {}\n",
            stripped(&lower.display().to_string()),
            counted.bytes,
            stripped(&work.display().to_string())
        )
    );

    let (_gone_tmp, gone_root, gone) = hostile_listing_root("exec\r\u{1b}[36m");
    ON_PROBE.set(Some(OnProbe::Vanish(gone.clone())));
    let gone_line = list_reapable_in(&gone_root, changing).reapable[0].line_with(stripped);
    assert_eq!(
        gone_line,
        format!(
            "hands: listed {}: it was gone before the count\n",
            stripped(&gone.display().to_string())
        )
    );

    let (_failed_tmp, failed_root, failed) = hostile_listing_root("serve\n\u{1b}[37m");
    let outside = failed.parent().unwrap().join("outside");
    std::fs::create_dir(&outside).unwrap();
    ON_PROBE.set(Some(OnProbe::Link {
        tree: failed.clone(),
        target: outside,
    }));
    let failed_line = list_reapable_in(&failed_root, changing).reapable[0].line_with(stripped);
    assert_eq!(
        failed_line,
        format!(
            "hands: listed {}: the count failed: {}\n",
            stripped(&failed.display().to_string()),
            said(Errno::NOTDIR)
        )
    );

    for line in [&whole_line, &lower_line, &gone_line, &failed_line] {
        assert!(one_clean_line(line), "{line:?}");
    }
}

/// The listing names a tree's lower bound and the directory it cannot read,
/// and a removal still takes that tree whole.
#[test]
fn the_listing_names_a_lower_bound_and_the_unreadable_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = unheld(tmp.path(), "exec", &exited_pid().to_string());
    let work = tree.join("overlay").join("0").join("work").join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("index"), vec![3u8; 4096]).unwrap();
    let whole = crate::tree::count_tree(&tree).unwrap().unwrap().bytes;
    set_mode(&work, 0o000);

    let listed = list_reapable_under(tmp.path()).reapable;
    assert_eq!(listed.len(), 1);
    let counted = listed[0].count.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(counted.unreadable.as_deref(), Some(work.as_path()));
    assert!(
        counted.bytes < whole,
        "{} is not below {whole}",
        counted.bytes
    );
    assert_eq!(
        listed[0].line_with(|path| path.to_owned()),
        format!(
            "hands: listed {}: at least {} bytes; it cannot read {}\n",
            tree.display(),
            counted.bytes,
            work.display()
        )
    );

    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    assert_eq!(
        reaped.removed().collect::<Vec<_>>(),
        vec![(tree.as_path(), whole)]
    );
    assert!(!tree.exists());
}

/// A tree whose count fails is listed with the refusal, never dropped; the
/// hostile link it became is not followed.
#[test]
fn the_listing_names_a_count_that_failed() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = unheld(tmp.path(), "serve", &exited_pid().to_string());
    let outside = tmp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("kept"), "").unwrap();
    ON_PROBE.set(Some(OnProbe::Link {
        tree: tree.clone(),
        target: outside.clone(),
    }));

    let listed = list_reapable_in(tmp.path(), changing).reapable;
    assert_eq!(listed.len(), 1);
    match &listed[0].count {
        Err(TreeError::Io { path, cause }) => {
            assert_eq!(path, &tree);
            assert_eq!(cause.raw_os_error(), Some(Errno::NOTDIR.raw_os_error()));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        listed[0].line_with(|path| path.to_owned()),
        format!(
            "hands: listed {}: the count failed: {}\n",
            tree.display(),
            said(Errno::NOTDIR)
        )
    );
    assert!(outside.join("kept").is_file());
    assert!(tree.is_symlink());
}

/// A fresh root holding one session tree the next probe vanishes.
fn vanishing_tree() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let tree = unheld(tmp.path(), "exec", &exited_pid().to_string());
    ON_PROBE.set(Some(OnProbe::Vanish(tree.clone())));
    (tmp, tree)
}

/// A tree gone before the count is listed as gone, not dropped.
#[test]
fn the_listing_names_a_tree_gone_before_the_count() {
    let (tmp, tree) = vanishing_tree();

    let listed = list_reapable_in(tmp.path(), changing).reapable;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].count, Ok(None));
    assert_eq!(
        listed[0].line_with(|path| path.to_owned()),
        format!(
            "hands: listed {}: it was gone before the count\n",
            tree.display()
        )
    );
    assert!(!tree.exists());
}

/// A tree that vanishes between the probe and the removal is not kept and
/// not counted: the removal found it already absent.
#[test]
fn a_tree_gone_between_the_probe_and_the_removal_is_not_kept() {
    let (tmp, tree) = vanishing_tree();

    assert_eq!(
        reap_dead_sessions_in(tmp.path(), changing),
        Reaped::default()
    );
    assert!(!tree.exists());
}

/// #1091: `private_dir`'s walk takes only names below its anchor and
/// returns the kernel's refusal when a component cannot be made: a `..` or
/// an absolute path is no name, and an anchor its owner cannot write
/// refuses the first mkdirat.
#[test]
fn private_dir_walks_only_names_below_an_anchor_it_can_write() {
    let (dir, narrow) = (tempfile::tempdir().unwrap(), Existing::Narrow);
    let anchor = Anchor::open(dir.path()).unwrap();
    for below in ["a/../b", "/abs"] {
        let refused = private_dir(&anchor, Path::new(below), narrow).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput, "{below}");
        assert_eq!(
            refused.to_string(),
            format!("'{below}' is not a path of names below its anchor")
        );
    }
    let shut = dir.path().join("shut");
    std::fs::create_dir(&shut).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o500)).unwrap();
    let shut_anchor = Anchor::open(&shut).unwrap();
    let refused = private_dir(&shut_anchor, Path::new("home"), narrow).unwrap_err();
    assert_eq!(refused.raw_os_error(), Some(Errno::ACCESS.raw_os_error()));
    assert_eq!(std::fs::read_dir(&shut).unwrap().count(), 0, "nothing made");
    assert!(
        !dir.path().join("a").exists(),
        "nothing made for a refused path"
    );
}

/// An asker that must not be asked: the placement resolved outside the
/// worktree.
fn unasked(_: &Path, _: &str) -> Result<bool, std::convert::Infallible> {
    unreachable!("a placement outside the worktree asks Git nothing")
}

/// #1091 ar3, G4: the one placement check judges where the temporary
/// directory resolves, its missing rest appended as names. Outside the
/// worktree it is admitted as it resolved, Git unasked. Inside it, Git is
/// asked in the resolved worktree of the path relative to it, and only a
/// "yes" admits: `beside/../work/new-temp`, `beside` standing and
/// `new-temp` not, resolves into the worktree.
#[test]
fn a_temporary_directory_is_placed_by_where_it_resolves_and_what_git_answers() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let beside = root.join("beside");
    for made in [&beside, &root.join("tmp")] {
        std::fs::create_dir_all(made).unwrap();
    }
    for (tmp, at) in [
        (root.join("tmp"), root.join("tmp")),
        (root.join("tmp/not/yet"), root.join("tmp/not/yet")),
        (beside.join("../tmp"), root.join("tmp")),
    ] {
        let placed = Placement::temporary(&tmp, &work, unasked).unwrap();
        assert_eq!(placed.root(), at, "{}", tmp.display());
    }
    let tmp = beside.join("../work/new-temp");
    // Inside a repository, Git is asked; a workdir none holds has no change
    // set, and is admitted unasked (#1091 ar8).
    assert!(Placement::temporary(&tmp, &work, unasked).is_ok());
    crate::hands::tests::git(&work, &["init", "-q"]);
    let asked = std::cell::RefCell::new(Vec::new());
    let answer = |answer: Result<bool, &'static str>| {
        let asked = &asked;
        move |dir: &Path, rel: &str| {
            asked
                .borrow_mut()
                .push((dir.to_path_buf(), rel.to_string()));
            answer
        }
    };
    let placed = Placement::temporary(&tmp, &work, answer(Ok(true))).unwrap();
    let root = work.join("new-temp");
    assert_eq!(placed.root(), root);
    let unignored = Misplaced::Unignored {
        root: root.clone(),
        workdir: work.clone(),
    };
    assert_eq!(
        Placement::temporary(&tmp, &work, answer(Ok(false))).err(),
        Some(unignored)
    );
    let unasked = Misplaced::Unasked {
        root,
        workdir: work.clone(),
        detail: "git said no".to_string(),
    };
    assert_eq!(
        Placement::temporary(&tmp, &work, answer(Err("git said no"))).err(),
        Some(unasked)
    );
    // Asked as the directory it will be (#1091 ar4).
    let each = (work.clone(), "new-temp/".to_string());
    assert_eq!(*asked.borrow(), [each.clone(), each.clone(), each]);
    assert!(!work.join("new-temp").exists(), "nothing is made");
}

/// #1091 ar3, G4: what cannot be proved before it is made refuses, typed,
/// and makes nothing: a missing rest that names `..` (`missing/../work`
/// would land wherever `missing` is made), and an existing ancestor that
/// does not resolve (a dangling link). Each variant's words are pinned
/// here once.
#[test]
fn a_temporary_directory_whose_place_cannot_be_proved_refuses() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let through = root.join("missing/../work/x");
    let parent = Misplaced::Parent {
        path: through.clone(),
    };
    let refused = Placement::temporary(&through, &work, unasked).err();
    assert_eq!(refused, Some(parent.clone()));
    std::os::unix::fs::symlink(root.join("nowhere"), root.join("dangling")).unwrap();
    let dangling = root.join("dangling/x");
    let unresolved = Misplaced::Unresolved {
        path: dangling.clone(),
        cause: "No such file or directory (os error 2)".to_string(),
    };
    assert_eq!(
        Placement::temporary(&dangling, &work, unasked).err(),
        Some(unresolved.clone())
    );
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2, "nothing made");
    let (w, inside) = (work.display(), work.join("t"));
    let texts = [
        (
            parent,
            format!(
                "hands run state '{}' names its way through '..' below what stands, so where it \
                 lands cannot be proved before it is made",
                through.display()
            ),
        ),
        (
            unresolved,
            format!(
                "hands run state '{}' cannot be resolved: No such file or directory (os error 2)",
                dangling.display()
            ),
        ),
        (
            Misplaced::Unignored {
                root: inside.clone(),
                workdir: work.clone(),
            },
            format!(
                "hands session root '{}' resolves inside the worktree '{w}' beneath no path Git \
                 ignores there, where a seat's change could include a session tree; keep the \
                 engine's run state outside the worktree or beneath an ignored path",
                inside.display()
            ),
        ),
        (
            Misplaced::Unasked {
                root: inside.clone(),
                workdir: work.clone(),
                detail: "git said no".to_string(),
            },
            format!(
                "hands session root '{}' resolves inside the worktree '{w}', and Git could not \
                 say whether it is ignored there: git said no",
                inside.display()
            ),
        ),
    ];
    for (refused, words) in texts {
        assert_eq!(refused.to_string(), words);
    }
}

/// The device and inode `fd` holds.
fn object(fd: impl std::os::fd::AsFd) -> (u64, u64) {
    crate::tree::identity_of(&rustix::fs::fstat(fd).unwrap())
}

/// The device and inode at `path`, not following a link there.
fn object_at(path: &Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let found = std::fs::symlink_metadata(path).unwrap();
    (found.dev(), found.ino())
}

/// Move the directory at `at` aside to its `.old` name and put another
/// in its place at 0755, holding only a `replacement` file: what a writer
/// does to an entry between the walk's mode set and its use.
fn replaced(at: &Path) {
    std::fs::rename(at, at.with_extension("old")).unwrap();
    std::fs::create_dir(at).unwrap();
    std::fs::write(at.join("replacement"), "").unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// #1091 ar3, G1: each component's mode is set, observed and descended
/// through the one descriptor the walk opened it by. A leaf replaced once
/// its mode is set is not what the walk returns: the descriptor holds the
/// 0700 directory moved aside. A parent replaced so is not what the walk
/// descends into: the leaf is made in the parent it opened. Each
/// replacement keeps its 0755 and its one file.
#[test]
fn the_walk_sets_observes_and_descends_through_one_descriptor() {
    let dir = tempfile::tempdir().unwrap();
    let (anchor, opened) = (dir.path(), &Anchor::open(dir.path()).unwrap());
    let narrow = Existing::Narrow;
    let step = || Some(Box::new(replaced) as Box<dyn FnOnce(&Path)>);
    WALKED.set(step());
    let leaf = private_dir(opened, Path::new("tmp"), narrow).unwrap();
    let moved = anchor.join("tmp.old");
    assert_eq!(object(&leaf), object_at(&moved), "the leaf it set");
    assert_ne!(object(&leaf), object_at(&anchor.join("tmp")));
    let mode = rustix::fs::fstat(&leaf).unwrap().st_mode & 0o7777;
    assert_eq!(mode, 0o700, "observed through the descriptor it set");
    WALKED.set(step());
    let leaf = private_dir(opened, Path::new("call/home"), narrow).unwrap();
    let moved = anchor.join("call.old/home");
    assert_eq!(
        object(&leaf),
        object_at(&moved),
        "made in the parent it opened"
    );
    for replacement in [anchor.join("tmp"), anchor.join("call")] {
        let names = std::fs::read_dir(&replacement).unwrap().count();
        assert_eq!(names, 1, "{}", replacement.display());
        let mode = std::fs::metadata(&replacement)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o755, "{}", replacement.display());
    }
}

/// #1091 ar7, B4: the walk never sets a mode by name. An entry replaced
/// between the judgement of the descriptor the walk opened and the mode it
/// sets (the window [`JUDGED`] steps into), whether the walk made it or
/// found it standing at 0755 to narrow, keeps the replacement's 0755 and
/// its one file, and the walk refuses as `Changed`. The Apple targets,
/// whose open needs a read bit, are unbuilt on this host.
#[test]
fn an_entry_replaced_between_the_judgement_and_the_mode_set_keeps_its_mode() {
    let dir = tempfile::tempdir().unwrap();
    let opened = &Anchor::open(dir.path()).unwrap();
    let standing = dir.path().join("standing");
    std::fs::create_dir(&standing).unwrap();
    std::fs::set_permissions(&standing, std::fs::Permissions::from_mode(0o755)).unwrap();
    for name in ["fresh", "standing"] {
        JUDGED.set(Some(Box::new(replaced)));
        let refused = private_dir(opened, Path::new(name), Existing::Narrow).unwrap_err();
        let path = dir.path().join(name);
        let changed = Unprivate::Changed { path: path.clone() };
        assert_eq!(unprivate(&refused), Some(&changed), "{name}");
        let kept = (mode_of(&path), std::fs::read_dir(&path).unwrap().count());
        assert_eq!(kept, (0o755, 1), "{name}: the replacement keeps its mode");
    }
}

/// A directory with the setgid bit, as a group-shared `TMPDIR` stands
/// (2755), beneath which Linux makes every new directory 2700: shown here
/// by a make of its own, so the session tests below are not vacuous.
#[cfg(target_os = "linux")]
fn setgid_parent(dir: &Path) -> PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let shared = dir.join("shared");
    std::fs::create_dir(&shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o2755)).unwrap();
    assert_eq!(mode_of(&shared), 0o2755, "the parent holds its setgid bit");
    let made = shared.join("made");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&made)
        .unwrap();
    assert_eq!(
        mode_of(&made),
        0o2700,
        "the kernel gives the bit to a child"
    );
    std::fs::remove_dir(made).unwrap();
    shared
}

/// #1091 ar7, B5: beneath a setgid parent, a session is made 0700: the
/// inherited bit is the kernel's, kept from the owner check and cleared
/// through the descriptor before the tree is judged again.
#[cfg(target_os = "linux")]
#[test]
fn a_session_beneath_a_setgid_parent_is_made_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let shared = setgid_parent(dir.path());
    let session = Session::create_in(&shared, "serve", flock, create_lock).unwrap();
    assert_eq!(mode_of(session.path()), 0o700);
}

/// #1091 ar7, B5: a walk refused beneath a setgid parent, its fresh entry
/// widened between the make and the open (the window [`MADE`] steps into),
/// leaves no staging entry behind for no reaper to read.
#[cfg(target_os = "linux")]
#[test]
fn a_session_refused_beneath_a_setgid_parent_leaves_no_staging_entry() {
    let dir = tempfile::tempdir().unwrap();
    let shared = setgid_parent(dir.path());
    let widened = |at: &Path| {
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o775)).unwrap();
    };
    MADE.set(Some(Box::new(widened)));
    let Err(SessionError::Io(cause)) = Session::create_in(&shared, "serve", flock, create_lock)
    else {
        panic!("the walk's refusal");
    };
    let unmade = matches!(
        unprivate(&cause),
        Some(Unprivate::Unmade { mode: 0o775, .. })
    );
    assert!(unmade, "{cause}");
    assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 0, "no staging");
}

/// #1091 ar3, G1: a private directory's path is held to the directory the
/// walk returned for it. Standing as made, it is unchanged; replaced by
/// another directory, it refuses by type with its words pinned here once;
/// a parent replaced by a link refuses without following it; and an
/// anchor moved from its name refuses as the kernel says.
#[test]
fn a_private_directory_replaced_after_the_walk_is_not_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let (anchor, opened) = (dir.path(), &Anchor::open(dir.path()).unwrap());
    let below = Path::new("call/tmp");
    let held = private_dir(opened, below, Existing::Narrow).unwrap();
    unchanged(opened, below, held.as_fd()).unwrap();
    replaced(&anchor.join(below));
    let refused = unchanged(opened, below, held.as_fd()).unwrap_err();
    let path = anchor.join(below);
    let changed = Unprivate::Changed { path: path.clone() };
    let inner = refused.get_ref().and_then(|inner| inner.downcast_ref());
    assert_eq!(inner, Some(&changed));
    assert_eq!(
        changed.to_string(),
        format!(
            "hands private directory '{}' is not the directory made and checked there: \
             something replaced it",
            path.display()
        )
    );
    std::fs::rename(anchor.join("call"), anchor.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(anchor.join("elsewhere"), anchor.join("call")).unwrap();
    let linked = unchanged(opened, below, held.as_fd()).unwrap_err();
    // Linux answers a link opened `O_DIRECTORY | O_NOFOLLOW` with
    // `ENOTDIR`; `O_NOFOLLOW`'s own answer, elsewhere, is `ELOOP`.
    let refusals = [Errno::NOTDIR, Errno::LOOP].map(|errno| Some(errno.raw_os_error()));
    assert!(refusals.contains(&linked.raw_os_error()), "{linked}");
    let moved = dir.path().with_extension("moved");
    std::fs::rename(anchor, &moved).unwrap();
    let missing = unchanged(opened, below, held.as_fd()).unwrap_err();
    std::fs::rename(&moved, anchor).unwrap();
    assert_eq!(missing.raw_os_error(), Some(Errno::NOENT.raw_os_error()));
}

/// The walk's refusal carried in `refused`, by type.
fn unprivate(refused: &std::io::Error) -> Option<&Unprivate> {
    refused.get_ref().and_then(|inner| inner.downcast_ref())
}

/// The mode bits of `path`.
fn mode_of(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// #1091 ar3, G5: a private directory another user owns is neither
/// admitted nor narrowed. Through the walk's own seam, the engine's uid
/// taken as one that owns nothing here, a standing leaf refuses as
/// `Foreign`, whether the box would narrow it (0755) or the unboxed
/// re-entry keep it (0700), and its mode is as it was; what the walk opens
/// where it has just made a directory is judged too (#1091 ar4), and
/// refuses before any mode is set on it. The words are pinned once.
#[test]
fn a_private_directory_another_user_owns_is_neither_admitted_nor_narrowed() {
    let dir = tempfile::tempdir().unwrap();
    let (anchor, opened) = (dir.path(), &Anchor::open(dir.path()).unwrap());
    let owner = rustix::process::geteuid().as_raw();
    for (name, mode, existing) in [
        ("tmp", 0o755, Existing::Narrow),
        ("home", 0o700, Existing::Keep),
    ] {
        let at = anchor.join(name);
        std::fs::create_dir(&at).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(mode)).unwrap();
        ENGINE_UID.set(Some(owner + 1));
        let refused = private_dir(opened, Path::new(name), existing).unwrap_err();
        let foreign = Unprivate::Foreign {
            path: at.clone(),
            owner,
            engine: owner + 1,
        };
        assert_eq!(unprivate(&refused), Some(&foreign), "{name}");
        assert_eq!(mode_of(&at), mode, "{name}: left as it was found");
    }
    let refused = private_dir(opened, Path::new("fresh"), Existing::Narrow).unwrap_err();
    let fresh = Unprivate::Foreign {
        path: anchor.join("fresh"),
        owner,
        engine: owner + 1,
    };
    assert_eq!(unprivate(&refused), Some(&fresh), "a fresh open is judged");
    ENGINE_UID.set(None);
    let foreign = Unprivate::Foreign {
        path: anchor.join("tmp"),
        owner,
        engine: owner + 1,
    };
    assert_eq!(
        foreign.to_string(),
        format!(
            "hands private directory '{}' is owned by uid {owner}, not by the engine's uid {}; \
             it is left as it was found",
            anchor.join("tmp").display(),
            owner + 1
        )
    );
}

/// #1091 ar3, G5 and G1's stated trust: a parent below the anchor that
/// already stands writable by its group refuses as `Writable`, before the
/// leaf is made in it, and keeps its mode; one at 0700 is entered.
#[test]
fn a_parent_others_may_write_refuses_before_anything_is_made_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let (anchor, parent) = (
        &Anchor::open(dir.path()).unwrap(),
        dir.path().join("scratch"),
    );
    std::fs::create_dir(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o775)).unwrap();
    let refused = private_dir(anchor, Path::new("scratch/tmp"), Existing::Keep).unwrap_err();
    let writable = Unprivate::Writable {
        path: parent.clone(),
        mode: 0o775,
    };
    assert_eq!(unprivate(&refused), Some(&writable));
    assert_eq!(
        (
            mode_of(&parent),
            std::fs::read_dir(&parent).unwrap().count()
        ),
        (0o775, 0)
    );
    assert_eq!(
        writable.to_string(),
        format!(
            "hands private directory parent '{}' is writable by others than its owner (mode \
             775), so another user could replace what stands below it; it is left as it was \
             found",
            parent.display()
        )
    );
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    private_dir(anchor, Path::new("scratch/tmp"), Existing::Keep).unwrap();
}

/// #1091 ar4, A1: the walk's anchor is checked as every component below
/// it is. One the engine owns that group or other may write, at 0777 as
/// `create_dir_all` leaves it under umask 000 or at 0775 under 002, is
/// narrowed to 0755 before anything is made in it, and the narrowing is
/// the anchor's to report, its words pinned here once. One at 0700 is
/// entered as it stands, and an absent one is made at 0700, each with
/// nothing to report.
#[test]
fn an_anchor_others_may_write_is_narrowed_before_anything_is_made_in_it() {
    let dir = tempfile::tempdir().unwrap();
    for wide in [0o777, 0o775] {
        let at = dir.path().join(format!("state-{wide:o}"));
        std::fs::create_dir(&at).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(wide)).unwrap();
        let anchor = Anchor::open(&at).unwrap();
        let narrowed = Narrowed {
            path: at.clone(),
            from: wide,
            to: 0o755,
        };
        assert_eq!(anchor.narrowed(), Some(&narrowed), "{wide:o}");
        let held = (mode_of(&at), std::fs::read_dir(&at).unwrap().count());
        assert_eq!(held, (0o755, 0), "{wide:o}: narrowed, nothing made");
    }
    let state = dir.path().join("state");
    let narrowed = Narrowed {
        path: state.clone(),
        from: 0o775,
        to: 0o755,
    };
    assert_eq!(
        narrowed.to_string(),
        format!(
            "hands: anchor '{}' stood writable by others than its owner (mode 775); its group \
             and other write were removed, leaving 755",
            state.display()
        )
    );
    let owner_only = dir.path().join("owner-only");
    std::fs::create_dir(&owner_only).unwrap();
    std::fs::set_permissions(&owner_only, std::fs::Permissions::from_mode(0o700)).unwrap();
    let anchor = Anchor::open(&owner_only).unwrap();
    assert_eq!((anchor.narrowed(), mode_of(&owner_only)), (None, 0o700));
    let absent = dir.path().join("absent");
    let anchor = Anchor::open(&absent).unwrap();
    assert_eq!((anchor.narrowed(), mode_of(&absent)), (None, 0o700));
}

/// #1091 ar4, A1: an anchor another user owns refuses as `Foreign`,
/// through the walk's own seam, and is left as it was found with nothing
/// made in it, whatever its mode.
#[test]
fn an_anchor_another_user_owns_refuses_and_nothing_is_made_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let owner = rustix::process::geteuid().as_raw();
    for mode in [0o700, 0o777] {
        let at = dir.path().join(format!("state-{mode:o}"));
        std::fs::create_dir(&at).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(mode)).unwrap();
        ENGINE_UID.set(Some(owner + 1));
        let refused = Anchor::open(&at).unwrap_err();
        ENGINE_UID.set(None);
        let foreign = Unprivate::Foreign {
            path: at.clone(),
            owner,
            engine: owner + 1,
        };
        assert_eq!(unprivate(&refused), Some(&foreign), "{mode:o}");
        let held = (mode_of(&at), std::fs::read_dir(&at).unwrap().count());
        assert_eq!(held, (mode, 0), "{mode:o}: left as found");
    }
}

/// #1091 ar4, A2: the last look holds the directory made and checked to
/// the values it was checked against, never to a second look at the same
/// inode. Its mode widened in place refuses as `Widened`; its owner
/// changed in place, through the walk's seam, refuses as `Foreign`; set
/// back to 0700 and the engine's, it is unchanged. The words are pinned
/// once.
#[test]
fn a_private_directory_changed_in_place_refuses_at_the_last_look() {
    let dir = tempfile::tempdir().unwrap();
    let (anchor, below) = (&Anchor::open(dir.path()).unwrap(), Path::new("call/tmp"));
    let held = private_dir(anchor, below, Existing::Narrow).unwrap();
    let path = dir.path().join(below);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let refused = unchanged(anchor, below, held.as_fd()).unwrap_err();
    let widened = Unprivate::Widened {
        path: path.clone(),
        mode: 0o755,
    };
    assert_eq!(unprivate(&refused), Some(&widened));
    assert_eq!(
        widened.to_string(),
        format!(
            "hands private directory '{}' is mode 755 at the last look before its use, not 700",
            path.display()
        )
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let owner = rustix::process::geteuid().as_raw();
    ENGINE_UID.set(Some(owner + 1));
    let refused = unchanged(anchor, below, held.as_fd()).unwrap_err();
    ENGINE_UID.set(None);
    let foreign = Unprivate::Foreign {
        path: dir.path().to_path_buf(),
        owner,
        engine: owner + 1,
    };
    assert_eq!(unprivate(&refused), Some(&foreign), "the anchor first");
    ENGINE_UID.set(Some(owner + 1));
    let leaf = owner_only(&rustix::fs::fstat(&held).unwrap(), &path).unwrap_err();
    ENGINE_UID.set(None);
    let foreign = Unprivate::Foreign {
        path: path.clone(),
        owner,
        engine: owner + 1,
    };
    assert_eq!(
        unprivate(&leaf),
        Some(&foreign),
        "the held leaf's own owner"
    );
    unchanged(anchor, below, held.as_fd()).unwrap();
}

/// #1091 ar4, A2: what the walk opens where it has just made a directory
/// is judged before any mode is set through it. Another directory put in
/// its place between the make and the open (the window [`MADE`] steps
/// into), at 0755, refuses as `Unmade` and keeps its mode and its one
/// file. The words are pinned once.
#[test]
fn an_entry_swapped_between_the_make_and_the_open_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let anchor = &Anchor::open(dir.path()).unwrap();
    MADE.set(Some(Box::new(replaced)));
    let refused = private_dir(anchor, Path::new("tmp"), Existing::Narrow).unwrap_err();
    let path = dir.path().join("tmp");
    let unmade = Unprivate::Unmade {
        path: path.clone(),
        mode: 0o755,
    };
    assert_eq!(unprivate(&refused), Some(&unmade));
    let kept = (mode_of(&path), std::fs::read_dir(&path).unwrap().count());
    assert_eq!(kept, (0o755, 1), "the replacement is left as it was found");
    assert_eq!(
        unmade.to_string(),
        format!(
            "hands private directory '{}' is not the directory just made there: its mode is \
             755, where the make leaves no bit for group or other; it is left as it was found",
            path.display()
        )
    );
}

/// #1091 ar4, A5: the session is made from the ancestor its placement
/// holds open, by the walk, never by name. A link to the worktree put in
/// place of the missing suffix between the proof and the creation (the
/// test's own step, between the two calls) refuses as the kernel says
/// (`ENOTDIR` on Linux, `ELOOP` for `O_NOFOLLOW` elsewhere), and nothing
/// is made through it; the same suffix left missing is made in the proved
/// parent, owner-only.
#[test]
fn a_link_put_in_place_of_a_missing_suffix_after_the_proof_is_not_followed() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let outside = root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    let tmp = outside.join("missing/temp");
    let placement = Placement::temporary(&tmp, &work, unasked).unwrap();
    std::os::unix::fs::symlink(&work, outside.join("missing")).unwrap();
    let SessionError::Io(cause) = Session::placed("test", &placement).unwrap_err() else {
        panic!("not the walk's refusal");
    };
    let refusals = [Errno::NOTDIR, Errno::LOOP].map(|errno| Some(errno.raw_os_error()));
    assert!(refusals.contains(&cause.raw_os_error()), "{cause}");
    assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0, "nothing made");
    std::fs::remove_file(outside.join("missing")).unwrap();
    let session = Session::placed("test", &placement).unwrap();
    assert_eq!(session.path().parent(), Some(tmp.as_path()));
    assert_eq!(mode_of(&outside.join("missing")), 0o700);
    assert_eq!(mode_of(&tmp), 0o700);
}

/// #1091 ar4, A5: a placement, and a session placed by it, are bound to
/// the workdir they proved, by device and inode. Handed another workdir,
/// `proves`, `placed_for`, `run_boxed` and `execute` each refuse as
/// `Elsewhere`; an unplaced session refuses every box call as `Unplaced`.
/// Each refuses before a bubblewrap is looked for. The words are pinned
/// once.
#[test]
fn a_placement_and_its_session_run_no_box_over_another_workdir() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let other = root.join("other");
    std::fs::create_dir(&other).unwrap();
    let placement = Placement::of(&homed(&root), &work, unasked).unwrap();
    let elsewhere = Misplaced::Elsewhere {
        proved: work.clone(),
        workdir: other.clone(),
    };
    assert_eq!(placement.proves(&work), Ok(()));
    assert_eq!(placement.proves(&other), Err(elsewhere.clone()));
    let session = Session::placed("test", &placement).unwrap();
    assert_eq!(session.placed_for(&other), Err(elsewhere.clone()));
    let spec = crate::hands::HandsSpec::default();
    let sealed = crate::hands::Sealed::default();
    let (long, words) = (std::time::Duration::from_secs(1), elsewhere.to_string());
    let boxed = crate::hands::run_boxed(&spec, &other, &placement, &root, &sealed, None, &[]);
    assert_eq!(boxed, Err(words.clone()));
    let called = crate::hands::execute(&spec, &other, &root, &sealed, &session, "true", long);
    assert_eq!(called.err(), Some(words));
    let unplaced = Session::create_under(&root.join("tmp"), "test").unwrap();
    let called = crate::hands::execute(&spec, &work, &root, &sealed, &unplaced, "true", long);
    let refused = Misplaced::Unplaced {
        session: unplaced.path().to_path_buf(),
    };
    assert_eq!(called.err(), Some(refused.to_string()));
    assert_eq!(
        (elsewhere.to_string(), refused.to_string()),
        (
            format!(
                "hands placement was proved for the workdir '{}', not for '{}'; no box runs over \
                 a workdir its session's placement did not prove",
                work.display(),
                other.display()
            ),
            format!(
                "hands session '{}' was made without a placement proof, so no box call runs in it",
                unplaced.path().display()
            )
        )
    );
}

/// #1091 ar7, B2: a placement binds the worktree Git named for its
/// workdir, by device and inode. Once a repository is made around the
/// workdir, Git names another, and `proves` refuses as `Rerooted`; a
/// workdir whose `.git` Git cannot read refuses as `Ungitted`, in Git's
/// words, before anything is made. Both sets of words are pinned once.
#[test]
fn a_placement_binds_the_worktree_git_names_and_refuses_another() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let placement = Placement::of(&homed(&root), &work, unasked).unwrap();
    assert_eq!(placement.proves(&work), Ok(()));
    let git = |args: &[&str], at: &Path| {
        let mut git = std::process::Command::new("git");
        git.args(args).current_dir(at);
        git.env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        assert!(git.output().unwrap().status.success());
    };
    git(&["init", "-q"], &root);
    let rerooted = Misplaced::Rerooted {
        proved: work.clone(),
        worktree: root.clone(),
    };
    assert_eq!(placement.proves(&work), Err(rerooted.clone()));
    std::fs::write(work.join(".git"), "not a gitfile\n").unwrap();
    let other = homed(&root.join("tmp"));
    let refused = Placement::of(&other, &work, unasked).unwrap_err();
    let Misplaced::Ungitted { workdir, detail } = &refused else {
        panic!("not refused as ungitted: {refused}");
    };
    assert_eq!(workdir, &work);
    assert!(
        detail.starts_with("git repository pin refused at ")
            && detail.contains("malformed or unreadable .git gitfile"),
        "{detail}"
    );
    assert!(!other.path().exists(), "nothing is made");
    let words = (rerooted.to_string(), refused.to_string());
    let expected = (
        format!(
            "hands placement was proved against the worktree '{}', but Git now names '{}' for \
             its workdir; no box runs on a placement whose worktree is not its workdir's",
            work.display(),
            root.display()
        ),
        format!(
            "hands workdir '{}' stands in a Git checkout, and Git could not name its worktree: \
             {detail}",
            work.display()
        ),
    );
    assert_eq!(words, expected);
}

/// #1091 ar7, B1; ar10, P3, the placement step: placement judges the
/// ancestor it opened, on that descriptor. The run state's longest existing
/// ancestor, standing outside the worktree, is replaced by a link into the
/// worktree just before its open (the window [`opener::OPENING`] steps
/// into): the open reaches the worktree, and the placement is judged
/// there, so it refuses as unignored, Git asked of the path relative to
/// the worktree, and nothing is made in the worktree. Removal control:
/// judge a resolution of the ancestor taken before its open, and the
/// placement is admitted outside the worktree.
#[cfg(target_os = "linux")]
#[test]
fn an_ancestor_replaced_before_its_open_is_judged_where_the_open_reached() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let mut init = std::process::Command::new("git");
    let init = init.args(["init", "-q"]).current_dir(&work).status();
    assert!(init.unwrap().success());
    let outside = root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    let to = work.clone();
    let linked = move |at: &Path| {
        std::fs::rename(at, at.with_extension("old")).unwrap();
        std::os::unix::fs::symlink(&to, at).unwrap();
    };
    opener::OPENING.set(Some(Box::new(linked)));
    let asked = |_: &Path, rel: &str| Ok::<bool, std::convert::Infallible>(rel != "temp/");
    let refused = Placement::temporary(&outside.join("temp"), &work, asked).unwrap_err();
    let unignored = Misplaced::Unignored {
        root: work.join("temp"),
        workdir: work.clone(),
    };
    assert_eq!(refused, unignored);
    let names = std::fs::read_dir(&work)
        .unwrap()
        .map(|entry| entry.unwrap().file_name());
    assert_eq!(names.collect::<Vec<_>>(), [".git"], "nothing made");
}

/// #1091 ar7, B1: a box call runs in the tree its session holds, and only
/// while the published name is still that tree. Renamed away it refuses as
/// the kernel says; renamed away and replaced by another directory it
/// refuses as `Changed`, through `execute` as well, before any call
/// scratch is made, and the replacement is left as it stands.
#[test]
fn a_session_renamed_or_replaced_before_use_refuses_the_call() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let placement = Placement::of(&homed(&root), &work, unasked).unwrap();
    let session = Session::placed("test", &placement).unwrap();
    let published = session.path().to_path_buf();
    session.anchor().unwrap();
    let moved = published.with_extension("moved");
    std::fs::rename(&published, &moved).unwrap();
    let renamed = session.anchor().unwrap_err();
    assert_eq!(renamed.raw_os_error(), Some(Errno::NOENT.raw_os_error()));
    std::fs::create_dir(&published).unwrap();
    let replaced = session.anchor().unwrap_err();
    let changed = Unprivate::Changed {
        path: published.clone(),
    };
    assert_eq!(unprivate(&replaced), Some(&changed));
    let spec = crate::hands::HandsSpec::default();
    let sealed = crate::hands::Sealed::default();
    let long = std::time::Duration::from_secs(1);
    let called = crate::hands::execute(&spec, &work, &root, &sealed, &session, "true", long);
    assert_eq!(called.err(), Some(format!("hands session: {changed}")));
    assert_eq!(std::fs::read_dir(&published).unwrap().count(), 0);
    assert_eq!(
        std::fs::read_dir(&moved).unwrap().count(),
        1,
        "the lock alone"
    );
}

/// #1091 ar7, B1: a session's end removes its tree relative to its held
/// parent, only while its name is still the tree held. Replaced by another
/// directory holding a file, the replacement is untouched and the refusal
/// is typed, its words pinned once; standing as made, it is removed.
#[test]
fn a_session_replaced_before_its_cleanup_leaves_the_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let session = Session::create_in(tmp.path(), "serve", flock, create_lock).unwrap();
    let published = session.path().to_path_buf();
    std::fs::rename(&published, published.with_extension("moved")).unwrap();
    std::fs::create_dir(&published).unwrap();
    std::fs::write(published.join("kept"), "").unwrap();
    let refused = session.removed().unwrap_err();
    let tree::Unheld::Replaced { path } = &refused else {
        panic!("not refused as replaced: {refused}");
    };
    assert_eq!(path, &published);
    assert!(
        published.join("kept").is_file(),
        "the replacement is untouched"
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "hands: '{}' is not the tree made and held there: something replaced it, and it is \
             left as it stands",
            published.display()
        )
    );
    // A link standing at the name, to the replacement, is one too.
    std::fs::rename(&published, published.with_extension("kept")).unwrap();
    std::os::unix::fs::symlink(published.with_extension("kept"), &published).unwrap();
    let linked = session.removed().unwrap_err();
    assert!(matches!(&linked, tree::Unheld::Replaced { .. }), "{linked}");
    let made = Session::create_in(tmp.path(), "serve", flock, create_lock).unwrap();
    // The tree held, unreadable, refuses in the walk's own words.
    let shut = std::fs::Permissions::from_mode(0o000);
    std::fs::set_permissions(made.path(), shut).unwrap();
    let unreadable = made.removed().unwrap_err();
    std::fs::set_permissions(made.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let tree::Unheld::Tree(TreeError::Io { cause, .. }) = &unreadable else {
        panic!("not the walk's refusal: {unreadable}");
    };
    assert_eq!(cause.raw_os_error(), Some(Errno::ACCESS.raw_os_error()));
    assert!(matches!(made.removed(), Ok(Some(_))));
    assert!(!made.path().exists());
}

/// Where the test below, started again by itself, makes a session as a
/// signal ends it: `before` its making or `during`.
const STOPPED: &str = "BROKKR_TEST_STOPPED_SESSION";

fn stopped(tmp: &Path) {
    fn pause(millis: u64) {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
    let ends = |signal| {
        // Long enough to make a session in, were one made after the end.
        pause(500);
        signal
    };
    let termination = Termination::observed(ends).unwrap();
    let stop = |when: &str| {
        if tmp.ends_with(when) {
            signal_hook::low_level::raise(SIGTERM).unwrap();
            pause(200);
        }
    };
    stop("before");
    let making = || {
        let made = Session::create_in(tmp, "serve", flock, create_lock);
        stop("during");
        made
    };
    let _made = termination.session(making).unwrap();
    pause(60_000);
}

/// #1088: a server's signal leaves no session tree for the next start's
/// reaper, whether it comes while the session is made or just before.
/// Mutation: the session's making not held, or the end's hold given up
/// before the exit.
#[test]
fn a_signal_as_a_session_is_made_leaves_no_tree() {
    if let Some(tmp) = std::env::var_os(STOPPED) {
        return stopped(Path::new(&tmp));
    }
    let root = tempfile::tempdir().unwrap();
    for when in ["before", "during"] {
        let tmp = root.path().join(when);
        std::fs::create_dir(&tmp).unwrap();
        let test = "hands::session::tests::a_signal_as_a_session_is_made_leaves_no_tree";
        let ended = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test])
            .env(STOPPED, &tmp)
            .output()
            .unwrap();
        assert_eq!(ended.status.code(), Some(SIGTERM), "{when}: {ended:?}");
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "{when}");
    }
}
