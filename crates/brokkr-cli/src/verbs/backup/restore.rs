//! Verified recovery bundle restore (decision 0141, #431): validates every
//! bundle manifest entry, digest, pinned manifest, retained artifact, and Git
//! bundle (including full first-parent anchor history) before accepting
//! anything into a new destination. Starts nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use brokkr_store::backup::{
    restore_returning_inventory_bytes, restore_with_inventory_bytes, BackupError,
    Restored as StoreRestored, INVENTORY_MAX_BYTES,
};
use brokkr_store::Store;
use serde::Serialize;
use serde_json::Value;
use tempfile::TempDir;

use super::bundle::{
    cited_artifact_digests, parse_bundle_manifest, parse_journal_inventory, prepare_empty_dir,
    private_tempdir, private_tempdir_in, read_bundle_manifest_bytes, stage_verified_file_entry,
    sync_directory, validate_relative_path, validate_run_id, verification_for, verify_file_entry,
    verify_file_entry_streaming, write_synced_file, ArtifactEntry, BundleBoundary, BundleError,
    BundleExclusion, BundleHead, BundleManifest, FileEntry, GitBundleEntry, GitRefEntry,
    ManifestEntry, ReferenceKind, UnavailableReference, VerificationNotice, ARTIFACTS_DIR,
    ARTIFACT_DIGESTS_DIR, GIT_BUNDLE_MAX_BYTES, INVENTORY_FILE, MANIFEST_MAX_BYTES,
    RECOVERY_BUNDLE_FORMAT, SNAPSHOT_FILE,
};
use super::git::{
    detect_bundle_object_format, git_cmd, git_cmd_os, pin_boundary_anchor, PinnedAnchor,
};
use super::signature::{probe_unverified_signature, SignatureStatus, VerifyKeyring};

mod destinations;
pub(crate) use destinations::{
    check_destinations, check_output_case_collisions_with, parent_of, probe_case_insensitive,
    publish_and_sync_journal, refuse_occupied_journal,
};
#[cfg(test)]
pub(crate) use destinations::{
    check_distinct_destinations_with, find_case_collision, probe_normalization_insensitive,
    probe_resolved_parent, publish_restored_journal, resolve_destination_path,
};

/// Targets for restoring a full recovery bundle into new locations.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BundleRestoreOptions<'a> {
    pub(crate) from: &'a Path,
    pub(crate) to: &'a Path,
    pub(crate) manifests_to: Option<&'a Path>,
    pub(crate) artifacts_to: Option<&'a Path>,
    pub(crate) repo_to: Option<&'a Path>,
    pub(crate) verify_key: Option<&'a Path>,
}

/// What a verified recovery bundle restore placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RestoredBundle {
    pub(crate) format: String,
    pub(crate) restored: String,
    pub(crate) runs: u64,
    pub(crate) events: u64,
    pub(crate) manifests_restored: usize,
    pub(crate) artifacts_restored: usize,
    pub(crate) git_refs_restored: usize,
    pub(crate) unavailable_references: Vec<UnavailableReference>,
    pub(crate) excluded: Vec<BundleExclusion>,
    pub(crate) authenticity_status: String,
    pub(crate) verification: VerificationNotice,
}

/// Full outcome of a verified recovery bundle restore, carrying the verified
/// manifest, its exact byte length, and optional detached signature outcome so
/// offline restore drills never re-read `bundle.json` or `bundle.json.sig`.
#[derive(Debug)]
pub(crate) struct RestoredBundleOutcome {
    pub(crate) report: RestoredBundle,
    pub(crate) manifest: BundleManifest,
    pub(crate) manifest_bytes: u64,
    pub(crate) signature: SignatureStatus,
}

/// Verified Git bundle staged privately in a `0700` temp dir alongside its
/// unbundled verification bare repo so anchor checks and `--repo-to` import
/// never reopen `from/git/objects.bundle`.
struct StagedGitBundle {
    _stage: TempDir,
    bundle_path: PathBuf,
    check_repo: PathBuf,
}

