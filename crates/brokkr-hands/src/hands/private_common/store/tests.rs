//! The store's own refusals and filters, read without a full promotion:
//! the packed-refs filter, the HEAD readers, the symbolic-ref walk, the
//! worktree inventory, and an in-place resync after a host commit.

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};

use super::*;
use crate::hands::private_common::errors::CleanupReason;
use crate::hands::private_common::slice2_tests::{git_ok, LinkedPair};

fn not_found() -> String {
    std::io::Error::from(rustix::io::Errno::NOENT).to_string()
}

fn scope_at(git_dir: &Path) -> GitScope {
    GitScope {
        workspace: git_dir.join("workspace"),
        git_dir: git_dir.to_path_buf(),
        common_dir: git_dir.to_path_buf(),
    }
}

#[test]
fn packed_refs_keep_headers_owned_refs_and_only_their_peeled_lines() {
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
        "malformed".to_string(),
        format!("^{}", oid('6')),
    ];
    fs::write(common.join("packed-refs"), lines.join("\n") + "\n").unwrap();

    stage_filtered_packed_refs(&common, &store, Some("refs/heads/mine"), Some("run-1")).unwrap();

    let kept = [&lines[0], &lines[1], &lines[2], &lines[5]];
    let expected: String = kept.iter().map(|line| format!("{line}\n")).collect();
    assert_eq!(
        fs::read_to_string(store.join("packed-refs")).unwrap(),
        expected
    );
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
            cause: not_found(),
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
            cause: not_found(),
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
    let evil = pair.scope.common_dir.join("info/evil");
    fs::create_dir_all(evil.parent().unwrap()).unwrap();
    symlink("/etc/passwd", &evil).unwrap();
    assert_eq!(
        staged.resync_from_host(&pair.scope).unwrap_err(),
        StoreError::SymlinkInSource { path: evil }
    );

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
