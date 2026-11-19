//! The directory a private-directory walk starts from (#1091 ar4): opened
//! once, without following a link, and checked as every component below it
//! is, before anything is made in it.

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, Mode};
use thiserror::Error;

use super::{made_set, said, Part, Set, Unprivate, DESCEND};

/// The anchor of [`super::private_dir`]'s walk, opened and checked: owned
/// by the engine's effective uid and writable by neither group nor other.
/// Only [`Anchor::open`] makes one.
#[derive(Debug)]
pub struct Anchor {
    fd: OwnedFd,
    path: PathBuf,
    narrowed: Option<Narrowed>,
}

/// An anchor that stood writable by group or other, which the walk
/// narrowed through its descriptor by removing only those bits: under
/// Ubuntu's default umask, 002, a run's state is commonly 0775, and
/// refusing it would stop every unboxed dispatch there (#1091 ar4).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(
    "hands: anchor '{}' stood writable by others than its owner (mode {from:o}); its group and \
     other write were removed, leaving {to:o}",
    path.display()
)]
pub struct Narrowed {
    pub path: PathBuf,
    pub from: u32,
    pub to: u32,
}

impl Anchor {
    /// The directory `path` opened as a walk's anchor. What stands above
    /// it is its caller's, trusted as named, and made if absent. The
    /// anchor itself is the walk's first component: made at 0700 where it
    /// is absent, whatever the umask; opened without following a link;
    /// and, where it stood, owned by the engine's uid or refused
    /// ([`Unprivate::Foreign`]), and narrowed where group or other may
    /// write it ([`Anchor::narrowed`]).
    pub fn open(path: &Path) -> std::io::Result<Anchor> {
        let (Some(above), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("'{}' names no directory to anchor at", path.display()),
            ));
        };
        let above = if above.as_os_str().is_empty() {
            Path::new(".")
        } else {
            above
        };
        std::fs::create_dir_all(above)?;
        let parent = rustix::fs::open(above, DESCEND, Mode::empty()).map_err(said)?;
        let (fd, set) = made_set(parent.as_fd(), name, path, Part::Anchor)?;
        // Only a narrowing removes a group or other write; a fresh anchor,
        // made at 0700 less the umask, had none to remove.
        let narrowed = set
            .filter(|Set { from, .. }| from & 0o022 != 0)
            .map(|Set { from, to }| Narrowed {
                path: path.to_path_buf(),
                from,
                to,
            });
        Ok(Anchor {
            fd,
            path: path.to_path_buf(),
            narrowed,
        })
    }

    /// The anchor as its caller named it.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The narrowing this open made, for its caller to report.
    pub fn narrowed(&self) -> Option<&Narrowed> {
        self.narrowed.as_ref()
    }

    /// Whether the anchor still stands at its name, the engine's and
    /// writable by no one else: the last look before a seat is handed a
    /// path through it ([`super::unchanged`]).
    pub(super) fn standing(&self) -> std::io::Result<()> {
        let held = rustix::fs::fstat(&self.fd).map_err(said)?;
        super::stood(&held, &self.path, Part::Parent)?;
        let named = rustix::fs::statat(rustix::fs::CWD, &self.path, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(said)?;
        if (named.st_dev, named.st_ino) != (held.st_dev, held.st_ino) {
            let path = self.path.clone();
            return Err(std::io::Error::other(Unprivate::Changed { path }));
        }
        Ok(())
    }
}

impl AsFd for Anchor {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}
