//! `git` over a test repository, held to success, shared by the CLI's and
//! the runtime's integration tests.

use std::path::Path;
use std::process::Command;

pub(crate) fn git(repo: &Path, args: &[&str]) {
    assert!(Command::new("git")
        .args(args)
        .current_dir(repo)
        .status()
        .unwrap()
        .success());
}
