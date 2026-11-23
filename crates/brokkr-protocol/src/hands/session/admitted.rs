//! A run state's session root, admitted before any reap touches it (#1091
//! ar11, R2): the run state, its session root and its seat scratch root,
//! each reached by no link and judged through the descriptor it was opened
//! by, owner and mode, before anything below them is listed, unsealed or
//! removed. A chain the engine would refuse to place a session in is never
//! cleaned: what stands there is kept, and the reap says why. Split from
//! `session.rs` so that file stays within its ceiling (decision 0071
//! ruling 4).

use std::ffi::OsStr;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use thiserror::Error;

use super::unprivate::{owned_only, stood_as};
use super::{said, Part, Unprivate, DESCEND, SEAT_SCRATCH, SESSIONS};

/// Why a run state's session root is not reaped: a link, an entry that is
/// no directory or one that cannot be opened in the chain, or a directory
/// the engine would not place a session below.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum Unadmitted {
    /// What stands in the chain is not the engine's alone.
    #[error("{0}")]
    Refused(Unprivate),
    /// A name in the chain could not be opened as a directory, following
    /// no link, or observed.
    #[error("{}: {}", .0.display(), said(*.1))]
    Unopened(std::path::PathBuf, Errno),
}

/// Remove every dead owner's session tree in the run state `state`'s
/// session root, once its chain is admitted, and keep, saying why, each
/// one the reap cannot answer for (#1091 ar11, R3): what an ordinary run's
/// start and the sweep reap beside the engine's temporary directory, now
/// that every box's session stands below the run state (#1091 ar8, P1).
/// What stands above the run state is its caller's, trusted as named, as a
/// walk's anchor's parent is ([`super::Anchor::open`]); the run state and
/// the chain below it are reached and judged as a placed start's reap
/// reaches and judges them ([`super::Placement::reap`]). An absent run
/// state, or one with no session root, reaps nothing.
pub fn reap_run_state(state: &Path) -> super::Reaped {
    above(state).map_or_else(super::Reaped::default, |(parent, name)| {
        reaped(parent.as_fd(), name, state, super::flock)
    })
}

/// The trees [`reap_run_state`] would remove in the run state `state`'s
/// session root, with what each would free; nothing is removed. A chain
/// that is not admitted is listed as its session root, its count the
/// refusal ([`super::Kept::Unadmitted`]'s words), never dropped.
pub fn list_reapable_in_state(state: &Path) -> Vec<super::Listed> {
    let Some((parent, name)) = above(state) else {
        return Vec::new();
    };
    let root = state.join(SESSIONS);
    match entered(parent.as_fd(), name, state) {
        Ok(found) => found.map_or_else(Vec::new, |listed| {
            super::list_in(listed.as_fd(), &root, super::flock)
        }),
        Err(why) => vec![super::Listed {
            count: Err(crate::tree::TreeError::Io {
                path: root.clone(),
                cause: std::io::Error::other(super::Kept::Unadmitted(why)),
            }),
            tree: root,
        }],
    }
}

/// The directory above the run state `state`, opened as named, and the run
/// state's own name in it; `None` where either is not there.
fn above(state: &Path) -> Option<(OwnedFd, &OsStr)> {
    let parent = rustix::fs::open(state.parent()?, DESCEND, Mode::empty()).ok()?;
    Some((parent, state.file_name()?))
}

/// The reaping of the run state `name` in the held directory `parent`, at
/// `state` (#1091 ar11, R2): entered following no link and its chain
/// admitted ([`admitted`]) before its session root is reaped
/// ([`super::reap_in`]). An absent run state, or one with no session root,
/// reaps nothing; one the engine would not place a session below is kept
/// whole, and said, its trees untouched.
pub(super) fn reaped(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    state: &Path,
    lock: super::Flock,
) -> super::Reaped {
    let root = state.join(SESSIONS);
    match entered(parent, name, state) {
        Ok(None) => super::Reaped::default(),
        Ok(Some(listed)) => super::reap_in(listed.as_fd(), &root, lock),
        Err(why) => super::Reaped {
            kept: vec![(root, super::Kept::Unadmitted(why))],
            ..super::Reaped::default()
        },
    }
}

/// The run state `name` in `parent`, at `state`, its session root admitted
/// and opened for listing once the chain is (#1091 ar11, R2): the run
/// state, its session root and its seat scratch root each opened as a
/// directory without following a link, the latter two in the run state's
/// descriptor, and each observed through its own; the run state owned by
/// the engine's uid and writable by neither group nor other ([`stood_as`],
/// as a walk's parent is judged); each root owned by the engine's uid and
/// exactly 0700 ([`owned_only`]), as every placed session leaves it.
/// Nothing is changed before or by the judgement. An absent run state, or
/// one with no session root, holds no tree to reap (`None`), and is judged
/// no further.
pub(super) fn entered(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    state: &Path,
) -> Result<Option<OwnedFd>, Unadmitted> {
    let (held, stat) = match looked(parent, name, state.to_path_buf()) {
        Err(Unadmitted::Unopened(_, Errno::NOENT)) => return Ok(None),
        found => found?,
    };
    let (sessions, scratch) = (state.join(SESSIONS), state.join(SEAT_SCRATCH));
    let (root, root_stat) = match looked(held.as_fd(), OsStr::new(SESSIONS), sessions.clone()) {
        Err(Unadmitted::Unopened(_, Errno::NOENT)) => return Ok(None),
        found => found?,
    };
    let (_, scratch_stat) = looked(held.as_fd(), OsStr::new(SEAT_SCRATCH), scratch.clone())?;
    stood_as(&stat, state, Part::Parent).map_err(Unadmitted::Refused)?;
    owned_only(&root_stat, &sessions).map_err(Unadmitted::Refused)?;
    owned_only(&scratch_stat, &scratch).map_err(Unadmitted::Refused)?;
    Ok(listable(root).ok())
}

/// `name` in `held`, at `at`, opened as a directory without following a
/// link, and observed through that descriptor.
fn looked(
    held: BorrowedFd<'_>,
    name: &OsStr,
    at: std::path::PathBuf,
) -> Result<(OwnedFd, rustix::fs::Stat), Unadmitted> {
    let flags = DESCEND | OFlags::NOFOLLOW;
    let opened = rustix::fs::openat(held, name, flags, Mode::empty());
    let looked = opened.and_then(|fd| Ok((rustix::fs::fstat(&fd)?, fd)));
    match looked {
        Ok((stat, fd)) => Ok((fd, stat)),
        Err(errno) => Err(Unadmitted::Unopened(at, errno)),
    }
}

/// The session root `fd` holds, opened for listing. Linux's `O_PATH`
/// descriptor lists nothing: the very directory it holds is reopened for
/// reading through its own `/proc/self/fd` name, never by a name in its
/// parent again.
#[cfg(target_os = "linux")]
pub(super) fn listable(fd: OwnedFd) -> Result<OwnedFd, Errno> {
    let named = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&fd));
    let listed = super::LISTED.difference(OFlags::NOFOLLOW);
    rustix::fs::open(named.as_str(), listed, Mode::empty())
}

/// Elsewhere the walk's descriptor is opened for reading already.
#[cfg(not(target_os = "linux"))]
pub(super) fn listable(fd: OwnedFd) -> Result<OwnedFd, Errno> {
    Ok(fd)
}
