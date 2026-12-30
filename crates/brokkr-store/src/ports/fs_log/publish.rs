//! Atomic run-directory staging and publication under `.create.lock`
//! (decision 0126 ruling 4, decision 0156 ruling 7).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use brokkr_core::envelope::EventEnvelope;
use serde::Serialize;
use serde_json::Value;

use super::lock_io::open_create_lock;
use super::tip::{collect_marked, persist_marked_members, MarkedBasis, TipState, TIP_FILE};
use super::{
    CLAIM_LEASE_FILE, CREATE_LOCK_FILE, EVENTS_FILE, LOCK_FILE, MANIFEST_FILE, RUN_META_FILE,
    STAGING_PREFIX,
};
use crate::ports::{format_canonical_ndjson, reject_symlink, sync_dir, RunMetadata};
use crate::StoreError;

/// One-shot hook invoked after `.create.lock` is held and staging is populated,
/// immediately before the commit-guard check and `fs::rename` publication
/// (used by binding tests).
#[cfg(any(test, feature = "test-support"))]
pub(super) struct PublishHook(std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>);

#[cfg(any(test, feature = "test-support"))]
impl PublishHook {
    pub(super) fn empty() -> Self {
        Self(std::sync::Mutex::new(None))
    }

    pub(super) fn set(&self, hook: impl FnOnce() + Send + 'static) {
        *self.0.lock().expect("before_publish lock") = Some(Box::new(hook));
    }

    pub(super) fn run(&self) {
        let hook = self.0.lock().expect("before_publish lock").take();
        if let Some(hook) = hook {
            hook();
        }
    }
}

fn write_new_synced_file(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if !bytes.is_empty() {
        file.write_all(bytes)?;
    }
    file.sync_data()?;
    Ok(())
}

fn write_json_synced_file<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec(value)?;
    write_new_synced_file(path, &bytes)
}

fn populate_initial_events(staging: &Path, envelopes: &[EventEnvelope]) -> Result<(), StoreError> {
    let ndjson = if envelopes.is_empty() {
        String::new()
    } else {
        format_canonical_ndjson(envelopes)?
    };
    write_new_synced_file(&staging.join(EVENTS_FILE), ndjson.as_bytes())?;
    let tip = TipState::from_stream(envelopes, ndjson.as_bytes());
    let initial_marked = collect_marked(envelopes);
    if !initial_marked.is_empty() {
        let staging_fd = File::open(staging)?;
        persist_marked_members(&staging_fd, staging, &initial_marked, MarkedBasis::Complete)?;
    }
    write_json_synced_file(&staging.join(TIP_FILE), &tip)
}

pub(super) fn populate_run_dir(
    staging: &Path,
    manifest: &Value,
    metadata: Option<&RunMetadata>,
    claim_lease: Option<&str>,
    envelopes: &[EventEnvelope],
    arrival: Option<&crate::Arrival>,
) -> Result<(), StoreError> {
    if let Some(receipt) = arrival {
        write_json_synced_file(&staging.join(super::ARRIVAL_FILE), receipt)?;
    }
    populate_initial_events(staging, envelopes)?;
    write_json_synced_file(&staging.join(MANIFEST_FILE), manifest)?;
    write_new_synced_file(&staging.join(LOCK_FILE), &[])?;
    if let Some(meta) = metadata {
        write_json_synced_file(&staging.join(RUN_META_FILE), meta)?;
    }
    if let Some(lease) = claim_lease {
        write_new_synced_file(&staging.join(CLAIM_LEASE_FILE), lease.as_bytes())?;
    }
    sync_dir(staging)?;
    Ok(())
}

pub(super) fn create_run_dir_atomic(
    root: &Path,
    run_id: &str,
    manifest: &Value,
    metadata: Option<&RunMetadata>,
    arrival: Option<&crate::Arrival>,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    create_run_dir_atomic_with(
        root,
        run_id,
        |staging| populate_run_dir(staging, manifest, metadata, None, envelopes, arrival),
        sync_dir,
    )
}

pub(in crate::ports) fn create_run_dir_atomic_with(
    root: &Path,
    run_id: &str,
    populate: impl FnOnce(&Path) -> Result<(), StoreError>,
    sync_root: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), StoreError> {
    let _create_lock = open_create_lock(&root.join(CREATE_LOCK_FILE))?;
    let run_dir = root.join(run_id);
    if reject_symlink(&run_dir)?.is_some() {
        return Err(StoreError::RunExists(run_id.to_string()));
    }
    let staging = root.join(format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4()));
    fs::create_dir(&staging)?;
    let published = populate(&staging).and_then(|()| {
        crate::commit_guard::check_current_thread()?;
        fs::rename(&staging, &run_dir)?;
        Ok(())
    });
    if let Err(err) = published {
        let _ = fs::remove_dir_all(&staging);
        return Err(err);
    }
    if let Err(err) = sync_root(root) {
        let _ = fs::remove_dir_all(&run_dir);
        return Err(StoreError::Io(err));
    }
    Ok(())
}
