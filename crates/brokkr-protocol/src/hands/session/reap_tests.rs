//! #1091 ar11: no reap touches a tree before its chain is admitted (R2).

use std::os::unix::fs::PermissionsExt;

use super::*;

/// The mode bits `path` stands at, without following it.
fn mode_of(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777
}

/// `path` set to `mode`.
fn moded(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A run state's root under a HOME of the test's own in `root`, as a
/// placed session leaves it, every link of its chain the engine's at 0700,
/// holding a dead owner's free tree in its session root, whose own root is
/// 0500: the root, the tree, and the placement a start over `work` holds,
/// which made the root by the protected walk (#1091 ar14, W2).
fn chain(root: &Path, work: &Path) -> (PathBuf, PathBuf, Placement) {
    let outside = |_: &Path, _: &str| -> Result<bool, std::convert::Infallible> {
        unreachable!("a run state outside the worktree asks Git nothing")
    };
    let keyed = crate::hands::tests::homed(root);
    let placement = Placement::of(&keyed, work, outside).unwrap();
    let state = keyed.path();
    for made in [&state.join(SESSIONS), &state.join(SEAT_SCRATCH)] {
        std::fs::create_dir_all(made).unwrap();
        moded(made, 0o700);
    }
    let dead = tests::dead_pid().to_string();
    let tree = tests::unheld(&state.join(SESSIONS), "serve", &dead);
    moded(&tree, 0o500);
    (state, tree, placement)
}

/// What makes a run state's chain one the reap refuses, given the state.
type Refuse = fn(&Path);

/// The one kept line a reap refused at its chain says, `why` the refusal.
fn unadmitted(state: &Path, why: &str) -> Vec<(PathBuf, String)> {
    let kept = format!("its run state is not admitted, so nothing in it is reaped: {why}");
    vec![(state.join(SESSIONS), kept)]
}

/// #1091 ar11, R2: a start's reap admits the run state's chain, owner and
/// mode, by the descriptors it holds, before anything in it is touched. A
/// run state another user owns, one group may write, a session root or a
/// seat scratch root that is not exactly 0700, and a run state with no
/// seat scratch root: each keeps its dead owner's free tree, and that
/// tree's 0500 and its session root's mode, and says why. The same chain
/// at 0700 is reaped. Removal control: reap before admitting again (the
/// judgement in `admitted::entered` skipped, the root listed as soon as it
/// opens), and every refused chain's tree is removed.
#[test]
fn a_reap_touches_no_tree_before_its_chain_is_admitted() {
    let engine = rustix::process::geteuid().as_raw();
    let refusals: [(&str, Refuse); 5] = [
        ("foreign", |_| {
            ENGINE_UID.set(Some(rustix::process::geteuid().as_raw() + 1))
        }),
        ("writable", |state| moded(state, 0o770)),
        ("widened", |state| moded(&state.join(SESSIONS), 0o755)),
        ("scratch widened", |state| {
            moded(&state.join(SEAT_SCRATCH), 0o711)
        }),
        ("no scratch", |state| {
            std::fs::remove_dir(state.join(SEAT_SCRATCH)).unwrap()
        }),
    ];
    for (case, refuse) in refusals {
        let (_dir, root, work) = crate::hands::tests::fixture();
        let (state, tree, placement) = chain(&root, &work);
        refuse(&state);
        let sessions = mode_of(&state.join(SESSIONS));
        let reaped = placement.reap();
        ENGINE_UID.set(None);
        let why = match case {
            "foreign" => Unprivate::Foreign {
                path: state.clone(),
                owner: engine,
                engine: engine + 1,
            }
            .to_string(),
            "writable" => Unprivate::Writable {
                path: state.clone(),
                mode: 0o770,
            }
            .to_string(),
            "widened" => Unprivate::Widened {
                path: state.join(SESSIONS),
                mode: 0o755,
            }
            .to_string(),
            "scratch widened" => Unprivate::Widened {
                path: state.join(SEAT_SCRATCH),
                mode: 0o711,
            }
            .to_string(),
            _ => format!(
                "{}: {}",
                state.join(SEAT_SCRATCH).display(),
                said(Errno::NOENT)
            ),
        };
        let kept: Vec<(PathBuf, String)> = (reaped.kept())
            .map(|(tree, why)| (tree.to_path_buf(), why))
            .collect();
        assert_eq!(reaped.removed().count(), 0, "{case}: {reaped}");
        assert_eq!(kept, unadmitted(&state, &why), "{case}");
        assert!(tree.is_dir(), "{case}: the tree stands");
        assert_eq!(mode_of(&tree), 0o500, "{case}: and keeps its mode");
        assert_eq!(mode_of(&state.join(SESSIONS)), sessions, "{case}");
    }
    let (_dir, root, work) = crate::hands::tests::fixture();
    let (_, tree, placement) = chain(&root, &work);
    assert_eq!(placement.reap().removed().count(), 1);
    assert!(!tree.exists(), "an admitted chain's dead tree is reaped");
}

/// That a reaping and a listing of the root `root` each refused it whole
/// with `why`: the reap removed nothing and kept the root alone, saying
/// `why`, and the listing listed the root alone, its count `why`.
fn kept_whole((reaped, listed): (&Reaped, Listing), root: &Path, why: Kept) {
    let kept: Vec<_> = (reaped.kept())
        .map(|(at, why)| (at.to_path_buf(), why))
        .collect();
    assert_eq!(reaped.removed().count(), 0, "{reaped}");
    assert_eq!(kept, [(root.to_path_buf(), why.to_string())]);
    listed_whole(listed, root, why);
}

/// That a listing listed the root `root` alone, its count `why`.
fn listed_whole(listed: Listing, root: &Path, why: Kept) {
    assert_eq!(listed.kept().count(), 0);
    let refused = TreeError::Io {
        path: root.to_path_buf(),
        cause: std::io::Error::other(why),
    };
    let listed: Vec<_> = (listed.reapable.into_iter())
        .map(|found| (found.tree, found.count))
        .collect();
    assert_eq!(listed, [(root.to_path_buf(), Err(refused))]);
}

/// The ignored test `role` of this module played in a child of the test
/// binary, `env` naming `at` for it: it ran, and passed.
fn played(role: &str, env: &str, at: &Path) {
    let exact = format!("hands::session::reap_tests::{role}");
    let played = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &exact, "--ignored"])
        .env(env, at)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&played.stdout);
    let stderr = String::from_utf8_lossy(&played.stderr);
    assert!(played.status.success(), "{out}{stderr}");
    assert!(out.contains("1 passed"), "{out}");
}

