//! A hands session's scratch tree, and the reaper for a tree whose owner
//! died (#415).
//!
//! A hands server, an exec box and doctor's probe each hold a session
//! directory, `brokkr-hands-<label>-<pid>-<uuid>` under the temporary
//! directory, for a call's scratch and, in a server's, what outlives one
//! call: overlay upper layers. An exec box writes its overlays to RAM
//! inside the box (#504). The owner
//! holds an advisory lock on the tree for its whole life and removes the
//! tree when it ends, on a termination signal included. A session that
//! cannot take its lock refuses to exist. A SIGKILLed owner can do
//! neither, and on a RAM-backed `/tmp` its tree costs memory until
//! something removes it: every run, resume and rerun reaps before it
//! drives. A tree is reaped only when BOTH the pid its name records reads
//! dead here AND no process holds its lock, so a LOCKED tree is never
//! touched, whether its owner's pid was reused or it runs in a pid
//! namespace whose pids mean nothing here. A session's own tree is never
//! seen unlocked: it is built under a name the reaper does not read and
//! renamed into place once its lock is held.
//!
//! A tree with NO lock file is kept and said, never reaped, whatever its
//! pid reads here: it was left by a server from before #415, which took
//! no lock, and a pid that reads live may be reused or belong to another
//! namespace. The operator's ruling of 2026-09-28 allowed reaping one
//! only through the one-release transition from 0.12.0 until 0.13.0,
//! which has ended. A lock the reaper cannot probe is no answer: it
//! keeps the tree and says why. A tree it would reap but cannot remove
//! it keeps and says too (#620).

