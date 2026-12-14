//! One masked secret set per seat attempt (decision 0012; decision 0162).
//!
//! Holds the declared seat bindings together with any file-backed credentials
//! staged for the launch in one contiguous slice so every masker runs in a
//! single pass over the union. When a staged credential file is watched, each
//! read opens it without following links and without blocking, requires a
//! regular file within [`MAX_STAGED_REFRESH_BYTES`], and monotonically adds any
//! newly observed secret strings so in-turn credential refreshes are redacted
//! too. A symlink, non-regular file or oversize replacement latches a refusal.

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

/// Parses `(mask_name, secret_bytes)` entries from raw credential-file bytes,
/// returning `None` when the file is partially written or unparseable JSON.
pub(crate) type SecretReader = fn(&[u8]) -> Option<Vec<(&'static str, Vec<u8>)>>;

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
}

struct StagedCredential {
    path: PathBuf,
    last_digest: [u8; 32],
    seen: HashSet<[u8; 32]>,
    reader: SecretReader,
}

struct MaskState {
    bindings: Vec<BoundSecret>,
    staged: Option<StagedCredential>,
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
            seen,
            reader,
        });
        self.inner.has_staged.set(true);
    }

    /// Re-read the watched staged credential file if its bytes changed since
    /// the last successful read and add any newly observed secret strings.
    /// An absent or half-written regular file adds nothing and removes nothing.
    /// A symlink, non-regular file, oversize file or I/O error latches a
    /// [`StagedRefreshError`] so the turn refuses cleanly without blocking.
    pub(crate) fn refresh(&self) {
        if !self.inner.has_staged.get() {
            return;
        }
        let mut state = self.inner.state.borrow_mut();
        let MaskState {
            bindings,
            staged,
            violation,
        } = &mut *state;
        let staged = staged.as_mut().expect("has_staged implies staged");
        let raw = match read_bounded_regular(&staged.path, MAX_STAGED_REFRESH_BYTES) {
            Ok(Some(raw)) => raw,
            Ok(None) => return,
            Err(err) => {
                violation.get_or_insert(err);
                return;
            }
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

    /// First staged-file integrity violation observed during refresh, if any.
    pub(crate) fn violation(&self) -> Option<StagedRefreshError> {
        self.inner.state.borrow().violation.clone()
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

fn read_bounded_regular(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, StagedRefreshError> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file = match OpenOptions::new().read(true).custom_flags(flags).open(path) {
        Ok(file) => file,
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => {
            return Err(StagedRefreshError::Symlink {
                path: path.to_path_buf(),
            });
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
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
    read_bounded(file, path, limit).map(Some)
}

fn read_bounded(
    reader: impl Read,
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
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    fn noop_reader(_: &[u8]) -> Option<Vec<(&'static str, Vec<u8>)>> {
        Some(Vec::new())
    }

    #[test]
    fn refresh_refuses_fifo_symlink_oversize_and_unreadable_paths_promptly() {
        let dir = tempfile::tempdir().unwrap();

        let fifo = dir.path().join("auth.fifo");
        let c_fifo = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c_fifo` is a valid NUL-terminated path for `mkfifo`.
        assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);
        let secrets = AttemptSecrets::new(Vec::new());
        secrets.watch_staged(fifo.clone(), [0; 32], Vec::new(), noop_reader);
        secrets.refresh();
        let err = secrets.violation().expect("FIFO must latch a refusal");
        assert_eq!(
            err,
            StagedRefreshError::NotRegularFile { path: fifo.clone() }
        );
        assert!(err.to_string().contains(&fifo.display().to_string()));

        let link = dir.path().join("auth.link");
        symlink("/dev/zero", &link).unwrap();
        let secrets = AttemptSecrets::new(Vec::new());
        secrets.watch_staged(link.clone(), [0; 32], Vec::new(), noop_reader);
        secrets.refresh();
        let err = secrets.violation().expect("symlink must latch a refusal");
        assert_eq!(err, StagedRefreshError::Symlink { path: link.clone() });
        assert!(err.to_string().contains(&link.display().to_string()));

        let big = dir.path().join("auth.big");
        let mut payload = b"SECRET_OVERSIZE_SENTINEL".to_vec();
        payload.resize(MAX_STAGED_REFRESH_BYTES + 1, b'x');
        std::fs::write(&big, &payload).unwrap();
        let secrets = AttemptSecrets::new(Vec::new());
        secrets.watch_staged(big.clone(), [0; 32], Vec::new(), noop_reader);
        secrets.refresh();
        let err = secrets
            .violation()
            .expect("oversize file must latch a refusal");
        assert_eq!(
            err,
            StagedRefreshError::Oversize {
                path: big.clone(),
                limit: MAX_STAGED_REFRESH_BYTES,
            }
        );
        let text = err.to_string();
        assert!(text.contains(&big.display().to_string()));
        assert!(!text.contains("SECRET_OVERSIZE_SENTINEL"));

        let regular = dir.path().join("regular");
        std::fs::write(&regular, b"x").unwrap();
        let bad_parent = regular.join("auth.json");
        let secrets = AttemptSecrets::new(Vec::new());
        secrets.watch_staged(bad_parent.clone(), [0; 32], Vec::new(), noop_reader);
        secrets.refresh();
        let err = secrets.violation().expect("ENOTDIR must latch a refusal");
        assert!(
            matches!(err, StagedRefreshError::Unreadable { ref path, .. } if path == &bad_parent)
        );
        assert!(err.to_string().contains(&bad_parent.display().to_string()));

        struct FailingReader;
        impl Read for FailingReader {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "boom"))
            }
        }
        let err = read_bounded(FailingReader, &big, MAX_STAGED_REFRESH_BYTES).unwrap_err();
        assert_eq!(
            err,
            StagedRefreshError::Unreadable {
                path: big,
                kind: io::ErrorKind::BrokenPipe,
            }
        );
    }
}
