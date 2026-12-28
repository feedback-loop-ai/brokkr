use super::*;
use crate::engine::tests::git_commit;
use crate::engine::tests::git_helpers::{
    git_candidate, git_candidate_under, git_dirty, git_dirty_with_excludes, read_tree_with_excludes,
};

#[path = "../../../../../tests/support/separate_git_dir.rs"]
mod separate_git_dir;

fn arm_pinned_checkout(repo: &Path, boundary: HandsBoundary) -> Option<PinnedCheckout> {
    let trust = GitTrust::for_boundary_and_excludes(boundary, &[]);
    arm_checkout_pin_in(repo, trust, &GitEnvironment::capture())
        .ok()
        .flatten()
}

/// The production shared invocation and status arguments, composed in the
/// test as the removed product test helper did.
fn status_command(repo: &Path, untracked: Untracked, excludes: &[String]) -> Command {
    let trust = GitTrust::for_boundary_and_excludes(HandsBoundary::Namespace, excludes);
    let pins = resolve_pins(repo, trust).expect("test status command resolves");
    with_status_args(command_from_pins(&pins, trust), untracked, excludes)
}

#[test]
fn the_four_readings_keep_the_ship_decision() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let head = git_commit(repo, "base");
    assert_eq!(git_head(repo), Some(head));
    assert_eq!(
        (
            read_tree_pinned(repo, HandsBoundary::Namespace, None),
            git_dirty(repo)
        ),
        (TreeReading::Clean, false)
    );
    std::fs::write(repo.join("base.txt"), "edited").unwrap();
    assert_eq!(
        (
            read_tree_pinned(repo, HandsBoundary::Namespace, None),
            git_dirty(repo)
        ),
        (TreeReading::Dirty, true)
    );
    std::fs::write(repo.join(".git/index"), "not an index").unwrap();
    assert_eq!(
        (
            read_tree_pinned(repo, HandsBoundary::Namespace, None),
            git_dirty(repo)
        ),
        (TreeReading::Refused, true),
        "the ship decision counts a refused tree reading as dirty"
    );
    let absent_root = tempfile::tempdir().unwrap();
    let missing = absent_root.path().join("missing");
    assert_eq!(
        (
            read_tree_pinned(&missing, HandsBoundary::Namespace, None),
            git_dirty(&missing)
        ),
        (TreeReading::Unrun, true)
    );
    assert_eq!(git_head(&missing), None);
}

#[test]
fn no_repository_empty_repository_and_ignored_edits_read_gits_answer() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        read_tree_pinned(dir.path(), HandsBoundary::Namespace, None),
        TreeReading::Refused
    );
    assert_eq!(git_head(dir.path()), None);
    crate::realms::tests::initialised(dir.path());
    assert_eq!(
        read_tree_pinned(dir.path(), HandsBoundary::Namespace, None),
        TreeReading::Clean
    );
    std::fs::write(dir.path().join(".gitignore"), "ignored\n").unwrap();
    git_commit(dir.path(), "base");
    std::fs::write(dir.path().join("ignored"), "edited").unwrap();
    assert_eq!(
        read_tree_pinned(dir.path(), HandsBoundary::Namespace, None),
        TreeReading::Clean
    );
}

#[test]
fn nested_excluded_scratch_reads_clean_consistently_with_ship_dirty_check() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    git_commit(repo, "base");

    let excludes = vec![".tmp".to_string()];
    let nested = repo.join("build/.tmp/cache");
    std::fs::create_dir_all(nested.parent().unwrap()).unwrap();
    std::fs::write(
        &nested,
        "transient
",
    )
    .unwrap();

    assert_eq!(
        read_tree_with_excludes(repo, Untracked::All, &excludes),
        TreeReading::Clean
    );
    assert!(
        !git_dirty_with_excludes(repo, &excludes),
        "ship dirty check must use --untracked-files=all when excludes are active"
    );

    // A non-excluded sibling file inside the same untracked dir still reports dirty.
    std::fs::write(
        repo.join("build/real.txt"),
        "deliverable
",
    )
    .unwrap();
    assert_eq!(
        read_tree_with_excludes(repo, Untracked::All, &excludes),
        TreeReading::Dirty
    );
    assert!(git_dirty_with_excludes(repo, &excludes));

    // Non-repo refuses, and classify_porcelain_z fails closed on short, malformed, tracked, or non-UTF-8 records.
    let non_repo = tempfile::tempdir().unwrap();
    assert_eq!(
        read_tree_with_excludes(non_repo.path(), Untracked::All, &excludes),
        TreeReading::Refused
    );
    for raw in [
        b"ab\0".as_slice(),
        b"??Xfoo\0".as_slice(),
        b" M tracked.txt\0".as_slice(),
        b"?? bad-\xff\0".as_slice(),
    ] {
        assert_eq!(classify_porcelain_z(raw, &excludes), TreeReading::Dirty);
    }
}

#[test]
fn safe_directory_is_omitted_for_non_opted_reads_and_scoped_when_opted_in() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let excludes = vec![".tmp".to_string()];
    let expected = format!("safe.directory={}", repo.display());

    let args_of = |cmd: Command| -> Vec<String> {
        cmd.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    };

    let plain_status = args_of(status_command(repo, Untracked::AsConfigured, &[]));
    assert!(
        !plain_status.iter().any(|a| a.contains("safe.directory")),
        "non-opted status must not pass safe.directory: {plain_status:?}"
    );
    let plain_rev = args_of(rev_parse_command(repo, &["HEAD"], GitTrust::Ownership).unwrap());
    assert!(
        !plain_rev.iter().any(|a| a.contains("safe.directory")),
        "non-opted rev-parse must not pass safe.directory: {plain_rev:?}"
    );

    let opted_status = args_of(status_command(repo, Untracked::All, &excludes));
    assert!(
        opted_status.iter().any(|a| a == &expected),
        "{opted_status:?}"
    );
    assert!(!opted_status.iter().any(|a| a == "safe.directory=*"));

    let opted_rev = args_of(rev_parse_command(repo, &["HEAD"], GitTrust::VerifySnapshot).unwrap());
    assert!(opted_rev.iter().any(|a| a == &expected), "{opted_rev:?}");
    assert!(!opted_rev.iter().any(|a| a == "safe.directory=*"));

    git_commit(repo, "init");
    let head = git_head(repo).expect("unscoped git_head");
    assert_eq!(
        git_head_scoped(repo, GitTrust::Ownership)
            .unwrap()
            .as_deref(),
        Some(head.as_str())
    );
    assert_eq!(
        git_head_scoped(repo, GitTrust::VerifySnapshot)
            .unwrap()
            .as_deref(),
        Some(head.as_str())
    );
    assert_eq!(
        git_head_scoped(repo, GitTrust::Container)
            .unwrap()
            .as_deref(),
        Some(head.as_str())
    );

    // Every trust mode reads HEAD with the shared pinned invocation; the
    // foreign-owner scoping itself is exercised through a wrapper PATH in
    // `container_trust_scopes_subdirectory_to_enclosing_checkout_root`.
    for trust in [
        GitTrust::Ownership,
        GitTrust::VerifySnapshot,
        GitTrust::Container,
    ] {
        let out = rev_parse_command(repo, &["HEAD"], trust)
            .unwrap()
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "trust={trust:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), head);
    }
}

#[test]
fn parse_candidate_distinguishes_present_unreadable_tree_and_no_commit() {
    assert_eq!(
        parse_candidate(Some("head-oid\ntree-oid"), || unreachable!()),
        GitCandidate::Present {
            head: "head-oid".to_string(),
            tree: "tree-oid".to_string(),
        }
    );
    assert_eq!(
        parse_candidate(Some("malformed-single-line"), || {
            MissingCandidateProbe::Unreadable
        }),
        GitCandidate::UnreadableTree
    );
    assert_eq!(
        parse_candidate(Some("malformed-single-line"), || {
            MissingCandidateProbe::UnbornHead
        }),
        GitCandidate::NoCommit
    );
    assert_eq!(
        parse_candidate(None, || MissingCandidateProbe::Unreadable),
        GitCandidate::UnreadableTree
    );
    assert_eq!(
        parse_candidate(None, || MissingCandidateProbe::NotAGitRepo),
        GitCandidate::NoCommit
    );
    assert!(is_unborn_symref(Some("refs/heads/main")));
    assert!(!is_unborn_symref(Some("FETCH_HEAD")));
    assert!(!is_unborn_symref(None));
}

