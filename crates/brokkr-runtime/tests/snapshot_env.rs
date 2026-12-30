//! Process-environment integration tests for opt-in verify snapshotting and
//! isolated verification `TMPDIR` hygiene (decision 0139, #1571).
//!
//! Kept in its own integration test binary so in-process env-mutating tests
//! hold `EnvGuard::lock` exclusively while non-UTF-8 / relative `TMPDIR` and
//! global Git config tests run in clean isolated subprocesses without racing
//! parallel unit tests in `brokkr-runtime`.

use std::{
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStrExt,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

use brokkr_core::envelope::EventType;
use brokkr_core::fold::{fold, Status};
use brokkr_runtime::bundle::{Bundle, GateAssessment};
use brokkr_runtime::{git_head, Engine};
use brokkr_store::Store;
use serde_json::{json, Value};

#[path = "../../../tests/support/env_guard.rs"]
mod env_guard;
#[path = "../../../tests/support/hired_office.rs"]
mod hired_office;
#[path = "support/office.rs"]
mod office;
#[path = "support/own_home.rs"]
mod own_home;
#[path = "../../../tests/support/synthetic_mcp.rs"]
mod synthetic_mcp;

use env_guard::EnvGuard;

fn git_scoped(repo: &Path, args: &[&str]) -> String {
    let mut safe = OsString::from("safe.directory=");
    safe.push(repo);
    let out = Command::new("git")
        .current_dir(repo)
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .arg("-c")
        .arg(safe)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .output()
        .expect("spawn git");
    if !out.status.success() {
        panic!("git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn seed_deliverable(contents: &str) -> (tempfile::TempDir, PathBuf, String, Bundle) {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let repo = dir.path().join("repo");
    let base_head = seed_repo(&repo);
    std::fs::write(repo.join("deliverable.txt"), contents).unwrap();
    let bundle = build_bundle(dir.path(), ":", Some(json!(true)));
    (dir, repo, base_head, bundle)
}

fn seed_repo(repo: &Path) -> String {
    std::fs::create_dir_all(repo).unwrap();
    git_scoped(repo, &["init", "-q"]);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    git_scoped(repo, &["add", "base.txt"]);
    git_scoped(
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
    git_scoped(repo, &["rev-parse", "HEAD"])
}

fn build_bundle(root: &Path, verify_hook: &str, snapshot: Option<Value>) -> Bundle {
    let dir = root.join("bundle");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("role.md"), "# role\n").unwrap();
    let policy = json!({
        "schema": "forge.phase-machine/v2",
        "phases": ["verify", "review", "ship", "done"],
        "initial": "verify",
        "terminal": ["done"],
        "rules": [
            {"id": "V", "from": "verify", "result": "pass", "next": "review", "reason": "ok"},
            {"id": "R", "from": "review", "result": "clean", "next": "ship", "reason": "ok"},
            {"id": "S", "from": "ship", "result": "shipped", "next": "done", "reason": "ok"}
        ]
    });
    std::fs::write(dir.join("policy.json"), policy.to_string()).unwrap();

    let hire_seat = |name: &str, hook: &str, verdict: &str| {
        let cmd = office::answering(hook, verdict);
        let refs: Vec<&str> = cmd.iter().map(String::as_str).collect();
        office::hire(root, name, &refs, None);
        json!({"results": [verdict], "agent": name})
    };
    let mut verify = hire_seat("verifier", verify_hook, "pass");
    if let Some(cfg) = snapshot {
        verify["snapshot"] = cfg;
    }
    let manifest = json!({
        "name": "snapshot-env-test",
        "policy": "policy.json",
        "protected_phase": "review",
        "seats": {
            "verify": verify,
            "review": hire_seat("reviewer", ":", "clean"),
            "ship": hire_seat("shipper", ":", "shipped")
        }
    });
    std::fs::write(dir.join("bundle.json"), manifest.to_string()).unwrap();
    let mut bundle =
        Bundle::compile_with(&dir, &root.join("agents"), &root.join("adapters")).unwrap();
    for phase in ["verify", "review", "ship"] {
        bundle.seats.get_mut(phase).unwrap().gate = GateAssessment::AllGate;
    }
    bundle
}

fn drive_run(bundle: Bundle, db: &Path, repo: &Path) -> Status {
    drive_run_explained(bundle, db, repo).0
}

/// The run's status, and why it parked: its park reason and the payload of
/// every failed or indeterminate effect and park, which name the cause the
/// park reason only classes.
fn drive_run_explained(bundle: Bundle, db: &Path, repo: &Path) -> (Status, String) {
    if std::env::var_os(CHILD_ENV_FLAG).is_none() {
        own_home::required();
    }
    let store = Store::open(db).unwrap();
    let mut engine = Engine::start(store, bundle, "env-test", Some(repo.to_path_buf())).unwrap();
    engine.drive().unwrap();
    let events = engine.store.load(&engine.run_id).unwrap();
    let run = fold(&events).unwrap().run;
    let causes: Vec<String> = (events.iter())
        .filter(|event| {
            matches!(
                event.event_type,
                EventType::EffectFailed | EventType::EffectIndeterminate | EventType::RunParked
            )
        })
        .map(|event| event.payload.to_string())
        .collect();
    let why = format!("park reason {:?}: {}", run.park_reason(), causes.join("; "));
    (run.status(), why)
}

#[test]
fn opted_in_snapshot_reads_head_and_ships_under_dubious_ownership() {
    if !own_home::in_own_home("opted_in_snapshot_reads_head_and_ships_under_dubious_ownership") {
        return;
    }
    let mut env = EnvGuard::lock();
    let (dir, repo, base_head, bundle) = seed_deliverable("ship-me\n");
    let empty_cfg = dir.path().join("empty.gitconfig");
    std::fs::write(&empty_cfg, "").unwrap();
    let wrapper_dir = dir.path().join("git-owner-shim");
    std::fs::create_dir(&wrapper_dir).unwrap();
    let orig_path = std::env::var_os("PATH").unwrap_or_default();
    let real_git = std::env::split_paths(&orig_path)
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on PATH");
    let shim = wrapper_dir.join("git");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\nGIT_TEST_ASSUME_DIFFERENT_OWNER=1 exec '{}' \"$@\"\n",
            real_git.to_string_lossy().replace('\'', "'\\''")
        ),
    )
    .unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    let joined_path =
        std::env::join_paths(std::iter::once(wrapper_dir).chain(std::env::split_paths(&orig_path)))
            .unwrap();
    env.set("PATH", &joined_path);
    env.set("GIT_CONFIG_NOSYSTEM", "1");
    env.set("GIT_CONFIG_GLOBAL", &empty_cfg);
    env.remove("GIT_CONFIG_SYSTEM");

    // Unscoped public git_head must fail closed under different-owner git check.
    assert_eq!(
        git_head(&repo),
        None,
        "unscoped git_head must refuse dubious ownership"
    );

    // Opted-in snapshot run scopes safe.directory for snapshot, HeadReads, TreeReads, and ship.
    let (status, why) = drive_run_explained(bundle, &dir.path().join("forge.db"), &repo);
    assert_eq!(status, Status::Completed, "{why}");

    let new_head = git_scoped(&repo, &["rev-parse", "HEAD"]);
    assert_ne!(new_head, base_head);
    assert_eq!(
        git_scoped(&repo, &["show", "HEAD:deliverable.txt"]),
        "ship-me"
    );
}

#[test]
fn snapshot_ignores_ambient_git_index_file() {
    if !own_home::in_own_home("snapshot_ignores_ambient_git_index_file") {
        return;
    }
    let mut env = EnvGuard::lock();
    let (dir, repo, base_head, bundle) = seed_deliverable("clean-index\n");
    let ambient_idx = dir.path().join("nonexistent-dir/ambient.idx");
    env.set("GIT_INDEX_FILE", &ambient_idx);

    let status = drive_run(bundle, &dir.path().join("forge.db"), &repo);
    assert_eq!(status, Status::Completed);
    assert!(
        !ambient_idx.exists(),
        "snapshot must never create or write ambient GIT_INDEX_FILE"
    );
    let new_head = git_scoped(&repo, &["rev-parse", "HEAD"]);
    assert_ne!(new_head, base_head);
    assert_eq!(
        git_scoped(&repo, &["show", "HEAD:deliverable.txt"]),
        "clean-index"
    );
}

const CHILD_ENV_FLAG: &str = "BROKKR_SNAPSHOT_ENV_CHILD_1571";
const CHILD_ENV_DIR: &str = "BROKKR_SNAPSHOT_ENV_DIR_1571";

fn run_test_in_subprocess(test_name: &str, dir: &Path, envs: &[(&str, &OsStr)]) {
    // Hold the process environment stable while the child is spawned: a
    // sibling test's guarded PATH or Git config write must not leak into the
    // child's inherited environment.
    let _env = EnvGuard::lock();
    let home = dir.join("home");
    std::fs::create_dir(&home).unwrap();
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test_name, "--nocapture"])
        .env_remove("GIT_TEST_ASSUME_DIFFERENT_OWNER")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("GIT_CONFIG_SYSTEM")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env(CHILD_ENV_FLAG, "1")
        .env(CHILD_ENV_DIR, dir);
    for (key, value) in envs {
        cmd.env(key, value);
    }
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "subprocess test `{test_name}` failed (exit {:?}):\nstdout:\n{stdout}\nstderr:\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("1 passed"),
        "subprocess test `{test_name}` did not execute expected test:\nstdout:\n{stdout}"
    );
}

