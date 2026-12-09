//! Offline restore drill (decision 0141, #431): restores a backup into a fresh
//! isolated location without consulting any original source directory, verifies
//! completed, parked, and in-flight runs plus pinned manifests, retained
//! artifacts, and bundled Git objects/anchors, and reports measured duration,
//! snapshot size, recovery point, exclusions, and integrity-only notice.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use brokkr_core::fold::{fold, Cursor, Run};
use brokkr_runtime::engine::artifacts::retained;
use brokkr_store::Store;
use serde::Serialize;
use serde_json::Value;
use tempfile::TempDir;

use super::bundle::{
    detect_backup_layout, parse_journal_inventory, prepare_empty_dir, private_tempdir,
    recheck_legacy_layout, verification_for, BackupLayout, BundleBoundary, BundleError,
    BundleExclusion, BundleManifest, GitBundleEntry, UnavailableReference, VerificationNotice,
    INVENTORY_FILE, MANIFEST_MAX_BYTES, RECOVERY_BUNDLE_FORMAT,
};
use super::git::git_cmd;
use super::restore::{
    publish_staged_legacy_journal, restore_bundle_with_manifest, stage_legacy_journal,
    BundleRestoreOptions, RestoredBundleOutcome,
};
use super::signature::{refuse_verify_key_on_legacy_layout, SignatureStatus};

/// Run status folded from the restored journal without starting any agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DrillRunStatus {
    Completed,
    Parked,
    InFlight,
    Stopped,
}

/// Whether a restored run is settled or requires indeterminate recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum RecoveryMode {
    Settled,
    Indeterminate,
}

/// Recovery point summary measured from the restored snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RecoveryPoint {
    pub(crate) taken_at: String,
    pub(crate) runs: u64,
    pub(crate) events: u64,
    pub(crate) completed_runs: usize,
    pub(crate) parked_runs: usize,
    pub(crate) in_flight_runs: usize,
    pub(crate) stopped_runs: usize,
}

/// Per-run verification outcome inside the offline drill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DrillRunCheck {
    pub(crate) run_id: String,
    pub(crate) status: DrillRunStatus,
    pub(crate) seq: u64,
    pub(crate) events: usize,
    pub(crate) chain_head: String,
    pub(crate) effect_in_flight: bool,
    pub(crate) recovery: RecoveryMode,
    pub(crate) manifest_verified: bool,
    pub(crate) anchor_verified: bool,
}

/// Structured offline restore drill report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DrillReport {
    pub(crate) format: String,
    pub(crate) from: String,
    pub(crate) duration_ms: u64,
    pub(crate) snapshot_bytes: u64,
    pub(crate) total_bundle_bytes: u64,
    pub(crate) recovery_point: RecoveryPoint,
    pub(crate) runs: Vec<DrillRunCheck>,
    pub(crate) manifests_verified: usize,
    pub(crate) artifacts_verified: usize,
    pub(crate) git_refs_verified: usize,
    pub(crate) git_anchors_verified: usize,
    pub(crate) unavailable_references: Vec<UnavailableReference>,
    pub(crate) excluded: Vec<BundleExclusion>,
    pub(crate) agents_started: bool,
    pub(crate) authenticity_status: String,
    pub(crate) verification: VerificationNotice,
}

pub(super) struct DrillTarget {
    pub(super) root: PathBuf,
    _owned: Option<TempDir>,
}

impl DrillTarget {
    pub(super) fn open(work_dir: Option<&Path>) -> Result<Self, BundleError> {
        match work_dir {
            Some(dir) => {
                prepare_empty_dir(dir)?;
                Ok(Self {
                    root: dir.to_path_buf(),
                    _owned: None,
                })
            }
            None => {
                let temp = private_tempdir(".brokkr-drill-")?;
                let root = temp.path().to_path_buf();
                Ok(Self {
                    root,
                    _owned: Some(temp),
                })
            }
        }
    }
}

