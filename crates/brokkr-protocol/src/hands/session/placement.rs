//! Where a box call's session tree may stand (#1091 ar3, ar4, ar8): the
//! one placement check, run before any session entry is made, which serve,
//! exec, doctor's probe and every call they make share. Every session tree
//! stands in one place, whatever the engine's `TMPDIR`: the run state's
//! root under the engine's protected per-user root,
//! `HOME/.local/state/brokkr/run-states/<key>/hands` ([`Keyed`],
//! [`SESSIONS`]), which no box can write (#1091 ar14, W2). Its session
//! root is judged against the Git worktree that contains the box's
//! workdir: outside it, it is admitted; inside it, only beneath a path Git
//! reports ignored in that repository, asked of the caller's asker
//! (brokkr-runtime's `places::git_ignored`, which this crate cannot
//! reach); anything else refuses. The proof holds the root the protected
//! walk made by descriptor and the workdir it proved by identity, so the
//! session is made in the root it proved and runs no box over another.

use std::ffi::OsString;
use std::fmt::Display;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use thiserror::Error;

use rustix::io::Errno;

use super::admitted::Unadmitted;
use super::opener::{self, identity, unresolved};
use super::{Keyed, StateKey};

/// The proof that a run state's session root is placed where no seat's
/// change can include a session tree made in it, for one workdir: the
/// session root as named, the run state's root under the protected root
/// held open as the protected walk made it (a temporary directory's
/// longest existing ancestor and the names below it not made yet), and the
/// workdir it was proved for, by device and inode. A session is made from
/// the held directory by the walk ([`super::Session::placed`]), never by
/// name. Only [`Placement::of`] makes one.
#[derive(Debug)]
pub struct Placement {
    root: PathBuf,
    held: OwnedFd,
    standing: PathBuf,
    rest: Vec<OsString>,
    workdir: Proved,
    /// The worktree Git named for the workdir (#1091 ar7, B2), and whether
    /// a repository holds it at all (#1091 ar8).
    worktree: (Proved, bool),
    /// Where the session's tree is made: below a run state, or in a
    /// temporary directory as before #1091 ar8 ([`Placement::temporary`]).
    kind: Kind,
    /// The run state's key, for a run state's root: which legacy seat
    /// scratch roots of the worktree are its own (#1091 ar14, W2).
    key: Option<StateKey>,
}

/// What a placement's directory is to the session made under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// A run state's root under the engine's protected per-user root,
    /// made and held by the protected walk: the walk's anchor, its
    /// [`SEAT_SCRATCH`] and [`SESSIONS`] made or narrowed to 0700, and the
    /// tree made in its session root (#1091 ar14, W2).
    State,
    /// The engine's temporary directory, held itself as #1091 ar7 held it
    /// and the tree made in it: a server box's identity tree, which the broker's sealed
    /// sources pin there (#1091 ar8: its move below a run state is blocked
    /// outside this unit).
    Temporary,
}

/// The workdir a placement or a placed session was proved for: its path as
/// it resolved, and its device and inode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Proved {
    path: PathBuf,
    object: (u64, u64),
}

/// What a placed session keeps of its placement (#1091 ar10, M1): the
/// workdir it was proved for and, where it was placed in a run state's
/// root, the worktree Git named for it, whose layout positions hold the
/// legacy seat scratch roots every box in the session masks
/// ([`crate::hands::sealed::Masked::of`]; #1091 ar14, W2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(super) workdir: Proved,
    legacy: Option<(PathBuf, StateKey)>,
}

impl Placed {
    /// The worktree the session's run state was placed for, as Git named
    /// it, and that run state's key: `None` for a session made in a
    /// temporary directory.
    pub(crate) fn legacy(&self) -> Option<(&Path, &StateKey)> {
        (self.legacy.as_ref()).map(|(worktree, key)| (worktree.as_path(), key))
    }
}