// APFS on macOS rejects raw non-UTF-8 directory bytes with EILSEQ (#1586).
#[cfg(target_os = "linux")]
#[test]
fn verify_preserves_non_utf8_tmpdir_and_unrelated_non_utf8_env_losslessly() {
    if std::env::var_os(CHILD_ENV_FLAG).is_none() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let non_utf8_tmp = dir.path().join(OsStr::from_bytes(b"tmp-\xff-root"));
        std::fs::create_dir_all(&non_utf8_tmp).unwrap();
        run_test_in_subprocess(
            "verify_preserves_non_utf8_tmpdir_and_unrelated_non_utf8_env_losslessly",
            dir.path(),
            &[
                ("TMPDIR", non_utf8_tmp.as_os_str()),
                ("BROKKR_RAW_ENV_1571", OsStr::from_bytes(b"raw-\xff-value")),
            ],
        );
        return;
    }

    let dir = PathBuf::from(std::env::var_os(CHILD_ENV_DIR).unwrap());
    let repo = dir.join("repo");
    seed_repo(&repo);
    let non_utf8_tmp = dir.join(OsStr::from_bytes(b"tmp-\xff-root"));
    let seen_tmp = dir.join("seen_tmpdir.bin");
    let seen_raw = dir.join("seen_raw.bin");

    let hook = format!(
        "printf '%s' \"$TMPDIR\" > '{}'\nprintf '%s' \"$BROKKR_RAW_ENV_1571\" > '{}'",
        seen_tmp.display(),
        seen_raw.display()
    );
    let bundle = build_bundle(&dir, &hook, None);

    let status = drive_run(bundle, &dir.join("forge.db"), &repo);
    assert_eq!(status, Status::Completed);

    let expected_prefix = std::fs::canonicalize(&non_utf8_tmp)
        .unwrap()
        .into_os_string();
    let recorded_tmp = std::fs::read(&seen_tmp).unwrap();
    assert!(
        recorded_tmp.starts_with(expected_prefix.as_bytes()),
        "verify child must receive lossless non-UTF-8 TMPDIR under {:?}",
        expected_prefix
    );
    assert_eq!(
        std::fs::read(&seen_raw).unwrap(),
        b"raw-\xff-value",
        "unrelated non-UTF-8 env var must reach verify child verbatim"
    );
}

