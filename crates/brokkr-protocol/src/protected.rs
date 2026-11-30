//! The protected walk (#1091 ar14, W1): how brokkr reaches a directory
//! of its own under the engine's HOME, `HOME/.local/state/brokkr/...`, which
//! no box can write. Moved down from brokkr-runtime's broker
//! (`engine/broker.rs`'s `protected_with` and `owned`, and
//! `engine/broker/root`'s `step`), and `lock_file`'s `alone` with it, so the
//! capability broker and the hands of a run state call one home: the
//! broker's `capabilities` root and a run state's `run-states/<key>` root
//! are reached by the same walk with their respective mode rules.
//!
//! The walk starts at `/` and takes one plain name at a time, each opened in
//! the descriptor above it as a directory without following a link: a link
//! at any component refuses ([`Unprotected::Linked`]). Each of HOME's own
//! components must stand, and is judged by [`owned`]: this user's or root's
//! and writable by no one else, or root-owned and sticky. The shared names
//! below HOME, [`STATE`], are made where absent and judged the same way.
//! The private names below them are made where absent and must be this
//! user's alone. The broker keeps the mode left by mkdir and the umask.
//! Run-state walks normalize newly created components, and both private
//! run-state components must have mode 0700. The walk syncs the parent
//! after creating each component.

use std::ffi::OsStr;
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{fstat, mkdirat, openat, statat, AtFlags, FileType, Mode, OFlags, Stat, CWD};
use rustix::io::Errno;
use thiserror::Error;

/// The components below HOME every protected root of brokkr's stands
/// under, made where absent: the broker's `capabilities` and the run
/// states' `run-states` are siblings in it.
pub const STATE: [&str; 3] = [".local", "state", "brokkr"];

/// How a directory that gained a name is made durable: `fsync`, or a
/// test's witness.
pub type Synced<'s> = &'s dyn Fn(&OwnedFd) -> rustix::io::Result<()>;

/// Why the protected walk stopped: each names the path walked so far.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Unprotected {
    /// HOME is not an absolute path of plain names, so no walk from `/`
    /// reaches it.
    #[error("protected root: HOME '{}' is not an absolute path of plain names", .0.display())]
    Home(PathBuf),
    /// A link stands at a component: no link is followed on the way.
    #[error("protected root: '{}' is a link, and no link is followed on the way", .0.display())]
    Linked(PathBuf),
    /// Something other than a directory stands at a component.
    #[error("protected root: '{}' is not a directory", .0.display())]
    NotDirectory(PathBuf),
    /// A component that is never made, or one a walk that makes nothing
    /// looked for, does not stand.
    #[error("protected root: '{}' does not stand", .0.display())]
    Absent(PathBuf),
    /// A component is not protected by [`owned`]'s rule: another user's,
    /// writable by someone else, or, where it must be private, not this
    /// user's alone.
    #[error(
        "protected root: '{}' is owned by uid {owner} with mode {mode:o}, which does not protect \
         what lies below it",
        at.display()
    )]
    Exposed { at: PathBuf, owner: u32, mode: u32 },
    /// A component could not be made, opened or observed.
    #[error("protected root: '{}': {}", .0.display(), std::io::Error::from_raw_os_error(.1.raw_os_error()))]
    Unopened(PathBuf, Errno),
}

/// What one walk makes and judges below HOME: the shared names, made where
/// `made` and judged by [`owned`]'s shared rule, then the private names,
/// made where `made` and this user's alone.
#[derive(Debug, Clone, Copy)]
pub struct Below<'a> {
    pub shared: &'a [&'a str],
    pub private: &'a [&'a str],
    pub made: bool,
}

/// The directory `below` names under `home`, reached from `/` by the walk
/// ([`self`]), each directory that gained a name handed to `synced`.
pub fn walk_with(
    home: &Path,
    below: Below<'_>,
    synced: Synced<'_>,
) -> Result<OwnedFd, Unprotected> {
    walk(home, below, (Rule::Shared, Rule::BrokerPrivate), synced)
}

