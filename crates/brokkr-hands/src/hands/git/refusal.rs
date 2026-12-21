//! The typed reasons a pin or an arm could not be established.

use std::io;
use std::path::{Path, PathBuf};

use super::ask::{DataQuestion, Question, Unanswered};
use super::route::{entry_io, CanonicalPath};
use crate::hands::snapshot::SnapshotError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArmRefusal {
    #[error("git question {question} at '{}': {cause}", .repository.as_path().display())]
    Question {
        repository: CanonicalPath,
        question: Question,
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
    #[error("entry at '{}' may be opened as .git under another name", .path.as_path().display())]
    DotGitAlias { path: CanonicalPath },
    #[error("bare repository shape at '{}'", .path.as_path().display())]
    BareRepository { path: CanonicalPath },
    #[error("nested repository at '{}' names another worktree", .path.as_path().display())]
    NestedWorktree { path: CanonicalPath },
    #[error("worktree '{}' lies inside the checkout", .path.as_path().display())]
    WorktreeInCheckout { path: CanonicalPath },
    #[error("operated linked worktree's main worktree is not named at '{}'", .path.as_path().display())]
    MainWorktreeUnnamed { path: CanonicalPath },
    #[error("main worktree is placed by core.worktree in '{}'", .path.as_path().display())]
    MainWorktreeConfig { path: CanonicalPath },
    #[error("symlink at '{}' names a directory outside the walk's scope", .path.as_path().display())]
    EscapingLink { path: CanonicalPath },
    #[error("Git reported destination '{}' that the manifest does not record", .path.as_path().display())]
    MissingDestination { path: CanonicalPath },
    #[error("route value {} is not supported at {}", .cause, .origin)]
    UnsupportedRoute {
        origin: RouteOrigin,
        cause: RouteCause,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RouteOrigin {
    File(CanonicalPath),
    Command(String),
}

impl std::fmt::Display for RouteOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(path) => write!(f, "'{}'", path.as_path().display()),
            Self::Command(name) => write!(f, "variable {name}"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RouteCause {
    #[error("bare include path")]
    BareInclude,
    #[error("empty include path")]
    EmptyInclude,
    #[error("relative command include path")]
    RelativeCommandInclude,
    #[error("empty hooks path")]
    EmptyHooksPath,
    #[error("optional-prefix path")]
    OptionalPath,
    #[error("relative hooks path read by a repository with no region")]
    RelativeHooksPath,
    #[error("relative template directory")]
    RelativeTemplate,
    #[error("relative include in a template configuration")]
    TemplateRelativeInclude,
    #[error("core.worktree in a template configuration")]
    TemplateWorktree,
    #[error("unsupported path form")]
    UnsupportedForm,
    #[error("template entry {0} names the next step in a new repository")]
    TemplateEntry(TemplateEntry),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::hands) struct RouteRefusal {
    pub(super) origin: RouteOrigin,
    pub(super) cause: RouteCause,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TemplateEntry {
    Symlink,
    Commondir,
    Alternates,
    Modules,
    Worktrees,
}

impl std::fmt::Display for TemplateEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Symlink => "symlink",
            Self::Commondir => "commondir",
            Self::Alternates => "objects/info/alternates",
            Self::Modules => "modules",
            Self::Worktrees => "worktrees",
        })
    }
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
    #[error("git index at '{}' is not a regular file", .path.as_path().display())]
    NonRegularIndex { path: CanonicalPath },
    #[error("git direction manifest at '{}' exceeds {} bytes", .path.display(), .limit)]
    DirectionManifestBytesTooLarge { path: PathBuf, limit: usize },
}

/// The numbered arm refusals 1 to 11 (design DD10): the closed projection
/// shared by evidence, the corpus expectations and the guide table.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum ArmRefusalKind {
    Refusal1,
    Refusal2,
    Refusal3,
    Refusal4,
    Refusal5,
    Refusal6,
    Refusal7,
    Refusal8,
    Refusal9,
    Refusal10,
    Refusal11,
}

