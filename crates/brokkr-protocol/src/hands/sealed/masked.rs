//! The run state's seat scratch roots, masked from every workspace box
//! (#1091 ar8, P1). Every session tree, call scratch, overlay layer and
//! unboxed seat tree stands only below the engine's run-state anchor, in
//! [`SESSIONS`] and [`SEAT_SCRATCH`], a chain the engine owns at 0700. A
//! library's `.forge` and an adopter's `.brokkr/state` inside its
//! repository lie in the worktree the box binds read-write, so a seat could
//! create, rename or remove entries there. The box answers that: each root
//! the worktree or a read-write bind shows is covered by an empty 0700 tmpfs
//! once every writable mount and pin is made, so a seat sees and changes
//! only that tmpfs, and the mount point itself cannot be renamed or removed
//! from inside the box. The anchor above them is pinned already: the
//! artifact root beside them is held read-only, and every directory between
//! the worktree and it is a mount of its own (U8a). A writable bind lying in
//! a root refuses before anything is mounted, and one holding the anchor is
//! the evidence's refusal, for it holds the artifact root too. Each mask
//! passes the one destination check (#1091 ar4). The masks are one run
//! state's, so a writable view that shows another run state's seat scratch
//! root, at its root or nested in it, refuses before spawn (#1091 ar11,
//! R1).

use std::path::{Path, PathBuf};

use thiserror::Error;

use super::super::namespace::{namespace_path, Namespace};
use super::super::session::{run_state, Placed, SEAT_SCRATCH, SESSIONS};
use super::BindRefused;

/// The roots a box masks, as each resolves: one that does not stand is
/// shown by no mount, and its first make is the engine's, at 0700, before
/// any box over it is built ([`super::super::Session::placed`]).
#[derive(Debug)]
pub(in crate::hands) struct Masked {
    roots: Vec<PathBuf>,
}

/// Why a box has no masks to be built with, so is refused before anything
/// is mounted (#1091 ar10, M1).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(in crate::hands) enum Unmasked {
    /// Its session was placed in no run state, so there is no run state
    /// whose seat scratch roots it could mask.
    #[error(
        "hands box: its session was placed in no run state, so no run state's seat scratch \
         roots can be masked from it"
    )]
    Stateless,
    /// A seat scratch root of its run state is absent, is not a directory
    /// at its own name, or does not resolve, so it cannot be masked; the
    /// box is never built with it unmasked (#1091 ar10, M2).
    #[error(
        "hands box: the run state's seat scratch root '{}' cannot be masked: {cause}; no box is \
         built with it unmasked",
        root.display()
    )]
    Unresolved { root: PathBuf, cause: String },
    /// A writable view shows a run-state seat scratch root that is not one
    /// of this box's own masked roots: another run state's, at a library's
    /// `.forge` or an adopter's `.brokkr/state`, or one the view lies in.
    /// No box is built with it writable (#1091 ar11, R1).
    #[error(
        "hands box: the writable view '{}' shows the run-state seat scratch root '{}', which is \
         not one this box masks; no box is built with it writable",
        view.display(),
        root.display()
    )]
    Shown { view: PathBuf, root: PathBuf },
    /// A writable view holds more directories than one walk reads
    /// ([`WALKED_MOST`]), so whether it shows another run state's seat
    /// scratch root is not known, and the box refuses (#1091 ar11, R1).
    #[error(
        "hands box: the writable view '{}' holds more than {WALKED_MOST} directories, so the \
         walk for another run state's seat scratch roots cannot finish; no box is built over it",
        view.display()
    )]
    Unbounded { view: PathBuf },
    /// A directory in a writable view could not be read, so the walk for
    /// another run state's seat scratch roots cannot finish there
    /// (#1091 ar11, R1).
    #[error(
        "hands box: '{}' in the writable view '{}' cannot be read: {cause}; the walk for another \
         run state's seat scratch roots cannot finish, so no box is built over it",
        dir.display(),
        view.display()
    )]
    Unwalked {
        view: PathBuf,
        dir: PathBuf,
        cause: String,
    },
}

/// The most directories one writable view's walk reads before it refuses
/// ([`Unmasked::Unbounded`]): the bound that makes the walk finish, or
/// refuse, on any worktree (#1091 ar11, R1).
const WALKED_MOST: usize = 100_000;

