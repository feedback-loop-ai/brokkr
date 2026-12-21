//! One index precondition and the ordered data pair (design DD14).

use std::path::Path;

use super::ask::{self, DataAnswers, Region, Stage};
use super::route::{entry_io, CanonicalPath};
use super::{GitPinError, GitPinTrust, GitPins};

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
