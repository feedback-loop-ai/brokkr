//! What the private-directory walk refuses in what it finds (#1091 ar3),
//! split from `session.rs` so that file stays within its ceiling (decision
//! 0071 ruling 4): the typed refusal, and the observation of a directory
//! that already stood before anything is set on it.

use std::path::{Path, PathBuf};

use rustix::fs::Stat;
use thiserror::Error;

use super::Part;

/// Why [`super::private_dir`] or [`super::unchanged`] refuses a directory
/// it found, carried inside the `std::io::Error` each returns. Each leaves
/// what it found as it was.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum Unprivate {
    /// Another user owns it: a seat could not write it, and the engine
    /// narrows nothing it does not own.
    #[error(
        "hands private directory '{}' is owned by uid {owner}, not by the engine's uid \
         {engine}; it is left as it was found",
        path.display()
    )]
    Foreign {
        path: PathBuf,
        owner: u32,
        engine: u32,
    },
    /// A parent that already stood is writable by group or other, so
    /// another user could replace what the walk makes below it.
    #[error(
        "hands private directory parent '{}' is writable by others than its owner (mode \
         {mode:o}), so another user could replace what stands below it; it is left as it was \
         found",
        path.display()
    )]
    Writable { path: PathBuf, mode: u32 },
    /// What stands at the path now is not the directory the walk made
    /// and checked there.
    #[error(
        "hands private directory '{}' is not the directory made and checked there: something \
         replaced it",
        path.display()
    )]
    Changed { path: PathBuf },
}

/// A directory the walk found standing at `at`, observed before anything
/// is set on it: one another user owns refuses ([`Unprivate::Foreign`]),
/// and so does a parent group or other may write
/// ([`Unprivate::Writable`]), for another user could replace what the
/// walk makes below it. Either is left as it was found.
pub(super) fn stood(stat: &Stat, at: &Path, part: Part) -> std::io::Result<()> {
    let (owner, engine, path) = (stat.st_uid, engine_uid(), at.to_path_buf());
    let mode = stat.st_mode & 0o7777;
    let refused = if owner != engine {
        Unprivate::Foreign {
            path,
            owner,
            engine,
        }
    } else if matches!(part, Part::Parent) && mode & 0o022 != 0 {
        Unprivate::Writable { path, mode }
    } else {
        return Ok(());
    };
    Err(std::io::Error::other(refused))
}

#[cfg(test)]
thread_local! {
    /// The uid a test has the walk take for the engine's own: the seam
    /// that shows a directory another user owns, which a test without
    /// privilege cannot make.
    pub(in crate::hands) static ENGINE_UID: std::cell::Cell<Option<u32>> =
        const { std::cell::Cell::new(None) };
}

/// The engine's effective uid, which every directory the walk finds
/// standing must be owned by.
fn engine_uid() -> u32 {
    #[cfg(test)]
    if let Some(uid) = ENGINE_UID.get() {
        return uid;
    }
    rustix::process::geteuid().as_raw()
}
