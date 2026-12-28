use std::collections::BTreeMap;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

use brokkr_core::realms::Boundary;
use brokkr_protocol::native_controls::{Origin, Segment};
use brokkr_protocol::process::SpawnEnv;
use serde_json::json;

use super::temp_dir::{canonical_or_abs_with, prepare_verify_spawn_in, verify_post_create};
use super::*;
use crate::bundle::CompileError;
use crate::engine::SiteSpawn;

/// Test-only construction of the production snapshot Git command: resolve
/// the pin under verify-snapshot trust, then build the one shared
/// invocation in `git_in_worktree_pinned`.
fn git_in_worktree(repo: &Path) -> Result<Command, SnapshotError> {
    let trust = GitPinTrust::VerifySnapshot;
    let pins = GitPins::resolve(repo, trust)?;
    Ok(git_in_worktree_pinned(&pins, trust))
}

fn test_tempdir() -> tempfile::TempDir {
    tempfile::tempdir_in("/tmp").unwrap()
}

pub(crate) fn git_ok(repo: &Path, args: &[&str]) -> String {
    let out = git_in_worktree(repo)
        .unwrap()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["-c", "maintenance.auto=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn assert_clean_single_commit(repo: &Path, cfg: &SnapshotConfig, head: &str) {
    assert_eq!(
        run(repo, cfg).unwrap(),
        SnapshotOutcome::Clean {
            head: head.to_string(),
        }
    );
    assert_eq!(git_ok(repo, &["rev-list", "--count", "HEAD"]), "1");
}

fn assert_default_snapshot_commits(repo: &Path, marker: &Path, why: &str) {
    assert!(
        matches!(
            run(repo, &SnapshotConfig::default()).unwrap(),
            SnapshotOutcome::Committed { .. }
        ),
        "expected Committed"
    );
    assert!(!marker.exists(), "{why}");
}

fn assert_verify_env_preserves(
    label: &str,
    env: SpawnEnv,
    expect_inherit_overlay: bool,
    workdir: &Path,
    roots: &[PathBuf],
    (key, expected): (&str, &OsStr),
) {
    let spawn = sample_spawn(env, Origin::Authored);
    let (guard, out) =
        prepare_verify_spawn_in(label, Boundary::Open, &spawn, workdir, roots).unwrap();
    let map = match (&out.env, expect_inherit_overlay) {
        (SpawnEnv::InheritOverlay(map), true) | (SpawnEnv::ExactlyOs(map), false) => map,
        _ => panic!("unexpected SpawnEnv variant: {:?}", out.env),
    };
    assert_eq!(
        map.get(OsStr::new(key)).map(OsString::as_os_str),
        Some(expected)
    );
    assert_eq!(
        map.get(OsStr::new("TMPDIR")),
        Some(&guard.as_ref().unwrap().path().as_os_str().to_os_string())
    );
}

fn advance_head_without_index(repo: &Path, tree: &str, parent: &str, msg: &str) -> String {
    let next = git_ok(
        repo,
        &[
            "-c",
            "user.name=Concurrent",
            "-c",
            "user.email=concurrent@local",
            "-c",
            "commit.gpgsign=false",
            "commit-tree",
            tree,
            "-p",
            parent,
            "-m",
            msg,
        ],
    );
    git_ok(repo, &["update-ref", "HEAD", &next, parent]);
    next
}

fn set_index_mode(repo: &Path, mode: u32) -> PathBuf {
    let path = repo.join(".git/index");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

fn index_mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn init_repo_without_identity(repo: &Path) -> String {
    git_ok(repo, &["init", "-q"]);
    std::fs::write(repo.join("tracked.txt"), "v1\n").unwrap();
    std::fs::write(repo.join("removed.txt"), "bye\n").unwrap();
    git_ok(repo, &["add", "tracked.txt", "removed.txt"]);
    git_ok(
        repo,
        &[
            "-c",
            "user.name=Init",
            "-c",
            "user.email=init@local",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "initial",
        ],
    );
    git_ok(repo, &["rev-parse", "HEAD"])
}

#[test]
fn parse_seat_snapshot_handles_omitted_false_true_and_custom_object() {
    assert_eq!(parse_seat_snapshot_typed("verify", &json!({})), Ok(None));
    assert_eq!(
        parse_seat_snapshot_typed("verify", &json!({"snapshot": false})),
        Ok(None)
    );
    assert_eq!(
        parse_seat_snapshot_typed("verify", &json!({"snapshot": true})),
        Ok(Some(SnapshotConfig::default()))
    );
    let custom = parse_seat_snapshot_typed(
        "verify",
        &json!({
            "snapshot": {
                "author_name": "Deterministic Bot",
                "author_email": "bot@example.local",
                "message": "chore: snap",
                "ignore": ["custom-tmp/", ".tmp/", "build/scratch/"]
            }
        }),
    )
    .unwrap()
    .unwrap();
    assert_eq!(custom.author_name, "Deterministic Bot");
    assert_eq!(custom.author_email, "bot@example.local");
    assert_eq!(custom.message, "chore: snap");
    assert_eq!(
        custom.ignore,
        vec![
            ".forge",
            ".brokkr",
            ".tmp",
            ".pytest-tmp",
            "build/scratch",
            "custom-tmp"
        ]
    );
}

#[test]
fn parse_seat_snapshot_refuses_non_verify_and_invalid_values() {
    for phase in ["review", "ship", "implement"] {
        assert_eq!(
            parse_seat_snapshot_typed(phase, &json!({"snapshot": true})),
            Err(SnapshotConfigError::NotVerifySeat {
                phase: phase.into()
            })
        );
    }
    assert_eq!(
        parse_seat_snapshot_typed("verify", &json!({"snapshot": "yes"})),
        Err(SnapshotConfigError::InvalidType {
            phase: "verify".into()
        })
    );
    assert!(matches!(
        parse_seat_snapshot_typed("verify", &json!({"snapshot": {"unknown": 1}})),
        Err(SnapshotConfigError::InvalidObject { .. })
    ));
    assert_eq!(
        parse_seat_snapshot_typed("verify", &json!({"snapshot": {"author_name": "  "}})),
        Err(SnapshotConfigError::InvalidIdentity {
            phase: "verify".into(),
            field: "author_name"
        })
    );
    assert_eq!(
        parse_seat_snapshot_typed(
            "verify",
            &json!({"snapshot": {"author_email": "bad<addr>@local"}})
        ),
        Err(SnapshotConfigError::InvalidIdentity {
            phase: "verify".into(),
            field: "author_email"
        })
    );
    assert!(matches!(
        parse_seat_snapshot("review", &json!({"snapshot": true})),
        Err(CompileError::Invalid(ref msg))
            if msg == "seat 'review' declares 'snapshot'; 'snapshot' is only admitted on the 'verify' seat"
    ));
    assert_eq!(
        parse_seat_snapshot_typed("verify", &json!({"snapshot": {"author_name": "bad\nname"}})),
        Err(SnapshotConfigError::InvalidIdentity {
            phase: "verify".into(),
            field: "author_name"
        })
    );
    assert_eq!(
        parse_seat_snapshot_typed("verify", &json!({"snapshot": {"message": "   "}})),
        Err(SnapshotConfigError::InvalidMessage {
            phase: "verify".into()
        })
    );
    assert_eq!(
        parse_seat_snapshot_typed("verify", &json!({"snapshot": {"message": "bad\0msg"}})),
        Err(SnapshotConfigError::InvalidMessage {
            phase: "verify".into()
        })
    );
    for bad in [
        "",
        "/abs",
        "../escape",
        ":(top).tmp",
        "*.tmp",
        "a\\b",
        ".",
        "bad\tpath",
    ] {
        assert_eq!(
            parse_seat_snapshot_typed("verify", &json!({"snapshot": {"ignore": [bad]}})),
            Err(SnapshotConfigError::InvalidIgnore {
                phase: "verify".into(),
                entry: bad.into()
            }),
            "expected invalid ignore for {bad:?}"
        );
    }
}

#[test]
fn snapshot_commits_deliverables_with_deterministic_identity_and_excludes_scratch() {
    let dir = test_tempdir();
    let repo = dir.path();
    let base_head = init_repo_without_identity(repo);

    std::fs::write(repo.join("tracked.txt"), "v2\n").unwrap();
    std::fs::remove_file(repo.join("removed.txt")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/feature.py"), "print('ok')\n").unwrap();
    std::fs::write(repo.join(".tmpfile"), "deliverable\n").unwrap();

    for scratch in [
        ".forge/results/impl.json",
        ".brokkr/state/run.db",
        ".tmp/sparse.bin",
        ".pytest-tmp/test0/dummy.dat",
        "pkg/.pytest-tmp/nested.dat",
        "custom-scratch/out.log",
    ] {
        let p = repo.join(scratch);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "transient\n").unwrap();
    }

    let mut cfg = SnapshotConfig::default();
    cfg.ignore.push("custom-scratch".to_string());
    cfg.ignore.push("build/scratch".to_string());

    let outcome = run(repo, &cfg).unwrap();
    let SnapshotOutcome::Committed { head, tree } = outcome else {
        panic!("expected Committed, got {outcome:?}");
    };
    assert_ne!(head, base_head);
    assert_eq!(head, git_ok(repo, &["rev-parse", "HEAD"]));
    assert_eq!(tree, git_ok(repo, &["rev-parse", "HEAD^{tree}"]));

    let meta = git_ok(repo, &["log", "-1", "--format=%an|%ae|%cn|%ce|%s"]);
    assert_eq!(
        meta,
        format!(
            "{DEFAULT_AUTHOR_NAME}|{DEFAULT_AUTHOR_EMAIL}|{DEFAULT_AUTHOR_NAME}|{DEFAULT_AUTHOR_EMAIL}|{DEFAULT_COMMIT_MESSAGE}"
        )
    );

    let files: Vec<String> = git_ok(repo, &["ls-tree", "-r", "--name-only", "HEAD"])
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(files, vec![".tmpfile", "src/feature.py", "tracked.txt"]);
}

#[test]
fn snapshot_is_idempotent_noop_when_clean_or_only_scratch_exists() {
    let dir = test_tempdir();
    let repo = dir.path();
    let base_head = init_repo_without_identity(repo);
    let cfg = SnapshotConfig::default();

    assert_clean_single_commit(repo, &cfg, &base_head);

    for scratch in [
        ".forge/results/a.json",
        ".brokkr/state/b.db",
        ".tmp/c.bin",
        ".pytest-tmp/d.dat",
    ] {
        let p = repo.join(scratch);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "scratch").unwrap();
    }
    // No-op snapshot must not touch real .git/index bytes or mtime at all.
    let index_path = repo.join(".git/index");
    let index_before = std::fs::read(&index_path).unwrap();
    let mtime_before = std::fs::metadata(&index_path).unwrap().modified().unwrap();
    assert_clean_single_commit(repo, &cfg, &base_head);
    assert_eq!(git_ok(repo, &["rev-parse", "HEAD"]), base_head);
    assert_eq!(std::fs::read(&index_path).unwrap(), index_before);
    assert_eq!(
        std::fs::metadata(&index_path).unwrap().modified().unwrap(),
        mtime_before
    );
}

#[test]
fn snapshot_fails_typed_on_non_repository() {
    let dir = test_tempdir();
    let err = run(dir.path(), &SnapshotConfig::default()).unwrap_err();
    assert!(matches!(err, SnapshotError::NotRepository { .. }));
}

#[test]
fn git_in_worktree_scopes_safe_directory_without_wildcard() {
    let dir = test_tempdir();
    let link = dir.path().join("symlink-repo");
    let real = dir.path().join("real-repo");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();

    let cmd = git_in_worktree(&link).unwrap();
    let args: Vec<String> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let expected_link = format!("safe.directory={}", link.display());
    let expected_real = format!(
        "safe.directory={}",
        std::fs::canonicalize(&real).unwrap().display()
    );
    assert!(
        args.iter().any(|arg| arg == &expected_link),
        "args: {args:?}"
    );
    assert!(
        args.iter().any(|arg| arg == &expected_real),
        "args: {args:?}"
    );
    assert!(
        !args.iter().any(|arg| arg == "safe.directory=*"),
        "must never pass wildcard safe.directory: {args:?}"
    );
    for flag in [
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "core.useBuiltinFSMonitor=false",
        "core.useReplaceRefs=false",
    ] {
        assert!(
            args.windows(2).any(|pair| pair == ["-c", flag]),
            "must pass -c {flag} on every snapshot git command: {args:?}"
        );
    }
    let envs: Vec<_> = cmd.get_envs().collect();
    assert!(
        envs.contains(&(OsStr::new("GIT_CONFIG_NOSYSTEM"), Some(OsStr::new("1")))),
        "must pin GIT_CONFIG_NOSYSTEM=1: {envs:?}"
    );
    assert!(
        envs.contains(&(
            OsStr::new("GIT_CONFIG_GLOBAL"),
            Some(OsStr::new("/dev/null"))
        )),
        "must pin GIT_CONFIG_GLOBAL=/dev/null: {envs:?}"
    );
    assert!(
        !envs.iter().any(|(k, _)| *k == OsStr::new("GIT_INDEX_FILE")),
        "must exclude ambient GIT_INDEX_FILE: {envs:?}"
    );
    let mut restored = git_in_worktree(dir.path()).unwrap();
    restore_host_git_config_with(&mut restored, |k| {
        (k == "GIT_CONFIG_GLOBAL").then(|| OsString::from("/tmp/custom.gitconfig"))
    });
    let restored_envs: Vec<_> = restored.get_envs().collect();
    assert!(restored_envs.contains(&(
        OsStr::new("GIT_CONFIG_GLOBAL"),
        Some(OsStr::new("/tmp/custom.gitconfig"))
    )));
    assert!(!restored_envs
        .iter()
        .any(|(k, _)| *k == OsStr::new("GIT_CONFIG_NOSYSTEM")));

    // Non-existent path still constructs a command cleanly (canonicalize Err branch).
    let missing_cmd = git_in_worktree(&dir.path().join("does-not-exist")).unwrap();
    assert!(missing_cmd
        .get_args()
        .any(|arg| arg == "core.fsmonitor=false"));
}

#[test]
fn verify_temp_dir_isolates_outside_workdir_and_cleans_up_on_drop() {
    let parent = test_tempdir();
    let workdir = parent.path().join("repo");
    let inside_tmp = workdir.join(".tmp");
    let outside_root = parent.path().join("outside");
    std::fs::create_dir_all(&inside_tmp).unwrap();
    std::fs::create_dir_all(&outside_root).unwrap();

    let created_path = {
        let dir = VerifyTempDir::create_outside_from(
            &workdir,
            &[inside_tmp.clone(), workdir.clone(), outside_root.clone()],
        )
        .unwrap();
        let path = dir.path().to_path_buf();
        let canonical_outside = std::fs::canonicalize(&outside_root).unwrap();
        let canonical_workdir = std::fs::canonicalize(&workdir).unwrap();
        assert!(
            path.starts_with(&canonical_outside),
            "expected under {}, got {}",
            canonical_outside.display(),
            path.display()
        );
        assert!(!path.starts_with(&canonical_workdir));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        std::fs::write(path.join("sparse-dummy.bin"), vec![0u8; 4096]).unwrap();
        path
    };
    assert!(
        !created_path.exists(),
        "isolated TMPDIR must be cleaned up on drop"
    );
}

#[test]
fn is_excluded_path_matches_scratch_components_and_multi_segment_prefixes() {
    let excludes = vec![
        ".forge".to_string(),
        ".tmp".to_string(),
        ".pytest-tmp".to_string(),
        "build/scratch".to_string(),
    ];
    assert!(is_excluded_path(".forge/results/x.json", &excludes));
    assert!(is_excluded_path(".tmp/a.bin", &excludes));
    assert!(is_excluded_path("pkg/.pytest-tmp/test0/f", &excludes));
    assert!(is_excluded_path("build/scratch", &excludes));
    assert!(is_excluded_path("build/scratch/out.dat", &excludes));
    assert!(!is_excluded_path(".tmpfile", &excludes));
    assert!(!is_excluded_path("build/scratch2/out.dat", &excludes));
    assert!(!is_excluded_path("src/main.rs", &excludes));
}

#[test]
fn snapshot_unstages_prestaged_excluded_scratch_so_it_never_enters_head() {
    let dir = test_tempdir();
    let repo = dir.path();
    let base_head = init_repo_without_identity(repo);
    let cfg = SnapshotConfig::default();

    // Case A: deliverable + pre-staged excluded scratch (e.g. authoring `git add -A`).
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(
        repo.join("src/deliverable.rs"),
        "pub fn ok() {}
",
    )
    .unwrap();
    for scratch in [".tmp/dummy.bin", "pkg/.pytest-tmp/cache.dat"] {
        let path = repo.join(scratch);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path, "scratch
",
        )
        .unwrap();
    }
    git_ok(repo, &["add", "-A"]);

    let SnapshotOutcome::Committed { head, .. } = run(repo, &cfg).unwrap() else {
        panic!("expected Committed");
    };
    assert_ne!(head, base_head);
    let committed: Vec<String> = git_ok(repo, &["ls-tree", "-r", "--name-only", "HEAD"])
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        committed,
        vec!["removed.txt", "src/deliverable.rs", "tracked.txt"]
    );
    assert!(git_ok(repo, &["diff", "--cached", "--name-only"]).is_empty());
    assert!(repo.join(".tmp/dummy.bin").is_file());

    // Case B: ONLY pre-staged excluded scratch with no deliverable changes -> Clean no-op
    // that never commits scratch and never mutates the real .git/index.
    std::fs::write(repo.join(".tmp/dummy.bin"), "updated-scratch\n").unwrap();
    git_ok(repo, &["add", "-f", ".tmp/dummy.bin"]);
    let index_before = std::fs::read(repo.join(".git/index")).unwrap();
    assert_eq!(
        run(repo, &cfg).unwrap(),
        SnapshotOutcome::Clean { head: head.clone() }
    );
    assert_eq!(git_ok(repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(
        std::fs::read(repo.join(".git/index")).unwrap(),
        index_before
    );

    // Case C: unborn HEAD with deliverable + pre-staged scratch exercises `git rm --cached`.
    let unborn_dir = test_tempdir();
    let unborn = unborn_dir.path();
    git_ok(unborn, &["init", "-q"]);
    std::fs::write(
        unborn.join("app.rs"),
        "fn main() {}
",
    )
    .unwrap();
    std::fs::create_dir_all(unborn.join(".tmp")).unwrap();
    std::fs::write(
        unborn.join(".tmp/dummy.bin"),
        "scratch
",
    )
    .unwrap();
    git_ok(unborn, &["add", "-A"]);
    let SnapshotOutcome::Committed { .. } = run(unborn, &cfg).unwrap() else {
        panic!("expected Committed on unborn repo with deliverable");
    };
    assert_eq!(
        git_ok(unborn, &["ls-tree", "-r", "--name-only", "HEAD"]),
        "app.rs"
    );
}

#[test]
fn snapshot_suppresses_prepare_commit_msg_and_post_commit_hooks() {
    let dir = test_tempdir();
    let repo = dir.path();
    init_repo_without_identity(repo);

    let default_marker = dir.path().join("default-hook-ran");
    let post_marker = dir.path().join("post-hook-ran");
    let custom_marker = dir.path().join("custom-hook-ran");

    let write_hook = |path: &Path, marker: &Path, fail: bool| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let exit = if fail { "exit 1" } else { "exit 0" };
        let body = format!(
            "#!/bin/sh
printf ran > '{}'
{exit}
",
            marker.display()
        );
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    write_hook(
        &repo.join(".git/hooks/prepare-commit-msg"),
        &default_marker,
        true,
    );
    write_hook(&repo.join(".git/hooks/post-commit"), &post_marker, false);
    let custom_dir = repo.join("custom-hooks");
    write_hook(&custom_dir.join("prepare-commit-msg"), &custom_marker, true);
    git_ok(repo, &["config", "core.hooksPath", "custom-hooks"]);

    std::fs::write(repo.join("tracked.txt"), "v2\n").unwrap();
    assert_default_snapshot_commits(
        repo,
        &default_marker,
        "default prepare-commit-msg hook must not run",
    );
    assert!(!post_marker.exists(), "post-commit hook must not run");
    assert!(
        !custom_marker.exists(),
        "repo-configured core.hooksPath hook must not run"
    );
    assert_eq!(
        git_ok(repo, &["log", "-1", "--format=%s"]),
        DEFAULT_COMMIT_MESSAGE
    );
}

#[test]
fn snapshot_refuses_subdirectory_inside_enclosing_git_repo() {
    let dir = test_tempdir();
    let outer = dir.path().join("outer");
    let sub = outer.join("sub");
    let sibling = outer.join("sibling");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();

    let outer_head = init_repo_without_identity(&outer);
    std::fs::write(
        sibling.join("staged.txt"),
        "sibling work
",
    )
    .unwrap();
    git_ok(&outer, &["add", "sibling/staged.txt"]);
    std::fs::write(
        sub.join("work.txt"),
        "sub work
",
    )
    .unwrap();

    let err = run(&sub, &SnapshotConfig::default()).unwrap_err();
    match err {
        SnapshotError::NotRepositoryRoot { path, toplevel } => {
            assert_eq!(path, sub);
            assert_eq!(canonical_or_abs(&toplevel), canonical_or_abs(&outer));
        }
        other => panic!("expected NotRepositoryRoot, got {other:?}"),
    }
    assert_eq!(git_ok(&outer, &["rev-parse", "HEAD"]), outer_head);
}

#[test]
fn snapshot_refuses_unborn_head_with_only_excluded_scratch() {
    let dir = test_tempdir();
    let repo = dir.path();
    git_ok(repo, &["init", "-q"]);
    std::fs::create_dir_all(repo.join(".tmp")).unwrap();
    std::fs::write(
        repo.join(".tmp/dummy.bin"),
        "scratch
",
    )
    .unwrap();
    git_ok(repo, &["add", "-A"]);

    let err = run(repo, &SnapshotConfig::default()).unwrap_err();
    assert!(matches!(err, SnapshotError::UnbornHead { ref path } if path == repo));
    let head_check = git_in_worktree(repo)
        .unwrap()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["rev-parse", "--verify", "-q", "HEAD"])
        .output()
        .unwrap();
    assert!(!head_check.status.success(), "HEAD must remain unborn");
}

