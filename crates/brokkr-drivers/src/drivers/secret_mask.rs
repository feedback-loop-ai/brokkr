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
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sha2::{Digest, Sha256};

use crate::secret::{BoundSecret, Secret};

/// Upper bound on reading a watched staged credential file on refresh.
/// Pi's recorded `google-ai-ultra` entry is under 1 KiB; 1 MiB is ample while
/// keeping every refresh read bounded (F5).
pub const MAX_STAGED_REFRESH_BYTES: usize = 1024 * 1024;

/// Outcome of parsing a watched staged credential file.
pub enum StagedRead {
    /// The regular-file watcher holds mid-turn rows until a valid version
    /// byte-extends every unparseable snapshot. An unparseable final read
    /// refuses. Database refreshes latch `InvalidContent` immediately,
    /// including mid-turn.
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

/// Reads a staged SQLite credential store through its own path so committed
/// WAL frames are observed and one read never parses a torn byte copy.
type StagedPathReader = Box<dyn Fn(&Path) -> StagedRead>;

/// Why reading a watched staged credential file refused the turn. Names only
/// the staged path and violation kind, never any file bytes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StagedRefreshError {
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

struct StagedFile {
    last_digest: [u8; 32],
    parsed_digests: HashSet<[u8; 32]>,
    /// Longest unparseable snapshot seen since the last accepted version when
    /// every snapshot in the window is a byte prefix of it; `None` outside a
    /// stale window. Bounded by [`MAX_STAGED_REFRESH_BYTES`].
    stale_prefix: Option<Vec<u8>>,
    reader: SecretReader,
}

/// Identity carried by one staged SQLite database: the file it was created
/// as, the random generation stamped into its header, and its last observed
/// SQLite change counter. A replacement file, a replayed older snapshot or a
/// tampered template with a different generation disagrees with this and
/// latches a refusal instead of publishing under a stale mask.
#[derive(Clone, Copy, PartialEq, Eq)]
struct DatabaseIdentity {
    file_id: u128,
    generation: [u8; 8],
    change_counter: u32,
}

struct DatabaseWatch {
    reader: StagedPathReader,
    identity: Option<DatabaseIdentity>,
    last_counter: u32,
}

/// Result of an atomic check by a driver that also publishes staged files.
pub struct StagedUpdate {
    pub secrets: Vec<(&'static str, Vec<u8>)>,
    pub violation: Option<StagedRefreshError>,
}

enum StagedSource {
    Coordinated(Box<dyn Fn() -> StagedUpdate>),
    File(StagedFile),
    Database(DatabaseWatch),
}

struct StagedCredential {
    path: PathBuf,
    seen: HashSet<[u8; 32]>,
    source: StagedSource,
}

struct MaskState {
    bindings: Vec<BoundSecret>,
    mask_only_seen: HashSet<(String, [u8; 32])>,
    staged: Option<StagedCredential>,
    stale: bool,
    violation: Option<StagedRefreshError>,
}

struct MaskInner {
    has_staged: Cell<bool>,
    ever_staged: Cell<bool>,
    declared: Vec<String>,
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

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

impl AttemptSecrets {
    pub(crate) fn new(bindings: Vec<BoundSecret>) -> Self {
        let declared = bindings
            .iter()
            .map(|binding| binding.name().to_owned())
            .collect();
        Self {
            inner: Rc::new(MaskInner {
                has_staged: Cell::new(false),
                ever_staged: Cell::new(false),
                declared,
                state: RefCell::new(MaskState {
                    bindings,
                    mask_only_seen: HashSet::new(),
                    staged: None,
                    stale: false,
                    violation: None,
                }),
            }),
        }
    }

    /// The names the seat itself declared, before any mask-only staged or
    /// driver-observed secret joined the attempt's mask set.
    pub(crate) fn declared_names(&self) -> Vec<String> {
        self.inner.declared.clone()
    }

    /// Add one mask-only secret (for example an operator environment
    /// credential or a staged file's string leaves) to every masker of this
    /// attempt without injecting it into any child environment.
    pub(crate) fn add_mask_only(&self, name: &str, value: Vec<u8>) {
        if value.is_empty() {
            return;
        }
        let (name, digest) = (name.to_owned(), sha256(&value));
        let mut state = self.inner.state.borrow_mut();
        if state.mask_only_seen.insert((name.clone(), digest)) {
            state
                .bindings
                .push(BoundSecret::mask_only(name, Secret::new(value)));
        }
    }

