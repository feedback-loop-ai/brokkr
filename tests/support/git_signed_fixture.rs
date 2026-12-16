//! A Git repository with a `gpgsig` commit branch shared by the poisoned
//! `commondir` fixture and the direct pin tests.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn git_command(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    command
}

fn run(dir: &Path, args: &[&str]) -> String {
    let out = git_command(dir).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn run_with_stdin(dir: &Path, args: &[&str], input: &str) -> String {
    let mut child = git_command(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A fresh repository under `root` with one base commit.
pub(crate) fn base_repo(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    run(&repo, &["init", "-q"]);
    run(&repo, &["config", "user.email", "fixture@example.invalid"]);
    run(&repo, &["config", "user.name", "Fixture"]);
    std::fs::write(repo.join("tracked.txt"), "base\n").unwrap();
    run(&repo, &["add", "tracked.txt"]);
    run(&repo, &["commit", "-q", "-m", "base"]);
    repo
}

/// Put HEAD on a branch whose commit carries a `gpgsig` header.
pub(crate) fn sign_branch(repo: &Path) -> String {
    let tree = run(repo, &["rev-parse", "HEAD^{tree}"]);
    let parent = run(repo, &["rev-parse", "HEAD"]);
    let commit = format!(
        "tree {tree}\nparent {parent}\nauthor Fixture <fixture@example.invalid> 2000000000 +0000\n\
         committer Fixture <fixture@example.invalid> 2000000000 +0000\n\
         gpgsig -----BEGIN PGP SIGNATURE-----\n\n iQEzBAABCAAdFiEEfakefake\n\
         \x20-----END PGP SIGNATURE-----\n\nsigned commit\n"
    );
    let signed_commit = run_with_stdin(
        repo,
        &["hash-object", "-t", "commit", "-w", "--stdin"],
        &commit,
    );
    run(repo, &["update-ref", "refs/heads/signed", &signed_commit]);
    run(repo, &["symbolic-ref", "HEAD", "refs/heads/signed"]);
    signed_commit
}
