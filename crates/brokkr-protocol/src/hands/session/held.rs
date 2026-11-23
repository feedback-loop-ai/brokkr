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

use super::walk::Made;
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

    /// The tree published as `name` in its held parent (#1091 ar10, P3):
    /// its staging name, at `staged`, held to the tree before the rename,
    /// the rename made relative to the held parent, and the published
    /// name, at `dir`, held to the tree after it. Either replaced refuses
    /// ([`Unprivate::Changed`]), and the session's end leaves the
    /// replacement as it stands: no session is published whose tree does
    /// not stand at its name.
    pub(super) fn publish(
        &mut self,
        name: &str,
        (staged, dir): (&Path, &Path),
    ) -> std::io::Result<()> {
        #[cfg(test)]
        if let Some(step) = PUBLISHING.with_borrow_mut(Option::take) {
            step(staged);
        }
        self.named(staged)?;
        #[cfg(test)]
        if let Some(step) = RENAMING.with_borrow_mut(Option::take) {
            step(staged);
        }
        rustix::fs::renameat(&self.parent, &self.name, &self.parent, name).map_err(said)?;
        self.name = OsString::from(name);
        self.named(dir)
    }

    /// Whether the tree's name, in the held parent and without following
    /// it, is still the tree, by device and inode, `path` that name for
    /// the words ([`Unprivate::Changed`]).
    fn named(&self, path: &Path) -> std::io::Result<()> {
        let named = rustix::fs::statat(&self.parent, &self.name, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(said)?;
        if tree::identity_of(&named) != self.object {
            let path = path.to_path_buf();
            return Err(std::io::Error::other(Unprivate::Changed { path }));
        }
        Ok(())
    }

    /// The tree as the anchor a box call is made in, at `path`, its
    /// published name: only while that name, in the held parent and
    /// without following it, is still the tree, by device and inode
    /// ([`Unprivate::Changed`]). The anchor is the held descriptor, never
    /// a new open of the name.
    pub(super) fn anchor(&self, path: &Path) -> std::io::Result<Anchor> {
        self.named(path)?;
        Ok(Anchor::held(self.tree.try_clone()?, path.to_path_buf()))
    }

    /// Remove the staging tree a refused make left, `path` its name for
    /// the words, only while its name is still the tree held ([`unstage`]).
    pub(super) fn unstage(&self, path: &Path) {
        unstage(&self.parent, &self.name, path, Made::Opened(self.object));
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

/// A test's step handed a path.
#[cfg(test)]
type Step = Box<dyn FnOnce(&Path)>;

#[cfg(test)]
thread_local! {
    /// A test's step before a refused make's staging tree is removed,
    /// handed its path: the window where a removal by name would reach
    /// whatever was put there since (#1091 ar10, P3).
    pub(in crate::hands) static UNSTAGING: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
    /// A test's step before a tree's publication checks its staging name.
    pub(in crate::hands) static PUBLISHING: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
    /// A test's step between that check and the rename.
    pub(in crate::hands) static RENAMING: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
}

/// Remove the staging tree `name` a refused make left in the held
/// directory `parent`, `path` its name for the words, only while it is the
/// directory the make opened there (#1091 ar10, P3): checked by device and
/// inode relative to the held parent, then removed there, while empty with
/// no new descriptor (so a make refused for want of one, `EMFILE`, still
/// leaves nothing), and otherwise by the held removal, which checks it
/// again. A replacement, or an entry the make never opened, is left as it
/// stands and said on stderr, the one place a refused make reaches the
/// operator; a name the make never took is nothing of its own to remove.
pub(super) fn unstage(parent: impl AsFd, name: &OsStr, path: &Path, made: Made) {
    let left = |left: Unheld| eprintln!("{left}");
    let path_buf = || path.to_path_buf();
    let made = match made {
        Made::Nothing => return,
        Made::Unopened => return left(Unheld::Unidentified { path: path_buf() }),
        Made::Opened(made) => made,
    };
    #[cfg(test)]
    if let Some(step) = UNSTAGING.with_borrow_mut(Option::take) {
        step(path);
    }
    match rustix::fs::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(found) if tree::identity_of(&found) == made => {
            if rustix::fs::unlinkat(&parent, name, AtFlags::REMOVEDIR).is_err() {
                said_unless_removed(tree::remove_held(&parent, name, path, made));
            }
        }
        Ok(_) => left(Unheld::Replaced { path: path_buf() }),
        Err(_) => {}
    }
}

/// How a reaping opens a tree `name` in its held session root.
pub(super) type Open = fn(BorrowedFd<'_>, &OsStr) -> Result<OwnedFd, rustix::io::Errno>;

/// The tree `name` in the held root `root`, opened as a directory without
/// following a link, and nothing changed: how the listing opens a tree.
pub(super) fn opened(root: BorrowedFd<'_>, name: &OsStr) -> Result<OwnedFd, rustix::io::Errno> {
    let flags = super::DESCEND | rustix::fs::OFlags::NOFOLLOW;
    rustix::fs::openat(root, name, flags, rustix::fs::Mode::empty())
}

/// How the reap opens a tree. Linux's `O_PATH` needs no bit, so a root its
/// owner can search but not read opens as it stands ([`opened`]), and is
/// unsealed through that descriptor before its removal.
#[cfg(target_os = "linux")]
pub(super) const UNSEALING: Open = opened;

/// Elsewhere the open reads, so the reap opens a root its owner can search
/// but not read only after unsealing it ([`unsealed`], #1091 ar11, R3).
#[cfg(not(target_os = "linux"))]
pub(super) const UNSEALING: Open = unsealed;

/// The tree `name` in the held root `root`, opened as [`opened`] opens it,
/// after it is unsealed where that open is refused for want of read
/// ([`unsealed_by`]). Unmeasured here: the Apple targets are not built on
/// this host.
#[cfg(not(target_os = "linux"))]
fn unsealed(root: BorrowedFd<'_>, name: &OsStr) -> Result<OwnedFd, rustix::io::Errno> {
    unsealed_by(opened, root, name)
}

/// The tree `name` in the held root `root`, opened by `open`; where that
/// open is refused for want of read, the tree is unsealed and opened again,
/// but only once its liveness is known (#1091 ar12, M3): its owner's pid
/// reads dead and its lock, reached through the tree by search alone, is
/// free ([`removable_unread`]). Only then is it set to 0700 by name in the
/// held root, without following a link at it ([`tree::set_dir_mode`]), the
/// macOS slice's by-name step (#1091 ar8, T2). A live owner's tree, one
/// whose lock is held, missing or cannot be probed, keeps its mode, a
/// search-only one included, and its refused open is the reap's to say.
#[cfg(any(test, not(target_os = "linux")))]
pub(super) fn unsealed_by(
    open: Open,
    root: BorrowedFd<'_>,
    name: &OsStr,
) -> Result<OwnedFd, rustix::io::Errno> {
    match open(root, name) {
        Err(rustix::io::Errno::ACCESS) if removable_unread(root, name) => {
            tree::set_dir_mode(root, name)?;
            open(root, name)
        }
        found => found,
    }
}

/// Whether the tree `name` in the held root `root`, which cannot be read,
/// is one the reap would remove, learned without changing it: its owner's
/// pid, from its name, reads dead, and its lock, opened through the tree's
/// name by search alone and not through a link at its own, is free.
#[cfg(any(test, not(target_os = "linux")))]
fn removable_unread(root: BorrowedFd<'_>, name: &OsStr) -> bool {
    use rustix::fs::OFlags;
    let pid = name.to_str().and_then(super::owner_pid);
    if pid.is_none_or(super::alive) {
        return false;
    }
    let lock = Path::new(name).join(super::LOCK);
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let opened = rustix::fs::openat(root, &lock, flags, rustix::fs::Mode::empty());
    opened.is_ok_and(|lock| super::lock_is_free(lock.as_fd(), super::flock).is_ok())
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
