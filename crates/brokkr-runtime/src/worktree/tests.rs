use super::roots::enclosing_git_worktree_with;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use brokkr_core::work_order::WorkOrderId;
use brokkr_core::worktree::{CommitOid, TreeKey, TreeState};
use brokkr_store::TreeRecord;
use tempfile::{tempdir, tempdir_in, TempDir};

use super::git::{local_branch_exists_with, resolve_base_commit_with, GitOutput};
use super::{
    check_branch_available, check_branch_available_with, default_worktree_base,
    default_worktree_root, probe_fs_kind, refuse_active_content_filters, resolve_base_commit,
    resolve_worktree_root, resolve_worktree_root_with, validate_worktree_root,
    validate_worktree_root_with, worktree_path_for, BaseCommitError, ContentFilterError, FsKind,
    WorktreeBranchError, WorktreeRootRefusal,
};
use brokkr_hands::hands::{GitPinTrust, GitPins, HandsBoundary};

/// Commission 1088b16 item 3: when the preflight cannot read repository
/// config, ContentFilterError::Unreadable keeps Git's own words naming the
/// file and line instead of a fixed sentence.
#[test]
fn content_filter_preflight_keeps_gits_config_error_words() {
    let dir = tempdir().unwrap();
    let repo = dir.path().join("bad-config");
    std::fs::create_dir(&repo).unwrap();
    assert!(Command::new("git")
        .current_dir(&repo)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    let mut config = std::fs::read_to_string(repo.join(".git/config")).unwrap();
    config.push_str("\n[broken\n");
    std::fs::write(repo.join(".git/config"), config).unwrap();

    let error = refuse_active_content_filters(&repo, HandsBoundary::Namespace).unwrap_err();
    let ContentFilterError::Unreadable { detail } = error else {
        panic!("expected Unreadable, got {error:?}");
    };
    assert!(
        detail.contains("bad config line") && detail.contains("config"),
        "Git's own config error words must survive: {detail}"
    );
}

fn persistent_tempdir() -> TempDir {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let outside_git = manifest
        .ancestors()
        .find(|dir| !dir.join(".git").exists() && !dir.starts_with("/tmp"))
        .map(Path::to_path_buf);
    for candidate in [
        std::env::var_os("HOME").map(PathBuf::from),
        Some(PathBuf::from("/var/tmp")),
        outside_git,
        Some(PathBuf::from("/runtime/home")),
    ]
    .into_iter()
    .flatten()
    {
        if candidate.is_dir()
            && !candidate.starts_with("/tmp")
            && candidate.ancestors().all(|a| !a.join(".git").exists())
        {
            if let Ok(dir) = tempdir_in(&candidate) {
                return dir;
            }
        }
    }
    panic!("no writable non-/tmp directory available for worktree root test")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "maintenance.auto=false"])
        .args(args)
        .output()
        .expect("git must run");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_git_repo(dir: &Path, branch: &str) -> CommitOid {
    git(dir, &["init", "-q", "-b", branch]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "user.name", "Test"]);
    std::fs::write(dir.join("README.md"), "hello\n").unwrap();
    git(dir, &["add", "README.md"]);
    git(dir, &["commit", "-q", "-m", "initial"]);
    let raw = git(dir, &["rev-parse", "HEAD"]);
    CommitOid::parse(&raw).unwrap()
}