#[test]
fn snapshot_and_verify_absolutize_relative_tmpdir() {
    if std::env::var_os(CHILD_ENV_FLAG).is_none() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let outside = dir.path().join("outside-rel-target");
        std::fs::create_dir_all(&outside).unwrap();
        let cwd = std::env::current_dir().unwrap();
        let mut rel_tmp = PathBuf::new();
        for _ in 0..cwd.components().count().saturating_sub(1) {
            rel_tmp.push("..");
        }
        rel_tmp.push(outside.strip_prefix("/").unwrap());
        assert!(rel_tmp.is_relative());
        run_test_in_subprocess(
            "snapshot_and_verify_absolutize_relative_tmpdir",
            dir.path(),
            &[("TMPDIR", rel_tmp.as_os_str())],
        );
        return;
    }

    let dir = PathBuf::from(std::env::var_os(CHILD_ENV_DIR).unwrap());
    let repo = dir.join("repo");
    let base_head = seed_repo(&repo);
    std::fs::write(repo.join("deliverable.txt"), "rel-tmp\n").unwrap();
    let outside = dir.join("outside-rel-target");

    let seen_tmp = dir.join("rel_seen_tmpdir.txt");
    let hook = format!(
        "case \"$TMPDIR\" in /*) ;; *) exit 41 ;; esac\ntest -d \"$TMPDIR\" || exit 42\nprintf '%s' \"$TMPDIR\" > '{}'",
        seen_tmp.display()
    );
    let bundle = build_bundle(&dir, &hook, Some(json!(true)));

    let status = drive_run(bundle, &dir.join("forge.db"), &repo);
    assert_eq!(status, Status::Completed);
    assert_ne!(git_scoped(&repo, &["rev-parse", "HEAD"]), base_head);

    let recorded = PathBuf::from(std::fs::read_to_string(&seen_tmp).unwrap());
    assert!(recorded.is_absolute());
    assert!(recorded.starts_with(std::fs::canonicalize(&outside).unwrap()));
}

