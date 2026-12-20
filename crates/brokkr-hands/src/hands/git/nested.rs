//! Worktree Git metadata that sits outside the pinned `.git` directories: the
//! nested `.git` entries a worktree holds and the index's gitlinks
//! (commission 1088b18 item 1). One walker, shared with the snapshot walker,
//! finds the entries; Git's own `ls-files` answers both the gitlinks and which
//! build trees Git itself does not descend into.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::route::{
    destination, entry_io, gitfile_target, read_small_file, read_small_line, NextStepFile,
};
use super::{git_command_for, GitPinError, GitPinTrust, GitPins};
use crate::hands::snapshot::nested_git_paths;

type Gitlinks = BTreeMap<Vec<u8>, Vec<u8>>;
type TrackedPaths = BTreeSet<Vec<u8>>;

/// The git and common directories Git resolves for a nested `.git` entry,
/// following a symlink, a gitfile and any `commondir` file the way Git does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) struct NestedGitDirs {
    pub(in crate::hands) git_dir: PathBuf,
    pub(in crate::hands) common_dir: PathBuf,
}

/// The common directory a git directory's `commondir` file names, resolved
/// relative to the git directory, or the git directory itself when there is
/// none.
pub(in crate::hands) fn resolve_commondir(git_dir: &Path) -> Result<PathBuf, GitPinError> {
    let spelling = git_dir.join("commondir");
    let Some((path, _)) = destination(&spelling)? else {
        return Ok(git_dir.to_path_buf());
    };
    let Some(line) = read_small_line(&path)? else {
        return Ok(git_dir.to_path_buf());
    };
    let resolved = NextStepFile::Commondir.target(&spelling, &line);
    Ok(directory(&resolved)?.unwrap_or_else(|| git_dir.to_path_buf()))
}

fn directory(path: &Path) -> Result<Option<PathBuf>, GitPinError> {
    Ok(destination(path)?.and_then(|(path, kind)| kind.is_dir().then_some(path)))
}

/// Resolve a nested `.git` entry (a symlink, gitfile or directory) to the
/// git and common directories Git would use, or `None` when it names no
/// usable directory.
pub(in crate::hands) fn resolve_nested_git(
    entry: &Path,
) -> Result<Option<NestedGitDirs>, GitPinError> {
    let Some(git_dir) = nested_dir(entry)? else {
        return Ok(None);
    };
    let common_dir = resolve_commondir(&git_dir)?;
    Ok(Some(NestedGitDirs {
        git_dir,
        common_dir,
    }))
}

pub(super) fn nested_dir(entry: &Path) -> Result<Option<PathBuf>, GitPinError> {
    let Some((path, kind)) = destination(entry)? else {
        return Ok(None);
    };
    if kind.is_dir() {
        return Ok(Some(path));
    }
    if kind.is_file() {
        if let Some(bytes) = read_small_file(&path)? {
            return gitfile_dir(entry, &bytes);
        }
    }
    Ok(None)
}

pub(super) fn gitfile_dir(entry: &Path, bytes: &[u8]) -> Result<Option<PathBuf>, GitPinError> {
    match gitfile_target(entry, bytes) {
        Some(raw) => directory(&raw),
        None => Ok(None),
    }
}

/// Whether `path` is a git directory: `HEAD` and `config` are regular files.
/// One predicate for the direction manifest and the box's module walk, with
/// the metadata read supplied by the caller so the direction walk keeps its
/// fault-injection seam.
pub(in crate::hands) fn is_git_dir_with(
    path: &Path,
    mut meta: impl FnMut(&Path) -> std::io::Result<std::fs::Metadata>,
) -> std::io::Result<bool> {
    let mut present = |name: &str| -> std::io::Result<bool> {
        match meta(&path.join(name)) {
            Ok(found) => Ok(found.file_type().is_file()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    };
    Ok(present("HEAD")? && present("config")?)
}

/// [`is_git_dir_with`] against the host filesystem.
pub(in crate::hands) fn is_git_dir(path: &Path) -> std::io::Result<bool> {
    is_git_dir_with(path, |at| std::fs::symlink_metadata(at))
}

/// The index and nested `.git` entries observed at one arm or close.
pub(super) struct WorktreeGit {
    /// Gitlink paths from the index, by their raw relative path bytes, mapped
    /// to their raw object id bytes.
    pub(super) gitlinks: Gitlinks,
    /// Absolute paths of every nested `.git` entry the walk found.
    pub(super) nested_git: Vec<PathBuf>,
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
    let out = command
        .output()
        .map_err(|error| entry_io(worktree, error))?;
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

pub(super) fn parse_stage(
    output: &[u8],
    worktree: &Path,
) -> Result<(Gitlinks, TrackedPaths), GitPinError> {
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
    let nested_git = nested_git_paths(worktree, &mut skip_dir)?;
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