/// What makes a temporary directory at `up/tmp` one the reap refuses.
type Untrust = fn(&Path, &Path);

/// #1091 ar12, H3: the engine's temporary directory is admitted by the
/// descriptors the reap holds before anything in it is touched. One whose
/// parent another user owns, one whose parent group may write, one whose
/// parent the engine owns sticky and world-writable (#1091 ar14, M4: only
/// a sticky parent root owns is admitted; removal control: accept any
/// sticky parent again, `shared` for the parent, and it is reaped), one other
/// may write that is not sticky, and a link at its own name: each keeps
/// its dead owner's free tree and that tree's mode, and says why, and the
/// listing lists the directory with that refusal and no tree. A sticky one
/// other may write is reaped. Removal control: open the temporary directory as named,
/// following a link, and judge nothing (`admitted::temporary` listing it
/// at once), and every refused directory's tree is removed.
#[test]
fn a_temporary_directory_is_admitted_before_anything_in_it_is_reaped() {
    let engine = rustix::process::geteuid().as_raw();
    let refusals: [(&str, Untrust); 5] = [
        ("foreign", |_, _| {
            ENGINE_UID.set(Some(rustix::process::geteuid().as_raw() + 1))
        }),
        ("writable parent", |up, _| moded(up, 0o770)),
        // #1091 ar14, M4: sticky, but the engine's, not root's.
        ("sticky parent", |up, _| moded(up, 0o1777)),
        ("writable", |_, tmp| moded(tmp, 0o777)),
        ("linked", |up, tmp| {
            std::fs::rename(tmp, up.join("real")).unwrap();
            std::os::unix::fs::symlink(up.join("real"), tmp).unwrap();
        }),
    ];
    let dead = tests::dead_pid().to_string();
    for (case, untrust) in refusals {
        let dir = tempfile::tempdir().unwrap();
        let (up, tmp) = (dir.path().join("up"), dir.path().join("up/tmp"));
        std::fs::create_dir_all(&tmp).unwrap();
        let tree = tests::unheld(&tmp, "serve", &dead);
        moded(&tree, 0o500);
        untrust(&up, &tmp);
        let (reaped, listed) = (
            reap_dead_sessions_in(&tmp, flock),
            list_reapable_in(&tmp, flock),
        );
        ENGINE_UID.set(None);
        let why = match case {
            "foreign" => admitted::Unadmitted::Refused(Unprivate::Foreign {
                path: up.clone(),
                owner: engine,
                engine: engine + 1,
            }),
            "writable parent" => admitted::Unadmitted::Refused(Unprivate::Writable {
                path: up.clone(),
                mode: 0o770,
            }),
            "sticky parent" => admitted::Unadmitted::Refused(Unprivate::Writable {
                path: up.clone(),
                mode: 0o1777,
            }),
            "writable" => admitted::Unadmitted::Refused(Unprivate::Writable {
                path: tmp.clone(),
                mode: 0o777,
            }),
            // A link at the temporary directory's own name: `Linked` on
            // every host (#1091 ar14, M5).
            _ => admitted::Unadmitted::Misplaced(Misplaced::Linked {
                state: up.clone(),
                at: tmp.clone(),
            }),
        };
        kept_whole((&reaped, listed), &tmp, Kept::Untrusted(why));
        let tree = up
            .join(if case == "linked" { "real" } else { "tmp" })
            .join(tree.file_name().unwrap());
        assert_eq!(
            mode_of(&tree),
            0o500,
            "{case}: the tree stands, and keeps its mode"
        );
        moded(&up, 0o700);
    }
    let dir = tempfile::tempdir().unwrap();
    let tree = tests::unheld(dir.path(), "serve", &dead);
    moded(dir.path(), 0o1777);
    assert_eq!(
        reap_dead_sessions_in(dir.path(), flock).removed().count(),
        1
    );
    assert!(
        !tree.exists(),
        "a sticky temporary directory's dead tree is reaped"
    );
    moded(dir.path(), 0o700);
}

