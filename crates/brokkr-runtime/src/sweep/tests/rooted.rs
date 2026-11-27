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

/// Check the contents and mode of the planted file after a read or pass.
fn untouched(path: &Path, bytes: &[u8], mode: u32) {
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert_eq!(
        std::fs::metadata(path).unwrap().permissions().mode() & 0o7777,
        mode
    );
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
/// trees as standing; nothing is removed, counted or recorded, and the
/// planted files keep their bytes and modes. With `.forge` a link to a directory holding the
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
        let session = hands_tree(&sessions, exited_pid(), "legacy");
        fixture.succeeded(RUN, ATTEMPT);
        completed(&mut fixture.store, RUN);
        let tree = fixture.seated(RUN, ATTEMPT, &scratch);
        let session_data = session.join("session/data");
        let scratch_data = tree.join("home/cache");
        for file in [&session_data, &scratch_data] {
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o640)).unwrap();
        }
        let standing = if linked {
            let moved = ws.join("real");
            std::fs::rename(&state, &moved).unwrap();
            std::os::unix::fs::symlink(&moved, &state).unwrap();
            moved
        } else {
            state.clone()
        };
        let keyed = homed(&ws);
        let workspace = Some((state.as_path(), &keyed));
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
        for file in [session_data, scratch_data] {
            untouched(
                &standing.join(file.strip_prefix(&state).unwrap()),
                b"x",
                0o640,
            );
        }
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
        let extra_legacy = "33333333-3333-4333-8333-333333333333";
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
            fixture
                .store
                .record_seat_tree(RUN, EFFECT, extra_legacy, &legacy)
                .unwrap();
        }
        let tree = if legacy_first {
            fixture.seated(RUN, ATTEMPT2, actual)
        } else {
            actual.join(ATTEMPT2)
        };
        let old_data = old_tree.join("home/cache");
        std::fs::set_permissions(&old_data, std::fs::Permissions::from_mode(0o640)).unwrap();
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
        let listed = if closed {
            legacy.join(extra_legacy)
        } else {
            old_tree
        };
        assert!(kept.contains(&(listed, KeptReason::Legacy(LegacyReason::Row))));
        assert!(kept.contains(&(legacy.clone(), KeptReason::Legacy(LegacyReason::Standing))));
        assert_eq!(kept_all(&planned), kept);
        untouched(&old_data, b"x", 0o640);
    }
}

/// Guard that sets `crate::engine::seat_tree::HOME` and restores the previous
/// value on drop so tests never leak thread-local HOME state.
struct HomeSlot(Option<PathBuf>);

impl HomeSlot {
    fn set(home: Option<PathBuf>) -> Self {
        let prev =
            crate::engine::seat_tree::HOME.with_borrow_mut(|slot| std::mem::replace(slot, home));
        Self(prev)
    }
}

impl Drop for HomeSlot {
    fn drop(&mut self) {
        let prev = self.0.take();
        crate::engine::seat_tree::HOME.with_borrow_mut(|slot| *slot = prev);
    }
}

/// Prepare one workspace under a shared `home`: creates its legacy scratch
/// directory and its anchored, 0700 keyed scratch directory.
fn migrated_workspace(root: &Path, home: &Path, name: &str) -> (PathBuf, PathBuf, Keyed, PathBuf) {
    let ws = root.join(name);
    let state = ws.join(".brokkr/state");
    let legacy = state.join("scratch");
    std::fs::create_dir_all(&legacy).unwrap();
    let keyed = Keyed::of(home, &state);
    let keyed_scratch = keyed.path().join("scratch");
    keyed.anchor().unwrap();
    std::fs::create_dir(&keyed_scratch).unwrap();
    std::fs::set_permissions(&keyed_scratch, std::fs::Permissions::from_mode(0o700)).unwrap();
    (state, legacy, keyed, keyed_scratch)
}

/// Record a completed run whose first attempt failed and second succeeded.
fn record_migrated_run(store: &mut Store, run: &str) {
    opened_failed(store, run, ATTEMPT);
    started(store, run, ATTEMPT2);
    succeeded(store, run, ATTEMPT2);
    completed(store, run);
}

/// The removed paths reported by a plan or pass.
fn removed_paths(swept: &Swept) -> Vec<PathBuf> {
    swept
        .removed()
        .iter()
        .map(|found| found.path.clone())
        .collect()
}

