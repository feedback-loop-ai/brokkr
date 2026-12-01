//! The directory a private-directory walk starts from (#1091 ar4): opened
//! once, without following a link, and checked as every component below it
//! is, before anything is made in it.

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use rustix::fs::AtFlags;
use thiserror::Error;

use super::{made_set, said, Keyed, Part, RunState, Set, Unanchored, Unprivate};

/// The anchor of [`super::private_dir`]'s walk, opened and checked: owned
/// by the engine's effective uid and writable by neither group nor other.
/// Only [`Anchor::open`] makes one.
#[derive(Debug)]
pub struct Anchor {
    fd: OwnedFd,
    path: PathBuf,
    narrowed: Option<Narrowed>,
    /// How it was reached: as a run state, by the one opener (#1091 ar13,
    /// O1), or as a run state's root under the protected root, by the
    /// protected walk (#1091 ar14, W2). Its last look reaches it the same
    /// way again.
    reached: Option<Reach>,
}

/// How an anchor was reached, which its last look takes again.
#[derive(Debug)]
enum Reach {
    State(RunState),
    Keyed(Keyed),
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
    /// The directory `path` opened as a walk's anchor, as a run state is
    /// entered by the one opener (#1091 ar13, O1: [`RunState::anchor`]):
    /// its chain reached from the root its layout names following no link,
    /// what stands above that root trusted as named, and every name below
    /// it not standing yet made at 0700. The anchor itself is the walk's
    /// first component: made at 0700 where it is absent, whatever the
    /// umask; opened without following a link; and, where it stood, owned
    /// by the engine's uid or refused ([`Unprivate::Foreign`]), and
    /// narrowed where group or other may write it ([`Anchor::narrowed`]).
    /// A link on the chain refuses ([`super::Misplaced::Linked`]).
    pub fn open(path: &Path) -> std::io::Result<Anchor> {
        let state = RunState::of(path).map_err(std::io::Error::other)?;
        state.anchor().map_err(|refused| match refused {
            Unanchored::Misplaced(misplaced) => std::io::Error::other(misplaced),
            Unanchored::Unmade(cause) => cause,
        })
    }

    /// This anchor, entered as the run state `state`: its last look
    /// reaches it by the one opener again ([`Anchor::standing`]).
    pub(super) fn reached_by(self, state: RunState) -> Anchor {
        Anchor {
            reached: Some(Reach::State(state)),
            ..self
        }
    }

    /// The run state's root `keyed`, held as `fd` once the protected walk
    /// made and judged it (#1091 ar14, W2): its last look walks to it
    /// again ([`Anchor::standing`]). The walk left it the engine's alone,
    /// so it is never narrowed.
    pub(super) fn keyed(fd: OwnedFd, keyed: Keyed) -> Anchor {
        Anchor {
            fd,
            path: keyed.path(),
            narrowed: None,
            reached: Some(Reach::Keyed(keyed)),
        }
    }

    /// The anchor `name` in the held directory `parent`, at `path`: made or
    /// entered as the walk's first component and checked, as
    /// [`Anchor::open`] does below the parent it opens by name. A placed
    /// session's run state is entered here from the parent its placement
    /// holds (#1091 ar8, P1).
    pub(super) fn entered(
        parent: BorrowedFd<'_>,
        name: &std::ffi::OsStr,
        path: &Path,
    ) -> std::io::Result<Anchor> {
        let (fd, set) = made_set(parent, name, path, Part::Anchor)?;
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
            reached: None,
        })
    }

    /// A held directory the walk made and checked, as an anchor at `path`:
    /// a session's own tree, never opened again by its name (#1091 ar7).
    pub(super) fn held(fd: OwnedFd, path: PathBuf) -> Anchor {
        Anchor {
            fd,
            path,
            narrowed: None,
            reached: None,
        }
    }

    /// The private directory `name` below this anchor, made or narrowed to
    /// 0700 by the walk ([`super::private_dir`]) and held as an anchor of
    /// its own by the descriptor the walk returned (#1091 ar10, P3): what is
    /// made below it is made relative to that descriptor, never by a name
    /// through this anchor. A box call's scratch is held so.
    pub(crate) fn below(&self, name: &Path) -> std::io::Result<Anchor> {
        let fd = super::private_dir(self, name, super::Existing::Narrow)?;
        Ok(Anchor {
            fd,
            path: self.path.join(name),
            narrowed: None,
            reached: None,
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
    /// path through it ([`super::unchanged`]). A run state entered by the
    /// one opener is reached by it again, following no link on its chain
    /// (#1091 ar13, O1), so a link put on the chain since it was entered
    /// refuses; a run state's root under the protected root is walked to
    /// again, judged as it was made (#1091 ar14, W2).
    pub(super) fn standing(&self) -> std::io::Result<()> {
        let held = rustix::fs::fstat(&self.fd).map_err(said)?;
        super::stood(&held, &self.path, Part::Parent)?;
        let named = match &self.reached {
            Some(Reach::State(state)) => state.looked_now()?,
            Some(Reach::Keyed(keyed)) => {
                let walked = keyed.standing().map_err(std::io::Error::other)?;
                let walked = walked.ok_or_else(|| said(rustix::io::Errno::NOENT))?;
                rustix::fs::fstat(&walked).map_err(said)?
            }
            None => rustix::fs::statat(rustix::fs::CWD, &self.path, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(said)?,
        };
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

/// Why a box call is refused before its box is built: its scratch could
/// not be made in its session by the walk (#1091 ar3). Moved here beside
/// the anchor it is made in, so `session.rs` stays within its ceiling
/// (decision 0071 ruling 4).
#[derive(Debug, Error)]
#[error("hands call scratch '{}' could not be made in its session: {cause}", path.display())]
pub(crate) struct ScratchUnmade {
    pub(crate) path: PathBuf,
    #[source]
    pub(crate) cause: std::io::Error,
}

/// The hands boundary reports in text; this is where the refusal
/// becomes it, once.
impl From<ScratchUnmade> for String {
    fn from(refused: ScratchUnmade) -> String {
        refused.to_string()
    }
}

/// A call's scratch, made in its session's held tree and held by the
/// descriptor the walk returned for it, with its device and inode (#1091
/// ar7, B1; ar10, P3).
#[derive(Debug)]
pub(crate) struct Scratch {
    name: String,
    held: Anchor,
    object: (u64, u64),
}

impl Scratch {
    /// The scratch held, the anchor the box makes its children in.
    pub(crate) fn held(&self) -> &Anchor {
        &self.held
    }

    /// Remove it in its session's held tree, `session`, while its name
    /// there is still the scratch held; a replacement is left and said.
    pub(crate) fn remove(self, session: &Anchor) {
        let name = std::ffi::OsStr::new(&self.name);
        let path = self.held.path();
        let removed = super::held::remove_below(session, name, path, self.object);
        super::held::said_unless_removed(removed);
    }
}

/// A call's scratch, `call-<uuid>`, made by the walk in its session's held
/// tree, the anchor, owner-only whatever the umask, and held, or refused in
/// its own words before any box is built: the typed seam `execute` reports
/// through. The session is the descriptor it holds, never its name.
pub(crate) fn call_scratch(session: &Anchor) -> Result<Scratch, ScratchUnmade> {
    let name = format!("call-{}", uuid::Uuid::new_v4());
    let made = session.below(Path::new(&name));
    let made = made.and_then(|held| Ok((super::held::object(&held)?, held)));
    match made {
        Ok((object, held)) => Ok(Scratch { name, held, object }),
        Err(cause) => Err(ScratchUnmade {
            path: session.path().join(&name),
            cause,
        }),
    }
}
