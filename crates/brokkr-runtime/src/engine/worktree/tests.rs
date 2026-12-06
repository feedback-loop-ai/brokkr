use super::*;
use crate::engine::tests::git_commit;

#[test]
fn the_four_readings_keep_the_ship_decision() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let head = git_commit(repo, "base");
    assert_eq!(git_head(repo), Some(head));
    assert_eq!(
        (read_tree(repo), git_dirty(repo)),
        (TreeReading::Clean, false)
    );
    std::fs::write(repo.join("base.txt"), "edited").unwrap();
    assert_eq!(
        (read_tree(repo), git_dirty(repo)),
        (TreeReading::Dirty, true)
    );
    std::fs::write(repo.join(".git/index"), "not an index").unwrap();
    assert_eq!(
        (read_tree(repo), git_dirty(repo)),
        (TreeReading::Refused, false)
    );
    let missing = repo.join("missing");
    assert_eq!(
        (read_tree(&missing), git_dirty(&missing)),
        (TreeReading::Unrun, true)
    );
    assert_eq!(git_head(&missing), None);
}

#[test]
fn no_repository_empty_repository_and_ignored_edits_read_gits_answer() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_tree(dir.path()), TreeReading::Refused);
    assert_eq!(git_head(dir.path()), None);
    crate::realms::tests::initialised(dir.path());
    assert_eq!(read_tree(dir.path()), TreeReading::Clean);
    std::fs::write(dir.path().join(".gitignore"), "ignored\n").unwrap();
    git_commit(dir.path(), "base");
    std::fs::write(dir.path().join("ignored"), "edited").unwrap();
    assert_eq!(read_tree(dir.path()), TreeReading::Clean);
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
    let plain_rev = args_of(rev_parse_command(repo, &["HEAD"], false));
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

    let opted_rev = args_of(rev_parse_command(repo, &["HEAD"], true));
    assert!(opted_rev.iter().any(|a| a == &expected), "{opted_rev:?}");
    assert!(!opted_rev.iter().any(|a| a == "safe.directory=*"));

    git_commit(repo, "init");
    let head = git_head(repo).expect("unscoped git_head");
    assert_eq!(git_head_scoped(repo, false).as_deref(), Some(head.as_str()));
    assert_eq!(git_head_scoped(repo, true).as_deref(), Some(head.as_str()));
    assert_eq!(git_head_in_snapshot(repo).as_deref(), Some(head.as_str()));

    // Under GIT_TEST_ASSUME_DIFFERENT_OWNER=1 (isolated from host/CI global
    // `safe.directory = *`), unscoped rev-parse refuses while scoped rev-parse
    // with `-c safe.directory=<exact_repo>` reads HEAD cleanly.
    let empty_cfg = dir.path().join("empty.gitconfig");
    std::fs::write(&empty_cfg, "").unwrap();
    let unscoped = rev_parse_command(repo, &["HEAD"], false)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty_cfg)
        .env_remove("GIT_CONFIG_SYSTEM")
        .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
        .output()
        .unwrap();
    assert!(
        !unscoped.status.success(),
        "unscoped rev-parse must fail under dubious ownership"
    );
    let scoped = rev_parse_command(repo, &["HEAD"], true)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty_cfg)
        .env_remove("GIT_CONFIG_SYSTEM")
        .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
        .output()
        .unwrap();
    assert!(
        scoped.status.success(),
        "scoped rev-parse must succeed: {}",
        String::from_utf8_lossy(&scoped.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&scoped.stdout).trim(), head);
}
