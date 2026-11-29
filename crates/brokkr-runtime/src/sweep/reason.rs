//! The typed reasons a sweep preserves until it renders a kept tree.

use super::{hands, Kept};

/// Why a tree was kept, in the closed vocabulary the report prints. The
/// words never claim more than the journal shows: no reason says a process
/// may still hold the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeptReason {
    /// The attempt's terminal event is `effect/indeterminate`.
    Indeterminate,
    /// The attempt's terminal event is `effect/failed`.
    Failed,
    /// The terminal event is caused by the `operator/accepted` of a stop
    /// command: `close_riding_attempt` writes one, and so does a resumed
    /// engine's `ended_restarted` terminal while that acceptance is the
    /// tip.
    Concluded,
    EffectOpen,
    NoEventNamesAttempt,
    NoTerminalEvent,
    RunCannotBeRead,
    RunDoesNotFold,
    /// An `operator/commanded` annotation after the terminal event, which
    /// the fold admits unread, whose command id or word does not read.
    OperatorPayloadUnread,
    Tmpdir(TmpdirReason),
    /// The row's path is not the engine's shape (R5).
    Shape(ShapeReason),
    /// A reason the pass's own reading gives, grouped so neither `Display`
    /// reaches ruling 4's ceiling.
    Held(HeldReason),
    /// The hands reaper kept the tree with this cause.
    Hands(hands::ReapCause),
    /// The tree stands at an old layout position in a worktree, which the
    /// engine never counts or removes (#1091 ar15, H1).
    Legacy(LegacyReason),
}

/// A temporary directory has to be absolute and nameable in the journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TmpdirReason {
    Relative,
    NotUtf8,
}

impl std::fmt::Display for TmpdirReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            TmpdirReason::Relative => "its TMPDIR is not an absolute path",
            TmpdirReason::NotUtf8 => "its TMPDIR is not UTF-8",
        })
    }
}

/// What the sweep saw at an old layout position (#1091 ar15, H1), its own
/// closed set: a seat_trees row naming a root there, a tree standing
/// there, a link on its chain, or a component it could not observe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyReason {
    Row,
    Standing,
    Linked,
    Unread(rustix::io::Errno),
}

impl LegacyReason {
    /// The kept line of one tree the listing found.
    pub(super) fn kept(found: hands::Legacy) -> Kept {
        let (path, reason) = match found {
            hands::Legacy::Standing(path) => (path, LegacyReason::Standing),
            hands::Legacy::Linked(path) => (path, LegacyReason::Linked),
            hands::Legacy::Unread(path, errno) => (path, LegacyReason::Unread(errno)),
        };
        Kept {
            path,
            reason: KeptReason::Legacy(reason),
        }
    }
}

impl std::fmt::Display for LegacyReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words = match self {
            LegacyReason::Row => {
                "its root is at an old layout position in the worktree, which the engine never \
                 counts or removes: remove it by hand"
            }
            LegacyReason::Standing => {
                "a tree at an old layout position in the worktree, which the engine never counts \
                 or removes: remove it by hand"
            }
            LegacyReason::Linked => {
                "a link on the chain of an old layout position, so nothing through it is read"
            }
            LegacyReason::Unread(errno) => {
                let cause = std::io::Error::from_raw_os_error(errno.raw_os_error());
                return write!(
                    f,
                    "an old layout position that could not be observed: {cause}"
                );
            }
        };
        f.write_str(words)
    }
}

/// The reasons the pass's own reading holds a row for, its own closed set:
/// a late event, a run that has not ended, a tree that went before the
/// walk, or a record refusal that stopped the pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldReason {
    RunNotEnded,
    LateEvent,
    Vanished,
    NotReached,
}

/// The path-shape reasons, their own closed set: `KeptReason::fmt` groups
/// them so neither reading reaches ruling 4's ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShapeReason {
    AnotherRoot,
    RootNotAbsolute,
    AttemptNotEngineUuid,
    RootNotCanonical,
    RootGone,
    RootUnreadable,
    TreeIsLink,
    TreeNotDirectory,
    TreeUnreadable,
    ForeignFilesystem,
}

impl std::fmt::Display for KeptReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words = match self {
            KeptReason::Indeterminate => "its attempt ended indeterminate",
            KeptReason::Failed => "its attempt ended failed",
            KeptReason::Concluded => "its attempt was closed under an accepted stop",
            KeptReason::EffectOpen => "its effect is still open",
            KeptReason::NoEventNamesAttempt => "no event names its attempt",
            KeptReason::NoTerminalEvent => "no terminal event names its attempt",
            KeptReason::RunCannotBeRead => "its run cannot be read",
            KeptReason::RunDoesNotFold => "its run does not fold",
            KeptReason::OperatorPayloadUnread => "an operator command after its end does not read",
            KeptReason::Tmpdir(reason) => return reason.fmt(f),
            KeptReason::Shape(reason) => return reason.fmt(f),
            KeptReason::Held(reason) => return reason.fmt(f),
            KeptReason::Legacy(reason) => return reason.fmt(f),
            KeptReason::Hands(reason) => return reason.fmt(f),
        };
        f.write_str(words)
    }
}

impl std::fmt::Display for HeldReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words = match self {
            HeldReason::RunNotEnded => "its run has not ended",
            HeldReason::LateEvent => "a late event names its attempt",
            HeldReason::Vanished => "its tree went before the walk",
            HeldReason::NotReached => "not reached: a record was refused",
        };
        f.write_str(words)
    }
}

impl std::fmt::Display for ShapeReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words = match self {
            ShapeReason::AnotherRoot => "another row of its run names a different root",
            ShapeReason::RootNotAbsolute => "its root is not an absolute path ending in 'scratch'",
            ShapeReason::AttemptNotEngineUuid => "its attempt id is not the one the engine mints",
            ShapeReason::RootNotCanonical => "its root is not its own canonical path",
            ShapeReason::RootGone => "its root is gone",
            ShapeReason::RootUnreadable => "its root cannot be read",
            ShapeReason::TreeIsLink => "its tree is a link, not a directory",
            ShapeReason::TreeNotDirectory => "its tree is not a directory",
            ShapeReason::TreeUnreadable => "its tree cannot be read",
            ShapeReason::ForeignFilesystem => "its tree is on another filesystem than its root",
        };
        f.write_str(words)
    }
}
