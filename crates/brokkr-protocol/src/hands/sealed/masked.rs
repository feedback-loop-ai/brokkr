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
//! passes the one destination check (#1091 ar4).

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
}

/// The seat scratch root `root` as it resolves: a directory standing at its
/// own name, never through a link, or refused ([`Unmasked::Unresolved`]).
fn resolved(root: &Path) -> Result<PathBuf, Unmasked> {
    let unresolved = |cause: String| Unmasked::Unresolved {
        root: root.to_path_buf(),
        cause,
    };
    match std::fs::symlink_metadata(root) {
        Ok(found) if found.is_dir() => {}
        Ok(_) => return Err(unresolved("it is not a directory".to_string())),
        Err(cause) => return Err(unresolved(cause.to_string())),
    }
    std::fs::canonicalize(root).map_err(|cause| unresolved(cause.to_string()))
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
        let roots = [SESSIONS, SEAT_SCRATCH].map(|root| resolved(&state.join(root)));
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
        let roots = [SESSIONS, SEAT_SCRATCH].map(|root| resolved(&state.join(root)));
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
