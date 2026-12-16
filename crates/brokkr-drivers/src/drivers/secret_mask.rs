//! One masked secret set per seat attempt (decision 0012; decision 0166).
//!
//! Holds the declared seat bindings together with any file-backed credentials
//! staged for the launch in one contiguous slice so every masker runs in a
//! single pass over the union. When a staged credential file is watched, each
//! read opens it without following links and without blocking, requires a
//! regular file within [`MAX_STAGED_REFRESH_BYTES`], and monotonically adds any
//! newly observed secret strings so in-turn credential refreshes are redacted
//! too. A missing, symlinked, non-regular or oversize file latches a refusal.
//! While a stale window is open, every unparseable snapshot seen is kept as a
//! byte prefix of the version that may recover it; a recovery must extend
//! every such snapshot or it latches a refusal instead of releasing held rows
//! under the old mask.

use std::cell::{Cell, Ref, RefCell};
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sha2::{Digest, Sha256};

use crate::secret::{BoundSecret, Secret};

/// Upper bound on reading a watched staged credential file on refresh.
/// Pi's recorded `google-ai-ultra` entry is under 1 KiB; 1 MiB is ample while
/// keeping every refresh read bounded (F5).
pub(crate) const MAX_STAGED_REFRESH_BYTES: usize = 1024 * 1024;

/// Outcome of parsing a watched staged credential file.
pub(crate) enum StagedRead {
    /// Bytes did not parse as a credential entry (for example half-written JSON
    /// or depth past the parser's limit). Mid-turn this enters a stale window
    /// and records the snapshot; the stale window can end only when a later
    /// valid version byte-extends every snapshot seen in it. On the
    /// authoritative final check it refuses.
    Unparseable,
    /// Bytes parsed cleanly and satisfied every staging rule.
    Valid(Vec<(&'static str, Vec<u8>)>),
    /// Bytes parsed an entry that violated a staging rule. Every string leaf
    /// reached is still returned so the mask learns it, while the violation
    /// latches immediately.
    Invalid {
        secrets: Vec<(&'static str, Vec<u8>)>,
    },
}

/// Parses `(mask_name, secret_bytes)` entries from raw credential-file bytes.
pub(crate) type SecretReader = fn(&[u8]) -> StagedRead;

/// Why reading a watched staged credential file refused the turn. Names only
/// the staged path and violation kind, never any file bytes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum StagedRefreshError {
    #[error(
        "staged credential path '{}' is a symbolic link and cannot be read",
        path.display()
    )]
    Symlink { path: PathBuf },
    #[error(
        "staged credential path '{}' is not a regular file and cannot be read",
        path.display()
    )]
    NotRegularFile { path: PathBuf },
    #[error(
        "staged credential file '{}' exceeds the {limit}-byte refresh read limit",
        path.display()
    )]
    Oversize { path: PathBuf, limit: usize },
    #[error(
        "could not read staged credential file '{}': {kind}",
        path.display()
    )]
    Unreadable { path: PathBuf, kind: io::ErrorKind },
    #[error(
        "staged credential file '{}' is unreadable or missing its credential entry",
        path.display()
    )]
    InvalidContent { path: PathBuf },
    #[error(
        "staged credential file '{}' reverted to a previously seen version",
        path.display()
    )]
    Reverted { path: PathBuf },
    #[error(
        "held live checkpoints while staged credential file '{}' was unreadable exceeded the {limit}-row limit",
        path.display()
    )]
    HoldLimitExceeded { path: PathBuf, limit: usize },
}

/// Disposition of live checkpoint masking after refreshing a watched staged
/// credential file.
pub(crate) enum LiveMaskState<'a> {
    Ready(Ref<'a, [BoundSecret]>),
    Stale,
    Violated,
}

#[derive(Clone, Copy)]
enum RefreshMode {
    Live,
    Final,
}

