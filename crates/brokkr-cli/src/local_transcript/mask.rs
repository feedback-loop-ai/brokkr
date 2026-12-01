//! Pinned-store transcript masking (decision 0012 proposed 2026-11-30 addendum,
//! #1461 item 5, R8): masks a transcript read against the run's pinned kept
//! store (`run/started` `secrets_store`), and also against the store beside
//! the journal when that differs (a superset of needles). An unpinned run
//! keeps `mask_secrets`'s existing behaviour unchanged.

use std::path::{Path, PathBuf};

use brokkr_core::EventEnvelope;
use brokkr_protocol::secret::{self, BoundSecret};
use brokkr_runtime::launch::{started_secrets_store, JsonKind, StartedSecretsStore};
use brokkr_store::Store;
use brokkr_view::transcript::{TranscriptRead, Unavailable};
use thiserror::Error;

/// Why a run's pinned `secrets_store` could not be read from `run/started`
/// (decision 0012 proposed addendum, #1461 L1).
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

/// Mask a transcript read against the run's pinned kept store plus the store
/// beside `journal` whenever the two differ (R8). A run with no pin keeps
/// [`super::mask_secrets`]'s behaviour against `store_beside(journal)` alone.
/// A pin that cannot be read, or a store that stands and cannot be read,
/// refuses the read ([`refused`]).
pub(crate) fn mask_run_secrets(
    mut read: TranscriptRead,
    pinned: Result<Option<&Path>, &PinnedStoreError>,
    journal: &Path,
) -> TranscriptRead {
    let pinned = match pinned {
        Ok(pinned) => pinned,
        Err(error) => return refused(read, error.to_string()),
    };
    let beside = super::store_beside(journal);
    let Some(pinned) = pinned else {
        return super::mask_secrets(read, &beside);
    };
    if !read.is_readable() {
        return read;
    }
    let mut stores = vec![pinned.to_path_buf()];
    if !same_store(pinned, &beside) {
        stores.push(beside);
    }
    let gathered = match gather_bindings(&stores) {
        Ok(gathered) => gathered,
        Err(unreadable) => return refused(read, unreadable.to_string()),
    };
    if read.turns.is_empty() {
        return read;
    }
    if gathered.bindings.is_empty() {
        read.notices.push(no_values_notice(&join_paths(&stores)));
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
/// cannot be read reaches, `why` naming it.
pub(super) fn refused(read: TranscriptRead, why: String) -> TranscriptRead {
    TranscriptRead::refused(
        read.reference,
        read.legacy,
        Unavailable::Unreadable,
        why,
        read.path,
        false,
        0,
        0,
        read.full_session,
    )
}

pub(super) struct Gathered {
    pub(super) bindings: Vec<BoundSecret>,
    pub(super) masked_stores: Vec<PathBuf>,
}

/// Every value `stores` hold now, and which of them held one. A store that is
/// absent or empty holds none; the first that stands and cannot be read is
/// the refusal.
pub(super) fn gather_bindings(stores: &[PathBuf]) -> Result<Gathered, UnreadableStore> {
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

/// `store`'s values: none where nothing stands at its path. Anything else
/// that yields no values is a refusal, a broken link or a path that cannot be
/// looked up included.
fn store_values(store: &Path) -> Result<Vec<BoundSecret>, UnreadableStore> {
    if std::fs::symlink_metadata(store)
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(Vec::new());
    }
    std::fs::metadata(store)
        .map_err(|error| format!("cannot read secrets store {}: {error}", store.display()))
        .and_then(|_| secret::store_names(store))
        .and_then(|names| secret::resolve_bindings(store, &names))
        .map_err(|reason| UnreadableStore {
            path: store.to_path_buf(),
            reason,
        })
}

pub(super) fn no_values_notice(stores: &str) -> String {
    format!(
        "secrets not masked: no values found in {stores}; a value bound from another store, or \
         removed since the run, is shown as written"
    )
}

pub(super) fn apply_mask(read: &mut TranscriptRead, bindings: &[BoundSecret]) {
    for turn in &mut read.turns {
        turn.ts = secret::mask_projected(&turn.ts, bindings);
        for block in &mut turn.blocks {
            block.text = secret::mask_projected(&block.text, bindings);
        }
    }
}

pub(super) fn unique_names(bindings: &[BoundSecret]) -> Vec<&str> {
    let mut names = Vec::new();
    for binding in bindings {
        let name = binding.name();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

pub(super) fn join_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn same_store(a: &Path, b: &Path) -> bool {
    a == b
        || std::fs::canonicalize(a)
            .ok()
            .zip(std::fs::canonicalize(b).ok())
            .is_some_and(|(ca, cb)| ca == cb)
}

#[cfg(test)]
mod tests;
