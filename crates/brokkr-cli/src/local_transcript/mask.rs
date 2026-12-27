//! Transcript masking (decision 0012's layer 5, #380, and its proposed
//! 2026-11-30 addendum, #1461 item 5, R8): masks a transcript read against the
//! run's pinned kept store (`run/started` `secrets_store`), and also against
//! the store beside the journal when its path differs as given (a superset of
//! needles). An unpinned run masks against the store beside the journal alone.

use std::path::{Path, PathBuf};

use brokkr_core::EventEnvelope;
use brokkr_hands::secret::{self, BoundSecret};
use brokkr_runtime::launch::{started_secrets_store, JsonKind, StartedSecretsStore};
use brokkr_store::Store;
use brokkr_view::transcript::{TranscriptKind, TranscriptRead, Unavailable};
use thiserror::Error;

/// Why a run's pinned `secrets_store` could not be read from `run/started`
/// (decision 0012's addendum, #1461 L1).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum PinnedStoreError {
    #[error("run '{run_id}' could not be loaded to read its secrets_store pin: {error}")]
    Load { run_id: String, error: String },
    #[error(
        "run '{run_id}' has malformed run/started record: field '{field}' must be a string, found {found}"
    )]
    Malformed {
        run_id: String,
        field: &'static str,
        found: JsonKind,
    },
    #[error(
        "run '{run_id}' has malformed run/started record: field 'secrets_store' must not be empty"
    )]
    Empty { run_id: String },
}

/// A secrets store a transcript must be masked against that stands, or may
/// stand, and cannot be read (#1461). `reason` is the store reader's own
/// words: they name the path and never a value.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("transcript not shown, since a secrets store it must be masked against cannot be read: {reason}")]
pub(crate) struct UnreadableStore {
    pub(crate) path: PathBuf,
    pub(crate) reason: String,
}

/// Decode the run's pinned kept store from loaded `events` through the runtime's
/// typed [`started_secrets_store`] reader; a malformed or empty pin fails closed.
pub(crate) fn pinned_store_from_events(
    run_id: &str,
    events: &[EventEnvelope],
) -> Result<Option<PathBuf>, PinnedStoreError> {
    match started_secrets_store(events) {
        StartedSecretsStore::Absent => Ok(None),
        StartedSecretsStore::Pinned("") => Err(PinnedStoreError::Empty {
            run_id: run_id.to_string(),
        }),
        StartedSecretsStore::Pinned(path) => Ok(Some(PathBuf::from(path))),
        StartedSecretsStore::Malformed { field, found } => Err(PinnedStoreError::Malformed {
            run_id: run_id.to_string(),
            field,
            found,
        }),
    }
}

/// Read the run's pinned kept store path from its `run/started` event through
/// the typed reader, or `Ok(None)` for a run with no pin (R8). An unloadable
/// run or malformed pin fails closed and is never collapsed into "no pin".
pub(crate) fn pinned_store(
    store: &Store,
    run_id: &str,
) -> Result<Option<PathBuf>, PinnedStoreError> {
    let events = store.load(run_id).map_err(|error| PinnedStoreError::Load {
        run_id: run_id.to_string(),
        error: error.to_string(),
    })?;
    pinned_store_from_events(run_id, &events)
}

/// Mask a transcript read against the run's pinned kept store and the store
/// beside `journal` (R8), each read on its own ([`stores_to_read`]). A run
/// with no pin masks against the store beside the journal alone. A pin that
/// cannot be read refuses the read ([`refused`]).
#[cfg(test)]
pub(crate) fn mask_run_secrets(
    read: TranscriptRead,
    pinned: Result<Option<&Path>, &PinnedStoreError>,
    journal: &Path,
) -> TranscriptRead {
    mask_run_secrets_with_qoder(read, pinned, journal, None)
}