#[cfg(test)]
thread_local! {
    /// The bound a test has the walk take for [`WALKED_MOST`]: the seam
    /// that shows the refusal past it without a hundred thousand
    /// directories.
    pub(in crate::hands) static WALK_BOUND: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// The most directories the walk reads: [`WALKED_MOST`].
fn bound() -> usize {
    #[cfg(test)]
    if let Some(most) = WALK_BOUND.get() {
        return most;
    }
    WALKED_MOST
}

/// The run-state anchors a seat scratch root stands in, as the layouts
/// name them: a library's `.forge`, and an adopter's `.brokkr/state`.
const ANCHORS: [&[&str]; 2] = [&[".forge"], &[".brokkr", "state"]];

/// Whether `path` stands where a run state's seat scratch root does: its
/// name [`SESSIONS`] or [`SEAT_SCRATCH`], directly in a run-state anchor
/// ([`ANCHORS`]).
fn at_position(path: &Path) -> bool {
    let mut names = path.iter().rev();
    let Some(name) = names.next() else {
        return false;
    };
    let above: Vec<_> = names.take(2).collect();
    let anchored = ANCHORS.iter().any(|anchor| {
        let rev = anchor.iter().rev();
        rev.zip(&above)
            .filter(|(want, got)| **want == **got)
            .count()
            == anchor.len()
    });
    (name == SESSIONS || name == SEAT_SCRATCH) && anchored
}

/// The directories standing in `dir`, in the view `view`, in name order; a
/// link is none. One that cannot be read refuses ([`Unmasked::Unwalked`]).
fn directories(view: &Path, dir: &Path) -> Result<Vec<PathBuf>, Unmasked> {
    let unwalked = |cause: std::io::Error| Unmasked::Unwalked {
        view: view.to_path_buf(),
        dir: dir.to_path_buf(),
        cause: cause.to_string(),
    };
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(unwalked)? {
        let entry = entry.map_err(unwalked)?;
        if entry.file_type().map_err(unwalked)?.is_dir() {
            found.push(entry.path());
        }
    }
    found.sort_unstable();
    Ok(found)
}

/// The seat scratch root `root` of a run state its placement resolved: a
/// directory standing at its own name, never through a link, or refused
/// ([`Unmasked::Unresolved`]). The run state is the placement's own
/// resolution, so the root's path is the one every mount is judged by.
fn standing(root: PathBuf) -> Result<PathBuf, Unmasked> {
    let cause = match std::fs::symlink_metadata(&root) {
        Ok(found) if found.is_dir() => return Ok(root),
        Ok(_) => "it is not a directory".to_string(),
        Err(cause) => cause.to_string(),
    };
    Err(Unmasked::Unresolved { root, cause })
}

/// Where a box takes its masks from (#1091 ar10, M1): every production
/// box from its session's placement; only the seams that name their own
/// session by path and place none (`execute_in`, `run_boxed_in`) from the
/// artifact root's run state.
#[derive(Debug, Clone, Copy)]
pub(in crate::hands) enum Masks<'a> {
    /// The run state the box's session was placed in ([`Masked::of`]).
    Placed(Option<&'a Placed>),
    /// The run state the box's artifact root stands in ([`Masked::named`]).
    Named,
}

impl Masks<'_> {
    /// The masks, for a box handed the artifact root `artifacts`.
    pub(in crate::hands) fn masked(self, artifacts: &Path) -> std::io::Result<Masked> {
        match self {
            Masks::Placed(placed) => Masked::of(placed),
            Masks::Named => Masked::named(artifacts),
        }
    }
}

impl Masked {
    /// The seat scratch roots of the run state `placed` proved and made
    /// them in, where its session was placed (#1091 ar10, M1): never the
    /// artifact root's parent, which is no proof of where the session
    /// stands. A session placed nowhere, or in no run state, refuses
    /// ([`Unmasked::Stateless`]).
    fn of(placed: Option<&Placed>) -> std::io::Result<Masked> {
        let state = placed.and_then(Placed::state).ok_or(Unmasked::Stateless);
        Masked::at(state.map_err(std::io::Error::other)?)
    }

