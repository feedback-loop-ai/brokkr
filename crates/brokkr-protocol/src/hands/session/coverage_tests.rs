//! Exact-coverage unit tests for `hands::session` descriptor error arms
//! (#1091 M2): candidate disappearance, lock open refusals, dry-run kept
//! unreadable locks, `SeatScratch` / `admitted` refusal paths, `Anchor`,
//! `StateKey`, `opener`, `Placement`, and `walk`.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use super::*;

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn unasked(_: &Path, _: &str) -> Result<bool, std::convert::Infallible> {
    Ok(true)
}

#[test]
fn session_candidate_missing_open_refused_and_listing_unreadable_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root_path = dir.path().canonicalize().unwrap();
    let root_fd = rustix::fs::open(&root_path, DESCEND, Mode::empty()).unwrap();
    let dead = Pid::from_raw(i32::try_from(tests::dead_pid()).unwrap()).unwrap();

    // Candidate removed between readdir and openat -> None (session.rs DA 423).
    assert!(candidate(
        root_fd.as_fd(),
        root_path.join("gone"),
        (OsString::from("gone"), dead),
        held::opened,
    )
    .is_none());

    // open_refused covers all three outcomes (session.rs BRDA 783, DA 784).
    assert_eq!(open_refused(Errno::ACCESS, 0o000), Probe::Unreadable(0o000));
    assert_eq!(
        open_refused(Errno::ACCESS, 0o600),
        Probe::Unprobed(Unprobed::Open(Errno::ACCESS))
    );
    assert_eq!(
        open_refused(Errno::MFILE, 0o000),
        Probe::Unprobed(Unprobed::Open(Errno::MFILE))
    );

    // Dry-run listing reports an unreadable lock in `kept` and `into_kept`
    // (M1 reading/list_in + Listing::into_kept), and reap_dead_sessions_under
    // reaps a dead unlocked tree under a dedicated parent (#1200).
    let tmp = root_path.join("tmp");
    std::fs::create_dir(&tmp).unwrap();
    set_mode(&tmp, 0o700);
    let unreadable = tests::unheld(&tmp, "serve", &tests::dead_pid().to_string());
    set_mode(&unreadable.join(LOCK), 0o000);
    let free = tests::unheld(&tmp, "agy", &tests::dead_pid().to_string());

    let listing = list_reapable_under(&tmp);
    assert_eq!(listing.reapable.len(), 1);
    assert_eq!(listing.reapable[0].tree, free);
    let kept: Vec<_> = listing.into_kept().collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].0, unreadable);
    assert!(kept[0].1.to_string().contains("mode 000"), "{}", kept[0].1);

    let reaped = reap_dead_sessions_under(&tmp);
    let removed: Vec<_> = reaped.removed().map(|(p, _)| p.to_path_buf()).collect();
    assert_eq!(removed, [free]);
    set_mode(&unreadable.join(LOCK), 0o600);
}