pub(super) fn mask_run_secrets_with_qoder(
    read: TranscriptRead,
    pinned: Result<Option<&Path>, &PinnedStoreError>,
    journal: &Path,
    preloaded: Option<PreloadedQoderAuth>,
) -> TranscriptRead {
    let pinned = match pinned {
        Ok(pinned) => pinned,
        Err(error) => return refused(read, error.to_string()),
    };
    let beside = super::store_beside(journal);
    match pinned {
        Some(pinned) => mask_against_with(read, &stores_to_read(pinned, beside), preloaded),
        None => mask_against_with(read, &[beside], preloaded),
    }
}

/// The stores a pinned run's read is masked against, decided by the two paths
/// as given and by nothing on disk (#1461): the pinned one, and the one beside
/// the journal. A link or a `..` spelling that leads one to the other now can
/// lead elsewhere by the time it is opened, so each is opened and read. Paths
/// equal as given are one path to read.
fn stores_to_read(pinned: &Path, beside: PathBuf) -> Vec<PathBuf> {
    if pinned == beside {
        return vec![beside];
    }
    vec![pinned.to_path_buf(), beside]
}

/// The one masking path (#380, #1461): `read`'s prose masked against every
/// value `stores` hold now, and one notice naming the stores masked against,
/// or saying none held a value. A store that stands and cannot be read refuses
/// the read ([`refused`]). A read with no turns has no prose to mask, and an
/// already refused one keeps its own refusal.
#[cfg(test)]
pub(super) fn mask_against(read: TranscriptRead, stores: &[PathBuf]) -> TranscriptRead {
    mask_against_with(read, stores, None)
}

fn mask_against_with(
    mut read: TranscriptRead,
    stores: &[PathBuf],
    preloaded: Option<PreloadedQoderAuth>,
) -> TranscriptRead {
    if !read.is_readable() {
        return read;
    }
    let mut gathered = match gather_bindings(stores) {
        Ok(gathered) => gathered,
        Err(unreadable) => return refused(read, unreadable.to_string()),
    };
    if read.kind == Some(TranscriptKind::QoderSession) {
        let loaded = match preloaded {
            Some(auth) => Ok((auth.config_dir, auth.bindings)),
            None => load_qoder_auth_bindings(&read),
        };
        match loaded {
            Ok((config_dir, bindings)) if !bindings.is_empty() => {
                gathered.masked_stores.push(config_dir);
                gathered.bindings.extend(bindings);
            }
            Ok(_) => {}
            Err(reason) => return qoder_auth_refusal(read, &reason),
        }
    }
    if read.turns.is_empty() {
        return read;
    }
    if gathered.bindings.is_empty() {
        read.notices.push(no_values_notice(&join_paths(stores)));
        return read;
    }
    apply_mask(&mut read, &gathered.bindings);
    read.notices.push(format!(
        "secrets masked against current values from {} for {}; a value rotated or \
         removed since the run is not masked",
        join_paths(&gathered.masked_stores),
        unique_names(&gathered.bindings).join(", ")
    ));
    read
}

/// A read of which nothing is shown: the one refusal a pin or a store that
/// cannot be read reaches, `why` naming it. The v1 document the command and
/// the browser serve has no explanation member, so its notices say `why`
/// too (#1461).
fn refused(read: TranscriptRead, why: String) -> TranscriptRead {
    let mut refused = TranscriptRead::refused(
        read.reference,
        read.legacy,
        Unavailable::Unreadable,
        why.clone(),
        read.path,
        false,
        0,
        0,
        read.full_session,
    );
    refused.notices.push(why);
    refused
}

/// `read`'s notices that say something beside its explanation, for a surface
/// that paints both: a refusal that carries its words in each is said once.
pub(crate) fn further_notices(read: &TranscriptRead) -> impl Iterator<Item = &String> {
    let said = read.explanation.as_ref();
    read.notices
        .iter()
        .filter(move |notice| said != Some(*notice))
}

