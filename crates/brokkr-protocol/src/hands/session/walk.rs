//! The private-directory walk (#570, #1091): one walk from a checked
//! anchor that makes or enters each component below it in its parent's
//! descriptor, following no link, and the last look that holds a path to
//! the directory it made. Moved here from `session.rs` unchanged when the
//! placement proof grew the session (#1091 ar4), so that file stays within
//! its ceiling (decision 0071 ruling 4).

use std::ffi::OsStr;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Component, Path};

use rustix::fs::{AtFlags, Mode, OFlags};
use rustix::io::Errno;

use super::unprivate::{judged, owner_only, stood, Unprivate};
use super::{said, Anchor};
use crate::tree;

/// Make one of a call's private directories, `below` the directory
/// `anchor`, owner-only whatever the caller's umask (#570), and return it
/// opened, so its caller observes the directory this made and not a name.
/// A `create_dir_all` directory takes the umask's mode: under 002,
/// Ubuntu's default, the box's `/tmp` and its home would be
/// group-writable 775, and the capability broker's ancestry guard refuses
/// every plan whose path walks a group-writable directory. The one home of
/// that rule: the box's call scratch, anchored at the call's session tree,
/// and the unboxed dispatch's seat tree (brokkr-runtime
/// `engine::seat_tree`), anchored at the run's state, both make their
/// private HOME and TMPDIR here (#1091).
///
/// One walk from the anchor (#1091): the anchor is trusted as its caller
/// names it and opened once; each component of `below` is made in its
/// parent's descriptor with mkdirat(2) at 0700 and opened from that
/// descriptor without following a link. A link at any component below
/// the anchor refuses (`ENOTDIR` on Linux) before anything it reaches is
/// changed.
///
/// One descriptor per component (#1091 ar3): on Linux each component is
/// opened once, `O_PATH`, and that descriptor is the one its mode is set
/// through ([`tree::set_opened_mode`]), the one its caller observes, and
/// the one the next component is made in; the leaf's is returned, and a
/// box mounts it by that descriptor. Elsewhere the mode is set by name
/// without following a link, and the open that follows is held to the
/// object the name stood for before it, by device and inode, or refused
/// ([`Unprivate::Changed`]). Each directory this makes is set to exactly
/// 0700 before it is descended, so a umask that masks the owner's own bits
/// (0177, 0400, 0777) cannot leave one it cannot search.
///
/// What already stood is observed before anything is set on it: one
/// another user owns refuses ([`Unprivate::Foreign`]), and so does a
/// parent group or other may write ([`Unprivate::Writable`]); each is left
/// as it was found. A parent another call made first is otherwise kept as
/// it stands. A leaf that already stood is narrowed to 0700 or kept as it
/// stands, as `existing` says ([`Existing`]).
///
/// The anchor is checked as every component below it is ([`Anchor`],
/// #1091 ar4): opened once, without following a link, as the walk's first
/// component, and owned by the engine's uid; one group or other may write
/// is narrowed, not refused, and the narrowing is the anchor's to report.
///
/// The trust that remains: what stands above the anchor is its caller's,
/// as named: the library's `.forge` or an adopter's `.brokkr/state` for
/// the unboxed seat tree, the engine's temporary directory for a box's
/// session. The anchor and every parent below it are owned by the
/// engine's uid and writable by no one else, so only that uid can replace
/// an entry the walk made. A box mounts the very directories the walk
/// returned, so no replacement reaches it. An unboxed seat is handed
/// their paths, held to the walk's directories once more just before its
/// spawn ([`unchanged`]); after the spawn it runs with the engine uid's
/// own authority, outside any box (decision 0046 ruling 4), and what that
/// uid does to its own tree is not this walk's to prevent.
pub fn private_dir(anchor: &Anchor, below: &Path, existing: Existing) -> std::io::Result<OwnedFd> {
    walk(anchor.as_fd(), anchor.path(), below, existing)
}

/// The directory `names` reach below `start`, named `at`: each made at
/// 0700, or, standing already, entered as a parent is, in its parent's
/// descriptor and following no link (#1091 ar4): the parent a placed
/// session is made in, below the ancestor its placement holds open.
pub(super) fn parents(
    start: BorrowedFd<'_>,
    at: &Path,
    names: &[std::ffi::OsString],
) -> std::io::Result<OwnedFd> {
    let mut at = at.to_path_buf();
    let mut dir = start.try_clone_to_owned()?;
    for name in names {
        at.push(name);
        dir = made(dir.as_fd(), name, &at, Part::Parent)?;
    }
    Ok(dir)
}