#[test]
fn default_root_uses_xdg_state_home_else_home_local_state() {
    let from_xdg = default_worktree_root(
        Some(OsString::from("/var/lib/state")),
        Some(OsString::from("/home/alice")),
        "brokkr",
    )
    .unwrap();
    assert_eq!(
        from_xdg,
        PathBuf::from("/var/lib/state/brokkr/worktrees/brokkr")
    );

    // Relative XDG_STATE_HOME is passed over in favor of HOME.
    let from_home = default_worktree_root(
        Some(OsString::from("relative/state")),
        Some(OsString::from("/home/alice")),
        "brokkr",
    )
    .unwrap();
    assert_eq!(
        from_home,
        PathBuf::from("/home/alice/.local/state/brokkr/worktrees/brokkr")
    );

    let base = default_worktree_base(None, Some(OsString::from("/home/alice"))).unwrap();
    assert_eq!(
        base,
        PathBuf::from("/home/alice/.local/state/brokkr/worktrees")
    );

    let key = TreeKey::work_order(WorkOrderId::from_number(9).unwrap());
    assert_eq!(
        worktree_path_for(&from_xdg, &key),
        PathBuf::from("/var/lib/state/brokkr/worktrees/brokkr/WO-9")
    );

    assert!(matches!(
        default_worktree_base(None, None),
        Err(WorktreeRootRefusal::Unplaced)
    ));
    assert!(matches!(
        default_worktree_base(Some(OsString::from("rel")), Some(OsString::from("rel2"))),
        Err(WorktreeRootRefusal::Unplaced)
    ));
    for bad in ["", ".", "..", "a/b", "a\0b"] {
        assert!(matches!(
            default_worktree_root(
                Some(OsString::from("/state")),
                None,
                bad
            ),
            Err(WorktreeRootRefusal::InvalidRealm(r)) if r == bad
        ));
    }
}

#[test]
fn validates_and_refuses_tmp_symlink_tmpfs_and_git_worktrees() {
    let base = persistent_tempdir();
    let ok_root = base.path().join("valid-trees/brokkr");
    let validated = validate_worktree_root_with(&ok_root, |_| Ok(FsKind::Other)).unwrap();
    assert_eq!(
        validated,
        base.path()
            .canonicalize()
            .unwrap()
            .join("valid-trees/brokkr")
    );

    // Non-absolute path refused.
    assert!(matches!(
        validate_worktree_root_with(Path::new("relative/trees"), |_| Ok(FsKind::Other)),
        Err(WorktreeRootRefusal::NotAbsolute(_))
    ));

    // Climbing via '..' beneath missing directory refused.
    assert!(matches!(
        validate_worktree_root_with(&base.path().join("missing/../escape"), |_| Ok(
            FsKind::Other
        )),
        Err(WorktreeRootRefusal::ClimbsMissing { .. })
    ));

    // Existing file (not a directory) refused.
    let file = base.path().join("not-a-dir");
    std::fs::write(&file, "x").unwrap();
    assert!(matches!(
        validate_worktree_root_with(&file, |_| Ok(FsKind::Other)),
        Err(WorktreeRootRefusal::NotADirectory { .. })
    ));

    // Dangling symlink refused as Unreadable.
    let dangling = base.path().join("dangling-link");
    symlink(base.path().join("does-not-exist"), &dangling).unwrap();
    assert!(matches!(
        validate_worktree_root_with(&dangling, |_| Ok(FsKind::Other)),
        Err(WorktreeRootRefusal::Unreadable { .. })
    ));

    // Literal /tmp refused.
    assert!(matches!(
        validate_worktree_root_with(Path::new("/tmp/brokkr-trees"), |_| Ok(FsKind::Other)),
        Err(WorktreeRootRefusal::UnderTmp { .. })
    ));

    // Symlink outside /tmp pointing into /tmp refused as UnderTmp
    // (explicitly under /tmp so macOS does not use $TMPDIR under /var/folders).
    let tmp_target = tempfile::tempdir_in("/tmp").unwrap();
    let link_to_tmp = base.path().join("link-into-tmp");
    symlink(tmp_target.path(), &link_to_tmp).unwrap();
    assert!(matches!(
        validate_worktree_root_with(&link_to_tmp.join("realm"), |_| Ok(FsKind::Other)),
        Err(WorktreeRootRefusal::UnderTmp { .. })
    ));

    // tmpfs filesystem refused by probe.
    assert!(matches!(
        validate_worktree_root_with(&ok_root, |_| Ok(FsKind::Tmpfs)),
        Err(WorktreeRootRefusal::OnTmpfs { .. })
    ));

    // Probe error fails closed as Unreadable.
    assert!(matches!(
        validate_worktree_root_with(&ok_root, |_| Err(io::Error::other("statfs failed"))),
        Err(WorktreeRootRefusal::Unreadable { .. })
    ));
}