#[test]
fn git_candidate_distinguishes_unborn_head_from_corrupt_head_and_corrupt_loose_ref() {
    let dir = tempfile::tempdir().unwrap();

    // Non-Git directory -> NoCommit.
    let non_repo = dir.path().join("non-repo");
    std::fs::create_dir_all(&non_repo).unwrap();
    assert_eq!(git_candidate(&non_repo), GitCandidate::NoCommit);

    // Genuinely unborn repository (root and subdirectory without local `.git`) -> NoCommit.
    let unborn = dir.path().join("unborn");
    let unborn_sub = unborn.join("sub");
    std::fs::create_dir_all(&unborn_sub).unwrap();
    crate::realms::tests::initialised(&unborn);
    assert_eq!(git_candidate(&unborn), GitCandidate::NoCommit);
    assert_eq!(git_candidate(&unborn_sub), GitCandidate::NoCommit);

    // Existing repository with malformed/corrupt HEAD (`garbage\n`) -> UnreadableTree.
    let corrupt_head = dir.path().join("corrupt-head");
    std::fs::create_dir_all(&corrupt_head).unwrap();
    git_commit(&corrupt_head, "base");
    std::fs::write(corrupt_head.join(".git/HEAD"), "garbage\n").unwrap();
    assert_eq!(git_candidate(&corrupt_head), GitCandidate::UnreadableTree);
    assert_eq!(git_head(&corrupt_head), None);

    // Existing repository whose loose branch ref is corrupt (`not-a-sha\n`) -> UnreadableTree.
    let corrupt_ref = dir.path().join("corrupt-ref");
    std::fs::create_dir_all(&corrupt_ref).unwrap();
    git_commit(&corrupt_ref, "base");
    let symref = std::fs::read_to_string(corrupt_ref.join(".git/HEAD")).unwrap();
    let rel = symref.trim().strip_prefix("ref: ").unwrap();
    std::fs::write(corrupt_ref.join(".git").join(rel), "not-a-sha\n").unwrap();
    assert_eq!(git_candidate(&corrupt_ref), GitCandidate::UnreadableTree);
}

#[test]
fn git_candidate_and_head_never_walk_upward_past_corrupt_nested_git_even_with_colon_parent() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("has:colon");
    let nested = parent.join("nested");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::write(
        parent.join(".gitignore"),
        "nested/\nvalid/\nwt/\nsymdir/\nsymfile/\ndangling/\n",
    )
    .unwrap();
    let parent_head = git_commit(&parent, "parent-commit");
    assert_eq!(git_head(&parent).as_deref(), Some(parent_head.as_str()));

    // Corrupt nested `.git/HEAD` under a parent path containing `:` must fail
    // closed for BOTH `git_candidate_under` and `git_head_under`.
    std::fs::create_dir_all(&nested).unwrap();
    crate::realms::tests::initialised(&nested);
    std::fs::write(nested.join(".git/HEAD"), "garbage\n").unwrap();
    for boundary in [HandsBoundary::Namespace, HandsBoundary::Container] {
        assert_eq!(
            git_candidate_under(&nested, boundary),
            GitCandidate::UnreadableTree
        );
        assert_eq!(git_head_under(&nested, boundary), None);
    }

    // Valid nested primary checkout, linked worktree gitfile, and symlinked
    // `.git` dir/gitfile under `has:colon` all resolve cleanly.
    let valid = parent.join("valid");
    std::fs::create_dir_all(&valid).unwrap();
    let valid_head = git_commit(&valid, "valid-commit");
    assert_eq!(git_head(&valid).as_deref(), Some(valid_head.as_str()));
    assert!(matches!(
        git_candidate(&valid),
        GitCandidate::Present { ref head, .. } if head == &valid_head
    ));

    let wt = parent.join("wt");
    let add = Command::new("git")
        .current_dir(&parent)
        .args(["worktree", "add", "-q", "-b", "wt-branch"])
        .arg(&wt)
        .output()
        .unwrap();
    assert!(add.status.success(), "{:?}", add.stderr);
    assert_eq!(git_head(&wt).as_deref(), Some(parent_head.as_str()));
    assert!(matches!(
        git_candidate(&wt),
        GitCandidate::Present { ref head, .. } if head == &parent_head
    ));

    let symdir = parent.join("symdir");
    std::fs::create_dir_all(&symdir).unwrap();
    std::os::unix::fs::symlink(valid.join(".git"), symdir.join(".git")).unwrap();
    assert_eq!(git_head(&symdir).as_deref(), Some(valid_head.as_str()));

    let symfile = parent.join("symfile");
    std::fs::create_dir_all(&symfile).unwrap();
    std::os::unix::fs::symlink(wt.join(".git"), symfile.join(".git")).unwrap();
    assert_eq!(git_head(&symfile).as_deref(), Some(parent_head.as_str()));

    // Dangling `.git` symlink fails closed rather than inheriting parent HEAD.
    let dangling = parent.join("dangling");
    std::fs::create_dir_all(&dangling).unwrap();
    std::os::unix::fs::symlink(dir.path().join("no-such-git"), dangling.join(".git")).unwrap();
    assert_eq!(git_head(&dangling), None);
    assert_eq!(git_candidate(&dangling), GitCandidate::UnreadableTree);

    // Corrupt linked worktree HEAD fails closed too.
    let gitfile = std::fs::read_to_string(wt.join(".git")).unwrap();
    let wt_gitdir = gitfile.trim().strip_prefix("gitdir: ").unwrap();
    std::fs::write(Path::new(wt_gitdir).join("HEAD"), "garbage\n").unwrap();
    assert_eq!(git_head(&wt), None);
    assert_eq!(git_candidate(&wt), GitCandidate::UnreadableTree);

    // Subdirectory without its own `.git`, or with only a planted empty `.git/`
    // directory, still observes the enclosing repo (matching gate tree checks).
    let subdir = valid.join("sub");
    std::fs::create_dir_all(&subdir).unwrap();
    assert_eq!(git_head(&subdir).as_deref(), Some(valid_head.as_str()));
    std::fs::create_dir_all(subdir.join(".git")).unwrap();
    assert!(!has_local_git(&subdir));
    assert_eq!(git_head(&subdir).as_deref(), Some(valid_head.as_str()));

    // Direct helper edge-branch coverage (`same_canonical_dir`, `same_canonical_toplevel`,
    // `split_toplevel_and_tail`, `bounded_tail`).
    let absent = dir.path().join("absent");
    assert!(!same_canonical_dir(&absent, valid.as_os_str().as_bytes()));
    assert!(!same_canonical_dir(&valid, absent.as_os_str().as_bytes()));
    assert!(!same_canonical_toplevel(&valid, None));
    assert!(!same_canonical_toplevel(&valid, Some(b"no-newline")));
    assert_eq!(split_toplevel_and_tail(b"no-newline", 1), None);
    assert_eq!(split_toplevel_and_tail(b"single-line\n", 1), None);
    assert_eq!(bounded_tail(&valid, None, 1), None);
    assert_eq!(bounded_tail(&valid, Some(b"single-line\n"), 1), None);
}

