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
use std::path::{Path, PathBuf};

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

/// Whether a dead owner's lock at `fd` is free, learned by taking it with
/// `lock` and releasing it at once. The release is explicit, never left to
/// the descriptor's close: a child another thread forks meanwhile inherits
/// the lock's open file description and holds the lock until its exec, so
/// the next probe of the same tree would read it held and keep a tree that
/// is free. An unlock releases the description wherever it is held; one
/// that fails leaves only that brief hold, so its answer is not read.
fn lock_is_free(fd: BorrowedFd<'_>, lock: Flock) -> Result<(), Errno> {
    lock(fd)?;
    let _released_or_held_until_close = rustix::fs::flock(fd, FlockOperation::Unlock);
    Ok(())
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

mod admitted;
#[cfg(test)]
use admitted::list_reapable_in;
use admitted::reap_dead_sessions_in;
pub use admitted::{count_seat_tree, remove_seat_tree, SeatScratch};
pub use admitted::{list_reapable_keyed, list_reapable_under};
pub use admitted::{reap_dead_sessions, reap_keyed};
mod anchor;
mod held;
mod unprivate;
mod walk;
pub(crate) use anchor::call_scratch;
#[cfg(test)]
pub(crate) use anchor::ScratchUnmade;
pub use anchor::{Anchor, Narrowed};
use held::Held;
use unprivate::stood;
pub(crate) use unprivate::Unprivate;
#[cfg(test)]
use unprivate::{owner_only, ENGINE_UID};
use walk::{made_set, Part, Set, DESCEND};
pub use walk::{private_dir, unchanged, Existing};
#[cfg(test)]
use walk::{JUDGED, MADE, WALKED};

mod keyed;
pub(crate) use keyed::RUN_STATES;
pub use keyed::{engine_home, Keyed, StateKey, Unkeyed};
mod opener;
pub(crate) use opener::layout_of;
pub use opener::{legacy_seat_root, legacy_trees, Legacy, RunState, Unanchored};
mod placement;
pub use placement::{run_state, Misplaced, Placement, RUN_STATE_ANCHORS, SEAT_SCRATCH};
pub(crate) use placement::{Placed, SESSIONS};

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
/// drops. It holds the tree by its descriptors for its whole life (#1091
/// ar7, B1): every box call runs in the tree held, and its end removes the
/// tree relative to its held parent, never by its published name.
#[derive(Debug)]
pub struct Session {
    dir: PathBuf,
    lock: File,
    /// The workdir its placement proved, where it was placed (#1091 ar4),
    /// and the run state it was placed in (#1091 ar10, M1).
    placed: Option<placement::Placed>,
    held: Held,
}

impl Session {
    /// A new session under the temporary directory (`TMPDIR` honoured),
    /// placed nowhere: no box call runs in it ([`Session::placed_for`]).
    pub fn create(label: &str) -> Result<Session, SessionError> {
        Session::create_under(&std::env::temp_dir(), label)
    }

    /// A new session in the directory `placement` proved placed where no
    /// seat's change can include it (#1091 ar3): the
    /// session of a box call over a worktree. Nothing is made before that
    /// proof, and nothing by name (#1091 ar4): the names below the
    /// ancestor the proof holds open are made or entered from its
    /// descriptor by the walk, following no link, so the tree is made in
    /// the parent proved; and the session keeps the workdir proved.
    ///
    /// The tree stands below the run state's root under the engine's
    /// protected per-user root, never in the worktree and never under
    /// `TMPDIR` (#1091 ar14, W2): the root the placement's protected walk
    /// made and holds, the engine's alone, is the walk's anchor; its two
    /// seat scratch roots, [`SESSIONS`] and [`SEAT_SCRATCH`], are made or
    /// narrowed to 0700 in it from that descriptor; and the tree is made in
    /// the session root's descriptor. Nothing is reached by a path again.
    pub fn placed(label: &str, placement: &Placement) -> Result<Session, SessionError> {
        let (held, standing, rest) = placement.held();
        let parent = walk::parents(held, standing, rest)?;
        let sessions = match placement.kind() {
            placement::Kind::State => {
                let state = Anchor::held(parent, standing.to_path_buf());
                private_dir(&state, Path::new(SEAT_SCRATCH), Existing::Narrow)?;
                private_dir(&state, Path::new(SESSIONS), Existing::Narrow)?
            }
            placement::Kind::Temporary => parent,
        };
        let made = Session::made_in(&sessions, placement.root(), label, (flock, create_lock));
        let mut session = made?;
        session.placed = Some(placement.placed());
        Ok(session)
    }

    /// Where this session was placed, if it was: what every box in it
    /// takes its masks from (#1091 ar10, M1).
    pub(crate) fn placement(&self) -> Option<&placement::Placed> {
        self.placed.as_ref()
    }

    /// Whether a box over `workdir` may run in this session: only one
    /// placed, for that workdir, by device and inode (#1091 ar4).
    pub fn placed_for(&self, workdir: &Path) -> Result<(), Misplaced> {
        match &self.placed {
            Some(placed) => placed.workdir.proves(workdir),
            None => Err(Misplaced::Unplaced {
                session: self.dir.clone(),
            }),
        }
    }

    /// A new session under `tmp`: a test hands in its own directory, so
    /// the host's temporary directory never holds a test's tree (#620).
    pub(super) fn create_under(tmp: &Path, label: &str) -> Result<Session, SessionError> {
        Session::create_in(tmp, label, flock, create_lock)
    }

    /// A test's session under its own `tmp`, placed for a box over
    /// `workdir` as production places one, Git answering "ignored" where
    /// it is asked: the session every box test hands `execute`.
    #[cfg(test)]
    pub(in crate::hands) fn placed_under(tmp: &Path, workdir: &Path, label: &str) -> Session {
        let ignored = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(true);
        let placement = Placement::of(&crate::hands::tests::homed(tmp), workdir, ignored).unwrap();
        Session::placed(label, &placement).unwrap()
    }

    /// A new session under `tmp`, trusted as named and made if absent,
    /// and no anchor: the host's `/tmp` is root's and sticky. No run state's
    /// folder: a server box's identity tree, whose place below a run state
    /// is its own slice's (#1091 ar9, Q5; B6).
    fn create_in(
        tmp: &Path,
        label: &str,
        lock: Flock,
        create: Create,
    ) -> Result<Session, SessionError> {
        std::fs::create_dir_all(tmp)?;
        let start = rustix::fs::open(tmp, DESCEND, Mode::empty()).map_err(said)?;
        Session::made_in(&start, tmp, label, (lock, create))
    }

    /// A new session in the directory `parent` holds, named `tmp`: made in
    /// it by the walk, owner-only through its descriptor whatever the
    /// umask (#1091 ar3), and renamed into place in it once locked.
    fn made_in(
        parent: &OwnedFd,
        tmp: &Path,
        label: &str,
        (lock, create): (Flock, Create),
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
        let dir = tmp.join(&name);
        // A make refused after its mkdir(2) leaves the staging entry it
        // made, under a name no reaper reads: it is removed in the held
        // parent, and only while it is the directory the make opened there,
        // by device and inode, so a replacement is left as the refusal
        // found it, and said (#1091 ar7, B5; ar10, P3).
        let at = OsStr::new(&staging);
        let (made, tree) = walk::made_fresh(parent.as_fd(), at, &staged);
        let tree = tree.inspect_err(|_| held::unstage(parent, at, &staged, made))?;
        let held = Held::of(parent, &staging, tree)?;
        // The directory removed is the one this call made above, under a
        // name `owner_pid` rejects, so no reaper would ever collect it: a
        // lock file that cannot be created must not leave it behind, even
        // when the create failed for want of a descriptor (`EMFILE`), and
        // a replacement standing at its name by then is left. The
        // create's own error is the one returned.
        let lock_file = create(held.tree()).inspect_err(|_| held.unstage(&staged))?;
        let mut session = Session {
            lock: lock_file,
            dir: staged,
            placed: None,
            held,
        };
        // A session holding no lock would read as unowned the moment its
        // pid reads as dead, as it does from another pid namespace: it
        // refuses instead, and dropping it removes the tree. The refusal
        // names the tree the operator would have met, not its staged name.
        lock(session.lock.as_fd()).map_err(|errno| SessionError::Lock {
            path: dir.join(LOCK),
            cause: said(errno),
        })?;
        // Published relative to the held parent, the names on either side
        // of the rename held to the tree (#1091 ar10, P3).
        session.held.publish(&name, (&session.dir, &dir))?;
        session.dir = dir;
        Ok(session)
    }

    /// The tree's published name: what the operator and the reaper read.
    /// No box call runs in it by that name ([`Session::anchor`]).
    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// The tree a box call is made in: the held descriptor, as an anchor,
    /// and only while the published name, in the held parent, is still
    /// that tree (#1091 ar7, B1). A session renamed or replaced since it
    /// was made refuses as [`Unprivate::Changed`].
    pub(crate) fn anchor(&self) -> std::io::Result<Anchor> {
        self.held.anchor(&self.dir)
    }

    /// Remove the tree through its held parent: refused, the replacement
    /// left as it stands, where its name is no longer the tree held.
    fn removed(&self) -> Result<Option<u64>, tree::Unheld> {
        self.held.remove(&self.dir)
    }

    /// Remove the tree when SIGTERM, SIGINT or SIGHUP ends the process,
    /// which then exits with the code `code` gives the signal, so the
    /// binary's one table of exit codes holds this one too.
    /// For a server blocked on its stdin: its `Drop` never runs then.
    pub fn remove_on_termination(&self, code: fn(i32) -> i32) -> Result<(), SessionError> {
        let mut signals = Signals::new(TERMINATION)?;
        let (dir, removal) = (self.dir.clone(), self.held.removal()?);
        std::thread::spawn(move || {
            // `forever` ends only when the handle is closed, and nothing
            // closes it: the first item is the first signal.
            let signal = signals.forever().next().unwrap_or(SIGTERM);
            removal.remove(&dir);
            std::process::exit(code(signal));
        });
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        held::said_unless_removed(self.removed());
    }
}

/// How the reaper opens a session root to list it: for reading, and never
/// through a link at its own name.
const LISTED: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// One tree a reaping read in its held session root: its name there, its
/// path for the words, the descriptor it was opened by there, its device
/// and inode, and whether its owner's pid reads dead.
struct Candidate {
    name: std::ffi::OsString,
    tree: PathBuf,
    held: OwnedFd,
    object: (u64, u64),
    dead: bool,
}

/// The trees in the held session root `root`, at `tmp`, the reaper reads:
/// a dead owner's, or one holding no lock file whatever its pid answers.
/// Each is opened relative to the root without following a link, and its
/// probe reads it by that descriptor, so what is removed is only the tree
/// the probe identified (#1091 ar10, P3). What each probe says decides.
///
/// The root is listed whole first, by name, holding no descriptor per
/// tree; each tree is opened only when its turn comes, and its descriptor
/// is gone before the next is opened (#1091 ar11, R3), so a backlog of any
/// size is reaped in one pass under a fixed descriptor limit. A tree that
/// cannot be opened, for want of a descriptor or anything else but its
/// being gone, is kept and said ([`Kept::Unopened`]), never dropped.
/// Each tree is opened by `open`: the reap's unseals a root its owner can
/// search but not read before it opens it where the open needs read
/// ([`held::UNSEALING`]); the listing's changes nothing ([`held::opened`]).
/// The root that cannot be listed, for want of a descriptor or anything
/// else, and an entry that cannot be read refuse the whole listing with
/// that errno, never read as an empty root (#1091 ar12, M2).
fn candidates<'root>(
    root: BorrowedFd<'root>,
    tmp: &Path,
    open: held::Open,
) -> Result<impl Iterator<Item = Result<Candidate, (PathBuf, Errno)>> + 'root, Errno> {
    use std::os::unix::ffi::OsStrExt;
    let mut named: Vec<(std::ffi::OsString, Pid)> = Vec::new();
    #[cfg(test)]
    if let Some(step) = LISTING.with_borrow_mut(Option::take) {
        step(tmp);
    }
    for entry in rustix::fs::Dir::read_from(root)? {
        let name = OsStr::from_bytes(entry?.file_name().to_bytes()).to_os_string();
        if let Some(pid) = name.to_str().and_then(owner_pid) {
            named.push((name, pid));
        }
    }
    let tmp = tmp.to_path_buf();
    Ok(named
        .into_iter()
        .filter_map(move |(name, pid)| candidate(root, tmp.join(&name), (name, pid), open)))
}