#[test]
fn refuses_roots_inside_main_and_linked_git_worktrees_and_resolves_overrides() {
    let base = persistent_tempdir();
    let ok_root = base.path().join("valid-trees/brokkr");
    let validated = base
        .path()
        .canonicalize()
        .unwrap()
        .join("valid-trees/brokkr");
    // Inside a main Git checkout AND inside a linked Git worktree are both refused.
    let repo = base.path().join("main-repo");
    std::fs::create_dir(&repo).unwrap();
    let _oid = init_git_repo(&repo, "main");
    let linked = base.path().join("linked-wt");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            linked.to_str().unwrap(),
        ],
    );
    assert!(matches!(
        validate_worktree_root_with(&repo.join("sub/trees"), |_| Ok(FsKind::Other)),
        Err(WorktreeRootRefusal::InsideWorktree { worktree, .. })
        if worktree == repo.canonicalize().unwrap()
    ));
    assert!(matches!(
        validate_worktree_root_with(&linked.join("nested"), |_| Ok(FsKind::Other)),
        Err(WorktreeRootRefusal::InsideWorktree { worktree, .. })
        if worktree == linked.canonicalize().unwrap()
    ));

    // Clean up git worktree before tempdir drops.
    git(&repo, &["worktree", "remove", linked.to_str().unwrap()]);

    // Real probe_fs_kind + validate_worktree_root + resolve_worktree_root smoke check.
    let _kind = probe_fs_kind(base.path()).unwrap();
    assert!(matches!(
        validate_worktree_root(Path::new("/tmp/brokkr-smoke")),
        Err(WorktreeRootRefusal::UnderTmp { .. })
    ));
    let declared = BTreeMap::from([("brokkr".to_string(), ok_root.clone())]);
    let resolved =
        resolve_worktree_root_with(&declared, None, None, "brokkr", |_| Ok(FsKind::Other)).unwrap();
    assert_eq!(resolved, validated);
    let fallback = resolve_worktree_root_with(
        &BTreeMap::new(),
        Some(base.path().as_os_str().to_os_string()),
        None,
        "other",
        |_| Ok(FsKind::Other),
    )
    .unwrap();
    assert_eq!(
        fallback,
        base.path()
            .canonicalize()
            .unwrap()
            .join("brokkr/worktrees/other")
    );
    let _ = resolve_worktree_root(
        &BTreeMap::new(),
        Some(OsString::from("/tmp")),
        None,
        "brokkr",
    )
    .unwrap_err();
}

#[test]
fn resolves_base_commit_and_enforces_branch_ownership() {
    let dir = tempdir().unwrap();
    let non_git = dir.path().join("plain");
    std::fs::create_dir(&non_git).unwrap();

    // Non-git directory returns None when --base is omitted, and refuses explicit --base.
    assert_eq!(
        resolve_base_commit(&non_git, None, Some("main")).unwrap(),
        None
    );
    assert!(matches!(
        resolve_base_commit(&non_git, Some("HEAD"), Some("main")),
        Err(BaseCommitError::Unresolvable { .. })
    ));

    // Unborn git repository returns None when --base is omitted.
    let unborn = dir.path().join("unborn");
    std::fs::create_dir(&unborn).unwrap();
    git(&unborn, &["init", "-q", "-b", "main"]);
    assert_eq!(
        resolve_base_commit(&unborn, None, Some("main")).unwrap(),
        None
    );

    // Git repo with commits: default resolves realm's default_branch even when HEAD is elsewhere.
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let main_oid = init_git_repo(&repo, "main");
    git(&repo, &["checkout", "-q", "-b", "side"]);
    std::fs::write(repo.join("side.txt"), "side\n").unwrap();
    git(&repo, &["add", "side.txt"]);
    git(&repo, &["commit", "-q", "-m", "side commit"]);
    let side_oid = CommitOid::parse(&git(&repo, &["rev-parse", "HEAD"])).unwrap();
    assert_ne!(main_oid, side_oid);

    // Omitting --base resolves the realm's default branch ('main'), NOT checked-out 'side'.
    assert_eq!(
        resolve_base_commit(&repo, None, Some("main")).unwrap(),
        Some(main_oid.clone())
    );

    // Explicit --base resolves the named revision ('side' or short SHA).
    assert_eq!(
        resolve_base_commit(&repo, Some("side"), Some("main")).unwrap(),
        Some(side_oid.clone())
    );
    assert_eq!(
        resolve_base_commit(&repo, Some(&side_oid.as_str()[..8]), Some("main")).unwrap(),
        Some(side_oid.clone())
    );
    // Unmapped repo falls back to HEAD.
    assert_eq!(
        resolve_base_commit(&repo, None, None).unwrap(),
        Some(side_oid.clone())
    );
    // Invalid / unresolvable explicit --base refused with typed errors.
    for bad in ["", "   ", "-v", "--all"] {
        assert!(matches!(
            resolve_base_commit(&repo, Some(bad), Some("main")),
            Err(BaseCommitError::InvalidRevision(_))
        ));
    }
    assert!(matches!(
        resolve_base_commit(&repo, Some("no-such-ref"), Some("main")),
        Err(BaseCommitError::Unresolvable { rev, .. }) if rev == "no-such-ref"
    ));

    // Injectable git runner covers GitIo and InvalidOid.
    assert!(matches!(
        resolve_base_commit_with(&repo, Some("main"), None, |_, _| Err(io::Error::other(
            "no git"
        ))),
        Err(BaseCommitError::GitIo { .. })
    ));
    assert!(matches!(
        resolve_base_commit_with(&repo, Some("main"), None, |_, _| Ok(GitOutput {
            code: Some(0),
            stdout: "not-a-hex-oid".into(),
            stderr: String::new(),
        })),
        Err(BaseCommitError::InvalidOid { .. })
    ));
}