fn sample_spawn(env: SpawnEnv, origin: Origin) -> SiteSpawn {
    let mut spawn = SiteSpawn::inherit(vec!["true".to_string()]);
    spawn.segments = vec![Segment::new(origin, &spawn.argv)];
    spawn.env = env;
    spawn
}

// APFS on macOS rejects raw non-UTF-8 directory bytes with EILSEQ (#1586).
#[cfg(target_os = "linux")]
#[test]
fn prepare_verify_spawn_overlays_temp_env_losslessly_across_spawn_envs() {
    let dir = test_tempdir();
    let workdir = dir.path().join("worktree");
    let non_utf8_root = dir.path().join(OsStr::from_bytes(b"tmp-\xff-root"));
    std::fs::create_dir_all(&workdir).unwrap();
    std::fs::create_dir_all(&non_utf8_root).unwrap();
    let roots = std::slice::from_ref(&non_utf8_root);

    // Non-verify seat and boxed verify seat are left untouched.
    let review = sample_spawn(SpawnEnv::Inherit, Origin::Authored);
    assert!(
        prepare_verify_spawn_in("review", Boundary::Open, &review, &workdir, roots)
            .unwrap()
            .0
            .is_none()
    );
    let boxed = sample_spawn(SpawnEnv::Inherit, Origin::Hands);
    assert!(
        prepare_verify_spawn_in("verify", Boundary::Container, &boxed, &workdir, roots)
            .unwrap()
            .0
            .is_none()
    );

    // Inherit -> InheritOverlay with lossless non-UTF-8 TMPDIR/TMP/TEMP.
    let (guard, out) =
        prepare_verify_spawn_in("verify", Boundary::Open, &review, &workdir, roots).unwrap();
    let iso = guard.as_ref().unwrap().path().as_os_str().to_os_string();
    assert!(iso.as_bytes().windows(5).any(|w| w == b"tmp-\xff"));
    let SpawnEnv::InheritOverlay(ref map) = out.env else {
        panic!("expected InheritOverlay")
    };
    for key in ["TMPDIR", "TMP", "TEMP"] {
        assert_eq!(map.get(OsStr::new(key)), Some(&iso));
    }
    drop(guard);

    // Existing InheritWith preserves UTF-8 CPU-cap entries while overlaying lossless temp vars.
    assert_verify_env_preserves(
        "verify:model",
        SpawnEnv::InheritWith(BTreeMap::from([("BROKKR_MAX_CPUS".into(), "2".into())])),
        true,
        &workdir,
        roots,
        ("BROKKR_MAX_CPUS", OsStr::new("2")),
    );

    // Existing InheritOverlay preserves prior entries while overriding temp vars.
    let raw_val = OsStr::from_bytes(b"keep-\xff").to_os_string();
    assert_verify_env_preserves(
        "verify:step",
        SpawnEnv::InheritOverlay(BTreeMap::from([(OsString::from("KEEP"), raw_val.clone())])),
        true,
        &workdir,
        roots,
        ("KEEP", raw_val.as_os_str()),
    );

    // Exactly and ExactlyOs both produce ExactlyOs with lossless temp vars.
    assert_verify_env_preserves(
        "verify",
        SpawnEnv::Exactly(BTreeMap::from([("PATH".into(), "/usr/bin".into())])),
        false,
        &workdir,
        roots,
        ("PATH", OsStr::new("/usr/bin")),
    );
    assert_verify_env_preserves(
        "verify",
        SpawnEnv::ExactlyOs(BTreeMap::from([(OsString::from("RAW"), raw_val.clone())])),
        false,
        &workdir,
        roots,
        ("RAW", raw_val.as_os_str()),
    );

    // Empty candidate roots surfaces error; default prepare_verify_spawn succeeds; fallback path covered.
    let err =
        prepare_verify_spawn_in("verify", Boundary::Open, &review, &workdir, &[]).unwrap_err();
    assert!(
        err.contains("isolated verify TMPDIR could not be created"),
        "got: {err}"
    );
    assert!(
        prepare_verify_spawn("verify", Boundary::Open, &review, &workdir)
            .unwrap()
            .0
            .is_some()
    );
    let missing = Path::new("relative/does-not-exist-1571");
    assert_eq!(
        canonical_or_abs_with(missing, |_| Err(io::Error::other("no cwd"))),
        missing.to_path_buf()
    );
}

