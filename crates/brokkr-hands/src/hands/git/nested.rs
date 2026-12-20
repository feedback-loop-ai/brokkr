//! Worktree Git metadata that sits outside the pinned `.git` directories: the
//! nested `.git` entries a worktree holds and the index's gitlinks
//! (commission 1088b18 item 1). One walker, shared with the snapshot walker,
//! finds the entries; Git's own `ls-files` answers both the gitlinks and which
//! build trees Git itself does not descend into.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::ask::{data, Region, Stage};
use super::route::{destination, gitfile_target, read_small_file, read_small_line, NextStepFile};
use super::{GitEnvironment, GitPinError, GitPinTrust, GitPins};
use crate::hands::snapshot::nested_git_paths;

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
    /// Gitlink paths from the index, by their raw relative path bytes.
    pub(super) gitlinks: BTreeSet<Vec<u8>>,
    /// Absolute paths of every nested `.git` entry the walk found.
    pub(super) nested_git: Vec<PathBuf>,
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
    git: &GitEnvironment,
    stage: Stage,
) -> Result<WorktreeGit, GitPinError> {
    let pins = GitPins::from_dirs(worktree, Some(worktree), git_dir, common_dir);
    let answers = data(
        &Region {
            git,
            pins: &pins,
            trust,
        },
        stage,
    )?;
    let mut skip_dir = |_abs: &Path, rel: &Path| {
        let bytes = rel.as_os_str().as_encoded_bytes();
        answers.ignored.0.contains(bytes) && !answers.stage.tracked.contains(bytes)
    };
    let nested_git = nested_git_paths(worktree, &mut skip_dir)?;
    Ok(WorktreeGit {
        gitlinks: answers.stage.gitlinks,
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
    Ok(observe_worktree_git(
        worktree,
        git_dir,
        common_dir,
        trust,
        &GitEnvironment::capture(),
        Stage::Arm,
    )?
    .nested_git)
}
