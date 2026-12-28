//! Git fixture shared by gate-read unit and integration tests.

use std::path::Path;
use std::process::Command;

pub(crate) fn canonical_tempdir() -> tempfile::TempDir {
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

pub(super) fn git(repo: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "maintenance.auto=false",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@local",
        ])
        .args(args)
        .envs([
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ]);
    let out = cmd.output().expect("git");
    if !out.status.success() {
        panic!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub(super) fn commit_file(repo: &Path, path: &str, content: &str, message: &str) -> String {
    std::fs::write(repo.join(path), content).unwrap();
    git(repo, &["add", path]);
    git(repo, &["commit", "-q", "-m", message]);
    git(repo, &["rev-parse", "HEAD"])
}

pub(super) fn submodule_heads(repo: &Path) -> (String, String) {
    let first = commit_file(repo, "f.txt", "1\n", "s1");
    let second = commit_file(repo, "f.txt", "2\n", "s2");
    (first, second)
}
