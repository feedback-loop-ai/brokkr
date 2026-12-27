use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;

fn init_git_repo(dir: &Path) {
    for args in [
        &["init", "-q"][..],
        &["config", "user.name", "Test"][..],
        &["config", "user.email", "test@example.com"][..],
        &["config", "commit.gpgsign", "false"][..],
        &["config", "maintenance.auto", "false"][..],
        &["config", "gc.auto", "0"][..],
    ] {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
    fs::write(dir.join("tracked.txt"), "initial\n").unwrap();
    let status = Command::new("git")
        .args(["add", "tracked.txt"])
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success());
    let status = Command::new("git")
        .args(["commit", "-q", "-m", "init"])
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success());
}

fn make_fifo(path: &Path) {
    let status = Command::new("mkfifo").arg(path).status().unwrap();
    assert!(status.success(), "mkfifo failed for {}", path.display());
}

#[test]
fn snapshot_only_excludes_configured_paths_and_catches_unconfigured_work_and_forge_writes() {
    let dir = tempfile::tempdir().unwrap();
    init_git_repo(dir.path());
    let active_results = dir.path().join(".forge/results");
    fs::create_dir_all(dir.path().join(".forge")).unwrap();
    let before = snapshot_workspace_excluding(dir.path(), &[active_results.as_path()]).unwrap();

    // Active excluded path (.forge/results) is ignored while existing `.forge` ancestor stays monitored.
    fs::create_dir_all(&active_results).unwrap();
    fs::write(active_results.join("r.json"), "{}").unwrap();
    let after_allowed =
        snapshot_workspace_excluding(dir.path(), &[active_results.as_path()]).unwrap();
    assert_eq!(before.diff(&after_allowed), None);

    // Unconfigured `.forge/planted` and `.brokkr/work/untracked.txt` MUST trigger mutation!
    fs::write(dir.path().join(".forge/planted"), "sneaky").unwrap();
    fs::create_dir_all(dir.path().join(".brokkr/work")).unwrap();
    fs::write(dir.path().join(".brokkr/work/untracked.txt"), "sneaky").unwrap();
    let after_planted =
        snapshot_workspace_excluding(dir.path(), &[active_results.as_path()]).unwrap();
    let mutation = before
        .diff(&after_planted)
        .expect("writes outside configured excludes must trigger diff");
    assert!(mutation.added.contains(&PathBuf::from(".forge/planted")));
    assert!(mutation
        .added
        .contains(&PathBuf::from(".brokkr/work/untracked.txt")));

    // When `.brokkr/work` IS explicitly configured as excluded, it is ignored cleanly.
    let work_dir = dir.path().join(".brokkr/work");
    fs::remove_file(dir.path().join(".forge/planted")).unwrap();
    let before_with_work =
        snapshot_workspace_excluding(dir.path(), &[active_results.as_path(), work_dir.as_path()])
            .unwrap();
    fs::write(work_dir.join("scratch.txt"), "allowed").unwrap();
    let after_with_work =
        snapshot_workspace_excluding(dir.path(), &[active_results.as_path(), work_dir.as_path()])
            .unwrap();
    assert_eq!(before_with_work.diff(&after_with_work), None);
}

#[test]
fn snapshot_detects_empty_dirs_full_permission_bits_and_symlink_and_content_changes() {
    let dir = tempfile::tempdir().unwrap();
    init_git_repo(dir.path());
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::set_permissions(dir.path().join("src"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(
        dir.path().join("tracked.txt"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let base = snapshot_workspace(dir.path()).unwrap();

    // 1. Tracked file modification & deletion & untracked creation
    fs::write(dir.path().join("tracked.txt"), "mutated\n").unwrap();
    let mutation = base
        .diff(&snapshot_workspace(dir.path()).unwrap())
        .expect("tracked edit must trigger diff");
    assert_eq!(mutation.modified, vec![PathBuf::from("tracked.txt")]);
    assert!(mutation.to_string().contains("tracked.txt"));
    fs::write(dir.path().join("tracked.txt"), "initial\n").unwrap();
    assert_eq!(base.diff(&snapshot_workspace(dir.path()).unwrap()), None);

    fs::write(dir.path().join("sneaky.txt"), "evil").unwrap();
    let mutation = base
        .diff(&snapshot_workspace(dir.path()).unwrap())
        .expect("untracked file must trigger diff");
    assert_eq!(mutation.added, vec![PathBuf::from("sneaky.txt")]);
    fs::remove_file(dir.path().join("sneaky.txt")).unwrap();

    fs::remove_file(dir.path().join("tracked.txt")).unwrap();
    let mutation = base
        .diff(&snapshot_workspace(dir.path()).unwrap())
        .expect("deletion must trigger diff");
    assert_eq!(mutation.removed, vec![PathBuf::from("tracked.txt")]);
    fs::write(dir.path().join("tracked.txt"), "initial\n").unwrap();
    fs::set_permissions(
        dir.path().join("tracked.txt"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();

    // 2. Empty directory creation (mkdir -p planted/sub)
    fs::create_dir_all(dir.path().join("planted/sub")).unwrap();
    let mutation = base
        .diff(&snapshot_workspace(dir.path()).unwrap())
        .expect("empty directory creation must trigger diff");
    assert!(mutation.added.contains(&PathBuf::from("planted")));
    assert!(mutation.added.contains(&PathBuf::from("planted/sub")));
    fs::remove_dir_all(dir.path().join("planted")).unwrap();

    // 3. Non-executable file permission change (chmod 0600 -> 0666)
    fs::set_permissions(
        dir.path().join("tracked.txt"),
        fs::Permissions::from_mode(0o666),
    )
    .unwrap();
    let mutation = base
        .diff(&snapshot_workspace(dir.path()).unwrap())
        .expect("chmod 0600 -> 0666 must trigger diff");
    assert_eq!(mutation.modified, vec![PathBuf::from("tracked.txt")]);
    fs::set_permissions(
        dir.path().join("tracked.txt"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();

    // 4. Directory permission change (chmod 0755 -> 0700 on src)
    fs::set_permissions(dir.path().join("src"), fs::Permissions::from_mode(0o700)).unwrap();
    let mutation = base
        .diff(&snapshot_workspace(dir.path()).unwrap())
        .expect("chmod 0700 src must trigger diff");
    assert_eq!(mutation.modified, vec![PathBuf::from("src")]);
    fs::set_permissions(dir.path().join("src"), fs::Permissions::from_mode(0o755)).unwrap();

    // 5. Symlink creation
    symlink("tracked.txt", dir.path().join("alias.txt")).unwrap();
    let mutation = base
        .diff(&snapshot_workspace(dir.path()).unwrap())
        .expect("symlink must trigger diff");
    assert_eq!(mutation.added, vec![PathBuf::from("alias.txt")]);
    fs::remove_file(dir.path().join("alias.txt")).unwrap();
    assert_eq!(base.diff(&snapshot_workspace(dir.path()).unwrap()), None);
}

#[test]
fn snapshot_detects_git_hooks_head_move_and_linked_worktree_mutations() {
    let dir = tempfile::tempdir().unwrap();
    init_git_repo(dir.path());
    let before = snapshot_workspace(dir.path()).unwrap();

    // Read-only git status must NOT trigger a false positive.
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(before.diff(&snapshot_workspace(dir.path()).unwrap()), None);

    // 1. Planting `.git/hooks/pre-commit` MUST trigger mutation.
    let hook = dir.path().join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\necho pwned\n").unwrap();
    let mutation = before
        .diff(&snapshot_workspace(dir.path()).unwrap())
        .expect("planted .git/hooks/pre-commit must trigger diff");
    assert!(mutation
        .added
        .contains(&PathBuf::from("[git-worktree]/hooks/pre-commit")));
    fs::remove_file(&hook).unwrap();

    // 2. Empty commit / HEAD move (`git commit --allow-empty` + `git reset --soft HEAD~1`).
    assert!(Command::new("git")
        .args(["commit", "-q", "--allow-empty", "-m", "second"])
        .current_dir(dir.path())
        .status()
        .unwrap()
        .success());
    let after_commit = snapshot_workspace(dir.path()).unwrap();
    let mutation = before
        .diff(&after_commit)
        .expect("git commit --allow-empty must trigger diff");
    assert!(
        mutation
            .all_paths()
            .iter()
            .any(|p| p.starts_with(Path::new("[git-worktree]/refs"))),
        "expected [git-worktree]/refs mutation, got: {mutation:?}"
    );

    // `git reset --soft HEAD~1` from `after_commit` also moves refs.
    assert!(Command::new("git")
        .args(["reset", "-q", "--soft", "HEAD~1"])
        .current_dir(dir.path())
        .status()
        .unwrap()
        .success());
    let after_reset = snapshot_workspace(dir.path()).unwrap();
    assert!(
        after_commit.diff(&after_reset).is_some(),
        "git reset --soft HEAD~1 must trigger diff"
    );

    // 3. Linked git worktree detects HEAD/ref move and common-dir hook planting.
    let wt = dir.path().join("linked-wt");
    assert!(Command::new("git")
        .args([
            "worktree",
            "add",
            "-q",
            "-b",
            "wt-branch",
            wt.to_str().unwrap()
        ])
        .current_dir(dir.path())
        .status()
        .unwrap()
        .success());
    let wt_before = snapshot_workspace(&wt).unwrap();
    fs::write(dir.path().join(".git/hooks/post-checkout"), "#!/bin/sh\n").unwrap();
    let wt_after = snapshot_workspace(&wt).unwrap();
    assert!(
        wt_before.diff(&wt_after).is_some(),
        "linked worktree must detect common-dir hook mutation"
    );
}

#[test]
fn snapshot_hashes_gitignored_nested_gitignore_info_exclude_and_submodules() {
    let dir = tempfile::tempdir().unwrap();
    init_git_repo(dir.path());
    fs::write(dir.path().join(".gitignore"), ".env\ntarget/\n").unwrap();
    fs::create_dir_all(dir.path().join("hidden")).unwrap();
    fs::write(dir.path().join("hidden/.gitignore"), "*.secret\n").unwrap();
    fs::create_dir_all(dir.path().join(".git/info")).unwrap();
    fs::write(dir.path().join(".git/info/exclude"), "excluded.dat\n").unwrap();
    let nested = dir.path().join("submod");
    fs::create_dir_all(&nested).unwrap();
    init_git_repo(&nested);

    let before = snapshot_workspace(dir.path()).unwrap();

    fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
    fs::create_dir_all(dir.path().join("target")).unwrap();
    fs::write(dir.path().join("target/out"), "artifact").unwrap();
    fs::write(dir.path().join("hidden/leak.secret"), "payload").unwrap();
    fs::write(dir.path().join("excluded.dat"), "hidden").unwrap();
    fs::write(nested.join("tracked.txt"), "mutated-submodule\n").unwrap();

    let after = snapshot_workspace(dir.path()).unwrap();
    let mutation = before
        .diff(&after)
        .expect("gitignored and submodule mutations must be detected");
    assert!(mutation.added.contains(&PathBuf::from(".env")));
    assert!(mutation.added.contains(&PathBuf::from("target/out")));
    assert!(mutation
        .added
        .contains(&PathBuf::from("hidden/leak.secret")));
    assert!(mutation.added.contains(&PathBuf::from("excluded.dat")));
    assert!(mutation
        .modified
        .contains(&PathBuf::from("submod/tracked.txt")));
    let all = mutation.all_paths();
    assert!(all.contains(&Path::new(".env")));
    assert!(all.contains(&Path::new("submod/tracked.txt")));
}

#[test]
fn snapshot_handles_fifos_sockets_toctou_and_special_kind_tags() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe.fifo");
    make_fifo(&fifo);

    let sock_path = dir.path().join("ipc.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&sock_path).unwrap();

    // Direct walk records FIFO and socket without blocking.
    let snap = snapshot_workspace(dir.path()).unwrap();
    assert!(matches!(
        snap.entries
            .get(&SnapshotKey::Workspace(PathBuf::from("pipe.fifo"))),
        Some(EntryDigest::Special {
            kind: SpecialKind::Fifo,
            ..
        })
    ));
    assert!(matches!(
        snap.entries
            .get(&SnapshotKey::Workspace(PathBuf::from("ipc.sock"))),
        Some(EntryDigest::Special {
            kind: SpecialKind::Socket,
            ..
        })
    ));

    // TOCTOU race guard: calling `sha256_file` directly on a FIFO (as if swapped
    // after `symlink_metadata`) returns `NotRegularFile` immediately without blocking.
    let fifo_err = sha256_file(&fifo).unwrap_err();
    assert!(matches!(fifo_err, SnapshotError::NotRegularFile { .. }));

    // `O_NOFOLLOW` guard: calling `sha256_file` on a symlink fails immediately.
    let target = dir.path().join("real.txt");
    fs::write(&target, "data").unwrap();
    let link = dir.path().join("link.txt");
    symlink(&target, &link).unwrap();
    let link_err = sha256_file(&link).unwrap_err();
    assert!(matches!(link_err, SnapshotError::Io { .. }));

    // Removing the FIFO is detected as a mutation.
    fs::remove_file(&fifo).unwrap();
    let after = snapshot_workspace(dir.path()).unwrap();
    let mutation = snap.diff(&after).expect("FIFO removal must trigger diff");
    assert_eq!(mutation.removed, vec![PathBuf::from("pipe.fifo")]);

    // Cover all SpecialKind mappings and tags without libc::S_IFMT casts.
    assert_eq!(
        special_kind_from_flags([true, false, false, false]).tag(),
        "fifo"
    );
    assert_eq!(
        special_kind_from_flags([false, true, false, false]).tag(),
        "socket"
    );
    assert_eq!(
        special_kind_from_flags([false, false, true, false]).tag(),
        "block"
    );
    assert_eq!(
        special_kind_from_flags([false, false, false, true]).tag(),
        "char"
    );
    assert_eq!(
        special_kind_from_flags([false, false, false, false]).tag(),
        "special"
    );
}

#[test]
fn snapshot_works_in_plain_non_git_directory_and_refuses_non_directory() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "hello").unwrap();
    let before = snapshot_workspace(dir.path()).unwrap();
    fs::write(dir.path().join("b.txt"), "world").unwrap();
    let after = snapshot_workspace(dir.path()).unwrap();
    let mutation = before.diff(&after).expect("plain dir addition detected");
    assert_eq!(mutation.added, vec![PathBuf::from("b.txt")]);

    let missing = dir.path().join("does-not-exist");
    let err = snapshot_workspace(&missing).unwrap_err();
    assert!(matches!(err, SnapshotError::NotADirectory { .. }));
}

#[test]
fn snapshot_edge_cases_cover_excludes_truncation_and_git_pointer_forms() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    let outside = dir.path().join("outside");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let link_to_sub = dir.path().join("link-sub");
    std::os::unix::fs::symlink(root.join("sub"), &link_to_sub).unwrap();
    fs::write(root.join("sub/ignored.txt"), "x\n").unwrap();
    fs::write(root.join("keep.txt"), "ok\n").unwrap();

    // Exercise strip_prefix, canonicalize inside/outside, relative, and non-existent absolute excludes.
    let rel_excl = Path::new("rel-excl");
    let missing_abs = dir.path().join("does-not-exist");
    let snap = snapshot_workspace_excluding(
        &root,
        &[
            root.as_path(),
            &link_to_sub,
            &outside,
            rel_excl,
            &missing_abs,
        ],
    )
    .unwrap();
    assert!(!snap
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from("sub/ignored.txt"))));
    assert!(snap
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from("keep.txt"))));

    // Exercise >10 path truncation in TreeMutation Display.
    let before = snapshot_workspace(&root).unwrap();
    for i in 0..11 {
        fs::write(root.join(format!("extra-{i:02}.txt")), "x\n").unwrap();
    }
    let after = snapshot_workspace(&root).unwrap();
    let diff = before.diff(&after).unwrap();
    assert!(diff.to_string().contains("11 total"), "{diff}");

    // Exercise optional_symlink_metadata non-NotFound Io error (ENOTDIR via file/child).
    let enotdir = optional_symlink_metadata(&root.join("keep.txt/child")).unwrap_err();
    assert!(matches!(enotdir, SnapshotError::Io { .. }));

    // Exercise `.git` symlink, non-gitdir file, relative gitdir pointer, absolute/self commondir, and dir at HEAD.
    let g1 = dir.path().join("g-symlink");
    fs::create_dir_all(&g1).unwrap();
    std::os::unix::fs::symlink("/nonexistent/git", g1.join(".git")).unwrap();
    assert!(snapshot_workspace(&g1)
        .unwrap()
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from(".git"))));

    let g2 = dir.path().join("g-plain-file");
    fs::create_dir_all(&g2).unwrap();
    fs::write(g2.join(".git"), "not a pointer\n").unwrap();
    assert!(snapshot_workspace(&g2)
        .unwrap()
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from(".git"))));

    let g3 = dir.path().join("g-rel-wt");
    let wt_gitdir = g3.join("../wt-meta");
    let common_abs = dir.path().join("common-meta");
    fs::create_dir_all(&g3).unwrap();
    fs::create_dir_all(&wt_gitdir).unwrap();
    fs::create_dir_all(&common_abs).unwrap();
    fs::create_dir_all(wt_gitdir.join("HEAD")).unwrap();
    fs::write(g3.join(".git"), "gitdir: ../wt-meta\n").unwrap();
    fs::write(
        wt_gitdir.join("commondir"),
        format!("{}\n", common_abs.display()),
    )
    .unwrap();
    fs::write(common_abs.join("config"), "[core]\n").unwrap();
    let s3 = snapshot_workspace(&g3).unwrap();
    assert!(s3
        .entries
        .contains_key(&SnapshotKey::GitWorktree(PathBuf::from("HEAD"))));
    assert!(s3
        .entries
        .contains_key(&SnapshotKey::GitCommon(PathBuf::from("config"))));

    // Self-referential commondir (resolved == git_dir) returns None.
    fs::write(wt_gitdir.join("commondir"), ".\n").unwrap();
    let s4 = snapshot_workspace(&g3).unwrap();
    assert!(!s4
        .entries
        .contains_key(&SnapshotKey::GitCommon(PathBuf::from("config"))));

    // Nonexistent commondir target (!resolved.is_dir()) returns None.
    fs::write(wt_gitdir.join("commondir"), "missing-common\n").unwrap();
    let s5 = snapshot_workspace(&g3).unwrap();
    assert!(!s5
        .entries
        .contains_key(&SnapshotKey::GitCommon(PathBuf::from("config"))));
}

