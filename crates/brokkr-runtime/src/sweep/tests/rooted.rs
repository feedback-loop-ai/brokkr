//! The sweep over a run state's roots: its root under the engine's
//! protected per-user root (#1091 ar14, W2), and its old layout positions
//! in the worktree, listed and never counted or removed (#1091 ar15, H1).
//! Split from `tests.rs` so that file stays within its ceiling (decision
//! 0071 ruling 4).

use std::os::unix::fs::PermissionsExt;

use super::*;

/// #1091 ar14, W2: the sweep and its dry run see the session root of the
/// workspace's run state's root under the protected per-user root, where
/// every box's session stands. A dead owner's free tree there is listed
/// with its size by the dry run, which removes nothing, and removed and
/// recorded as hands by the pass; a session root widened since is listed
/// with the reaper's refusal, and its tree stands. Removal control: drop
/// the root's half (`reap_keyed` and `list_reapable_keyed` out of
/// `pass_hands` and `plan_with`), and the dry run lists nothing and the
/// pass removes nothing.
#[test]
fn the_sweep_and_its_dry_run_see_the_run_states_root_under_the_protected_root() {
    let mut fixture = Fixture::new();
    let keyed = homed(&fixture.tmp);
    keyed.anchor().unwrap();
    let tree = state_hands_tree(&keyed.path());
    let freed = bytes(&tree);
    let state = Some((fixture.tmp.as_path(), &keyed));

    let planned = plan(&fixture.store, state).unwrap();
    assert!(tree.exists());
    let listed = (planned.removed().iter()).map(|found| (&found.path, found.bytes));
    assert_eq!(listed.collect::<Vec<_>>(), [(&tree, Some(freed))]);

    let swept = {
        let held = crate::dispatch::take_dispatch(&mut fixture.store)
            .unwrap()
            .unwrap();
        pass_in(&mut fixture.store, &held, state).unwrap()
    };
    assert_eq!((tree.exists(), removed(&swept).bytes), (false, Some(freed)));
    let rows = fixture.store.tree_sweeps().unwrap().into_iter();
    let recorded: Vec<_> = rows.map(|row| (row.kind, row.path)).collect();
    assert_eq!(recorded, [(Closed::Hands, tree)]);

    let sessions = keyed.path().join("hands");
    let tree = hands_tree(&sessions, exited_pid(), "widened");
    std::fs::write(tree.join(".owner.lock"), "").unwrap();
    std::fs::set_permissions(&sessions, std::fs::Permissions::from_mode(0o755)).unwrap();
    let planned = plan(&fixture.store, state).unwrap();
    let why = format!(
        "its run state is not admitted, so nothing in it is reaped: hands private directory \
         '{}' is mode 755 at the last look before its use, not 700",
        sessions.display()
    );
    assert_eq!(refused(planned.failed()), [(&sessions, why)]);
    assert!(tree.exists(), "the refused root's tree stands");
}

/// The refusals a pass and a dry run reported, as each tree's path and the
/// cause's words.
fn refused(failed: &[Failed]) -> Vec<(&PathBuf, String)> {
    let failed = failed.iter();
    failed
        .map(|failed| (&failed.path, failed.cause.to_string()))
        .collect()
}

/// Every entry below `root`, observed without following a link: its path,
/// its mode, and a file's bytes.
fn snapshot(root: &Path) -> Vec<(PathBuf, u32, Option<Vec<u8>>)> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(at) = stack.pop() {
        let meta = std::fs::symlink_metadata(&at).unwrap();
        let bytes = meta.is_file().then(|| std::fs::read(&at).unwrap());
        found.push((at.clone(), meta.permissions().mode(), bytes));
        if meta.is_dir() {
            stack.extend(std::fs::read_dir(&at).unwrap().map(|e| e.unwrap().path()));
        }
    }
    found.sort();
    found
}

/// What a pass or a dry run kept, as each tree's path and its reason.
fn kept_all(swept: &Swept) -> Vec<(PathBuf, KeptReason)> {
    let kept = swept.kept().iter();
    kept.map(|kept| (kept.path.clone(), kept.reason.clone()))
        .collect()
}