#[test]
fn container_trust_scopes_subdirectory_to_enclosing_checkout_root() {
    const CHILD_REPO: &str = "BROKKR_TEST_CONTAINER_TRUST_REPO";
    const CHILD_HEAD: &str = "BROKKR_TEST_CONTAINER_TRUST_HEAD";
    if let (Some(repo), Some(head)) = (std::env::var_os(CHILD_REPO), std::env::var_os(CHILD_HEAD)) {
        let repo = PathBuf::from(repo);
        let head = head.to_string_lossy().into_owned();
        let sub = repo.join("nested/pkg");
        for (trust, expect_ok) in [
            (GitTrust::Container, true),
            (GitTrust::VerifySnapshot, false),
            (GitTrust::Ownership, false),
        ] {
            let out = rev_parse_command(&sub, &["HEAD"], trust)
                .map(|mut command| command.output().unwrap())
                .unwrap_or_else(|_| {
                    let mut command = Command::new("git");
                    command
                        .current_dir(&sub)
                        .args(["rev-parse", "HEAD"])
                        .output()
                        .unwrap()
                });
            assert_eq!(
                out.status.success(),
                expect_ok,
                "trust={trust:?} stderr={}",
                String::from_utf8_lossy(&out.stderr)
            );
            if expect_ok {
                assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), head);
            }
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("checkout");
    let sub = repo.join("nested/pkg");
    std::fs::create_dir_all(&sub).unwrap();
    let head = git_commit(&repo, "init");

    let empty_cfg = dir.path().join("empty.gitconfig");
    std::fs::write(&empty_cfg, "").unwrap();
    let expected_root = format!(
        "safe.directory={}",
        std::fs::canonicalize(&repo).unwrap().display()
    );

    let cmd = rev_parse_command(&sub, &["HEAD"], GitTrust::Container).unwrap();
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(args.iter().any(|a| a == &expected_root), "{args:?}");
    assert!(!args.iter().any(|a| a == "safe.directory=*"), "{args:?}");
    assert!(
        [
            "core.hooksPath=/dev/null",
            "core.fsmonitor=false",
            "core.useBuiltinFSMonitor=false",
            "core.useReplaceRefs=false",
        ]
        .iter()
        .all(|flag| args.windows(2).any(|pair| pair == ["-c", *flag])),
        "missing hardening flag: {args:?}"
    );
    assert_scrubbed_git_envs(&cmd, "GIT_INDEX_FILE");

    // Under a wrapper PATH injecting GIT_TEST_ASSUME_DIFFERENT_OWNER=1 into
    // every git child (including the pin resolver), Container trust scopes to
    // the enclosing checkout root so a subdirectory --repo reads HEAD cleanly,
    // while literal-directory VerifySnapshot and unscoped Ownership refuse.
    let bin_dir = tempfile::tempdir().unwrap();
    let foreign_path = foreign_owner_git_path(bin_dir.path());
    let test_name = concat!(
        module_path!(),
        "::container_trust_scopes_subdirectory_to_enclosing_checkout_root"
    )
    .strip_prefix("brokkr_runtime::")
    .unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name])
        .env("PATH", foreign_path)
        .env(CHILD_REPO, &repo)
        .env(CHILD_HEAD, &head)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "foreign-owner trust child failed: {}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    assert_eq!(
        GitTrust::for_boundary_and_excludes(HandsBoundary::Container, &[]),
        GitTrust::Container
    );
    assert_eq!(
        GitTrust::for_boundary_and_excludes(HandsBoundary::Namespace, &[".tmp".to_string()]),
        GitTrust::VerifySnapshot
    );
    assert_eq!(
        GitTrust::for_boundary_and_excludes(HandsBoundary::Namespace, &[]),
        GitTrust::Ownership
    );
}

#[test]
fn ownership_refusal_never_collapses_into_not_a_git_repo_or_no_commit() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("checkout");
    let sub = repo.join("packages/app");
    std::fs::create_dir_all(&sub).unwrap();
    let _head = git_commit(&repo, "init");

    let empty_cfg = dir.path().join("empty.gitconfig");
    std::fs::write(&empty_cfg, "").unwrap();

    let foreign_git = |dir: &Path, args: &[&str]| {
        Command::new("git")
            .current_dir(dir)
            .env_clear()
            .env(
                "PATH",
                std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin".into()),
            )
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &empty_cfg)
            .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
            .args(args)
            .output()
            .unwrap()
    };

    // Real Git ownership refusal from a subdirectory (and from the checkout root).
    let sub_out = foreign_git(&sub, &["rev-parse", "--git-dir"]);
    assert!(!sub_out.status.success());
    assert!(is_ownership_refusal(&sub_out.stderr));
    assert_eq!(
        classify_missing_git_dir(Ok(sub_out), true),
        Some(MissingCandidateProbe::OwnershipRefused)
    );

    let root_out = foreign_git(&repo, &["rev-parse", "--show-toplevel"]);
    assert!(!root_out.status.success());
    assert_eq!(
        classify_local_toplevel(&repo, Ok(root_out)),
        Some(MissingCandidateProbe::OwnershipRefused)
    );

    // Invoke errors and enclosing-checkout non-ownership failures also fail closed.
    assert_eq!(
        classify_local_toplevel(
            &repo,
            Err(std::io::Error::from(std::io::ErrorKind::NotFound))
        ),
        Some(MissingCandidateProbe::Unreadable)
    );
    assert_eq!(
        classify_missing_git_dir(
            Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
            false
        ),
        Some(MissingCandidateProbe::Unreadable)
    );
    let non_owner_fail = std::process::Command::new("git")
        .current_dir(dir.path())
        .args(["rev-parse", "--git-dir"])
        .output()
        .unwrap();
    assert_eq!(
        classify_local_toplevel(&repo, Ok(non_owner_fail.clone())),
        Some(MissingCandidateProbe::Unreadable)
    );
    assert_eq!(
        classify_missing_git_dir(Ok(non_owner_fail), true),
        Some(MissingCandidateProbe::Unreadable)
    );
    assert_eq!(
        parse_candidate(None, || MissingCandidateProbe::OwnershipRefused),
        GitCandidate::OwnershipRefused
    );
}

#[test]
fn ro_guard_git_dirs_fails_closed_on_malformed_escaped_or_unreadable_git() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let nested = repo.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let _ = git_commit(&repo, "init");

    // Corrupt local `.git` inside an enclosing repo must fail closed rather than climb.
    std::fs::create_dir_all(nested.join(".git")).unwrap();
    std::fs::write(nested.join(".git/HEAD"), "garbage\n").unwrap();
    assert!(git_dirs_for_ro_guard(&nested).is_err());

    for malformed in [b"no-trailing-lf".as_slice(), b"relative\n", b"\n"] {
        assert!(matches!(
            guard_git_path(&repo, malformed),
            Err(SnapshotError::Io { path, source })
                if path == repo && source.kind() == std::io::ErrorKind::InvalidData
        ));
    }

    // Ownership refusal without enclosing git still fails closed.
    let empty_cfg = dir.path().join("empty.gitconfig");
    std::fs::write(&empty_cfg, "").unwrap();
    let refused = Command::new("git")
        .current_dir(&repo)
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin".into()),
        )
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty_cfg)
        .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
        .args(["rev-parse", "--git-dir"])
        .output()
        .unwrap();
    assert!(classify_ro_guard_git_dirs(&repo, false, Ok(refused)).is_err());
    let non_repo_fail = std::process::Command::new("git")
        .current_dir(dir.path())
        .args(["rev-parse", "--git-dir"])
        .output()
        .unwrap();
    assert!(classify_ro_guard_git_dirs(&repo, true, Ok(non_repo_fail)).is_err());
    let missing = dir.path().join("missing");
    assert!(matches!(
        git_dirs_for_ro_guard(&missing),
        Err(SnapshotError::Io { path, source }) if path == missing && source.kind() == std::io::ErrorKind::NotFound
    ));
    let mut ask_container =
        |dir: &Path, specs: &[&str]| rev_parse_output(dir, specs, GitTrust::Container);
    assert!(matches!(
        read_guard_git_path(&missing, "--git-dir", &mut ask_container),
        Err(SnapshotError::Io { path, source }) if path == missing && source.kind() == std::io::ErrorKind::NotFound
    ));
    assert!(matches!(
        read_guard_git_path(dir.path(), "--git-dir", &mut ask_container),
        Err(SnapshotError::Io { path, source }) if path == dir.path() && source.kind() == std::io::ErrorKind::Other
    ));
    for failing_query in ["--git-dir", "--git-common-dir"] {
        assert!(matches!(
            git_dirs_for_ro_guard_with(&repo, |d, specs| {
                if specs.last() == Some(&failing_query) {
                    return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
                }
                rev_parse_output(d, specs, GitTrust::Container)
            }),
            Err(SnapshotError::Io { source, .. }) if source.kind() == std::io::ErrorKind::PermissionDenied
        ));
    }
    let bad_ok = std::process::Command::new("sh")
        .args(["-c", "printf 'single-line\n'"])
        .output()
        .unwrap();
    assert!(classify_ro_guard_git_dirs(&repo, false, Ok(bad_ok)).is_err());
    assert!(classify_ro_guard_git_dirs(
        &repo,
        false,
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    )
    .is_err());
}