/// #1091 ar15, H1: a temporary directory at an old layout position, a
/// library's `.forge/hands` or an adopter's `.brokkr/state/scratch` whose
/// chain is the engine's at 0700, is never reaped or counted: the reap and
/// the listing each keep it whole as `Legacy`, and its dead owner's free
/// tree stands. Removal control: admit a layout position again (`laid_out`
/// answering `Ok`), and the reap removes the tree.
#[test]
fn a_temporary_directory_at_or_below_an_old_layout_position_is_never_reaped() {
    let dead = tests::dead_pid().to_string();
    for laid in [".forge/hands", ".brokkr/state/scratch"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(laid);
        for tmp in [root.clone(), root.join("nested/tmp")] {
            std::fs::create_dir_all(&tmp).unwrap();
            for at in tmp.ancestors().take_while(|at| *at != dir.path()) {
                moded(at, 0o700);
            }
            let tree = tests::unheld(&tmp, "serve", &dead);
            let reaped = reap_dead_sessions_in(&tmp, flock);
            let listed = list_reapable_in(&tmp, flock);
            let why = Kept::Unadmitted(admitted::Unadmitted::Legacy(root.clone()));
            assert_eq!(reaped.kept, [(tmp.clone(), why)]);
            assert_eq!(reaped.removed().count(), 0);
            listed_whole(
                listed,
                &tmp,
                Kept::Unadmitted(admitted::Unadmitted::Legacy(root.clone())),
            );
            assert!(tree.is_dir(), "{laid}: the tree stands");
        }
    }
}

