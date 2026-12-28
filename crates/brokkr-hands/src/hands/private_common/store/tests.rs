//! The store's own refusals and filters, read without a full promotion:
//! the packed-refs filter, the default branch's read copies, the HEAD
//! readers, the symbolic-ref walk, the worktree inventory, and an in-place
//! resync after a host commit.

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};

use super::*;
use crate::hands::private_common::errors::CleanupReason;
use crate::hands::private_common::promote_seat_commits;
use crate::hands::private_common::slice2_tests::{
    commit_in_private_wt, git_ok, run_in_private_wt, LinkedPair,
};

fn git_not_found() -> String {
    "git could not start: entity not found".to_string()
}

fn scope_at(git_dir: &Path) -> GitScope {
    GitScope {
        workspace: git_dir.join("workspace"),
        git_dir: git_dir.to_path_buf(),
        common_dir: git_dir.to_path_buf(),
    }
}

/// Plants a symlink in the shared `info/` directory and proves a resync of
/// `staged` refuses it, returning the planted path.
fn a_resync_refuses_an_info_symlink(pair: &LinkedPair, staged: &mut SeatGitStore) -> PathBuf {
    let evil = pair.scope.common_dir.join("info/evil");
    fs::create_dir_all(evil.parent().unwrap()).unwrap();
    symlink("/etc/passwd", &evil).unwrap();
    assert_eq!(
        staged.resync_from_host(&pair.scope).unwrap_err(),
        StoreError::SymlinkInSource { path: evil.clone() }
    );
    evil
}

#[test]
fn packed_refs_keep_headers_staged_refs_and_only_their_peeled_lines() {
    let dir = tempfile::tempdir().unwrap();
    let (common, store) = (dir.path().join("common"), dir.path().join("store"));
    fs::create_dir_all(&common).unwrap();
    fs::create_dir_all(&store).unwrap();
    let oid = |digit: char| digit.to_string().repeat(40);
    let lines = [
        "# pack-refs with: peeled fully-peeled sorted".to_string(),
        format!("{} refs/heads/mine", oid('1')),
        format!("^{}", oid('2')),
        format!("{} refs/heads/other", oid('3')),
        format!("^{}", oid('4')),
        format!("{} refs/forge/run-1", oid('5')),
        format!("{} refs/remotes/origin/main", oid('7')),
        "malformed".to_string(),
        format!("^{}", oid('6')),
    ];
    fs::write(common.join("packed-refs"), lines.join("\n") + "\n").unwrap();
    let staged = StagedRefs {
        owned_branch: Some("refs/heads/mine"),
        run_id: Some("run-1"),
        default_branch: Some("main".into()),
    };

    stage_filtered_packed_refs(&common, &store, &staged).unwrap();

    let kept = [&lines[0], &lines[1], &lines[2], &lines[5], &lines[6]];
    let expected: String = kept.iter().map(|line| format!("{line}\n")).collect();
    assert_eq!(
        fs::read_to_string(store.join("packed-refs")).unwrap(),
        expected
    );
    // A shared `HEAD` that names no branch names no default to copy.
    let headless = StagedRefs {
        default_branch: None,
        ..staged
    };
    assert!(!headless.holds("refs/remotes/origin/main"));
}

/// The default branch and one remote's copy of it, loose, and another
/// remote's, packed, read back inside the box; another remote branch and a
/// sibling's stay absent, and the seat's move of the default branch is
/// discarded while its own branch promotes.
#[test]
fn the_default_branch_and_its_remote_copies_read_back_but_never_promote() {
    let pair = LinkedPair::new();
    let base = pair.host_rev("refs/heads/main");
    for reference in ["refs/remotes/upstream/main", "refs/remotes/origin/topic"] {
        git_ok(&pair.main, &["update-ref", reference, &base]);
    }
    git_ok(&pair.main, &["pack-refs", "--all"]);
    fs::write(pair.main.join("main.txt"), "main\n").unwrap();
    git_ok(&pair.main, &["add", "main.txt"]);
    git_ok(&pair.main, &["commit", "-q", "-m", "main moves on"]);
    let tip = pair.host_rev("refs/heads/main");
    git_ok(
        &pair.main,
        &["update-ref", "refs/remotes/origin/main", &tip],
    );

    let staged = pair.stage(None);
    let wt_store = staged.store_path().join("worktrees/wt-a");
    let seat = |args: &[&str]| run_in_private_wt(&pair.wt_a, &wt_store, args);
    assert_eq!(seat(&["rev-parse", "main"]), tip);
    assert_eq!(seat(&["rev-parse", "origin/main"]), tip);
    assert_eq!(seat(&["rev-parse", "upstream/main"]), base);
    assert_eq!(seat(&["merge-base", "HEAD", "origin/main"]), base);
    assert_eq!(seat(&["for-each-ref", "--format=%(refname)"]), "refs/heads/branch-a\nrefs/heads/main\nrefs/remotes/origin/main\nrefs/remotes/upstream/main");

    seat(&["update-ref", "refs/heads/main", &base]);
    commit_in_private_wt(&pair.wt_a, &wt_store, "work.txt", "seat work");
    let promoted = promote_seat_commits(staged, &pair.scope).unwrap().unwrap();
    assert_eq!(promoted.reference, "refs/heads/branch-a");
    assert_eq!(pair.host_rev("refs/heads/main"), tip);
}