#[test]
fn ro_guard_resolves_a_checkout_with_a_newline_in_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("checkout\nname");
    let sub = repo.join("packages/app");
    std::fs::create_dir_all(&sub).unwrap();
    git_commit(&repo, "init");

    let scope = git_dirs_for_ro_guard(&sub).unwrap();
    let snapshot = || {
        brokkr_hands::hands::snapshot_workspace_with_git_dirs(&sub, &[], None, Some(&scope))
            .unwrap()
    };
    let before = snapshot();
    assert_eq!(before, snapshot());
    std::fs::write(repo.join(".git/info/exclude"), "*.hidden\n").unwrap();
    assert_eq!(
        before.diff(&snapshot()).unwrap().modified,
        [PathBuf::from("[git-worktree]/info/exclude")]
    );
}

#[test]
fn missing_git_dir_named_like_ownership_message_is_not_an_ownership_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new("git")
        .current_dir(dir.path())
        .env("LC_ALL", "C")
        .env("GIT_DIR", "/detected dubious ownership")
        .args(["rev-parse", "--git-dir"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(128));
    assert_eq!(
        classify_missing_git_dir(Ok(out), false),
        Some(MissingCandidateProbe::NotAGitRepo)
    );
    assert!(!is_ownership_refusal(b""));
    assert!(!is_ownership_refusal(
        b"warning: ignored\nfatal: not a git repository\n"
    ));
    assert!(!is_ownership_refusal(
        b"fatal: not a git repository: '/a\nfatal: detected dubious ownership in repository at /b'\n"
    ));

    let cmd = git_command(dir.path(), GitTrust::Ownership).unwrap();
    assert_scrubbed_git_envs(&cmd, "GIT_DIR");
}

#[test]
fn git_candidate_classifies_aliased_subdir_of_corrupt_checkout_as_unreadable_tree() {
    let dir = tempfile::tempdir().unwrap();
    let checkout = dir.path().join("checkout");
    let sub = checkout.join("packages/app");
    std::fs::create_dir_all(&sub).unwrap();
    let _ = git_commit(&checkout, "init");
    std::fs::write(checkout.join(".git/HEAD"), "corrupt-head\n").unwrap();

    let alias = dir.path().join("alias-app");
    std::os::unix::fs::symlink(&sub, &alias).unwrap();

    for trust in [
        GitTrust::Ownership,
        GitTrust::VerifySnapshot,
        GitTrust::Container,
    ] {
        assert_eq!(
            git_candidate_scoped(&sub, trust),
            GitCandidate::UnreadableTree,
            "physical path under {trust:?}"
        );
        assert_eq!(
            git_candidate_scoped(&alias, trust),
            GitCandidate::UnreadableTree,
            "aliased path must not collapse to NoCommit under {trust:?}"
        );
    }
}

#[test]
fn ro_guard_refuses_symlinked_enclosing_dot_git_and_mismatched_git_dir() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("repo");
    let sub = repo.join("packages/app");
    std::fs::create_dir_all(&sub).unwrap();
    let _ = git_commit(&repo, "init");

    // 1. Arm-time check refuses when Git reports a git-dir other than enclosing .git.
    let rogue_git = repo.join("packages");
    let mismatch = ro_guard_with_fake_git_dir(&sub, &rogue_git);
    assert!(
        matches!(mismatch, Err(SnapshotError::Io { ref source, .. }) if source.kind() == std::io::ErrorKind::InvalidData),
        "expected git-dir mismatch refusal, got: {mismatch:?}"
    );

    // 2. Arm-time check refuses when enclosing .git is a symlink to an external store.
    let ext_git = root.join("ext.git");
    let sym_repo = root.join("sym-repo");
    std::fs::create_dir(&sym_repo).unwrap();
    let _ = git_commit(&sym_repo, "init");
    std::fs::rename(sym_repo.join(".git"), &ext_git).unwrap();
    std::os::unix::fs::symlink(&ext_git, sym_repo.join(".git")).unwrap();
    assert!(
        git_dirs_for_ro_guard(&sym_repo).is_err(),
        "symlinked enclosing .git must be refused by ro guard"
    );
}

#[test]
fn expected_enclosing_git_dir_covers_gitfiles_fifo_and_missing_targets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    let _ = git_commit(&repo, "init");

    let rel_wt = root.join("rel-wt");
    std::fs::create_dir(&rel_wt).unwrap();
    std::fs::write(rel_wt.join(".git"), "gitdir: ../repo/.git\r\n").unwrap();
    assert_eq!(
        expected_enclosing_git_dir(&rel_wt).unwrap(),
        (repo.join(".git"), repo.join(".git"))
    );

    let bad_wt = root.join("bad-gitfile-wt");
    std::fs::create_dir(&bad_wt).unwrap();
    for bad in [
        b"".as_slice(),
        b"not-a-gitfile\n".as_slice(),
        b"gitdir: \n".as_slice(),
    ] {
        std::fs::write(bad_wt.join(".git"), bad).unwrap();
        assert!(matches!(
            expected_enclosing_git_dir(&bad_wt),
            Err(SnapshotError::Pin(GitPinError::UnresolvableEntry {
                cause: brokkr_hands::hands::EntryCause::MalformedGitfile,
                ..
            }))
        ));
    }
    let regular_target = root.join("not-a-dir.txt");
    std::fs::write(&regular_target, "file\n").unwrap();
    std::fs::write(
        bad_wt.join(".git"),
        format!("gitdir: {}\n", regular_target.display()),
    )
    .unwrap();
    assert!(matches!(
        expected_enclosing_git_dir(&bad_wt),
        Err(SnapshotError::Pin(GitPinError::UnresolvableEntry {
            cause: brokkr_hands::hands::EntryCause::TargetNotDirectory,
            ..
        }))
    ));
    let broken_wt = root.join("broken-wt");
    std::fs::create_dir(&broken_wt).unwrap();
    std::fs::write(broken_wt.join(".git"), "gitdir: ../does-not-exist\n").unwrap();
    assert!(matches!(
        expected_enclosing_git_dir(&broken_wt),
        Err(SnapshotError::Pin(GitPinError::UnresolvableEntry {
            cause: brokkr_hands::hands::EntryCause::MalformedGitfile,
            ..
        }))
    ));

    let fifo_wt = root.join("fifo-wt");
    std::fs::create_dir(&fifo_wt).unwrap();
    let mkfifo = Command::new("mkfifo")
        .arg(fifo_wt.join(".git"))
        .status()
        .unwrap();
    assert!(mkfifo.success());
    assert!(matches!(
        expected_enclosing_git_dir(&fifo_wt),
        Err(SnapshotError::Pin(GitPinError::UnresolvableEntry {
            cause: brokkr_hands::hands::EntryCause::WrongKind,
            ..
        }))
    ));

    let missing_git = root.join("missing-git-dir");
    let unresolvable = ro_guard_with_fake_git_dir(&repo, &missing_git);
    assert!(matches!(
        unresolvable,
        Err(SnapshotError::Io { path, source })
            if path == missing_git && source.kind() == std::io::ErrorKind::NotFound
    ));

    let gone = repo.join("no-such-subdir");
    assert_eq!(
        probe_missing_candidate(&gone, GitTrust::Container),
        MissingCandidateProbe::Unreadable
    );
}