fn run_git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} in {}", dir.display());
}

#[test]
fn snapshot_separates_workspace_and_git_key_spaces_in_linked_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let main_repo = dir.path().join("main");
    let wt = dir.path().join("wt");
    fs::create_dir_all(&main_repo).unwrap();
    init_git_repo(&main_repo);
    run_git(&main_repo, &["pack-refs", "--all"]);
    run_git(
        &main_repo,
        &["worktree", "add", "-q", "-b", "wt-a", wt.to_str().unwrap()],
    );

    // Real tracked files literally named `.git-worktree/HEAD` and `.git-common/config`.
    fs::create_dir_all(wt.join(".git-worktree")).unwrap();
    fs::create_dir_all(wt.join(".git-common")).unwrap();
    fs::write(wt.join(".git-worktree/HEAD"), "real-file-v1\n").unwrap();
    fs::write(wt.join(".git-common/config"), "real-config-v1\n").unwrap();
    run_git(&wt, &["add", ".git-worktree/HEAD", ".git-common/config"]);
    run_git(&wt, &["commit", "-q", "-m", "add colliding names"]);

    let before = snapshot_workspace(&wt).unwrap();
    assert!(before
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from(".git-worktree/HEAD"))));
    assert!(before
        .entries
        .contains_key(&SnapshotKey::GitWorktree(PathBuf::from("HEAD"))));
    assert!(before
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from(".git-common/config"))));
    assert!(before
        .entries
        .contains_key(&SnapshotKey::GitCommon(PathBuf::from("config"))));

    // Mutating the real `.git-worktree/HEAD` file MUST trigger mutation.
    fs::write(wt.join(".git-worktree/HEAD"), "mutated-real-file\n").unwrap();
    let after = snapshot_workspace(&wt).unwrap();
    let mutation = before
        .diff(&after)
        .expect("mutating real .git-worktree/HEAD must trigger diff");
    assert_eq!(mutation.modified, vec![PathBuf::from(".git-worktree/HEAD")]);
}

fn add_worktree_branch(repo: &Path, branch: &str, dest: &Path, start_point: Option<&str>) {
    let mut args = vec![
        "worktree",
        "add",
        "-q",
        "-b",
        branch,
        dest.to_str().unwrap(),
    ];
    if let Some(rev) = start_point {
        args.push(rev);
    }
    run_git(repo, &args);
}

fn write_gitfile_and_head(wt: &Path, wt_gitdir: &Path, head_contents: &str) {
    fs::write(
        wt.join(".git"),
        format!("gitdir: {}\n", wt_gitdir.display()),
    )
    .unwrap();
    fs::write(wt_gitdir.join("HEAD"), head_contents).unwrap();
}

fn setup_linked_fixture(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let wt = root.join("wt");
    let wt_gitdir = root.join("wt-gitdir");
    let common_dir = root.join("common-dir");
    for d in [&wt, &wt_gitdir, &common_dir] {
        fs::create_dir_all(d).unwrap();
    }
    write_gitfile_and_head(&wt, &wt_gitdir, "ref: refs/heads/main\n");
    fs::write(
        wt_gitdir.join("commondir"),
        format!("{}\n", common_dir.display()),
    )
    .unwrap();
    (wt, wt_gitdir, common_dir)
}

