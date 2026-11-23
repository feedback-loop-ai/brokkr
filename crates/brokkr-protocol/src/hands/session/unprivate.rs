//! What the private-directory walk refuses in what it finds (#1091 ar3),
//! split from `session.rs` so that file stays within its ceiling (decision
//! 0071 ruling 4): the typed refusal, and the observation of a directory
//! that already stood before anything is set on it.

use std::path::{Path, PathBuf};

use rustix::fs::Stat;
use thiserror::Error;

use super::{Existing, Part, Set};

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
    /// What the walk opened where it had just made a directory is not the
    /// one it made: mkdir(2) at 0700 leaves no bit for group or other,
    /// whatever the umask (#1091 ar4).
    #[error(
        "hands private directory '{}' is not the directory just made there: its mode is \
         {mode:o}, where the make leaves no bit for group or other; it is left as it was found",
        path.display()
    )]
    Unmade { path: PathBuf, mode: u32 },
    /// The directory made and checked is no longer owner-only at the last
    /// look before it is handed to a seat (#1091 ar4).
    #[error(
        "hands private directory '{}' is mode {mode:o} at the last look before its use, not 700",
        path.display()
    )]
    Widened { path: PathBuf, mode: u32 },
    /// Off Linux, a directory whose owner's read a umask masked cannot be
    /// opened, so the walk cannot set its mode through a descriptor, and
    /// it sets none by name (#1091 ar7, B4).
    #[cfg(not(target_os = "linux"))]
    #[error(
        "hands private directory '{}' is mode {mode:o}, which this host cannot open to set \
         through its descriptor; it is left as it was found",
        path.display()
    )]
    Unopened { path: PathBuf, mode: u32 },
}

/// The directory `stat` observes, at `at`, as a seat may be handed it:
/// owned by the engine's uid ([`Unprivate::Foreign`]) and exactly 0700
/// ([`Unprivate::Widened`]), judged against those values (#1091 ar4).
pub(super) fn owner_only(stat: &Stat, at: &Path) -> std::io::Result<()> {
    owned_only(stat, at).map_err(std::io::Error::other)
}

/// [`owner_only`]'s judgement, its refusal typed: what a reap admits a
/// run state's seat scratch roots by (#1091 ar11, R2).
pub(super) fn owned_only(stat: &Stat, at: &Path) -> Result<(), Unprivate> {
    let (owner, engine, path) = (stat.st_uid, engine_uid(), at.to_path_buf());
    let mode = mode(stat);
    let refused = match mode {
        _ if owner != engine => Unprivate::Foreign {
            path,
            owner,
            engine,
        },
        0o700 => return Ok(()),
        _ => Unprivate::Widened { path, mode },
    };
    Err(refused)
}

/// What the walk sets on the directory it entered at `at`, observed as
/// `stat` before anything is set on it: one that already stood is judged
/// ([`stood`]). One it made `fresh` is set to 0700, once its open is shown
/// to be what the make left (#1091 ar4): owned by the engine's uid
/// ([`Unprivate::Foreign`]) and holding no bit beyond the owner's
/// ([`Unprivate::Unmade`]), for whoever may write its parent could have
/// put another in its place between the make and the open. The one bit
/// beyond the owner's a fresh directory may carry is the setgid bit Linux
/// gives one made beneath a setgid parent (2700): the kernel's, not a
/// widening, and the 0700 set through the descriptor clears it before
/// anything is judged again (#1091 ar7, B5).
pub(super) fn judged(
    stat: &Stat,
    at: &Path,
    (fresh, part): (bool, Part),
) -> std::io::Result<Option<Set>> {
    if !fresh {
        return stood(stat, at, part);
    }
    let (owner, engine, path) = (stat.st_uid, engine_uid(), at.to_path_buf());
    let from = mode(stat);
    let refused = match from & !0o700 & !INHERITED {
        _ if owner != engine => Unprivate::Foreign {
            path,
            owner,
            engine,
        },
        0 => return Ok(Some(Set { from, to: 0o700 })),
        _ => Unprivate::Unmade { path, mode: from },
    };
    Err(std::io::Error::other(refused))
}

/// The setgid bit a directory made beneath a setgid parent inherits.
const INHERITED: u32 = 0o2000;

/// A directory the walk found standing at `at`, observed before anything
/// is set on it: one another user owns refuses ([`Unprivate::Foreign`]),
/// and so does a parent group or other may write
/// ([`Unprivate::Writable`]), for another user could replace what the
/// walk makes below it. Either is left as it was found. What is set on
/// one that passes: 0700 on a leaf the box narrows; the anchor's own mode
/// less group and other write on an anchor that had them (#1091 ar4);
/// nothing on any other.
pub(super) fn stood(stat: &Stat, at: &Path, part: Part) -> std::io::Result<Option<Set>> {
    stood_as(stat, at, part).map_err(std::io::Error::other)
}

/// [`stood`]'s judgement, its refusal typed: what a reap admits a run
/// state by (#1091 ar11, R2).
pub(super) fn stood_as(stat: &Stat, at: &Path, part: Part) -> Result<Option<Set>, Unprivate> {
    let (owner, engine, path) = (stat.st_uid, engine_uid(), at.to_path_buf());
    let from = mode(stat);
    let writable = from & 0o022 != 0;
    let refused = match part {
        _ if owner != engine => Unprivate::Foreign {
            path,
            owner,
            engine,
        },
        Part::Parent if writable => Unprivate::Writable { path, mode: from },
        Part::Anchor if writable => {
            let to = from & !0o022;
            return Ok(Some(Set { from, to }));
        }
        Part::Leaf(Existing::Narrow) => return Ok(Some(Set { from, to: 0o700 })),
        Part::Anchor | Part::Parent | Part::Leaf(Existing::Keep) => return Ok(None),
    };
    Err(refused)
}

/// A directory's permission bits, as one width on every host: rustix
/// aliases `Stat` to `libc::stat`, whose `st_mode` is a `u16` on Apple
/// targets and a `u32` on Linux (#1091 ar4, decision 0063).
pub(super) fn mode(stat: &Stat) -> u32 {
    widened(stat.st_mode) & 0o7777
}

/// `bits` as a `u32`, `u32::from` whichever width the host's `st_mode`
/// has: a generic, so Linux's `u32` to `u32` is no useless conversion.
fn widened(bits: impl Into<u32>) -> u32 {
    bits.into()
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
pub(super) fn engine_uid() -> u32 {
    #[cfg(test)]
    if let Some(uid) = ENGINE_UID.get() {
        return uid;
    }
    rustix::process::geteuid().as_raw()
}
