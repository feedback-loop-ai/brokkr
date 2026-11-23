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

/// A run state at `root/state` as a placed session leaves it, every link
/// of its chain the engine's at 0700, holding a dead owner's free tree in
/// its session root, whose own root is 0500: the run state, the tree, and
/// the placement a start over `work` holds.
fn chain(root: &Path, work: &Path) -> (PathBuf, PathBuf, Placement) {
    let state = root.join("state");
    for made in [&state, &state.join(SESSIONS), &state.join(SEAT_SCRATCH)] {
        std::fs::create_dir_all(made).unwrap();
        moded(made, 0o700);
    }
    let dead = tests::dead_pid().to_string();
    let tree = tests::unheld(&state.join(SESSIONS), "serve", &dead);
    moded(&tree, 0o500);
    let outside = |_: &Path, _: &str| -> Result<bool, std::convert::Infallible> {
        unreachable!("a run state outside the worktree asks Git nothing")
    };
    (
        state.clone(),
        tree,
        Placement::of(&state, work, outside).unwrap(),
    )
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

/// #1091 ar11, R3: a run's start and the sweep reach a run state by its
/// path. One whose parent does not stand reaps and lists nothing; one
/// whose chain is admitted is reaped as a placed start reaps it, and
/// listed first with what each tree would free.
#[test]
fn a_run_state_named_by_its_path_is_reaped_once_admitted() {
    let (_dir, root, work) = crate::hands::tests::fixture();
    let absent = root.join("absent/state");
    assert_eq!(reap_run_state(&absent), Reaped::default());
    assert_eq!(list_reapable_in_state(&absent), []);
    let (state, tree, _) = chain(&root, &work);
    moded(&tree, 0o700);
    let listed = list_reapable_in_state(&state);
    assert_eq!(
        listed.iter().map(|found| &found.tree).collect::<Vec<_>>(),
        [&tree]
    );
    assert_eq!(reap_run_state(&state).removed().count(), 1);
    assert!(!tree.exists());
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
