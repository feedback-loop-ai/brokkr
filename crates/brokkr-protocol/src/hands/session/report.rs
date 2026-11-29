//! Reports and typed causes produced by the hands session reaper and dry-run
//! listing: split from `session.rs` to stay within the 800-line file ceiling
//! (decision 0071 ruling 4).

use std::fmt;
use std::path::{Path, PathBuf};

use rustix::io::Errno;
use thiserror::Error;

use super::{admitted, said, LOCK};
use crate::tree::{Counted, TreeError};

/// Why a reaped tree was removed, as the start prints it.
const REAPED_BECAUSE: &str = "its owner is dead and holds no lock";

/// What one reaping did: the trees it removed, and the trees it kept for
/// want of an answer from their locks or because their removal failed.
/// Displayed one line per tree, for the start to print on stderr; nothing
/// is journaled.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reaped {
    pub(super) removed: Vec<(PathBuf, u64)>,
    pub(super) kept: Vec<(PathBuf, Kept)>,
}

impl Reaped {
    /// The trees this reaping removed, each with the bytes it freed.
    pub fn removed(&self) -> impl Iterator<Item = (&Path, u64)> {
        self.removed
            .iter()
            .map(|(tree, bytes)| (tree.as_path(), *bytes))
    }

    /// The trees this reaping kept, each with the reason it was kept.
    pub fn kept(&self) -> impl Iterator<Item = (&Path, String)> {
        kept_words(&self.kept)
    }

    /// The reaping said on lines, one per tree, each tree's path through
    /// `safe` before the lines are joined: the one derivation of the
    /// line. `Display` paints it with the identity, and the start's
    /// renderer passes the safe one, so a newline inside a tree's path is
    /// stripped with its control and directional bytes and only the
    /// renderer's own separators remain (#468).
    pub fn lines_with(&self, safe: fn(&str) -> String) -> String {
        let mut said = String::new();
        for (tree, _) in &self.removed {
            let tree = safe(&tree.display().to_string());
            said.push_str(&format!("hands: reaped {tree}: {REAPED_BECAUSE}\n"));
        }
        for (tree, why) in &self.kept {
            let tree = safe(&tree.display().to_string());
            said.push_str(&format!("hands: kept {tree}: {why}\n"));
        }
        said
    }
}

impl fmt::Display for Reaped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.lines_with(|tree| tree.to_owned()))
    }
}

/// One tree a listing read: the tree, and what a removal would free. A
/// `Some` count whose `unreadable` names a path is a lower bound; `None`
/// names a tree gone before the count; an `Err` is the walk's refusal.
/// Nothing is dropped.
#[derive(Debug, PartialEq, Eq)]
pub struct Listed {
    pub tree: PathBuf,
    pub count: Result<Option<Counted>, TreeError>,
}

impl Listed {
    /// The listing's line, every named path through `safe` before it is
    /// joined: a seat can write a control byte into a directory's name
    /// inside a dead tree.
    pub fn line_with(&self, safe: fn(&str) -> String) -> String {
        let tree = safe(&self.tree.display().to_string());
        match &self.count {
            Ok(Some(counted)) => match &counted.unreadable {
                Some(path) => format!(
                    "hands: listed {tree}: at least {} bytes; it cannot read {}\n",
                    counted.bytes,
                    safe(&path.display().to_string())
                ),
                None => format!("hands: listed {tree}: {} bytes\n", counted.bytes),
            },
            Ok(None) => format!("hands: listed {tree}: it was gone before the count\n"),
            Err(error) => format!(
                "hands: listed {tree}: the count failed: {}\n",
                error.cause()
            ),
        }
    }
}

/// What a listing read under one temporary directory: the trees the
/// reaping would remove, and the trees it would keep with the reason it
/// would give, both read by the reaping's own candidates and probe.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub reapable: Vec<Listed>,
    pub(super) kept: Vec<(PathBuf, Kept)>,
}

impl Listing {
    /// The trees the reaping would keep, each with the words its kept line
    /// gives.
    pub fn kept(&self) -> impl Iterator<Item = (&Path, String)> {
        kept_words(&self.kept)
    }
}

/// Each kept tree with its reason in the reaper's words: one home for the
/// reaping's and the listing's kept half.
fn kept_words(kept: &[(PathBuf, Kept)]) -> impl Iterator<Item = (&Path, String)> {
    kept.iter()
        .map(|(tree, why)| (tree.as_path(), why.to_string()))
}

/// Why a dead owner's tree was kept.
#[derive(Debug, Error, PartialEq, Eq)]
pub(super) enum Kept {
    #[error("its lock cannot be probed: {0}")]
    Unprobed(Unprobed),
    /// Its lock is a mode its owner cannot read, as a server before #1091
    /// ar4 made it under a umask that masked the owner's read: refused in
    /// its own words, never read as an answer (#1091 ar4).
    #[error(
        "its lock {LOCK} is mode {0:03o}, which no reaper can open to probe: a server made it \
         under a umask that masked its owner's read; remove the tree once its server is gone"
    )]
    Unreadable(u32),
    #[error("it cannot be removed: {0}")]
    Unremovable(Unremovable),
    /// What stood at its name by its removal was not the tree its probe
    /// identified: left as it stands (#1091 ar10, P3).
    #[error("it was replaced after its probe, and it is left as it stands")]
    Replaced,
    /// It could not be opened to be probed, for want of a descriptor or
    /// anything else but its being gone: kept and said, never dropped
    /// (#1091 ar11, R3).
    #[error("it cannot be opened to be probed: {}", said(*.0))]
    Unopened(Errno),
    /// The session root's chain is not one the engine would place a
    /// session below: nothing in it is touched (#1091 ar11, R2).
    #[error("its run state is not admitted, so nothing in it is reaped: {0}")]
    Unadmitted(admitted::Unadmitted),
    /// The engine's temporary directory is not one the reap admits, by the
    /// descriptors it holds: nothing in it is touched (#1091 ar12, H3).
    #[error("the temporary directory is not admitted, so nothing in it is reaped: {0}")]
    Untrusted(admitted::Unadmitted),
    /// The admitted session root could not be reopened to be listed, or
    /// listed, or one of its entries read, for want of a descriptor or
    /// anything else: nothing in it is reaped, and that is said, never
    /// read as an empty root (#1091 ar12, M2).
    #[error("it cannot be listed: {}", said(*.0))]
    Unlisted(Errno),
}

/// The error a tree's removal met, as the walk names it: the cause alone.
/// The kept line already names the tree through `safe`, so the reason never
/// carries a second path, which a seat could have written inside the dead
/// tree with a control byte in it.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("{}", .0.cause())]
pub(super) struct Unremovable(pub(super) TreeError);

/// Why the reaper could not tell whether a tree's lock is held.
#[derive(Debug, Error, PartialEq, Eq)]
pub(super) enum Unprobed {
    #[error("it holds no lock file; trees from before #415 are no longer reaped (0.13.0)")]
    NoLock,
    #[error("{LOCK} is not a regular file")]
    NotRegular,
    #[error("reading {LOCK}: {}", said(*.0))]
    Stat(Errno),
    #[error("opening {LOCK}: {}", said(*.0))]
    Open(Errno),
    #[error("locking {LOCK}: {}", said(*.0))]
    Lock(Errno),
}

/// What the tree's lock answered.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Probe {
    Free,
    Held,
    Unprobed(Unprobed),
    /// The lock's mode, which its owner cannot read (#1091 ar4).
    Unreadable(u32),
}