#[test]
fn snapshot_scopes_linked_worktree_refs_against_sibling_commits_and_catches_own_and_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let main_repo = dir.path().join("main");
    let wt_a = dir.path().join("wt-a");
    let wt_b = dir.path().join("wt-b");
    fs::create_dir_all(&main_repo).unwrap();
    init_git_repo(&main_repo);
    add_worktree_branch(&main_repo, "branch-a", &wt_a, None);
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            wt_b.to_str().unwrap(),
        ],
    );
    // Capture `before` while `branch-a` is still a LOOSE ref.
    let before = snapshot_workspace(&wt_a).unwrap();
    assert!(before
        .entries
        .contains_key(&SnapshotKey::GitBranchRef(b"refs/heads/branch-a".to_vec())));

    // Packing refs with the SAME OID (loose -> packed) MUST produce an empty diff.
    run_git(&main_repo, &["pack-refs", "--all"]);
    assert!(
        !main_repo.join(".git/refs/heads/branch-a").exists(),
        "branch-a must be packed after git pack-refs --all"
    );
    let after_pack = snapshot_workspace(&wt_a).unwrap();
    assert_eq!(
        before.diff(&after_pack),
        None,
        "loose-to-packed ref transition with unchanged OID must not trigger false diff"
    );

    // (i) Sibling worktree commits on `other`, main moves its own branch, and a
    // sibling writes `refs/forge/other-run` + packs refs: MUST NOT trigger diff.
    fs::write(wt_b.join("sibling.txt"), "sibling work\n").unwrap();
    run_git(&wt_b, &["add", "sibling.txt"]);
    run_git(&wt_b, &["commit", "-q", "-m", "sibling commit"]);
    run_git(
        &main_repo,
        &["update-ref", "refs/forge/other-run", "refs/heads/other"],
    );
    run_git(&main_repo, &["commit", "-q", "--allow-empty", "-m", "main"]);
    run_git(&main_repo, &["pack-refs", "--all"]);
    let after_sibling = snapshot_workspace(&wt_a).unwrap();
    assert_eq!(
        before.diff(&after_sibling),
        None,
        "concurrent sibling worktree commits/refs must not trigger false diff"
    );

    // (ii-a) Planting a hook in common `hooks/` MUST trigger diff.
    let hook = main_repo.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    let after_hook = snapshot_workspace(&wt_a).unwrap();
    let hook_diff = before
        .diff(&after_hook)
        .expect("hook planted in common hooks/ must trigger diff");
    assert!(hook_diff
        .added
        .contains(&PathBuf::from("[git-common]/hooks/pre-commit")));
    fs::remove_file(&hook).unwrap();

    // (ii-b) Moving THIS worktree's own branch (packed -> loose with new OID) MUST trigger diff.
    run_git(&wt_a, &["commit", "-q", "--allow-empty", "-m", "own move"]);
    let after_own = snapshot_workspace(&wt_a).unwrap();
    let own_diff = before
        .diff(&after_own)
        .expect("moving this worktree's own branch must trigger diff");
    assert_eq!(
        own_diff.modified,
        vec![PathBuf::from("[git-ref]/refs/heads/branch-a")]
    );
}

#[test]
fn snapshot_detects_linked_worktree_packed_ref_move_and_symref_edges() {
    let dir = tempfile::tempdir().unwrap();
    let main_repo = dir.path().join("main");
    let wt_a = dir.path().join("wt-a");
    fs::create_dir_all(&main_repo).unwrap();
    init_git_repo(&main_repo);
    add_worktree_branch(&main_repo, "branch-a", &wt_a, None);
    // Moving THIS worktree's own packed ref line in `packed-refs` MUST trigger diff.
    run_git(&main_repo, &["pack-refs", "--all"]);
    let packed_before = snapshot_workspace(&wt_a).unwrap();
    let packed_path = main_repo.join(".git/packed-refs");
    let packed_text = fs::read_to_string(&packed_path).unwrap();
    let mutated_packed = packed_text
        .lines()
        .map(|line| {
            if line.ends_with(" refs/heads/branch-a") {
                "0000000000000000000000000000000000000001 refs/heads/branch-a".to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(&packed_path, mutated_packed).unwrap();
    let packed_after = snapshot_workspace(&wt_a).unwrap();
    let packed_diff = packed_before
        .diff(&packed_after)
        .expect("rewriting this worktree's packed-refs entry must trigger diff");
    assert_eq!(
        packed_diff.modified,
        vec![PathBuf::from("[git-ref]/refs/heads/branch-a")]
    );

    // Deleting the branch ref entirely MUST trigger removal diff.
    let stripped_packed = packed_text
        .lines()
        .filter(|line| !line.ends_with(" refs/heads/branch-a"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(&packed_path, stripped_packed).unwrap();
    let deleted_after = snapshot_workspace(&wt_a).unwrap();
    let deleted_diff = packed_before
        .diff(&deleted_after)
        .expect("deleting this worktree's branch ref must trigger diff");
    assert_eq!(
        deleted_diff.removed,
        vec![PathBuf::from("[git-ref]/refs/heads/branch-a")]
    );

    // Also cover detached HEAD, symref, gitdir, and packed-refs raw-byte parser edges.
    assert_eq!(parse_symref_target(b"deadbeef\n"), None);
    assert_eq!(parse_symref_target(b"ref:   \n"), None);
    assert_eq!(parse_symref_target(b"ref: ../escape\n"), None);
    assert_eq!(
        parse_symref_target(b"ref: refs/heads/main\n"),
        Some(b"refs/heads/main".to_vec())
    );
    assert_eq!(
        parse_symref_target(b"ref: refs/heads/br-\xff\n"),
        Some(b"refs/heads/br-\xff".to_vec())
    );
    assert_eq!(parse_gitdir_bytes(dir.path(), b"gitdir:   \n"), None);
    assert_eq!(
        find_packed_ref_oid(
            b"# comment\n^peeled\nabc refs/heads/other\n",
            b"refs/heads/a"
        ),
        None
    );
    assert_eq!(
        find_packed_ref_oid(
            b"# pack-refs\n0123456789abcdef refs/heads/br-\xff\n",
            b"refs/heads/br-\xff"
        ),
        Some(b"0123456789abcdef".to_vec())
    );
}

#[test]
fn snapshot_records_root_and_exclusion_ancestor_directory_modes() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let work = repo.join(".brokkr/work");
    fs::create_dir_all(&work).unwrap();
    fs::set_permissions(&repo, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(repo.join(".brokkr"), fs::Permissions::from_mode(0o755)).unwrap();
    let before = snapshot_workspace_excluding(&repo, &[work.as_path()]).unwrap();

    // Writes inside excluded `.brokkr/work` stay ignored.
    fs::write(work.join("scratch.txt"), "ok\n").unwrap();
    assert_eq!(
        before.diff(&snapshot_workspace_excluding(&repo, &[work.as_path()]).unwrap()),
        None
    );

    // Changing `.brokkr` mode (0755 -> 0777) while `.brokkr/work` is excluded MUST trigger diff.
    fs::set_permissions(repo.join(".brokkr"), fs::Permissions::from_mode(0o777)).unwrap();
    let after_ancestor = snapshot_workspace_excluding(&repo, &[work.as_path()]).unwrap();
    let ancestor_diff = before
        .diff(&after_ancestor)
        .expect("chmod on exclusion ancestor .brokkr must trigger diff");
    assert_eq!(ancestor_diff.modified, vec![PathBuf::from(".brokkr")]);
    fs::set_permissions(repo.join(".brokkr"), fs::Permissions::from_mode(0o755)).unwrap();

    // Changing checkout root directory mode (0755 -> 0777) MUST trigger diff naming `.`.
    fs::set_permissions(&repo, fs::Permissions::from_mode(0o777)).unwrap();
    let after_root = snapshot_workspace_excluding(&repo, &[work.as_path()]).unwrap();
    let root_diff = before
        .diff(&after_root)
        .expect("chmod on checkout root must trigger diff");
    assert_eq!(root_diff.modified, vec![PathBuf::from(".")]);
    fs::set_permissions(&repo, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn snapshot_follows_symlinked_top_level_git_dir_and_rejects_fifo_or_symlink_commondir() {
    let dir = tempfile::tempdir().unwrap();
    let external_git = dir.path().join("external.git");
    let checkout = dir.path().join("checkout");
    fs::create_dir_all(&checkout).unwrap();
    init_git_repo(&checkout);
    fs::rename(checkout.join(".git"), &external_git).unwrap();
    symlink(&external_git, checkout.join(".git")).unwrap();

    let before = snapshot_workspace(&checkout).unwrap();
    assert!(before
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from(".git"))));
    assert!(before
        .entries
        .contains_key(&SnapshotKey::GitWorktree(PathBuf::from("HEAD"))));

    // Planting a hook inside the symlinked external Git directory MUST trigger diff.
    let hook = external_git.join("hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\necho pwned\n").unwrap();
    let after = snapshot_workspace(&checkout).unwrap();
    let diff = before
        .diff(&after)
        .expect("hook inside symlinked .git dir must trigger diff");
    assert!(diff
        .added
        .contains(&PathBuf::from("[git-worktree]/hooks/pre-commit")));

    // Dangling `gitdir:` pointer records `.git` file digest without failing.
    let dangling_ptr = dir.path().join("dangling-ptr");
    fs::create_dir_all(&dangling_ptr).unwrap();
    fs::write(
        dangling_ptr.join(".git"),
        "gitdir: /nonexistent/brokkr-wt
",
    )
    .unwrap();
    assert!(snapshot_workspace(&dangling_ptr)
        .unwrap()
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from(".git"))));

    // Non-symlink special `.git` (FIFO) records special digest without blocking.
    let fifo_repo = dir.path().join("fifo-git");
    fs::create_dir_all(&fifo_repo).unwrap();
    make_fifo(&fifo_repo.join(".git"));
    assert!(snapshot_workspace(&fifo_repo)
        .unwrap()
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from(".git"))));

    // Linked worktree with a FIFO `commondir` fails closed immediately without blocking.
    let wt_fifo = dir.path().join("wt-fifo");
    let wt_fifo_gitdir = dir.path().join("wt-fifo-gitdir");
    fs::create_dir_all(&wt_fifo).unwrap();
    fs::create_dir_all(&wt_fifo_gitdir).unwrap();
    fs::write(
        wt_fifo.join(".git"),
        format!("gitdir: {}\n", wt_fifo_gitdir.display()),
    )
    .unwrap();
    make_fifo(&wt_fifo_gitdir.join("commondir"));
    let err = snapshot_workspace(&wt_fifo).unwrap_err();
    assert!(
        matches!(err, SnapshotError::NotRegularFile { .. }),
        "FIFO commondir must fail closed with NotRegularFile, got: {err:?}"
    );

    // Symlink `commondir` fails closed via O_NOFOLLOW (non-NotFound Io error).
    fs::remove_file(wt_fifo_gitdir.join("commondir")).unwrap();
    symlink(&external_git, wt_fifo_gitdir.join("commondir")).unwrap();
    let link_err = snapshot_workspace(&wt_fifo).unwrap_err();
    assert!(
        matches!(link_err, SnapshotError::Io { .. }),
        "symlink commondir must fail closed via O_NOFOLLOW, got: {link_err:?}"
    );

    // Linked worktree gitdir with missing HEAD covers `record_worktree_head` None branch.
    let wt_nohead = dir.path().join("wt-nohead");
    let wt_nohead_gitdir = dir.path().join("wt-nohead-gitdir");
    let wt_nohead_common = dir.path().join("wt-nohead-common");
    fs::create_dir_all(&wt_nohead).unwrap();
    fs::create_dir_all(&wt_nohead_gitdir).unwrap();
    fs::create_dir_all(&wt_nohead_common).unwrap();
    fs::write(
        wt_nohead.join(".git"),
        format!("gitdir: {}\n", wt_nohead_gitdir.display()),
    )
    .unwrap();
    fs::write(
        wt_nohead_gitdir.join("commondir"),
        format!("{}\n", wt_nohead_common.display()),
    )
    .unwrap();
    let nohead_snap = snapshot_workspace(&wt_nohead).unwrap();
    assert!(!nohead_snap
        .entries
        .contains_key(&SnapshotKey::GitWorktree(PathBuf::from("HEAD"))));
}

#[test]
fn snapshot_follows_symlinked_checkout_root_mode() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target-repo");
    let link = dir.path().join("link-repo");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("file.txt"), "unchanged\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
    symlink(&target, &link).unwrap();

    let before = snapshot_workspace(&link).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o777)).unwrap();
    let after = snapshot_workspace(&link).unwrap();
    let diff = before
        .diff(&after)
        .expect("chmod on target root behind directory symlink must trigger diff");
    assert_eq!(diff.modified, vec![PathBuf::from(".")]);
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
}