fn assert_scrubbed_git_envs(cmd: &Command, excluded: &str) {
    let envs: Vec<_> = cmd.get_envs().collect();
    assert!(envs.contains(&(OsStr::new("GIT_CONFIG_NOSYSTEM"), Some(OsStr::new("1")))));
    assert!(envs.contains(&(
        OsStr::new("GIT_CONFIG_GLOBAL"),
        Some(OsStr::new("/dev/null"))
    )));
    assert!(!envs.iter().any(|(k, _)| *k == OsStr::new(excluded)));
}

fn ro_guard_with_fake_git_dir(
    workdir: &Path,
    reported: &Path,
) -> Result<SnapshotGitScope, SnapshotError> {
    git_dirs_for_ro_guard_with(workdir, |d, specs| {
        let mut out = rev_parse_output(d, specs, GitTrust::Container)?;
        if specs.last() == Some(&"--git-dir") {
            out.stdout = format!("{}\n", reported.display()).into_bytes();
        }
        Ok(out)
    })
}

#[test]
fn operated_bare_repository_refuses_candidate_and_ro_guard_never_no_commit() {
    let dir = tempfile::tempdir().unwrap();
    let seed = dir.path().join("seed");
    std::fs::create_dir(&seed).unwrap();
    let _head = git_commit(&seed, "base");

    let bare = dir.path().join("bare.git");
    let clone = Command::new("git")
        .args(["clone", "--bare", "-q"])
        .arg(&seed)
        .arg(&bare)
        .status()
        .unwrap();
    assert!(clone.success());

    // Bare repo with valid HEAD must classify as UnreadableTree (never NoCommit).
    assert_eq!(git_candidate(&bare), GitCandidate::UnreadableTree);
    assert_eq!(
        git_candidate_under(&bare, HandsBoundary::Container),
        GitCandidate::UnreadableTree
    );
    assert_eq!(
        crate::engine::decide::candidate_reading(&bare, &[], HandsBoundary::Namespace, None),
        crate::engine::decide::CandidateReading::Unreadable
    );
    // Read-only guard must refuse rather than taking an unscoped snapshot.
    assert!(
        git_dirs_for_ro_guard(&bare).is_err(),
        "ro guard must refuse operated bare repository"
    );
    assert_eq!(
        read_tree_pinned(&bare, HandsBoundary::Namespace, None),
        TreeReading::Refused
    );
}

#[test]
fn unborn_outer_repo_with_corrupt_inner_dot_git_through_alias_is_unreadable() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let outer = dir.path().join("outer");
    let inner = outer.join("inner");
    let app = inner.join("packages/app");
    std::fs::create_dir_all(&app).unwrap();
    // Outer repository is valid and unborn (no commits yet).
    crate::realms::tests::initialised(&outer);
    // Inner repository has a corrupt HEAD inside inner/.git.
    std::fs::create_dir_all(inner.join(".git")).unwrap();
    std::fs::write(inner.join(".git/HEAD"), "corrupt-head\n").unwrap();

    let alias = dir.path().join("alias-app");
    symlink(&app, &alias).unwrap();

    // Nearest physical marker governs even though raw git resolves --show-toplevel to `outer`.
    assert_eq!(git_candidate(&app), GitCandidate::UnreadableTree);
    assert_eq!(git_candidate(&alias), GitCandidate::UnreadableTree);
    assert_eq!(
        git_candidate_under(&alias, HandsBoundary::Container),
        GitCandidate::UnreadableTree
    );
    assert_eq!(
        crate::engine::decide::candidate_reading(&alias, &[], HandsBoundary::Namespace, None),
        crate::engine::decide::CandidateReading::Unreadable
    );

    // Even when `outer` has a commit, operating inside corrupt `inner` must never resolve `outer`'s HEAD.
    let _outer_head = git_commit(&outer, "outer-commit");
    assert_eq!(git_head(&alias), None);
    assert_eq!(git_candidate(&alias), GitCandidate::UnreadableTree);
}

#[test]
fn read_tree_under_refuses_worktree_config_and_info_attributes_clean_filter() {
    use std::time::{Duration, SystemTime};

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let app = repo.join("packages/app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("f.txt"), "same-bytes\n").unwrap();
    let _head = git_commit(&repo, "base");

    let cfg = Command::new("git")
        .current_dir(&repo)
        .args(["config", "extensions.worktreeConfig", "true"])
        .status()
        .unwrap();
    assert!(cfg.success());

    let marker = dir.path().join("worktree-filter-ran");
    std::fs::write(
        repo.join(".git/config.worktree"),
        format!(
            "[filter \"x\"]\n\tclean = sh -c 'touch \"{}\" && cat'\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::write(repo.join(".git/info/attributes"), "* filter=x\n").unwrap();

    // Stat-dirty the tracked file (same bytes, future mtime) so git status would run clean filter.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(app.join("f.txt"))
        .unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(10))
        .unwrap();

    assert_eq!(
        read_tree_pinned(&app, HandsBoundary::Container, None),
        TreeReading::Refused
    );
    assert_eq!(
        read_tree_pinned(&app, HandsBoundary::Namespace, None),
        TreeReading::Refused
    );
    assert_eq!(
        read_tree_with_excludes_under_pinned(
            &app,
            Untracked::All,
            &[],
            HandsBoundary::Container,
            None
        ),
        Ok(TreeReading::Refused)
    );
    assert!(
        !marker.exists(),
        "read_tree_under must refuse active worktree content filter without running it"
    );
}

/// Build a test-only `PATH` whose `git` wrapper injects
/// `GIT_TEST_ASSUME_DIFFERENT_OWNER=1` when executing the real `git` binary,
/// simulating a foreign-owned repository without inheriting `GIT_TEST_*` in
/// production code.
pub(crate) fn foreign_owner_git_path(bin_dir: &Path) -> std::ffi::OsString {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin_dir).unwrap();
    let real_git = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    assert!(real_git.status.success());
    let real_git = String::from_utf8(real_git.stdout).unwrap();
    let wrapper = bin_dir.join("git");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nexec env GIT_TEST_ASSUME_DIFFERENT_OWNER=1 '{}' \"$@\"\n",
            real_git.trim().replace('\'', "'\\''")
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut path = std::ffi::OsString::from(bin_dir.as_os_str());
    if let Some(existing) = std::env::var_os("PATH") {
        path.push(":");
        path.push(existing);
    }
    path
}

#[test]
fn adversarial_commondir_fsmonitor_layout_refuses_and_never_runs() {
    use std::os::unix::fs::symlink;
    use std::time::{Duration, SystemTime};

    // 1. Adversarial `commondir` layout: `.git/commondir` -> `evil`, `evil/{objects,refs}`
    //    symlinks, `evil/config` carrying `[core] fsmonitor`, plus stat-dirty tracked file.
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("commondir-repo");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("tracked.txt"), "hello\n").unwrap();
    let _head = git_commit(&repo, "base");

    // Arm a PanelSpan BEFORE the seat plants `.git/commondir`.
    let pinned = arm_checkout_pin_in(&repo, GitTrust::Ownership, &GitEnvironment::capture())
        .unwrap()
        .unwrap();
    let mut span = crate::engine::carry::record::PanelSpan::open_under(
        &repo,
        HandsBoundary::Namespace,
        Some(&pinned),
    );
    assert_eq!(span.tree.at_start, TreeReading::Clean);

    let dot_git = repo.join(".git");
    let evil = dot_git.join("evil");
    std::fs::create_dir(&evil).unwrap();
    symlink("../objects", evil.join("objects")).unwrap();
    symlink("../refs", evil.join("refs")).unwrap();
    let cd_marker = dir.path().join("commondir-fsmonitor-ran");
    std::fs::write(
        evil.join("config"),
        format!(
            "[core]\n\tfsmonitor = sh -c 'touch \"{}\" && exit 1'\n",
            cd_marker.display()
        ),
    )
    .unwrap();
    let commondir_file = dot_git.join("commondir");
    std::fs::write(&commondir_file, "evil\n").unwrap();
    let tracked = std::fs::OpenOptions::new()
        .write(true)
        .open(repo.join("tracked.txt"))
        .unwrap();
    tracked
        .set_modified(SystemTime::now() + Duration::from_secs(10))
        .unwrap();

    // Closing the armed span refuses and never runs the hook.
    span.close_under(&repo, HandsBoundary::Namespace, Some(&pinned));
    assert_eq!(span.tree.at_end, TreeReading::Refused);
    assert_eq!(
        read_tree_pinned(&repo, HandsBoundary::Namespace, None),
        TreeReading::Refused
    );
    assert_eq!(
        read_tree_pinned(&repo, HandsBoundary::Container, None),
        TreeReading::Refused
    );
    let ro_err = git_dirs_for_ro_guard(&repo).unwrap_err();
    assert!(
        matches!(ro_err, SnapshotError::Pin(GitPinError::PrimaryCommonDir { ref path }) if path.as_path() == dot_git.canonicalize().unwrap().join("commondir")),
        "expected PrimaryCommonDir, got {ro_err:?}"
    );
    assert!(
        ro_err
            .to_string()
            .contains("primary git directory carries a commondir file"),
        "unexpected Display: {ro_err}"
    );
    assert!(
        !cd_marker.exists(),
        "commondir fsmonitor hook must never run"
    );
}

