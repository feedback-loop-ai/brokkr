//! Unit tests for `broker::session` placement helpers (#1091).

use std::process::Command;

use super::placement_ignored;

#[test]
fn placement_ignored_reports_git_ignore_answers_and_surfaces_git_errors() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(init.success());
    std::fs::write(
        repo.join(".gitignore"),
        "/ignored/
",
    )
    .unwrap();

    assert!(placement_ignored(&repo, "ignored/").unwrap());
    assert!(!placement_ignored(&repo, "tracked/").unwrap());

    // A broken `.git` pointer makes `stands_in_git` true, and the pin
    // refuses it before Git runs: the `SkipError` -> `io::Error::other`
    // mapping surfaces the typed refusal by name.
    let broken = dir.path().join("broken-repo");
    std::fs::create_dir(&broken).unwrap();
    std::fs::write(
        broken.join(".git"),
        "gitdir: /nonexistent-gitdir
",
    )
    .unwrap();
    let err = placement_ignored(&broken, "x").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Other);
    assert_eq!(
        err.to_string(),
        format!(
            "git repository pin refused at '{}': malformed or unreadable .git gitfile",
            broken.canonicalize().unwrap().join(".git").display()
        )
    );
}