/// Verified non-journal payloads ready to cross-check against the snapshot
/// database and publish once every check passes.
struct VerifiedFiles {
    manifest: BundleManifest,
    manifest_bytes: u64,
    signature: SignatureStatus,
    inv_bytes: Vec<u8>,
    manifests: Vec<(String, Vec<u8>)>,
    parsed_manifests: BTreeMap<String, Value>,
    artifacts: Vec<(String, Vec<u8>)>,
    git_bundle: Option<StagedGitBundle>,
}

/// A verified legacy journal-only snapshot staged beside its destination,
/// carrying the exact `inventory.json` bytes verified during staging so
/// callers (restore and offline drill) never re-read `from/inventory.json`.
pub(crate) struct StagedLegacyJournal {
    _stage_dir: TempDir,
    pub(crate) staged_db: PathBuf,
    restored: StoreRestored,
    pub(crate) inventory_bytes: Vec<u8>,
}

/// Stage and verify a legacy journal-only backup in a single pass without
/// publishing it yet so the caller can recheck layout before publication.
pub(crate) fn stage_legacy_journal(
    from: &Path,
    to: &Path,
) -> Result<StagedLegacyJournal, BundleError> {
    let abs_to = std::path::absolute(to)?;
    refuse_occupied_journal(&abs_to)?;
    let parent = parent_of(&abs_to);
    std::fs::create_dir_all(parent)?;
    let stage_dir = private_tempdir_in(parent, ".brokkr-restore-stage-")?;
    let staged_db = stage_dir.path().join(SNAPSHOT_FILE);
    let (restored, inventory_bytes) = restore_returning_inventory_bytes(from, &staged_db)?;
    Ok(StagedLegacyJournal {
        _stage_dir: stage_dir,
        staged_db,
        restored,
        inventory_bytes,
    })
}

/// Publish a previously staged legacy journal to `to`, checking destination
/// sidecars around publication, syncing the parent directory, and rolling back
/// `to` if the sync fails or a sidecar appeared concurrently.
pub(crate) fn publish_staged_legacy_journal(
    staged: StagedLegacyJournal,
    to: &Path,
) -> Result<StoreRestored, BundleError> {
    let abs_to = std::path::absolute(to)?;
    publish_and_sync_journal(&staged.staged_db, &abs_to, &mut sync_directory)?;
    Ok(StoreRestored {
        to: abs_to,
        runs: staged.restored.runs,
        events: staged.restored.events,
    })
}

/// Verify and restore a `brokkr.recovery-bundle.v1` backup into new paths.
pub(crate) fn restore_bundle(
    options: BundleRestoreOptions<'_>,
) -> Result<RestoredBundle, BundleError> {
    restore_bundle_with(options, &mut || {})
}

/// [`restore_bundle`] with a seam invoked after verifying `bundle.json`,
/// `inventory.json`, manifests, artifacts, and staging `git/objects.bundle`,
/// and before staging `journal.db`, so tests can prove source swaps or
/// removals cannot publish an unverified database or break `--repo-to`.
pub(crate) fn restore_bundle_with(
    options: BundleRestoreOptions<'_>,
    before_stage: &mut dyn FnMut(),
) -> Result<RestoredBundle, BundleError> {
    Ok(restore_bundle_with_manifest(options, before_stage)?.report)
}

/// [`restore_bundle_with`] also returning the exact parsed [`BundleManifest`],
/// its on-disk byte length, and optional verified signature from the single
/// restore pass so offline drills never re-read `bundle.json` or `bundle.json.sig`.
pub(crate) fn restore_bundle_with_manifest(
    options: BundleRestoreOptions<'_>,
    before_stage: &mut dyn FnMut(),
) -> Result<RestoredBundleOutcome, BundleError> {
    restore_bundle_with_seams(
        options,
        before_stage,
        &mut probe_case_insensitive,
        &mut |_| {},
    )
}