struct RestoredDrillInputs {
    format: String,
    snapshot_bytes: u64,
    total_bundle_bytes: u64,
    boundary: BundleBoundary,
    bundle_manifest: Option<BundleManifest>,
    signature: SignatureStatus,
    excluded: Vec<BundleExclusion>,
    unavailable: Vec<UnavailableReference>,
}

fn verified_bundle_bytes(manifest: &BundleManifest, manifest_json_bytes: u64) -> u64 {
    let mut total = manifest_json_bytes
        .saturating_add(manifest.snapshot.bytes)
        .saturating_add(manifest.journal_inventory.bytes);
    for entry in &manifest.manifests {
        total = total.saturating_add(entry.file.bytes);
    }
    for entry in &manifest.artifacts {
        total = total.saturating_add(entry.bytes);
    }
    if let Some(git) = &manifest.git {
        total = total.saturating_add(git.bytes);
    }
    total
}

fn restore_legacy_for_drill(
    from: &Path,
    restored_db: &Path,
    before_stage: &mut dyn FnMut(),
    after_stage: &mut dyn FnMut(),
) -> Result<RestoredDrillInputs, BundleError> {
    before_stage();
    let staged = stage_legacy_journal(from, restored_db)?;
    after_stage();
    let inv_bytes_len = staged.inventory_bytes.len() as u64;
    let inv = parse_journal_inventory(&staged.inventory_bytes, &from.join(INVENTORY_FILE))?;
    recheck_legacy_layout(from)?;
    let _ = publish_staged_legacy_journal(staged, restored_db)?;
    let mut excluded: Vec<BundleExclusion> = inv
        .excluded
        .iter()
        .copied()
        .map(super::bundle::JournalExcluded::into_bundle_exclusion)
        .collect();
    excluded.push(BundleExclusion::UnrelatedWorkingTrees);
    excluded.sort();
    excluded.dedup();
    Ok(RestoredDrillInputs {
        format: inv.format,
        snapshot_bytes: inv.snapshot.bytes,
        total_bundle_bytes: inv.snapshot.bytes.saturating_add(inv_bytes_len),
        boundary: inv.boundary,
        bundle_manifest: None,
        signature: SignatureStatus::Unsigned,
        excluded,
        unavailable: Vec::new(),
    })
}

/// Execute an offline restore drill from `from` into `work_dir` (or a fresh
/// temporary directory). Never writes to `from` or any live journal.
pub(crate) fn run_restore_drill(
    from: &Path,
    work_dir: Option<&Path>,
    verify_key: Option<&Path>,
) -> Result<DrillReport, BundleError> {
    run_restore_drill_with(from, work_dir, verify_key, &mut || {}, &mut || {})
}

