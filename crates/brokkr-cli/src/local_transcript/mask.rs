//! Pinned-store transcript masking (decision 0012 proposed 2026-11-30 addendum,
//! #1461 item 5, R8): masks a transcript read against the run's pinned kept
//! store (`run/started` `secrets_store`), and also against the store beside
//! the journal when that differs (a superset of needles). An unpinned run
//! keeps `mask_secrets`'s existing behaviour unchanged.

use std::path::{Path, PathBuf};

use brokkr_core::envelope::EventType;
use brokkr_protocol::secret::{self, BoundSecret};
use brokkr_store::Store;
use brokkr_view::transcript::TranscriptRead;

/// Read the run's pinned kept store path from its `run/started` event
/// (`secrets_store`), or `None` for a run with no pin (R8).
pub(crate) fn pinned_store(store: &Store, run_id: &str) -> Option<PathBuf> {
    let events = store.load(run_id).ok()?;
    events
        .iter()
        .find(|event| event.event_type == EventType::RunStarted)
        .and_then(|event| event.payload.get("secrets_store"))
        .and_then(serde_json::Value::as_str)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// Mask a transcript read against the run's pinned kept store plus the store
/// beside `journal` whenever the two differ (R8). A run with no pin keeps
/// [`super::mask_secrets`]'s behaviour against `store_beside(journal)` alone.
pub(crate) fn mask_run_secrets(
    mut read: TranscriptRead,
    pinned: Option<&Path>,
    journal: &Path,
) -> TranscriptRead {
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
        read.notices.push(format!(
            "secrets not masked: no values found in {}; a value bound from another store, or \
             removed since the run, is shown as written",
            join_paths(&gathered.empty_stores)
        ));
    }
    read
}

struct Gathered {
    bindings: Vec<BoundSecret>,
    masked_stores: Vec<PathBuf>,
    empty_stores: Vec<PathBuf>,
    errors: Vec<String>,
}

fn gather_bindings(stores: &[PathBuf]) -> Gathered {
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

fn same_store(a: &Path, b: &Path) -> bool {
    a == b
        || std::fs::canonicalize(a)
            .ok()
            .zip(std::fs::canonicalize(b).ok())
            .is_some_and(|(ca, cb)| ca == cb)
}

#[cfg(test)]
mod tests;