    /// Add fixed credential entries staged for one launch to the unified
    /// mask, so every projection, error, evidence line and artifact masks
    /// them alongside the attempt's bindings.
    pub(crate) fn add_staged(&self, entries: Vec<(&'static str, Vec<u8>)>) {
        if entries.is_empty() {
            return;
        }
        let mut state = self.inner.state.borrow_mut();
        let mut seen = HashSet::new();
        append_unseen(&mut state.bindings, &mut seen, entries);
    }

    pub(crate) fn watch_staged(
        &self,
        path: PathBuf,
        last_digest: [u8; 32],
        initial: Vec<(&'static str, Vec<u8>)>,
        reader: SecretReader,
    ) {
        self.watch(
            path,
            initial,
            StagedSource::File(StagedFile {
                last_digest,
                parsed_digests: HashSet::from([last_digest]),
                stale_prefix: None,
                reader,
            }),
        );
    }

    /// Use the publisher's synchronized digest and first violation. A second
    /// history here would miss rotations between two quiet stream checkpoints.
    pub(crate) fn watch_coordinated(&self, path: PathBuf, check: Box<dyn Fn() -> StagedUpdate>) {
        self.watch(path, Vec::new(), StagedSource::Coordinated(check));
    }

    /// Watch a staged SQLite credential database. Its reader opens the
    /// database path read-only, so each live check sees every committed WAL
    /// change and an unreadable or malformed credential latches a refusal
    /// before any row is published under a stale mask.
    pub(crate) fn watch_staged_database(
        &self,
        path: PathBuf,
        initial: Vec<(&'static str, Vec<u8>)>,
        reader: impl Fn(&Path) -> StagedRead + 'static,
    ) {
        // A staged database whose header identity cannot be read is refused
        // immediately rather than watched with its identity check omitted.
        let identity = match read_database_identity(&path) {
            Ok(Some(identity)) => Some(identity),
            Ok(None) | Err(_) => None,
        };
        let last_counter = identity.map_or(0, |identity| identity.change_counter);
        let unreadable = identity.is_none();
        self.watch(
            path.clone(),
            initial,
            StagedSource::Database(DatabaseWatch {
                reader: Box::new(reader),
                identity,
                last_counter,
            }),
        );
        if unreadable {
            self.inner
                .state
                .borrow_mut()
                .violation
                .get_or_insert(StagedRefreshError::InvalidContent { path });
        }
    }

    fn watch(&self, path: PathBuf, initial: Vec<(&'static str, Vec<u8>)>, source: StagedSource) {
        let mut state = self.inner.state.borrow_mut();
        let mut seen = HashSet::new();
        append_unseen(&mut state.bindings, &mut seen, initial);
        state.staged = Some(StagedCredential { path, seen, source });
        state.stale = false;
        self.inner.has_staged.set(true);
        self.inner.ever_staged.set(true);
    }

    /// Whether this attempt ever watched a staged credential, including after
    /// the private stage directory and its watch were dropped.
    pub(crate) fn ever_staged(&self) -> bool {
        self.inner.ever_staged.get()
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
            mask_only_seen: _,
            staged,
            stale,
            violation,
            ..
        } = &mut *state;
        let staged = staged.as_mut().expect("has_staged implies staged");
        let StagedCredential { path, seen, source } = staged;
        match source {
            StagedSource::Coordinated(check) => {
                let update = check();
                append_unseen(bindings, seen, update.secrets);
                if let Some(error) = update.violation {
                    violation.get_or_insert(error);
                }
            }
            StagedSource::File(file) => {
                refresh_file(path, seen, file, bindings, stale, violation, mode);
            }
            StagedSource::Database(watch) => {
                refresh_database(path, watch, seen, bindings, violation);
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

    /// Verify and borrow the same mask for spawn. A second refresh between
    /// verification and spawn could latch a new violation.
    pub(crate) fn verified_bindings(&self) -> Result<Ref<'_, [BoundSecret]>, StagedRefreshError> {
        self.verify_staged()?;
        Ok(self.bindings())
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

fn refresh_file(
    path: &Path,
    seen: &mut HashSet<[u8; 32]>,
    file: &mut StagedFile,
    bindings: &mut Vec<BoundSecret>,
    stale: &mut bool,
    violation: &mut Option<StagedRefreshError>,
    mode: RefreshMode,
) {
    let raw = match read_bounded_regular(path, MAX_STAGED_REFRESH_BYTES) {
        Ok(raw) => raw,
        Err(err) => {
            violation.get_or_insert(err);
            return;
        }
    };
    let digest = sha256(&raw);
    if digest == file.last_digest && !*stale {
        return;
    }
    if file.parsed_digests.contains(&digest) {
        violation.get_or_insert(StagedRefreshError::Reverted {
            path: path.to_path_buf(),
        });
        return;
    }
    match (file.reader)(&raw) {
        StagedRead::Valid(entries) => {
            append_unseen(bindings, seen, entries);
            if file
                .stale_prefix
                .as_deref()
                .is_some_and(|prefix| !raw.starts_with(prefix))
            {
                *stale = true;
                violation.get_or_insert(StagedRefreshError::InvalidContent {
                    path: path.to_path_buf(),
                });
                return;
            }
            file.parsed_digests.insert(digest);
            file.last_digest = digest;
            *stale = false;
            file.stale_prefix = None;
        }
        StagedRead::Invalid { secrets } => {
            append_unseen(bindings, seen, secrets);
            *stale = true;
            violation.get_or_insert(StagedRefreshError::InvalidContent {
                path: path.to_path_buf(),
            });
        }
        StagedRead::Unparseable => {
            *stale = true;
            if matches!(mode, RefreshMode::Final) {
                violation.get_or_insert(StagedRefreshError::InvalidContent {
                    path: path.to_path_buf(),
                });
            } else {
                record_unparseable(path, file, raw, violation);
            }
        }
    }
}

fn refresh_database(
    path: &Path,
    watch: &mut DatabaseWatch,
    seen: &mut HashSet<[u8; 32]>,
    bindings: &mut Vec<BoundSecret>,
    violation: &mut Option<StagedRefreshError>,
) {
    match (watch.identity, read_database_identity(path)) {
        (Some(initial), Ok(Some(current)))
            if current.file_id == initial.file_id
                && current.generation == initial.generation
                && current.change_counter >= watch.last_counter =>
        {
            watch.last_counter = current.change_counter;
        }
        _ => {
            violation.get_or_insert(StagedRefreshError::InvalidContent {
                path: path.to_path_buf(),
            });
            // The service opens the path again. Never hand it a rejected
            // identity, especially a symlink or a writerless FIFO.
            return;
        }
    }
    match (watch.reader)(path) {
        StagedRead::Valid(entries) => {
            // The staged credential history is append-only, so a valid read
            // that drops a previously learned credential means the store was
            // replaced or truncated between two observations: refuse instead
            // of publishing under a mask that lost the dropped version.
            let dropped = seen
                .iter()
                .any(|known| !entries.iter().any(|(_, bytes)| sha256(bytes) == *known));
            if dropped {
                violation.get_or_insert(StagedRefreshError::InvalidContent {
                    path: path.to_path_buf(),
                });
            }
            append_unseen(bindings, seen, entries);
        }
        StagedRead::Invalid { secrets } => {
            append_unseen(bindings, seen, secrets);
            violation.get_or_insert(StagedRefreshError::InvalidContent {
                path: path.to_path_buf(),
            });
        }
        StagedRead::Unparseable => {
            violation.get_or_insert(StagedRefreshError::InvalidContent {
                path: path.to_path_buf(),
            });
        }
    }
}

/// Track one unparseable mid-turn snapshot as a candidate prefix of the
/// recovering valid version. Snapshots that extend the recorded one replace
/// it; a snapshot already prefixing it changes nothing. Two incompatible
/// snapshots cannot both prefix any later version, so that latches a refusal.
fn record_unparseable(
    path: &Path,
    file: &mut StagedFile,
    raw: Vec<u8>,
    violation: &mut Option<StagedRefreshError>,
) {
    let replace = match file.stale_prefix.as_deref() {
        None => true,
        Some(prefix) if raw.starts_with(prefix) => true,
        Some(prefix) if prefix.starts_with(&raw) => false,
        Some(_) => {
            violation.get_or_insert(StagedRefreshError::InvalidContent {
                path: path.to_path_buf(),
            });
            return;
        }
    };
    if replace {
        file.stale_prefix = Some(raw);
    }
}

fn open_staged_reader(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

fn read_database_identity(path: &Path) -> io::Result<Option<DatabaseIdentity>> {
    let mut file = open_staged_reader(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || !crate::services::opencode_database_files_regular(path) {
        return Ok(None);
    }
    let mut header = [0_u8; 100];
    let mut read = 0;
    while read < header.len() {
        let count = file.read(&mut header[read..])?;
        if count == 0 {
            break;
        }
        read += count;
    }
    if read < header.len() || !header.starts_with(b"SQLite format 3\0") {
        return Ok(None);
    }
    let mut generation = [0_u8; 8];
    generation[..4].copy_from_slice(&header[60..64]);
    generation[4..].copy_from_slice(&header[68..72]);
    if generation[..4] == [0; 4] || generation[4..] == [0; 4] {
        return Ok(None);
    }
    Ok(Some(DatabaseIdentity {
        file_id: (u128::from(meta.dev()) << 64) | u128::from(meta.ino()),
        generation,
        change_counter: u32::from_be_bytes(header[24..28].try_into().expect("four bytes")),
    }))
}

pub fn read_bounded_regular(path: &Path, limit: usize) -> Result<Vec<u8>, StagedRefreshError> {
    let mut file = match open_staged_reader(path) {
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
pub(crate) mod tests;