#[test]
fn snapshot_suppresses_post_index_change_hook_across_add_reset_and_commit() {
    let dir = test_tempdir();
    let markers = test_tempdir();
    let repo = dir.path();
    init_repo_without_identity(repo);

    let default_marker = markers.path().join("default-post-index");
    let custom_marker = markers.path().join("custom-post-index");
    let install_hook = |hook: &Path, marker: &Path| {
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(
            hook,
            format!("#!/bin/sh\nprintf ran > '{}'\nexit 0\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    install_hook(&repo.join(".git/hooks/post-index-change"), &default_marker);

    // Pre-stage excluded scratch + edit deliverable so add, reset, commit, and read-tree all run.
    std::fs::create_dir_all(repo.join(".tmp")).unwrap();
    std::fs::write(repo.join(".tmp/scratch.txt"), "scratch\n").unwrap();
    git_ok(repo, &["add", "-f", ".tmp/scratch.txt"]);
    std::fs::write(repo.join("tracked.txt"), "v2\n").unwrap();
    assert_default_snapshot_commits(
        repo,
        &default_marker,
        "default post-index-change hook must not run",
    );

    // Also verify a repo-configured core.hooksPath post-index-change hook never executes.
    install_hook(&repo.join("hooks/post-index-change"), &custom_marker);
    git_ok(repo, &["config", "core.hooksPath", "hooks"]);
    std::fs::write(repo.join("tracked.txt"), "v3\n").unwrap();
    let SnapshotOutcome::Committed { .. } = run(repo, &SnapshotConfig::default()).unwrap() else {
        panic!("expected Committed with custom core.hooksPath");
    };
    assert!(
        !custom_marker.exists(),
        "custom core.hooksPath post-index-change hook must not run"
    );
}

#[test]
fn snapshot_unstages_literal_pathspec_magic_excluded_paths() {
    let cfg = SnapshotConfig::default();
    let magic = ":(literal)pkg/.tmp/cache";

    // Existing HEAD: exercises `git --literal-pathspecs reset`.
    let dir = test_tempdir();
    let repo = dir.path();
    init_repo_without_identity(repo);
    std::fs::write(repo.join("tracked.txt"), "v2\n").unwrap();
    let magic_path = repo.join(magic);
    std::fs::create_dir_all(magic_path.parent().unwrap()).unwrap();
    std::fs::write(&magic_path, "secret\n").unwrap();
    git_ok(repo, &["--literal-pathspecs", "add", "-f", "--", magic]);

    let SnapshotOutcome::Committed { .. } = run(repo, &cfg).unwrap() else {
        panic!("expected Committed");
    };
    let committed: Vec<String> = git_ok(repo, &["ls-tree", "-r", "--name-only", "HEAD"])
        .lines()
        .map(str::to_string)
        .collect();
    assert!(
        !committed.iter().any(|p| p == magic),
        "committed: {committed:?}"
    );
    assert!(git_ok(repo, &["diff", "--cached", "--name-only"]).is_empty());

    // Unborn HEAD: exercises `git --literal-pathspecs rm --cached`.
    let unborn_dir = test_tempdir();
    let unborn = unborn_dir.path();
    git_ok(unborn, &["init", "-q"]);
    std::fs::write(unborn.join("app.rs"), "fn main() {}\n").unwrap();
    let unborn_magic = unborn.join(magic);
    std::fs::create_dir_all(unborn_magic.parent().unwrap()).unwrap();
    std::fs::write(&unborn_magic, "secret\n").unwrap();
    git_ok(
        unborn,
        &["--literal-pathspecs", "add", "-f", "--", "app.rs", magic],
    );

    let SnapshotOutcome::Committed { .. } = run(unborn, &cfg).unwrap() else {
        panic!("expected Committed on unborn HEAD");
    };
    assert_eq!(
        git_ok(unborn, &["ls-tree", "-r", "--name-only", "HEAD"]),
        "app.rs"
    );
}

#[test]
fn snapshot_aborts_on_concurrent_index_edit_without_moving_head_or_clobbering_staged() {
    let dir = test_tempdir();
    let repo = dir.path();
    let base_head = init_repo_without_identity(repo);

    std::fs::write(repo.join("tracked.txt"), "version-A\n").unwrap();

    // Simulate a concurrent writer modifying `.git/index` (staging version B)
    // right between staging into the private index and acquiring index.lock.
    let err = run_after_stage(repo, &SnapshotConfig::default(), &mut || {
        std::fs::write(repo.join("tracked.txt"), "version-B\n").unwrap();
        git_ok(repo, &["add", "tracked.txt"]);
    })
    .unwrap_err();
    assert!(
        matches!(err, SnapshotError::IndexModified { .. }),
        "expected IndexModified, got {err:?}"
    );
    assert_eq!(
        git_ok(repo, &["rev-parse", "HEAD"]),
        base_head,
        "HEAD must not advance when .git/index changed concurrently"
    );
    assert!(
        !repo.join(".git/index.lock").exists(),
        ".git/index.lock must be cleaned up on drop"
    );
    assert_eq!(
        git_ok(repo, &["show", ":tracked.txt"]),
        "version-B",
        "concurrent writer's staged version B must not be clobbered"
    );
}

#[test]
fn snapshot_refuses_held_index_lock_before_advancing_head() {
    let dir = test_tempdir();
    let repo = dir.path();
    let base_head = init_repo_without_identity(repo);

    std::fs::write(repo.join("tracked.txt"), "v2\n").unwrap();
    let lock_path = repo.join(".git/index.lock");
    std::fs::write(&lock_path, "held-by-other-git").unwrap();

    let canonical_lock = std::fs::canonicalize(repo).unwrap().join(".git/index.lock");
    let err = run(repo, &SnapshotConfig::default()).unwrap_err();
    assert!(
        matches!(err, SnapshotError::IndexLocked { ref path } if path == &canonical_lock),
        "expected IndexLocked at the canonical pinned git dir path, got {err:?}"
    );
    assert_eq!(
        git_ok(repo, &["rev-parse", "HEAD"]),
        base_head,
        "HEAD must not advance when .git/index.lock is already held"
    );
    assert_eq!(
        std::fs::read_to_string(&lock_path).unwrap(),
        "held-by-other-git",
        "pre-existing .git/index.lock must not be deleted"
    );
    std::fs::remove_file(&lock_path).unwrap();
}

#[test]
fn snapshot_suppresses_core_fsmonitor_script() {
    let dir = test_tempdir();
    let markers = test_tempdir();
    let repo = dir.path();
    init_repo_without_identity(repo);

    let marker = markers.path().join("fsmonitor-ran");
    let script = markers.path().join("fsmon.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf ran > '{}'\nprintf '/\\0'\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    git_ok(
        repo,
        &["config", "core.fsmonitor", script.to_str().unwrap()],
    );

    std::fs::write(repo.join("tracked.txt"), "v2\n").unwrap();
    let SnapshotOutcome::Committed { .. } = run(repo, &SnapshotConfig::default()).unwrap() else {
        panic!("expected Committed with core.fsmonitor configured");
    };
    assert!(
        !marker.exists(),
        "core.fsmonitor script must never execute during snapshot"
    );
}

#[test]
fn snapshot_unborn_head_unstages_modified_prestaged_scratch_without_touching_worktree() {
    let dir = test_tempdir();
    let unborn = dir.path();
    git_ok(unborn, &["init", "-q"]);

    std::fs::create_dir_all(unborn.join(".tmp")).unwrap();
    let cache = unborn.join(".tmp/cache");
    std::fs::write(&cache, "version-A\n").unwrap();
    git_ok(unborn, &["add", "-f", ".tmp/cache"]);
    // Modify `.tmp/cache` on disk to version B so staged != working tree on unborn HEAD.
    std::fs::write(&cache, "version-B\n").unwrap();
    std::fs::write(unborn.join("app.rs"), "fn main() {}\n").unwrap();

    let SnapshotOutcome::Committed { .. } = run(unborn, &SnapshotConfig::default()).unwrap() else {
        panic!("expected Committed on unborn HEAD");
    };
    assert_eq!(
        git_ok(unborn, &["ls-tree", "-r", "--name-only", "HEAD"]),
        "app.rs"
    );
    assert_eq!(
        std::fs::read_to_string(&cache).unwrap(),
        "version-B\n",
        "working-tree scratch file must stay at version B untouched"
    );
}

#[test]
fn snapshot_corrupt_index_diff_reports_git_failed() {
    let dir = test_tempdir();
    let repo = dir.path();
    init_repo_without_identity(repo);
    let outside = test_tempdir();
    let bad_index = outside.path().join("corrupt.idx");
    std::fs::write(&bad_index, "not-a-git-index").unwrap();
    let trust = GitPinTrust::VerifySnapshot;
    let pins = GitPins::resolve(repo, trust).unwrap();
    assert!(matches!(
        has_staged_changes(&pins, trust, &bad_index, None),
        Err(SnapshotError::GitFailed { step: "diff", .. })
    ));
}

#[test]
fn snapshot_temp_index_lock_lifecycle_and_linked_worktree() {
    let dir = test_tempdir();
    let repo = dir.path();
    init_repo_without_identity(repo);
    let outside = test_tempdir();

    // Direct TempIndex, IndexLock, read_index_snapshot, spawn, and diff error coverage.
    assert!(matches!(
        TempIndex::from_existing_in(repo, &repo.join(".git/index"), &[]),
        Err(SnapshotError::TempIndex { .. })
    ));
    assert!(matches!(
        TempIndex::from_existing_in(repo, repo, &[outside.path().to_path_buf()]),
        Err(SnapshotError::TempIndex { .. })
    ));
    assert!(matches!(
        TempIndex::from_existing_in(
            repo,
            &repo.join("tracked.txt/index"),
            &[outside.path().to_path_buf()]
        ),
        Err(SnapshotError::TempIndex { .. })
    ));
    assert!(matches!(
        IndexLock::acquire(repo.join("no-such-dir/index.lock")),
        Err(SnapshotError::TempIndex { .. })
    ));
    assert_eq!(
        read_index_snapshot(repo).unwrap_err().kind(),
        io::ErrorKind::IsADirectory
    );
    assert!(read_index_snapshot(&repo.join("tracked.txt/index")).is_err());
    assert_eq!(
        read_index_snapshot(&repo.join("no-such-index")).unwrap(),
        None
    );
    assert!(matches!(
        run(&dir.path().join("missing-repo"), &SnapshotConfig::default()),
        Err(SnapshotError::Unanswered {
            step: "rev-parse",
            ..
        })
    ));
    let mut bad_cmd = git_in_worktree(repo).unwrap();
    bad_cmd
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["rev-parse", "--verify", "no-such-ref-1571"]);
    assert!(matches!(
        git_stdout(bad_cmd, "rev-parse"),
        Err(SnapshotError::GitFailed {
            step: "rev-parse",
            ..
        })
    ));
    // TempIndex mtime preservation, missing real index, and cleanup on drop.
    let real_index = repo.join(".git/index");
    let real_mtime = std::fs::metadata(&real_index).unwrap().modified().unwrap();
    let copied =
        TempIndex::from_existing_in(repo, &real_index, &[outside.path().to_path_buf()]).unwrap();
    assert_eq!(
        std::fs::metadata(copied.path())
            .unwrap()
            .modified()
            .unwrap(),
        real_mtime
    );
    drop(copied);

    let temp = TempIndex::from_existing_in(
        repo,
        &repo.join("no-such-index"),
        &[outside.path().to_path_buf()],
    )
    .unwrap();
    let temp_dir = temp.path().parent().unwrap().to_path_buf();
    assert!(!temp.path().exists());
    drop(temp);
    assert!(!temp_dir.exists());

    // Linked git worktree (.git is a file, not a directory).
    let linked_parent = test_tempdir();
    let linked = linked_parent.path().join("linked-wt");
    git_ok(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked-branch",
            linked.to_str().unwrap(),
        ],
    );
    std::fs::write(linked.join("linked.txt"), "from-worktree\n").unwrap();
    let SnapshotOutcome::Committed { .. } = run(&linked, &SnapshotConfig::default()).unwrap()
    else {
        panic!("expected Committed in linked worktree");
    };
    assert!(git_ok(&linked, &["diff", "--cached", "--name-only"]).is_empty());
}

#[test]
fn snapshot_preserves_trailing_cr_in_repo_root_path() {
    assert_eq!(strip_trailing_lf(b"/tmp/repo\r\n"), b"/tmp/repo\r");
    assert_eq!(strip_trailing_lf(b"/tmp/repo\r"), b"/tmp/repo\r");

    let dir = test_tempdir();
    let repo = dir.path().join("repo\r");
    std::fs::create_dir_all(&repo).unwrap();
    init_repo_without_identity(&repo);
    std::fs::write(repo.join("tracked.txt"), "v2\n").unwrap();

    let SnapshotOutcome::Committed { .. } = run(&repo, &SnapshotConfig::default()).unwrap() else {
        panic!("expected Committed in repo root ending in CR");
    };
    assert_eq!(
        git_ok(&repo, &["log", "-1", "--format=%s"]),
        DEFAULT_COMMIT_MESSAGE
    );
}

// APFS on macOS rejects raw non-UTF-8 directory bytes with EILSEQ (#1586).
#[cfg(target_os = "linux")]
#[test]
fn verify_temp_dir_preserves_non_utf8_and_absolutizes_relative_roots() {
    let dir = test_tempdir();
    let workdir = dir.path().join("worktree");
    let non_utf8 = dir.path().join(OsStr::from_bytes(b"tmp-\xff-root"));
    let denied = dir.path().join("denied-root");
    let valid = dir.path().join("valid-tmp");
    std::fs::create_dir_all(&workdir).unwrap();
    std::fs::create_dir_all(&non_utf8).unwrap();
    std::fs::create_dir_all(&denied).unwrap();
    std::fs::create_dir_all(&valid).unwrap();
    let canonical_denied = std::fs::canonicalize(&denied).unwrap();

    // Writable external non-UTF-8 TMPDIR is preserved losslessly (not skipped to /tmp).
    let isolated =
        VerifyTempDir::create_outside_from(&workdir, std::slice::from_ref(&non_utf8)).unwrap();
    assert!(isolated.path().is_absolute());
    assert!(isolated
        .path()
        .starts_with(std::fs::canonicalize(&non_utf8).unwrap()));
    assert!(isolated
        .path()
        .as_os_str()
        .as_bytes()
        .windows(5)
        .any(|w| w == b"tmp-\xff"));
    drop(isolated);

    // Relative candidate root is absolutized against current_dir before returning.
    let cwd = std::env::current_dir().unwrap();
    let depth = cwd.components().count().saturating_sub(1);
    let mut rel_valid = PathBuf::new();
    for _ in 0..depth {
        rel_valid.push("..");
    }
    rel_valid.push(valid.strip_prefix("/").unwrap());
    assert!(rel_valid.is_relative());
    let abs_isolated = VerifyTempDir::create_outside_with(
        &workdir,
        &[dir.path().join("missing"), denied.clone(), rel_valid],
        &mut |path| {
            if path.parent() == Some(canonical_denied.as_path()) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected mkdir failure",
                ));
            }
            std::fs::DirBuilder::new().mode(0o700).create(path)
        },
    )
    .unwrap();
    assert!(abs_isolated.path().is_absolute());
    assert!(abs_isolated
        .path()
        .starts_with(std::fs::canonicalize(&valid).unwrap()));
}

