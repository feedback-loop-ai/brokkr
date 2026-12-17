//! The host index merge a promotion prepares, under a `git` that refuses
//! or vanishes at one step, and an anchor promoted with no branch move.

use super::*;
use crate::hands::private_common::slice2_tests::{commit_in_private_wt, git_ok, LinkedPair};

fn not_found() -> String {
    std::io::Error::from(rustix::io::Errno::NOENT).to_string()
}

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(ToString::to_string).collect()
}

/// Stage `wt-a`, commit one file in its private store, and return the
/// store with the seat's tip.
fn staged_commit(pair: &LinkedPair) -> (SeatGitStore, String) {
    let staged = pair.stage(None);
    let wt_store = staged.store_path().join("worktrees/wt-a");
    commit_in_private_wt(&pair.wt_a, &wt_store, "seat.txt", "seat");
    let tip = git_ok(staged.store_path(), &["rev-parse", "refs/heads/branch-a"]);
    (staged, tip)
}

/// Promote under `shim` and return the refusal the kept store carries,
/// removing the kept store.
fn refusal_under(pair: &LinkedPair, shim: &Path, staged: SeatGitStore) -> StoreError {
    let kept = *promote_seat_commits_with(shim.to_str().unwrap(), staged, &pair.scope).unwrap_err();
    let KeptStore::Reclaimed { problem, path, .. } = kept else {
        panic!("expected a reclaimed store, got {kept:?}");
    };
    std::fs::remove_dir_all(path).unwrap();
    problem
}

#[test]
fn an_unborn_branch_merges_from_the_empty_tree_and_a_refused_hash_keeps_the_store() {
    let pair = LinkedPair::new();
    git_ok(&pair.main, &["update-ref", "-d", "refs/heads/branch-a"]);
    let (staged, _) = staged_commit(&pair);
    assert_eq!(staged.baseline(), None);
    let shim = pair.git_shim("hash-object", "echo refused >&2; exit 1");
    let common = pair.scope.common_dir.to_string_lossy().into_owned();

    assert_eq!(
        refusal_under(&pair, &shim, staged),
        StoreError::GitFailed {
            args: owned(&[
                "--git-dir",
                &common,
                "hash-object",
                "-t",
                "tree",
                "/dev/null"
            ]),
            stderr: "refused".into(),
        }
    );
    assert_eq!(pair.host_rev("refs/heads/branch-a"), "");
}

#[test]
fn a_git_gone_before_the_merge_or_the_refresh_refuses_with_its_step() {
    let pair = LinkedPair::new();
    let base = pair.host_rev("refs/heads/branch-a");
    let git_dir = pair.scope.git_dir.to_string_lossy().into_owned();
    let work_tree = pair.scope.workspace.to_string_lossy().into_owned();
    for (vanish_after, step) in [
        ("fetch --no-tags", &["read-tree", "-i", "-m"][..]),
        ("read-tree", &["update-index", "--refresh", "-q"][..]),
    ] {
        let (staged, tip) = staged_commit(&pair);
        let shim = pair.git_shim(vanish_after, "rm -f \"$0\"");
        let mut args = owned(&["--git-dir", &git_dir, "--work-tree", &work_tree]);
        args.extend(owned(step));
        if step[0] == "read-tree" {
            args.extend([base.clone(), tip]);
        }
        assert_eq!(
            refusal_under(&pair, &shim, staged),
            StoreError::CouldNotRun {
                program: shim.to_string_lossy().into_owned(),
                args,
                cause: not_found(),
            }
        );
        assert_eq!(pair.host_rev("refs/heads/branch-a"), base);
        for temp in git_ok(
            &pair.main,
            &["for-each-ref", "--format=%(refname)", "refs/brokkr/"],
        )
        .lines()
        {
            git_ok(&pair.main, &["update-ref", "-d", temp]);
        }
    }
}