#[test]
fn enforces_worktree_branch_ownership_and_keeps_work_order_branch() {
    let dir = tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let main_oid = init_git_repo(&repo, "main");
    // Branch availability: free branch succeeds; foreign existing branch refused by name;
    // work order's own existing tree record keeps its branch.
    let wo_key = TreeKey::work_order(WorkOrderId::from_number(5).unwrap());
    assert_eq!(
        check_branch_available(&repo, "brokkr", &wo_key, None).unwrap(),
        "brokkr/WO-5"
    );

    // Create a foreign branch with the same name and no tree record -> refused by name!
    git(&repo, &["branch", "brokkr/WO-5", "main"]);
    assert_eq!(
        check_branch_available(&repo, "brokkr", &wo_key, None),
        Err(WorktreeBranchError::ForeignBranchExists {
            branch: "brokkr/WO-5".into(),
            repo: repo.clone(),
            key: wo_key.clone(),
        })
    );

    // When a tree record owns brokkr/WO-5, a later entry for WO-5 keeps its branch.
    let record = TreeRecord {
        key: wo_key.clone(),
        path: PathBuf::from("/state/wt/brokkr/WO-5"),
        realm: "brokkr".into(),
        branch: "brokkr/WO-5".into(),
        base: main_oid.clone(),
        state: TreeState::Active,
        created_at: "2026-12-06T00:00:00Z".into(),
    };
    assert_eq!(
        check_branch_available(&repo, "brokkr", &wo_key, Some(&record)).unwrap(),
        "brokkr/WO-5"
    );

    // Cross-realm regression (item 4): a WO-5 record belonging to realm 'brokkr' does NOT
    // authorize an existing brokkr/WO-5 branch in realm 'beta'; refuse with ForeignBranchExists.
    assert_eq!(
        check_branch_available(&repo, "beta", &wo_key, Some(&record)),
        Err(WorktreeBranchError::ForeignBranchExists {
            branch: "brokkr/WO-5".into(),
            repo: repo.clone(),
            key: wo_key.clone(),
        })
    );
    // When realm 'beta' does not have brokkr/WO-5 in its repo yet, it may create it despite
    // realm 'brokkr' owning WO-5 in a shared hearth journal.
    assert_eq!(
        check_branch_available_with(&repo, "beta", &wo_key, Some(&record), |_, _| Ok(false))
            .unwrap(),
        "brokkr/WO-5"
    );

    // Mismatched record key refused.
    let other_key = TreeKey::entry(1).unwrap();
    assert_eq!(
        check_branch_available(&repo, "brokkr", &other_key, Some(&record)),
        Err(WorktreeBranchError::RecordKeyMismatch {
            expected: other_key.clone(),
            found: wo_key,
        })
    );

    // Git check failure surfaced via typed error.
    let probe_err = WorktreeBranchError::GitCheckFailed {
        repo: repo.clone(),
        detail: "boom".into(),
    };
    assert_eq!(
        check_branch_available_with(&repo, "brokkr", &other_key, None, |_, _| Err(
            probe_err.clone()
        )),
        Err(probe_err)
    );
}

