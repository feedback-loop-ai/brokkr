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

/// One workspace prepared under a shared engine HOME.
struct MigratedSpace {
    state: PathBuf,
    legacy: PathBuf,
    keyed: Keyed,
    scratch: PathBuf,
}

impl MigratedSpace {
    fn new(root: &Path, home: &Path, name: &str) -> Self {
        let state = root.join(name).join(".brokkr/state");
        let legacy = state.join("scratch");
        std::fs::create_dir_all(&legacy).unwrap();
        let keyed = Keyed::of(home, &state);
        let scratch = keyed.path().join("scratch");
        keyed.anchor().unwrap();
        std::fs::create_dir(&scratch).unwrap();
        std::fs::set_permissions(&scratch, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            state,
            legacy,
            keyed,
            scratch,
        }
    }

    fn as_workspace(&self) -> Option<Workspace<'_>> {
        Some((self.state.as_path(), &self.keyed))
    }
}

/// Shared journal fixture with one engine HOME and two workspaces A and B.
struct SharedJournal {
    fixture: Fixture,
    home: PathBuf,
    a: MigratedSpace,
    b: MigratedSpace,
}

impl SharedJournal {
    fn new() -> Self {
        let fixture = Fixture::new();
        let home = fixture.tmp.join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
        let a = MigratedSpace::new(&fixture.tmp, &home, "ws-a");
        let b = MigratedSpace::new(&fixture.tmp, &home, "ws-b");
        Self {
            fixture,
            home,
            a,
            b,
        }
    }

    fn record_run(&mut self, run: &str) {
        opened_failed(&mut self.fixture.store, run, ATTEMPT);
        started(&mut self.fixture.store, run, ATTEMPT2);
        succeeded(&mut self.fixture.store, run, ATTEMPT2);
        completed(&mut self.fixture.store, run);
    }

    fn sweep(&mut self, workspace: Option<Workspace<'_>>) -> Swept {
        let held = crate::dispatch::take_dispatch(&mut self.fixture.store)
            .unwrap()
            .unwrap();
        pass_in(&mut self.fixture.store, &held, workspace).unwrap()
    }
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
    let mut shared = SharedJournal::new();
    shared.record_run(RUN);
    let old_tree = shared.fixture.seated(RUN, ATTEMPT, &shared.b.legacy);
    let old_data = old_tree.join("home/cache");
    std::fs::set_permissions(&old_data, std::fs::Permissions::from_mode(0o640)).unwrap();
    let b_tree = shared.fixture.seated(RUN, ATTEMPT2, &shared.b.scratch);

    let planned = plan(&shared.fixture.store, shared.a.as_workspace()).unwrap();
    assert_eq!(removed_paths(&planned), vec![b_tree.clone()]);

    {
        let _absent = HomeSlot::set(None);
        let homeless = plan(&shared.fixture.store, None).unwrap();
        assert_eq!(homeless.removed(), []);
        assert!(kept_all(&homeless)
            .contains(&(b_tree.clone(), KeptReason::Shape(ShapeReason::AnotherRoot))));
    }
    {
        let _present = HomeSlot::set(Some(shared.home.clone()));
        let standalone = plan(&shared.fixture.store, None).unwrap();
        assert_eq!(removed_paths(&standalone), vec![b_tree.clone()]);
    }

    let ws_a = (shared.a.state.clone(), shared.a.keyed.clone());
    let swept = shared.sweep(Some((ws_a.0.as_path(), &ws_a.1)));
    assert_eq!(removed_paths(&swept), vec![b_tree.clone()]);
    assert!(!b_tree.exists());
    untouched(&old_data, b"x", 0o640);
}

/// #1091 ar19, M1: a transition to another workspace's keyed scratch, a switch
/// back to legacy, a relative legacy root, or an empty history each refuse
/// migration and keep the keyed tree as `AnotherRoot`.
#[test]
fn shared_journal_migration_refuses_other_workspace_switch_back_and_unanchored_legacy() {
    let mut shared = SharedJournal::new();

    // B's legacy row then A's keyed row: AnotherRoot from both A and B.
    let run_cross = "run-sweep-cross";
    shared.record_run(run_cross);
    shared.fixture.seated(run_cross, ATTEMPT, &shared.b.legacy);
    let a_tree = shared
        .fixture
        .seated(run_cross, ATTEMPT2, &shared.a.scratch);

    // Switch back (B legacy -> B keyed -> B legacy): AnotherRoot from both A and B.
    let run_back = "run-sweep-back";
    let attempt3 = "33333333-3333-4333-8333-333333333333";
    shared.record_run(run_back);
    shared.fixture.seated(run_back, ATTEMPT, &shared.b.legacy);
    let back_tree = shared.fixture.seated(run_back, ATTEMPT2, &shared.b.scratch);
    shared
        .fixture
        .store
        .record_seat_tree(run_back, EFFECT, attempt3, &shared.b.legacy)
        .unwrap();

    for caller in [shared.a.as_workspace(), shared.b.as_workspace()] {
        let planned = plan(&shared.fixture.store, caller).unwrap();
        assert_eq!(planned.removed(), []);
        let kept = kept_all(&planned);
        for tree in [&a_tree, &back_tree] {
            assert!(kept.contains(&(tree.clone(), KeptReason::Shape(ShapeReason::AnotherRoot))));
        }
    }

    let ws_a = (shared.a.state.clone(), shared.a.keyed.clone());
    let swept = shared.sweep(Some((ws_a.0.as_path(), &ws_a.1)));
    assert_eq!(swept.removed(), []);
    assert!(a_tree.exists() && back_tree.exists());

    // Relative legacy root and empty history cannot derive a keyed root.
    let rel_row = SeatTree {
        seq: 1,
        run_id: "run-rel".into(),
        effect_id: EFFECT.into(),
        attempt_id: ATTEMPT.into(),
        root: PathBuf::from("ws-b/.brokkr/state/scratch"),
        recorded_at: 0,
    };
    let keyed_row = SeatTree {
        seq: 2,
        root: shared.b.scratch.clone(),
        ..rel_row.clone()
    };
    assert_eq!(
        eligibility::migrated_root(&[rel_row, keyed_row], shared.a.as_workspace()),
        None
    );
    assert_eq!(
        eligibility::migrated_root(&[], shared.a.as_workspace()),
        None
    );
}
