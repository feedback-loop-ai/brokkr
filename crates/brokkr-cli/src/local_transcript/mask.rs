//! Transcript masking (decision 0012's layer 5, #380, and its proposed
//! 2026-11-30 addendum, #1461 item 5, R8): masks a transcript read against the
//! run's pinned kept store (`run/started` `secrets_store`), and also against
//! the store beside the journal when its path differs as given (a superset of
//! needles). An unpinned run masks against the store beside the journal alone.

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

/// Mask a transcript read against the run's pinned kept store and the store
/// beside `journal` (R8), each read on its own ([`stores_to_read`]). A run
/// with no pin masks against the store beside the journal alone. A pin that
/// cannot be read refuses the read ([`refused`]).
pub(crate) fn mask_run_secrets(
    read: TranscriptRead,
    pinned: Result<Option<&Path>, &PinnedStoreError>,
    journal: &Path,
) -> TranscriptRead {
    let pinned = match pinned {
        Ok(pinned) => pinned,
        Err(error) => return refused(read, error.to_string()),
    };
    let beside = super::store_beside(journal);
    match pinned {
        Some(pinned) => mask_against(read, &stores_to_read(pinned, beside)),
        None => super::mask_secrets(read, &beside),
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
pub(super) fn mask_against(mut read: TranscriptRead, stores: &[PathBuf]) -> TranscriptRead {
    if !read.is_readable() {
        return read;
    }
    let gathered = match gather_bindings(stores) {
        Ok(gathered) => gathered,
        Err(unreadable) => return refused(read, unreadable.to_string()),
    };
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

#[cfg(test)]
mod tests;