/// The tree `name` in the held root `root`, at `tree`, whose owner's pid is
/// `pid`, opened by `open` and read: `None` where it is gone or is a live
/// owner's that holds a lock file, and the errno where it cannot be opened.
fn candidate(
    root: BorrowedFd<'_>,
    tree: PathBuf,
    (name, pid): (std::ffi::OsString, Pid),
    open: held::Open,
) -> Option<Result<Candidate, (PathBuf, Errno)>> {
    let opened = open(root, &name);
    let (stat, held) = match opened.and_then(|fd| Ok((rustix::fs::fstat(&fd)?, fd))) {
        Err(Errno::NOENT) => return None,
        Err(errno) => return Some(Err((tree, errno))),
        Ok(looked) => looked,
    };
    let dead = !alive(pid);
    // A lockless tree is read whatever its pid answers: the pid may be
    // reused here or be a foreign namespace's, and the tree is kept and
    // said, never reaped.
    let read = dead || lockless(held.as_fd());
    let object = tree::identity_of(&stat);
    read.then_some(Ok(Candidate {
        name,
        tree,
        held,
        object,
        dead,
    }))
}

/// Remove the tree `found`, which its probe identified, relative to the
/// held root `root`, only while its name there is still that tree
/// ([`tree::remove_held`], #1091 ar10, P3): its root is set to 0700 through
/// the descriptor the probe read it by first, so a tree whose root its
/// owner can search but not read is still reached. A root that will not
/// take the mode is the held removal's own refusal, which opens it next.
fn removed(root: BorrowedFd<'_>, found: &Candidate) -> Result<Option<u64>, Kept> {
    #[cfg(test)]
    if let Some(step) = PROBED.with_borrow_mut(Option::take) {
        step(&found.tree);
    }
    let _refused_by_the_removal = tree::set_opened_mode(&found.held, 0o700);
    match tree::remove_held(root, &found.name, &found.tree, found.object) {
        Ok(removed) => Ok(removed),
        Err(tree::Unheld::Tree(error)) => Err(Kept::Unremovable(Unremovable(error))),
        Err(tree::Unheld::Replaced { .. } | tree::Unheld::Unidentified { .. }) => {
            Err(Kept::Replaced)
        }
    }
}