    /// The seat scratch roots of the run state the artifact root
    /// `artifacts` stands in ([`run_state`]), for the seams that name their
    /// own session by path and place none (`execute_in`, `run_boxed_in`):
    /// an artifact root that is not one refuses, typed, before anything is
    /// mounted. Such a seam places no session and makes no run state, so
    /// it masks the roots that stand there and makes none; no production
    /// path builds a box's masks here, and every production box refuses a
    /// root that does not stand ([`Masked::at`]).
    fn named(artifacts: &Path) -> std::io::Result<Masked> {
        let state = run_state(artifacts).map_err(std::io::Error::other)?;
        let roots = [SESSIONS, SEAT_SCRATCH].map(|root| std::fs::canonicalize(state.join(root)));
        Ok(Masked {
            roots: roots.into_iter().flatten().collect(),
        })
    }

    /// The seat scratch roots of the run state `state`, as each resolves:
    /// every one, or the box refuses (#1091 ar10, M2). A root that is
    /// absent, is not a directory standing at its own name, or does not
    /// resolve is never dropped from the set, which would build the box
    /// with that root unmasked ([`Unmasked::Unresolved`]).
    fn at(state: &Path) -> std::io::Result<Masked> {
        let roots = [SESSIONS, SEAT_SCRATCH].map(|root| standing(state.join(root)));
        let roots = roots.into_iter().collect::<Result<_, _>>();
        Ok(Masked {
            roots: roots.map_err(std::io::Error::other)?,
        })
    }

    /// Whether the writable bind `bind`, whose source and destination are
    /// `paths`, lies outside every root, judged as each resolves: one that
    /// is a root or lies in one refuses ([`BindRefused::Masked`]).
    pub(super) fn outside(&self, bind: &str, paths: [&Path; 2]) -> Result<(), BindRefused> {
        for path in paths {
            let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            if let Some(root) = self.roots.iter().find(|root| resolved.starts_with(root)) {
                return Err(BindRefused::Masked {
                    bind: bind.to_string(),
                    root: root.clone(),
                });
            }
        }
        Ok(())
    }

    /// Whether the writable view `view`, a canonical source the box mounts
    /// read-write, shows no run-state seat scratch root but this box's own
    /// (#1091 ar11, R1): neither the view nor any directory above it stands
    /// at a root's position ([`at_position`]), and no directory within it
    /// does, but the box's own roots, which it masks and the walk does not
    /// enter. Any other refuses ([`Unmasked::Shown`]): the masks cover only
    /// the box's own run state, so a second live run state's sessions and
    /// unboxed seat trees in a writable view would be the seat's to change.
    ///
    /// The walk reads every directory of the view, following no link (a
    /// link is no directory it enters, and its target is judged where a
    /// view shows it), each directory's entries in name order, so the root
    /// it names is the same on every run. It is bounded: past
    /// [`WALKED_MOST`] directories it refuses ([`Unmasked::Unbounded`]),
    /// and a directory it cannot read refuses ([`Unmasked::Unwalked`]), so
    /// it finishes or the box is refused.
    pub(super) fn alone(&self, view: &Path) -> Result<(), Unmasked> {
        let shown = |root: &Path| Unmasked::Shown {
            view: view.to_path_buf(),
            root: root.to_path_buf(),
        };
        if let Some(root) = view.ancestors().find(|at| at_position(at)) {
            return Err(shown(root));
        }
        // A view that is no directory holds none to walk: a file, or a
        // source absent, which a `--bind-try` does not mount at all.
        if !std::fs::symlink_metadata(view).is_ok_and(|found| found.is_dir()) {
            return Ok(());
        }
        let mut stack = vec![view.to_path_buf()];
        let mut walked = 0;
        while let Some(dir) = stack.pop() {
            walked += 1;
            if walked > bound() {
                let view = view.to_path_buf();
                return Err(Unmasked::Unbounded { view });
            }
            let found = directories(view, &dir)?.into_iter();
            let entered: Vec<PathBuf> = found.filter(|at| !self.roots.contains(at)).collect();
            if let Some(root) = entered.iter().find(|at| at_position(at)) {
                return Err(shown(root));
            }
            stack.extend(entered.into_iter().rev());
        }
        Ok(())
    }

    /// Mask each root the writable mount of `source`, shown in the box at
    /// `seen`, holds: an empty 0700 tmpfs at the place it is shown.
    pub(super) fn mask(&self, namespace: &mut Namespace, source: &Path, seen: &Path) {
        let Ok(source) = std::fs::canonicalize(source) else {
            return;
        };
        for root in &self.roots {
            if let Ok(rel) = root.strip_prefix(&source) {
                namespace.mask(&namespace_path(&seen.join(rel)));
            }
        }
    }
}