/// #1091 ar19, M1: the legacy-to-keyed transition is read from the run's own
/// rows, never keyed to the sweep caller's workspace. In a shared journal,
/// B's legacy row followed by B's own keyed row is judged by its facts when
/// swept from A (or with no invoking workspace when engine HOME is known),
/// rather than kept as `AnotherRoot`. Removal control: key `migrated_root` to
/// the caller's workspace again, and sweeping B's transition from A fails with
/// `AnotherRoot`.
#[test]
fn shared_journal_migration_follows_the_runs_own_workspace() {
    let mut fixture = Fixture::new();
    let home = fixture.tmp.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();

    let (state_a, _, keyed_a, _) = migrated_workspace(&fixture.tmp, &home, "ws-a");
    let (_, legacy_b, _, scratch_b) = migrated_workspace(&fixture.tmp, &home, "ws-b");
    let ws_a = Some((state_a.as_path(), &keyed_a));

    record_migrated_run(&mut fixture.store, RUN);
    let old_tree = fixture.seated(RUN, ATTEMPT, &legacy_b);
    let old_data = old_tree.join("home/cache");
    std::fs::set_permissions(&old_data, std::fs::Permissions::from_mode(0o640)).unwrap();
    let b_tree = fixture.seated(RUN, ATTEMPT2, &scratch_b);

    let planned = plan(&fixture.store, ws_a).unwrap();
    assert_eq!(removed_paths(&planned), vec![b_tree.clone()]);

    {
        let _absent = HomeSlot::set(None);
        let homeless = plan(&fixture.store, None).unwrap();
        assert_eq!(homeless.removed(), []);
        assert!(kept_all(&homeless)
            .contains(&(b_tree.clone(), KeptReason::Shape(ShapeReason::AnotherRoot))));
    }
    {
        let _present = HomeSlot::set(Some(home));
        let standalone = plan(&fixture.store, None).unwrap();
        assert_eq!(removed_paths(&standalone), vec![b_tree.clone()]);
    }

    let held = crate::dispatch::take_dispatch(&mut fixture.store)
        .unwrap()
        .unwrap();
    let swept = pass_in(&mut fixture.store, &held, ws_a).unwrap();
    assert_eq!(removed_paths(&swept), vec![b_tree.clone()]);
    assert!(!b_tree.exists());
    untouched(&old_data, b"x", 0o640);
}

/// #1091 ar19, M1: a transition to another workspace's keyed scratch, a switch
/// back to legacy, a relative legacy root, or an empty history each refuse
/// migration and keep the keyed tree as `AnotherRoot`.
#[test]
fn shared_journal_migration_refuses_other_workspace_switch_back_and_unanchored_legacy() {
    let mut fixture = Fixture::new();
    let home = fixture.tmp.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();

    let (state_a, _, keyed_a, scratch_a) = migrated_workspace(&fixture.tmp, &home, "ws-a");
    let (state_b, legacy_b, keyed_b, scratch_b) = migrated_workspace(&fixture.tmp, &home, "ws-b");
    let ws_a = Some((state_a.as_path(), &keyed_a));
    let ws_b = Some((state_b.as_path(), &keyed_b));

    // B's legacy row then A's keyed row: AnotherRoot from both A and B.
    let run_cross = "run-sweep-cross";
    record_migrated_run(&mut fixture.store, run_cross);
    fixture.seated(run_cross, ATTEMPT, &legacy_b);
    let a_tree = fixture.seated(run_cross, ATTEMPT2, &scratch_a);

    // Switch back (B legacy -> B keyed -> B legacy): AnotherRoot from both A and B.
    let run_back = "run-sweep-back";
    let attempt3 = "33333333-3333-4333-8333-333333333333";
    record_migrated_run(&mut fixture.store, run_back);
    fixture.seated(run_back, ATTEMPT, &legacy_b);
    let back_tree = fixture.seated(run_back, ATTEMPT2, &scratch_b);
    fixture
        .store
        .record_seat_tree(run_back, EFFECT, attempt3, &legacy_b)
        .unwrap();

    // Relative legacy row cannot derive a workspace key: AnotherRoot.
    let run_rel = "run-sweep-rel";
    record_migrated_run(&mut fixture.store, run_rel);
    let conn = rusqlite::Connection::open(fixture.store.path()).unwrap();
    conn.execute_batch("PRAGMA ignore_check_constraints = ON")
        .unwrap();
    conn.execute(
        "INSERT INTO seat_trees (run_id, effect_id, attempt_id, root, recorded_at)
         VALUES (?1, ?2, ?3, 'ws-b/.brokkr/state/scratch', 0)",
        rusqlite::params![run_rel, EFFECT, ATTEMPT],
    )
    .unwrap();
    let rel_tree = fixture.seated(run_rel, ATTEMPT2, &scratch_b);

    for caller in [ws_a, ws_b] {
        let planned = plan(&fixture.store, caller).unwrap();
        assert_eq!(planned.removed(), []);
        let kept = kept_all(&planned);
        for tree in [&a_tree, &back_tree, &rel_tree] {
            assert!(kept.contains(&(tree.clone(), KeptReason::Shape(ShapeReason::AnotherRoot))));
        }
    }
    let held = crate::dispatch::take_dispatch(&mut fixture.store)
        .unwrap()
        .unwrap();
    let swept = pass_in(&mut fixture.store, &held, ws_a).unwrap();
    assert_eq!(swept.removed(), []);
    assert!(a_tree.exists() && back_tree.exists() && rel_tree.exists());
    assert_eq!(eligibility::migrated_root(&[], ws_a), None);
}