/// [`private_dir`]'s walk from the directory `start`, named `at`: each
/// component of `below` made or entered in its parent's descriptor.
pub(super) fn walk(
    start: BorrowedFd<'_>,
    at: &Path,
    below: &Path,
    existing: Existing,
) -> std::io::Result<OwnedFd> {
    let (parents, leaf) = names_below(below)?;
    let mut at = at.to_path_buf();
    let mut dir: Option<OwnedFd> = None;
    for name in parents {
        at.push(name);
        let parent = dir.as_ref().map_or(start, AsFd::as_fd);
        dir = Some(made(parent, name, &at, Part::Parent)?);
    }
    at.push(leaf);
    let parent = dir.as_ref().map_or(start, AsFd::as_fd);
    made(parent, leaf, &at, Part::Leaf(existing))
}

/// Whether the private directory `below` `anchor` is still the directory
/// `held`, the one [`private_dir`] made and its caller checked there
/// (#1091 ar3): the path walked again from the anchor, following no link
/// at any component, and its last component observed without following
/// it. The anchor must still stand at its name and every parent be the
/// engine's and writable by no one else (#1091 ar4). `held` itself must be
/// owned by the engine's uid ([`Unprivate::Foreign`]) and exactly 0700
/// ([`Unprivate::Widened`]), judged against those values and never against
/// a second look at the same inode, which would report any change made to
/// it in place; and the path must reach it, by device and inode
/// ([`Unprivate::Changed`]). Each refuses and changes nothing. The unboxed
/// seat tree asks it just before the seat it names is spawned.
pub fn unchanged(anchor: &Anchor, below: &Path, held: BorrowedFd<'_>) -> std::io::Result<()> {
    let (parents, leaf) = names_below(below)?;
    anchor.standing()?;
    let mut at = anchor.path().to_path_buf();
    let mut dir: Option<OwnedFd> = None;
    for name in parents {
        at.push(name);
        let parent = dir.as_ref().map_or(anchor.as_fd(), AsFd::as_fd);
        let opened = rustix::fs::openat(parent, name, DESCEND | OFlags::NOFOLLOW, Mode::empty())
            .map_err(said)?;
        stood(
            &rustix::fs::fstat(&opened).map_err(said)?,
            &at,
            Part::Parent,
        )?;
        dir = Some(opened);
    }
    let parent = dir.as_ref().map_or(anchor.as_fd(), AsFd::as_fd);
    let now = rustix::fs::statat(parent, leaf, AtFlags::SYMLINK_NOFOLLOW).map_err(said)?;
    let then = rustix::fs::fstat(held).map_err(said)?;
    let path = anchor.path().join(below);
    owner_only(&then, &path)?;
    if (now.st_dev, now.st_ino) != (then.st_dev, then.st_ino) {
        return Err(std::io::Error::other(Unprivate::Changed { path }));
    }
    Ok(())
}

/// The components of `below`, each a name, as its parents and its leaf:
/// anything else, or nothing, is not a path below an anchor.
fn names_below(below: &Path) -> std::io::Result<(Vec<&OsStr>, &OsStr)> {
    let names = below
        .components()
        .map(|component| match component {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect::<Option<Vec<&OsStr>>>();
    match names.as_deref() {
        Some([parents @ .., leaf]) => Ok((parents.to_vec(), leaf)),
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "'{}' is not a path of names below its anchor",
                below.display()
            ),
        )),
    }
}
/// Which part of [`private_dir`]'s walk a component is.
#[derive(Debug, Clone, Copy)]
pub(super) enum Part {
    /// The anchor: made at 0700, or, standing already, kept, with any
    /// group or other write removed (#1091 ar4).
    Anchor,
    /// A parent: made at 0700, or, standing already, kept.
    Parent,
    /// The leaf, which an existing one is narrowed or kept as it says.
    Leaf(Existing),
}

/// A mode the walk set on a component it entered: the mode it found, and
/// the one it set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Set {
    pub(super) from: u32,
    pub(super) to: u32,
}

/// What [`private_dir`] does with a leaf that already stands (#1091).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    /// Narrow it to 0700: the box's call scratch, as #570 pins.
    Narrow,
    /// Keep it as it stands, for its caller to observe: the unboxed seat
    /// tree, which every member of a panel and every step of a sequence
    /// re-enters, for they share one attempt's tree. Each finds the 0700
    /// leaf the first made; a wider one is refused as it stands, never
    /// repaired (0001).
    Keep,
}