/// [`restore_bundle_with_manifest`] with injectable case-insensitivity probe
/// and live-stage observer seams for deterministic collision and permission
/// tests (decision 0071 ruling 2).
pub(crate) fn restore_bundle_with_seams(
    options: BundleRestoreOptions<'_>,
    before_stage: &mut dyn FnMut(),
    case_probe: &mut dyn FnMut(&Path) -> bool,
    inspect_stage: &mut dyn FnMut(&Path),
) -> Result<RestoredBundleOutcome, BundleError> {
    check_destinations(&options)?;
    let abs_to = std::path::absolute(options.to)?;
    let verified = verify_bundle_files(options.from, options.verify_key)?;
    check_output_case_collisions_with(&options, &verified.manifest, case_probe)?;
    before_stage();
    let parent = parent_of(&abs_to);
    std::fs::create_dir_all(parent)?;
    let stage_dir = private_tempdir_in(parent, ".brokkr-restore-stage-")?;
    let (staged_db, restored) =
        stage_bundle_snapshot(options.from, stage_dir.path(), &verified.inv_bytes)?;
    inspect_stage(&staged_db);
    let histories =
        verify_snapshot_consistency(&staged_db, &verified.manifest, &verified.parsed_manifests)?;
    if let (Some(git), Some(staged_git)) = (&verified.manifest.git, &verified.git_bundle) {
        inspect_stage(&staged_git.bundle_path);
        verify_bundled_anchors(
            &staged_git.check_repo,
            git,
            &verified.manifest.boundary,
            &histories,
        )?;
    }
    publish_and_sync_journal(&staged_db, &abs_to, &mut sync_directory)?;
    let (manifests_restored, artifacts_restored, git_refs_restored) =
        publish_optional_outputs(&options, &verified)?;
    let (verification, authenticity_status) = verification_for(&verified.signature);
    let report = RestoredBundle {
        format: RECOVERY_BUNDLE_FORMAT.into(),
        restored: abs_to.display().to_string(),
        runs: restored.runs,
        events: restored.events,
        manifests_restored,
        artifacts_restored,
        git_refs_restored,
        unavailable_references: verified.manifest.unavailable_references.clone(),
        excluded: verified.manifest.excluded.clone(),
        authenticity_status,
        verification,
    };
    Ok(RestoredBundleOutcome {
        report,
        manifest: verified.manifest,
        manifest_bytes: verified.manifest_bytes,
        signature: verified.signature,
    })
}

fn publish_optional_outputs(
    options: &BundleRestoreOptions<'_>,
    verified: &VerifiedFiles,
) -> Result<(usize, usize, usize), BundleError> {
    let manifests_restored = match options.manifests_to {
        Some(dir) => write_restored_manifests(dir, &verified.manifests)?,
        None => 0,
    };
    let artifacts_restored = match options.artifacts_to {
        Some(dir) => write_restored_artifacts(dir, &verified.artifacts)?,
        None => 0,
    };
    let git_refs_restored = match (
        options.repo_to,
        &verified.manifest.git,
        &verified.git_bundle,
    ) {
        (Some(dir), Some(git), Some(staged_git)) => {
            restore_git_repo(dir, &staged_git.bundle_path, git)?
        }
        _ => 0,
    };
    Ok((manifests_restored, artifacts_restored, git_refs_restored))
}

/// Verify a recovery bundle for retention ranking: validates `bundle.json`,
/// `inventory.json`, pinned manifests (dropping raw manifest bytes after
/// parsing), retained artifacts one file at a time via streaming SHA-256,
/// the Git bundle, full SQLite snapshot verification on a single private
/// staged copy, cited-artifact consistency, and full first-parent anchor
/// histories.
pub(crate) fn verify_bundle_for_retention(from: &Path) -> Result<BundleManifest, BundleError> {
    verify_bundle_for_retention_with(from, &mut |_| {})
}

/// [`verify_bundle_for_retention`] with a seam inspecting live private staging
/// files before drop so tests prove retention stages into owner-only `0700`
/// directories with `0600` copies even under permissive `umask`.
pub(crate) fn verify_bundle_for_retention_with(
    from: &Path,
    inspect_stage: &mut dyn FnMut(&Path),
) -> Result<BundleManifest, BundleError> {
    Ok(verify_bundle_offline_with(from, None, inspect_stage)?.0)
}

/// Verify a recovery bundle completely offline without writing to any target
/// destination, optionally authenticating `bundle.json.sig` against `verify_key`.
pub(crate) fn verify_bundle_offline(
    from: &Path,
    verify_key: Option<&Path>,
) -> Result<(BundleManifest, SignatureStatus), BundleError> {
    verify_bundle_offline_with(from, verify_key, &mut |_| {})
}

