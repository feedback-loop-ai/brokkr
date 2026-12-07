//! Where a run state's hands and scratch stand (#1091 ar14, W2): under
//! the engine's protected per-user root,
//! `HOME/.local/state/brokkr/run-states/<key>/`, beside the capability
//! broker's `capabilities` and never inside it, outside every box's
//! writable reach. The journal, `results`, `artifacts` and the store stay at
//! the run state's anchor in the worktree.
//!
//! The root is reached only by the protected walk from `/`
//! ([`crate::protected`]): HOME's every component judged, `.local`,
//! `state` and `brokkr` made where absent, `run-states` and the key
//! private, no link followed at any component. Everything below it is
//! reached from its held descriptor, one plain name at a time.

use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use super::Anchor;
pub(crate) use crate::hands_data::StateKey;
use crate::protected::{self, Below, Unprotected, STATE};

/// The protected root's directory of run states, below [`STATE`].
pub(crate) const RUN_STATES: &str = "run-states";

/// The engine's HOME as an environment table states it: `HOME`
/// ([`crate::hands::home_dir`]), absolute and canonical, or `None`. The one
/// derivation the broker's host (brokkr-runtime's `Host::of`), the engine's
/// run-state root and the CLI's own verbs, which run as the person whose
/// HOME it is, read; a server and an exec box take the HOME sealed in their
/// reach, never their own environment's (#1091 ar14, W2).
pub fn engine_home(env: &std::collections::BTreeMap<String, String>) -> Option<PathBuf> {
    let home = Some(crate::hands::home_dir(env)).filter(|home| home.is_absolute());
    home.and_then(|home| std::fs::canonicalize(home).ok())
}

/// One run state's root under the engine's protected per-user root: the
/// engine's HOME and the run state's key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyed {
    home: PathBuf,
    key: StateKey,
}

impl Keyed {
    /// The root of the run state `key` names under `home`, the engine's.
    pub fn new(home: &Path, key: StateKey) -> Keyed {
        Keyed {
            home: home.to_path_buf(),
            key,
        }
    }

    /// The root of the run state `state` under `home` ([`StateKey::of`]).
    pub fn of(home: &Path, state: &Path) -> Keyed {
        Keyed::new(home, StateKey::of(state))
    }

    /// The root of a seat scratch root `scratch` the journal recorded,
    /// `<home>/.local/state/brokkr/run-states/<key>/scratch`, read back
    /// into its HOME and key by its names alone: `None` for any other
    /// path. Nothing is opened; the walk judges the HOME it names.
    pub fn of_scratch(scratch: &Path) -> Option<Keyed> {
        let mut names = scratch.iter().rev();
        (names.next()? == std::ffi::OsStr::new(super::SEAT_SCRATCH)).then_some(())?;
        let key = StateKey::try_from(names.next()?.to_str()?.to_string()).ok()?;
        let below = STATE.iter().copied().chain([RUN_STATES]).rev();
        below
            .into_iter()
            .all(|name| names.next() == Some(std::ffi::OsStr::new(name)))
            .then_some(())?;
        let home: PathBuf = names.rev().collect();
        Some(Keyed::new(&home, key))
    }

    /// The engine HOME this keyed root stands under.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The key.
    pub fn key(&self) -> &StateKey {
        &self.key
    }

    /// Where the root stands, as named: what the words and the journal
    /// say, never what anything is opened by.
    pub fn path(&self) -> PathBuf {
        let below = [RUN_STATES, self.key.as_str()];
        let names = STATE.iter().chain(&below);
        names.fold(self.home.clone(), |at, name| at.join(name))
    }

    /// The root, made where absent by the protected walk, and held.
    pub(crate) fn made(&self) -> Result<OwnedFd, Unprotected> {
        self.walked(true)
    }

    /// The root where it stands, reached by the protected walk making
    /// nothing, and held; `None` where a name on the way is absent, which
    /// holds no tree.
    pub(crate) fn standing(&self) -> Result<Option<OwnedFd>, Unprotected> {
        match self.walked(false) {
            Ok(held) => Ok(Some(held)),
            Err(Unprotected::Absent(_)) => Ok(None),
            Err(refused) => Err(refused),
        }
    }

    /// The root as an unboxed seat scratch's anchor: made, held, and its
    /// last look before a spawn reaching it by the walk again.
    pub fn anchor(&self) -> Result<Anchor, Unprotected> {
        Ok(Anchor::keyed(self.made()?, self.clone()))
    }

    /// The protected walk to the root, making where `made`.
    fn walked(&self, made: bool) -> Result<OwnedFd, Unprotected> {
        let below = Below {
            shared: &STATE,
            private: &[RUN_STATES, self.key.as_str()],
            made,
        };
        protected::run_state_with(&self.home, below, &|parent| rustix::fs::fsync(parent))
    }
}

#[cfg(test)]
mod tests;
