//! The sweep over a run state's roots (#1091 ar14): its root under the
//! engine's protected per-user root (W2), a legacy row's chain planted with
//! a link past its shape check (L1, M5), and the ambient admission's
//! sibling root (M3). Split from `tests.rs` so that file stays within its
//! ceiling (decision 0071 ruling 4).

use std::os::unix::fs::PermissionsExt;

use super::*;

/// #1091 ar14, W2: the sweep and its dry run see the session root of the
/// workspace's run state's root under the protected per-user root, where
/// every box's session stands. A dead owner's free tree there is listed
/// with its size by the dry run, which removes nothing, and removed and
/// recorded as hands by the pass. Removal control: drop the root's half
/// (`reap_keyed` and `list_reapable_keyed` out of `pass_hands` and
/// `plan_with`), and the dry run lists nothing and the pass removes
/// nothing.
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
}

/// The refusals a pass and a dry run reported, as each tree's path and the
/// cause's words.
fn refused(failed: &[Failed]) -> Vec<(&PathBuf, String)> {
    let failed = failed.iter();
    failed
        .map(|failed| (&failed.path, failed.cause.to_string()))
        .collect()
}

/// #1091 ar14, L1, ar13's adversarial plant: a legacy row's chain gains a
/// link at `.forge` or at `scratch`, swapped in after the row's shape check
/// (in the removal's own seam, just before the production removal runs):
/// the pass refuses it, typed `Linked` at the link (M5), closes no row, and
/// the linked-to directory and its modes survive; the dry run, planted the
/// same way, counts nothing there. On the clean chain the same rows are
/// removed (every other pass in `tests.rs`). Removal control: remove
/// through the path form again (`tree::remove_tree` in `remove_seat_tree`),
/// and the planted target is deleted.
#[test]
fn a_link_swapped_onto_a_legacy_rows_chain_after_its_shape_check_is_refused() {
    for linked in [".forge", ".forge/scratch"] {
        let mut fixture = Fixture::new();
        let (tree, _) = fixture.closed(ATTEMPT);
        let (run, elsewhere) = (fixture.tmp.join("run"), fixture.tmp.join("elsewhere"));
        let at = run.join(linked);
        let planted = elsewhere.join(tree.strip_prefix(&at).unwrap());
        std::fs::create_dir_all(planted.join("kept")).unwrap();
        std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o750)).unwrap();
        let swapped = std::cell::Cell::new(false);
        let swap = || {
            if !swapped.replace(true) {
                std::fs::rename(&at, at.with_extension("moved")).unwrap();
                std::os::unix::fs::symlink(&elsewhere, &at).unwrap();
            }
        };
        let swept = walk(&mut fixture, super::super::same_device, |path| {
            swap();
            hands::remove_seat_tree(path)
        });
        let refusal = hands::Misplaced::Linked {
            state: at.parent().unwrap().to_path_buf(),
            at: at.clone(),
        };
        let refusal = refusal.to_string();
        assert_eq!(
            refused(swept.failed()),
            [(&tree, refusal.clone())],
            "{linked}"
        );
        let mode = std::fs::metadata(&planted).unwrap().permissions().mode() & 0o7777;
        let kept = (planted.join("kept").is_dir(), mode);
        assert_eq!(kept, (true, 0o750), "{linked}");
        assert_eq!(fixture.store.tree_sweeps().unwrap(), vec![], "{linked}");
        // The dry run, the chain restored and planted again past its check.
        std::fs::remove_file(&at).unwrap();
        std::fs::rename(at.with_extension("moved"), &at).unwrap();
        swapped.set(false);
        let count = |path: &Path| {
            swap();
            hands::count_seat_tree(path)
        };
        let tmp = Ok(fixture.tmp.clone());
        let planned = plan_with(&fixture.store, tmp, super::super::same_device, count, None);
        let planned = planned.unwrap();
        let counted = planned.removed().iter().filter(|found| found.path == tree);
        assert_eq!(counted.count(), 0, "{linked}");
        assert_eq!(refused(planned.failed()), [(&tree, refusal)], "{linked}");
    }
}

/// #1091 ar14, M3: the ambient admission requires what a run state's
/// requires, its sibling root included. `TMPDIR` another workspace's
/// `.forge/hands` at 0700, holding a dead owner's free tree, beside a
/// `scratch` that is a link, missing, or 0755: the dispatcher's sweep keeps
/// the tree as its run state's refusal at `scratch` (a link typed `Linked`,
/// M5), as `brokkr sweep` and a run's start do, and records nothing.
/// Removal control: judge `tmp` alone again (`laid_out` without the
/// sibling), and the pass removes the tree.
#[test]
fn the_dispatchers_sweep_keeps_a_tree_whose_sibling_seat_scratch_root_is_refused() {
    for sibling in ["linked", "missing", "widened"] {
        let mut fixture = Fixture::new();
        let state = fixture.tmp.join("workspace/.forge");
        let (sessions, scratch) = (state.join("hands"), state.join("scratch"));
        std::fs::create_dir_all(&sessions).unwrap();
        for root in [&state, &sessions] {
            std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let widened = std::fs::Permissions::from_mode(0o755);
        match sibling {
            "linked" => std::os::unix::fs::symlink(&fixture.tmp, &scratch).unwrap(),
            "widened" => {
                std::fs::create_dir(&scratch).unwrap();
                std::fs::set_permissions(&scratch, widened).unwrap();
            }
            _ => {}
        }
        let (tree, swept) = swept_from_tmpdir(&mut fixture, &sessions);
        let (state, at) = (state.clone(), scratch.clone());
        let refusal = match sibling {
            "linked" => hands::Misplaced::Linked { state, at }.to_string(),
            "missing" => format!("{}: No such file or directory (os error 2)", at.display()),
            _ => format!(
                "hands private directory '{}' is mode 755 at the last look before its use, not \
                 700",
                at.display()
            ),
        };
        let why = format!("its run state is not admitted, so nothing in it is reaped: {refusal}");
        assert!(tree.exists(), "{sibling}");
        let kept = swept.kept().iter().map(|kept| (&kept.path, &kept.reason));
        let expected = KeptReason::Hands(why);
        assert_eq!(
            kept.collect::<Vec<_>>(),
            [(&sessions, &expected)],
            "{sibling}"
        );
        assert_eq!(fixture.store.tree_sweeps().unwrap(), vec![], "{sibling}");
    }
}