/// [`run_restore_drill`] with seams before and after staging a legacy snapshot
/// so tests prove `inventory.json` is read once from the exact staged copy
/// verified during restore and layout is rechecked before publication.
pub(crate) fn run_restore_drill_with(
    from: &Path,
    work_dir: Option<&Path>,
    verify_key: Option<&Path>,
    before_stage: &mut dyn FnMut(),
    after_stage: &mut dyn FnMut(),
) -> Result<DrillReport, BundleError> {
    let started = Instant::now();
    let layout = detect_backup_layout(from)?;
    refuse_verify_key_on_legacy_layout(from, layout, verify_key)?;
    let target = DrillTarget::open(work_dir)?;
    let is_bundle = layout == BackupLayout::RecoveryBundle;
    let restored_db = target.root.join("journal.db");
    let manifests_dir = target.root.join("manifests");
    let artifacts_dir = target.root.join("run-local");
    let repo_dir = target.root.join("repo.git");

    let inputs = if is_bundle {
        before_stage();
        let RestoredBundleOutcome {
            manifest,
            manifest_bytes,
            signature,
            ..
        } = restore_bundle_with_manifest(
            BundleRestoreOptions {
                from,
                to: &restored_db,
                manifests_to: Some(&manifests_dir),
                artifacts_to: Some(&artifacts_dir),
                repo_to: Some(&repo_dir),
                verify_key,
            },
            after_stage,
        )?;
        let total_bundle_bytes = verified_bundle_bytes(&manifest, manifest_bytes)
            .saturating_add(signature.sidecar_bytes());
        RestoredDrillInputs {
            format: RECOVERY_BUNDLE_FORMAT.to_owned(),
            snapshot_bytes: manifest.snapshot.bytes,
            total_bundle_bytes,
            boundary: manifest.boundary.clone(),
            bundle_manifest: Some(manifest.clone()),
            signature,
            excluded: manifest.excluded,
            unavailable: manifest.unavailable_references,
        }
    } else {
        restore_legacy_for_drill(from, &restored_db, before_stage, after_stage)?
    };
    let RestoredDrillInputs {
        format,
        snapshot_bytes,
        total_bundle_bytes,
        boundary,
        bundle_manifest,
        signature,
        excluded,
        unavailable,
    } = inputs;

    let store = Store::open_read_only(&restored_db)?;
    check_restored_projections(&store)?;

    let (git_refs_verified, anchored_runs, artifacts_verified) =
        verify_restored_extras(&store, &repo_dir, &artifacts_dir, bundle_manifest.as_ref())?;
    let manifests_root = bundle_manifest.as_ref().map(|_| manifests_dir.as_path());
    let (runs, recovery_point, manifests_verified) =
        verify_runs(&store, &boundary, manifests_root, &anchored_runs)?;

    let (verification, authenticity_status) = verification_for(&signature);
    Ok(DrillReport {
        format,
        from: from.display().to_string(),
        duration_ms: started.elapsed().as_millis() as u64,
        snapshot_bytes,
        total_bundle_bytes,
        recovery_point,
        runs,
        manifests_verified,
        artifacts_verified,
        git_refs_verified,
        git_anchors_verified: anchored_runs.len(),
        unavailable_references: unavailable,
        excluded,
        agents_started: false,
        authenticity_status,
        verification,
    })
}

fn verify_restored_extras(
    store: &Store,
    repo_dir: &Path,
    artifacts_dir: &Path,
    bundle_manifest: Option<&BundleManifest>,
) -> Result<(usize, BTreeSet<String>, usize), BundleError> {
    let Some(manifest) = bundle_manifest else {
        return Ok((0, BTreeSet::new(), 0));
    };
    let (git_refs_verified, anchored_runs) = match &manifest.git {
        Some(git) => verify_restored_git(store, repo_dir, git)?,
        None => (0, BTreeSet::new()),
    };
    let artifacts_verified = verify_restored_artifacts(artifacts_dir, manifest)?;
    Ok((git_refs_verified, anchored_runs, artifacts_verified))
}

pub(super) fn check_restored_projections(store: &Store) -> Result<(), BundleError> {
    if let Some(first) = store.summary_disagreements()?.into_iter().next() {
        return Err(BundleError::DrillCheckFailed {
            detail: format!("restored projection disagreement: {first}"),
        });
    }
    Ok(())
}

pub(super) fn verify_runs(
    store: &Store,
    boundary: &BundleBoundary,
    manifests_dir: Option<&Path>,
    anchored_runs: &BTreeSet<String>,
) -> Result<(Vec<DrillRunCheck>, RecoveryPoint, usize), BundleError> {
    let mut checks = Vec::with_capacity(boundary.heads.len());
    let mut counts = (0usize, 0usize, 0usize, 0usize);
    let mut manifests_verified = 0usize;
    for head in &boundary.heads {
        // `store.load` verifies the full hash chain on every row before returning.
        let events = store.load(&head.run_id)?;
        let state = fold(&events).map_err(|err| BundleError::DrillCheckFailed {
            detail: format!("run '{}' fold failed: {err}", head.run_id),
        })?;
        let (status, effect_in_flight, recovery) = classify_run(&state.run);
        match status {
            DrillRunStatus::Completed => counts.0 += 1,
            DrillRunStatus::Parked => counts.1 += 1,
            DrillRunStatus::InFlight => counts.2 += 1,
            DrillRunStatus::Stopped => counts.3 += 1,
        }
        let manifest_verified = match manifests_dir {
            Some(dir) => {
                verify_restored_manifest(store, dir, &head.run_id)?;
                manifests_verified += 1;
                true
            }
            None => false,
        };
        checks.push(DrillRunCheck {
            run_id: head.run_id.clone(),
            status,
            seq: head.seq,
            events: events.len(),
            chain_head: head.chain_head.clone(),
            effect_in_flight,
            recovery,
            manifest_verified,
            anchor_verified: anchored_runs.contains(&head.run_id),
        });
    }
    let recovery_point = RecoveryPoint {
        taken_at: boundary.taken_at.clone(),
        runs: boundary.runs,
        events: boundary.events,
        completed_runs: counts.0,
        parked_runs: counts.1,
        in_flight_runs: counts.2,
        stopped_runs: counts.3,
    };
    Ok((checks, recovery_point, manifests_verified))
}