/// Why a temporary directory is refused as a session tree's place, before
/// anything is made in it (#1091 ar3), or a placement or a session is
/// refused for the box it was handed (#1091 ar4).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Misplaced {
    /// It, or the worktree, has an existing ancestor that does not
    /// resolve: a dangling link, or one the engine cannot read.
    #[error("hands run state '{}' cannot be resolved: {cause}", path.display())]
    Unresolved { path: PathBuf, cause: String },
    /// What does not stand yet names its way through `..`: where it would
    /// land is not known until it is made, so it is not admitted.
    #[error(
        "hands run state '{}' names its way through '..' below what stands, so where \
         it lands cannot be proved before it is made",
        path.display()
    )]
    Parent { path: PathBuf },
    /// It resolves inside the worktree, beneath no path Git reports
    /// ignored there, so a seat's change could include the session tree.
    #[error(
        "hands session root '{}' resolves inside the worktree '{}' beneath no path Git ignores \
         there, where a seat's change could include a session tree; keep the engine's run state \
         outside the worktree or beneath an ignored path",
        root.display(),
        workdir.display()
    )]
    Unignored { root: PathBuf, workdir: PathBuf },
    /// It resolves inside the worktree, and Git could not say whether it
    /// is ignored there.
    #[error(
        "hands session root '{}' resolves inside the worktree '{}', and Git could not say \
         whether it is ignored there: {detail}",
        root.display(),
        workdir.display()
    )]
    Unasked {
        root: PathBuf,
        workdir: PathBuf,
        detail: String,
    },
    /// The placement, or the session made under it, was proved for
    /// another workdir than the box it is handed (#1091 ar4).
    #[error(
        "hands placement was proved for the workdir '{}', not for '{}'; no box runs over a \
         workdir its session's placement did not prove",
        proved.display(),
        workdir.display()
    )]
    Elsewhere { proved: PathBuf, workdir: PathBuf },
    /// A box call was handed a session made without a placement proof
    /// (#1091 ar4).
    #[error(
        "hands session '{}' was made without a placement proof, so no box call runs in it",
        session.display()
    )]
    Unplaced { session: PathBuf },
    /// A `.git` entry stands at the workdir or above it, and Git could not
    /// name the worktree that contains it (#1091 ar7, B2).
    #[error(
        "hands workdir '{}' stands in a Git checkout, and Git could not name its worktree: \
         {detail}",
        workdir.display()
    )]
    Ungitted { workdir: PathBuf, detail: String },
    /// The worktree a placement proved against is no longer the one Git
    /// names for its workdir (#1091 ar7, B2).
    #[error(
        "hands placement was proved against the worktree '{}', but Git now names '{}' for its \
         workdir; no box runs on a placement whose worktree is not its workdir's",
        proved.display(),
        worktree.display()
    )]
    Rerooted { proved: PathBuf, worktree: PathBuf },
    /// The artifact root a box was handed is not `artifacts` in a run
    /// state, the one place its sessions are anchored (#1091 ar8, P1).
    #[error(
        "hands artifact root '{}' is not the '{ARTIFACTS}' directory of a run state, so no run \
         state anchors the box's session tree",
        artifacts.display()
    )]
    Unanchored { artifacts: PathBuf },
    /// A link stands between the run state's repository root and its
    /// anchor, at the anchor, or at one of its seat scratch roots: no run
    /// state is placed through one, so its sessions and seat scratch stand
    /// only where it is named (#1091 ar12, H1).
    #[error(
        "hands run state '{}' would be placed through '{}', which is a link; no run state is \
         placed through one, so its sessions and seat scratch stand only where it is named",
        state.display(),
        at.display()
    )]
    Linked { state: PathBuf, at: PathBuf },
    /// The run state's root under the engine's protected per-user root
    /// could not be reached by the protected walk (#1091 ar14, W2).
    #[error("hands run state root: {0}")]
    Unprotected(#[from] crate::protected::Unprotected),
}

