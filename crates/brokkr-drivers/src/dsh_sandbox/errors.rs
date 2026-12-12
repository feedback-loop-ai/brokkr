//! Why the dsh sandbox runner and its launch row refuse (#353): each
//! refusal is a variant, and its `Display` is the text dsh, the seat's
//! stderr and the launch refusal have always carried, byte for byte.
//! Scope, staged-file, store and kept-store refusals are shared from
//! `brokkr-hands` (decision 0138 ruling 7).

use std::fmt;
use std::path::PathBuf;

use thiserror::Error;

use crate::hands::MountOrder;
pub use crate::hands::{KeptStore, ScopeRefusal, StagedRefusal, StoreError};

/// A flag the runner reads off its own argv, before the profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunnerFlag {
    Workspace,
    GitDir,
    CommonDir,
    Bwrap,
    Store,
    Trusted,
}

impl RunnerFlag {
    const ALL: [RunnerFlag; 6] = [
        RunnerFlag::Workspace,
        RunnerFlag::GitDir,
        RunnerFlag::CommonDir,
        RunnerFlag::Bwrap,
        RunnerFlag::Store,
        RunnerFlag::Trusted,
    ];

    /// The flag as the runner's argv spells it.
    pub(super) fn spelling(self) -> &'static str {
        match self {
            RunnerFlag::Workspace => "--workspace",
            RunnerFlag::GitDir => "--git-dir",
            RunnerFlag::CommonDir => "--common-dir",
            RunnerFlag::Bwrap => "--bwrap",
            RunnerFlag::Store => "--store",
            RunnerFlag::Trusted => "--trusted",
        }
    }

    /// The flag one argv token spells, or `None` where the runner's own
    /// flags end and the profile begins.
    pub(super) fn parse(token: &str) -> Option<RunnerFlag> {
        RunnerFlag::ALL
            .into_iter()
            .find(|flag| flag.spelling() == token)
    }
}

impl fmt::Display for RunnerFlag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.spelling())
    }
}

/// Why the runner will not build bubblewrap's argv. dsh reads it behind
/// [`super::RUNNER_FAILURE_SIGNATURE`] as a command that never ran.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RunnerRefusal {
    #[error("dsh sandbox runner: {0} needs a path after it")]
    NeedsPath(RunnerFlag),
    #[error("dsh sandbox runner: {0} given twice")]
    GivenTwice(RunnerFlag),
    #[error("dsh sandbox runner: {0} is required")]
    Required(RunnerFlag),
    #[error(
        "dsh sandbox runner: {flag} {} is not an absolute path; the runner uses the host paths \
         the driver staged and never a `PATH` or working-directory lookup",
        .path.display()
    )]
    NotAbsolute { flag: RunnerFlag, path: PathBuf },
    #[error("dsh sandbox runner: the profile has no `--` before the command")]
    NoSeparator,
    #[error(
        "the dsh sandbox profile does not begin with `--ro-bind / /`; refusing to guess the \
         boundary it stands for"
    )]
    NotRootedReadOnly,
    /// A bubblewrap option the runner does not read, as the profile spelt it.
    #[error(
        "the dsh sandbox profile carries {0}, which this runner does not read; it refuses rather \
         than guess how many arguments follow it, which host path the box could write through \
         it, or what further options it carries"
    )]
    UnreadOption(String),
    /// The profile ends inside this option's arguments.
    #[error("the dsh sandbox profile ends inside {0}'s arguments")]
    Truncated(String),
    #[error("{0}")]
    Scope(ScopeRefusal),
    #[error("{0}")]
    Staged(StagedRefusal),
    /// The mounts the runner would add break the shared builder's order.
    #[error("dsh sandbox runner: {0}")]
    Mounts(MountOrder),
}

/// Why the runner's bubblewrap or its `--patch` row cannot be handed to
/// dsh.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RowRefusal {
    #[error(
        "bubblewrap at {} cannot build the empty-root namespace on this host; the dsh \
         git-metadata runner cannot stand in for it",
        .0.display()
    )]
    Unusable(PathBuf),
    /// A path, as the row would have quoted it, that spans a line.
    #[error("dsh sandbox runner: path {0:?} spans more than one line")]
    Multiline(String),
}

impl From<RowRefusal> for String {
    fn from(refusal: RowRefusal) -> Self {
        refusal.to_string()
    }
}

#[cfg(test)]
mod tests;
