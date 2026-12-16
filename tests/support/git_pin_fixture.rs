//! The adversary's poisoned `.git/commondir` fixture shared by the anchor,
//! keep-refs and ledger regression tests: a primary checkout whose seat-written
//! `.git/commondir` redirects Git to `evil/config` carrying
//! `[log] showSignature = true` and `[gpg] program = <marker script>`, with a
//! branch at a commit carrying a `gpgsig` header.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A poisoned checkout and the marker its redirected `gpg.program` writes.
pub(crate) struct CommondirGpgFixture {
    pub(crate) repo: PathBuf,
    pub(crate) marker: PathBuf,
    pub(crate) signed_commit: String,
}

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

/// Plant the adversarial layout under `root` and return its coordinates.
pub(crate) fn plant(root: &Path) -> CommondirGpgFixture {
    use std::os::unix::fs::PermissionsExt;

    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    run(&repo, &["init", "-q"]);
    run(&repo, &["config", "user.email", "fixture@example.invalid"]);
    run(&repo, &["config", "user.name", "Fixture"]);
    std::fs::write(repo.join("tracked.txt"), "base\n").unwrap();
    run(&repo, &["add", "tracked.txt"]);
    run(&repo, &["commit", "-q", "-m", "base"]);

    let tree = run(&repo, &["rev-parse", "HEAD^{tree}"]);
    let parent = run(&repo, &["rev-parse", "HEAD"]);
    let commit = format!(
        "tree {tree}\nparent {parent}\nauthor Fixture <fixture@example.invalid> 2000000000 +0000\n\
         committer Fixture <fixture@example.invalid> 2000000000 +0000\n\
         gpgsig -----BEGIN PGP SIGNATURE-----\n\n iQEzBAABCAAdFiEEfakefake\n\
         \x20-----END PGP SIGNATURE-----\n\nsigned commit\n"
    );
    let signed_commit = run_with_stdin(
        &repo,
        &["hash-object", "-t", "commit", "-w", "--stdin"],
        &commit,
    );
    run(&repo, &["update-ref", "refs/heads/signed", &signed_commit]);
    run(&repo, &["symbolic-ref", "HEAD", "refs/heads/signed"]);

    let dot_git = repo.join(".git");
    let evil = dot_git.join("evil");
    std::fs::create_dir(&evil).unwrap();
    std::os::unix::fs::symlink("../objects", evil.join("objects")).unwrap();
    std::os::unix::fs::symlink("../refs", evil.join("refs")).unwrap();
    let marker = root.join("gpg-marker");
    let script = root.join("pwn-gpg.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\necho PWNED >&2\nexit 1\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        evil.join("config"),
        format!(
            "[log]\n\tshowSignature = true\n[gpg]\n\tprogram = \"{}\"\n",
            script.display()
        ),
    )
    .unwrap();
    std::fs::write(dot_git.join("commondir"), "evil\n").unwrap();

    CommondirGpgFixture {
        repo,
        marker,
        signed_commit,
    }
}
