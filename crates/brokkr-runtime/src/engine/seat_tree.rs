//! The attempt's seat-tree record and the tree it makes (decision 0104
//! rulings 6 and 7, slice 5b): the row is appended before the tree, and the
//! tree's two private directories are made only after it. A refused record
//! returns the spawn's refusal and makes no tree. The unboxed environment
//! is composed here too, so `engine.rs` keeps only the call site.

use std::collections::BTreeMap;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use brokkr_protocol::hands::{private_dir, Anchor, Existing, HandsSpec, Keyed};
use brokkr_protocol::protected::Unprotected;
use brokkr_store::StoreError;
use thiserror::Error;

use super::{is_exec_dispatch, network_prefix_if, Engine, Unboxed, SEAT_SCRATCH};

/// The two ids one attempt carries: the effect it serves and the attempt id
/// the engine minted. A parameter object, so [`super::Engine::compose_at`]
/// keeps its seven parameters and gains no suppression.
#[derive(Debug, Clone, Copy)]
pub(in crate::engine) struct AttemptIds<'a> {
    pub(in crate::engine) effect: &'a str,
    pub(in crate::engine) attempt: &'a str,
}

impl<'a> AttemptIds<'a> {
    pub(in crate::engine) const fn new(effect: &'a str, attempt: &'a str) -> Self {
        AttemptIds { effect, attempt }
    }
}

/// Why an unboxed spawn has no environment: its seat-tree row was refused,
/// or the tree the row names could not be made. Its `Display` is the spawn's
/// refusal, word for word.
#[derive(Debug, Error)]
pub(super) enum Unready {
    /// The append was refused; the store's own words are the cause.
    #[error("the seat tree record for attempt '{attempt}' was not written: {cause}")]
    Unrecorded {
        attempt: String,
        #[source]
        cause: StoreError,
    },
    /// The row stands but a private directory of the tree cannot be made.
    #[error(
        "the seat tree for attempt '{attempt}' could not be made at '{}': {cause}",
        path.display()
    )]
    Unmade {
        attempt: String,
        path: PathBuf,
        #[source]
        cause: std::io::Error,
    },
    /// A private directory was made but is not owner-only: the attempt is
    /// refused, and the directory is not repaired (0001, #1091).
    #[error(
        "the seat tree for attempt '{attempt}' is not owner-only at '{}': its mode is {mode:o}, \
         not 700",
        path.display()
    )]
    Unnarrowed {
        attempt: String,
        path: PathBuf,
        mode: u32,
    },
    /// The run state's root under the engine's protected per-user root
    /// cannot be reached by the protected walk (#1091 ar14, W2): a link,
    /// or a component another user owns or someone else may write.
    /// Nothing is made below it.
    #[error("the seat tree for attempt '{attempt}' is not placed: {cause}")]
    Unprotected {
        attempt: String,
        #[source]
        cause: Unprotected,
    },
    /// The engine has no HOME under which to record and place this tree.
    #[error("the seat tree for attempt '{attempt}' is not placed: the engine has no HOME")]
    Homeless { attempt: String },
    /// What stands at a private directory's path just before the spawn is
    /// not the directory made and checked there: the seat would be handed
    /// another, so the attempt is refused and nothing is changed (#1091).
    #[error(
        "the seat tree for attempt '{attempt}' changed at '{}' after it was made and checked: \
         {cause}",
        path.display()
    )]
    Changed {
        attempt: String,
        path: PathBuf,
        #[source]
        cause: std::io::Error,
    },
}