/// Commission 1088b16 item 2: an armed PanelSpan refuses at close when the
/// checkout's `.git` entry was replaced, before reading either tree or head.
/// Removing either `preflight_pinned_tree`'s or `git_head_pinned`'s entry
/// check makes this assertion fail.
#[test]
fn panel_span_close_refuses_a_replaced_dot_git_entry() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("panel-replaced-dot-git");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("tracked.txt"), "hello\n").unwrap();
    let _head = git_commit(&repo, "base");
    let pinned = arm_checkout_pin_in(&repo, GitTrust::Ownership, &GitEnvironment::capture())
        .unwrap()
        .unwrap();
    let mut span = crate::engine::carry::record::PanelSpan::open_under(
        &repo,
        HandsBoundary::Namespace,
        Some(&pinned),
    );
    assert_eq!(span.tree.at_start, TreeReading::Clean);
    assert!(span.head.at_start.is_some());

    let moved = repo.join(".git-moved");
    std::fs::rename(repo.join(".git"), &moved).unwrap();
    assert!(Command::new("cp")
        .arg("-a")
        .arg(&moved)
        .arg(repo.join(".git"))
        .status()
        .unwrap()
        .success());

    span.close_under(&repo, HandsBoundary::Namespace, Some(&pinned));
    assert_eq!(
        span.tree.at_end,
        TreeReading::Refused,
        "a replaced .git entry must refuse the close-time tree read"
    );
    assert_eq!(
        span.head.at_end, None,
        "a replaced .git entry must refuse the close-time head read"
    );
}

#[test]
fn adversarial_worktree_config_fsmonitor_layout_refuses_and_never_runs() {
    use std::time::{Duration, SystemTime};

    let dir = tempfile::tempdir().unwrap();
    let wt_repo = dir.path().join("wt-config-repo");
    std::fs::create_dir(&wt_repo).unwrap();
    std::fs::write(wt_repo.join("tracked.txt"), "hello\n").unwrap();
    let _wt_head = git_commit(&wt_repo, "base");
    let cfg_ok = Command::new("git")
        .current_dir(&wt_repo)
        .args(["config", "extensions.worktreeConfig", "true"])
        .status()
        .unwrap();
    assert!(cfg_ok.success());
    let wt_marker = dir.path().join("wt-fsmonitor-ran");
    std::fs::write(
        wt_repo.join(".git/config.worktree"),
        format!(
            "[core]\n\tfsmonitor = sh -c 'touch \"{}\" && exit 1'\n",
            wt_marker.display()
        ),
    )
    .unwrap();
    let wt_tracked = std::fs::OpenOptions::new()
        .write(true)
        .open(wt_repo.join("tracked.txt"))
        .unwrap();
    wt_tracked
        .set_modified(SystemTime::now() + Duration::from_secs(10))
        .unwrap();

    let ro_wt_err = git_dirs_for_ro_guard(&wt_repo).unwrap_err();
    assert!(
        matches!(ro_wt_err, SnapshotError::WorktreeConfigEnabled { .. }),
        "expected WorktreeConfigEnabled at ro-guard arm, got {ro_wt_err:?}"
    );
    assert!(
        ro_wt_err
            .to_string()
            .contains("extensions.worktreeConfig is enabled"),
        "unexpected Display: {ro_wt_err}"
    );
    let snap_err = crate::snapshot::refuse_active_content_filters(|| {
        git_command(&wt_repo, GitTrust::Ownership).unwrap()
    })
    .unwrap_err();
    assert!(
        matches!(
            snap_err,
            crate::snapshot::SnapshotError::WorktreeConfigEnabled
        ),
        "expected SnapshotError::WorktreeConfigEnabled, got {snap_err:?}"
    );
    assert_eq!(
        snap_err.to_string(),
        "snapshot refused because extensions.worktreeConfig is enabled"
    );
    assert_eq!(
        read_tree_pinned(&wt_repo, HandsBoundary::Namespace, None),
        TreeReading::Refused
    );
    assert_eq!(
        read_tree_pinned(&wt_repo, HandsBoundary::Container, None),
        TreeReading::Refused
    );
    assert!(
        !wt_marker.exists(),
        "config.worktree fsmonitor hook must never run"
    );
}

