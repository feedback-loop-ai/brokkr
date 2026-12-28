//! A `--separate-git-dir` checkout fixture shared by the hands and runtime
//! separate-git-dir commondir refusal tests.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Initialize `repo_name` under `root` with a separate git directory
/// `sep_name`, returning `(repo, git_dir)`.
pub(crate) fn init_separate_git_dir(
    root: &Path,
    repo_name: &str,
    sep_name: &str,
) -> (PathBuf, PathBuf) {
    let repo = root.join(repo_name);
    let sep = root.join(sep_name);
    std::fs::create_dir(&repo).unwrap();
    let out = Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "init",
            "-q",
            "--separate-git-dir",
            sep.to_str().unwrap(),
            repo.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    (repo, sep)
}