/// A test's step handed a path.
#[cfg(test)]
type Step = Box<dyn FnOnce(&Path)>;

#[cfg(test)]
thread_local! {
    /// A test's step once a reaping's probe answered that a tree may go and
    /// before it is removed, handed the tree's path: the window where a
    /// removal by name would reach whatever was put there since (#1091
    /// ar10, P3).
    static PROBED: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
    /// A test's step just before a session root is listed, handed its
    /// path: the window where a want of descriptors meets the root's own
    /// listing (#1091 ar12, M2).
    static LISTING: std::cell::RefCell<Option<Step>> =
        const { std::cell::RefCell::new(None) };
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

/// A typed reason from the hands reaper, kept whole until display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReapCause(std::sync::Arc<Kept>);

impl ReapCause {
    /// The old worktree layout root when that is why the reaper refused.
    pub fn legacy_root(&self) -> Option<&Path> {
        if let Kept::Unadmitted(admitted::Unadmitted::Legacy(root)) = self.0.as_ref() {
            return Some(root);
        }
        None
    }
}

impl fmt::Display for ReapCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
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

    /// Consume this report to keep the causes typed for the caller.
    pub fn into_kept(self) -> impl Iterator<Item = (PathBuf, ReapCause)> {
        self.kept
            .into_iter()
            .map(|(path, why)| (path, ReapCause(std::sync::Arc::new(why))))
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

/// The listing of the held session root `root`, at `tmp`: each tree the
/// reaping would remove there, with its count, and each it could not open
/// with that refusal as its count, one tree's descriptor held at a time
/// (#1091 ar11, R3).
fn list_in(root: BorrowedFd<'_>, tmp: &Path, lock: Flock) -> Vec<Listed> {
    let unlisted = |errno: Errno| Listed {
        tree: tmp.to_path_buf(),
        count: Err(TreeError::Io {
            path: tmp.to_path_buf(),
            cause: std::io::Error::other(Kept::Unlisted(errno)),
        }),
    };
    let listing = |found: Result<Candidate, (PathBuf, Errno)>| match found {
        Ok(found) => reapable(&probe(found.held.as_fd(), lock), found.dead).then(|| Listed {
            count: tree::count_tree_in(root, &found.name, &found.tree),
            tree: found.tree,
        }),
        Err((tree, errno)) => Some(Listed {
            count: Err(TreeError::Io {
                path: tree.clone(),
                cause: said(errno),
            }),
            tree,
        }),
    };
    match candidates(root, tmp, held::opened) {
        Ok(found) => found.filter_map(listing).collect(),
        Err(errno) => vec![unlisted(errno)],
    }
}

/// The reaping of the held session root `root`, at `tmp`: each tree read
/// and probed relative to it, and removed only as its probe identified it
/// (#1091 ar10, P3).
fn reap_in(root: BorrowedFd<'_>, tmp: &Path, lock: Flock) -> Reaped {
    let mut reaped = Reaped::default();
    let found = match candidates(root, tmp, held::UNSEALING) {
        Ok(found) => found,
        Err(errno) => {
            reaped.kept.push((tmp.to_path_buf(), Kept::Unlisted(errno)));
            return reaped;
        }
    };
    for found in found {
        let found = match found {
            Ok(found) => found,
            Err((tree, errno)) => {
                reaped.kept.push((tree, Kept::Unopened(errno)));
                continue;
            }
        };
        match probe(found.held.as_fd(), lock) {
            Probe::Unprobed(why) => reaped.kept.push((found.tree, Kept::Unprobed(why))),
            Probe::Unreadable(mode) => reaped.kept.push((found.tree, Kept::Unreadable(mode))),
            answered if reapable(&answered, found.dead) => match removed(root, &found) {
                Ok(Some(bytes)) => reaped.removed.push((found.tree, bytes)),
                Ok(None) => {}
                Err(kept) => reaped.kept.push((found.tree, kept)),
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
/// `probe` says what it met. The tree is the one held open.
fn lockless(tree: BorrowedFd<'_>) -> bool {
    let found = rustix::fs::statat(tree, LOCK, AtFlags::SYMLINK_NOFOLLOW);
    matches!(found, Err(Errno::NOENT))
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
/// through a symlink, and relative to the tree held open (#1091 ar10, P3).
fn probe(tree: BorrowedFd<'_>, lock: Flock) -> Probe {
    probe_at(tree, Path::new(LOCK), lock)
}

/// [`probe`] of the lock at `at` in the held directory `dir`: the tree's
/// own [`LOCK`], or, for a tree that cannot be opened to be read, its lock
/// reached through the tree's name by search alone (#1091 ar13, M3), so
/// the read-open fallback widens nothing the reaper's own check refuses.
fn probe_at(tree: BorrowedFd<'_>, at: &Path, lock: Flock) -> Probe {
    let mode = match rustix::fs::statat(tree, at, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => return Probe::Unprobed(Unprobed::NoLock),
        Err(errno) => return Probe::Unprobed(Unprobed::Stat(errno)),
        Ok(stat) if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile => {
            return Probe::Unprobed(Unprobed::NotRegular)
        }
        Ok(stat) => unprivate::mode(&stat),
    };
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match rustix::fs::openat(tree, at, flags, Mode::empty()) {
        Err(Errno::ACCESS) if mode & 0o400 == 0 => Probe::Unreadable(mode),
        Err(errno) => Probe::Unprobed(Unprobed::Open(errno)),
        Ok(fd) => match lock_is_free(fd.as_fd(), lock) {
            Ok(()) => Probe::Free,
            Err(Errno::WOULDBLOCK) => Probe::Held,
            Err(errno) => Probe::Unprobed(Unprobed::Lock(errno)),
        },
    }
}

#[cfg(test)]
mod legacy_tests;
#[cfg(test)]
mod reap_tests;
#[cfg(test)]
mod relative_tests;
#[cfg(test)]
mod tests;
