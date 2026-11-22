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

use super::super::namespace::{namespace_path, Namespace};
use super::super::session::{run_state, SEAT_SCRATCH, SESSIONS};
use super::BindRefused;

/// The roots a box masks, as each resolves: one that does not stand is
/// shown by no mount, and its first make is the engine's, at 0700, before
/// any box over it is built ([`super::super::Session::placed`]).
#[derive(Debug)]
pub(in crate::hands) struct Masked {
    roots: Vec<PathBuf>,
}

impl Masked {
    /// The seat scratch roots of the run state the artifact root
    /// `artifacts` stands in ([`run_state`]): an artifact root that is not
    /// one refuses, typed, before anything is mounted.
    pub(in crate::hands) fn of(artifacts: &Path) -> std::io::Result<Masked> {
        let state = run_state(artifacts).map_err(std::io::Error::other)?;
        let roots = [SESSIONS, SEAT_SCRATCH].map(|root| std::fs::canonicalize(state.join(root)));
        Ok(Masked {
            roots: roots.into_iter().flatten().collect(),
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