/// The fixture's own Git commands run isolated from any host global or
/// system Git config (for example a preinstalled Git LFS filter), so the
/// committed blob is the literal content the product's scrubbed Git reads.
fn git_isolated(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_COUNT")
        .args(["-c", "maintenance.auto=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit_all_isolated(dir: &Path, message: &str) {
    std::fs::write(dir.join(format!("{message}.txt")), message).unwrap();
    git_isolated(dir, &["add", "."]);
    git_isolated(
        dir,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            message,
        ],
    );
}

#[test]
fn read_tree_preflights_initialized_submodule_lfs_clean_filter_before_status() {
    use std::time::{Duration, SystemTime};

    let dir = tempfile::tempdir().unwrap();
    let sub_src = dir.path().join("sub-src");
    std::fs::create_dir(&sub_src).unwrap();
    git_isolated(&sub_src, &["init", "-q"]);
    std::fs::write(sub_src.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    std::fs::write(sub_src.join("asset.bin"), "lfs-payload\n").unwrap();
    commit_all_isolated(&sub_src, "seed submodule");

    let parent = dir.path().join("parent");
    std::fs::create_dir(&parent).unwrap();
    git_isolated(&parent, &["init", "-q"]);
    std::fs::write(parent.join("README.md"), "parent\n").unwrap();
    commit_all_isolated(&parent, "seed parent");

    git_isolated(
        &parent,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "-q",
            "add",
            sub_src.to_str().unwrap(),
            "sub",
        ],
    );
    commit_all_isolated(&parent, "add submodule");

    // Clean submodule without filter reads Clean; editing it reads Dirty.
    assert_eq!(
        read_tree_pinned(&parent, HandsBoundary::Namespace, None),
        TreeReading::Clean
    );
    std::fs::write(parent.join("sub/asset.bin"), "modified\n").unwrap();
    assert_eq!(
        read_tree_pinned(&parent, HandsBoundary::Namespace, None),
        TreeReading::Dirty
    );
    std::fs::write(parent.join("sub/asset.bin"), "lfs-payload\n").unwrap();

    // Configure local LFS clean filter inside the initialized submodule and stat-dirty
    // the tracked LFS path so an unpreflighted `git status` would invoke the clean filter.
    let marker = dir.path().join("submodule-lfs-clean-ran");
    git_isolated(
        &parent.join("sub"),
        &[
            "config",
            "--local",
            "filter.lfs.clean",
            &format!("sh -c 'touch \"{}\" && cat'", marker.display()),
        ],
    );
    let asset = std::fs::OpenOptions::new()
        .write(true)
        .open(parent.join("sub/asset.bin"))
        .unwrap();
    asset
        .set_modified(SystemTime::now() + Duration::from_secs(10))
        .unwrap();

    assert_eq!(
        read_tree_pinned(&parent, HandsBoundary::Namespace, None),
        TreeReading::Refused
    );
    assert_eq!(
        read_tree_pinned(&parent, HandsBoundary::Container, None),
        TreeReading::Refused
    );
    assert_eq!(
        read_tree_with_excludes_under_pinned(
            &parent,
            Untracked::All,
            &[],
            HandsBoundary::Container,
            None
        ),
        Ok(TreeReading::Refused)
    );
    assert!(
        !marker.exists(),
        "initialized submodule LFS clean filter must never execute"
    );

    // Uninitialized submodule (no `.git` entry) is skipped cleanly.
    std::fs::remove_dir_all(parent.join("sub")).unwrap();
    std::fs::create_dir(parent.join("sub")).unwrap();
    assert_eq!(
        read_tree_pinned(&parent, HandsBoundary::Namespace, None),
        TreeReading::Clean
    );
}

#[test]
fn pinned_checkout_helpers_cover_error_and_edge_branches() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let head = git_commit(&repo, "base");

    for failure in [
        Unanswered::NotStarted(std::io::ErrorKind::NotFound),
        Unanswered::Failed(brokkr_hands::hands::ExitStatusKind::Code(1)),
    ] {
        assert!(matches!(
            classify_ro_guard_config(&repo, &repo.join(".git"), Err(failure.clone())),
            Err(SnapshotError::Io { path, source }) if path == repo
                && source.get_ref().and_then(|err| err.downcast_ref::<Unanswered>()) == Some(&failure)
        ));
    }

    // `populated_submodule`: regular file at gitlink path produces Err(()) (ENOTDIR).
    std::fs::write(repo.join("not-a-dir"), "x\n").unwrap();
    assert_eq!(populated_submodule(&repo, b"not-a-dir"), Err(()));

    // `read_tree_pinned` with armed checkout on a missing directory hits preflight Spawn -> Unrun.
    let armed = arm_pinned_checkout(&repo, HandsBoundary::Namespace).unwrap();
    assert_eq!(
        git_head_pinned(&repo, HandsBoundary::Namespace, Some(&armed)).as_deref(),
        Some(head.as_str())
    );
    assert_eq!(
        git_head_pinned(&repo, HandsBoundary::Namespace, None).as_deref(),
        Some(head.as_str())
    );
    let missing = dir.path().join("gone");
    assert_eq!(
        read_tree_pinned(&missing, HandsBoundary::Namespace, Some(&armed)),
        TreeReading::Unrun
    );

    // Corrupt nested `.git` directory inside a checkout causes boundary mismatch -> Refused.
    let inner = repo.join("inner");
    std::fs::create_dir_all(inner.join(".git")).unwrap();
    std::fs::write(inner.join(".git/placeholder"), "not-a-repo\n").unwrap();
    assert_eq!(
        resolve_pinned_checkout(&inner, GitTrust::Container),
        Err(CheckoutError::Refused)
    );
}

#[test]
fn guard_pin_refusals_stay_typed_through_io_and_snapshot_errors() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let _ = git_commit(&repo, "base");
    std::fs::write(repo.join(".git/commondir"), "evil\n").unwrap();
    let expected = repo.canonicalize().unwrap().join(".git/commondir");

    // `rev_parse_output` wraps the typed pin refusal in io::Error; callers
    // reach it by downcast rather than by matching a stringified detail.
    let io_error = rev_parse_output(&repo, &["--show-toplevel"], GitTrust::Container).unwrap_err();
    assert!(
        matches!(
            io_error
                .get_ref()
                .and_then(|source| source.downcast_ref::<GitPinError>()),
            Some(GitPinError::PrimaryCommonDir { path }) if path.as_path() == expected
        ),
        "expected typed pin error inside io::Error, got {io_error:?}"
    );

    // Non-primary pin refusals stay the typed SnapshotError::Pin variant.
    assert!(matches!(
        guard_pin_error(GitPinError::UnresolvableEntry {
            path: brokkr_hands::hands::CanonicalPath::of(&repo.join(".git")).unwrap(),
            cause: brokkr_hands::hands::EntryCause::WrongKind,
        }),
        SnapshotError::Pin(GitPinError::UnresolvableEntry {
            cause: brokkr_hands::hands::EntryCause::WrongKind,
            ..
        })
    ));
}

/// A `--separate-git-dir` primary checkout carries its git directory through a
/// `.git` gitfile. A seat-planted `commondir` in that git directory must refuse
/// through the shared resolver (`resolve_pinned_checkout`) and the read-only
/// guard rather than being followed.
#[test]
fn separate_git_dir_commondir_refuses_in_pinned_checkout_and_ro_guard() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, sep) = separate_git_dir::init_separate_git_dir(dir.path(), "repo", "sep.git");
    assert!(resolve_pinned_checkout(&repo, GitTrust::Ownership).is_ok());
    let commondir = sep.join("commondir");
    std::fs::write(&commondir, "evil\n").unwrap();
    assert_eq!(
        resolve_pinned_checkout(&repo, GitTrust::Ownership),
        Err(CheckoutError::Refused)
    );
    let err = git_dirs_for_ro_guard(&repo).unwrap_err();
    let expected = sep.canonicalize().unwrap().join("commondir");
    assert!(
        matches!(err, SnapshotError::Pin(GitPinError::PrimaryCommonDir { ref path }) if path.as_path() == expected),
        "expected PrimaryCommonDir pin at {expected:?}, got {err:?}"
    );
}

/// Commission 1088b16 review candidate-read-ignores-armed-pin: after a span
/// arms its checkout pin, a nearer `.git` planted inside it must not supply
/// the candidate head while the tree read stays on the pinned checkout.
#[test]
fn candidate_reading_uses_the_armed_pin_not_a_nearer_planted_dot_git() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("outer");
    let app = repo.join("pkg").join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("file.txt"), "base\n").unwrap();
    let outer_head = git_commit(&repo, "base");
    let pinned = arm_pinned_checkout(&repo, HandsBoundary::Namespace).unwrap();
    assert!(Command::new("git")
        .current_dir(&app)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .current_dir(&app)
        .args([
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "nested"
        ])
        .status()
        .unwrap()
        .success());
    let nested_head = git_head(&app).unwrap();
    assert_ne!(nested_head, outer_head);
    let reading = crate::engine::decide::candidate_reading(
        &app,
        &[],
        HandsBoundary::Namespace,
        Some(&pinned),
    );
    assert_eq!(
        reading,
        crate::engine::decide::CandidateReading::Unreadable,
        "the armed pin refuses the newly planted nested .git and never reads its head"
    );
    assert_ne!(nested_head, outer_head);
}