struct Gathered {
    bindings: Vec<BoundSecret>,
    masked_stores: Vec<PathBuf>,
}

/// Every value `stores` hold now, and which of them held one. A store that is
/// absent or empty holds none; the first that stands and cannot be read is
/// the refusal.
fn gather_bindings(stores: &[PathBuf]) -> Result<Gathered, UnreadableStore> {
    let mut out = Gathered {
        bindings: Vec::new(),
        masked_stores: Vec::new(),
    };
    for store in stores {
        let bindings = store_values(store)?;
        if !bindings.is_empty() {
            out.masked_stores.push(store.clone());
            out.bindings.extend(bindings);
        }
    }
    Ok(out)
}

/// `store`'s values, from the store reader's one open
/// ([`secret::store_bindings`]): none where nothing stands at its path.
/// Anything else that yields no values is a refusal, a broken link or a path
/// that cannot be looked up included.
fn store_values(store: &Path) -> Result<Vec<BoundSecret>, UnreadableStore> {
    secret::store_bindings(store).map_err(|error| UnreadableStore {
        path: store.to_path_buf(),
        reason: error.to_string(),
    })
}

fn no_values_notice(stores: &str) -> String {
    format!(
        "secrets not masked: no values found in {stores}; a value bound from another store, or \
         removed since the run, is shown as written"
    )
}

fn apply_mask(read: &mut TranscriptRead, bindings: &[BoundSecret]) {
    for turn in &mut read.turns {
        turn.ts = secret::mask_projected(&turn.ts, bindings);
        for block in &mut turn.blocks {
            block.text = secret::mask_projected(&block.text, bindings);
        }
    }
}

fn unique_names(bindings: &[BoundSecret]) -> Vec<&str> {
    let mut names = Vec::new();
    for binding in bindings {
        let name = binding.name();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn join_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Exact minimal Qoder auth filenames matching
/// `crates/brokkr-drivers/src/adapters/qoder/config.rs::AUTH_FILES`
/// (verified by `qoder_auth_files_match_driver_config`).
const QODER_AUTH_FILES: [&str; 6] = [
    "auth.json",
    "credentials.json",
    "token.json",
    "login.json",
    "oauth.json",
    "account.json",
];

/// The nested login directory and its exact files, matching `AUTH_DIR` and
/// `NESTED_AUTH_FILES` there (verified by the same test).
const QODER_AUTH_DIR: &str = ".auth";
const QODER_NESTED_AUTH_FILES: [&str; 2] = ["user", "machine_id"];

/// Each staged auth file's identity, or `None` where none stands.
#[derive(Debug, Default, PartialEq, Eq)]
struct AuthIdentities {
    flat: [Option<super::safe_fs::Identity>; QODER_AUTH_FILES.len()],
    nested: [Option<super::safe_fs::Identity>; QODER_NESTED_AUTH_FILES.len()],
}

/// Qoder auth bindings captured together with the root and per-file auth
/// identities so transcript reads can load auth before reading bytes and
/// fail closed if any auth file is replaced or removed across the read.
pub(super) struct PreloadedQoderAuth {
    config_dir: PathBuf,
    root_id: super::safe_fs::Identity,
    auth_ids: AuthIdentities,
    bindings: Vec<BoundSecret>,
}

#[derive(Debug, Error)]
pub(super) enum QoderAuthError {
    #[error("missing owning config root")]
    MissingRoot,
    #[error("config root does not match opened transcript")]
    RootMismatch,
    #[error("transcript identity missing or changed")]
    TranscriptChanged,
    #[error("config root changed while loading auth files")]
    RootChanged,
    #[error("auth file changed while loading auth files")]
    AuthChanged,
    #[error("{0}")]
    Io(std::io::ErrorKind),
}

impl From<std::io::Error> for QoderAuthError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.kind())
    }
}