impl ArmRefusalKind {
    pub const ALL: [Self; 11] = [
        Self::Refusal1,
        Self::Refusal2,
        Self::Refusal3,
        Self::Refusal4,
        Self::Refusal5,
        Self::Refusal6,
        Self::Refusal7,
        Self::Refusal8,
        Self::Refusal9,
        Self::Refusal10,
        Self::Refusal11,
    ];

    /// The one number mapping; exhaustive over the closed set.
    pub fn number(self) -> u8 {
        match self {
            Self::Refusal1 => 1,
            Self::Refusal2 => 2,
            Self::Refusal3 => 3,
            Self::Refusal4 => 4,
            Self::Refusal5 => 5,
            Self::Refusal6 => 6,
            Self::Refusal7 => 7,
            Self::Refusal8 => 8,
            Self::Refusal9 => 9,
            Self::Refusal10 => 10,
            Self::Refusal11 => 11,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision0164Kind {
    PrimaryCommonDir,
    WorktreeConfigEnabled,
    UnresolvableEntry,
}

impl Decision0164Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::PrimaryCommonDir => "primary-commondir",
            Self::WorktreeConfigEnabled => "worktree-config-enabled",
            Self::UnresolvableEntry => "unresolvable-entry",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefusalKind {
    Numbered(ArmRefusalKind),
    Decision0164(Decision0164Kind),
    Unnumbered,
}

impl ArmRefusal {
    pub fn kind(&self) -> ArmRefusalKind {
        match self {
            Self::InvalidNestedEntry { .. } => ArmRefusalKind::Refusal1,
            Self::DotGitAlias { .. } => ArmRefusalKind::Refusal2,
            Self::BareRepository { .. } => ArmRefusalKind::Refusal3,
            Self::NestedWorktree { .. } => ArmRefusalKind::Refusal4,
            Self::WorktreeInCheckout { .. }
            | Self::MainWorktreeUnnamed { .. }
            | Self::MainWorktreeConfig { .. } => ArmRefusalKind::Refusal5,
            Self::EscapingLink { .. } => ArmRefusalKind::Refusal6,
            Self::Environment { .. } => ArmRefusalKind::Refusal7,
            Self::UnsupportedRoute { .. } => ArmRefusalKind::Refusal8,
            Self::MissingDestination { .. } => ArmRefusalKind::Refusal9,
            Self::Question { .. } => ArmRefusalKind::Refusal10,
        }
    }
}

impl GitPinError {
    /// The closed arm projection (design DD10): close-only changes and I/O
    /// carry no numbered arm refusal.
    pub fn refusal_kind(&self) -> RefusalKind {
        match self {
            Self::Arm(refusal) => RefusalKind::Numbered(refusal.kind()),
            Self::PrimaryCommonDir { .. } => {
                RefusalKind::Decision0164(Decision0164Kind::PrimaryCommonDir)
            }
            Self::WorktreeConfigEnabled { .. } => {
                RefusalKind::Decision0164(Decision0164Kind::WorktreeConfigEnabled)
            }
            Self::UnresolvableEntry { .. } => {
                RefusalKind::Decision0164(Decision0164Kind::UnresolvableEntry)
            }
            Self::NonRegularIndex { .. } => RefusalKind::Numbered(ArmRefusalKind::Refusal10),
            Self::DirectionManifestTooLarge { .. }
            | Self::DirectionEntryTooLarge { .. }
            | Self::DirectionManifestBytesTooLarge { .. } => {
                RefusalKind::Numbered(ArmRefusalKind::Refusal11)
            }
            Self::CloseQuestion { .. }
            | Self::EntryChanged { .. }
            | Self::DirectionChanged { .. }
            | Self::NearerGit { .. }
            | Self::Io { .. } => RefusalKind::Unnumbered,
        }
    }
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