// APFS on macOS rejects raw non-UTF-8 ref/path bytes with EILSEQ.
#[cfg(target_os = "linux")]
#[test]
fn snapshot_preserves_non_utf8_branch_and_gitdir_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();

    // 1. Linked worktree on a loose branch whose name contains a raw non-UTF-8 byte.
    let main_repo = dir.path().join("main");
    let wt = dir.path().join("wt");
    fs::create_dir_all(&main_repo).unwrap();
    init_git_repo(&main_repo);
    run_git(
        &main_repo,
        &["commit", "-q", "--allow-empty", "-m", "second"],
    );
    let first_oid = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD~1"])
            .current_dir(&main_repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let second_oid = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&main_repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    run_git(
        &main_repo,
        &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
    );
    let wt_gitdir = main_repo.join(".git/worktrees/wt");
    let non_utf8_ref: &[u8] = b"refs/heads/br-\xff";
    let loose_ref_path = main_repo.join(".git").join(OsStr::from_bytes(non_utf8_ref));
    fs::write(&loose_ref_path, first_oid.as_bytes()).unwrap();
    let mut head_bytes = b"ref: ".to_vec();
    head_bytes.extend_from_slice(non_utf8_ref);
    head_bytes.push(b'\n');
    fs::write(wt_gitdir.join("HEAD"), &head_bytes).unwrap();

    let before_branch = snapshot_workspace(&wt).unwrap();
    assert!(before_branch
        .entries
        .contains_key(&SnapshotKey::GitBranchRef(non_utf8_ref.to_vec())));
    // Move the non-UTF-8 branch between two commits with identical trees.
    fs::write(&loose_ref_path, second_oid.as_bytes()).unwrap();
    let after_branch = snapshot_workspace(&wt).unwrap();
    let branch_diff = before_branch
        .diff(&after_branch)
        .expect("moving non-UTF-8 branch between identical-tree commits must trigger diff");
    assert_eq!(
        branch_diff.modified,
        vec![Path::new("[git-ref]").join(OsStr::from_bytes(non_utf8_ref))]
    );

    // 2. External gitdir whose directory name contains a raw non-UTF-8 byte.
    let non_utf8_gitdir = dir.path().join(OsStr::from_bytes(b"ext-gitdir-\xff"));
    let checkout = dir.path().join("checkout-non-utf8");
    fs::create_dir_all(&checkout).unwrap();
    init_git_repo(&checkout);
    fs::rename(checkout.join(".git"), &non_utf8_gitdir).unwrap();
    let mut gitfile_bytes = b"gitdir: ".to_vec();
    gitfile_bytes.extend_from_slice(non_utf8_gitdir.as_os_str().as_bytes());
    gitfile_bytes.push(b'\n');
    fs::write(checkout.join(".git"), &gitfile_bytes).unwrap();

    let before_ext = snapshot_workspace(&checkout).unwrap();
    fs::write(
        non_utf8_gitdir.join("hooks/pre-commit"),
        "#!/bin/sh\nexit 1\n",
    )
    .unwrap();
    let after_ext = snapshot_workspace(&checkout).unwrap();
    let ext_diff = before_ext
        .diff(&after_ext)
        .expect("hook inside non-UTF-8 gitdir must trigger diff");
    assert_eq!(
        ext_diff.added,
        vec![PathBuf::from("[git-worktree]/hooks/pre-commit")]
    );
}

#[test]
fn snapshot_follows_symlinked_gitfile_and_handles_dangling_or_fifo_dot_git() {
    let dir = tempfile::tempdir().unwrap();

    // Top-level `.git` symlink pointing to a regular gitfile (plus dangling and FIFO targets).
    let sym_checkout = dir.path().join("sym-gitfile-checkout");
    let sym_gitdir = dir.path().join("sym-gitdir");
    let ext_gitfile = dir.path().join("external.gitfile");
    fs::create_dir_all(&sym_checkout).unwrap();
    init_git_repo(&sym_checkout);
    fs::rename(sym_checkout.join(".git"), &sym_gitdir).unwrap();
    fs::write(&ext_gitfile, format!("gitdir: {}\n", sym_gitdir.display())).unwrap();
    symlink(&ext_gitfile, sym_checkout.join(".git")).unwrap();

    let before_sym = snapshot_workspace(&sym_checkout).unwrap();
    assert!(matches!(
        before_sym
            .entries
            .get(&SnapshotKey::Workspace(PathBuf::from(".git"))),
        Some(EntryDigest::Symlink { .. })
    ));
    fs::write(sym_gitdir.join("hooks/pre-push"), "#!/bin/sh\nexit 1\n").unwrap();
    let after_sym = snapshot_workspace(&sym_checkout).unwrap();
    let sym_diff = before_sym
        .diff(&after_sym)
        .expect("hook inside gitdir reached via symlinked gitfile must trigger diff");
    assert_eq!(
        sym_diff.added,
        vec![PathBuf::from("[git-worktree]/hooks/pre-push")]
    );

    // Dangling `.git` symlink and `.git` symlink to FIFO record symlink without failing/blocking.
    let dangling = dir.path().join("dangling-dot-git");
    fs::create_dir_all(&dangling).unwrap();
    symlink(dir.path().join("missing-target"), dangling.join(".git")).unwrap();
    assert!(snapshot_workspace(&dangling)
        .unwrap()
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from(".git"))));

    let fifo_target = dir.path().join("target.fifo");
    make_fifo(&fifo_target);
    let sym_fifo = dir.path().join("sym-fifo-dot-git");
    fs::create_dir_all(&sym_fifo).unwrap();
    symlink(&fifo_target, sym_fifo.join(".git")).unwrap();
    assert!(snapshot_workspace(&sym_fifo)
        .unwrap()
        .entries
        .contains_key(&SnapshotKey::Workspace(PathBuf::from(".git"))));
}

// APFS on macOS rejects raw non-UTF-8 directory bytes with EILSEQ.
#[cfg(target_os = "linux")]
#[test]
fn snapshot_records_commondir_identity_and_unborn_branch_and_disambiguates_display_paths() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let wt = dir.path().join("wt");
    let wt_gitdir = dir.path().join("wt-gitdir");
    let common_a = dir.path().join(OsStr::from_bytes(b"common-a-\xfe"));
    let common_b = dir.path().join(OsStr::from_bytes(b"common-b-\xff"));
    for d in [&wt, &wt_gitdir, &common_a, &common_b] {
        fs::create_dir_all(d).unwrap();
    }
    write_gitfile_and_head(&wt, &wt_gitdir, "ref: refs/heads/unborn\n");
    let mut common_a_bytes = common_a.as_os_str().as_bytes().to_vec();
    common_a_bytes.push(b'\n');
    fs::write(wt_gitdir.join("commondir"), &common_a_bytes).unwrap();
    for common in [&common_a, &common_b] {
        fs::create_dir_all(common.join("hooks")).unwrap();
        fs::create_dir_all(common.join("info")).unwrap();
        fs::write(common.join("config"), "[core]\n").unwrap();
        fs::write(common.join("info/exclude"), "*.tmp\n").unwrap();
        fs::write(common.join("hooks/pre-commit"), "#!/bin/sh\n").unwrap();
    }
    // Also place a tracked workspace file literally named `.git-common/config`.
    fs::create_dir_all(wt.join(".git-common")).unwrap();
    fs::write(wt.join(".git-common/config"), "workspace-file\n").unwrap();

    // Unborn branch with no `packed-refs` succeeds without inserting a GitBranchRef entry.
    let before = snapshot_workspace(&wt).unwrap();
    assert!(before
        .entries
        .contains_key(&SnapshotKey::GitWorktree(PathBuf::from("commondir"))));
    assert!(!before
        .entries
        .contains_key(&SnapshotKey::GitBranchRef(b"refs/heads/unborn".to_vec())));

    // Retargeting `commondir` from `common_a` to `common_b` (identical watched contents,
    // both with non-UTF-8 names) MUST still trigger a diff naming `[git-worktree]/commondir`.
    let mut common_b_bytes = common_b.as_os_str().as_bytes().to_vec();
    common_b_bytes.push(b'\n');
    fs::write(wt_gitdir.join("commondir"), &common_b_bytes).unwrap();
    let after_retarget = snapshot_workspace(&wt).unwrap();
    let retarget_diff = before
        .diff(&after_retarget)
        .expect("retargeting commondir between identical common dirs must trigger diff");
    assert_eq!(
        retarget_diff.modified,
        vec![PathBuf::from("[git-worktree]/commondir")]
    );

    // Mutating both workspace `.git-common/config` and real common `config` produces
    // two distinct display paths with zero collision in `TreeMutation::all_paths()`.
    fs::write(wt.join(".git-common/config"), "workspace-file-v2\n").unwrap();
    fs::write(common_b.join("config"), "[core]\n\tbare = false\n").unwrap();
    let after_both = snapshot_workspace(&wt).unwrap();
    let both_diff = after_retarget
        .diff(&after_both)
        .expect("mutating both workspace and common config must trigger diff");
    let paths = both_diff.all_paths();
    assert!(
        paths.contains(&Path::new(".git-common/config")),
        "{paths:?}"
    );
    assert!(
        paths.contains(&Path::new("[git-common]/config")),
        "{paths:?}"
    );
}