#[cfg(test)]
thread_local! {
    /// A test's step once both private directories are made and checked
    /// and before they are observed again for the spawn: the window where
    /// an entry replaced would hand the seat another directory.
    pub(super) static CHECKED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// The unboxed tree's maker: [`private_dir`], keeping a leaf that already
/// stands as it stands. Every member of a panel and every step of a
/// sequence shares one attempt's tree, so each after the first re-enters
/// the 0700 leaf the first made; a wider leaf is observed and refused,
/// not narrowed: this path repairs nothing it did not make (0001, #1091).
fn kept(anchor: &Anchor, below: &Path) -> std::io::Result<OwnedFd> {
    private_dir(anchor, below, Existing::Keep)
}

/// The run state's root under the engine's protected per-user root,
/// `HOME/.local/state/brokkr/run-states/<key>/`, opened as the walk's
/// anchor (#1091 ar14, W2: [`Keyed::anchor`]): reached by the protected
/// walk from `/`, every component judged and none followed through a link,
/// and made the engine's alone at 0700 where absent. Nothing of the
/// worktree is opened, so a link a boxed seat plants on the run state's
/// chain there moves nothing; a refusal is typed
/// ([`Unready::Unprotected`]) before anything is made below the root.
fn anchored(attempt: &str, keyed: &Keyed) -> Result<Anchor, Unready> {
    keyed.anchor().map_err(|cause| Unready::Unprotected {
        attempt: attempt.to_string(),
        cause,
    })
}

/// Make one private directory of the tree, `below` the run's state
/// `anchor`, with `make`, then observe the directory it opened: one that
/// is not exactly 0700 refuses. Production passes [`kept`], the
/// box's own rule for its private HOME and `/tmp`, so the umask cannot
/// widen either kind's (0071 ruling 5), and no link below the anchor is
/// followed; a test passes a maker that leaves the umask's mode. The mode
/// is read from the descriptor, never by the path, which a link could
/// redirect (#1091), and that descriptor is returned, for the spawn to be
/// held to ([`unchanged`]).
fn private_with(
    make: fn(&Anchor, &Path) -> std::io::Result<OwnedFd>,
    attempt: &str,
    anchor: &Anchor,
    below: &Path,
) -> Result<OwnedFd, Unready> {
    let path = anchor.path().join(below);
    let unmade = |cause| Unready::Unmade {
        attempt: attempt.to_string(),
        path: path.clone(),
        cause,
    };
    let made = std::fs::File::from(make(anchor, below).map_err(unmade)?);
    let mode = made.metadata().map_err(unmade)?.mode() & 0o7777;
    if mode != 0o700 {
        return Err(Unready::Unnarrowed {
            attempt: attempt.to_string(),
            path,
            mode,
        });
    }
    Ok(made.into())
}

/// Hold each private directory's path to the directory made and checked
/// there, `held` (#1091 ar3): the last thing this module does before the
/// environment naming them goes to the spawn. A path that no longer
/// reaches it, walked from the anchor following no link, refuses.
fn unchanged(attempt: &str, anchor: &Anchor, held: [(&Path, OwnedFd); 2]) -> Result<(), Unready> {
    for (below, fd) in held {
        brokkr_protocol::hands::unchanged(anchor, below, fd.as_fd()).map_err(|cause| {
            Unready::Changed {
                attempt: attempt.to_string(),
                path: anchor.path().join(below),
                cause,
            }
        })?;
    }
    Ok(())
}

/// What an unboxed exec dispatch's seat-tree step yielded: the three states
/// `compose_at` reads, so neither a ready environment nor a refusal is a
/// bare option.
pub(super) enum Made {
    /// A boxed dispatch, a site with no hands, or no exec dispatch: no row
    /// and no tree.
    NotUnboxed,
    /// The row is recorded and the tree made: the environment it starts in.
    Ready(Unboxed),
    /// The row or the tree was refused: the spawn carries these words.
    Refused(Unready),
}

impl Made {
    /// The environment, when the row and the tree stand.
    pub(super) fn unboxed(&self) -> Option<&Unboxed> {
        match self {
            Made::Ready(unboxed) => Some(unboxed),
            Made::NotUnboxed | Made::Refused(_) => None,
        }
    }

    /// The refusal, when the row or the tree was refused.
    pub(super) fn refusal(self) -> Option<Unready> {
        match self {
            Made::Refused(refusal) => Some(refusal),
            Made::NotUnboxed | Made::Ready(_) => None,
        }
    }
}

impl Engine {
    /// The run state this run's journal, results, artifacts and store
    /// stand in, its anchor in the worktree: what a run's start reaps a
    /// legacy session root of beside the engine's temporary directory
    /// (#1091 ar11, R3; ar14, L1).
    pub fn run_state(&self) -> PathBuf {
        self.run_local()
    }

    /// The root this run state's hands and scratch stand in, under the
    /// engine's protected per-user root (#1091 ar14, W2): its key under
    /// the engine's HOME, when the engine resolves one ([`home`]).
    pub fn keyed(&self) -> Option<Keyed> {
        keyed(&self.run_local())
    }
}

/// The run state's keyed root, when the engine has a HOME.
pub(crate) fn keyed(state: &Path) -> Option<Keyed> {
    home().map(|home| Keyed::of(&home, state))
}

#[cfg(test)]
thread_local! {
    /// The HOME a unit test hands its engine: the seam that keeps every
    /// test's run-state root under a HOME of its own.
    pub(crate) static HOME: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// The engine's HOME, which its run states' roots stand under: the one the
/// broker resolves ([`brokkr_protocol::hands::engine_home`]), read from the
/// engine's environment. A unit test has none unless it hands one of its
/// own ([`HOME`]), so no test reaches the real HOME; none refuses every
/// unboxed seat, typed, as a HOME that names nothing does.
pub(crate) fn home() -> Option<PathBuf> {
    #[cfg(test)]
    return HOME.with_borrow(Clone::clone);
    #[cfg(not(test))]
    {
        let environment: BTreeMap<String, String> = std::env::vars().collect();
        brokkr_protocol::hands::engine_home(&environment)
    }
}

/// Record the rooted attempt before opening or making its scratch tree.
fn recorded_anchor(engine: &mut Engine, ids: AttemptIds<'_>) -> Result<Anchor, Unready> {
    let keyed = engine.keyed().ok_or_else(|| Unready::Homeless {
        attempt: ids.attempt.to_string(),
    })?;
    let root = keyed.path().join(SEAT_SCRATCH);
    engine
        .store
        .record_seat_tree(&engine.run_id, ids.effect, ids.attempt, &root)
        .map_err(|cause| Unready::Unrecorded {
            attempt: ids.attempt.to_string(),
            cause,
        })?;
    // The protected walk holds the root even when the worktree's anchor
    // moves. Every scratch component below it is reached from its handle.
    anchored(ids.attempt, &keyed)
}

/// The unboxed spawn's environment, its tree made only once its row is
/// recorded. A refused record or an unmade tree is the spawn's refusal, so
/// no tree is made after a refused append.
pub(super) fn unboxed(
    engine: &mut Engine,
    ids: AttemptIds<'_>,
    spec: &HandsSpec,
) -> Result<Unboxed, Unready> {
    let anchor = recorded_anchor(engine, ids)?;
    let below = Path::new(SEAT_SCRATCH).join(ids.attempt);
    let (home, tmp) = (below.join("home"), below.join("tmp"));
    let home_fd = private_with(kept, ids.attempt, &anchor, &home)?;
    let tmp_fd = private_with(kept, ids.attempt, &anchor, &tmp)?;
    let (private_home, private_tmp) = (anchor.path().join(&home), anchor.path().join(&tmp));
    let engine_env: BTreeMap<String, String> = std::env::vars().collect();
    let identity = brokkr_protocol::hands::git_facts(&engine.workdir()).identity;
    let env = brokkr_protocol::hands::unboxed_environment(
        &engine_env,
        &brokkr_protocol::hands::home_dir(&engine_env),
        spec,
        &identity,
        &private_home,
        &private_tmp,
    );
    let (uid, gid) = brokkr_protocol::hands::ids();
    let passes = engine.network_narrowing(&env, uid, gid);
    #[cfg(test)]
    if let Some(step) = CHECKED.with_borrow_mut(Option::take) {
        step();
    }
    // The last point this module owns before the spawn: what follows is
    // `compose_at` (engine.rs) composing the site's spawn and the dispatch
    // (engine/dispatch.rs) starting the seat with this environment.
    unchanged(ids.attempt, &anchor, [(&home, home_fd), (&tmp, tmp_fd)])?;
    Ok(Unboxed {
        env,
        prefix: network_prefix_if(passes, uid, gid),
    })
}

/// An unboxed exec dispatch's unboxed facts, or the refusal that keeps its
/// tree: the one predicate `compose_at` reads, so the decision lives here.
pub(super) fn made(
    engine: &mut Engine,
    ids: AttemptIds<'_>,
    hands: Option<&HandsSpec>,
    command: &[String],
) -> Made {
    match hands {
        Some(spec) if !engine.boundary.is_boxed() && is_exec_dispatch(command) => {
            match unboxed(engine, ids, spec) {
                Ok(unboxed) => Made::Ready(unboxed),
                Err(refusal) => Made::Refused(refusal),
            }
        }
        _ => Made::NotUnboxed,
    }
}

#[cfg(test)]
mod tests;
