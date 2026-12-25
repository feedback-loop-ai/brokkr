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

    let planned = fixture.plan(state).unwrap();
    assert!(tree.exists());
    let listed = (planned.removed().iter()).map(|found| (&found.path, found.bytes));
    assert_eq!(listed.collect::<Vec<_>>(), [(&tree, Some(freed))]);

    let swept = {
        let held = crate::dispatch::take_dispatch(&mut fixture.store)
            .unwrap()
            .unwrap();
        pass_in_tmp(&mut fixture.store, &held, Ok(fixture.tmp.clone()), state).unwrap()
    };
    assert_eq!((tree.exists(), removed(&swept).bytes), (false, Some(freed)));
    let rows = fixture.store.tree_sweeps().unwrap().into_iter();
    let recorded: Vec<_> = rows.map(|row| (row.kind, row.path)).collect();
    assert_eq!(recorded, [(Closed::Hands, tree)]);

    let sessions = keyed.path().join("hands");
    let tree = hands_tree(&sessions, exited_pid(), "widened");
    std::fs::write(tree.join(".owner.lock"), "").unwrap();
    std::fs::set_permissions(&sessions, std::fs::Permissions::from_mode(0o755)).unwrap();
    let planned = fixture.plan(state).unwrap();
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

        let planned = fixture.plan(workspace).unwrap();
        assert_eq!(kept_all(&planned), want, "dry run, linked {linked}");
        assert_eq!(planned.removed(), [], "dry run, linked {linked}");
        let held = crate::dispatch::take_dispatch(&mut fixture.store);
        let held = held.unwrap().unwrap();
        let swept = pass_in_tmp(
            &mut fixture.store,
            &held,
            Ok(fixture.tmp.clone()),
            workspace,
        )
        .unwrap();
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
        let planned = fixture.plan(workspace).unwrap();
        assert_eq!(
            planned
                .removed()
                .iter()
                .map(|found| found.path.clone())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(tree.exists());
        let swept = pass_in_tmp(
            &mut fixture.store,
            &held,
            Ok(fixture.tmp.clone()),
            workspace,
        )
        .unwrap();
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

/// One workspace prepared under a given engine HOME.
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

/// Shared journal fixture with two workspaces A and B under the named homes.
struct SharedJournal {
    fixture: Fixture,
    home_b: PathBuf,
    a: MigratedSpace,
    b: MigratedSpace,
}

impl SharedJournal {
    fn with_homes(home_a_name: &str, home_b_name: &str) -> Self {
        let fixture = Fixture::new();
        let make_home = |name: &str| {
            let dir = fixture.tmp.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            dir
        };
        let home_a = make_home(home_a_name);
        let home_b = make_home(home_b_name);
        let a = MigratedSpace::new(&fixture.tmp, &home_a, "ws-a");
        let b = MigratedSpace::new(&fixture.tmp, &home_b, "ws-b");
        Self {
            fixture,
            home_b,
            a,
            b,
        }
    }

    fn new() -> Self {
        Self::with_homes("home", "home")
    }

    fn record_run(&mut self, run: &str, succeeded_attempt: &str) {
        opened_failed(&mut self.fixture.store, run, ATTEMPT);
        started(&mut self.fixture.store, run, succeeded_attempt);
        succeeded(&mut self.fixture.store, run, succeeded_attempt);
        completed(&mut self.fixture.store, run);
    }

    /// Record B's legacy row followed by `next_root` under `succeeded_attempt`.
    fn seed_transition(
        &mut self,
        run: &str,
        succeeded_attempt: &str,
        next_root: &Path,
    ) -> (PathBuf, PathBuf) {
        self.record_run(run, succeeded_attempt);
        let old_tree = self.fixture.seated(run, ATTEMPT, &self.b.legacy);
        let next_tree = self.fixture.seated(run, succeeded_attempt, next_root);
        (old_tree, next_tree)
    }

    /// Seed B's valid legacy-to-keyed transition with a guarded legacy cache file.
    fn seed_valid_migration(&mut self) -> (PathBuf, PathBuf) {
        let (old_tree, b_tree) = self.seed_transition(RUN, ATTEMPT2, &self.b.scratch.clone());
        let old_data = old_tree.join("home/cache");
        std::fs::set_permissions(&old_data, std::fs::Permissions::from_mode(0o640)).unwrap();
        (old_data, b_tree)
    }

    /// Record a switch-back run: B legacy -> B keyed -> B legacy.
    fn seed_switch_back(&mut self, run: &str, keyed_attempt: &str) -> PathBuf {
        let (_, back_tree) = self.seed_transition(run, keyed_attempt, &self.b.scratch.clone());
        let attempt3 = "33333333-3333-4333-8333-333333333333";
        self.fixture
            .store
            .record_seat_tree(run, EFFECT, attempt3, &self.b.legacy)
            .unwrap();
        back_tree
    }

    fn sweep_from_a(&mut self) -> Swept {
        let ws_a = (self.a.state.clone(), self.a.keyed.clone());
        let held = crate::dispatch::take_dispatch(&mut self.fixture.store)
            .unwrap()
            .unwrap();
        pass_in_tmp(
            &mut self.fixture.store,
            &held,
            Ok(self.fixture.tmp.clone()),
            Some((ws_a.0.as_path(), &ws_a.1)),
        )
        .unwrap()
    }

    /// Assert `plan` produces the same `expected_removed` and keeps every tree
    /// in `expected_another` as `AnotherRoot` from A, from B, and with no caller.
    fn assert_plan_invariant(&self, expected_removed: &[PathBuf], expected_another: &[&PathBuf]) {
        for caller in [self.a.as_workspace(), self.b.as_workspace(), None] {
            let planned = self.fixture.plan(caller).unwrap();
            assert_eq!(removed_paths(&planned), expected_removed);
            let kept = kept_all(&planned);
            for tree in expected_another {
                assert!(
                    kept.contains(&((*tree).clone(), KeptReason::Shape(ShapeReason::AnotherRoot)))
                );
            }
        }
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

/// Make a private scratch root at `path` for planting non-keyed or other-key rows.
fn make_scratch_dir(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// #1091 ar19, M1; ar20, M2: the legacy-to-keyed transition is read from the
/// run's own rows, never keyed to the sweep caller's workspace or HOME. In a
/// shared journal, B's legacy row followed by B's own keyed row is judged by
/// its facts when swept from A, from B, or with no invoking workspace.
#[test]
fn shared_journal_migration_follows_the_runs_own_workspace() {
    let mut shared = SharedJournal::new();
    let (old_data, b_tree) = shared.seed_valid_migration();

    shared.assert_plan_invariant(std::slice::from_ref(&b_tree), &[]);
    let swept = shared.sweep_from_a();
    assert_eq!(removed_paths(&swept), vec![b_tree.clone()]);
    assert!(!b_tree.exists());
    untouched(&old_data, b"x", 0o640);
}

/// #1091 ar20, M2: A and B with distinct homes sharing one journal get the same
/// migration verdict from A, from B, and with no caller workspace. B's legacy
/// row followed by B's keyed row under HOME_B is judged by its facts; another
/// key under HOME_B, a non-keyed layout, or a switch back each refuse as
/// `AnotherRoot`. Removal control: build the expected keyed root under the
/// caller's HOME again, and sweeping B's transition from A fails with
/// `AnotherRoot`.
#[test]
fn shared_journal_migration_is_independent_of_the_callers_home() {
    let mut shared = SharedJournal::with_homes("home-a", "home-b");
    let (old_data, b_tree) = shared.seed_valid_migration();

    // Another key under HOME_B: AnotherRoot.
    let a_in_home_b = Keyed::of(&shared.home_b, &shared.a.state);
    a_in_home_b.anchor().unwrap();
    let other_key_root = a_in_home_b.path().join("scratch");
    make_scratch_dir(&other_key_root);
    let (_, other_key_tree) =
        shared.seed_transition("run-other-key-home-b", ATTEMPT2, &other_key_root);

    // Non-keyed layout under HOME_B: AnotherRoot.
    let non_keyed_root = shared.home_b.join("custom/scratch");
    make_scratch_dir(&non_keyed_root);
    let (_, non_keyed_tree) =
        shared.seed_transition("run-non-keyed-home-b", ATTEMPT2, &non_keyed_root);

    // Switch back under HOME_B: AnotherRoot (distinct attempt id from `b_tree`).
    let back_attempt = "44444444-4444-4444-8444-444444444444";
    let back_tree = shared.seed_switch_back("run-switch-back-home-b", back_attempt);

    shared.assert_plan_invariant(
        std::slice::from_ref(&b_tree),
        &[&other_key_tree, &non_keyed_tree, &back_tree],
    );
    let swept = shared.sweep_from_a();
    assert_eq!(removed_paths(&swept), vec![b_tree.clone()]);
    assert!(!b_tree.exists());
    assert!(other_key_tree.exists() && non_keyed_tree.exists() && back_tree.exists());
    untouched(&old_data, b"x", 0o640);
}

/// #1091 ar19, M1; ar20, M2: a transition to another workspace's keyed scratch,
/// a switch back to legacy, a relative or non-legacy root, a legacy-only
/// history, a short or relative or non-keyed candidate, or an empty history
/// each refuse migration and keep the keyed tree as `AnotherRoot`.
#[test]
fn shared_journal_migration_refuses_other_workspace_switch_back_and_unanchored_legacy() {
    let mut shared = SharedJournal::new();

    let (_, a_tree) =
        shared.seed_transition("run-sweep-cross", ATTEMPT2, &shared.a.scratch.clone());
    let back_tree = shared.seed_switch_back("run-sweep-back", ATTEMPT2);

    shared.assert_plan_invariant(&[], &[&a_tree, &back_tree]);
    let swept = shared.sweep_from_a();
    assert_eq!(swept.removed(), []);
    assert!(a_tree.exists() && back_tree.exists());

    // Direct `migrated_root` edge cases covering every refusal path.
    let row = |seq: i64, root: PathBuf| SeatTree {
        seq,
        run_id: "run-edge".into(),
        effect_id: EFFECT.into(),
        attempt_id: ATTEMPT.into(),
        root,
        recorded_at: 0,
    };
    let legacy = row(1, shared.b.legacy.clone());
    let b_key = brokkr_hands::hands::StateKey::of(&shared.b.state);
    let rel_keyed = Keyed::new(Path::new("rel"), b_key.clone())
        .path()
        .join("scratch");
    let wrong_layout = shared
        .home_b
        .join("other/state/brokkr/run-states")
        .join(b_key.as_str())
        .join("scratch");

    assert_eq!(eligibility::migrated_root(&[]), None);
    assert_eq!(
        eligibility::migrated_root(std::slice::from_ref(&legacy)),
        None
    );
    assert_eq!(
        eligibility::migrated_root(&[
            row(1, PathBuf::from("ws-b/.brokkr/state/scratch")),
            row(2, shared.b.scratch.clone()),
        ]),
        None
    );
    assert_eq!(
        eligibility::migrated_root(&[
            row(1, PathBuf::from("/tmp/not-legacy/scratch")),
            row(2, shared.b.scratch.clone()),
        ]),
        None
    );
    assert_eq!(
        eligibility::migrated_root(&[legacy.clone(), row(2, PathBuf::from("/tmp/scratch"))]),
        None
    );
    assert_eq!(
        eligibility::migrated_root(&[legacy.clone(), row(2, rel_keyed)]),
        None
    );
    assert_eq!(
        eligibility::migrated_root(&[legacy, row(2, wrong_layout)]),
        None
    );
}

/// #1091 ar21, L2: a first post-legacy row with the correct keyed components
/// and a trailing slash parses through `Keyed::of_scratch` instead of marking
/// the whole transition `AnotherRoot`. That row takes `RootNotCanonical`, and
/// a subsequent canonical keyed row remains eligible for removal. Removal
/// control: require byte equality on the first post-legacy row, and the
/// trailing-slash row becomes `AnotherRoot` while the canonical row is kept.
#[test]
fn a_trailing_slash_first_post_legacy_row_takes_root_not_canonical() {
    let mut shared = SharedJournal::with_homes("home-a", "home-b");
    let run_id = "run-trailing-slash";
    let trailing_attempt = "55555555-5555-4555-8555-555555555555";
    let canonical_attempt = "66666666-6666-4666-8666-666666666666";
    let trailing_root = PathBuf::from(format!("{}/", shared.b.scratch.display()));

    opened_failed(&mut shared.fixture.store, run_id, ATTEMPT);
    started(&mut shared.fixture.store, run_id, trailing_attempt);
    failed(&mut shared.fixture.store, run_id, trailing_attempt);
    started(&mut shared.fixture.store, run_id, canonical_attempt);
    succeeded(&mut shared.fixture.store, run_id, canonical_attempt);
    completed(&mut shared.fixture.store, run_id);

    let _legacy_tree = shared.fixture.seated(run_id, ATTEMPT, &shared.b.legacy);
    let trailing_tree = trailing_root.join(trailing_attempt);
    std::fs::create_dir_all(&trailing_tree).unwrap();
    insert_unchecked_seat_tree(
        &shared.fixture.store,
        run_id,
        trailing_attempt,
        &trailing_root,
    );
    let canonical_tree = shared
        .fixture
        .seated(run_id, canonical_attempt, &shared.b.scratch);

    let planned = shared.fixture.plan(shared.a.as_workspace()).unwrap();
    assert_eq!(removed_paths(&planned), vec![canonical_tree]);
    assert!(planned.kept().iter().any(|kept| {
        kept.path == trailing_tree
            && kept.reason == KeptReason::Shape(ShapeReason::RootNotCanonical)
    }));
}

/// #1091 M2 & #1142: an unreadable legacy run-state directory is kept as
/// `LegacyReason::Unread` and rendered with its OS error cause, and a
/// lockless hands tree in the keyed root is reported in `plan`'s kept list
/// through `Listing::into_kept` and `keep_hands`.
#[test]
fn plan_keeps_unreadable_legacy_root_and_lockless_keyed_hands_tree() {
    let fixture = Fixture::new();
    let root = fixture.tmp.canonicalize().unwrap();
    let work = root.join("work");
    let dot_brokkr = work.join(".brokkr");
    let state = dot_brokkr.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let keyed = homed(&root);
    keyed.anchor().unwrap();
    let sessions = keyed.path().join("hands");
    let scratch = keyed.path().join("scratch");
    for dir in [&sessions, &scratch] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let lockless = hands_tree(&sessions, exited_pid(), "lockless");

    // Mode 000 on `.brokkr` leaves `.brokkr/state` unobserved,
    // `hands::Legacy::Unread` with `Errno::ACCESS`, at a place each platform
    // names for itself. Linux enters `.brokkr` by an `O_PATH` open, which
    // needs no bit of it, and is refused observing `state` below it: it
    // reports `.brokkr/state`. macOS enters it by an open for reading, which
    // is refused there: it reports `.brokkr`.
    std::fs::set_permissions(&dot_brokkr, std::fs::Permissions::from_mode(0o000)).unwrap();
    let planned = fixture.plan(Some((&state, &keyed))).unwrap();
    std::fs::set_permissions(&dot_brokkr, std::fs::Permissions::from_mode(0o700)).unwrap();
    let position = if cfg!(target_os = "macos") {
        &dot_brokkr
    } else {
        &state
    };

    let unread = planned
        .kept()
        .iter()
        .find(|kept| kept.path == *position)
        .expect("expected unreadable legacy position in kept list");
    assert_eq!(
        unread.reason,
        KeptReason::Legacy(LegacyReason::Unread(rustix::io::Errno::ACCESS))
    );
    let expected_cause =
        std::io::Error::from_raw_os_error(rustix::io::Errno::ACCESS.raw_os_error());
    assert_eq!(
        unread.reason.to_string(),
        format!("an old layout position that could not be observed: {expected_cause}")
    );

    let kept_hands = planned
        .kept()
        .iter()
        .find(|kept| kept.path == lockless)
        .expect("expected lockless keyed hands tree in dry-run kept list");
    assert!(
        kept_hands.reason.to_string().contains("holds no lock file"),
        "unexpected kept hands reason: {}",
        kept_hands.reason
    );
}