#[test]
fn a_head_that_is_not_a_regular_file_names_no_branch() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("elsewhere"), "ref: refs/heads/sibling\n").unwrap();
    symlink("elsewhere", dir.path().join("HEAD")).unwrap();
    assert_eq!(head_symref_target(dir.path()), None);
}

#[test]
fn a_detached_head_that_is_no_commit_id_is_no_branch_even_for_a_gate() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("HEAD"), "not an object id\n").unwrap();
    let scope = scope_at(dir.path());
    assert_eq!(
        checked_out_head("git", &scope, BranchPolicy::AllowDetached).unwrap_err(),
        StoreError::NoBranch {
            workspace: scope.workspace,
        }
    );
}

#[test]
fn a_git_that_cannot_start_refuses_the_symbolic_ref_read() {
    let program = "/nonexistent/brokkr-git";
    let args = ["--git-dir", "common", "symbolic-ref", "--quiet", "HEAD"];
    assert_eq!(
        resolve_symbolic_ref(program, "common", "HEAD").unwrap_err(),
        StoreError::CouldNotRun {
            program: program.into(),
            args: args.iter().map(ToString::to_string).collect(),
            cause: git_not_found(),
        }
    );
}

/// Git resolves a whole chain in one `symbolic-ref` and refuses one deeper
/// than its own limit, so only a ref store rewritten during the walk keeps
/// answering; the walk stops at its bound rather than following it.
#[test]
fn a_symbolic_ref_that_keeps_answering_stops_at_the_depth_bound() {
    let dir = tempfile::tempdir().unwrap();
    let spinning = dir.path().join("spinning-git");
    fs::write(&spinning, "#!/bin/sh\necho refs/heads/spin\n").unwrap();
    fs::set_permissions(&spinning, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(dir.path().join("HEAD"), "ref: refs/heads/start\n").unwrap();
    let program = spinning.to_str().unwrap();

    let targets = |target| checkout_targets_ref(program, "common", dir.path(), target).unwrap();
    assert!(targets("refs/heads/spin"));
    assert!(!targets("refs/heads/elsewhere"));
}

#[test]
fn a_dangling_worktrees_symlink_refuses_the_inventory() {
    let dir = tempfile::tempdir().unwrap();
    let scope = scope_at(dir.path());
    let path = scope.common_dir.join("worktrees");
    symlink(dir.path().join("gone"), &path).unwrap();
    assert_eq!(
        other_checkout_on("git", &scope, "refs/heads/main").unwrap_err(),
        StoreError::WorktreeInventory {
            path,
            cause: std::io::Error::from(rustix::io::Errno::NOENT).to_string(),
        }
    );
}

#[test]
fn a_detached_gate_store_without_a_run_resyncs_in_place() {
    let pair = LinkedPair::new();
    git_ok(&pair.wt_a, &["checkout", "-q", "--detach"]);
    let mut staged =
        stage_seat_store_for_box(&pair.scope, None, BranchPolicy::AllowDetached).unwrap();
    let identity = staged.store_identity;
    git_ok(&pair.wt_a, &["commit", "-q", "--allow-empty", "-m", "host"]);
    let head = git_ok(&pair.wt_a, &["rev-parse", "HEAD"]);

    staged.resync_from_host(&pair.scope).unwrap();

    assert!(staged.is_detached());
    assert_eq!(staged.baseline(), Some(head.as_str()));
    assert_eq!(staged.anchor_baselines, BTreeMap::new());
    assert_eq!(dir_identity(staged.store_path()).unwrap(), identity);
}

#[test]
fn a_resync_refuses_a_replaced_store_and_a_symlink_in_the_shared_info() {
    let pair = LinkedPair::new();
    let mut staged =
        stage_seat_store_for_box(&pair.scope, Some("run-r"), BranchPolicy::RequireBranch).unwrap();
    a_resync_refuses_an_info_symlink(&pair, &mut staged);

    let store = staged.store_path().to_path_buf();
    let expected = staged.store_identity;
    fs::rename(&store, pair.root.join("moved-store")).unwrap();
    fs::create_dir(&store).unwrap();
    let found = dir_identity(&store).unwrap();
    assert_eq!(
        staged.resync_from_host(&pair.scope).unwrap_err(),
        StoreError::UnsafeReclaim {
            path: store.clone(),
            reason: CleanupReason::IdentityChanged { expected, found },
        }
    );
    fs::remove_dir(&store).unwrap();
}

/// A resync after a host commit that cleared the store and then failed to
/// stage it again left nothing a seat wrote: its store reads no moved
/// branch, so settlement reports no unpromoted commits. A later resync that
/// stages it reads a seat's commit as moved again.
#[test]
fn a_resync_that_fails_after_clearing_reads_no_moved_branch() {
    let pair = LinkedPair::new();
    let mut staged = pair.stage(Some("run-c"));
    git_ok(&pair.wt_a, &["commit", "-q", "--allow-empty", "-m", "host"]);
    let evil = a_resync_refuses_an_info_symlink(&pair, &mut staged);
    assert!(!staged.branch_moved());

    fs::remove_file(&evil).unwrap();
    staged.resync_from_host(&pair.scope).unwrap();
    let wt_store = staged.store_path().join("worktrees/wt-a");
    commit_in_private_wt(&pair.wt_a, &wt_store, "seat.txt", "seat");
    assert!(staged.branch_moved());
}
