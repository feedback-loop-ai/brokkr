//! A run state's key under the engine's protected per-user root (#1091 ar14,
//! W2): 64 lowercase hex digits, derived purely from the run state's
//! canonical spelling, so `brokkr-protocol::hands_data::Sealed` can carry
//! `run_state: Option<StateKey>` without depending on `brokkr-hands`.

use std::ffi::OsStr;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The layout positions a run state occupies below a repository's root:
/// brokkr-runtime's `places::RUN_LOCAL` and `places::ADOPTER_DIR` /
/// `STATE`, which this crate cannot reach: copies held to their sources by
/// brokkr-runtime's `seat_tree` parity test (0071 ruling 5; #1091 ar12,
/// L1), which is this item's consumer outside the crate.
pub const RUN_STATE_ANCHORS: [&[&str]; 2] = [&[".forge"], &[".brokkr", "state"]];

/// The layout position `state` ends in, if any: its repository root and
/// the anchor names below it.
pub fn layout_of(state: &Path) -> Option<(&Path, &'static [&'static str])> {
    RUN_STATE_ANCHORS.into_iter().find_map(|anchor| {
        let tail = state.iter().rev().take(anchor.len());
        let at = tail.eq(anchor.iter().rev().map(OsStr::new));
        let root = state.ancestors().nth(anchor.len())?;
        at.then_some((root, anchor))
    })
}

/// A run state's key under `run-states`: the full hex sha256 of its
/// canonical spelling ([`StateKey::of`]), so one run state names one
/// directory however its engine, sweep, dry run or verb spells it.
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
        let (root, names): (&Path, Vec<&OsStr>) = match layout_of(&state) {
            Some((root, anchor)) => (root, anchor.iter().map(OsStr::new).collect()),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_the_spelling_from_the_repositorys_root_never_a_place() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let work = root.join("work");
        std::fs::create_dir(&work).unwrap();
        let adopter = work.join(".brokkr/state");
        let spelled = |text: &Path| {
            use std::os::unix::ffi::OsStrExt;
            brokkr_core::canonical::sha256_bytes(text.as_os_str().as_bytes())
        };
        assert_eq!(StateKey::of(&adopter).as_str(), spelled(&adopter));
        std::fs::create_dir(root.join("zzz")).unwrap();
        std::os::unix::fs::symlink(root.join("zzz"), work.join(".brokkr")).unwrap();
        assert_eq!(StateKey::of(&adopter).as_str(), spelled(&adopter));
        assert_eq!(std::fs::read_dir(root.join("zzz")).unwrap().count(), 0);
        let linked = root.join("linked-work");
        std::os::unix::fs::symlink(&work, &linked).unwrap();
        let library = StateKey::of(&linked.join(".forge"));
        assert_eq!(library.as_str(), spelled(&work.join(".forge")));
        // Non-layout path exercises the `None` arm of `layout_of`.
        let plain = root.join("plain-state");
        assert_eq!(StateKey::of(&plain).as_str(), spelled(&plain));
        // Root path exercises the `(None, None)` fallback arm.
        assert_eq!(StateKey::of(Path::new("/")).as_str().len(), 64);
    }
}
