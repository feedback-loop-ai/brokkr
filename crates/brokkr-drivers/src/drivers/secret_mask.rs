//! One masked secret set per seat attempt (decision 0012; decision 0162).
//!
//! Holds the declared seat bindings together with any file-backed credentials
//! staged for the launch in one contiguous slice so every masker runs in a
//! single pass over the union. When a staged credential file is watched, each
//! read re-reads it and monotonically adds any newly observed secret strings
//! so in-turn credential refreshes are redacted too.

use std::cell::{Cell, Ref, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use sha2::{Digest, Sha256};

use crate::secret::{BoundSecret, Secret};

/// Parses `(mask_name, secret_bytes)` entries from raw credential-file bytes,
/// returning `None` when the file is unreadable or partially written.
pub(crate) type SecretReader = fn(&[u8]) -> Option<Vec<(&'static str, Vec<u8>)>>;

struct StagedCredential {
    path: PathBuf,
    last_digest: [u8; 32],
    seen: HashSet<[u8; 32]>,
    reader: SecretReader,
}

struct MaskState {
    bindings: Vec<BoundSecret>,
    staged: Option<StagedCredential>,
}

struct MaskInner {
    has_staged: Cell<bool>,
    state: RefCell<MaskState>,
}

/// Handle to the single masked secret set for one seat attempt.
///
/// Cloning shares the underlying set without copying secret bytes so every
/// masking path of the launch, turn and terminal result sees staged and
/// refreshed secrets in one pass over the union.
#[derive(Clone)]
pub(crate) struct AttemptSecrets {
    inner: Rc<MaskInner>,
}

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

impl AttemptSecrets {
    pub(crate) fn new(bindings: Vec<BoundSecret>) -> Self {
        Self {
            inner: Rc::new(MaskInner {
                has_staged: Cell::new(false),
                state: RefCell::new(MaskState {
                    bindings,
                    staged: None,
                }),
            }),
        }
    }

    pub(crate) fn watch_staged(
        &self,
        path: PathBuf,
        last_digest: [u8; 32],
        initial: Vec<(&'static str, Vec<u8>)>,
        reader: SecretReader,
    ) {
        let mut state = self.inner.state.borrow_mut();
        let mut seen = HashSet::new();
        append_unseen(&mut state.bindings, &mut seen, initial);
        state.staged = Some(StagedCredential {
            path,
            last_digest,
            seen,
            reader,
        });
        self.inner.has_staged.set(true);
    }

    /// Re-read the watched staged credential file if its bytes changed since
    /// the last successful read and add any newly observed secret strings.
    /// An unreadable or half-written file adds nothing and removes nothing.
    pub(crate) fn refresh(&self) {
        if !self.inner.has_staged.get() {
            return;
        }
        let mut state = self.inner.state.borrow_mut();
        let MaskState { bindings, staged } = &mut *state;
        let staged = staged.as_mut().expect("has_staged implies staged");
        let Ok(raw) = std::fs::read(&staged.path) else {
            return;
        };
        let digest = sha256(&raw);
        if digest == staged.last_digest {
            return;
        }
        let Some(entries) = (staged.reader)(&raw) else {
            return;
        };
        append_unseen(bindings, &mut staged.seen, entries);
        staged.last_digest = digest;
    }

    /// Refresh any watched staged credential and borrow the unified slice of
    /// declared and staged secrets for a single-pass mask. Callers must drop
    /// the returned `Ref` before invoking callbacks (such as `emit`) that may
    /// call `current` or `refresh`.
    pub(crate) fn current(&self) -> Ref<'_, [BoundSecret]> {
        self.refresh();
        Ref::map(self.inner.state.borrow(), |state| state.bindings.as_slice())
    }
}

fn append_unseen(
    bindings: &mut Vec<BoundSecret>,
    seen: &mut HashSet<[u8; 32]>,
    entries: Vec<(&'static str, Vec<u8>)>,
) {
    for (name, bytes) in entries {
        if seen.insert(sha256(&bytes)) {
            bindings.push(BoundSecret::mask_only(name.to_owned(), Secret::new(bytes)));
        }
    }
}