#[test]
fn classify_content_filters_handles_scopes_sentinels_and_non_utf8_keys() {
    let classify_content_filters =
        |bytes: &[u8]| classify_content_filters(&ConfigListing::guard(bytes).unwrap());
    assert_eq!(classify_content_filters(b""), ContentFilterCheck::Clear);
    assert_eq!(
        classify_content_filters(
            b"local\0core.filemode\ntrue\0local\0filter.clean\ncat\0local\0filter.lfs.smudge\ncat\0"
        ),
        ContentFilterCheck::Clear
    );
    assert_eq!(
        classify_content_filters(
            b"global\0filter.lfs.clean\ngit-lfs clean\0local\0filter.lfs.clean\n\0"
        ),
        ContentFilterCheck::Clear
    );
    assert_eq!(
        classify_content_filters(b"local\0filter.bare.clean\0"),
        ContentFilterCheck::Refuse("filter.bare.clean".to_string())
    );
    assert_eq!(
        classify_content_filters(
            b"system\0filter.sys.clean\ncat\0global\0filter.lfs.process\ngit-lfs filter-process\0"
        ),
        ContentFilterCheck::CheckAmbient(BTreeMap::from([
            (b"sys".to_vec(), b"filter.sys.clean".to_vec()),
            (b"lfs".to_vec(), b"filter.lfs.process".to_vec()),
        ]))
    );
    for sentinel in ["unspecified", "unset", "set"] {
        let raw = format!("global\0filter.{sentinel}.clean\ncat\0");
        assert_eq!(
            classify_content_filters(raw.as_bytes()),
            ContentFilterCheck::Refuse(format!("filter.{sentinel}.clean"))
        );
    }
    // Non-UTF-8 subsection names must NOT collide under lossy UTF-8 decoding.
    let non_utf8_local = b"local\0filter.raw\x80.clean\ncat\0local\0filter.raw\xff.clean\n\0";
    assert_eq!(
        classify_content_filters(non_utf8_local),
        ContentFilterCheck::Refuse(String::from_utf8_lossy(b"filter.raw\x80.clean").into_owned())
    );
    let non_utf8_global = b"global\0filter.raw\x80.clean\ncat\0global\0filter.raw\xff.clean\n\0";
    let expected_ambient =
        BTreeMap::from([(b"raw\x80".to_vec(), b"filter.raw\x80.clean".to_vec())]);
    assert_eq!(
        classify_content_filters(non_utf8_global),
        ContentFilterCheck::CheckAmbient(expected_ambient.clone())
    );
    assert_eq!(
        first_bound_ambient_filter(
            b"a.txt\0text\0auto\0a.txt\0filter\0unspecified\0",
            &expected_ambient
        ),
        None
    );
    assert_eq!(
        first_bound_ambient_filter(
            b"a.txt\0filter\0unspecified\0b.bin\0filter\0raw\x80\0",
            &expected_ambient
        ),
        Some(String::from_utf8_lossy(b"filter.raw\x80.clean").into_owned())
    );
    assert!(matches!(
        git_stdout_with_stdin(Command::new("/nonexistent-git-1571"), b"", "check-attr"),
        Err(SnapshotError::Unanswered {
            step: "check-attr",
            ..
        })
    ));
    let empty_dir = test_tempdir();
    git_ok(empty_dir.path(), &["init", "-q"]);
    assert_eq!(
        bound_ambient_filter(
            || git_in_worktree(empty_dir.path()).unwrap(),
            &expected_ambient
        )
        .unwrap(),
        None
    );
}