#[test]
fn admitted_seat_scratch_temporary_shared_and_looked_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let keyed = crate::hands::tests::homed(&root);

    // Missing keyed root -> remove_seat_tree returns Ok(None) (admitted DA 76).
    let absent_tree = keyed.path().join(SEAT_SCRATCH).join("attempt-1");
    assert_eq!(remove_seat_tree(&absent_tree).unwrap(), None);

    // Non-keyed scratch root -> SeatScratch::open refuses Unlaid (admitted DA 103).
    let unlaid = root.join("not-keyed");
    std::fs::create_dir(&unlaid).unwrap();
    let err = SeatScratch::open(&unlaid).unwrap_err();
    assert!(
        err.to_string()
            .contains("is no run state's seat scratch root"),
        "{err}"
    );

    // Path without parent/file_name -> seat_root refuses Unlaid (admitted DA 160).
    let err = remove_seat_tree(Path::new("/")).unwrap_err();
    assert!(
        err.to_string()
            .contains("is no run state's seat scratch root"),
        "{err}"
    );

    // Existing keyed root without scratch dir -> Ok(None) (admitted DA 188).
    keyed.anchor().unwrap();
    assert!(SeatScratch::open(&keyed.path().join(SEAT_SCRATCH))
        .unwrap()
        .is_none());

    // Relative temporary path -> Unadmitted::Unopened(INVAL) (admitted DA 320).
    let err = admitted::temporary(Path::new("relative/tmp")).unwrap_err();
    assert!(
        matches!(
            err,
            Kept::Untrusted(admitted::Unadmitted::Unopened(_, Errno::INVAL))
        ),
        "{err:?}"
    );

    // Absent parent -> temporary returns Ok(None) (admitted BRDA 322, DA 323).
    assert!(admitted::temporary(&root.join("no-such-parent/tmp"))
        .unwrap()
        .is_none());

    // Foreign owner on both non-sticky 0700 and sticky 01700 dirs (admitted BRDA 418, DA 419-422).
    let engine = rustix::process::geteuid().as_raw();
    for mode in [0o700, 0o1700] {
        let sub = root.join(format!("foreign-{mode:o}"));
        std::fs::create_dir(&sub).unwrap();
        set_mode(&sub, mode);
        let fd = rustix::fs::open(&sub, DESCEND, Mode::empty()).unwrap();
        let stat = rustix::fs::fstat(&fd).unwrap();
        ENGINE_UID.set(Some(engine + 1));
        let err = admitted::shared(&stat, &sub).unwrap_err();
        ENGINE_UID.set(None);
        assert_eq!(
            err,
            admitted::Unadmitted::Refused(Unprivate::Foreign {
                path: sub,
                owner: engine,
                engine: engine + 1,
            })
        );
    }

    // Root-owned sticky directory (like /tmp) is admitted by `shared` even when
    // engine != 0 (admitted BRDA 418 owner == 0 true).
    let fd = rustix::fs::open(&root, DESCEND, Mode::empty()).unwrap();
    let mut sticky_root = rustix::fs::fstat(&fd).unwrap();
    sticky_root.st_uid = 0;
    sticky_root.st_mode = (sticky_root.st_mode & !0o7777) | 0o1777;
    ENGINE_UID.set(Some(engine.max(1)));
    let ok = admitted::shared(&sticky_root, Path::new("/tmp"));
    ENGINE_UID.set(None);
    assert_eq!(ok, Ok(()));

    // looked on a regular file -> openat returns ENOTDIR, linked is false
    // -> Unadmitted::Unopened(ENOTDIR) (admitted DA 506 / BRDA 529).
    let file = root.join("plain-file");
    std::fs::write(&file, b"x").unwrap();
    let root_fd = rustix::fs::open(&root, DESCEND, Mode::empty()).unwrap();
    let err =
        admitted::looked(root_fd.as_fd(), OsStr::new("plain-file"), file.clone()).unwrap_err();
    assert_eq!(err, admitted::Unadmitted::Unopened(file, Errno::NOTDIR));
}

#[test]
fn anchor_and_keyed_edge_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    // Anchor::open meeting a symlink on an adopter chain -> Misplaced::Linked (anchor DA 65).
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), repo.join(".brokkr")).unwrap();
    let err = Anchor::open(&repo.join(".brokkr/state")).unwrap_err();
    assert!(
        err.get_ref()
            .and_then(|e| e.downcast_ref::<Misplaced>())
            .is_some_and(|m| matches!(m, Misplaced::Linked { .. })),
        "{err:?}"
    );

    // Anchor::standing on a Reach::Keyed anchor whose keyed dir was removed
    // -> NOENT via ok_or_else (anchor FN 170).
    let keyed = crate::hands::tests::homed(&root);
    let anchor = keyed.anchor().unwrap();
    std::fs::remove_dir(keyed.path()).unwrap();
    let err = anchor.standing().unwrap_err();
    assert_eq!(err.raw_os_error(), Some(Errno::NOENT.raw_os_error()));

    // StateKey::of("") hits std::path::absolute fallback (keyed FN 63) and
    // missing parent/file_name arm (keyed DA 68); StateKey::of("/") hits DA 68.
    let empty_key = StateKey::of(Path::new(""));
    let root_key = StateKey::of(Path::new("/"));
    assert_ne!(empty_key, root_key);
    assert_eq!(empty_key.as_str().len(), 64);
    assert_eq!(root_key.as_str().len(), 64);
}

