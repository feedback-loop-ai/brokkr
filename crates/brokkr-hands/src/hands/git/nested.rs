//! Worktree Git metadata that sits outside the pinned `.git` directories: the
//! nested `.git` entries a worktree holds and the index's gitlinks
//! (commission 1088b18 item 1). One walker, shared with the snapshot walker,
//! finds the entries; Git's own `ls-files` answers both the gitlinks and which
//! build trees Git itself does not descend into.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::{git_command_for, GitPinError, GitPinTrust, GitPins};
use crate::hands::snapshot::{nested_git_paths, SnapshotError};

type Gitlinks = BTreeMap<Vec<u8>, Vec<u8>>;
type TrackedPaths = BTreeSet<Vec<u8>>;

/// The index and nested `.git` entries observed at one arm or close.
pub(super) struct WorktreeGit {
    /// Gitlink paths from the index, by their raw relative path bytes, mapped
    /// to their raw object id bytes.
    pub(super) gitlinks: Gitlinks,
    /// Absolute paths of every nested `.git` entry the walk found.
    pub(super) nested_git: Vec<PathBuf>,
}

fn pin_error(error: SnapshotError) -> GitPinError {
    match error {
        SnapshotError::Io { path, source } => GitPinError::Io {
            path,
            kind: source.kind(),
            detail: source.to_string(),
        },
        other => GitPinError::Refused {
            path: PathBuf::new(),
            detail: other.to_string(),
        },
    }
}

fn command_output(
    worktree: &Path,
    git_dir: &Path,
    common_dir: &Path,
    trust: GitPinTrust,
    args: &[&str],
) -> Result<Vec<u8>, GitPinError> {
    let pins = GitPins::from_dirs(worktree, Some(worktree), git_dir, common_dir);
    let mut command = git_command_for(&pins, trust);
    command.args(args);
    let out = command.output().map_err(|error| GitPinError::Io {
        path: worktree.to_path_buf(),
        kind: error.kind(),
        detail: error.to_string(),
    })?;
    if !out.status.success() {
        return Err(GitPinError::Refused {
            path: worktree.join(".git/index"),
            detail: format!(
                "git {} answered {}: {}",
                args.first().copied().unwrap_or("ls-files"),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        });
    }
    Ok(out.stdout)
}

fn add_tracked_prefixes(path: &[u8], tracked: &mut BTreeSet<Vec<u8>>) {
    if path.is_empty() {
        return;
    }
    for (at, &byte) in path.iter().enumerate() {
        if byte == b'/' {
            tracked.insert(path[..at].to_vec());
        }
    }
    tracked.insert(path.to_vec());
}

fn parse_stage(output: &[u8], worktree: &Path) -> Result<(Gitlinks, TrackedPaths), GitPinError> {
    let mut gitlinks = BTreeMap::new();
    let mut tracked = BTreeSet::new();
    for record in output.split(|&byte| byte == 0) {
        if record.is_empty() {
            continue;
        }
        let Some(tab) = record.iter().position(|&byte| byte == b'\t') else {
            return Err(GitPinError::Refused {
                path: worktree.join(".git/index"),
                detail: "malformed git ls-files --stage record".into(),
            });
        };
        let path = &record[tab + 1..];
        add_tracked_prefixes(path, &mut tracked);
        let mut fields = record[..tab].split(|&byte| byte == b' ');
        let (Some(mode), Some(oid)) = (fields.next(), fields.next()) else {
            return Err(GitPinError::Refused {
                path: worktree.join(".git/index"),
                detail: "malformed git ls-files --stage record".into(),
            });
        };
        if mode == b"160000" {
            gitlinks.insert(path.to_vec(), oid.to_vec());
        }
    }
    Ok((gitlinks, tracked))
}

/// Observe the worktree's nested `.git` entries and the index's gitlinks
/// through the pinned Git invocation. `git ls-files --others --ignored
/// --directory --exclude-standard` names the build trees Git itself does not
/// descend into; a directory holding a tracked path is walked anyway.
pub(super) fn observe_worktree_git(
    worktree: &Path,
    git_dir: &Path,
    common_dir: &Path,
    trust: GitPinTrust,
) -> Result<WorktreeGit, GitPinError> {
    let stage = command_output(
        worktree,
        git_dir,
        common_dir,
        trust,
        &["ls-files", "--stage", "-z", "--full-name", "--", ":/"],
    )?;
    let (gitlinks, tracked) = parse_stage(&stage, worktree)?;
    let ignored = command_output(
        worktree,
        git_dir,
        common_dir,
        trust,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--directory",
            "--no-empty-directory",
            "--exclude-standard",
            "-z",
            "--full-name",
            "--",
            ":/",
        ],
    )?;
    let mut ignored_dirs = BTreeSet::new();
    for record in ignored.split(|&byte| byte == 0) {
        if record.is_empty() {
            continue;
        }
        let trimmed = record.strip_suffix(b"/").unwrap_or(record);
        ignored_dirs.insert(trimmed.to_vec());
    }
    let mut skip_dir = |_abs: &Path, rel: &Path| {
        let bytes = rel.as_os_str().as_encoded_bytes();
        ignored_dirs.contains(bytes) && !tracked.contains(bytes)
    };
    let nested_git = nested_git_paths(worktree, &mut skip_dir).map_err(pin_error)?;
    Ok(WorktreeGit {
        gitlinks,
        nested_git,
    })
}

/// The nested `.git` entries of a worktree, for the namespace box's mounts.
pub(in crate::hands) fn nested_git_entries(
    worktree: &Path,
    git_dir: &Path,
    common_dir: &Path,
    trust: GitPinTrust,
) -> Result<Vec<PathBuf>, GitPinError> {
    Ok(observe_worktree_git(worktree, git_dir, common_dir, trust)?.nested_git)
}
