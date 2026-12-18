//! Worktree Git metadata that sits outside the pinned `.git` directories: the
//! nested `.git` entries a worktree holds and the index's gitlinks
//! (commission 1088b18 item 1). One walker, shared with the snapshot walker,
//! finds the entries; Git's own `ls-files` answers both the gitlinks and which
//! build trees Git itself does not descend into.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::direction::DIRECTION_FILE_BYTE_LIMIT;
use super::{git_command_for, GitPinError, GitPinTrust, GitPins};
use crate::hands::snapshot::{nested_git_paths, parse_gitfile_target};

type Gitlinks = BTreeMap<Vec<u8>, Vec<u8>>;
type TrackedPaths = BTreeSet<Vec<u8>>;

/// The git and common directories Git resolves for a nested `.git` entry,
/// following a symlink, a gitfile and any `commondir` file the way Git does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) struct NestedGitDirs {
    pub(in crate::hands) git_dir: PathBuf,
    pub(in crate::hands) common_dir: PathBuf,
}

fn entry_io(path: &Path, error: std::io::Error) -> GitPinError {
    GitPinError::Io {
        path: path.to_path_buf(),
        kind: error.kind(),
        detail: error.to_string(),
    }
}

/// Read a small regular file, following a symlink, with `O_NONBLOCK` so a
/// FIFO never blocks the walk. `None` when absent, not a regular file, or
/// larger than the direction file cap.
fn read_small_file(path: &Path) -> Result<Option<Vec<u8>>, GitPinError> {
    let mut file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(entry_io(path, error)),
    };
    let meta = file.metadata().map_err(|error| entry_io(path, error))?;
    if !meta.file_type().is_file() || meta.len() > DIRECTION_FILE_BYTE_LIMIT {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| entry_io(path, error))?;
    Ok(Some(bytes))
}

/// The common directory a git directory's `commondir` file names, resolved
/// relative to the git directory, or the git directory itself when there is
/// none.
pub(in crate::hands) fn resolve_commondir(git_dir: &Path) -> Result<PathBuf, GitPinError> {
    let path = git_dir.join("commondir");
    let Some(bytes) = read_small_file(&path)? else {
        return Ok(git_dir.to_path_buf());
    };
    let trimmed = bytes.trim_ascii();
    let line = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
    if line.is_empty() {
        return Ok(git_dir.to_path_buf());
    }
    let raw = PathBuf::from(OsStr::from_bytes(line));
    let resolved = if raw.is_absolute() {
        raw
    } else {
        git_dir.join(raw)
    };
    match std::fs::canonicalize(&resolved) {
        Ok(dir) if dir.is_dir() => Ok(dir),
        Ok(_) => Ok(git_dir.to_path_buf()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(git_dir.to_path_buf()),
        Err(error) => Err(entry_io(&resolved, error)),
    }
}

/// Resolve a nested `.git` entry (a symlink, gitfile or directory) to the
/// git and common directories Git would use, or `None` when it names no
/// usable directory.
pub(in crate::hands) fn resolve_nested_git(
    entry: &Path,
) -> Result<Option<NestedGitDirs>, GitPinError> {
    let meta = match std::fs::metadata(entry) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(entry_io(entry, error)),
    };
    let git_dir = if meta.is_dir() {
        std::fs::canonicalize(entry).map_err(|error| entry_io(entry, error))?
    } else if meta.is_file() {
        let Some(bytes) = read_small_file(entry)? else {
            return Ok(None);
        };
        let Some(raw) = parse_gitfile_target(entry.parent().unwrap_or(entry), &bytes) else {
            return Ok(None);
        };
        match std::fs::canonicalize(&raw) {
            Ok(dir) if dir.is_dir() => dir,
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(entry_io(&raw, error)),
        }
    } else {
        return Ok(None);
    };
    let common_dir = resolve_commondir(&git_dir)?;
    Ok(Some(NestedGitDirs {
        git_dir,
        common_dir,
    }))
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
