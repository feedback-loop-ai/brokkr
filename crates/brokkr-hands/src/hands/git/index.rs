//! One index precondition and the ordered data pair (design DD14).

use std::path::{Path, PathBuf};

use super::ask::{self, DataAnswers, Region, Stage};
use super::route::{
    destination, entry_io, gitfile_target, read_small_file, read_small_line, CanonicalPath,
    NextStepFile,
};
use super::{GitPinError, GitPinTrust, GitPins};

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

pub(super) fn inspect_index(git_dir: &Path) -> Result<(), GitPinError> {
    let index = git_dir.join("index");
    match std::fs::symlink_metadata(&index) {
        Ok(meta) if meta.file_type().is_file() => Ok(()),
        Ok(_) => Err(GitPinError::NonRegularIndex {
            path: CanonicalPath::of(&index)?,
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(entry_io(&index, error)),
    }
}

pub(super) fn query(
    top: &Path,
    git_dir: &Path,
    common_dir: &Path,
    trust: GitPinTrust,
    git: &super::GitEnvironment,
    stage: Stage,
) -> Result<DataAnswers, GitPinError> {
    inspect_index(git_dir)?;
    let pins = GitPins::from_dirs(top, Some(top), git_dir, common_dir);
    ask::data(
        &Region {
            git,
            pins: &pins,
            trust: match trust {
                GitPinTrust::Namespace => GitPinTrust::Namespace,
                GitPinTrust::VerifySnapshot => GitPinTrust::VerifySnapshot,
                GitPinTrust::Container => GitPinTrust::Container,
            },
        },
        stage,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_index_surfaces_non_not_found_io_error() {
        let dir = tempfile::tempdir().unwrap();
        let regular = dir.path().join("not-a-dir");
        std::fs::write(&regular, "x").unwrap();
        assert!(matches!(
            inspect_index(&regular),
            Err(GitPinError::Io { .. })
        ));
    }
}
