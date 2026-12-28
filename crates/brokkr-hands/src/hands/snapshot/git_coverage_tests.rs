use super::*;
use std::os::unix::fs::symlink;

#[test]
fn git_snapshot_edge_cases_cover_fifo_marker_noncanonical_head_and_missing_entry() {
    let dir = tempfile::tempdir().unwrap();

    // 1. FIFO at .git hits the `else` branch in record_git_marker.
    let fifo_work = dir.path().join("fifo-work");
    fs::create_dir(&fifo_work).unwrap();
    let status = std::process::Command::new("mkfifo")
        .arg(fifo_work.join(".git"))
        .status()
        .unwrap();
    assert!(status.success());
    let mut entries = BTreeMap::new();
    snapshot_local_dot_git_pointer(&fifo_work, &mut entries).unwrap();
    assert!(entries.contains_key(&SnapshotKey::GitMarker(fifo_work.join(".git"))));

    // 2. Non-canonical git_dir in snapshot_explicit_git_dirs returns error.
    let real_git = dir.path().join("real-git");
    fs::create_dir(&real_git).unwrap();
    let link_git = dir.path().join("link-git");
    symlink(&real_git, &link_git).unwrap();
    assert!(snapshot_explicit_git_dirs(&link_git, &real_git, &mut entries).is_err());

    // 3. is_nested_worktree_index with non-"worktrees" two-part path.
    assert!(!is_nested_worktree_index(
        Path::new("other/wt1"),
        OsStr::new("index")
    ));
    assert!(is_nested_worktree_index(
        Path::new("worktrees/wt1"),
        OsStr::new("index")
    ));

    // 4. record_worktree_head when HEAD is a symlink (non-regular file).
    let sym_git = dir.path().join("sym-head-git");
    fs::create_dir(&sym_git).unwrap();
    symlink("refs/heads/main", sym_git.join("HEAD")).unwrap();
    let mut head_entries = BTreeMap::new();
    assert_eq!(
        record_worktree_head(&sym_git, &mut head_entries).unwrap(),
        None
    );
    assert!(head_entries.contains_key(&SnapshotKey::GitWorktree(PathBuf::from("HEAD"))));

    // 5. record_git_entry on a nonexistent path returns Ok(()).
    let mut missing_entries = BTreeMap::new();
    record_git_entry(
        &dir.path().join("does-not-exist"),
        SnapshotKey::GitWorktree,
        Path::new("does-not-exist"),
        true,
        &mut missing_entries,
    )
    .unwrap();
    assert!(missing_entries.is_empty());

    // 6. snapshot_dot_git_marker treats a file that vanished after metadata as absent.
    let vanished_file = dir.path().join("vanished.git");
    fs::write(&vanished_file, "gitdir: /tmp/x\n").unwrap();
    let vanished_meta = fs::symlink_metadata(&vanished_file).unwrap();
    fs::remove_file(&vanished_file).unwrap();
    snapshot_dot_git_marker(
        dir.path(),
        &vanished_file,
        &vanished_meta,
        &mut missing_entries,
    )
    .unwrap();
    assert!(missing_entries.is_empty());
}