/// The run-state form, with exact private modes even under a restrictive
/// umask.
pub(crate) fn run_state_with(
    home: &Path,
    below: Below<'_>,
    synced: Synced<'_>,
) -> Result<OwnedFd, Unprotected> {
    walk(
        home,
        below,
        (Rule::RunStateShared, Rule::RunStatePrivate),
        synced,
    )
}

fn walk(
    home: &Path,
    below: Below<'_>,
    (shared, private): (Rule, Rule),
    synced: Synced<'_>,
) -> Result<OwnedFd, Unprotected> {
    let homed = home_names(home)?;
    let mut at = PathBuf::from("/");
    let mut held = openat(CWD, "/", directory(), Mode::empty())
        .map_err(|errno| Unprotected::Unopened(at.clone(), errno))?;
    let shared = below
        .shared
        .iter()
        .map(|name| (OsStr::new(name), below.made, shared));
    let private = below
        .private
        .iter()
        .map(|name| (OsStr::new(name), below.made, private));
    let homed = homed.into_iter().map(|name| (name, false, Rule::Shared));
    for (name, make, rule) in homed.chain(shared).chain(private) {
        at.push(name);
        held = step_with(&held, name, &at, (make, rule), synced)?;
    }
    Ok(held)
}

/// HOME's components below `/`: one plain name each, or the refusal.
fn home_names(home: &Path) -> Result<Vec<&OsStr>, Unprotected> {
    let refused = || Unprotected::Home(home.to_path_buf());
    if !home.is_absolute() {
        return Err(refused());
    }
    let names = home.components().filter(|part| part != &Component::RootDir);
    names
        .map(|part| match part {
            Component::Normal(name) => Ok(name),
            _ => Err(refused()),
        })
        .collect()
}

/// A directory's open flags: never through a symlink.
pub fn directory() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

/// Whether `name` is one plain name: one component that names neither its
/// parent nor the current directory, so entering it walks out of no judged
/// directory and past no name the walk did not judge.
pub fn plain(name: &OsStr) -> bool {
    Path::new(name).file_name() == Some(name)
}

/// The directory `name` in `parent`, at `at`: one plain name, made
/// owner-only where `make` and missing, `parent` then handed to `synced`,
/// entered without following a link, and protecting what lies below it by
/// [`owned`]'s rule, this user's alone where `private`. A directory that
/// stands already is judged as it stands.
pub fn step(
    parent: &OwnedFd,
    name: &OsStr,
    at: &Path,
    (make, private): (bool, bool),
    synced: Synced<'_>,
) -> Result<OwnedFd, Unprotected> {
    let rule = if private {
        Rule::BrokerPrivate
    } else {
        Rule::Shared
    };
    step_with(parent, name, at, (make, rule), synced)
}

/// How the broker and run-state walks judge existing and new components.
#[derive(Clone, Copy)]
enum Rule {
    Shared,
    BrokerPrivate,
    RunStateShared,
    RunStatePrivate,
}

impl Rule {
    fn normalize(self, parent: &OwnedFd, name: &OsStr) -> rustix::io::Result<()> {
        match self {
            Rule::Shared | Rule::BrokerPrivate => Ok(()),
            Rule::RunStateShared | Rule::RunStatePrivate => crate::tree::set_dir_mode(parent, name),
        }
    }

    fn admits(self, stat: &Stat, user: u32) -> bool {
        match self {
            Rule::Shared | Rule::RunStateShared => owned(stat, user, false),
            Rule::BrokerPrivate => alone(stat, user),
            Rule::RunStatePrivate => (stat.st_uid == user) & (mode(stat) == 0o700),
        }
    }
}