/// #1091 ar13, O1: no reap or dry run reaches a session root through a link
/// at a parent component. A run state's session root, its chain the
/// engine's at 0700 and holding a dead owner's free tree at 0500, named as
/// the temporary directory through a link at its parent: the temporary
/// directory's reap and listing each refuse at that link. The tree and its
/// modes stand, and the listing does not name it. Removal control: open
/// the directory above as named again, following a link (admitted.rs's
/// old `above`), and the reap removes the tree.
#[test]
fn a_link_at_a_parent_component_refuses_the_reap_and_its_dry_run() {
    let (_dir, root, _work) = crate::hands::tests::fixture();
    let real = root.join("real");
    let state = real.join("state");
    for made in [
        &real,
        &state,
        &state.join(SESSIONS),
        &state.join(SEAT_SCRATCH),
    ] {
        std::fs::create_dir_all(made).unwrap();
        moded(made, 0o700);
    }
    let tree = tests::unheld(
        &state.join(SESSIONS),
        "serve",
        &tests::dead_pid().to_string(),
    );
    moded(&tree, 0o500);
    std::os::unix::fs::symlink("real/state", root.join("up")).unwrap();
    let tmp = root.join("up").join(SESSIONS);
    // A link at the ambient TMPDIR's parent is `Linked` (#1091 ar14, M5).
    let at = admitted::Unadmitted::Misplaced(Misplaced::Linked {
        state: root.clone(),
        at: root.join("up"),
    });
    let refused = (
        reap_dead_sessions_in(&tmp, flock),
        list_reapable_in(&tmp, flock),
    );
    kept_whole((&refused.0, refused.1), &tmp, Kept::Untrusted(at));
    assert_eq!(mode_of(&tree), 0o500, "the tree stands, and keeps its mode");
    assert_eq!(mode_of(&state.join(SESSIONS)), 0o700);
    moded(&tree, 0o700);
}

/// #1091 ar13, M2: the default Linux temporary directory is admitted for
/// ambient cleanup. Its parent, the real `/`, is root's and not sticky,
/// and no one else may write it: the dry run with `TMPDIR` at the real
/// `/tmp` lists no refusal of `/tmp` itself. A writable parent stays
/// refused (`a_temporary_directory_is_admitted_before_anything_in_it_is_reaped`).
/// Removal control: judge the parent by `shared` alone again, and `/tmp`
/// is listed refused as `/`'s Foreign owner.
#[cfg(target_os = "linux")]
#[test]
fn the_default_temporary_directory_is_admitted_below_a_root_owned_parent() {
    let tmp = Path::new("/tmp");
    let refused: Vec<_> = (list_reapable_under(tmp).reapable.into_iter())
        .filter(|listed| listed.tree == tmp)
        .collect();
    assert_eq!(refused, []);
}

/// `/var` as macOS ships it (#1504): a link in `/`, root's, in a `/` that is
/// root's at 0755, reading `private/var`.
fn system_var() -> opener::Met<'static> {
    opener::Met {
        holder: Path::new("/"),
        owner: 0,
        holder_owner: 0,
        holder_mode: 0o755,
        target: b"private/var",
        name: OsStr::new("var"),
    }
}

/// #1504: macOS's three system links are each admitted as that host ships
/// them, in a `/` only its owner may write.
#[test]
fn each_macos_system_link_in_a_root_owned_root_is_admitted() {
    for (name, target) in [
        ("var", "private/var"),
        ("tmp", "private/tmp"),
        ("etc", "private/etc"),
    ] {
        for holder_mode in [0o755, 0o555] {
            let met = opener::Met {
                name: OsStr::new(name),
                target: target.as_bytes(),
                holder_mode,
                ..system_var()
            };
            assert!(opener::system_link(&met), "{met:?}");
        }
    }
}

