//! The typed reasons a pin or an arm could not be established.

use std::io;
use std::path::{Path, PathBuf};

use super::ask::{DataQuestion, EngineQuestion, Unanswered};
use super::route::{entry_io, CanonicalPath};
use crate::hands::snapshot::SnapshotError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArmRefusal {
    #[error("git question {question} at '{}': {cause}", .repository.as_path().display())]
    Question {
        repository: CanonicalPath,
        question: EngineQuestion,
        cause: Unanswered,
        diagnostic: Option<String>,
    },
    #[error("git direction cannot be pinned with {}={}", .variable.name(), .value.to_string_lossy())]
    Environment {
        variable: super::env::RefusedVariable,
        value: std::ffi::OsString,
    },
    #[error("nested .git entry names no git directory with HEAD at '{}'", .path.as_path().display())]
    InvalidNestedEntry { path: CanonicalPath },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EntryCause {
    #[error("Git resolved a directory other than the enclosing checkout's")]
    DirectoryMismatch,
    #[error("Git discovery escaped its checkout boundary")]
    WorktreeMismatch,
    #[error("cannot classify .git entry: {detail}")]
    Classify {
        kind: io::ErrorKind,
        errno: Option<i32>,
        detail: String,
    },
    #[error("'.git' entry is neither a directory nor a regular gitfile")]
    WrongKind,
    #[error("malformed or unreadable .git gitfile")]
    MalformedGitfile,
    #[error("gitfile target is not a directory")]
    TargetNotDirectory,
    #[error("pinned git directory is not a directory")]
    PinNotDirectory,
    #[error("workspace snapshot root {} is not a directory", .0.display())]
    SnapshotDirectory(PathBuf),
    #[error("workspace snapshot entry {} ceased to be a regular file before read", .0.display())]
    SnapshotRegularFile(PathBuf),
}

/// Why an engine Git invocation was refused before running.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GitPinError {
    #[error("primary git directory carries a commondir file at '{}'", .path.as_path().display())]
    PrimaryCommonDir { path: CanonicalPath },
    #[error("read-only guard refused because extensions.worktreeConfig is enabled at {}", .path.as_path().display())]
    WorktreeConfigEnabled { path: CanonicalPath },
    #[error("git repository pin refused at '{}': {cause}", .path.as_path().display())]
    UnresolvableEntry {
        path: CanonicalPath,
        cause: EntryCause,
    },
    #[error(transparent)]
    Arm(#[from] ArmRefusal),
    #[error("git close question {question} at '{}': {cause}", .repository.as_path().display())]
    CloseQuestion {
        repository: CanonicalPath,
        question: DataQuestion,
        cause: Unanswered,
        diagnostic: Option<String>,
    },
    #[error("git repository pin I/O failure at '{}': {detail}", .path.as_path().display())]
    Io {
        path: CanonicalPath,
        kind: io::ErrorKind,
        errno: Option<i32>,
        detail: String,
    },
    #[error("checkout git entry changed since it was pinned at '{}'", .path.display())]
    EntryChanged { path: PathBuf },
    #[error("git direction entry changed since it was pinned at '{}'", .path.display())]
    DirectionChanged { path: PathBuf },
    #[error("a nearer .git entry appeared since the checkout was pinned at '{}'", .path.display())]
    NearerGit { path: PathBuf },
    #[error("git direction manifest at '{}' exceeds {} entries", .path.display(), .limit)]
    DirectionManifestTooLarge { path: PathBuf, limit: usize },
    #[error("git direction entry at '{}' exceeds {} bytes", .path.display(), .limit)]
    DirectionEntryTooLarge { path: PathBuf, limit: usize },
    #[error("git direction manifest at '{}' exceeds {} bytes", .path.display(), .limit)]
    DirectionManifestBytesTooLarge { path: PathBuf, limit: usize },
}

impl GitPinError {
    pub(super) fn entry(path: &Path, cause: EntryCause) -> Self {
        match CanonicalPath::of(path) {
            Ok(path) => Self::UnresolvableEntry { path, cause },
            Err(failure) => failure,
        }
    }
}

impl From<SnapshotError> for GitPinError {
    fn from(error: SnapshotError) -> Self {
        match error {
            SnapshotError::Pin(error) => error,
            SnapshotError::Io { path, source } => entry_io(&path, source),
            SnapshotError::WorktreeConfigEnabled { path } => match CanonicalPath::of(&path) {
                Ok(path) => Self::WorktreeConfigEnabled { path },
                Err(failure) => failure,
            },
            SnapshotError::NotADirectory { path } => {
                Self::entry(&path, EntryCause::SnapshotDirectory(path.clone()))
            }
            SnapshotError::NotRegularFile { path } => {
                Self::entry(&path, EntryCause::SnapshotRegularFile(path.clone()))
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/refusal.rs"]
mod tests;