#[test]
fn snapshot_refuses_active_content_filters_without_executing_them() {
    let dir = test_tempdir();
    let markers = test_tempdir();
    let repo = dir.path();
    let base_head = init_repo_without_identity(repo);

    let marker = markers.path().join("filter-ran");
    let clean_cmd = format!("sh -c 'printf ran > \"{}\"; cat'", marker.display());
    // Local non-empty filter is refused unconditionally even before `.gitattributes` exists.
    git_ok(
        repo,
        &["config", "--local", "filter.evil.clean", &clean_cmd],
    );
    std::fs::write(repo.join("tracked.txt"), "v2\n").unwrap();

    let err = run(repo, &SnapshotConfig::default()).unwrap_err();
    assert!(
        matches!(err, SnapshotError::ContentFilterConfigured { ref key } if key == "filter.evil.clean"),
        "expected ContentFilterConfigured for filter.evil.clean, got {err:?}"
    );
    assert!(
        !marker.exists(),
        "configured filter.<name>.clean must never execute during snapshot"
    );
    assert_eq!(git_ok(repo, &["rev-parse", "HEAD"]), base_head);

    // Disable clean with empty value "" and test filter.evil.process refusal with `.gitattributes`.
    std::fs::write(repo.join(".gitattributes"), "*.txt filter=evil\n").unwrap();
    git_ok(repo, &["config", "--local", "filter.evil.clean", ""]);
    git_ok(
        repo,
        &["config", "--local", "filter.evil.process", &clean_cmd],
    );
    let err = run(repo, &SnapshotConfig::default()).unwrap_err();
    assert!(
        matches!(err, SnapshotError::ContentFilterConfigured { ref key } if key == "filter.evil.process"),
        "expected ContentFilterConfigured for filter.evil.process, got {err:?}"
    );
    assert!(!marker.exists());

    // Disabling both with empty values allows snapshot to succeed cleanly.
    git_ok(repo, &["config", "--local", "filter.evil.process", ""]);
    let SnapshotOutcome::Committed { .. } = run(repo, &SnapshotConfig::default()).unwrap() else {
        panic!("expected Committed once content filters are disabled with empty strings");
    };
    assert!(!marker.exists());

    // Real `.git/config` with two distinct non-UTF-8 filter subsections (one active, one empty):
    // `--list` + raw byte keys refuse the active driver even under a UTF-8 locale.
    let raw_dir = test_tempdir();
    let raw_repo = raw_dir.path();
    init_repo_without_identity(raw_repo);
    let mut cfg = std::fs::read(raw_repo.join(".git/config")).unwrap();
    cfg.extend_from_slice(b"[filter \"raw\x80\"]\n\tclean = ");
    cfg.extend_from_slice(clean_cmd.as_bytes());
    cfg.extend_from_slice(b"\n[filter \"raw\xff\"]\n\tclean = \n");
    std::fs::write(raw_repo.join(".git/config"), cfg).unwrap();
    std::fs::write(raw_repo.join("tracked.txt"), "v3\n").unwrap();
    let err = run(raw_repo, &SnapshotConfig::default()).unwrap_err();
    assert!(
        matches!(err, SnapshotError::ContentFilterConfigured { ref key } if key.starts_with("filter.raw") && key.ends_with(".clean")),
        "expected ContentFilterConfigured for active non-UTF-8 filter subsection, got {err:?}"
    );
    assert!(!marker.exists());

    // Bound ambient filter lookup works directly on a real repo with `.gitattributes`.
    let lfs_ambient = BTreeMap::from([(b"lfs".to_vec(), b"filter.lfs.clean".to_vec())]);
    assert_eq!(
        bound_ambient_filter(|| git_in_worktree(repo).unwrap(), &lfs_ambient).unwrap(),
        None
    );
    std::fs::write(repo.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    std::fs::write(repo.join("asset.bin"), "payload\n").unwrap();
    assert_eq!(
        bound_ambient_filter(|| git_in_worktree(repo).unwrap(), &lfs_ambient).unwrap(),
        Some("filter.lfs.clean".to_string())
    );

    // Corrupt `.git/config` surfaces `GitFailed { step: "config", .. }`.
    let broken_dir = test_tempdir();
    let broken = broken_dir.path();
    init_repo_without_identity(broken);
    std::fs::write(broken.join(".git/config"), "[broken\n").unwrap();
    let err = refuse_active_content_filters(|| git_in_worktree(broken).unwrap()).unwrap_err();
    assert!(
        matches!(err, SnapshotError::GitFailed { step: "config", .. }),
        "expected GitFailed for corrupt config, got {err:?}"
    );
}

#[test]
fn verify_temp_dir_rejects_and_removes_post_create_symlink_swap_into_workdir() {
    use std::os::unix::fs::symlink;

    let dir = test_tempdir();
    let workdir = dir.path().join("repo");
    let inside_target = workdir.join("nested");
    let swapped = dir.path().join("swapped-root");
    let fallback = dir.path().join("fallback-root");
    std::fs::create_dir_all(&inside_target).unwrap();
    std::fs::create_dir_all(&swapped).unwrap();
    std::fs::create_dir_all(&fallback).unwrap();
    let canonical_swapped = std::fs::canonicalize(&swapped).unwrap();

    // Direct coverage of canonicalize failure in `verify_post_create`.
    let missing_err = verify_post_create(&dir.path().join("never-created"), &workdir).unwrap_err();
    assert_eq!(missing_err.kind(), io::ErrorKind::NotFound);

    let mut swap_into_worktree = |path: &Path| {
        if path.parent() == Some(canonical_swapped.as_path()) {
            std::fs::remove_dir(&canonical_swapped).unwrap();
            symlink(&inside_target, &canonical_swapped).unwrap();
        }
        std::fs::DirBuilder::new().mode(0o700).create(path)
    };

    // Case 1: Only the swapped candidate is supplied -> rejected and created leaf removed.
    let err = VerifyTempDir::create_outside_with(
        &workdir,
        std::slice::from_ref(&swapped),
        &mut swap_into_worktree,
    )
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Other);
    assert!(
        err.to_string()
            .contains("resolved inside the deliverable worktree"),
        "unexpected error: {err}"
    );
    assert_eq!(
        std::fs::read_dir(&inside_target).unwrap().count(),
        0,
        "directory created inside worktree via swapped symlink must be removed immediately"
    );

    // Case 2: Swapped candidate followed by a valid fallback -> swaps, cleans up, falls back.
    std::fs::remove_file(&canonical_swapped).unwrap();
    std::fs::create_dir_all(&canonical_swapped).unwrap();
    let isolated = VerifyTempDir::create_outside_with(
        &workdir,
        &[swapped.clone(), fallback.clone()],
        &mut swap_into_worktree,
    )
    .unwrap();
    assert!(isolated
        .path()
        .starts_with(std::fs::canonicalize(&fallback).unwrap()));
    assert_eq!(std::fs::read_dir(&inside_target).unwrap().count(), 0);
}