#[test]
fn a_git_gone_at_the_ref_transaction_refuses_with_its_step() {
    let program = "/nonexistent/brokkr-git";
    assert_eq!(
        commit_ref_transaction(program, "common", &[]).unwrap_err(),
        StoreError::CouldNotRun {
            program: program.into(),
            args: owned(&[
                "--git-dir",
                "common",
                "update-ref",
                "-m",
                PROMOTION_MESSAGE,
                "--no-deref",
                "-z",
                "--stdin",
            ]),
            cause: not_found(),
        }
    );
}

/// Commission 1088b16 item 2: promotion's `update-index --refresh` never
/// runs a repository-configured clean filter against the live worktree.
fn filtered_seat_commit(
    pair: &LinkedPair,
    marker_name: &str,
) -> (SeatGitStore, String, PathBuf, String) {
    let staged = pair.stage(None);
    let wt_store = staged.store_path().join("worktrees/wt-a");
    std::fs::write(pair.wt_a.join(".gitattributes"), "asset.bin filter=z\n").unwrap();
    commit_in_private_wt(&pair.wt_a, &wt_store, "asset.bin", "seat-asset");
    let tip = git_ok(staged.store_path(), &["rev-parse", "refs/heads/branch-a"]);
    let marker = pair.root.join(marker_name);
    let clean = format!("sh -c 'touch \"{}\"; cat'", marker.display());
    (staged, tip, marker, clean)
}

#[test]
fn promotion_index_refresh_never_runs_a_configured_content_filter() {
    let pair = LinkedPair::new();
    let (staged, tip, marker, clean) = filtered_seat_commit(&pair, "promotion-filter-marker");
    git_ok(&pair.main, &["config", "filter.z.clean", &clean]);

    let promoted = promote_seat_commits_with("git", staged, &pair.scope)
        .unwrap()
        .expect("the seat commit must promote");
    assert_eq!(promoted.to, tip);
    assert!(
        !marker.exists(),
        "promotion index refresh must not run the configured clean filter"
    );
    assert!(
        git_ok(&pair.wt_a, &["ls-files"])
            .lines()
            .any(|path| path == "asset.bin"),
        "the promoted host index must still contain the seat's file"
    );
}

/// Commission 1088b16 review promotion-filter-check-reads-other-config: the
/// filter check must read the same worktree config the refresh invocation
/// does, not the shared common directory's config alone.
#[test]
fn promotion_refresh_check_reads_the_worktree_config_the_refresh_sees() {
    let pair = LinkedPair::new();
    let (staged, tip, marker, clean) = filtered_seat_commit(&pair, "worktree-config-filter-marker");
    git_ok(&pair.main, &["config", "extensions.worktreeConfig", "true"]);
    std::fs::write(
        pair.scope.git_dir.join("config.worktree"),
        format!("[filter \"z\"]\n\tclean = \"{clean}\"\n"),
    )
    .unwrap();

    let promoted = promote_seat_commits_with("git", staged, &pair.scope)
        .unwrap()
        .expect("the seat commit must promote");
    assert_eq!(promoted.to, tip);
    assert!(
        !marker.exists(),
        "promotion index refresh must not run a worktree-configured clean filter"
    );
}

#[test]
fn an_anchor_after_an_unchanged_one_promotes_without_a_branch_move() {
    let pair = LinkedPair::new();
    let base = pair.host_rev("refs/heads/branch-a");
    let (keep, exact) = ("refs/forge/keep/run-idx/a", "refs/forge/run-idx");
    git_ok(&pair.main, &["update-ref", keep, &base]);
    git_ok(&pair.main, &["update-ref", exact, &base]);
    let staged = pair.stage(Some("run-idx"));
    let store = staged.store_path().to_path_buf();
    let tree = format!("{base}^{{tree}}");
    let anchor = git_ok(&store, &["commit-tree", "-p", &base, "-m", "anchor", &tree]);
    git_ok(&store, &["update-ref", exact, &anchor]);

    assert_eq!(promote_seat_commits(staged, &pair.scope).unwrap(), None);

    assert_eq!(pair.host_rev(exact), anchor);
    assert_eq!(pair.host_rev(keep), base);
    assert_eq!(pair.host_rev("refs/heads/branch-a"), base);
    assert!(!store.exists());
}