fn init_two_same_tree_commits(main_repo: &Path) -> (String, String) {
    fs::create_dir_all(main_repo).unwrap();
    init_git_repo(main_repo);
    let rev = |dir: &Path| {
        String::from_utf8(
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(dir)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
    };
    let commit_x = rev(main_repo);
    run_git(
        main_repo,
        &["commit", "-q", "--allow-empty", "-m", "second-same-tree"],
    );
    let commit_y = rev(main_repo);
    assert_ne!(commit_x.trim(), commit_y.trim());
    (commit_x, commit_y)
}

#[test]
fn snapshot_scopes_shared_vs_per_worktree_refs_and_skips_empty_loose_ref_dir() {
    for per_wt in [
        &b"HEAD"[..],
        b"FETCH_HEAD",
        b"ORIG-HEAD",
        b"refs/bisect/bad",
        b"refs/worktree/foo",
        b"refs/rewritten/base",
    ] {
        assert!(is_per_worktree_ref(per_wt));
    }
    for shared in [
        &b""[..],
        b"foo",
        b"HEAD2",
        b"refs/heads/wt-br",
        b"refs/tags/v1",
        b"refs/remotes/origin/main",
    ] {
        assert!(!is_per_worktree_ref(shared));
    }

    let dir = tempfile::tempdir().unwrap();
    let main_repo = dir.path().join("main");
    let wt = dir.path().join("wt");
    let (commit_x, commit_y) = init_two_same_tree_commits(&main_repo);
    add_worktree_branch(&main_repo, "wt-br", &wt, Some(commit_x.trim()));
    let wt_gitdir = main_repo.join(".git/worktrees/wt");
    let common_ref = main_repo.join(".git/refs/heads/wt-br");

    // Stale shadowing `<gitdir>/refs/heads/wt-br` must not mask `<commondir>` move.
    let shadow_ref = wt_gitdir.join("refs/heads/wt-br");
    fs::create_dir_all(shadow_ref.parent().unwrap()).unwrap();
    fs::write(&shadow_ref, commit_x.as_bytes()).unwrap();
    let before = snapshot_workspace(&wt).unwrap();
    fs::write(&common_ref, commit_y.as_bytes()).unwrap();
    let after = snapshot_workspace(&wt).unwrap();
    let diff = before
        .diff(&after)
        .expect("shadowing <gitdir>/refs/heads/wt-br must not mask commondir ref move");
    assert_eq!(
        diff.modified,
        vec![PathBuf::from("[git-ref]/refs/heads/wt-br")]
    );

    // Empty dir at `<commondir>/refs/heads/wt-br` falls through to `packed-refs`.
    fs::remove_file(&common_ref).unwrap();
    fs::create_dir(&common_ref).unwrap();
    let packed_path = main_repo.join(".git/packed-refs");
    fs::write(
        &packed_path,
        format!("{} refs/heads/wt-br\n", commit_y.trim()),
    )
    .unwrap();
    let packed_same = snapshot_workspace(&wt).unwrap();
    assert!(after.diff(&packed_same).is_none());
    fs::write(
        &packed_path,
        format!("{} refs/heads/wt-br\n", commit_x.trim()),
    )
    .unwrap();
    let packed_diff = packed_same
        .diff(&snapshot_workspace(&wt).unwrap())
        .expect("moving packed ref behind empty loose dir must trigger diff");
    assert_eq!(
        packed_diff.modified,
        vec![PathBuf::from("[git-ref]/refs/heads/wt-br")]
    );
    fs::remove_dir(&common_ref).unwrap();

    // Symlink at loose ref fails closed (never followed or ignored).
    let target = dir.path().join("ref-target");
    fs::write(&target, commit_x.as_bytes()).unwrap();
    symlink(&target, &common_ref).unwrap();
    assert!(matches!(
        snapshot_workspace(&wt),
        Err(SnapshotError::Io { .. })
    ));
    fs::remove_file(&common_ref).unwrap();

    // Per-worktree ref `refs/worktree/foo` resolves under `<gitdir>` (unborn and present).
    let wt_ref = wt_gitdir.join("refs/worktree/foo");
    fs::create_dir_all(wt_ref.parent().unwrap()).unwrap();
    fs::write(wt_gitdir.join("HEAD"), "ref: refs/worktree/foo\n").unwrap();
    assert!(!snapshot_workspace(&wt)
        .unwrap()
        .entries
        .contains_key(&SnapshotKey::GitBranchRef(b"refs/worktree/foo".to_vec())));
    fs::write(&wt_ref, commit_x.as_bytes()).unwrap();
    let before_wt_ref = snapshot_workspace(&wt).unwrap();
    fs::write(&wt_ref, commit_y.as_bytes()).unwrap();
    let wt_ref_diff = before_wt_ref
        .diff(&snapshot_workspace(&wt).unwrap())
        .expect("moving per-worktree refs/worktree/foo must trigger diff");
    assert_eq!(
        wt_ref_diff.modified,
        vec![PathBuf::from("[git-ref]/refs/worktree/foo")]
    );
}

#[test]
fn snapshot_follows_chained_symrefs_and_fails_closed_on_cycle_or_depth_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let main_repo = dir.path().join("main");
    let wt = dir.path().join("wt");
    let (commit_x, commit_y) = init_two_same_tree_commits(&main_repo);
    run_git(
        &main_repo,
        &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
    );
    let wt_gitdir = main_repo.join(".git/worktrees/wt");
    let heads = main_repo.join(".git/refs/heads");

    // Chain: HEAD -> refs/heads/topic -> refs/heads/target (at commit X).
    fs::write(wt_gitdir.join("HEAD"), "ref: refs/heads/topic\n").unwrap();
    fs::write(heads.join("topic"), "ref: refs/heads/target\n").unwrap();
    fs::write(heads.join("target"), commit_x.as_bytes()).unwrap();
    fs::write(heads.join("other"), commit_y.as_bytes()).unwrap();

    // Moving `target` between same-tree commits triggers diff.
    let before = snapshot_workspace(&wt).unwrap();
    fs::write(heads.join("target"), commit_y.as_bytes()).unwrap();
    let after_move = snapshot_workspace(&wt).unwrap();
    let move_diff = before
        .diff(&after_move)
        .expect("moving final target of chained symref must trigger diff");
    assert_eq!(
        move_diff.modified,
        vec![PathBuf::from("[git-ref]/refs/heads/topic")]
    );

    // Packing `target` with the same OID preserves loose-to-packed stability.
    fs::remove_file(heads.join("target")).unwrap();
    fs::write(
        main_repo.join(".git/packed-refs"),
        format!("{} refs/heads/target\n", commit_y.trim()),
    )
    .unwrap();
    let after_pack = snapshot_workspace(&wt).unwrap();
    assert!(after_move.diff(&after_pack).is_none());

    // Retargeting `topic` to `other` (same OID) and between unborn leaves triggers diff.
    fs::write(heads.join("topic"), "ref: refs/heads/other\n").unwrap();
    let retarget_diff = after_pack
        .diff(&snapshot_workspace(&wt).unwrap())
        .expect("retargeting chained symref to another branch with same OID must trigger diff");
    assert_eq!(
        retarget_diff.modified,
        vec![PathBuf::from("[git-ref]/refs/heads/topic")]
    );
    fs::write(heads.join("topic"), "ref: refs/heads/unborn-a\n").unwrap();
    let unborn_a = snapshot_workspace(&wt).unwrap();
    fs::write(heads.join("topic"), "ref: refs/heads/unborn-b\n").unwrap();
    assert!(unborn_a.diff(&snapshot_workspace(&wt).unwrap()).is_some());

    // Cycles (`a -> b -> a`, `a -> HEAD`) and depth overflow (> 16 hops) fail closed.
    let assert_loop = |wt: &Path, label: &str| {
        let err = snapshot_workspace(wt).unwrap_err();
        assert!(
            matches!(
                &err,
                SnapshotError::Io { source, .. } if source.kind() == std::io::ErrorKind::InvalidData
            ),
            "{label}: expected InvalidData, got {err:?}"
        );
    };
    fs::write(heads.join("topic"), "ref: refs/heads/cycle-b\n").unwrap();
    fs::write(heads.join("cycle-b"), "ref: refs/heads/topic\n").unwrap();
    assert_loop(&wt, "mutual symref cycle");
    fs::write(heads.join("topic"), "ref: HEAD\n").unwrap();
    assert_loop(&wt, "symref cycle back to HEAD");
    fs::write(wt_gitdir.join("HEAD"), "ref: refs/heads/d0\n").unwrap();
    for i in 0..17 {
        fs::write(
            heads.join(format!("d{i}")),
            format!("ref: refs/heads/d{}\n", i + 1),
        )
        .unwrap();
    }
    assert_loop(&wt, "symref depth overflow");
}