fn verify_bundle_offline_with(
    from: &Path,
    verify_key: Option<&Path>,
    inspect_stage: &mut dyn FnMut(&Path),
) -> Result<(BundleManifest, SignatureStatus), BundleError> {
    let (manifest, _, signature) = load_and_maybe_verify_manifest(from, verify_key)?;
    let inv_bytes = verify_inventory_agreement(from, &manifest)?;
    let verified_manifests = verify_manifests(from, &manifest, false)?;
    verify_artifacts_streaming(from, &manifest.artifacts)?;
    let staged_git = match &manifest.git {
        Some(git) => Some(stage_and_verify_git_bundle(from, git)?),
        None => None,
    };
    let stage_dir = private_tempdir(".brokkr-retention-stage-")?;
    let (staged_db, _) = stage_bundle_snapshot(from, stage_dir.path(), &inv_bytes)?;
    inspect_stage(&staged_db);
    let histories = verify_snapshot_consistency(&staged_db, &manifest, &verified_manifests.parsed)?;
    if let (Some(git), Some(git_bundle)) = (&manifest.git, &staged_git) {
        inspect_stage(&git_bundle.bundle_path);
        verify_bundled_anchors(&git_bundle.check_repo, git, &manifest.boundary, &histories)?;
    }
    Ok((manifest, signature))
}

fn load_and_maybe_verify_manifest(
    from: &Path,
    verify_key: Option<&Path>,
) -> Result<(BundleManifest, u64, SignatureStatus), BundleError> {
    let keyring = verify_key.map(VerifyKeyring::load).transpose()?;
    let manifest_raw = read_bundle_manifest_bytes(from)?;
    let signature = match keyring {
        Some(ring) => {
            SignatureStatus::Verified(ring.verify_manifest_signature(from, &manifest_raw)?)
        }
        None => probe_unverified_signature(from)?,
    };
    let manifest = parse_bundle_manifest(&manifest_raw)?;
    Ok((manifest, manifest_raw.len() as u64, signature))
}

/// Copy `from/journal.db` ONCE into `stage_dir` (refusing symlinks and FIFOs)
/// and run `brokkr-store`'s full snapshot verification against the exact
/// verified `inv_bytes` pinned by `bundle.json`.
fn stage_bundle_snapshot(
    from: &Path,
    stage_dir: &Path,
    inv_bytes: &[u8],
) -> Result<(PathBuf, StoreRestored), BundleError> {
    let staged_db = stage_dir.join(SNAPSHOT_FILE);
    let restored = restore_with_inventory_bytes(&from.join(SNAPSHOT_FILE), inv_bytes, &staged_db)?;
    Ok((staged_db, restored))
}

/// Verify `bundle.json`, `inventory.json`, all pinned manifests, all retained
/// artifacts, and stage/verify the Git bundle before staging `journal.db` or
/// touching any destination.
fn verify_bundle_files(
    from: &Path,
    verify_key: Option<&Path>,
) -> Result<VerifiedFiles, BundleError> {
    let (manifest, manifest_bytes, signature) = load_and_maybe_verify_manifest(from, verify_key)?;
    let inv_bytes = verify_inventory_agreement(from, &manifest)?;
    let verified_manifests = verify_manifests(from, &manifest, true)?;
    let artifacts = verify_artifacts(from, &manifest.artifacts)?;
    let git_bundle = match &manifest.git {
        Some(git) => Some(stage_and_verify_git_bundle(from, git)?),
        None => None,
    };
    Ok(VerifiedFiles {
        manifest,
        manifest_bytes,
        signature,
        inv_bytes,
        manifests: verified_manifests.raw,
        parsed_manifests: verified_manifests.parsed,
        artifacts,
        git_bundle,
    })
}