/// #1504, where it stands: a link of the same shape anywhere but directly in
/// `/` is no system link. Removal control: drop the holder's condition.
#[test]
fn a_link_that_does_not_stand_directly_in_root_is_no_system_link() {
    for holder in ["/private", "/Users/someone", "/private/var/folders", ""] {
        let met = opener::Met {
            holder: Path::new(holder),
            ..system_var()
        };
        assert!(!opener::system_link(&met), "{met:?}");
    }
}

/// #1504, its owner: a link another uid owns is no system link. Removal
/// control: drop the link's owner condition.
#[test]
fn a_link_root_does_not_own_is_no_system_link() {
    for owner in [1, 501] {
        let met = opener::Met {
            owner,
            ..system_var()
        };
        assert!(!opener::system_link(&met), "{met:?}");
    }
}

/// #1504, `/`'s owner: a link in a directory another uid owns is no system
/// link. Removal control: drop the holder's owner condition.
#[test]
fn a_link_in_a_root_that_root_does_not_own_is_no_system_link() {
    for holder_owner in [1, 501] {
        let met = opener::Met {
            holder_owner,
            ..system_var()
        };
        assert!(!opener::system_link(&met), "{met:?}");
    }
}

/// #1504, `/`'s mode: a link in a directory group or other may write is no
/// system link, sticky or not. Removal control: drop the holder's mode
/// condition, or either bit of it.
#[test]
fn a_link_in_a_root_group_or_other_may_write_is_no_system_link() {
    for holder_mode in [0o775, 0o757, 0o1777] {
        let met = opener::Met {
            holder_mode,
            ..system_var()
        };
        assert!(!opener::system_link(&met), "{met:?}");
    }
}

/// #1504, its target: only `private/` and the link's own name, byte for
/// byte, is a system link's. Removal control: drop the target's condition.
#[test]
fn a_link_reading_anything_but_private_and_its_own_name_is_no_system_link() {
    let targets: [&[u8]; 9] = [
        b"/private/var",
        b"private/tmp",
        b"private/var/",
        b"private//var",
        b"./private/var",
        b"private/var/folders",
        b"private",
        b"var",
        b"",
    ];
    for target in targets {
        let met = opener::Met {
            target,
            ..system_var()
        };
        assert!(!opener::system_link(&met), "{met:?}");
    }
    let renamed = opener::Met {
        name: OsStr::new("etc"),
        ..system_var()
    };
    assert!(!opener::system_link(&renamed), "{renamed:?}");
}

/// #1504: a temporary directory macOS names through `/var`, as a user's own
/// is, is admitted: its dead owner's free tree is listed, and reaped, each
/// under the name the directory was given. Removal control: drop the walk's
/// macOS step (`opener::passed`), and both refuse it as a link at `/var`.
#[cfg(target_os = "macos")]
#[test]
fn a_temporary_directory_named_through_var_is_admitted_and_reaped() {
    let dir = tempfile::tempdir().unwrap();
    let tmp = dir.path();
    assert!(tmp.starts_with("/var/folders"), "{}", tmp.display());
    let tree = tests::unheld(tmp, "serve", &tests::dead_pid().to_string());
    let listed = list_reapable_in(tmp, flock);
    assert_eq!(listed.kept().count(), 0);
    let found: Vec<_> = (listed.reapable.into_iter())
        .map(|found| found.tree)
        .collect();
    assert_eq!(found, std::slice::from_ref(&tree));
    let reaped = reap_dead_sessions_in(tmp, flock);
    let removed: Vec<_> = reaped.removed().map(|(at, _)| at).collect();
    assert_eq!(removed, [tree.as_path()], "{reaped}");
    assert_eq!(reaped.kept().count(), 0, "{reaped}");
    assert!(!tree.exists());
}