fn assert_snapshot_filter_refused(
    root: &Path,
    repo: &Path,
    base_head: &str,
    expected_key: &str,
    markers: [&Path; 2],
) {
    let hook = format!("printf ran > '{}'", markers[1].display());
    let bundle = build_bundle(root, &hook, Some(json!(true)));
    let store = Store::open(&root.join("forge.db")).unwrap();
    let mut engine = Engine::start(store, bundle, expected_key, Some(repo.to_path_buf())).unwrap();
    engine.drive().unwrap();
    let failed = engine
        .store
        .load(&engine.run_id)
        .unwrap()
        .into_iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .expect("disallowed filter must record EffectFailed");
    assert!(failed.payload["error"]
        .as_str()
        .unwrap_or_default()
        .contains(expected_key));
    assert_eq!(git_scoped(repo, &["rev-parse", "HEAD"]), base_head);
    assert!(!markers[0].exists());
    assert!(!markers[1].exists());
}

#[test]
fn ambient_global_lfs_filter_allows_plain_repo_and_refuses_bound_or_local_filter() {
    if std::env::var_os(CHILD_ENV_FLAG).is_none() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let marker = dir.path().join("lfs-ran.marker");
        let global_cfg = dir.path().join("global.gitconfig");
        std::fs::write(
            &global_cfg,
            format!(
                "[filter \"lfs\"]\n\tclean = sh -c 'printf ran > \"{}\"; cat'\n\tprocess = sh -c 'printf ran > \"{}\"; cat'\n",
                marker.display(),
                marker.display()
            ),
        )
        .unwrap();
        run_test_in_subprocess(
            "ambient_global_lfs_filter_allows_plain_repo_and_refuses_bound_or_local_filter",
            dir.path(),
            &[
                ("GIT_CONFIG_NOSYSTEM", OsStr::new("1")),
                ("GIT_CONFIG_GLOBAL", global_cfg.as_os_str()),
            ],
        );
        return;
    }

    let dir = PathBuf::from(std::env::var_os(CHILD_ENV_DIR).unwrap());
    let marker = dir.join("lfs-ran.marker");
    let driver_marker = dir.join("driver-ran.marker");

    // 1. Plain repo with zero `.gitattributes` `filter=lfs` paths completes cleanly.
    let plain_root = dir.join("plain");
    let plain_repo = plain_root.join("repo");
    let plain_base = seed_repo(&plain_repo);
    std::fs::write(plain_repo.join("deliverable.txt"), "ok\n").unwrap();
    let plain_bundle = build_bundle(&plain_root, ":", Some(json!(true)));
    assert_eq!(
        drive_run(plain_bundle, &plain_root.join("forge.db"), &plain_repo),
        Status::Completed
    );
    assert_ne!(git_scoped(&plain_repo, &["rev-parse", "HEAD"]), plain_base);
    assert!(!marker.exists());

    // 2. Repo with `*.bin filter=lfs` bound to `asset.bin` is refused without executing filter.
    let bound_root = dir.join("bound");
    let bound_repo = bound_root.join("repo");
    let bound_base = seed_repo(&bound_repo);
    std::fs::write(bound_repo.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    std::fs::write(bound_repo.join("asset.bin"), "binary-data\n").unwrap();
    assert_snapshot_filter_refused(
        &bound_root,
        &bound_repo,
        &bound_base,
        "filter.lfs.clean",
        [&marker, &driver_marker],
    );

    // 3. Repo with local `filter.evil.clean` (no `.gitattributes`) is refused unconditionally.
    let local_root = dir.join("local");
    let local_repo = local_root.join("repo");
    let local_base = seed_repo(&local_repo);
    git_scoped(
        &local_repo,
        &[
            "config",
            "--local",
            "filter.evil.clean",
            &format!("sh -c 'printf ran > \"{}\"; cat'", marker.display()),
        ],
    );
    std::fs::write(local_repo.join("deliverable.txt"), "evil\n").unwrap();
    assert_snapshot_filter_refused(
        &local_root,
        &local_repo,
        &local_base,
        "filter.evil.clean",
        [&marker, &driver_marker],
    );
}