pub(crate) fn verify_inventory_agreement(
    from: &Path,
    manifest: &BundleManifest,
) -> Result<Vec<u8>, BundleError> {
    if manifest.journal_inventory.path != INVENTORY_FILE {
        return Err(BundleError::InventoryDisagreement {
            detail: format!(
                "journal_inventory.path '{}' must be '{INVENTORY_FILE}'",
                manifest.journal_inventory.path
            ),
        });
    }
    if manifest.snapshot.path != SNAPSHOT_FILE {
        return Err(BundleError::InventoryDisagreement {
            detail: format!(
                "snapshot.path '{}' must be '{SNAPSHOT_FILE}'",
                manifest.snapshot.path
            ),
        });
    }
    let inv_bytes = match verify_file_entry(from, &manifest.journal_inventory, INVENTORY_MAX_BYTES)
    {
        Ok(bytes) => bytes,
        Err(BundleError::FileTooLarge { path, bound }) => {
            return Err(BackupError::InventoryTooLarge { path, bound }.into());
        }
        Err(err) => return Err(err),
    };
    let inv = parse_journal_inventory(&inv_bytes, &from.join(INVENTORY_FILE))?;
    if inv.format != manifest.journal_inventory_format {
        return Err(BundleError::InventoryDisagreement {
            detail: format!(
                "format '{}' disagrees with '{}'",
                inv.format, manifest.journal_inventory_format
            ),
        });
    }
    if inv.snapshot.bytes != manifest.snapshot.bytes
        || inv.snapshot.sha256 != manifest.snapshot.sha256
    {
        return Err(BundleError::InventoryDisagreement {
            detail: "snapshot size or sha256 disagrees between bundle.json and inventory.json"
                .into(),
        });
    }
    if inv.boundary != manifest.boundary {
        return Err(BundleError::InventoryDisagreement {
            detail: "snapshot boundary disagrees between bundle.json and inventory.json".into(),
        });
    }
    Ok(inv_bytes)
}

struct VerifiedManifests {
    raw: Vec<(String, Vec<u8>)>,
    parsed: BTreeMap<String, Value>,
}

fn verify_manifests(
    from: &Path,
    manifest: &BundleManifest,
    keep_raw: bool,
) -> Result<VerifiedManifests, BundleError> {
    if manifest.manifests.len() != manifest.boundary.heads.len() {
        return Err(BundleError::InventoryDisagreement {
            detail: format!(
                "manifest count ({}) disagrees with boundary runs ({})",
                manifest.manifests.len(),
                manifest.boundary.heads.len()
            ),
        });
    }
    let mut raw = if keep_raw {
        Vec::with_capacity(manifest.manifests.len())
    } else {
        Vec::new()
    };
    let mut parsed = BTreeMap::new();
    let mut seen_runs = BTreeSet::new();
    let mut seen_paths = BTreeSet::new();
    for entry in &manifest.manifests {
        validate_run_id(&entry.run_id)?;
        let rel = validate_relative_path(&entry.file.path)?;
        if !seen_runs.insert(entry.run_id.as_str()) {
            return Err(BundleError::InventoryDisagreement {
                detail: format!("duplicate manifest entry for run '{}'", entry.run_id),
            });
        }
        if !seen_paths.insert(rel) {
            return Err(BundleError::InventoryDisagreement {
                detail: format!("duplicate manifest path '{}'", entry.file.path),
            });
        }
        let (bytes, value) = verify_one_manifest(from, entry)?;
        if keep_raw {
            raw.push((entry.run_id.clone(), bytes));
        }
        parsed.insert(entry.run_id.clone(), value);
    }
    Ok(VerifiedManifests { raw, parsed })
}

fn verify_one_manifest(
    from: &Path,
    entry: &ManifestEntry,
) -> Result<(Vec<u8>, Value), BundleError> {
    let bytes = verify_file_entry(from, &entry.file, MANIFEST_MAX_BYTES)?;
    let value: Value = serde_json::from_slice(&bytes)?;
    Ok((bytes, value))
}

fn check_unique_artifacts(entries: &[ArtifactEntry]) -> Result<(), BundleError> {
    let mut seen_digests = BTreeSet::new();
    let mut seen_paths = BTreeSet::new();
    for entry in entries {
        let rel = validate_relative_path(&entry.path)?;
        if !seen_digests.insert(entry.sha256.as_str()) {
            return Err(BundleError::InventoryDisagreement {
                detail: format!("duplicate artifact digest '{}'", entry.sha256),
            });
        }
        if !seen_paths.insert(rel) {
            return Err(BundleError::InventoryDisagreement {
                detail: format!("duplicate artifact path '{}'", entry.path),
            });
        }
    }
    Ok(())
}