/// #1504: only the system's own link passes. A link a user makes below it
/// still refuses the reap and its dry run at that link, named through
/// `/var` as the directory was, and the tree beyond it stands.
#[cfg(target_os = "macos")]
#[test]
fn a_users_link_below_var_still_refuses_at_that_link() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(root.starts_with("/var/folders"), "{}", root.display());
    let real = root.join("real/tmp");
    std::fs::create_dir_all(&real).unwrap();
    let tree = tests::unheld(&real, "serve", &tests::dead_pid().to_string());
    std::os::unix::fs::symlink("real", root.join("up")).unwrap();
    let tmp = root.join("up/tmp");
    let refused = (
        reap_dead_sessions_in(&tmp, flock),
        list_reapable_in(&tmp, flock),
    );
    let at = admitted::Unadmitted::Misplaced(Misplaced::Linked {
        state: root.to_path_buf(),
        at: root.join("up"),
    });
    kept_whole((&refused.0, refused.1), &tmp, Kept::Untrusted(at));
    assert!(tree.is_dir(), "the tree stands");
}

/// A start whose run state stands without a session root, or not at all,
/// reaps nothing and says nothing.
#[test]
fn a_run_state_with_no_session_root_reaps_nothing() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let (state, tree, placement) = chain(&root, &work);
    moded(&tree, 0o700);
    std::fs::remove_dir_all(state.join(SESSIONS)).unwrap();
    assert_eq!(placement.reap(), Reaped::default());
    std::fs::remove_dir_all(&state).unwrap();
    assert_eq!(placement.reap(), Reaped::default());
}

/// The env a parent test sets on this re-executed binary, naming the
/// directory whose backlog its child reaps under a low descriptor limit.
const BACKLOG_ROLE: &str = "BROKKR_HANDS_TEST_BACKLOG";

/// The descriptor limit the child reaps under.
const LIMIT: u64 = 24;

/// The backlog it reaps: more dead trees than the limit has descriptors.
const BACKLOG: usize = 40;

/// Played in a child of the test binary, which keeps its lowered
/// descriptor limit away from parallel tests: the backlog the parent
/// planted, reaped in one pass under [`LIMIT`] descriptors.
#[test]
#[ignore = "played only when a parent test re-executes this binary"]
fn backlog_role() {
    let Some(tmp) = std::env::var_os(BACKLOG_ROLE) else {
        return;
    };
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    limit.rlim_cur = limit.rlim_cur.min(LIMIT as libc::rlim_t);
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);
    let reaped = reap_dead_sessions_in(Path::new(&tmp), flock);
    assert_eq!(
        (reaped.removed().count(), reaped.kept().count()),
        (BACKLOG, 0),
        "{reaped}"
    );
}

/// #1091 ar11, R3: the reap holds one tree's descriptor at a time, so a
/// backlog of more dead owners' free trees than the process has
/// descriptors is reaped whole in one pass. Removal control: open every
/// candidate before probing any again (`candidates` collecting its opened
/// trees), and the child's reap leaves trees behind.
#[test]
fn a_backlog_is_reaped_in_one_pass_under_a_fixed_descriptor_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let dead = tests::dead_pid().to_string();
    for _ in 0..BACKLOG {
        tests::unheld(tmp.path(), "serve", &dead);
    }
    let played = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "hands::session::reap_tests::backlog_role",
            "--ignored",
        ])
        .env(BACKLOG_ROLE, tmp.path())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&played.stdout);
    assert!(
        played.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&played.stderr)
    );
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0, "{said}");
}

/// The env a parent test sets on this re-executed binary, naming the
/// temporary directory its child reaps and lists short of descriptors.
const LISTING_ROLE: &str = "BROKKR_HANDS_TEST_LISTING";