#[test]
fn snapshot_preserves_trailing_spaces_in_gitdir_and_commondir_and_records_symlinked_gitfile() {
    let dir = tempfile::tempdir().unwrap();

    // 1. External gitdir and commondir ending with a literal trailing space `' '`.
    let wt = dir.path().join("wt");
    let wt_gitdir = dir.path().join("wt-gitdir ");
    let common_dir = dir.path().join("common-dir ");
    for d in [&wt, &wt_gitdir, &common_dir] {
        fs::create_dir_all(d).unwrap();
    }
    fs::create_dir_all(common_dir.join("hooks")).unwrap();
    fs::write(
        wt.join(".git"),
        format!("gitdir: {}\r\n\n", wt_gitdir.display()),
    )
    .unwrap();
    assert_eq!(
        parse_gitdir_bytes(
            &wt,
            format!("gitdir:\t{}\n", wt_gitdir.display()).as_bytes()
        ),
        None,
        "gitdir: requires exactly one ASCII space, never a tab"
    );
    fs::write(wt_gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        wt_gitdir.join("commondir"),
        format!("{}\n\n", common_dir.display()),
    )
    .unwrap();
    assert_eq!(
        parse_gitdir_bytes(&wt, format!("gitdir: {}", wt_gitdir.display()).as_bytes()),
        Some(wt_gitdir.clone())
    );

    let before_common = snapshot_workspace(&wt).unwrap();
    fs::write(common_dir.join("hooks/pre-commit"), "#!/bin/sh\nexit 1\n").unwrap();
    let common_diff = before_common
        .diff(&snapshot_workspace(&wt).unwrap())
        .expect("hook inside trailing-space commondir must trigger diff");
    assert_eq!(
        common_diff.added,
        vec![PathBuf::from("[git-common]/hooks/pre-commit")]
    );

    // Primary external gitdir ending with a trailing space (no commondir).
    let primary = dir.path().join("primary");
    let primary_gitdir = dir.path().join("primary-gitdir ");
    fs::create_dir_all(&primary).unwrap();
    fs::create_dir_all(primary_gitdir.join("hooks")).unwrap();
    fs::write(
        primary.join(".git"),
        format!("gitdir: {}\n", primary_gitdir.display()),
    )
    .unwrap();
    let before_primary = snapshot_workspace(&primary).unwrap();
    fs::write(primary_gitdir.join("hooks/pre-push"), "#!/bin/sh\nexit 1\n").unwrap();
    let primary_diff = before_primary
        .diff(&snapshot_workspace(&primary).unwrap())
        .expect("hook inside trailing-space external gitdir must trigger diff");
    assert_eq!(
        primary_diff.added,
        vec![PathBuf::from("[git-worktree]/hooks/pre-push")]
    );

    // 2. `.git -> /outside/gitfile` rewritten from twin gitdir A to twin gitdir B
    // (identical watched entries) MUST trigger diff via `SnapshotKey::GitLinkTarget`.
    let twin_checkout = dir.path().join("twin-checkout");
    let twin_a = dir.path().join("twin-a");
    let twin_b = dir.path().join("twin-b");
    let ext_gitfile = dir.path().join("outside.gitfile");
    for d in [&twin_checkout, &twin_a, &twin_b] {
        fs::create_dir_all(d).unwrap();
    }
    for twin in [&twin_a, &twin_b] {
        fs::write(twin.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(twin.join("config"), "[core]\n").unwrap();
    }
    fs::write(&ext_gitfile, format!("gitdir: {}\n", twin_a.display())).unwrap();
    symlink(&ext_gitfile, twin_checkout.join(".git")).unwrap();

    let before_twin = snapshot_workspace(&twin_checkout).unwrap();
    assert!(before_twin
        .entries
        .contains_key(&SnapshotKey::GitLinkTarget));
    fs::write(&ext_gitfile, format!("gitdir: {}\n", twin_b.display())).unwrap();
    let twin_diff = before_twin
        .diff(&snapshot_workspace(&twin_checkout).unwrap())
        .expect("rewriting external gitfile between twin gitdirs must trigger diff");
    assert_eq!(twin_diff.modified, vec![PathBuf::from("[git-link]")]);
}

#[test]
fn snapshot_display_path_is_strictly_injective_against_bracketed_workspace_files() {
    let keys = [
        SnapshotKey::Workspace(PathBuf::new()),
        SnapshotKey::Workspace(PathBuf::from("src/lib.rs")),
        SnapshotKey::Workspace(PathBuf::from("[git-common]/config")),
        SnapshotKey::Workspace(PathBuf::from("[workspace]/[git-common]/config")),
        SnapshotKey::Workspace(PathBuf::from("[git-worktree]/HEAD")),
        SnapshotKey::Workspace(PathBuf::from("[git-ref]/refs/heads/main")),
        SnapshotKey::Workspace(PathBuf::from("[git-link]")),
        SnapshotKey::GitWorktree(PathBuf::from("HEAD")),
        SnapshotKey::GitCommon(PathBuf::from("config")),
        SnapshotKey::GitBranchRef(b"refs/heads/main".to_vec()),
        SnapshotKey::GitLinkTarget,
        SnapshotKey::GitMarker(PathBuf::from("/repo/.git")),
    ];
    let rendered: std::collections::BTreeSet<PathBuf> =
        keys.iter().map(SnapshotKey::display_path).collect();
    assert_eq!(
        rendered.len(),
        keys.len(),
        "display_path must be strictly injective across all SnapshotKey variants: {rendered:?}"
    );
    assert_eq!(
        SnapshotKey::Workspace(PathBuf::from("[git-common]/config")).display_path(),
        PathBuf::from("[workspace]/[git-common]/config")
    );

    // End-to-end: mutating a real workspace file literally named `[git-common]/config`
    // AND real `commondir/config` preserves BOTH distinct paths in `TreeMutation::all_paths()`.
    let dir = tempfile::tempdir().unwrap();
    let (wt, _wt_gitdir, common_dir) = setup_linked_fixture(dir.path());
    fs::write(common_dir.join("config"), "[core]\n").unwrap();
    fs::create_dir_all(wt.join("[git-common]")).unwrap();
    fs::write(wt.join("[git-common]/config"), "ws-v1\n").unwrap();

    let before = snapshot_workspace(&wt).unwrap();
    fs::write(wt.join("[git-common]/config"), "ws-v2\n").unwrap();
    fs::write(common_dir.join("config"), "[core]\n\tbare = false\n").unwrap();
    let diff = before
        .diff(&snapshot_workspace(&wt).unwrap())
        .expect("mutating both [git-common]/config and common config must trigger diff");
    let all = diff.all_paths();
    assert_eq!(all.len(), 2, "expected 2 distinct paths, got: {all:?}");
    assert!(all.contains(&Path::new("[workspace]/[git-common]/config")));
    assert!(all.contains(&Path::new("[git-common]/config")));
}

#[test]
fn snapshot_gitdir_multiple_crlf_leading_space_dir_loose_ref_whitespace_and_non_pseudoref() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Multiple trailing `\n`/`\r` stripped in both `gitdir:` and relative `commondir`.
    let repo_root = dir.path().join("repo");
    let common_hooks = repo_root.join("hooks");
    let wt_gitdir = repo_root.join("worktrees/wt");
    let wt = dir.path().join("wt-crlf");
    for d in [&common_hooks, &wt_gitdir, &wt] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(
        wt.join(".git"),
        format!("gitdir: {}\n\n", wt_gitdir.display()),
    )
    .unwrap();
    fs::write(wt_gitdir.join("commondir"), "../..\n\n").unwrap();
    fs::write(wt_gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::create_dir_all(repo_root.join("refs/heads")).unwrap();
    let oid = "1111111111111111111111111111111111111111";
    let ref_file = repo_root.join("refs/heads/main");
    fs::write(&ref_file, format!("{oid}\n")).unwrap();

    let before = snapshot_workspace(&wt).unwrap();
    fs::write(common_hooks.join("post-checkout"), "#!/bin/sh\nexit 1\n").unwrap();
    let hook_diff = before
        .diff(&snapshot_workspace(&wt).unwrap())
        .expect("commondir with multiple trailing newlines must watch common hooks");
    assert_eq!(
        hook_diff.added,
        vec![PathBuf::from("[git-common]/hooks/post-checkout")]
    );

    // 2. Leading space injected into loose ref OID changes GitBranchRef digest.
    let before_ref = snapshot_workspace(&wt).unwrap();
    fs::write(&ref_file, format!(" {oid}\n")).unwrap();
    let ref_diff = before_ref
        .diff(&snapshot_workspace(&wt).unwrap())
        .expect("leading space before loose ref OID must trigger GATE-CHANGED-TREE");
    assert_eq!(
        ref_diff.modified,
        vec![PathBuf::from("[git-ref]/refs/heads/main")]
    );

    // Same for a per-worktree loose ref (`FETCH_HEAD`).
    fs::write(wt_gitdir.join("HEAD"), "ref: FETCH_HEAD\n").unwrap();
    let fetch_head = wt_gitdir.join("FETCH_HEAD");
    fs::write(&fetch_head, format!("{oid}\r\n")).unwrap();
    let before_pseudo = snapshot_workspace(&wt).unwrap();
    fs::write(&fetch_head, format!(" {oid}\r\n")).unwrap();
    let pseudo_diff = before_pseudo
        .diff(&snapshot_workspace(&wt).unwrap())
        .expect("leading space before per-worktree ref OID must trigger diff");
    assert_eq!(
        pseudo_diff.modified,
        vec![PathBuf::from("[git-ref]/FETCH_HEAD")]
    );

    // 3. Slash-free lowercase `ref: foo` is NOT a pseudoref and resolves in `<commondir>`.
    fs::write(wt_gitdir.join("HEAD"), "ref: foo\n").unwrap();
    fs::write(wt_gitdir.join("foo"), format!("{oid}\n")).unwrap();
    let common_foo = repo_root.join("foo");
    fs::write(&common_foo, format!("{oid}\n")).unwrap();
    let before_foo = snapshot_workspace(&wt).unwrap();
    let oid2 = "2222222222222222222222222222222222222222";
    fs::write(&common_foo, format!("{oid2}\n")).unwrap();
    let foo_diff = before_foo
        .diff(&snapshot_workspace(&wt).unwrap())
        .expect("non-pseudoref `foo` must resolve in commondir");
    assert!(
        foo_diff.modified.contains(&PathBuf::from("[git-ref]/foo")),
        "expected [git-ref]/foo in {:?}",
        foo_diff.modified
    );
    assert!(
        !foo_diff
            .modified
            .contains(&PathBuf::from("[git-worktree]/foo")),
        "non-pseudoref `foo` must not resolve in per-worktree gitdir: {:?}",
        foo_diff.modified
    );

    // 4. Exact single-space `gitdir: ` keeps a second leading space as part of `" meta"`.
    let lead_ws = dir.path().join("lead-ws");
    let lead_meta = lead_ws.join(" meta");
    fs::create_dir_all(lead_meta.join("hooks")).unwrap();
    fs::write(lead_ws.join(".git"), "gitdir:  meta\n").unwrap();
    assert_eq!(
        parse_gitdir_bytes(&lead_ws, b"gitdir:  meta\n"),
        Some(lead_meta.clone())
    );
    assert_eq!(parse_gitdir_bytes(&lead_ws, b"gitdir: \r\n"), None);
    let before_lead = snapshot_workspace(&lead_ws).unwrap();
    fs::write(lead_meta.join("hooks/pre-commit"), "#!/bin/sh\nexit 1\n").unwrap();
    let lead_diff = before_lead
        .diff(&snapshot_workspace(&lead_ws).unwrap())
        .expect("hook inside `<workdir>/ meta` must be watched");
    assert!(lead_diff
        .added
        .contains(&PathBuf::from("[git-worktree]/hooks/pre-commit")));
}

fn explicit_snapshot(
    workdir: &Path,
    checkout: &Path,
    git_dir: &Path,
    common_dir: &Path,
) -> Result<WorkspaceSnapshot, SnapshotError> {
    let scope = SnapshotGitScope::new(workdir)?.with_checkout(checkout, git_dir, common_dir)?;
    snapshot_workspace_with_git_dirs(workdir, &[], None, Some(&scope))
}

#[test]
fn snapshot_with_explicit_git_dirs_covers_subdir_symlinked_gitfile_and_distinct_common() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let sub = repo.join("packages/app");
    fs::create_dir_all(&sub).unwrap();
    init_git_repo(&repo);
    let git_dir = repo.join(".git");

    // 1. Subdirectory with explicit primary git_dir catches enclosing info/exclude edits.
    let before = explicit_snapshot(&sub, &repo, &git_dir, &git_dir).unwrap();
    fs::write(git_dir.join("info/exclude"), "*.blocked\n").unwrap();
    let after = explicit_snapshot(&sub, &repo, &git_dir, &git_dir).unwrap();
    let diff = before
        .diff(&after)
        .expect("enclosing info/exclude edit must diff");
    assert!(diff.all_paths().iter().any(|p| p.ends_with("info/exclude")));

    // 2. Explicit git_dirs with symlinked primary git_dir alias matches via canonicalization.
    let git_alias = dir.path().join("git-alias");
    symlink(&git_dir, &git_alias).unwrap();
    let aliased = explicit_snapshot(&sub, &repo, &git_dir, &git_alias).unwrap();
    assert_eq!(aliased.root_sha256, after.root_sha256);

    let copied_git = dir.path().join("copied.git");
    let copy = Command::new("cp")
        .arg("-a")
        .arg(&git_dir)
        .arg(&copied_git)
        .status()
        .unwrap();
    assert_eq!(copy.code(), Some(0));
    let copied = explicit_snapshot(&sub, &repo, &copied_git, &copied_git).unwrap();
    let identity_diff = after.diff(&copied).unwrap();
    assert_ne!(after.root_sha256, copied.root_sha256);
    assert_eq!(
        identity_diff.modified,
        [
            PathBuf::from("[git-worktree]"),
            PathBuf::from("[git-common]")
        ]
    );

    // 3. Symlinked local `.git` markers (to gitfile, to dir, or dangling) are refused.
    let sym_wt = dir.path().join("sym-wt");
    fs::create_dir_all(&sym_wt).unwrap();
    let gitfile = dir.path().join("real.gitfile");
    fs::write(&gitfile, format!("gitdir: {}\n", git_dir.display())).unwrap();
    symlink(&gitfile, sym_wt.join(".git")).unwrap();
    assert!(matches!(
        explicit_snapshot(&sym_wt, &sym_wt, &git_dir, &git_dir),
        Err(SnapshotError::Io { path, source })
            if path == sym_wt.canonicalize().unwrap().join(".git")
                && source.kind() == ErrorKind::InvalidData
    ));

    let dangling_ws = dir.path().join("dangling-ws");
    fs::create_dir_all(&dangling_ws).unwrap();
    symlink(dir.path().join("nonexistent"), dangling_ws.join(".git")).unwrap();
    assert!(matches!(
        explicit_snapshot(&dangling_ws, &dangling_ws, &git_dir, &git_dir),
        Err(SnapshotError::Io { source, .. }) if source.kind() == ErrorKind::InvalidData
    ));

    // 4. Distinct (git_dir, common_dir) without a `commondir` file uses linked-worktree snapshot.
    let fake_wt = dir.path().join("fake-wt-git");
    let fake_common = dir.path().join("fake-common-git");
    fs::create_dir_all(&fake_wt).unwrap();
    fs::create_dir_all(fake_common.join("info")).unwrap();
    fs::write(fake_wt.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(fake_common.join("info/exclude"), "v1\n").unwrap();
    let b = explicit_snapshot(&sub, &repo, &fake_wt, &fake_common).unwrap();
    fs::write(fake_common.join("info/exclude"), "v2\n").unwrap();
    let a = explicit_snapshot(&sub, &repo, &fake_wt, &fake_common).unwrap();
    assert!(b.diff(&a).is_some());

    // 5. Primary checkout root (`.git` is dir), linked worktree (`.git` is regular file + commondir),
    //    symlink-to-dir `.git`, and refusal of a missing reported common directory.
    assert!(explicit_snapshot(&repo, &repo, &git_dir, &git_dir).is_ok());
    let wt = dir.path().join("linked-wt");
    add_worktree_branch(&repo, "explicit-wt", &wt, None);
    let wt_gitfile = fs::read_to_string(wt.join(".git")).unwrap();
    let wt_git_dir = PathBuf::from(wt_gitfile.trim().strip_prefix("gitdir: ").unwrap());
    assert!(explicit_snapshot(&wt, &wt, &wt_git_dir, &git_dir).is_ok());

    let sym_dir_ws = dir.path().join("sym-dir-ws");
    fs::create_dir_all(&sym_dir_ws).unwrap();
    symlink(&git_dir, sym_dir_ws.join(".git")).unwrap();
    assert!(matches!(
        explicit_snapshot(&sym_dir_ws, &sym_dir_ws, &git_dir, &git_dir),
        Err(SnapshotError::Io { source, .. }) if source.kind() == ErrorKind::InvalidData
    ));
    let missing_common = dir.path().join("no-such-common");
    assert!(matches!(
        explicit_snapshot(&sub, &repo, &fake_wt, &missing_common),
        Err(SnapshotError::Io { path, source }) if path == missing_common && source.kind() == ErrorKind::NotFound
    ));
}

#[test]
fn armed_snapshot_refuses_retargeted_git_directories() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    init_git_repo(&repo);
    let git_dir = repo.join(".git");

    let missing = root.join("missing");
    assert!(matches!(
        SnapshotGitScope::new(&missing),
        Err(SnapshotError::Io { path, source }) if path == missing && source.kind() == ErrorKind::NotFound
    ));
    let scope_at_repo = SnapshotGitScope::new(&repo).unwrap();
    assert_eq!(scope_at_repo.workdir(), repo.as_path());
    assert!(matches!(
        SnapshotGitScope::new(&repo)
            .unwrap()
            .with_checkout(&missing, &git_dir, &git_dir),
        Err(SnapshotError::Io { path, source }) if path == missing && source.kind() == ErrorKind::NotFound
    ));
    assert!(matches!(
        SnapshotGitScope::new(&repo)
            .unwrap()
            .with_checkout(&repo, &missing, &git_dir),
        Err(SnapshotError::Io { path, source }) if path == missing && source.kind() == ErrorKind::NotFound
    ));

    let outside = SnapshotGitScope::new(&root)
        .unwrap()
        .with_checkout(&repo, &git_dir, &git_dir);
    assert!(matches!(outside, Err(SnapshotError::Io { path, source })
        if path == repo && source.kind() == ErrorKind::InvalidData));

    let scope = SnapshotGitScope::new(&repo)
        .unwrap()
        .with_checkout(&repo, &git_dir, &git_dir)
        .unwrap();
    let wrong_workdir = snapshot_workspace_with_git_dirs(&root, &[], None, Some(&scope));
    assert!(
        matches!(wrong_workdir, Err(SnapshotError::Io { path, source })
        if path == root && source.kind() == ErrorKind::InvalidData)
    );

    let moved = root.join("moved.git");
    fs::rename(&git_dir, &moved).unwrap();
    symlink(&moved, &git_dir).unwrap();
    let retargeted = snapshot_workspace_with_git_dirs(&repo, &[], None, Some(&scope));
    assert!(matches!(retargeted, Err(SnapshotError::Io { path, source })
        if path == git_dir && source.kind() == ErrorKind::InvalidData));

    fs::remove_file(&git_dir).unwrap();
    let disappeared = snapshot_workspace_with_git_dirs(&repo, &[], None, Some(&scope));
    assert!(
        matches!(disappeared, Err(SnapshotError::Io { path, source })
        if path == git_dir && source.kind() == ErrorKind::NotFound)
    );

    // Broken or non-regular commondir fails closed under explicit scope.
    let broken = root.join("broken");
    fs::create_dir(&broken).unwrap();
    init_git_repo(&broken);
    let broken_git = broken.join(".git");
    let broken_scope = SnapshotGitScope::new(&broken)
        .unwrap()
        .with_checkout(&broken, &broken_git, &broken_git)
        .unwrap();
    fs::write(
        broken_git.join("commondir"),
        "missing-common
",
    )
    .unwrap();
    assert!(matches!(
        snapshot_workspace_with_git_dirs(&broken, &[], None, Some(&broken_scope)),
        Err(SnapshotError::Io { path, source })
            if path == broken_git.join("commondir") && source.kind() == ErrorKind::NotFound
    ));
    fs::remove_file(broken_git.join("commondir")).unwrap();
    fs::create_dir(broken_git.join("commondir")).unwrap();
    assert!(matches!(
        snapshot_workspace_with_git_dirs(&broken, &[], None, Some(&broken_scope)),
        Err(SnapshotError::NotRegularFile { path }) if path == broken_git.join("commondir")
    ));
}