pub(super) fn qoder_auth_refusal(read: TranscriptRead, reason: &QoderAuthError) -> TranscriptRead {
    refused(
        read,
        format!("transcript not shown, since staged qoder auth files cannot be read: {reason}"),
    )
}

/// Load Qoder auth bindings and snapshot root + auth file identities before
/// reading the transcript handle's bytes.
pub(super) fn load_qoder_auth_for_source(
    reference_home: &str,
    source_path: &str,
    source_id: super::safe_fs::Identity,
) -> Result<PreloadedQoderAuth, QoderAuthError> {
    let config_dir = validated_qoder_config_dir(Some(reference_home), Some(source_path))?;
    load_qoder_auth_for_path(config_dir, source_path, source_id, || {})
}

/// Verify that the owning Qoder config root and every staged auth file still
/// hold the exact device/inode identities captured before the transcript read.
pub(super) fn verify_qoder_auth_unchanged(
    preloaded: &PreloadedQoderAuth,
) -> Result<(), QoderAuthError> {
    let canonical_str = preloaded
        .config_dir
        .to_str()
        .ok_or(QoderAuthError::MissingRoot)?;
    verify_root_and_auth(canonical_str, preloaded.root_id, &preloaded.auth_ids)
}

/// Validate that the staged kept Qoder config root owns `read`'s opened
/// transcript (agreeing on canonical path, non-symlink handle traversal, and
/// inode identity) and load its staged auth bindings without following
/// symlinks. Fails closed if the root or any auth file is missing, mismatched,
/// replaced, or removed.
fn load_qoder_auth_bindings(
    read: &TranscriptRead,
) -> Result<(PathBuf, Vec<BoundSecret>), QoderAuthError> {
    load_qoder_auth_bindings_with(read, || {})
}

fn load_qoder_auth_bindings_with(
    read: &TranscriptRead,
    between: impl FnOnce(),
) -> Result<(PathBuf, Vec<BoundSecret>), QoderAuthError> {
    let expected = read
        .source_identity
        .ok_or(QoderAuthError::TranscriptChanged)?;
    let source_path = read.path.as_deref().ok_or(QoderAuthError::MissingRoot)?;
    let ref_home = read.reference.as_ref().map(|r| r.home.as_str());
    let config_dir = validated_qoder_config_dir(ref_home, Some(source_path))?;
    let source_id = super::safe_fs::Identity {
        device: expected.device,
        inode: expected.inode,
    };
    let loaded = load_qoder_auth_for_path(config_dir, source_path, source_id, between)?;
    Ok((loaded.config_dir, loaded.bindings))
}

fn load_qoder_auth_for_path(
    config_dir: PathBuf,
    transcript_path: &str,
    transcript_id: super::safe_fs::Identity,
    between: impl FnOnce(),
) -> Result<PreloadedQoderAuth, QoderAuthError> {
    let canonical_str = config_dir.to_str().ok_or(QoderAuthError::MissingRoot)?;
    let root = super::safe_fs::Dir::open_root(canonical_str)?;
    let root_id = root.identity()?;
    verify_transcript_under_root(&root, &config_dir, transcript_path, transcript_id)?;
    let auth_ids = auth_identities(&root)?;
    let bindings = brokkr_drivers::qoder_auth_bindings(&config_dir)?;
    between();
    verify_root_and_auth(canonical_str, root_id, &auth_ids)?;
    Ok(PreloadedQoderAuth {
        config_dir,
        root_id,
        auth_ids,
        bindings,
    })
}

fn auth_identities(root: &super::safe_fs::Dir) -> Result<AuthIdentities, QoderAuthError> {
    let mut ids = AuthIdentities::default();
    file_identities(root, &QODER_AUTH_FILES, &mut ids.flat)?;
    match root.child(std::ffi::OsStr::new(QODER_AUTH_DIR))? {
        super::safe_fs::Child::Dir(nested) => {
            file_identities(&nested, &QODER_NESTED_AUTH_FILES, &mut ids.nested)?;
        }
        super::safe_fs::Child::Absent => {}
        super::safe_fs::Child::File(_) | super::safe_fs::Child::Unsafe => {
            return Err(QoderAuthError::AuthChanged);
        }
    }
    Ok(ids)
}