fn verify_artifacts(
    from: &Path,
    entries: &[ArtifactEntry],
) -> Result<Vec<(String, Vec<u8>)>, BundleError> {
    check_unique_artifacts(entries)?;
    let mut verified = Vec::with_capacity(entries.len());
    for entry in entries {
        let file = FileEntry {
            path: entry.path.clone(),
            bytes: entry.bytes,
            sha256: entry.sha256.clone(),
        };
        let bytes = verify_file_entry(from, &file, entry.bytes)?;
        verified.push((entry.sha256.clone(), bytes));
    }
    Ok(verified)
}

fn verify_artifacts_streaming(from: &Path, entries: &[ArtifactEntry]) -> Result<(), BundleError> {
    check_unique_artifacts(entries)?;
    for entry in entries {
        let file = FileEntry {
            path: entry.path.clone(),
            bytes: entry.bytes,
            sha256: entry.sha256.clone(),
        };
        verify_file_entry_streaming(from, &file, entry.bytes)?;
    }
    Ok(())
}

/// Stage the Git bundle in one streaming pass into a private `0700` temp
/// directory (refusing intermediate & leaf symlinks and verifying exact size
/// and SHA-256) and confirm `git bundle verify` + exact raw-byte ref list pass
/// in an isolated temporary bare repository.
fn stage_and_verify_git_bundle(
    from: &Path,
    git: &GitBundleEntry,
) -> Result<StagedGitBundle, BundleError> {
    let stage = private_tempdir(".brokkr-git-stage-")?;
    let bundle_path = stage.path().join("objects.bundle");
    let file = FileEntry {
        path: git.path.clone(),
        bytes: git.bytes,
        sha256: git.sha256.clone(),
    };
    stage_verified_file_entry(from, &file, GIT_BUNDLE_MAX_BYTES, &bundle_path)?;
    let check_repo = stage.path().join("check.git");
    std::fs::create_dir_all(&check_repo)?;
    unbundle_and_check_refs(&check_repo, &bundle_path, git)?;
    Ok(StagedGitBundle {
        _stage: stage,
        bundle_path,
        check_repo,
    })
}