fn step_with(
    parent: &OwnedFd,
    name: &OsStr,
    at: &Path,
    (make, rule): (bool, Rule),
    synced: Synced<'_>,
) -> Result<OwnedFd, Unprotected> {
    let unopened = |errno| Unprotected::Unopened(at.to_path_buf(), errno);
    plain(name)
        .then_some(())
        .ok_or_else(|| Unprotected::Home(at.to_path_buf()))?;
    if make && mkdirat(parent, name, Mode::RWXU).is_ok() {
        rule.normalize(parent, name).map_err(unopened)?;
        synced(parent).map_err(unopened)?;
    }
    let held = match openat(parent, name, directory(), Mode::empty()) {
        Ok(held) => held,
        Err(Errno::NOENT) => return Err(Unprotected::Absent(at.to_path_buf())),
        Err(Errno::LOOP | Errno::NOTDIR) => return Err(unentered(parent, name, at)),
        Err(errno) => return Err(unopened(errno)),
    };
    let stat = judged(fstat(&held).map_err(unopened)?, name);
    match rule.admits(&stat, user()) {
        true => Ok(held),
        false => Err(Unprotected::Exposed {
            at: at.to_path_buf(),
            owner: stat.st_uid,
            mode: mode(&stat),
        }),
    }
}

/// A directory's permission bits, as one width on every host: rustix
/// aliases `Stat` to `libc::stat`, whose `st_mode` is a `u16` on Apple
/// targets and a `u32` on Linux (#1091 ar4, decision 0063).
pub(crate) fn mode(stat: &Stat) -> u32 {
    widened(stat.st_mode) & 0o7777
}

/// `bits` as a `u32`, `u32::from` whichever width the host's `st_mode`
/// has: a generic, so Linux's `u32` to `u32` is no useless conversion.
fn widened(bits: impl Into<u32>) -> u32 {
    bits.into()
}

/// What stands at `name` in `parent`, at `at`, that would not open as a
/// directory following no link: a link, or anything else.
fn unentered(parent: &OwnedFd, name: &OsStr, at: &Path) -> Unprotected {
    let found = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW);
    match found.map(|found| FileType::from_raw_mode(found.st_mode)) {
        Ok(FileType::Symlink) => Unprotected::Linked(at.to_path_buf()),
        Ok(_) => Unprotected::NotDirectory(at.to_path_buf()),
        Err(errno) => Unprotected::Unopened(at.to_path_buf(), errno),
    }
}

/// Whether a directory `stat` describes protects what lies below it: this
/// user's alone where `private` ([`alone`]), otherwise this user's or
/// root's and writable by no one else, unless root-owned and sticky.
pub fn owned(stat: &Stat, user: u32, private: bool) -> bool {
    let mode = stat.st_mode;
    let mine = stat.st_uid == user;
    let shut = mode & 0o022 == 0;
    let sticky = (stat.st_uid == 0) & (mode & 0o1000 != 0);
    let shared = (mine | (stat.st_uid == 0)) & (shut | sticky);
    (private & alone(stat, user)) | (!private & shared)
}

/// Whether what `stat` describes is `user`'s, and no one else's to read,
/// write or enter.
pub fn alone(stat: &Stat, user: u32) -> bool {
    (stat.st_uid == user) & (stat.st_mode & 0o077 == 0)
}

/// The engine's own uid, which every directory the walk makes is owned by.
fn user() -> u32 {
    crate::hands::ids().0
}

#[cfg(test)]
thread_local! {
    /// The name whose stat a test reports as another uid's: the seam that
    /// shows another user's directory refused, which a test cannot chown.
    pub(crate) static FOREIGN: std::cell::RefCell<Option<std::ffi::OsString>> =
        const { std::cell::RefCell::new(None) };
}

/// `stat` as the walk judges it: as observed, or, in a test, another
/// uid's where `name` is the one [`FOREIGN`] names.
fn judged(stat: Stat, name: &OsStr) -> Stat {
    #[cfg(test)]
    if FOREIGN.with_borrow(|foreign| foreign.as_deref() == Some(name)) {
        let mut stat = stat;
        stat.st_uid = user().wrapping_add(1);
        return stat;
    }
    let _ = name;
    stat
}

#[cfg(test)]
mod tests;