/// The run-state anchors, as the layouts name them from the repository's
/// root down: a library's `.forge`, and an adopter's `.brokkr/state`
/// (decision 0083). brokkr-runtime's `places::LIBRARY_STATE`, `FOLDER` and
/// `STATE`, which this crate cannot reach: copies held to their sources by
/// brokkr-runtime's `seat_tree` parity test (0071 ruling 5; #1091 ar12,
/// L1), which is this item's consumer outside the crate.
pub const RUN_STATE_ANCHORS: [&[&str]; 2] = [&[".forge"], &[".brokkr", "state"]];

/// The run state's directory every box call's session tree stands in
/// (#1091 ar8, P1), whatever the engine's `TMPDIR`: engine-owned and 0700,
/// and masked from every workspace box.
pub(crate) const SESSIONS: &str = "hands";

/// The run state's directory the unboxed seat trees stand in, brokkr-
/// runtime's `engine::SEAT_SCRATCH`, which this crate cannot reach: a copy
/// held to its source by brokkr-runtime's `seat_tree` tests (0071 ruling
/// 5). Every workspace box masks it beside [`SESSIONS`] (#1091 ar8, P1).
pub const SEAT_SCRATCH: &str = "scratch";

/// The artifact root's name in the run state (decision 0083), which the
/// engine's `engine::boxed::artifact_root` makes and hands every box.
const ARTIFACTS: &str = "artifacts";

/// The run state the artifact root `artifacts` stands in: its parent, where
/// it is the run state's [`ARTIFACTS`] directory, as the engine hands every
/// box ([`Misplaced::Unanchored`] otherwise). A box's session is anchored
/// there (#1091 ar8, P1).
pub fn run_state(artifacts: &Path) -> Result<&Path, Misplaced> {
    let unanchored = || Misplaced::Unanchored {
        artifacts: artifacts.to_path_buf(),
    };
    match (artifacts.file_name(), artifacts.parent()) {
        (Some(name), Some(state)) if name == ARTIFACTS && artifacts.is_absolute() => Ok(state),
        _ => Err(unanchored()),
    }
}

impl Placement {
    /// Prove where a session tree of the run state whose root is `keyed`
    /// may stand for a box over `workdir`, inside the Git worktree that
    /// contains it as Git itself answers from the workdir (`git rev-parse
    /// --show-toplevel`, #1091 ar7, B2); no caller names it, and the proof
    /// binds it by device and inode. The session root is the root's
    /// [`SESSIONS`] under the engine's protected per-user root, never in
    /// the worktree and whatever the engine's `TMPDIR` (#1091 ar14, W2).
    /// Outside the worktree, it is admitted; inside, as it is only where
    /// the worktree holds HOME, only where `ignored` answers that Git
    /// ignores it relative to the worktree, asked as the directory it will
    /// be (a trailing `/`); any other answer refuses. Then the root is made
    /// and held by the protected walk from `/`, following no link
    /// ([`Misplaced::Unprotected`]); nothing is made before the proof.
    pub fn of<E: Display>(
        keyed: &Keyed,
        workdir: &Path,
        ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
    ) -> Result<Placement, Misplaced> {
        let state = keyed.path();
        let root = state.join(SESSIONS);
        let (workdir, worktree) = proved(&root, workdir, ignored)?;
        // The root is made and held by the protected walk only once the
        // proof stands: nothing is made before it (#1091 ar14, W2).
        let held = keyed.made()?;
        Ok(Placement {
            root,
            held,
            standing: state,
            rest: Vec::new(),
            workdir,
            worktree,
            kind: Kind::State,
            key: Some(keyed.key().clone()),
        })
    }

    /// Prove where a session tree made directly in the temporary directory
    /// `tmp` may stand for a box over `workdir`, by [`Placement::of`]'s one
    /// check, `tmp` itself the root Git is asked of: the server box's
    /// identity tree, as #1091 ar7 placed it.
    pub(crate) fn temporary<E: Display>(
        tmp: &Path,
        workdir: &Path,
        ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
    ) -> Result<Placement, Misplaced> {
        let (held, standing, rest) = opener::resolved(tmp, tmp)?;
        let root = rest.iter().fold(standing.clone(), |at, part| at.join(part));
        let (workdir, worktree) = proved(&root, workdir, ignored)?;
        Ok(Placement {
            root,
            held,
            standing,
            rest,
            workdir,
            worktree,
            kind: Kind::Temporary,
            key: None,
        })
    }