/// Walk and verify the FULL first-parent anchor history of every imported
/// `refs/forge/<run_id>` anchor against the staged snapshot's boundary head
/// and recorded `(seq -> event_hash)` history, rejecting contradicting hashes,
/// unknown versions, non-monotonic parent sequences, or off-boundary tips.
fn verify_bundled_anchors(
    repo_dir: &Path,
    git: &GitBundleEntry,
    boundary: &BundleBoundary,
    histories: &BTreeMap<String, BTreeMap<u64, String>>,
) -> Result<(), BundleError> {
    let heads: BTreeMap<&str, (&BundleHead, &BTreeMap<u64, String>)> = boundary
        .heads
        .iter()
        .map(|head| (head.run_id.as_str(), (head, &histories[&head.run_id])))
        .collect();
    for entry in &git.refs {
        // Enforced upfront by `unbundle_and_check_refs` (bound by
        // `restore_refuses_unlisted_git_refs_and_mismatched_ref_lists`).
        let run_id = entry
            .name
            .strip_prefix("refs/forge/")
            .expect("unbundle_and_check_refs enforces refs/forge/ prefix");
        if run_id.contains('/') {
            continue;
        }
        let Some((head, history)) = heads.get(run_id) else {
            return Err(BundleError::AnchorVerificationFailed {
                run_id: run_id.to_owned(),
                detail: "anchor ref names a run absent from snapshot boundary".into(),
            });
        };
        match pin_boundary_anchor(repo_dir, &entry.oid, head, history)? {
            PinnedAnchor::Pinned(pinned_oid) if pinned_oid == entry.oid => {}
            _ => {
                return Err(BundleError::AnchorVerificationFailed {
                    run_id: run_id.to_owned(),
                    detail: format!(
                        "anchor commit '{}' does not match snapshot boundary seq {} head {}",
                        entry.oid, head.seq, head.chain_head
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Verify pinned manifest JSON equals each run's manifest in `snapshot_path`,
/// verify every artifact digest cited by the snapshot journal is accounted for
/// in `bundle.json`, and return each run's `(seq -> event_hash)` history for
/// full first-parent anchor verification.
pub(crate) fn verify_snapshot_consistency(
    snapshot_path: &Path,
    manifest: &BundleManifest,
    parsed: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, BTreeMap<u64, String>>, BundleError> {
    let store = Store::open_read_only(snapshot_path)?;
    for head in &manifest.boundary.heads {
        let recorded = store.manifest(&head.run_id)?;
        match parsed.get(&head.run_id) {
            Some(bundled) if bundled == &recorded => {}
            _ => {
                return Err(BundleError::ManifestMismatch {
                    run_id: head.run_id.clone(),
                });
            }
        }
    }
    verify_cited_artifacts_and_collect_histories(&store, manifest)
}

fn verify_cited_artifacts_and_collect_histories(
    store: &Store,
    manifest: &BundleManifest,
) -> Result<BTreeMap<String, BTreeMap<u64, String>>, BundleError> {
    let bundled: BTreeSet<&str> = manifest
        .artifacts
        .iter()
        .map(|entry| entry.sha256.as_str())
        .collect();
    let unavailable: BTreeSet<(&str, &str)> = manifest
        .unavailable_references
        .iter()
        .filter(|entry| entry.kind == ReferenceKind::Artifact)
        .map(|entry| (entry.run_id.as_str(), entry.reference.as_str()))
        .collect();
    let mut histories = BTreeMap::new();
    for head in &manifest.boundary.heads {
        let events = store.load(&head.run_id)?;
        for sha in cited_artifact_digests(&events) {
            if !bundled.contains(sha.as_str())
                && !unavailable.contains(&(head.run_id.as_str(), sha.as_str()))
            {
                return Err(BundleError::UndeclaredCitedArtifact {
                    run_id: head.run_id.clone(),
                    sha256: sha,
                });
            }
        }
        let history = events
            .into_iter()
            .map(|event| (event.seq, event.event_hash))
            .collect();
        histories.insert(head.run_id.clone(), history);
    }
    Ok(histories)
}

fn write_restored_manifests(
    dir: &Path,
    manifests: &[(String, Vec<u8>)],
) -> Result<usize, BundleError> {
    prepare_empty_dir(dir)?;
    for (run_id, bytes) in manifests {
        write_synced_file(&dir.join(format!("{run_id}.manifest.json")), bytes)?;
    }
    sync_directory(dir)?;
    Ok(manifests.len())
}

/// Restore retained artifacts into `<dir>/artifacts/sha256/<hex>` with
/// owner-only permissions (`0o700` dirs, `0o600` files) so runtime's
/// `artifacts::retained` reader accepts them directly offline.
fn write_restored_artifacts(
    dir: &Path,
    artifacts: &[(String, Vec<u8>)],
) -> Result<usize, BundleError> {
    prepare_empty_dir(dir)?;
    let artifacts_root = dir.join(ARTIFACTS_DIR);
    let digests_dir = artifacts_root.join(ARTIFACT_DIGESTS_DIR);
    DirBuilder::new().mode(0o700).create(&artifacts_root)?;
    DirBuilder::new().mode(0o700).create(&digests_dir)?;
    for (sha, bytes) in artifacts {
        let target = digests_dir.join(sha);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&target)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    sync_directory(&digests_dir)?;
    sync_directory(&artifacts_root)?;
    sync_directory(dir)?;
    Ok(artifacts.len())
}

fn restore_git_repo(
    dir: &Path,
    bundle_path: &Path,
    git: &GitBundleEntry,
) -> Result<usize, BundleError> {
    prepare_empty_dir(dir)?;
    unbundle_and_check_refs(dir, bundle_path, git)?;
    Ok(git.refs.len())
}

/// Parse `git bundle list-heads` raw stdout into exact `(refname_bytes -> oid_bytes)`
/// without lossy UTF-8 conversion so non-UTF-8 bytes (e.g. `0xff`) never collide
/// with `U+FFFD`.
pub(crate) fn parse_bundle_refs(raw: &[u8]) -> BTreeMap<Vec<u8>, Vec<u8>> {
    let mut refs = BTreeMap::new();
    for raw_line in raw.split(|&b| b == b'\n') {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if let Some(space) = line.iter().position(|&b| b == b' ') {
            refs.insert(line[space + 1..].to_vec(), line[..space].to_vec());
        }
    }
    refs
}

/// Verify the exact raw-byte ref table from `git bundle list-heads` matches
/// `expected_entries` one-to-one with no duplicates, no non-`refs/forge/`
/// entries, and no unlisted or non-UTF-8 bundle refs.
pub(crate) fn check_bundle_refs(
    bundle_refs: &BTreeMap<Vec<u8>, Vec<u8>>,
    expected_entries: &[GitRefEntry],
) -> Result<(), BundleError> {
    let mut expected_refs: BTreeSet<&[u8]> = BTreeSet::new();
    for expected in expected_entries {
        let name_bytes = expected.name.as_bytes();
        if !expected_refs.insert(name_bytes) {
            return Err(BundleError::InventoryDisagreement {
                detail: format!("duplicate git ref entry '{}'", expected.name),
            });
        }
        let found_bytes = bundle_refs.get(name_bytes);
        if !expected.name.starts_with("refs/forge/")
            || found_bytes.map(Vec::as_slice) != Some(expected.oid.as_bytes())
        {
            return Err(BundleError::GitRefMismatch {
                name: expected.name.clone(),
                expected: expected.oid.clone(),
                found: found_bytes.map(|b| String::from_utf8_lossy(b).into_owned()),
            });
        }
    }
    for (name, oid) in bundle_refs {
        if !expected_refs.contains(name.as_slice()) {
            return Err(BundleError::UnlistedGitRef {
                name: String::from_utf8_lossy(name).into_owned(),
                oid: String::from_utf8_lossy(oid).into_owned(),
            });
        }
    }
    Ok(())
}

/// Command-runner closure seam for [`import_bundle_refs_with`].
pub(crate) type GitRunner<'a> =
    &'a mut dyn FnMut(&Path, &[&OsStr], Option<&str>) -> Result<Vec<u8>, BundleError>;

/// Unpack `bundle_path` and create `refs` using O(1) argv (`git bundle unbundle`
/// + `git update-ref --stdin`) so importing thousands of refs never hits `ARG_MAX`.
pub(crate) fn import_bundle_refs_with(
    repo_dir: &Path,
    bundle_path: &Path,
    refs: &[GitRefEntry],
    run_git: GitRunner<'_>,
) -> Result<(), BundleError> {
    let unbundle = [
        OsStr::new("bundle"),
        OsStr::new("unbundle"),
        bundle_path.as_os_str(),
    ];
    run_git(repo_dir, &unbundle, None)?;
    let mut batch = String::with_capacity(refs.len().saturating_mul(96));
    for expected in refs {
        batch.push_str("create ");
        batch.push_str(&expected.name);
        batch.push(' ');
        batch.push_str(&expected.oid);
        batch.push('\n');
    }
    let update_ref = [OsStr::new("update-ref"), OsStr::new("--stdin")];
    run_git(repo_dir, &update_ref, Some(&batch))?;
    Ok(())
}

pub(crate) fn unbundle_and_check_refs(
    repo_dir: &Path,
    bundle_path: &Path,
    git: &GitBundleEntry,
) -> Result<(), BundleError> {
    let abs_bundle = bundle_path.canonicalize()?;
    let object_format = detect_bundle_object_format(&abs_bundle)?;
    let init_args = ["init", "--bare", "--quiet", object_format.as_arg()];
    git_cmd(repo_dir, &init_args, None)?;
    let verify_args = [
        OsStr::new("bundle"),
        OsStr::new("verify"),
        OsStr::new("--quiet"),
        abs_bundle.as_os_str(),
    ];
    git_cmd_os(repo_dir, &verify_args, None)?;
    let list_args = [
        OsStr::new("bundle"),
        OsStr::new("list-heads"),
        abs_bundle.as_os_str(),
    ];
    let raw = git_cmd_os(repo_dir, &list_args, None)?;
    let bundle_refs = parse_bundle_refs(&raw);
    check_bundle_refs(&bundle_refs, &git.refs)?;
    import_bundle_refs_with(repo_dir, &abs_bundle, &git.refs, &mut git_cmd_os)?;
    Ok(())
}