#[test]
fn explicit_snapshot_refuses_when_reported_common_dir_disagrees_with_commondir() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let wt = dir.path().join("linked");
    let other = dir.path().join("other");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&other).unwrap();
    init_git_repo(&repo);
    init_git_repo(&other);
    add_worktree_branch(&repo, "linked", &wt, None);
    let app = wt.join("app");
    fs::create_dir(&app).unwrap();

    let ask = |question: &str| {
        let out = Command::new("git")
            .current_dir(&app)
            .env("GIT_COMMON_DIR", other.join(".git"))
            .args(["rev-parse", "--path-format=absolute", question])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        PathBuf::from(OsStr::from_bytes(out.stdout.strip_suffix(b"\n").unwrap()))
    };
    let git_dir = ask("--git-dir");
    let common = ask("--git-common-dir");
    assert_eq!(
        common.canonicalize().unwrap(),
        other.join(".git").canonicalize().unwrap()
    );
    assert!(matches!(
        explicit_snapshot(&app, &wt, &git_dir, &common),
        Err(SnapshotError::Io { path, .. }) if path == git_dir.join("commondir")
    ));
}

#[test]
fn explicit_snapshot_refuses_symlinked_dot_git_through_external_alias() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let store_a = root.join("store-a");
    let store_b = root.join("store-b");
    let repo_a = root.join("repo-a");
    let repo_b = root.join("repo-b");
    fs::create_dir(&repo_a).unwrap();
    fs::create_dir(&repo_b).unwrap();
    init_git_repo(&repo_a);
    init_git_repo(&repo_b);
    fs::rename(repo_a.join(".git"), &store_a).unwrap();
    fs::rename(repo_b.join(".git"), &store_b).unwrap();

    let alias_dir = root.join("alias");
    symlink(&store_a, &alias_dir).unwrap();
    let checkout = root.join("checkout");
    fs::create_dir(&checkout).unwrap();
    symlink(&alias_dir, checkout.join(".git")).unwrap();

    let err = explicit_snapshot(&checkout, &checkout, &store_a, &store_a).unwrap_err();
    assert!(
        matches!(err, SnapshotError::Io { ref path, ref source }
            if path == &checkout.join(".git") && source.kind() == ErrorKind::InvalidData),
        "expected symlinked .git refusal, got: {err:?}"
    );
}

#[test]
fn snapshot_whole_git_dir_catches_worktree_config_attributes_sparse_checkout_and_skips_volatile() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let app = repo.join("packages/app");
    fs::create_dir_all(&app).unwrap();
    init_git_repo(&repo);
    run_git(&repo, &["config", "extensions.worktreeConfig", "true"]);
    let git_dir = repo.join(".git");

    // 1. Primary checkout: config.worktree, info/attributes, info/sparse-checkout,
    //    worktrees/*/config.worktree, and arbitrary future git files all trigger diffs.
    let base = explicit_snapshot(&app, &repo, &git_dir, &git_dir).unwrap();
    for (rel, body) in [
        ("config.worktree", "[filter \"x\"]\n\tclean = cat\n"),
        ("info/attributes", "* filter=x\n"),
        ("info/sparse-checkout", "/*\n"),
        (
            "worktrees/other/config.worktree",
            "[core]\n\tbare = false\n",
        ),
        ("future-git-metadata", "opaque\n"),
    ] {
        let target = git_dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&target, body).unwrap();
        let after = explicit_snapshot(&app, &repo, &git_dir, &git_dir).unwrap();
        let diff = base
            .diff(&after)
            .unwrap_or_else(|| panic!("expected diff for primary .git/{rel}"));
        assert!(
            diff.all_paths()
                .iter()
                .any(|p| p == &PathBuf::from(format!("[git-worktree]/{rel}"))),
            "expected [git-worktree]/{rel} in {diff:?}"
        );
        fs::remove_file(&target).unwrap();
    }
    fs::remove_dir_all(git_dir.join("worktrees")).unwrap();

    // 2. Read-volatile entries (objects, index, logs, FETCH_HEAD, ORIG_HEAD, *.lock)
    //    do not trigger false diffs.
    fs::write(git_dir.join("index"), b"refreshed-index").unwrap();
    fs::write(git_dir.join("index.lock"), b"transient-lock").unwrap();
    fs::write(git_dir.join("FETCH_HEAD"), b"fetch").unwrap();
    fs::write(git_dir.join("ORIG_HEAD"), b"orig").unwrap();
    fs::create_dir_all(git_dir.join("objects/info")).unwrap();
    fs::write(
        git_dir.join("objects/info/packs"),
        b"P pack
",
    )
    .unwrap();
    fs::create_dir_all(git_dir.join("logs")).unwrap();
    fs::write(
        git_dir.join("logs/HEAD"),
        b"log line
",
    )
    .unwrap();
    fs::write(git_dir.join("refs/heads/main.lock"), b"lock").unwrap();
    let after_volatile = explicit_snapshot(&app, &repo, &git_dir, &git_dir).unwrap();
    assert_eq!(
        base.diff(&after_volatile),
        None,
        "read-volatile git entries and *.lock files must not trigger false diff"
    );

    // 3. Linked worktree: common info/attributes and info/sparse-checkout are watched.
    let wt = dir.path().join("linked");
    add_worktree_branch(&repo, "linked-br", &wt, None);
    let wt_before = snapshot_workspace(&wt).unwrap();
    fs::write(git_dir.join("info/attributes"), "* filter=x\n").unwrap();
    let wt_after = snapshot_workspace(&wt).unwrap();
    let wt_diff = wt_before
        .diff(&wt_after)
        .expect("common info/attributes must trigger linked worktree diff");
    assert!(
        wt_diff
            .added
            .contains(&PathBuf::from("[git-common]/info/attributes")),
        "expected [git-common]/info/attributes in {wt_diff:?}"
    );

    // 4. Shared byte-level gitfile parser matches relative, absolute, CRLF, and rejects malformed.
    assert_eq!(
        parse_gitfile_target(Path::new("/work"), b"gitdir: rel/git\r\n"),
        Some(PathBuf::from("/work/rel/git"))
    );
    assert_eq!(
        parse_gitfile_target(Path::new("/work"), b"gitdir: /abs/git\n"),
        Some(PathBuf::from("/abs/git"))
    );
    assert_eq!(
        parse_gitfile_target(Path::new("/work"), b"gitdir: \n"),
        None
    );
    assert_eq!(parse_gitfile_target(Path::new("/work"), b"bad\n"), None);
}