#[test]
fn snapshot_refuses_concurrent_head_advance_without_index_edit() {
    let dir = test_tempdir();
    let repo = dir.path();
    let head_a = init_repo_without_identity(repo);
    let tree_a = git_ok(repo, &["rev-parse", "HEAD^{tree}"]);

    std::fs::write(repo.join("tracked.txt"), "staged-against-A\n").unwrap();

    // Advance HEAD from A to B without touching `.git/index` right between
    // `stage_excluding_scratch` and `has_staged_changes` so this test genuinely
    // fails if `old_head` were read late after staging.
    let mut head_b = String::new();
    let err = run_after_stage(repo, &SnapshotConfig::default(), &mut || {
        head_b = advance_head_without_index(repo, &tree_a, &head_a, "concurrent advance B");
    })
    .unwrap_err();
    assert!(
        matches!(
            err,
            SnapshotError::GitFailed {
                step: "update-ref",
                ..
            }
        ),
        "expected CAS update-ref failure when HEAD moved A -> B, got {err:?}"
    );
    assert_eq!(
        git_ok(repo, &["rev-parse", "HEAD"]),
        head_b,
        "HEAD must remain at concurrent commit B"
    );
    assert!(
        !repo.join(".git/index.lock").exists(),
        ".git/index.lock must be cleaned up on drop after CAS failure"
    );
}