fn file_identities(
    dir: &super::safe_fs::Dir,
    names: &[&str],
    ids: &mut [Option<super::safe_fs::Identity>],
) -> Result<(), QoderAuthError> {
    for (slot, name) in ids.iter_mut().zip(names) {
        match dir.child(std::ffi::OsStr::new(name))? {
            super::safe_fs::Child::File(file) => *slot = Some(file.identity()?),
            super::safe_fs::Child::Absent => {}
            super::safe_fs::Child::Dir(_) | super::safe_fs::Child::Unsafe => {
                return Err(QoderAuthError::AuthChanged);
            }
        }
    }
    Ok(())
}

fn verify_root_and_auth(
    canonical_str: &str,
    expected_root: super::safe_fs::Identity,
    expected_auth: &AuthIdentities,
) -> Result<(), QoderAuthError> {
    let after_root = super::safe_fs::Dir::open_root(canonical_str)?;
    if after_root.identity()? != expected_root {
        return Err(QoderAuthError::RootChanged);
    }
    if &auth_identities(&after_root)? != expected_auth {
        return Err(QoderAuthError::AuthChanged);
    }
    Ok(())
}

fn validated_qoder_config_dir(
    reference_home: Option<&str>,
    source_path: Option<&str>,
) -> Result<PathBuf, QoderAuthError> {
    let path_root = source_path.and_then(projects_parent);
    let ref_root = reference_home
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    match (ref_root, path_root) {
        (Some(home), Some(owner)) => {
            let home = std::fs::canonicalize(&home)?;
            let owner = std::fs::canonicalize(&owner)?;
            if home != owner {
                return Err(QoderAuthError::RootMismatch);
            }
            Ok(home)
        }
        (None, Some(owner)) => Ok(std::fs::canonicalize(&owner)?),
        (Some(_), None) | (None, None) => Err(QoderAuthError::MissingRoot),
    }
}

fn projects_parent(path: &str) -> Option<PathBuf> {
    let mut current = Path::new(path).parent()?;
    while let Some(name) = current.file_name() {
        let parent = current.parent()?;
        if name == "projects" {
            return Some(parent.to_path_buf());
        }
        current = parent;
    }
    None
}

fn verify_transcript_under_root(
    root: &super::safe_fs::Dir,
    config_dir: &Path,
    source_path: &str,
    expected: super::safe_fs::Identity,
) -> Result<(), QoderAuthError> {
    let relative = Path::new(source_path)
        .strip_prefix(config_dir)
        .map_err(|_| QoderAuthError::RootMismatch)?;
    let components: Vec<&std::ffi::OsStr> = relative
        .components()
        .map(|component| match component {
            std::path::Component::Normal(name) => Ok(name),
            _ => Err(QoderAuthError::TranscriptChanged),
        })
        .collect::<Result<_, _>>()?;
    let Some((file_name, dirs)) = components.split_last() else {
        return Err(QoderAuthError::TranscriptChanged);
    };
    let mut current: Option<super::safe_fs::Dir> = None;
    for dir_name in dirs {
        let parent = current.as_ref().unwrap_or(root);
        match parent.child(dir_name) {
            Ok(super::safe_fs::Child::Dir(next)) => current = Some(next),
            _ => return Err(QoderAuthError::TranscriptChanged),
        }
    }
    let parent = current.as_ref().unwrap_or(root);
    let actual = match parent.child(file_name) {
        Ok(super::safe_fs::Child::File(file)) => file.identity()?,
        _ => return Err(QoderAuthError::TranscriptChanged),
    };
    if actual != expected {
        return Err(QoderAuthError::TranscriptChanged);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