#[test]
fn covers_normalized_segments_non_dir_traversal_and_git_probe_edges() {
    let base = persistent_tempdir();
    let sub = base.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let normalized = base.path().join("./sub/../valid-wt");
    assert_eq!(
        validate_worktree_root_with(&normalized, |_| Ok(FsKind::Other)).unwrap(),
        base.path().canonicalize().unwrap().join("valid-wt")
    );

    // Traversing beneath a regular file fails closed with Unreadable (ENOTDIR).
    let file = base.path().join("plain-file");
    std::fs::write(&file, "x").unwrap();
    assert!(matches!(
        validate_worktree_root_with(&file.join("child"), |_| Ok(FsKind::Other)),
        Err(WorktreeRootRefusal::Unreadable { .. })
    ));

    // Probe real filesystem kinds on a tmpfs mount (e.g. /dev/shm on Linux,
    // since GitHub ubuntu-latest mounts /tmp on ext4) and persistent workspace dir.
    #[cfg(target_os = "linux")]
    {
        let tmpfs = [Path::new("/dev/shm"), Path::new("/run"), Path::new("/tmp")]
            .into_iter()
            .find(|p| matches!(probe_fs_kind(p), Ok(FsKind::Tmpfs)));
        assert!(
            tmpfs.is_some(),
            "expected a Linux tmpfs mount among /dev/shm, /run, /tmp"
        );
    }
    assert!(probe_fs_kind(Path::new("/tmp")).is_ok());
    assert_eq!(
        probe_fs_kind(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap(),
        FsKind::Other
    );

    // local_branch_exists_with covers IO error and non-0/1 exit codes.
    let err = local_branch_exists_with(base.path(), "brokkr/entry-1", |_, _| {
        Err(io::Error::other("io-fail"))
    })
    .unwrap_err();
    assert!(
        matches!(err, WorktreeBranchError::GitCheckFailed { ref detail, .. } if detail.contains("io-fail")),
        "{err:?}"
    );
    let non_git_err =
        check_branch_available(base.path(), "brokkr", &TreeKey::entry(1).unwrap(), None)
            .unwrap_err();
    assert!(matches!(
        non_git_err,
        WorktreeBranchError::GitCheckFailed { .. }
    ));
    assert!(
        non_git_err
            .to_string()
            .contains("cannot inspect Git branches"),
        "{non_git_err}"
    );

    let dot_git_err = enclosing_git_worktree_with(base.path(), base.path(), |_| {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
    })
    .unwrap_err();
    assert!(matches!(
        dot_git_err,
        WorktreeRootRefusal::Unreadable { .. }
    ));
    assert!(
        dot_git_err.to_string().contains("cannot be inspected"),
        "{dot_git_err}"
    );
}

#[test]
fn resolve_base_commit_uses_origin_default_branch_and_refuses_when_missing() {
    let dir = tempdir().unwrap();
    let remote_only = dir.path().join("remote-only");
    std::fs::create_dir(&remote_only).unwrap();
    let origin_main = init_git_repo(&remote_only, "main");
    git(
        &remote_only,
        &[
            "update-ref",
            "refs/remotes/origin/main",
            origin_main.as_str(),
        ],
    );
    git(&remote_only, &["checkout", "-q", "-b", "topic"]);
    std::fs::write(remote_only.join("topic.txt"), "topic\n").unwrap();
    git(&remote_only, &["add", "topic.txt"]);
    git(&remote_only, &["commit", "-q", "-m", "topic commit"]);
    git(&remote_only, &["branch", "-D", "main"]);
    let topic_oid = CommitOid::parse(&git(&remote_only, &["rev-parse", "HEAD"])).unwrap();
    assert_ne!(origin_main, topic_oid);
    assert_eq!(
        resolve_base_commit(&remote_only, None, Some("main")).unwrap(),
        Some(origin_main)
    );
    git(
        &remote_only,
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let missing_err = resolve_base_commit(&remote_only, None, Some("main")).unwrap_err();
    assert!(
        matches!(
            missing_err,
            BaseCommitError::DefaultBranchMissing { ref branch, .. } if branch == "main"
        ),
        "{missing_err}"
    );
    assert!(missing_err.to_string().contains("refs/remotes/origin/main"));
}

#[test]
fn unborn_orphan_branch_in_non_empty_repo_refuses_default_branch_missing() {
    let dir = tempdir().unwrap();
    let repo = dir.path().join("orphan-non-empty");
    std::fs::create_dir(&repo).unwrap();
    let _topic_oid = init_git_repo(&repo, "topic");
    git(&repo, &["checkout", "--orphan", "empty"]);
    git(&repo, &["rm", "-rf", "--quiet", "."]);

    // HEAD is unborn, but `topic` holds a commit, so missing `main` MUST fail closed.
    let err = resolve_base_commit(&repo, None, Some("main")).unwrap_err();
    assert!(
        matches!(
            err,
            BaseCommitError::DefaultBranchMissing { ref branch, .. } if branch == "main"
        ),
        "expected DefaultBranchMissing on unborn orphan in non-empty repo, got {err:?}"
    );

    // Non-zero rev-list failure also fails closed with DefaultBranchMissing.
    let stub_err = resolve_base_commit_with(&repo, None, Some("main"), |_, args| {
        if args == ["rev-parse", "--is-inside-work-tree"] {
            return Ok(GitOutput {
                code: Some(0),
                stdout: "true".into(),
                stderr: String::new(),
            });
        }
        Ok(GitOutput {
            code: Some(128),
            stdout: String::new(),
            stderr: "rev-list failed".into(),
        })
    })
    .unwrap_err();
    assert!(matches!(
        stub_err,
        BaseCommitError::DefaultBranchMissing { ref branch, .. } if branch == "main"
    ));
}

/// A repository the pins refuse is no repository without a commit either: the
/// base refuses with the pins' cause, unasked. Mutation: `printed` answering
/// `Ok(None)` for a refusal.
#[test]
fn a_refused_repository_gives_no_base_commit() {
    crate::engine::tests::own_engine!();
    use brokkr_hands::hands::corpus::{stall_alternates, stalled};
    let dir = tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    init_git_repo(&repo, "main");
    let alternates = stall_alternates(&repo);
    let refusal = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap_err();
    assert!(refusal
        .to_string()
        .contains(&alternates.display().to_string()));
    for (explicit, declared) in [(None, Some("main")), (None, None), (Some("main"), None)] {
        let (base, waited) = stalled(|| resolve_base_commit(&repo, explicit, declared));
        let told = format!(
            "failed to invoke git in '{}' to resolve base revision: {refusal}",
            repo.display()
        );
        assert_eq!((base.unwrap_err().to_string(), waited), (told, 0));
    }
}

/// A repository that stalls is neither no repository nor one without the
/// branch: it refuses after one wait. Mutation: `printed` answering
/// `Ok(None)` for every error.
#[test]
fn a_stalled_repository_gives_no_base_commit_and_is_waited_on_once() {
    crate::engine::tests::own_engine!();
    use brokkr_hands::hands::corpus::{stall_branch, stall_included_config, stalled};
    let stalls: [fn(&Path); 2] = [|repo| drop(stall_included_config(repo)), stall_branch];
    for stall in stalls {
        let dir = tempdir().unwrap();
        let repo = dir.path().canonicalize().unwrap();
        init_git_repo(&repo, "main");
        stall(&repo);
        for (explicit, declared) in [(None, Some("main")), (None, None), (Some("main"), None)] {
            let (base, waited) = stalled(|| resolve_base_commit(&repo, explicit, declared));
            let error = base.unwrap_err();
            assert!(matches!(error, BaseCommitError::GitIo { .. }), "{error}");
            let told = error.to_string();
            assert!(
                told.ends_with("git question reached its deadline"),
                "{told}"
            );
            assert_eq!(waited, 1, "{explicit:?} {declared:?}");
        }
    }
}
