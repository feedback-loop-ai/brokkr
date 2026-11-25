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

use serde::{Deserialize, Serialize};

use super::Anchor;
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

/// A run state's key under [`RUN_STATES`]: the full hex sha256 of its
/// canonical spelling ([`StateKey::of`]), so one run state names one
/// directory however its engine, sweep, dry run or verb spells it.
///
/// The key is a name, not a place. Nothing in the worktree is opened, made
/// or entered to compute it. A spoofed spelling, a link a boxed seat put
/// on the run state's chain among them, only picks another name under the
/// root, which no box can write and only the engine's walk reaches: the key
/// is never a boundary, and nothing is admitted by it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct StateKey(String);

/// Why a key read from the wire is not one: 64 lowercase hex digits.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("'{0}' is not a run state's key: 64 lowercase hex digits")]
pub struct Unkeyed(String);

impl StateKey {
    /// The key of the run state `state`: the sha256 of its canonical
    /// spelling. A run state at a layout position (a library's `.forge`,
    /// an adopter's `.brokkr/state`) is spelled from its repository's root,
    /// as that root resolves, and the layout's names below it, so no
    /// folder of the worktree is resolved; any other from its parent, as
    /// it resolves, and its own name. A root that does not resolve is
    /// spelled absolute as named.
    pub fn of(state: &Path) -> StateKey {
        let state = std::path::absolute(state).unwrap_or_else(|_| state.to_path_buf());
        let (root, names): (&Path, Vec<&std::ffi::OsStr>) = match super::opener::layout_of(&state) {
            Some((root, anchor)) => (root, anchor.iter().map(std::ffi::OsStr::new).collect()),
            None => match (state.parent(), state.file_name()) {
                (Some(parent), Some(name)) => (parent, vec![name]),
                _ => (state.as_path(), Vec::new()),
            },
        };
        let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let spelled = names.iter().fold(root, |at, name| at.join(name));
        use std::os::unix::ffi::OsStrExt;
        StateKey(brokkr_core::canonical::sha256_bytes(
            spelled.as_os_str().as_bytes(),
        ))
    }

    /// The key as its directory's name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for StateKey {
    type Error = Unkeyed;

    fn try_from(key: String) -> Result<StateKey, Unkeyed> {
        let hex = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
        match key.len() == 64 && key.as_bytes().iter().all(hex) {
            true => Ok(StateKey(key)),
            false => Err(Unkeyed(key)),
        }
    }
}

impl From<StateKey> for String {
    fn from(key: StateKey) -> String {
        key.0
    }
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
    pub(crate) fn of_scratch(scratch: &Path) -> Option<Keyed> {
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

    /// The key.
    pub(crate) fn key(&self) -> &StateKey {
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
