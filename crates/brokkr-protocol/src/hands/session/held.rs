//! A session's tree held by its descriptors from its make through its use
//! and its removal (#1091 ar7, B1): the parent it was made in and the tree
//! itself, opened by the walk, and the tree's device and inode. A box call
//! runs in the tree it holds, never in whatever its published name reaches,
//! and the tree is removed relative to its held parent, only while that name
//! still is the tree. Split from `session.rs` so that file stays within its
//! ceiling (decision 0071 ruling 4).

use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

use rustix::fs::AtFlags;

use super::{said, Anchor, Unprivate};
use crate::tree::{self, Unheld};

/// The tree, by its held parent, its name there, its own descriptor and
/// its device and inode.
#[derive(Debug)]
pub(super) struct Held {
    parent: OwnedFd,
    name: OsString,
    tree: OwnedFd,
    object: (u64, u64),
}

/// What removes the tree once its owner is gone: its parent, its name and
/// its device and inode, with no handle on the tree itself.
#[derive(Debug)]
pub(super) struct Removal {
    parent: OwnedFd,
    name: OsString,
    object: (u64, u64),
}

impl Held {
    /// `tree`, named `name` in `parent`, as the walk opened it.
    pub(super) fn of(parent: &OwnedFd, name: &str, tree: OwnedFd) -> std::io::Result<Held> {
        let object = object(&tree)?;
        Ok(Held {
            parent: parent.try_clone()?,
            name: OsString::from(name),
            tree,
            object,
        })
    }

    /// The tree's own descriptor, for the lock made in it.
    pub(super) fn tree(&self) -> BorrowedFd<'_> {
        self.tree.as_fd()
    }

    /// The tree renamed to `name` in its parent: the same object.
    pub(super) fn renamed(&mut self, name: &str) {
        self.name = OsString::from(name);
    }

    /// The tree as the anchor a box call is made in, at `path`, its
    /// published name: only while that name, in the held parent and
    /// without following it, is still the tree, by device and inode
    /// ([`Unprivate::Changed`]). The anchor is the held descriptor, never
    /// a new open of the name.
    pub(super) fn anchor(&self, path: &Path) -> std::io::Result<Anchor> {
        let named = rustix::fs::statat(&self.parent, &self.name, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(said)?;
        if tree::identity_of(&named) != self.object {
            let path = path.to_path_buf();
            return Err(std::io::Error::other(Unprivate::Changed { path }));
        }
        Ok(Anchor::held(self.tree.try_clone()?, path.to_path_buf()))
    }

    /// What removes the tree, for a thread that outlives this borrow.
    pub(super) fn removal(&self) -> std::io::Result<Removal> {
        Ok(Removal {
            parent: self.parent.try_clone()?,
            name: self.name.clone(),
            object: self.object,
        })
    }

    /// Remove the tree, `path` its name for the words ([`Removal::remove`]).
    pub(super) fn remove(&self, path: &Path) -> Result<Option<u64>, Unheld> {
        tree::remove_held(&self.parent, &self.name, path, self.object)
    }
}

impl Removal {
    /// Remove the tree relative to its held parent, while its name is
    /// still the tree ([`tree::remove_held`]); a replaced one is left, and
    /// said on stderr, the one place a session's end reaches the operator.
    pub(super) fn remove(&self, path: &Path) {
        said_unless_removed(tree::remove_held(
            &self.parent,
            &self.name,
            path,
            self.object,
        ));
    }
}

/// A replaced tree's refusal, said on stderr; any other end of a session's
/// removal is its caller's, as before.
pub(super) fn said_unless_removed(removed: Result<Option<u64>, Unheld>) {
    if let Err(replaced @ Unheld::Replaced { .. }) = removed {
        eprintln!("{replaced}");
    }
}

/// The device and inode of the directory `held` holds, for its removal.
pub(super) fn object(held: impl AsFd) -> std::io::Result<(u64, u64)> {
    Ok(tree::identity_of(&rustix::fs::fstat(held).map_err(said)?))
}

/// Remove `name` in the held directory `parent` while it is the directory
/// `object` names: a box call's scratch, removed in its session's held tree.
pub(super) fn remove_below(
    parent: impl AsFd,
    name: &OsStr,
    path: &Path,
    object: (u64, u64),
) -> Result<Option<u64>, Unheld> {
    tree::remove_held(parent, name, path, object)
}