#[test]
fn opener_chain_looked_now_unlinked_parted_refused_and_resolved() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    // RunState::chain over adopter `.brokkr/state` (between = [".brokkr"]):
    // absent `.brokkr`, present `.brokkr`, symlink `.brokkr`, regular-file `.brokkr`.
    let repo = root.join("adopter");
    std::fs::create_dir(&repo).unwrap();
    let state_path = repo.join(".brokkr/state");
    let rs = opener::RunState::of(&state_path).unwrap();

    // Absent `.brokkr`: chain pushes `.brokkr` into rest (opener DA 112-114)
    // and looked_now returns NOENT (opener FN 137).
    let (_, _, rest) = rs.chain().unwrap();
    assert_eq!(rest, [OsString::from(".brokkr")]);
    let err = rs.looked_now().unwrap_err();
    assert_eq!(err.raw_os_error(), Some(Errno::NOENT.raw_os_error()));

    // Present `.brokkr`: chain descends into `.brokkr` (opener DA 111).
    std::fs::create_dir(repo.join(".brokkr")).unwrap();
    let (_, standing, rest) = rs.chain().unwrap();
    assert_eq!(standing, repo.join(".brokkr"));
    assert!(rest.is_empty());

    // Regular file at `.brokkr`: chain hits refused(_, _, ENOTDIR) -> Misplaced::Unresolved
    // (opener FN 110, DA 322-325) and looked_now maps Misplaced (opener FN 135).
    std::fs::remove_dir(repo.join(".brokkr")).unwrap();
    std::fs::write(repo.join(".brokkr"), b"file").unwrap();
    let err = rs.chain().unwrap_err();
    assert!(matches!(err, Misplaced::Unresolved { .. }), "{err:?}");
    let err = rs.looked_now().unwrap_err();
    assert!(
        err.get_ref()
            .and_then(|e| e.downcast_ref::<Misplaced>())
            .is_some_and(|m| matches!(m, Misplaced::Unresolved { .. })),
        "{err:?}"
    );

    // unlinked_from_root: relative path (FN 155, BRDA 156, DA 157), `..` component (DA 166),
    // absent ancestor (DA 171).
    assert_eq!(
        opener::unlinked_from_root(Path::new("relative/x")).unwrap_err(),
        (PathBuf::from("relative/x"), Errno::INVAL)
    );
    assert_eq!(
        opener::unlinked_from_root(Path::new("/tmp/../foo")).unwrap_err(),
        (PathBuf::from("/tmp/../foo"), Errno::INVAL)
    );
    assert!(opener::unlinked_from_root(&root.join("missing-dir/leaf"))
        .unwrap()
        .is_none());

    // parted: empty path hits std::path::absolute error (opener FN 257);
    // "/" hits Misplaced::Parent (opener DA 259-263, FN 259).
    assert!(matches!(
        opener::RunState::of(Path::new("")),
        Err(Misplaced::Unresolved { .. })
    ));
    assert!(matches!(
        opener::RunState::of(Path::new("/")),
        Err(Misplaced::Parent { .. })
    ));

    // resolved: empty path hits std::path::absolute error (opener FN 352).
    assert!(matches!(
        opener::resolved(Path::new(""), Path::new("")),
        Err(Misplaced::Unresolved { .. })
    ));
}

#[test]
fn placement_temporary_reap_proves_git_init_and_unproved_workdir() {
    let (_dir, root, work) = crate::hands::tests::fixture();

    // Placement::temporary with missing multi-segment suffix `a/b`:
    // 1) `a` absent -> parent returns Ok(None) -> reap returns default (DA 337, 356-359).
    let target = root.join("a/b");
    let placed = Placement::temporary(&target, &work, unasked).unwrap();
    assert_eq!(placed.reap(), Reaped::default());

    // 2) `a` exists, `b` absent -> loop advances through `a` (DA 358), then Ok(None) on `b`.
    std::fs::create_dir(root.join("a")).unwrap();
    assert_eq!(placed.reap(), Reaped::default());

    // 3) `a/b` is a regular file -> descended returns ENOTDIR -> parent returns Err(Unopened)
    //    -> reap returns kept_whole(Untrusted) (DA 338, 360, FN 352).
    std::fs::write(&target, b"not a dir").unwrap();
    let reaped = placed.reap();
    assert_eq!(
        reaped.kept,
        [(
            target.clone(),
            Kept::Untrusted(admitted::Unadmitted::Unopened(target, Errno::NOTDIR))
        )]
    );

    // Placement::proves when workdir stays same inode but becomes a git repo:
    // object == proved.object is true while named == *gitted is false (BRDA 386).
    let plain_work = root.join("plain-work");
    std::fs::create_dir(&plain_work).unwrap();
    let keyed = crate::hands::tests::homed(&root);
    let placed = Placement::of(&keyed, &plain_work, unasked).unwrap();
    assert!(placed.proves(&plain_work).is_ok());
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&plain_work)
        .status()
        .unwrap();
    assert!(init.success());
    assert!(matches!(
        placed.proves(&plain_work),
        Err(Misplaced::Rerooted { .. })
    ));

    // Nonexistent workdir -> Proved::of hits `unproved` closure (FN 457/458).
    let missing = root.join("does-not-exist");
    assert!(matches!(
        Placement::of(&keyed, &missing, unasked),
        Err(Misplaced::Unresolved { .. })
    ));
}