/// How the walk opens a directory to descend into it: Linux's `O_PATH`
/// needs no read bit; elsewhere the mode was set to 0700 first.
#[cfg(target_os = "linux")]
pub(super) const DESCEND: OFlags = OFlags::PATH.union(OFlags::DIRECTORY).union(OFlags::CLOEXEC);
#[cfg(not(target_os = "linux"))]
pub(super) const DESCEND: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);

/// A test's step handed a component's path.
#[cfg(test)]
type Walked = Box<dyn FnOnce(&Path)>;

#[cfg(test)]
thread_local! {
    /// A test's step once [`made`] has set a component's mode and before
    /// its caller observes or descends through it, handed the component's
    /// path: the window where a walk that opened the name again would
    /// reach whatever stands there now.
    pub(in crate::hands) static WALKED: std::cell::RefCell<Option<Walked>> =
        const { std::cell::RefCell::new(None) };
    /// A test's step between [`made`]'s mkdir(2) and its open: the window
    /// where whoever may write the parent could put another directory in
    /// the place of the one just made (#1091 ar4).
    pub(in crate::hands) static MADE: std::cell::RefCell<Option<Walked>> =
        const { std::cell::RefCell::new(None) };
}

/// One component of [`private_dir`]'s walk, `at` its path: `name` made in
/// `parent` at 0700 and set to it, or, standing already, judged and set
/// only as `part` says ([`stood`]); opened from `parent` without following
/// a link, and returned as that one open with the mode set on it, if any
/// ([`entered`]).
fn made(parent: BorrowedFd<'_>, name: &OsStr, at: &Path, part: Part) -> std::io::Result<OwnedFd> {
    made_set(parent, name, at, part).map(|(opened, _)| opened)
}

/// [`made`], with the mode it set, which the anchor reports.
pub(super) fn made_set(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    at: &Path,
    part: Part,
) -> std::io::Result<(OwnedFd, Option<Set>)> {
    let fresh = match rustix::fs::mkdirat(parent, name, Mode::RWXU) {
        Ok(()) => true,
        Err(Errno::EXIST) => false,
        Err(errno) => return Err(said(errno)),
    };
    #[cfg(test)]
    if let Some(step) = MADE.with_borrow_mut(Option::take) {
        step(at);
    }
    let entered = entered(parent, name, at, (fresh, part))?;
    #[cfg(test)]
    if let Some(step) = WALKED.with_borrow_mut(Option::take) {
        step(at);
    }
    Ok(entered)
}

/// `name` in `parent` opened once, `O_PATH` and without following a link;
/// observed and judged through that descriptor ([`judged`]); and set
/// through it to the mode the judgement gives: the one descriptor its mode
/// is set through, its caller observes and the walk descends through.
#[cfg(target_os = "linux")]
fn entered(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    at: &Path,
    (fresh, part): (bool, Part),
) -> std::io::Result<(OwnedFd, Option<Set>)> {
    let flags = DESCEND | OFlags::NOFOLLOW;
    let opened = rustix::fs::openat(parent, name, flags, Mode::empty()).map_err(said)?;
    let set = judged(
        &rustix::fs::fstat(&opened).map_err(said)?,
        at,
        (fresh, part),
    )?;
    if let Some(Set { to, .. }) = set {
        tree::set_opened_mode(&opened, Mode::from_bits_truncate(to)).map_err(said)?;
    }
    Ok((opened, set))
}

/// `name` in `parent` observed without following it, and judged
/// ([`judged`]); set by name without following it to the mode the
/// judgement gives; then opened without following it: the open is the
/// object observed before it, by device and inode, or the component
/// refuses ([`Unprivate::Changed`]). Unmeasured on Linux; CI's macOS leg
/// runs it.
#[cfg(not(target_os = "linux"))]
fn entered(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    at: &Path,
    (fresh, part): (bool, Part),
) -> std::io::Result<(OwnedFd, Option<Set>)> {
    let seen = rustix::fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(said)?;
    let set = judged(&seen, at, (fresh, part))?;
    if let Some(Set { to, .. }) = set {
        tree::set_mode_at(parent, name, Mode::from_bits_truncate(to as _)).map_err(said)?;
    }
    let flags = DESCEND | OFlags::NOFOLLOW;
    let opened = rustix::fs::openat(parent, name, flags, Mode::empty()).map_err(said)?;
    let held = rustix::fs::fstat(&opened).map_err(said)?;
    if (seen.st_dev, seen.st_ino) != (held.st_dev, held.st_ino) {
        let path = at.to_path_buf();
        return Err(std::io::Error::other(Unprivate::Changed { path }));
    }
    Ok((opened, set))
}