/// Played in a child of the test binary, which keeps its want of
/// descriptors away from parallel tests: the planted dead owner's free
/// tree, listed and then reaped with every descriptor the process may hold
/// taken at the root's listing (the `LISTING` step), on `/dev/null`. Each
/// says the root cannot be listed, typed, and the tree stands.
#[test]
#[ignore = "played only when a parent test re-executes this binary"]
fn listing_role() {
    let Some(tmp) = std::env::var_os(LISTING_ROLE).map(PathBuf::from) else {
        return;
    };
    let tree = std::fs::read_dir(&tmp).unwrap().next().unwrap().unwrap();
    let held = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let exhaust = |held: std::rc::Rc<std::cell::RefCell<Vec<OwnedFd>>>| -> Step {
        Box::new(move |_| loop {
            let flags = OFlags::RDONLY | OFlags::CLOEXEC;
            match rustix::fs::open("/dev/null", flags, Mode::empty()) {
                Ok(fd) => held.borrow_mut().push(fd),
                Err(errno) => break assert_eq!(errno, Errno::MFILE),
            }
        })
    };
    LISTING.set(Some(exhaust(held.clone())));
    let listed = list_reapable_in(&tmp, flock);
    held.borrow_mut().clear();
    LISTING.set(Some(exhaust(held.clone())));
    let reaped = reap_dead_sessions_in(&tmp, flock);
    held.borrow_mut().clear();
    kept_whole((&reaped, listed), &tmp, Kept::Unlisted(Errno::MFILE));
    assert!(tree.path().is_dir(), "the tree stands");
}

/// #1091 ar12, M2: a root listing failure is typed, for the reap and the
/// dry run, never absence or an empty result. In a child, a dead owner's
/// free tree's root is listed and reaped with every descriptor taken at
/// the root's listing: both say "it cannot be listed: Too many open files"
/// of the root, and the tree stands. Removal control: read the root's
/// listing as empty again (`candidates` flattening `Dir::read_from` and
/// its entries), and the child's listing and reap say nothing.
#[test]
fn a_root_listing_failure_is_said_by_the_reap_and_the_dry_run() {
    let tmp = tempfile::tempdir().unwrap();
    tests::unheld(tmp.path(), "serve", &tests::dead_pid().to_string());
    played("listing_role", LISTING_ROLE, tmp.path());
    assert_eq!(
        Kept::Unlisted(Errno::MFILE).to_string(),
        format!("it cannot be listed: {}", said(Errno::MFILE))
    );
}

/// The env a parent test sets on this re-executed binary, naming the
/// directory its child places a run state in and reaps short of descriptors.
const CLONING_ROLE: &str = "BROKKR_HANDS_TEST_CLONING";

/// Played in a child of the test binary, which keeps its want of
/// descriptors away from parallel tests: a placement over the run state
/// [`chain`] makes, with a dead owner's free tree, reaped with every
/// descriptor the process may hold taken first, on `/dev/null`. The reap
/// keeps the session root whole, typed as its session root unopened; the
/// tree stands.
#[test]
#[ignore = "played only when a parent test re-executes this binary"]
fn cloning_role() {
    let Some(root) = std::env::var_os(CLONING_ROLE).map(PathBuf::from) else {
        return;
    };
    let work = root.join("work");
    let (state, tree, placement) = chain(&root, &work);
    let mut held = Vec::new();
    let exhausted = loop {
        let flags = OFlags::RDONLY | OFlags::CLOEXEC;
        match rustix::fs::open("/dev/null", flags, Mode::empty()) {
            Ok(fd) => held.push(fd),
            Err(errno) => break errno,
        }
    };
    let reaped = placement.reap();
    held.clear();
    assert_eq!(exhausted, Errno::MFILE);
    // The root is held: the reap's first open is its session root's.
    let unopened = admitted::Unadmitted::Unopened(state.join(SESSIONS), Errno::MFILE);
    assert_eq!(
        reaped,
        admitted::kept_whole(&state.join(SESSIONS), Kept::Unadmitted(unopened))
    );
    assert!(tree.is_dir(), "the tree stands");
}