use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{AtFlags, FileType, FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use rustix::process::Pid;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use thiserror::Error;

use crate::tree::{self, Counted, TreeError};

const PREFIX: &str = "brokkr-hands-";
/// What a session's tree is named before its lock is held: a prefix the
/// reaper never reads as a session's.
const STAGING: &str = ".staging-";
/// The file inside the tree whose lock the owner holds for its life.
const LOCK: &str = ".owner.lock";
/// The signals that end a server by default and that it can observe.
const TERMINATION: [i32; 3] = [SIGTERM, SIGINT, SIGHUP];

/// Take a file's exclusive lock without waiting. The one seam a test
/// fails: a filesystem that refuses locks cannot be planted.
type Flock = fn(BorrowedFd<'_>) -> Result<(), Errno>;

fn flock(fd: BorrowedFd<'_>) -> Result<(), Errno> {
    rustix::fs::flock(fd, FlockOperation::NonBlockingLockExclusive)
}

/// Create a session's lock file in the tree the walk made, `tree`. The
/// one seam a test fails: a filesystem that refuses the create — `ENOSPC`
/// or `EDQUOT` on a full RAM `/tmp`, `EMFILE` — cannot be planted.
type Create = fn(BorrowedFd<'_>) -> std::io::Result<File>;

/// The lock made in `tree`'s descriptor, never by name: created new and
/// never through a link, then set to 0600 through its own descriptor,
/// whatever the umask, so the reaper can open it again once its owner is
/// dead (#1091 ar4). Under umask 0777 a lock made at the umask's mode is
/// 0000: its live owner holds it, but the reaper could not reopen it.
fn create_lock(tree: BorrowedFd<'_>) -> std::io::Result<File> {
    let flags = OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let made = rustix::fs::openat(tree, LOCK, flags, Mode::RUSR | Mode::WUSR).map_err(said)?;
    rustix::fs::fchmod(&made, Mode::RUSR | Mode::WUSR).map_err(said)?;
    Ok(File::from(made))
}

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

/// [`private_dir`]'s walk from the directory `start`, named `at`: each
/// component of `below` made or entered in its parent's descriptor.
fn walk(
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

mod anchor;
mod unprivate;
pub(crate) use anchor::call_scratch;
#[cfg(test)]
pub(crate) use anchor::ScratchUnmade;
pub use anchor::{Anchor, Narrowed};
#[cfg(test)]
use unprivate::ENGINE_UID;
use unprivate::{judged, owner_only, stood, Unprivate};

/// Which part of [`private_dir`]'s walk a component is.
#[derive(Debug, Clone, Copy)]
enum Part {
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
struct Set {
    from: u32,
    to: u32,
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
const DESCEND: OFlags = OFlags::PATH.union(OFlags::DIRECTORY).union(OFlags::CLOEXEC);
#[cfg(not(target_os = "linux"))]
const DESCEND: OFlags = OFlags::RDONLY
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
fn made_set(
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

mod placement;
pub use placement::{Misplaced, Placement};

/// An errno in the kernel's words, as `std::io::Error` prints it.
fn said(errno: Errno) -> std::io::Error {
    std::io::Error::from_raw_os_error(errno.raw_os_error())
}

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("hands session: {0}")]
    Io(#[from] std::io::Error),
    #[error("hands session: cannot lock {}: {cause}", path.display())]
    Lock {
        path: PathBuf,
        cause: std::io::Error,
    },
}

/// The hands module's callers report in text; this is where a session's
/// error becomes it, once.
impl From<SessionError> for String {
    fn from(error: SessionError) -> String {
        error.to_string()
    }
}

/// A session tree, locked while this value lives and removed when it
/// drops.
#[derive(Debug)]
pub struct Session {
    dir: PathBuf,
    lock: File,
}

impl Session {
    /// A new session under the temporary directory (`TMPDIR` honoured).
    pub fn create(label: &str) -> Result<Session, SessionError> {
        Session::create_under(&std::env::temp_dir(), label)
    }

    /// A new session under the temporary directory `placement` proved
    /// placed where no seat's change can include it (#1091 ar3): the
    /// session of a box call over a worktree. Nothing is made before that
    /// proof; the tree is made under the directory as it was resolved.
    pub fn placed(label: &str, placement: &Placement) -> Result<Session, SessionError> {
        Session::create_under(placement.root(), label)
    }

    /// A new session under `tmp`: a test hands in its own directory, so
    /// the host's temporary directory never holds a test's tree (#620).
    pub(super) fn create_under(tmp: &Path, label: &str) -> Result<Session, SessionError> {
        Session::create_in(tmp, label, flock, create_lock)
    }

    fn create_in(
        tmp: &Path,
        label: &str,
        lock: Flock,
        create: Create,
    ) -> Result<Session, SessionError> {
        let name = format!(
            "{PREFIX}{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        );
        // Built under a name `owner_pid` rejects, so no reaper considers
        // the tree before its lock is held, and renamed into place after.
        let staging = format!("{STAGING}{name}");
        let staged = tmp.join(&staging);
        let dir = tmp.join(name);
        // The temporary directory is the engine's, trusted as named and
        // made if absent, and no anchor: the host's `/tmp` is root's and
        // sticky. The tree is made in it by the walk, owner-only through
        // its descriptor whatever the umask (#1091 ar3).
        std::fs::create_dir_all(tmp)?;
        let start = rustix::fs::open(tmp, DESCEND, Mode::empty()).map_err(said)?;
        let tree = walk(start.as_fd(), tmp, Path::new(&staging), Existing::Narrow)?;
        let lock_file = create(tree.as_fd()).inspect_err(|_| {
            // The directory removed is the one this call made a line
            // above, under a name `owner_pid` rejects, so no reaper
            // would ever collect it: a lock file that cannot be created
            // must not leave it behind. `remove_dir` needs no descriptor,
            // so it clears the empty tree even when the create failed for
            // want of one (`EMFILE`), which the walk `remove_dir_all`
            // opens would not survive; the walk is the fallback for a
            // planted directory at `.owner.lock`, which leaves the tree
            // non-empty. The create's own error is the one returned.
            if std::fs::remove_dir(&staged).is_err() {
                let _ = std::fs::remove_dir_all(&staged);
            }
        })?;
        let mut session = Session {
            lock: lock_file,
            dir: staged,
        };
        // A session holding no lock would read as unowned the moment its
        // pid reads as dead, as it does from another pid namespace: it
        // refuses instead, and dropping it removes the tree. The refusal
        // names the tree the operator would have met, not its staged name.
        lock(session.lock.as_fd()).map_err(|errno| SessionError::Lock {
            path: dir.join(LOCK),
            cause: said(errno),
        })?;
        std::fs::rename(&session.dir, &dir)?;
        session.dir = dir;
        Ok(session)
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// Remove the tree when SIGTERM, SIGINT or SIGHUP ends the process,
    /// which then exits with the code `code` gives the signal, so the
    /// binary's one table of exit codes holds this one too.
    /// For a server blocked on its stdin: its `Drop` never runs then.
    pub fn remove_on_termination(&self, code: fn(i32) -> i32) -> Result<(), SessionError> {
        let mut signals = Signals::new(TERMINATION)?;
        let dir = self.dir.clone();
        std::thread::spawn(move || {
            // `forever` ends only when the handle is closed, and nothing
            // closes it: the first item is the first signal.
            let signal = signals.forever().next().unwrap_or(SIGTERM);
            let _ = remove_tree(&dir);
            std::process::exit(code(signal));
        });
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = remove_tree(&self.dir);
    }
}

/// Remove a session's tree whole, through the one removal walk (decision
/// 0104 ruling 8): it makes every directory owner-writable before removing
/// its entries, so overlayfs work directories need no separate unseal.
fn remove_tree(tree: &Path) -> Result<Option<u64>, TreeError> {
    tree::remove_tree(tree)
}

/// The trees under `tmp` the reaper reads: a dead owner's, or one holding
/// no lock file whatever its pid answers. What each probe says decides.
fn candidates(tmp: &Path) -> Vec<(PathBuf, bool)> {
    std::fs::read_dir(tmp)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .filter_map(|tree| {
            let pid = owner_pid(tree.file_name()?.to_str()?)?;
            let dead = !alive(pid);
            // A lockless tree is read whatever its pid answers: the pid
            // may be reused here or be a foreign namespace's, and the
            // tree is kept and said, never reaped.
            (dead || lockless(&tree)).then_some((tree, dead))
        })
        .collect()
}

/// Why a reaped tree was removed, as the start prints it.
const REAPED_BECAUSE: &str = "its owner is dead and holds no lock";

/// What one reaping did: the trees it removed, and the trees it kept for
/// want of an answer from their locks or because their removal failed.
/// Displayed one line per tree, for the start to print on stderr; nothing
/// is journaled.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reaped {
    removed: Vec<(PathBuf, u64)>,
    kept: Vec<(PathBuf, Kept)>,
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
        self.kept
            .iter()
            .map(|(tree, why)| (tree.as_path(), why.to_string()))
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

/// Why a dead owner's tree was kept.
#[derive(Debug, Error, PartialEq, Eq)]
enum Kept {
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
}

/// The error a tree's removal met, as the walk names it: the cause alone.
/// The kept line already names the tree through `safe`, so the reason never
/// carries a second path, which a seat could have written inside the dead
/// tree with a control byte in it.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("{}", .0.cause())]
struct Unremovable(TreeError);

/// Why the reaper could not tell whether a tree's lock is held.
#[derive(Debug, Error, PartialEq, Eq)]
enum Unprobed {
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
enum Probe {
    Free,
    Held,
    Unprobed(Unprobed),
    /// The lock's mode, which its owner cannot read (#1091 ar4).
    Unreadable(u32),
}

/// Remove every session tree under the temporary directory whose owner
/// is dead, and keep, saying why, each one whose lock cannot be probed.
pub fn reap_dead_sessions() -> Reaped {
    reap_dead_sessions_in(&std::env::temp_dir(), flock)
}

/// The trees the reaping would remove under `tmp`, in the directory's order.
/// Nothing is removed. A tree whose count failed is listed with the walk's
/// refusal, and one gone before the count is listed as gone; neither is
/// dropped, and a count that met an unreadable directory names its lower
/// bound and that directory.
pub fn list_reapable_under(tmp: &Path) -> Vec<Listed> {
    list_reapable_in(tmp, flock)
}

fn list_reapable_in(tmp: &Path, lock: Flock) -> Vec<Listed> {
    candidates(tmp)
        .into_iter()
        .filter(|(tree, dead)| reapable(&probe(tree, lock), *dead))
        .map(|(tree, _)| Listed {
            count: tree::count_tree(&tree),
            tree,
        })
        .collect()
}

fn reap_dead_sessions_in(tmp: &Path, lock: Flock) -> Reaped {
    let mut reaped = Reaped::default();
    for (tree, dead) in candidates(tmp) {
        match probe(&tree, lock) {
            Probe::Unprobed(why) => reaped.kept.push((tree, Kept::Unprobed(why))),
            Probe::Unreadable(mode) => reaped.kept.push((tree, Kept::Unreadable(mode))),
            answered if reapable(&answered, dead) => match remove_tree(&tree) {
                Ok(Some(bytes)) => reaped.removed.push((tree, bytes)),
                Ok(None) => {}
                Err(error) => reaped
                    .kept
                    .push((tree, Kept::Unremovable(Unremovable(error)))),
            },
            Probe::Free | Probe::Held => {}
        }
    }
    reaped
}

/// Only a dead owner's free tree is removed. A live pid's tree reaches the
/// probe only by holding no lock file, and its lock can answer free only if
/// its server writes the lock between the two reads; it is still never
/// removed.
fn reapable(answered: &Probe, dead: bool) -> bool {
    dead && *answered == Probe::Free
}

/// Whether a tree whose name the reaper read holds no lock file: a
/// server from before #415 left it. A failed stat is not a missing lock;
/// `probe` says what it met.
fn lockless(tree: &Path) -> bool {
    matches!(rustix::fs::lstat(tree.join(LOCK)), Err(Errno::NOENT))
}

/// The pid in `brokkr-hands-<label>-<pid>-<uuid>`.
fn owner_pid(name: &str) -> Option<Pid> {
    let rest = name.strip_prefix(PREFIX)?;
    let at = rest.len().checked_sub(uuid::fmt::Hyphenated::LENGTH)?;
    uuid::Uuid::try_parse(rest.get(at..)?).ok()?;
    let (_label, pid) = rest.get(..at)?.strip_suffix('-')?.rsplit_once('-')?;
    Pid::from_raw(pid.parse().ok()?)
}

/// Dead only when the kernel says no such process, or that it is a
/// zombie: a pid owned by another user answers EPERM, and is alive.
fn alive(pid: Pid) -> bool {
    !zombie(pid) && rustix::process::test_kill_process(pid) != Err(Errno::SRCH)
}

/// Linux names a zombie by the state after the last `)` of
/// `/proc/<pid>/stat`; one that cannot be read is no zombie.
#[cfg(target_os = "linux")]
fn zombie(pid: Pid) -> bool {
    std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero())).is_ok_and(|stat| {
        stat.rsplit_once(')')
            .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z'))
    })
}

/// macOS has no `/proc`, and stays on `kill(pid, 0)`, which answers a
/// zombie as alive: its tree waits until its parent reaps it.
#[cfg(not(target_os = "linux"))]
fn zombie(_: Pid) -> bool {
    false
}

/// Whether a process holds the tree's lock. A tree with no lock file was
/// left by a pre-#415 server, which took no lock, and is kept and said:
/// the operator's ruling of 2026-09-28 reaped one only through 0.13.0,
/// the transition's end. A lock file that is not a regular file, or that
/// cannot be read, opened or locked for any reason but another's hold, is
/// no answer. One whose mode its owner cannot read refuses in its own words
/// (#1091 ar4). Nothing here blocks: the file is opened non-blocking, never
/// through a symlink.
fn probe(tree: &Path, lock: Flock) -> Probe {
    let path = tree.join(LOCK);
    let mode = match rustix::fs::lstat(&path) {
        Err(Errno::NOENT) => return Probe::Unprobed(Unprobed::NoLock),
        Err(errno) => return Probe::Unprobed(Unprobed::Stat(errno)),
        Ok(stat) if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile => {
            return Probe::Unprobed(Unprobed::NotRegular)
        }
        Ok(stat) => unprivate::mode(&stat),
    };
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match rustix::fs::open(&path, flags, Mode::empty()) {
        Err(Errno::ACCESS) if mode & 0o400 == 0 => Probe::Unreadable(mode),
        Err(errno) => Probe::Unprobed(Unprobed::Open(errno)),
        Ok(fd) => match lock(fd.as_fd()) {
            Ok(()) => Probe::Free,
            Err(Errno::WOULDBLOCK) => Probe::Held,
            Err(errno) => Probe::Unprobed(Unprobed::Lock(errno)),
        },
    }
}

#[cfg(test)]
mod tests;