/// Commission 1088b17 item 2: a `.git` entry that exists while Git resolves
/// no repository arms as refused (`resolve_checkout_pin`), while an unborn
/// repository still pins.
#[test]
fn unpinnable_entry_refuses_and_unborn_repository_still_pins() {
    let dir = tempfile::tempdir().unwrap();
    let unborn = dir.path().join("unborn");
    std::fs::create_dir(&unborn).unwrap();
    assert!(Command::new("git")
        .current_dir(&unborn)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    assert!(matches!(
        resolve_checkout_pin(&unborn, GitTrust::Ownership),
        Ok(Some(_))
    ));

    let corrupt = dir.path().join("corrupt");
    std::fs::create_dir(&corrupt).unwrap();
    assert!(Command::new("git")
        .current_dir(&corrupt)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    std::fs::remove_file(corrupt.join(".git/HEAD")).unwrap();
    assert_eq!(
        resolve_checkout_pin(&corrupt, GitTrust::Ownership),
        Err(CheckoutError::Refused),
        "an existing .git entry Git cannot resolve must refuse, not arm unchecked"
    );
    let sub = corrupt.join("sub");
    std::fs::create_dir(&sub).unwrap();
    use brokkr_hands::hands::{ArmRefusal, ExitStatusKind, Question, RouteQuestion, Unanswered};
    for start in [&corrupt, &sub] {
        assert!(matches!(
            arm_checkout_pin_in(start, GitTrust::Ownership, &GitEnvironment::capture()),
            Err(GitPinError::Arm(ArmRefusal::Question {
                repository, question: Question::Route(RouteQuestion::GitDir),
                cause: Unanswered::Failed(ExitStatusKind::Code(128)), diagnostic: Some(_)
            })) if repository.as_path() == corrupt.canonicalize().unwrap()
        ));
    }
    let plain = dir.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    assert_eq!(
        arm_checkout_pin_in(&plain, GitTrust::Ownership, &GitEnvironment::capture()),
        Ok(None),
        "a path with no `.git` entry between it and the root arms unchecked"
    );
}

#[test]
fn worktree_helpers_cover_unanswered_pin_preflight_and_ro_guard_mismatches() {
    use brokkr_hands::hands::{corpus::stall_included_config, with_question_deadline, GitPins};
    use std::os::unix::process::ExitStatusExt;
    use std::process::{ExitStatus, Output};

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("tracked.txt"), "hello\n").unwrap();
    let _head = git_commit(&repo, "base");

    // 1. `resolve_checkout_pin` propagates Unanswered on a stalled included config.
    let stalled_repo = dir.path().join("stalled");
    std::fs::create_dir(&stalled_repo).unwrap();
    std::fs::write(stalled_repo.join("a.txt"), "a\n").unwrap();
    let _ = git_commit(&stalled_repo, "base");
    let _fifo = stall_included_config(&stalled_repo);
    let unanswered = with_question_deadline(crate::engine::tests::FIFO_QUESTION_DEADLINE, || {
        resolve_checkout_pin(&stalled_repo, GitTrust::Ownership)
    });
    assert!(matches!(unanswered, Err(CheckoutError::Unanswered(_))));

    // 2. `resolve_checkout_pin` refuses a `.git` dir with no worktree toplevel.
    assert_eq!(
        resolve_checkout_pin(&repo.join(".git"), GitTrust::Ownership),
        Err(CheckoutError::Refused)
    );

    // 3. `preflight_pinned_tree` refuses missing toplevel and primary commondir.
    let dot_git = repo.join(".git").canonicalize().unwrap();
    let no_top = PinnedCheckout {
        pins: GitPins::from_dirs(&repo, None, &dot_git, &dot_git),
    };
    assert_eq!(
        preflight_pinned_tree(&repo, GitTrust::Ownership, &no_top),
        Err(CheckoutError::Refused)
    );

    let pinned = resolve_checkout_pin(&repo, GitTrust::Ownership)
        .unwrap()
        .unwrap();
    let other = dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let other_canon = other.canonicalize().unwrap();
    let repo_canon = repo.canonicalize().unwrap();

    // 4. `same_canonical_dir` and `rev_parse_scoped` and `probe_missing_candidate_with`.
    assert!(!same_canonical_dir(
        Path::new("/nonexistent-slice-d"),
        b"/nonexistent-slice-d"
    ));
    assert!(rev_parse_scoped(&repo, &["--git-dir"], GitTrust::Ownership)
        .unwrap()
        .is_some());
    assert_eq!(
        probe_missing_candidate_with(|_| Err(std::io::Error::other("boom"))),
        MissingCandidateProbe::Unreadable
    );

    // 5. `classify_ro_guard_git_dirs` refuses failed output when enclosing_git is true.
    let failed = Output {
        status: ExitStatus::from_raw(128 << 8),
        stdout: Vec::new(),
        stderr: b"fatal: not a git repository\n".to_vec(),
    };
    assert!(classify_ro_guard_git_dirs(&repo_canon, true, Ok(failed)).is_err());

    // 6. `git_dirs_for_ro_guard_with` refuses escaped toplevel and mismatched common_dir.
    let ok_out = |path: &Path| {
        Ok(Output {
            status: ExitStatus::from_raw(0),
            stdout: format!("{}\n", path.display()).into_bytes(),
            stderr: Vec::new(),
        })
    };
    let escaped = git_dirs_for_ro_guard_with(&repo_canon, |_, _| ok_out(&other_canon));
    assert!(escaped.is_err());

    let bad_common = git_dirs_for_ro_guard_with(&repo_canon, |_, specs| match specs {
        ["--show-toplevel"] => ok_out(&repo_canon),
        ["--path-format=absolute", "--git-dir"] => ok_out(&dot_git),
        ["--path-format=absolute", "--git-common-dir"] => ok_out(&other_canon),
        other => panic!("unexpected specs: {other:?}"),
    });
    assert!(bad_common.is_err());

    // 7. `preflight_pinned_tree` refuses primary `.git/commondir` planted after pin.
    std::fs::write(repo.join(".git/commondir"), "../other\n").unwrap();
    assert_eq!(
        preflight_pinned_tree(&repo, GitTrust::Ownership, &pinned),
        Err(CheckoutError::Refused)
    );
    std::fs::remove_file(repo.join(".git/commondir")).unwrap();

    // 8. `git_candidate_pinned` returns UnreadableTree when `.git` is removed.
    std::fs::remove_dir_all(repo.join(".git")).unwrap();
    assert_eq!(
        git_candidate_pinned(&repo, GitTrust::Ownership, &pinned),
        GitCandidate::UnreadableTree
    );
}

#[test]
fn worktree_probe_and_pin_error_edges() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{ExitStatus, Output};

    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let repo = dir.path().join("repo-edges");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("edge.txt"), "edge\n").unwrap();
    let _head = git_commit(&repo, "init");

    assert_eq!(
        checkout_pin_error(GitPinError::Io {
            path: brokkr_hands::hands::CanonicalPath::of(&repo).unwrap(),
            kind: std::io::ErrorKind::NotFound,
            errno: None,
            detail: "gone".into(),
        }),
        CheckoutError::NO_DIRECTORY
    );
    assert!(!same_canonical_dir(&repo, other.as_os_str().as_bytes()));

    let ok_out = Output {
        status: ExitStatus::from_raw(0),
        stdout: b".git\n".to_vec(),
        stderr: Vec::new(),
    };
    assert_eq!(classify_missing_git_dir(Ok(ok_out), false), None);

    let failed = Output {
        status: ExitStatus::from_raw(128 << 8),
        stdout: Vec::new(),
        stderr: Vec::new(),
    };
    assert_eq!(
        probe_missing_candidate_with(|args| {
            if args.first() == Some(&"rev-parse") {
                Ok(failed.clone())
            } else {
                Err(std::io::Error::other("symref boom"))
            }
        }),
        MissingCandidateProbe::Unreadable
    );

    let pinned = resolve_checkout_pin(&repo, GitTrust::Ownership)
        .unwrap()
        .unwrap();
    std::fs::remove_dir_all(repo.join(".git")).unwrap();
    assert_eq!(
        probe_missing_candidate_pinned(&repo, GitTrust::Ownership, &pinned),
        MissingCandidateProbe::Unreadable
    );
}

mod stalled;