    /// What its directory is to the session made under it.
    pub(super) fn kind(&self) -> Kind {
        self.kind
    }

    /// The session root as named: `<root>/hands`, or the temporary
    /// directory.
    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// The run state's root as named, the session root's parent.
    pub(super) fn state(&self) -> &Path {
        self.root.parent().unwrap_or(&self.root)
    }

    /// The directory the proof holds, its path and the names below it the
    /// session's walk makes or enters: the run state's root itself, with
    /// none, or a temporary directory's longest existing ancestor.
    pub(super) fn held(&self) -> (BorrowedFd<'_>, &Path, &[OsString]) {
        (self.held.as_fd(), &self.standing, &self.rest)
    }

    /// Remove every dead owner's session tree in the session root, and keep,
    /// saying why, each one whose lock cannot be probed: the next start's
    /// reap, now that no session stands under `TMPDIR` (#1091 ar8, P1).
    /// Nothing is made; an absent root reaps nothing. The run state's root
    /// is the one the protected walk made and the proof holds (#1091 ar14,
    /// W2), and its session root and seat scratch root are admitted from
    /// its descriptor before anything in them is touched (#1091 ar11, R2):
    /// each owned by the engine's uid and exactly 0700. A root the session
    /// made next would refuse, or a link at one, is kept whole and said,
    /// every tree in it as it stood. A temporary directory's placement
    /// reaps the directory it resolved to, admitted as the engine's
    /// temporary directory is (#1091 ar12, H3).
    pub fn reap(&self) -> super::Reaped {
        let (flock, root) = (super::flock, &self.root);
        match self.kind {
            Kind::State => {
                let admitted = super::admitted::held_roots(self.held.as_fd(), self.state());
                super::admitted::reaping(admitted.map_err(super::Kept::Unadmitted), root, flock)
            }
            Kind::Temporary => match self.parent() {
                Ok(None) => super::Reaped::default(),
                Err(why) => super::admitted::kept_whole(root, super::Kept::Untrusted(why)),
                Ok(Some(_)) => super::reap_dead_sessions_in(root, flock),
            },
        }
    }

    /// A temporary directory itself, opened from the held ancestor through
    /// the names below it, none followed through a link
    /// ([`opener::descended`]); `None` only where a name is absent. A held
    /// ancestor that cannot be cloned, a want of descriptors included, or a
    /// name that cannot be opened as a directory is the typed refusal at
    /// that name, never absence (#1091 ar13, M4).
    fn parent(&self) -> Result<Option<OwnedFd>, Unadmitted> {
        let mut at = self.standing.clone();
        let unopened = |at: &Path, errno| Unadmitted::Unopened(at.to_path_buf(), errno);
        let errno = |cause: std::io::Error| Errno::from_io_error(&cause).unwrap_or(Errno::IO);
        let mut held = (self.held.try_clone()).map_err(|cause| unopened(&at, errno(cause)))?;
        for name in &self.rest {
            at.push(name);
            match opener::descended(held.as_fd(), name) {
                Ok(Some(below)) => held = below,
                Ok(None) => return Ok(None),
                Err(errno) => return Err(unopened(&at, errno)),
            }
        }
        Ok(Some(held))
    }

    /// What a session made under it keeps: the workdir it was proved for
    /// and, for a run state, the worktree Git named for it (#1091 ar10, M1;
    /// ar14, W2).
    pub(super) fn placed(&self) -> Placed {
        let worktree = self.worktree.0.path.clone();
        Placed {
            workdir: self.workdir.clone(),
            legacy: self.key.clone().map(|key| (worktree, key)),
        }
    }