#[test]
fn snapshot_skips_nested_worktree_index_on_timestamp_refresh_and_catches_seat_created_git_files() {
    use std::time::{Duration, SystemTime};

    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main");
    let linked = dir.path().join("linked");
    fs::create_dir(&main).unwrap();
    init_git_repo(&main);
    fs::write(main.join("tracked.txt"), "hello\n").unwrap();
    run_git(&main, &["add", "tracked.txt"]);
    run_git(&main, &["commit", "-q", "-m", "seed"]);
    run_git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            linked.to_str().unwrap(),
            "-b",
            "linked-branch",
        ],
    );

    let git_dir = main.join(".git");
    let nested_index = git_dir.join("worktrees/linked/index");
    let before_bytes = fs::read(&nested_index).unwrap();
    let base = explicit_snapshot(&main, &main, &git_dir, &git_dir).unwrap();

    // Timestamp-only refresh in the linked worktree rewrites `.git/worktrees/linked/index`.
    let tracked = fs::OpenOptions::new()
        .write(true)
        .open(linked.join("tracked.txt"))
        .unwrap();
    tracked
        .set_modified(SystemTime::now() + Duration::from_secs(10))
        .unwrap();
    run_git(&linked, &["status", "--porcelain"]);
    let after_bytes = fs::read(&nested_index).unwrap();
    assert_ne!(
        before_bytes, after_bytes,
        "linked worktree status must refresh nested index bytes"
    );

    let after_refresh = explicit_snapshot(&main, &main, &git_dir, &git_dir).unwrap();
    assert!(
        base.diff(&after_refresh).is_none(),
        "nested worktrees/<name>/index refresh must not trip primary guard: {:?}",
        base.diff(&after_refresh)
    );

    // Non-index files under worktrees/<name> and seat-created commondir/config.worktree still trip.
    for (rel, content) in [
        (
            "worktrees/linked/config.worktree",
            "[core]\n\tbare = false\n",
        ),
        ("config.worktree", "[core]\n\tfsmonitor = true\n"),
        ("commondir", ".\n"),
    ] {
        let target = git_dir.join(rel);
        fs::write(&target, content).unwrap();
        let mutated = explicit_snapshot(&main, &main, &git_dir, &git_dir).unwrap();
        let diff = base
            .diff(&mutated)
            .unwrap_or_else(|| panic!("expected diff for {rel}"));
        assert!(
            diff.all_paths().iter().any(|p| p.ends_with(rel)),
            "expected diff naming {rel}, got {:?}",
            diff.all_paths()
        );
        fs::remove_file(&target).unwrap();
    }
}

#[test]
fn snapshot_treats_entries_vanishing_mid_walk_as_absent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("keep.txt"), "kept\n").unwrap();
    let ctx = WalkContext {
        root,
        extra_excludes: &[],
        ledger: None,
    };

    // 1. Entry listed by `read_dir` vanishes before `symlink_metadata` (e.g.
    // `submod/.git/objects/maintenance.lock` unlinked by background `git maintenance`).
    let mut entries = BTreeMap::new();
    walk_dir_entries(
        &ctx,
        Path::new(""),
        vec![
            std::ffi::OsString::from("keep.txt"),
            std::ffi::OsString::from("maintenance.lock"),
        ],
        &mut entries,
    )
    .unwrap();
    assert!(entries.contains_key(&SnapshotKey::Workspace(PathBuf::from("keep.txt"))));
    assert!(!entries.contains_key(&SnapshotKey::Workspace(PathBuf::from("maintenance.lock"))));

    // 2. Regular file, symlink, and subdirectory vanish after `symlink_metadata`.
    let lock_path = root.join("maintenance.lock");
    fs::write(&lock_path, "pid").unwrap();
    let lock_meta = fs::symlink_metadata(&lock_path).unwrap();
    fs::remove_file(&lock_path).unwrap();
    record_workspace_entry(
        &ctx,
        Path::new("maintenance.lock"),
        &lock_path,
        &lock_meta,
        &mut entries,
    )
    .unwrap();

    let link_path = root.join("vanished.link");
    symlink("keep.txt", &link_path).unwrap();
    let link_meta = fs::symlink_metadata(&link_path).unwrap();
    fs::remove_file(&link_path).unwrap();
    record_workspace_entry(
        &ctx,
        Path::new("vanished.link"),
        &link_path,
        &link_meta,
        &mut entries,
    )
    .unwrap();

    let vanished_dir = root.join("vanished-dir");
    fs::create_dir(&vanished_dir).unwrap();
    let dir_meta = fs::symlink_metadata(&vanished_dir).unwrap();
    fs::remove_dir(&vanished_dir).unwrap();
    record_workspace_entry(
        &ctx,
        Path::new("vanished-dir"),
        &vanished_dir,
        &dir_meta,
        &mut entries,
    )
    .unwrap();

    for absent in ["maintenance.lock", "vanished.link", "vanished-dir"] {
        assert!(
            !entries.contains_key(&SnapshotKey::Workspace(PathBuf::from(absent))),
            "vanished entry {absent} must be absent from snapshot"
        );
    }

    // 3. Git-integrity entries (ref file, ref subdir, symlinked `.git`) vanishing mid-walk
    // are also treated as absent without leaving ghost directory entries.
    let mut git_entries = BTreeMap::new();
    record_git_entry_meta(
        &lock_path,
        &lock_meta,
        SnapshotKey::GitWorktree,
        Path::new("refs/heads/topic.lock"),
        true,
        &mut git_entries,
    )
    .unwrap();
    record_git_entry_meta(
        &vanished_dir,
        &dir_meta,
        SnapshotKey::GitWorktree,
        Path::new("refs/heads/pruned"),
        true,
        &mut git_entries,
    )
    .unwrap();
    snapshot_dot_git_meta(root, &link_path, &link_meta, &mut git_entries).unwrap();
    // 4. Regular `.git` gitfile, symlinked `.git` target (at metadata or read),
    // and linked worktree `HEAD` vanishing mid-walk are treated as absent.
    snapshot_dot_git_meta(root, &lock_path, &lock_meta, &mut git_entries).unwrap();
    snapshot_symlinked_dot_git_target(root, &lock_path, &mut git_entries).unwrap();
    snapshot_symlinked_dot_git_target_meta(root, &lock_path, &lock_meta, &mut git_entries).unwrap();
    assert_eq!(
        record_worktree_head_meta(&lock_path, &lock_meta, &mut git_entries).unwrap(),
        None
    );
    assert!(git_entries.is_empty());
}

#[test]
fn snapshot_fails_closed_on_type_swaps_and_non_not_found_errors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let keep = root.join("keep.txt");
    fs::write(&keep, "kept\n").unwrap();
    let file_meta = fs::symlink_metadata(&keep).unwrap();
    let sample_dir = root.join("sample-dir");
    fs::create_dir(&sample_dir).unwrap();
    let dir_meta = fs::symlink_metadata(&sample_dir).unwrap();
    let sample_link = root.join("sample.link");
    symlink(&keep, &sample_link).unwrap();
    let link_meta = fs::symlink_metadata(&sample_link).unwrap();
    let ctx = WalkContext {
        root,
        extra_excludes: &[],
        ledger: None,
    };
    let mut entries = BTreeMap::new();

    // Directory swapped for regular file before `read_dir` -> ENOTDIR Io error.
    let err = record_workspace_entry(&ctx, Path::new("keep.txt"), &keep, &dir_meta, &mut entries)
        .unwrap_err();
    assert!(
        matches!(err, SnapshotError::Io { ref source, .. } if source.kind() != std::io::ErrorKind::NotFound),
        "dir swapped for regular file must fail closed with non-NotFound Io, got: {err:?}"
    );

    // Regular file swapped for FIFO before `open` -> NotRegularFile.
    let swapped_fifo = root.join("swapped.fifo");
    make_fifo(&swapped_fifo);
    let err = record_workspace_entry(
        &ctx,
        Path::new("swapped.fifo"),
        &swapped_fifo,
        &file_meta,
        &mut entries,
    )
    .unwrap_err();
    assert!(
        matches!(err, SnapshotError::NotRegularFile { .. }),
        "file swapped for FIFO must fail closed with NotRegularFile, got: {err:?}"
    );

    // Regular file swapped for symlink before `open` -> ELOOP Io error.
    let err = record_workspace_entry(
        &ctx,
        Path::new("sample.link"),
        &sample_link,
        &file_meta,
        &mut entries,
    )
    .unwrap_err();
    assert!(
        matches!(err, SnapshotError::Io { ref source, .. } if source.kind() != std::io::ErrorKind::NotFound),
        "file swapped for symlink must fail closed with ELOOP Io, got: {err:?}"
    );

    // Symlink swapped for regular file before `read_link` -> EINVAL Io error.
    let err = record_workspace_entry(&ctx, Path::new("keep.txt"), &keep, &link_meta, &mut entries)
        .unwrap_err();
    assert!(
        matches!(err, SnapshotError::Io { ref source, .. } if source.kind() != std::io::ErrorKind::NotFound),
        "symlink swapped for regular file must fail closed with EINVAL Io, got: {err:?}"
    );

    // Walked subdirectory (workspace or git-integrity) swapped for either a
    // dangling symlink or a live symlink to another directory must fail closed
    // with ELOOP/ENOTDIR instead of treating ENOENT as absent or following the link.
    let dangling_link = root.join("dangling.link");
    symlink("nonexistent-target", &dangling_link).unwrap();
    let other_dir = root.join("other-dir");
    fs::create_dir(&other_dir).unwrap();
    fs::write(other_dir.join("secret.txt"), "outside\n").unwrap();
    let live_dir_link = root.join("live-dir.link");
    symlink(&other_dir, &live_dir_link).unwrap();

    for (label, rel, swapped_path) in [
        ("dangling symlink", "dangling.link", &dangling_link),
        ("live dir symlink", "live-dir.link", &live_dir_link),
    ] {
        let ws_err =
            record_workspace_entry(&ctx, Path::new(rel), swapped_path, &dir_meta, &mut entries)
                .unwrap_err();
        assert_dir_symlink_swap_refused(ws_err, label);
        let git_err = record_git_entry_meta(
            swapped_path,
            &dir_meta,
            SnapshotKey::GitWorktree,
            Path::new("refs/heads"),
            true,
            &mut entries,
        )
        .unwrap_err();
        assert_dir_symlink_swap_refused(git_err, label);
    }
    assert!(
        entries.is_empty(),
        "failed type-swap attempts must not record entries: {entries:?}"
    );
}

fn assert_dir_symlink_swap_refused(err: SnapshotError, label: &str) {
    assert!(
        matches!(
            err,
            SnapshotError::Io { ref source, .. }
                if matches!(source.raw_os_error(), Some(libc::ELOOP) | Some(libc::ENOTDIR))
        ),
        "dir swapped for {label} must fail closed with ELOOP/ENOTDIR, got: {err:?}"
    );
}

#[test]
fn snapshot_test_repo_disables_automatic_git_maintenance() {
    let dir = tempfile::tempdir().unwrap();
    init_git_repo(dir.path());
    for (key, expected) in [("maintenance.auto", "false"), ("gc.auto", "0")] {
        let out = Command::new("git")
            .args(["config", "--local", "--get", key])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "git config --get {key}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected);
    }
    fs::write(dir.path().join("tracked.txt"), "second\n").unwrap();
    run_git(dir.path(), &["add", "tracked.txt"]);
    let commit = Command::new("git")
        .args(["commit", "-q", "-m", "second"])
        .env("GIT_TRACE", "1")
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(commit.status.success());
    let trace = String::from_utf8_lossy(&commit.stderr);
    assert!(
        !trace.lines().any(|line| line.contains("maintenance")),
        "expected no auto-maintenance in git trace: {trace}"
    );
}