#[test]
fn walk_unchanged_refuses_widened_parent_and_made_fresh_runs_walked_hook() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let base = root.join("base");
    std::fs::create_dir(&base).unwrap();
    set_mode(&base, 0o700);
    let anchor = Anchor::open(&base).unwrap();

    // Create `sub/leaf`, then widen `sub` to 0777 so `unchanged` fails at
    // `stood(..., Part::Parent)?` (walk.rs DA 151).
    let leaf = private_dir(&anchor, Path::new("sub/leaf"), Existing::Narrow).unwrap();
    set_mode(&base.join("sub"), 0o777);
    let err = unchanged(&anchor, Path::new("sub/leaf"), leaf.as_fd()).unwrap_err();
    set_mode(&base.join("sub"), 0o700);
    assert!(
        err.get_ref()
            .and_then(|e| e.downcast_ref::<Unprivate>())
            .is_some_and(|u| matches!(u, Unprivate::Writable { .. })),
        "{err:?}"
    );

    // Exercise `WALKED` seam inside `walk::made_fresh` (walk.rs BRDA 360, DA 361).
    let seen = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = std::rc::Rc::clone(&seen);
    WALKED.set(Some(Box::new(move |_| flag.set(true))));
    let fresh_path = base.join("fresh-leaf");
    let (made, res) = walk::made_fresh(anchor.as_fd(), OsStr::new("fresh-leaf"), &fresh_path);
    assert!(matches!(made, walk::Made::Opened(_)));
    assert!(res.is_ok());
    assert!(seen.get(), "WALKED seam did not fire in made_fresh");
}

const SESSION_EXHAUST_ENV: &str = "BROKKR_SESSION_EXHAUST_ROLE";

#[test]
#[ignore = "played by session_fd_exhaustion_reaches_try_clone_and_root_open"]
fn session_exhaust_role() {
    if std::env::var_os(SESSION_EXHAUST_ENV).is_none() {
        return;
    }
    let (_dir, root, work) = crate::hands::tests::fixture();
    let target = root.join("temp-reap");
    std::fs::create_dir(&target).unwrap();
    let placed = Placement::temporary(&target, &work, unasked).unwrap();

    let mut held = Vec::new();
    loop {
        match rustix::fs::open("/dev/null", OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty()) {
            Ok(fd) => held.push(fd),
            Err(Errno::MFILE) => break,
            Err(other) => panic!("unexpected errno exhausting fds: {other:?}"),
        }
    }
    // Placement::reap -> parent() -> self.held.try_clone() fails with EMFILE
    // (placement.rs FN 353, 354) and unlinked_from_root open("/") fails with EMFILE
    // (opener.rs FN 161).
    let reaped = placed.reap();
    let open_root = opener::unlinked_from_root(&target);
    drop(held);

    assert_eq!(
        reaped.kept,
        [(
            target.clone(),
            Kept::Untrusted(admitted::Unadmitted::Unopened(target, Errno::MFILE))
        )]
    );
    assert_eq!(open_root.unwrap_err(), (PathBuf::from("/"), Errno::MFILE));
}

#[test]
fn session_fd_exhaustion_reaches_try_clone_and_root_open() {
    let exe = std::env::current_exe().unwrap();
    let role = "hands::session::coverage_tests::session_exhaust_role";
    let child = Command::new(exe)
        .args(["--exact", role, "--ignored"])
        .env(SESSION_EXHAUST_ENV, "1")
        .output()
        .unwrap();
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(
        child.status.success() && combined.contains("1 passed"),
        "{combined}"
    );
}