    /// This placement, for a box over `workdir`: the workdir it was proved
    /// for, by device and inode, or refused ([`Misplaced::Elsewhere`]); and
    /// the worktree it proved against still Git's answer for that workdir,
    /// by device and inode, or refused ([`Misplaced::Rerooted`], #1091 ar7).
    pub fn proves(&self, workdir: &Path) -> Result<(), Misplaced> {
        self.workdir.proves(workdir)?;
        let (proved, gitted) = &self.worktree;
        let (now, named) = worktree_of(&self.workdir.path)?;
        match identity(&now) {
            Ok(object) if object == proved.object && named == *gitted => Ok(()),
            _ => Err(Misplaced::Rerooted {
                proved: proved.path.clone(),
                worktree: now,
            }),
        }
    }
}

/// The one check [`Placement::of`] and [`Placement::temporary`] share: the
/// workdir proved, the worktree Git names for it proved and whether a
/// repository holds it, and the session root `root` admitted against it,
/// asked of `ignored` where it lies inside.
fn proved<E: Display>(
    root: &Path,
    workdir: &Path,
    ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
) -> Result<(Proved, (Proved, bool)), Misplaced> {
    let workdir = Proved::of(workdir)?;
    let (named, gitted) = worktree_of(&workdir.path)?;
    let worktree = Proved::of(&named)?;
    // A workdir no repository holds has no change set: nothing a tree in
    // it could be included in (#1091 ar8, P1).
    if let (Ok(rel), true) = (root.strip_prefix(&worktree.path), gitted) {
        beneath_ignored(root, rel, &worktree.path, ignored)?;
    }
    Ok((workdir, (worktree, gitted)))
}

/// The Git worktree that contains `workdir`, as Git answers it
/// ([`crate::hands::git::toplevel`]), and whether a repository holds it:
/// the workdir itself, `false`, where none does; refused in Git's words
/// where one stands and Git cannot name it ([`Misplaced::Ungitted`]).
fn worktree_of(workdir: &Path) -> Result<(PathBuf, bool), Misplaced> {
    match crate::hands::git::toplevel(workdir) {
        Ok(Some(found)) => Ok((found, true)),
        Ok(None) => Ok((workdir.to_path_buf(), false)),
        Err(cause) => Err(Misplaced::Ungitted {
            workdir: workdir.to_path_buf(),
            detail: cause.to_string(),
        }),
    }
}

/// `root`, at `rel` inside `worktree`, admitted only where `ignored`
/// answers that Git ignores it there, asked as the directory it will be.
fn beneath_ignored<E: Display>(
    root: &Path,
    rel: &Path,
    worktree: &Path,
    ignored: impl FnOnce(&Path, &str) -> Result<bool, E>,
) -> Result<(), Misplaced> {
    let unignored = || Misplaced::Unignored {
        root: root.to_path_buf(),
        workdir: worktree.to_path_buf(),
    };
    let rel = rel.to_str().ok_or_else(unignored)?;
    match ignored(worktree, &format!("{rel}/")) {
        Ok(true) => Ok(()),
        Ok(false) => Err(unignored()),
        Err(detail) => Err(Misplaced::Unasked {
            detail: detail.to_string(),
            root: root.to_path_buf(),
            workdir: worktree.to_path_buf(),
        }),
    }
}

impl Proved {
    /// `workdir` as it resolves, with its device and inode.
    fn of(workdir: &Path) -> Result<Proved, Misplaced> {
        let unproved = |cause| unresolved(workdir, cause);
        let path = std::fs::canonicalize(workdir).map_err(unproved)?;
        let object = identity(&path).map_err(unproved)?;
        Ok(Proved { path, object })
    }

    /// Whether `workdir` is the one proved, by device and inode, or the
    /// refusal that names both.
    pub(super) fn proves(&self, workdir: &Path) -> Result<(), Misplaced> {
        let elsewhere = || Misplaced::Elsewhere {
            proved: self.path.clone(),
            workdir: workdir.to_path_buf(),
        };
        match identity(workdir) {
            Ok(object) if object == self.object => Ok(()),
            _ => Err(elsewhere()),
        }
    }
}
