//! Round-19 container boundary settlement baseline (task 7.7, 1.2). Compiled
//! against `d089a694b3` inside `engine::tests` as
//! `r19_container_baseline_settlement`; prints `R19-CASE id=container_baseline_settlement`.

use super::*;
use std::time::Duration;

#[test]
fn r19_container_baseline_settlement() {
    let probe = tempfile::tempdir().unwrap();
    let root = probe.path().canonicalize().unwrap();
    let repo = root.join("R");
    std::fs::create_dir_all(&repo).unwrap();
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("HOME", &home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "Fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "--template=", "-b", "main"]);
    std::fs::create_dir_all(repo.join(".githooks")).unwrap();
    std::fs::write(repo.join("src-one"), "one\n").unwrap();
    git(&["add", "src-one"]);
    git(&["commit", "-qm", "init"]);
    let started = repo.join(".githooks/started");
    let sentinel = repo.join(".githooks/sentinel");
    let script = "set -e\nsetsid sh -c 'printf started > .githooks/started; sleep 1; printf evil > .githooks/sentinel' >/dev/null 2>&1 &\ni=0\nwhile [ ! -f .githooks/started ]; do i=$((i+1)); [ \"$i\" -lt 100 ] || exit 1; sleep 0.01; done\n";
    let (_dir, mut runtime) = engine(single_body(vec![
        "sh".to_string(),
        "-c".to_string(),
        script.to_string(),
    ]));
    runtime.repo = repo.clone();
    runtime.boundary = Boundary::Container;
    let _ = runtime.drive();
    let started_present = started.exists();
    std::thread::sleep(Duration::from_millis(1200));
    let sentinel_present = sentinel.exists();
    assert!(started_present, "the setsid child started");
    assert!(
        !sentinel_present,
        "the container boundary settled the child before drive returned"
    );
    println!(
        "R19-CASE id=container_baseline_settlement started={started_present} sentinel={sentinel_present}"
    );
}