struct StagedCredential {
    path: PathBuf,
    last_digest: [u8; 32],
    parsed_digests: HashSet<[u8; 32]>,
    seen: HashSet<[u8; 32]>,
    /// Longest unparseable snapshot seen since the last accepted version when
    /// every snapshot in the window is a byte prefix of it; `None` outside a
    /// stale window. Bounded by [`MAX_STAGED_REFRESH_BYTES`].
    stale_prefix: Option<Vec<u8>>,
    reader: SecretReader,
}

struct MaskState {
    bindings: Vec<BoundSecret>,
    staged: Option<StagedCredential>,
    stale: bool,
    violation: Option<StagedRefreshError>,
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
                    stale: false,
                    violation: None,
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
            parsed_digests: HashSet::from([last_digest]),
            seen,
            stale_prefix: None,
            reader,
        });
        state.stale = false;
        self.inner.has_staged.set(true);
    }

    /// Re-read the watched staged credential file while a child runs if its
    /// bytes changed since the last successful read, adding any newly observed
    /// secret strings. A mid-turn half-written regular file adds nothing and
    /// removes nothing, opening a stale window in which held rows wait for a
    /// valid version that byte-extends every unparseable snapshot seen. A
    /// missing file, symlink, non-regular file, oversize file or I/O error
    /// latches a [`StagedRefreshError`] without blocking.
    pub(crate) fn refresh(&self) {
        self.refresh_mode(RefreshMode::Live);
    }

    fn refresh_mode(&self, mode: RefreshMode) {
        if !self.inner.has_staged.get() {
            return;
        }
        let mut state = self.inner.state.borrow_mut();
        let MaskState {
            bindings,
            staged,
            stale,
            violation,
        } = &mut *state;
        let staged = staged.as_mut().expect("has_staged implies staged");
        let raw = match read_bounded_regular(&staged.path, MAX_STAGED_REFRESH_BYTES) {
            Ok(raw) => raw,
            Err(err) => {
                violation.get_or_insert(err);
                return;
            }
        };
        let digest = sha256(&raw);
        if digest == staged.last_digest && !*stale {
            return;
        }
        if staged.parsed_digests.contains(&digest) {
            violation.get_or_insert(StagedRefreshError::Reverted {
                path: staged.path.clone(),
            });
            return;
        }
        match (staged.reader)(&raw) {
            StagedRead::Valid(entries) => {
                append_unseen(bindings, &mut staged.seen, entries);
                if staged
                    .stale_prefix
                    .as_deref()
                    .is_some_and(|prefix| !raw.starts_with(prefix))
                {
                    *stale = true;
                    violation.get_or_insert(StagedRefreshError::InvalidContent {
                        path: staged.path.clone(),
                    });
                    return;
                }
                staged.parsed_digests.insert(digest);
                staged.last_digest = digest;
                *stale = false;
                staged.stale_prefix = None;
            }
            StagedRead::Invalid { secrets } => {
                append_unseen(bindings, &mut staged.seen, secrets);
                *stale = true;
                violation.get_or_insert(StagedRefreshError::InvalidContent {
                    path: staged.path.clone(),
                });
            }
            StagedRead::Unparseable => {
                *stale = true;
                if matches!(mode, RefreshMode::Final) {
                    violation.get_or_insert(StagedRefreshError::InvalidContent {
                        path: staged.path.clone(),
                    });
                } else {
                    record_unparseable(staged, raw, violation);
                }
            }
        }
    }

    /// Authoritatively refresh after no child is running (refusing an empty,
    /// truncated, unparseable or entry-less file) and return the first
    /// staged-file integrity violation.
    pub(crate) fn verify_staged(&self) -> Result<(), StagedRefreshError> {
        self.refresh_mode(RefreshMode::Final);
        self.violation().map_or(Ok(()), Err)
    }

    /// Borrow the unified masked set without refreshing the staged file.
    /// Used right after [`Self::verify_staged`] so spawning reads the already
    /// verified set with no second refresh in between (L3).
    pub(crate) fn bindings(&self) -> Ref<'_, [BoundSecret]> {
        Ref::map(self.inner.state.borrow(), |state| state.bindings.as_slice())
    }

    /// Stop watching the staged credential file once its private stage
    /// directory is being removed, keeping every collected secret and any
    /// latched violation for post-turn masking.
    pub(crate) fn unwatch_staged(&self) {
        self.inner.has_staged.set(false);
        self.inner.state.borrow_mut().staged = None;
    }

    /// First staged-file integrity violation observed during refresh, if any.
    pub(crate) fn violation(&self) -> Option<StagedRefreshError> {
        self.inner.state.borrow().violation.clone()
    }

    /// Refresh any watched staged credential and report whether live
    /// checkpoints may be masked and published now (the file is valid and, if
    /// a stale window was open, the valid version byte-extended every
    /// unparseable snapshot seen in it), must be held while the staged file
    /// is half-written, or are blocked by a latched violation.
    pub(crate) fn live_mask(&self) -> LiveMaskState<'_> {
        self.refresh();
        let state = self.inner.state.borrow();
        if state.violation.is_some() {
            return LiveMaskState::Violated;
        }
        if state.stale {
            return LiveMaskState::Stale;
        }
        LiveMaskState::Ready(Ref::map(state, |state| state.bindings.as_slice()))
    }

    /// Latch a refusal when rows held during a stale-mask window exceed `limit`.
    pub(crate) fn latch_hold_limit(&self, limit: usize) {
        let mut state = self.inner.state.borrow_mut();
        let path = state
            .staged
            .as_ref()
            .expect("hold limit only trips while a staged file is stale")
            .path
            .clone();
        state
            .violation
            .get_or_insert(StagedRefreshError::HoldLimitExceeded { path, limit });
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

/// Track one unparseable mid-turn snapshot as a candidate prefix of the
/// recovering valid version. Snapshots that extend the recorded one replace
/// it; a snapshot already prefixing it changes nothing. Two incompatible
/// snapshots cannot both prefix any later version, so that latches a refusal.
fn record_unparseable(
    staged: &mut StagedCredential,
    raw: Vec<u8>,
    violation: &mut Option<StagedRefreshError>,
) {
    let replace = match staged.stale_prefix.as_deref() {
        None => true,
        Some(prefix) if raw.starts_with(prefix) => true,
        Some(prefix) if prefix.starts_with(&raw) => false,
        Some(_) => {
            violation.get_or_insert(StagedRefreshError::InvalidContent {
                path: staged.path.clone(),
            });
            return;
        }
    };
    if replace {
        staged.stale_prefix = Some(raw);
    }
}

fn read_bounded_regular(path: &Path, limit: usize) -> Result<Vec<u8>, StagedRefreshError> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut file = match OpenOptions::new().read(true).custom_flags(flags).open(path) {
        Ok(file) => file,
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => {
            return Err(StagedRefreshError::Symlink {
                path: path.to_path_buf(),
            });
        }
        Err(err) => {
            return Err(StagedRefreshError::Unreadable {
                path: path.to_path_buf(),
                kind: err.kind(),
            });
        }
    };
    let is_file = file.metadata().is_ok_and(|meta| meta.file_type().is_file());
    if !is_file {
        return Err(StagedRefreshError::NotRegularFile {
            path: path.to_path_buf(),
        });
    }
    read_bounded(&mut file, path, limit)
}

fn read_bounded(
    reader: &mut dyn Read,
    path: &Path,
    limit: usize,
) -> Result<Vec<u8>, StagedRefreshError> {
    let mut raw = Vec::new();
    let bounded = (limit as u64).saturating_add(1);
    reader
        .take(bounded)
        .read_to_end(&mut raw)
        .map_err(|err| StagedRefreshError::Unreadable {
            path: path.to_path_buf(),
            kind: err.kind(),
        })?;
    if raw.len() > limit {
        return Err(StagedRefreshError::Oversize {
            path: path.to_path_buf(),
            limit,
        });
    }
    Ok(raw)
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

#[cfg(test)]
mod tests;