/// #1091 ar13, M4: `Placement::reap`'s failure to reach its held parent is
/// typed, never read as absence. In a child, every descriptor taken before
/// a start's reap: its first step, cloning the held ancestor, meets EMFILE,
/// and the reap keeps the session root whole saying so; the dead owner's
/// free tree stands. Removal control: map the clone's failure to an empty reap again
/// (`Placement::parent`'s `try_clone().ok()?`), and the child's reap says
/// nothing.
#[test]
fn a_reap_that_cannot_reach_its_held_parent_says_so() {
    let (_dir, root, _work) = crate::hands::tests::fixture();
    played("cloning_role", CLONING_ROLE, &root);
}

/// #1091 ar11, R3: a tree the reap cannot open is never dropped. An entry
/// with a session's name that is no directory is kept and said by the
/// reap, and listed with its refusal by the listing. Removal control: drop
/// an unopened tree again (`candidate` answering `None` for it), and the
/// reap says nothing of it.
#[test]
fn a_tree_the_reap_cannot_open_is_kept_and_said() {
    let tmp = tempfile::tempdir().unwrap();
    let dead = tests::dead_pid().to_string();
    let entry = tests::unheld(tmp.path(), "serve", &dead);
    std::fs::remove_dir_all(&entry).unwrap();
    std::fs::write(&entry, "no directory").unwrap();
    let why = format!("it cannot be opened to be probed: {}", said(Errno::NOTDIR));
    let reaped = reap_dead_sessions_in(tmp.path(), flock);
    assert_eq!(reaped.kept().collect::<Vec<_>>(), [(entry.as_path(), why)]);
    let listed = list_reapable_in(tmp.path(), flock).reapable;
    let refused = TreeError::Io {
        path: entry.clone(),
        cause: said(Errno::NOTDIR),
    };
    assert_eq!(
        listed,
        [Listed {
            tree: entry,
            count: Err(refused)
        }]
    );
}

thread_local! {
    /// The lock descriptions [`inherited`] took, each held by a duplicate
    /// as a child forked meanwhile holds it until its exec.
    static INHERITED: std::cell::RefCell<Vec<OwnedFd>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The reap's lock, its description duplicated once it is taken, as a
/// child that another thread forks between the lock and its close
/// inherits it.
fn inherited(fd: BorrowedFd<'_>) -> Result<(), Errno> {
    flock(fd)?;
    let held = rustix::io::dup(fd)?;
    INHERITED.with_borrow_mut(|inherited| inherited.push(held));
    Ok(())
}

/// A probe releases the free lock it took, so a child forked while it
/// held the lock, still holding its description, never makes the next
/// probe read a dead owner's free tree held: listed, then reaped whole.
/// Removal control: leave the release to the close (`lock_is_free`
/// answering `lock(fd)` alone), and the reap reads the tree held and
/// removes nothing.
#[test]
fn a_probes_lock_is_released_though_a_forked_child_holds_its_description() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = tests::unheld(tmp.path(), "serve", &tests::dead_pid().to_string());
    let listed = list_reapable_in(tmp.path(), inherited).reapable;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].tree, tree);
    let reaped = reap_dead_sessions_in(tmp.path(), inherited);
    let removed: Vec<&Path> = reaped.removed().map(|(tree, _)| tree).collect();
    assert_eq!((removed, reaped.kept().count()), (vec![tree.as_path()], 0));
    assert!(!tree.exists());
}

/// Test-only accessors reading kept trees with their formatted reasons.
impl Reaped {
    pub(super) fn kept(&self) -> impl Iterator<Item = (&Path, String)> {
        kept_words(&self.kept)
    }
}

impl Listing {
    pub(super) fn kept(&self) -> impl Iterator<Item = (&Path, String)> {
        kept_words(&self.kept)
    }
}

fn kept_words(kept: &[(PathBuf, Kept)]) -> impl Iterator<Item = (&Path, String)> {
    kept.iter()
        .map(|(tree, why)| (tree.as_path(), why.to_string()))
}