#[test]
fn snapshot_refuses_in_progress_merge_and_other_git_states() {
    let dir = test_tempdir();
    let repo = dir.path();
    init_repo_without_identity(repo);

    // Create a side branch with an independent file and start an uncommitted merge.
    let main_branch = git_ok(repo, &["symbolic-ref", "--short", "HEAD"]);
    git_ok(repo, &["checkout", "-qb", "side"]);
    std::fs::write(repo.join("side.txt"), "from-side\n").unwrap();
    git_ok(repo, &["add", "side.txt"]);
    git_ok(
        repo,
        &[
            "-c",
            "user.name=Init",
            "-c",
            "user.email=init@local",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "side commit",
        ],
    );
    git_ok(repo, &["checkout", "-q", &main_branch]);
    let head_before = git_ok(repo, &["rev-parse", "HEAD"]);
    git_ok(
        repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "merge",
            "--no-commit",
            "--no-ff",
            "side",
        ],
    );
    std::fs::write(repo.join("extra.txt"), "during-merge\n").unwrap();
    let merge_head_before = std::fs::read_to_string(repo.join(".git/MERGE_HEAD")).unwrap();

    let err = run(repo, &SnapshotConfig::default()).unwrap_err();
    assert!(
        matches!(
            err,
            SnapshotError::InProgressOperation {
                state: "MERGE_HEAD",
                ..
            }
        ),
        "expected InProgressOperation(MERGE_HEAD), got {err:?}"
    );
    assert_eq!(git_ok(repo, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(
        std::fs::read_to_string(repo.join(".git/MERGE_HEAD")).unwrap(),
        merge_head_before,
        "MERGE_HEAD must remain untouched on refusal"
    );

    // Verify all other in-progress state markers are refused cleanly.
    for state in [
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
        "rebase-merge",
        "rebase-apply",
    ] {
        let state_dir = test_tempdir();
        if state.starts_with("rebase-") {
            std::fs::create_dir_all(state_dir.path().join(state)).unwrap();
        } else {
            std::fs::write(state_dir.path().join(state), &head_before).unwrap();
        }
        let err = refuse_in_progress_operation(state_dir.path()).unwrap_err();
        assert!(
            matches!(err, SnapshotError::InProgressOperation { state: found, .. } if found == state),
            "expected InProgressOperation({state}), got {err:?}"
        );
    }
}

#[test]
fn snapshot_preserves_existing_git_index_permissions_on_commit() {
    let dir = test_tempdir();
    let repo = dir.path();
    init_repo_without_identity(repo);

    let index_path = set_index_mode(repo, 0o640);
    assert_eq!(index_mode(&index_path), 0o640);

    std::fs::write(repo.join("tracked.txt"), "preserve-perms\n").unwrap();
    let SnapshotOutcome::Committed { .. } = run(repo, &SnapshotConfig::default()).unwrap() else {
        panic!("expected Committed");
    };
    assert_eq!(
        index_mode(&index_path),
        0o640,
        "snapshot must preserve existing group-readable .git/index permissions"
    );

    // Fresh unborn repo with no pre-existing `.git/index` still commits cleanly.
    let fresh_dir = test_tempdir();
    let fresh = fresh_dir.path();
    git_ok(fresh, &["init", "-q"]);
    assert!(!fresh.join(".git/index").exists());
    std::fs::write(fresh.join("first.txt"), "brand-new\n").unwrap();
    let SnapshotOutcome::Committed { .. } = run(fresh, &SnapshotConfig::default()).unwrap() else {
        panic!("expected Committed on fresh unborn repo without .git/index");
    };
    assert_eq!(git_ok(fresh, &["show", "HEAD:first.txt"]), "brand-new");
}

#[test]
fn snapshot_refuses_preexisting_index_lock_on_clean_worktree() {
    let dir = test_tempdir();
    let repo = dir.path();
    let base_head = init_repo_without_identity(repo);

    let lock_path = repo.join(".git/index.lock");
    std::fs::write(&lock_path, "stale-or-active-lock").unwrap();

    let canonical_lock = std::fs::canonicalize(repo).unwrap().join(".git/index.lock");
    let err = run(repo, &SnapshotConfig::default()).unwrap_err();
    assert!(
        matches!(err, SnapshotError::IndexLocked { ref path } if path == &canonical_lock),
        "expected IndexLocked at the canonical pinned git dir path on clean worktree with pre-existing index.lock, got {err:?}"
    );
    assert_eq!(git_ok(repo, &["rev-parse", "HEAD"]), base_head);
    assert_eq!(
        std::fs::read_to_string(&lock_path).unwrap(),
        "stale-or-active-lock",
        "pre-existing .git/index.lock must never be deleted on clean-path refusal"
    );
    std::fs::remove_file(&lock_path).unwrap();
}

#[test]
fn snapshot_clean_path_refuses_concurrent_head_move() {
    let dir = test_tempdir();
    let repo = dir.path();
    let head_a = init_repo_without_identity(repo);
    let tree_a = git_ok(repo, &["rev-parse", "HEAD^{tree}"]);

    // Case 1: Clean tree whose HEAD moves from A to B during staging.
    let mut head_b = String::new();
    let err = run_after_stage(repo, &SnapshotConfig::default(), &mut || {
        head_b = advance_head_without_index(repo, &tree_a, &head_a, "concurrent clean advance B");
    })
    .unwrap_err();
    assert!(
        matches!(
            &err,
            SnapshotError::HeadMoved { before, after: Some(after) }
                if before == &head_a && after == &head_b
        ),
        "expected HeadMoved(A -> B) on clean path, got {err:?}"
    );
    assert!(err.to_string().contains(&head_b));

    // Case 2: Clean tree whose HEAD switches to an unborn branch during staging.
    let err_unborn = run_after_stage(repo, &SnapshotConfig::default(), &mut || {
        git_ok(repo, &["symbolic-ref", "HEAD", "refs/heads/unborn-race"]);
    })
    .unwrap_err();
    assert!(
        matches!(
            &err_unborn,
            SnapshotError::HeadMoved { before, after: None } if before == &head_b
        ),
        "expected HeadMoved(B -> None) on clean path, got {err_unborn:?}"
    );
    assert!(err_unborn.to_string().contains("<unborn>"));
}

#[test]
fn snapshot_rechecks_in_progress_operation_under_index_lock() {
    let dir = test_tempdir();
    let repo = dir.path();
    let base_head = init_repo_without_identity(repo);
    std::fs::write(repo.join("tracked.txt"), "dirty-before-merge\n").unwrap();

    let err = run_after_stage(repo, &SnapshotConfig::default(), &mut || {
        std::fs::write(repo.join(".git/MERGE_HEAD"), format!("{base_head}\n")).unwrap();
    })
    .unwrap_err();
    assert!(
        matches!(
            err,
            SnapshotError::InProgressOperation {
                state: "MERGE_HEAD",
                ..
            }
        ),
        "expected InProgressOperation(MERGE_HEAD) re-checked under index.lock, got {err:?}"
    );
    assert_eq!(git_ok(repo, &["rev-parse", "HEAD"]), base_head);
    assert!(
        !repo.join(".git/index.lock").exists(),
        ".git/index.lock must be cleaned up on drop after under-lock state refusal"
    );
}

#[test]
fn snapshot_preserves_live_index_permissions_after_concurrent_chmod() {
    let dir = test_tempdir();
    let repo = dir.path();
    init_repo_without_identity(repo);

    let index_path = set_index_mode(repo, 0o660);
    std::fs::write(repo.join("tracked.txt"), "narrow-perms\n").unwrap();

    // Concurrent chmod 0660 -> 0600 between index copy and commit must NOT be undone.
    let SnapshotOutcome::Committed { .. } =
        run_after_stage(repo, &SnapshotConfig::default(), &mut || {
            set_index_mode(repo, 0o600);
        })
        .unwrap()
    else {
        panic!("expected Committed");
    };
    assert_eq!(
        index_mode(&index_path),
        0o600,
        "snapshot must preserve live .git/index permissions read under index.lock"
    );
}

#[test]
fn ambient_content_filter_preflight_from_subdirectory_refuses_sibling_lfs_driver() {
    let dir = test_tempdir();
    let repo = dir.path().join("checkout");
    let sub = repo.join("packages/app");
    let sibling = repo.join("sibling");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    init_repo_without_identity(&repo);
    std::fs::write(sub.join("note.txt"), "v1\n").unwrap();
    std::fs::write(sibling.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    std::fs::write(sibling.join("big.bin"), "payload-v1\n").unwrap();
    git_ok(&repo, &["add", "."]);
    git_ok(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@local",
            "commit",
            "-m",
            "add subdir and sibling lfs asset",
        ],
    );
    // Modify the tracked sibling file so a subsequent `git status` would invoke the filter.
    std::fs::write(sibling.join("big.bin"), "payload-v2\n").unwrap();

    let marker = dir.path().join("lfs-clean-ran");
    let global_cfg = dir.path().join("global.gitconfig");
    std::fs::write(
        &global_cfg,
        format!(
            "[filter \"lfs\"]\n\tclean = sh -c 'touch \"{}\"' --\n",
            marker.display()
        ),
    )
    .unwrap();

    let err = refuse_active_content_filters(|| {
        let mut cmd = git_in_worktree(&sub).unwrap();
        cmd.env_remove("GIT_CONFIG_SYSTEM")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &global_cfg);
        cmd
    })
    .unwrap_err();
    assert!(
        matches!(err, SnapshotError::ContentFilterConfigured { ref key } if key == "filter.lfs.clean"),
        "expected ambient filter.lfs.clean refusal from subdirectory, got {err:?}"
    );
    assert!(
        !marker.exists(),
        "preflight must refuse sibling-bound ambient filter without executing it"
    );
}

#[test]
fn preflight_refuses_local_clean_filter_under_ambient_git_config_dev_null() {
    const FLAG_REPO: &str = "BROKKR_TEST_GIT_CONFIG_SPLIT_REPO";
    const FLAG_MARKER: &str = "BROKKR_TEST_GIT_CONFIG_SPLIT_MARKER";
    if std::env::var_os(FLAG_REPO).is_none() {
        let dir = test_tempdir();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo_without_identity(&repo);
        std::fs::write(repo.join(".gitattributes"), "*.txt filter=evil\n").unwrap();
        std::fs::write(repo.join("tracked.txt"), "before\n").unwrap();
        git_ok(&repo, &["add", "."]);
        git_ok(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@local",
                "commit",
                "-m",
                "seed tracked",
            ],
        );

        let marker = dir.path().join("filter-ran");
        git_ok(
            &repo,
            &[
                "config",
                "--local",
                "filter.evil.clean",
                &format!("sh -c 'touch \"{}\" && cat'", marker.display()),
            ],
        );
        std::fs::write(repo.join("tracked.txt"), "after-edit\n").unwrap();

        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                concat!(
                    module_path!(),
                    "::preflight_refuses_local_clean_filter_under_ambient_git_config_dev_null"
                )
                .strip_prefix("brokkr_runtime::")
                .unwrap(),
            ])
            .env(FLAG_REPO, &repo)
            .env(FLAG_MARKER, &marker)
            .env("GIT_CONFIG", "/dev/null")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{stdout}\n{stderr}");
        assert!(stdout.contains("1 passed"), "{stdout}");
        assert!(!marker.exists(), "local clean filter must not execute");
        return;
    }

    let repo = PathBuf::from(std::env::var_os(FLAG_REPO).unwrap());
    let marker = PathBuf::from(std::env::var_os(FLAG_MARKER).unwrap());
    let err = preflight(&repo).unwrap_err();
    assert!(
        matches!(err, SnapshotError::ContentFilterConfigured { ref key } if key == "filter.evil.clean"),
        "expected local clean filter refusal despite GIT_CONFIG=/dev/null, got: {err:?}"
    );
    assert!(!marker.exists(), "local clean filter must not execute");
}