fn classify_run(run: &Run) -> (DrillRunStatus, bool, RecoveryMode) {
    match run {
        Run::Completed => (DrillRunStatus::Completed, false, RecoveryMode::Settled),
        Run::AwaitingOperator { .. } => (DrillRunStatus::Parked, false, RecoveryMode::Settled),
        Run::Running(cursor) => {
            let effect_in_flight = matches!(cursor, Cursor::EffectInFlight { .. });
            (
                DrillRunStatus::InFlight,
                effect_in_flight,
                RecoveryMode::Indeterminate,
            )
        }
        Run::Stopped => (DrillRunStatus::Stopped, false, RecoveryMode::Settled),
    }
}

pub(super) fn verify_restored_manifest(
    store: &Store,
    dir: &Path,
    run_id: &str,
) -> Result<(), BundleError> {
    let path = dir.join(format!("{run_id}.manifest.json"));
    let bytes = super::bundle::read_bounded_regular(&path, MANIFEST_MAX_BYTES)?;
    let restored_manifest: Value = serde_json::from_slice(&bytes)?;
    let recorded = store.manifest(run_id)?;
    if restored_manifest != recorded {
        return Err(BundleError::ManifestMismatch {
            run_id: run_id.to_owned(),
        });
    }
    Ok(())
}

pub(super) fn verify_restored_artifacts(
    run_local: &Path,
    manifest: &BundleManifest,
) -> Result<usize, BundleError> {
    for entry in &manifest.artifacts {
        // `retained()` verifies exact SHA-256 against `entry.sha256` and returns
        // `Unread::Corrupt` on any mismatch, so only byte length needs checking here.
        let bytes = retained(run_local, &entry.sha256).map_err(|err| {
            BundleError::ArtifactVerificationFailed {
                sha256: entry.sha256.clone(),
                detail: err.to_string(),
            }
        })?;
        if bytes.len() as u64 != entry.bytes {
            return Err(BundleError::ArtifactVerificationFailed {
                sha256: entry.sha256.clone(),
                detail: "restored bytes disagree with bundle entry".into(),
            });
        }
    }
    Ok(manifest.artifacts.len())
}

pub(super) fn verify_restored_git(
    store: &Store,
    repo_dir: &Path,
    git: &GitBundleEntry,
) -> Result<(usize, BTreeSet<String>), BundleError> {
    let mut anchored = BTreeSet::new();
    for entry in &git.refs {
        let obj = format!("{}^{{object}}", entry.oid);
        git_cmd(repo_dir, &["cat-file", "-e", &obj], None)?;
        if let Some(run_id) = entry.name.strip_prefix("refs/forge/") {
            if !run_id.contains('/') {
                // `verify_anchor` returns `Ok` only when the anchor verifies as `"anchored"`.
                let _ = brokkr_runtime::verify_anchor(store, repo_dir, run_id).map_err(|err| {
                    BundleError::AnchorVerificationFailed {
                        run_id: run_id.to_owned(),
                        detail: err.to_string(),
                    }
                })?;
                anchored.insert(run_id.to_owned());
            }
        }
    }
    Ok((git.refs.len(), anchored))
}