/// #1091 ar15, H1: no engine path counts or removes a tree at an old
/// layout position, or reads through one. A workspace's library run state
/// `ws/.forge` holding a dead owner's free hands tree and a seat tree a
/// closed, succeeded row names at `ws/.forge/scratch`: the dry run and the
/// pass each keep the row's tree as a legacy row, uncounted, and list both
/// trees as standing; nothing is removed, counted or recorded, and every
/// byte and mode stands. With `.forge` a link to a directory holding the
/// same trees: the row is kept as before, `.forge` is listed as linked,
/// and nothing through it is listed or moved. Removal control: drop the
/// row's keep (`hands::legacy_seat_root` out of `eligibility::verdict`),
/// and the dry run no longer keeps the row's tree as a legacy row.
#[test]
fn a_legacy_tree_is_listed_and_never_counted_or_removed() {
    for linked in [false, true] {
        let mut fixture = Fixture::new();
        let ws = fixture.tmp.join("ws");
        let state = ws.join(".forge");
        let (sessions, scratch) = (state.join("hands"), state.join("scratch"));
        for root in [&sessions, &scratch] {
            std::fs::create_dir_all(root).unwrap();
        }
        hands_tree(&sessions, exited_pid(), "legacy");
        fixture.succeeded(RUN, ATTEMPT);
        completed(&mut fixture.store, RUN);
        let tree = fixture.seated(RUN, ATTEMPT, &scratch);
        if linked {
            std::fs::rename(&state, ws.join("real")).unwrap();
            std::os::unix::fs::symlink(ws.join("real"), &state).unwrap();
        }
        let keyed = homed(&ws);
        let workspace = Some((state.as_path(), &keyed));
        let before = snapshot(&ws);
        let row = (tree.clone(), KeptReason::Legacy(LegacyReason::Row));
        let trees = match linked {
            true => vec![(state.clone(), KeptReason::Legacy(LegacyReason::Linked))],
            false => [sessions.clone(), scratch.clone()]
                .map(|at| (at, KeptReason::Legacy(LegacyReason::Standing)))
                .to_vec(),
        };
        let want = [vec![row], trees].concat();

        let planned = plan(&fixture.store, workspace).unwrap();
        assert_eq!(kept_all(&planned), want, "dry run, linked {linked}");
        assert_eq!(planned.removed(), [], "dry run, linked {linked}");
        let held = crate::dispatch::take_dispatch(&mut fixture.store);
        let held = held.unwrap().unwrap();
        let swept = pass_in(&mut fixture.store, &held, workspace).unwrap();
        assert_eq!(kept_all(&swept), want, "pass, linked {linked}");
        assert_eq!((swept.removed(), swept.failed()), (&[][..], &[][..]));
        assert_eq!(fixture.store.tree_sweeps().unwrap(), vec![]);
        assert_eq!(snapshot(&ws), before, "linked {linked}: nothing moved");
    }
}

#[test]
fn only_the_legacy_to_own_keyed_transition_releases_the_keyed_tree() {
    use brokkr_store::Swept as Recorded;

    for (closed, own, legacy_first) in [
        (false, true, true),
        (true, true, true),
        (false, false, true),
        (false, true, false),
    ] {
        let mut fixture = Fixture::new();
        let ws = fixture.tmp.join("repo");
        let state = ws.join(".brokkr/state");
        let legacy = state.join("scratch");
        std::fs::create_dir_all(&legacy).unwrap();
        homed(&ws);
        let keyed = Keyed::of(&ws.join("home"), &state);
        let root = keyed.path().join("scratch");
        keyed.anchor().unwrap();
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let unrelated = fixture.root.clone();
        let actual = if own { &root } else { &unrelated };
        failed_then_succeeded(&mut fixture);
        let held = crate::dispatch::take_dispatch(&mut fixture.store)
            .unwrap()
            .unwrap();

        if !legacy_first {
            fixture.seated(RUN, ATTEMPT2, actual);
        }
        let old_tree = fixture.seated(RUN, ATTEMPT, &legacy);
        if closed {
            let row = fixture.store.seat_trees(RUN).unwrap().pop().unwrap();
            fixture
                .store
                .record_tree_sweep(
                    Recorded::Scratch(row.seq),
                    &old_tree,
                    None,
                    held.generation.0,
                )
                .unwrap();
        }
        let tree = if legacy_first {
            fixture.seated(RUN, ATTEMPT2, actual)
        } else {
            actual.join(ATTEMPT2)
        };
        let before = snapshot(&legacy);
        let workspace = Some((state.as_path(), &keyed));
        let expected = if own && legacy_first {
            vec![tree.clone()]
        } else {
            vec![]
        };
        let planned = plan(&fixture.store, workspace).unwrap();
        assert_eq!(
            planned
                .removed()
                .iter()
                .map(|found| found.path.clone())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(tree.exists());
        let swept = pass_in(&mut fixture.store, &held, workspace).unwrap();
        assert_eq!(
            swept
                .removed()
                .iter()
                .map(|found| found.path.clone())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(tree.exists(), expected.is_empty());
        let kept = kept_all(&swept);
        if expected.is_empty() {
            assert!(kept.contains(&(tree, KeptReason::Shape(ShapeReason::AnotherRoot))));
        }
        if !closed {
            assert!(kept.contains(&(old_tree, KeptReason::Legacy(LegacyReason::Row))));
        }
        assert!(kept.contains(&(legacy.clone(), KeptReason::Legacy(LegacyReason::Standing))));
        assert_eq!(kept_all(&planned), kept);
        assert_eq!(snapshot(&legacy), before);
    }
}
