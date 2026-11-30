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

/// Decode the run's pinned kept store from loaded `events` through the runtime's
/// typed [`started_secrets_store`] reader; a malformed or empty pin fails closed.
pub(crate) fn pinned_store_from_events(
    run_id: &str,
    events: &[EventEnvelope],
) -> Result<Option<PathBuf>, PinnedStoreError> {
    match started_secrets_store(events) {
        StartedSecretsStore::Absent => Ok(None),
        StartedSecretsStore::Pinned(path) if path.is_empty() => Err(PinnedStoreError::Empty {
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
/// A pin read error refuses the transcript read with nothing shown, using the
/// existing [`TranscriptRead::refused`] (`Unavailable::Unreadable`) shape.
pub(crate) fn mask_run_secrets(
    mut read: TranscriptRead,
    pinned: Result<Option<&Path>, &PinnedStoreError>,
    journal: &Path,
) -> TranscriptRead {
    let pinned = match pinned {
        Ok(pinned) => pinned,
        Err(error) => {
            return TranscriptRead::refused(
                read.reference,
                read.legacy,
                Unavailable::Unreadable,
                error.to_string(),
                read.path,
                false,
                0,
                0,
                read.full_session,
            );
        }
    };
    let beside = super::store_beside(journal);
    let Some(pinned) = pinned else {
        return super::mask_secrets(read, &beside);
    };
    if read.turns.is_empty() {
        return read;
    }
    let mut stores = vec![pinned.to_path_buf()];
    if !same_store(pinned, &beside) {
        stores.push(beside);
    }
    let gathered = gather_bindings(&stores);
    if !gathered.bindings.is_empty() {
        apply_mask(&mut read, &gathered.bindings);
        read.notices.push(format!(
            "secrets masked against current values from {} for {}; a value rotated or \
             removed since the run is not masked",
            join_paths(&gathered.masked_stores),
            unique_names(&gathered.bindings).join(", ")
        ));
        read.notices.extend(gathered.errors);
        return read;
    }
    read.notices.extend(gathered.errors);
    if !gathered.empty_stores.is_empty() {
        read.notices
            .push(no_values_notice(&join_paths(&gathered.empty_stores)));
    }
    read
}

pub(super) struct Gathered {
    pub(super) bindings: Vec<BoundSecret>,
    pub(super) masked_stores: Vec<PathBuf>,
    pub(super) empty_stores: Vec<PathBuf>,
    pub(super) errors: Vec<String>,
}

pub(super) fn gather_bindings(stores: &[PathBuf]) -> Gathered {
    let mut out = Gathered {
        bindings: Vec::new(),
        masked_stores: Vec::new(),
        empty_stores: Vec::new(),
        errors: Vec::new(),
    };
    for store in stores {
        match secret::store_names(store).and_then(|names| secret::resolve_bindings(store, &names)) {
            Ok(bindings) if !bindings.is_empty() => {
                out.masked_stores.push(store.clone());
                out.bindings.extend(bindings);
            }
            Ok(_) => out.empty_stores.push(store.clone()),
            Err(error) => out.errors.push(format!("secrets not masked: {error}")),
        }
    }
    out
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