#[test]
fn preflight_ignores_invalid_host_config_without_bound_filter_and_refuses_typed_when_bound() {
    let dir = test_tempdir();
    let bad_cfg = dir.path().join("invalid.gitconfig");
    std::fs::write(&bad_cfg, "[broken-host-config\n").unwrap();

    let empty_cfg = dir.path().join("empty.gitconfig");
    std::fs::write(&empty_cfg, "").unwrap();

    let lfs_cfg = dir.path().join("lfs.gitconfig");
    std::fs::write(&lfs_cfg, "[filter \"lfs\"]\n\tclean = cat\n").unwrap();

    let sentinel_cfg = dir.path().join("sentinel.gitconfig");
    std::fs::write(&sentinel_cfg, "[filter \"set\"]\n\tclean = cat\n").unwrap();

    let host_cmd = |repo: &Path, cfg: &Path| {
        let mut cmd = git_in_worktree(repo).unwrap();
        cmd.env_remove("GIT_CONFIG_SYSTEM")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", cfg);
        cmd
    };

    // 1. Empty repo (no tracked/untracked files) succeeds even with invalid host config.
    let empty_repo = dir.path().join("empty-repo");
    std::fs::create_dir(&empty_repo).unwrap();
    init_repo_without_identity(&empty_repo);
    assert!(refuse_bound_host_content_filters_with(
        || git_in_worktree(&empty_repo).unwrap(),
        || host_cmd(&empty_repo, &bad_cfg),
    )
    .is_ok());

    // 2. Plain repo (files present, no filter attr) succeeds even with invalid host config.
    let plain_repo = dir.path().join("plain-repo");
    std::fs::create_dir(&plain_repo).unwrap();
    init_repo_without_identity(&plain_repo);
    std::fs::write(plain_repo.join(".gitattributes"), "*.txt text=auto\n").unwrap();
    std::fs::write(plain_repo.join("app.txt"), "hello\n").unwrap();
    assert!(refuse_bound_host_content_filters_with(
        || git_in_worktree(&plain_repo).unwrap(),
        || host_cmd(&plain_repo, &bad_cfg),
    )
    .is_ok());

    // 3. Repo with bound `*.bin filter=lfs`:
    //    - invalid host config -> HostConfigUnreadable (NOT exit-128 GitFailed),
    //    - host config defining filter.lfs.clean -> ContentFilterConfigured,
    //    - clean host config with no filters -> Ok(()).
    let lfs_repo = dir.path().join("lfs-repo");
    std::fs::create_dir(&lfs_repo).unwrap();
    init_repo_without_identity(&lfs_repo);
    std::fs::write(lfs_repo.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    std::fs::write(lfs_repo.join("asset.bin"), "data\n").unwrap();

    let err = refuse_bound_host_content_filters_with(
        || git_in_worktree(&lfs_repo).unwrap(),
        || host_cmd(&lfs_repo, &bad_cfg),
    )
    .unwrap_err();
    assert!(
        matches!(err, SnapshotError::HostConfigUnreadable { ref detail } if !detail.is_empty()),
        "expected HostConfigUnreadable, got {err:?}"
    );
    assert!(
        err.to_string()
            .starts_with("snapshot refused because host git config could not be read: "),
        "unexpected Display text: {err}"
    );

    let bound_err = refuse_bound_host_content_filters_with(
        || git_in_worktree(&lfs_repo).unwrap(),
        || host_cmd(&lfs_repo, &lfs_cfg),
    )
    .unwrap_err();
    assert!(
        matches!(bound_err, SnapshotError::ContentFilterConfigured { ref key } if key == "filter.lfs.clean"),
        "expected ContentFilterConfigured(filter.lfs.clean), got {bound_err:?}"
    );

    assert!(refuse_bound_host_content_filters_with(
        || git_in_worktree(&lfs_repo).unwrap(),
        || host_cmd(&lfs_repo, &empty_cfg),
    )
    .is_ok());

    // 4. Repo binding `*.bin filter=other` while host defines only `lfs` -> Ok(()).
    let other_repo = dir.path().join("other-repo");
    std::fs::create_dir(&other_repo).unwrap();
    init_repo_without_identity(&other_repo);
    std::fs::write(other_repo.join(".gitattributes"), "*.bin filter=other\n").unwrap();
    std::fs::write(other_repo.join("asset.bin"), "data\n").unwrap();
    assert!(refuse_bound_host_content_filters_with(
        || git_in_worktree(&other_repo).unwrap(),
        || host_cmd(&other_repo, &lfs_cfg),
    )
    .is_ok());

    // 5. Repo with boolean `*.bin filter` (`set`) and host `filter.set.clean` -> refused.
    let set_repo = dir.path().join("set-repo");
    std::fs::create_dir(&set_repo).unwrap();
    init_repo_without_identity(&set_repo);
    std::fs::write(set_repo.join(".gitattributes"), "*.bin filter\n").unwrap();
    std::fs::write(set_repo.join("asset.bin"), "data\n").unwrap();
    let set_err = refuse_bound_host_content_filters_with(
        || git_in_worktree(&set_repo).unwrap(),
        || host_cmd(&set_repo, &sentinel_cfg),
    )
    .unwrap_err();
    assert!(
        matches!(set_err, SnapshotError::ContentFilterConfigured { ref key } if key == "filter.set.clean"),
        "expected ContentFilterConfigured(filter.set.clean), got {set_err:?}"
    );
}

#[test]
fn preflight_refuses_sentinel_filter_driver_names_unset_and_unspecified() {
    let dir = tempfile::tempdir().unwrap();
    let host_cmd = |repo: &Path, cfg: &Path| {
        let mut cmd = git_in_worktree(repo).unwrap();
        cmd.env_remove("GIT_CONFIG_SYSTEM")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", cfg);
        cmd
    };

    // Repo with literal `asset.bin filter=unset` and global `filter.unset.clean` -> refused.
    let unset_cfg = dir.path().join("unset.gitconfig");
    std::fs::write(&unset_cfg, "[filter \"unset\"]\n\tclean = cat\n").unwrap();
    let unset_repo = dir.path().join("unset-repo");
    std::fs::create_dir(&unset_repo).unwrap();
    init_repo_without_identity(&unset_repo);
    std::fs::write(
        unset_repo.join(".gitattributes"),
        "asset.bin filter=unset\n",
    )
    .unwrap();
    std::fs::write(unset_repo.join("asset.bin"), "data\n").unwrap();
    let unset_err = refuse_bound_host_content_filters_with(
        || git_in_worktree(&unset_repo).unwrap(),
        || host_cmd(&unset_repo, &unset_cfg),
    )
    .unwrap_err();
    assert!(
        matches!(unset_err, SnapshotError::ContentFilterConfigured { ref key } if key == "filter.unset.clean"),
        "expected ContentFilterConfigured(filter.unset.clean), got {unset_err:?}"
    );

    // 7. Repo with literal `asset.bin filter=unspecified` and global `filter.unspecified.clean` -> refused.
    let unspec_cfg = dir.path().join("unspec.gitconfig");
    std::fs::write(&unspec_cfg, "[filter \"unspecified\"]\n\tclean = cat\n").unwrap();
    let unspec_repo = dir.path().join("unspec-repo");
    std::fs::create_dir(&unspec_repo).unwrap();
    init_repo_without_identity(&unspec_repo);
    std::fs::write(
        unspec_repo.join(".gitattributes"),
        "asset.bin filter=unspecified\n",
    )
    .unwrap();
    std::fs::write(unspec_repo.join("asset.bin"), "data\n").unwrap();
    let unspec_err = refuse_bound_host_content_filters_with(
        || git_in_worktree(&unspec_repo).unwrap(),
        || host_cmd(&unspec_repo, &unspec_cfg),
    )
    .unwrap_err();
    assert!(
        matches!(unspec_err, SnapshotError::ContentFilterConfigured { ref key } if key == "filter.unspecified.clean"),
        "expected ContentFilterConfigured(filter.unspecified.clean), got {unspec_err:?}"
    );
}

/// Where a stall meets the snapshot, it is that step's unanswered question
/// and no other is asked: no commit, and no `HEAD` taken for unborn.
/// Mutation: `head_in_snapshot` reading an unanswered question as unborn.
#[test]
fn a_stalled_repository_refuses_the_snapshot_at_the_step_that_waited() {
    crate::engine::tests::own_engine!();
    use brokkr_hands::hands::corpus::{
        fifo, stall_alternate_chain, stall_alternates, stall_branch, stall_included_config, stalled,
    };
    type Stall = fn(&Path);
    let stalls: [(Stall, usize, &str); 5] = [
        (
            |repo| drop(stall_included_config(repo)),
            1,
            "git gave no answer at",
        ),
        (
            |repo| drop(stall_alternates(repo)),
            0,
            "objects/info/alternates",
        ),
        (stall_branch, 1, "snapshot git `rev-parse` gave no answer"),
        (stall_alternate_chain, 1, "gave no answer"),
        (
            |repo| {
                std::fs::create_dir_all(repo.join(".git/info")).unwrap();
                fifo(&repo.join(".git/info/attributes"), 0o600);
            },
            1,
            "snapshot git `check-attr` gave no answer",
        ),
    ];
    for (stall, waits, told) in stalls {
        let dir = test_tempdir();
        let repo = dir.path().canonicalize().unwrap();
        crate::engine::tests::git_commit(&repo, "base");
        std::fs::write(repo.join("new.txt"), "new").unwrap();
        stall(&repo);
        let (outcome, waited) = stalled(|| run(&repo, &SnapshotConfig::default()));
        let error = outcome.unwrap_err().to_string();
        assert!(error.contains(told), "{told}: {error}");
        assert_eq!(waited, waits, "{told}: {error}");
        assert!(!repo.join(".git/index.lock").exists(), "{told}");
    }
}
