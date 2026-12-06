//! Repository observations shared by the carry, verify and ship decisions
//! (0093 ruling 6).
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::snapshot::{git_in_worktree, is_excluded_path};

/// What git answered, before a caller decides what that answer permits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TreeReading {
    Clean,
    Dirty,
    Refused,
    Unrun,
}

/// Which untracked files a status reading counts: the ones the
/// repository's own `status.showUntrackedFiles` admits, or every one,
/// which is what a verified candidate is held to (decision 0122 ruling 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Untracked {
    AsConfigured,
    All,
}

pub(super) fn read_tree(repo: &Path) -> TreeReading {
    read_tree_with_excludes(repo, Untracked::AsConfigured, &[])
}

/// Read the worktree's porcelain status, ignoring ONLY untracked (`??`) paths
/// that match `excludes` (used when a verify seat explicitly opts into
/// deterministic snapshotting with configured scratch exclusions; proposed
/// decision 0139, #1571). Any tracked modification, staged change, or
/// non-excluded untracked file still reports [`TreeReading::Dirty`].
fn git_command(repo: &Path, safe_directory: bool) -> Command {
    if safe_directory {
        git_in_worktree(repo)
    } else {
        let mut cmd = Command::new("git");
        cmd.current_dir(repo);
        cmd
    }
}

fn status_command(repo: &Path, untracked: Untracked, excludes: &[String]) -> Command {
    let mut status = git_command(repo, !excludes.is_empty());
    status.args(["status", "--porcelain"]);
    if !excludes.is_empty() {
        status.arg("-z");
    }
    if untracked == Untracked::All {
        status.arg("--untracked-files=all");
    }
    status
}

pub(super) fn read_tree_with_excludes(
    repo: &Path,
    untracked: Untracked,
    excludes: &[String],
) -> TreeReading {
    let mut status = status_command(repo, untracked, excludes);
    match status.output() {
        Ok(out) if excludes.is_empty() => {
            if !out.stdout.is_empty() {
                TreeReading::Dirty
            } else if out.status.success() {
                TreeReading::Clean
            } else {
                TreeReading::Refused
            }
        }
        Ok(out) if !out.status.success() => TreeReading::Refused,
        Ok(out) => classify_porcelain_z(&out.stdout, excludes),
        Err(_) => TreeReading::Unrun,
    }
}

/// Classify NUL-delimited `git status --porcelain -z` bytes against scratch
/// `excludes`: only untracked (`?? `) records whose path matches `excludes`
/// are skipped; any other record (tracked edit, staged change, rename, or
/// non-excluded untracked path) reports [`TreeReading::Dirty`].
fn classify_porcelain_z(stdout: &[u8], excludes: &[String]) -> TreeReading {
    for record in stdout.split(|&byte| byte == 0) {
        if record.is_empty() {
            continue;
        }
        if record.len() < 4 || record[2] != b' ' {
            return TreeReading::Dirty;
        }
        let status = &record[..2];
        if status != b"??" {
            return TreeReading::Dirty;
        }
        let Ok(path) = std::str::from_utf8(&record[3..]) else {
            return TreeReading::Dirty;
        };
        if !is_excluded_path(path, excludes) {
            return TreeReading::Dirty;
        }
    }
    TreeReading::Clean
}

/// The repository's observed HEAD, or nothing when there is no readable
/// git tree there. Public because `brokkr system realms` reads out the same
/// fact the ship gate compares against — one reader, not two.
pub fn git_head(repo: &std::path::Path) -> Option<String> {
    git_head_scoped(repo, false)
}

/// Read `HEAD`, scoping `-c safe.directory=<repo>` strictly when
/// `safe_directory` is opted into by a snapshot-enabled verify seat (#1571).
pub(crate) fn git_head_scoped(repo: &Path, safe_directory: bool) -> Option<String> {
    rev_parse_scoped(repo, &["HEAD"], safe_directory)
}

/// Read `HEAD` inside an opted-in deterministic snapshot operation, where
/// `-c safe.directory=<repo>` is scoped strictly to `repo` (#1571).
pub(crate) fn git_head_in_snapshot(repo: &Path) -> Option<String> {
    git_head_scoped(repo, true)
}

/// HEAD and the tree it identifies, read in one answer: the commit that
/// names a verified candidate and the immutable content it binds. Nothing
/// where no commit answers: no repository, an empty one, or no git.
#[cfg(test)]
pub(crate) fn git_candidate(repo: &Path) -> Option<(String, String)> {
    git_candidate_scoped(repo, false)
}

/// [`git_candidate`], scoping `-c safe.directory=<repo>` strictly when
/// `safe_directory` is opted into by a snapshot-enabled verify seat.
pub(crate) fn git_candidate_scoped(repo: &Path, safe_directory: bool) -> Option<(String, String)> {
    let both = rev_parse_scoped(repo, &["HEAD", "HEAD^{tree}"], safe_directory)?;
    let (head, tree) = both.split_once('\n')?;
    Some((head.to_string(), tree.to_string()))
}

fn rev_parse_command(repo: &Path, specs: &[&str], safe_directory: bool) -> Command {
    let mut cmd = git_command(repo, safe_directory);
    cmd.arg("rev-parse").args(specs);
    cmd
}

fn rev_parse_scoped(repo: &Path, specs: &[&str], safe_directory: bool) -> Option<String> {
    let out = rev_parse_command(repo, specs, safe_directory)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
pub(super) fn git_dirty(repo: &Path) -> bool {
    git_dirty_with_excludes(repo, &[])
}

pub(super) fn git_dirty_with_excludes(repo: &Path, excludes: &[String]) -> bool {
    let untracked = if excludes.is_empty() {
        Untracked::AsConfigured
    } else {
        Untracked::All
    };
    matches!(
        read_tree_with_excludes(repo, untracked, excludes),
        TreeReading::Dirty | TreeReading::Unrun
    )
}

#[cfg(test)]
mod tests;
