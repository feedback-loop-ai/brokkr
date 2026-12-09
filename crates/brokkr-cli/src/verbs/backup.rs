//! The verbs that move a whole journal or full recovery bundle across this
//! machine's edge: `backup` takes one consistent snapshot (or full versioned
//! recovery bundle with pinned manifests, retained artifacts, and Git objects),
//! `restore` verifies and places it into a new location, `prune` applies
//! configurable retention with a dry-run inventory, and `restore-drill` runs a
//! repeatable offline restore drill (decisions 0100 and 0141, #431).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use brokkr_store::backup::{
    backup as take, verify_returning_inventory_bytes as verify_legacy_journal, BackupOptions,
    JOURNAL_BACKUP_FORMAT,
};
use clap::ArgGroup;
use serde::Serialize;

use crate::cli_args::JournalArgs;
use crate::{journal_of, now_rfc3339, open_journal, Access, Exit};

pub(crate) mod bundle;
pub(crate) mod collect;
pub(crate) mod drill;
pub(crate) mod git;
pub(crate) mod restore;
pub(crate) mod retention;
pub(crate) mod signature;

use bundle::{
    detect_backup_layout, parse_journal_inventory, recheck_legacy_layout, verification_for,
    BackupLayout, BundleError, VerificationNotice, DEFAULT_MAX_ARTIFACT_BYTES, INVENTORY_FILE,
    RECOVERY_BUNDLE_FORMAT,
};
use collect::{take_bundle_signed, BundleOptions};
use drill::run_restore_drill;
use restore::{
    publish_staged_legacy_journal, restore_bundle, stage_legacy_journal, verify_bundle_offline,
    BundleRestoreOptions,
};
use retention::{prune_backups, RetentionPolicy};
use signature::{refuse_verify_key_on_legacy_layout, SignatureStatus};

/// `brokkr journal backup`: one consistent snapshot of the journal and its
/// versioned inventory, or with `--bundle` / `--artifacts-root` / `--repo` a
/// full `brokkr.recovery-bundle.v1` recovery bundle.
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct BackupArgs {
    /// The directory the snapshot and its inventory are written into; it
    /// must be absent or empty, and nothing in it is overwritten.
    #[arg(long)]
    pub(crate) to: PathBuf,
    #[command(flatten)]
    pub(crate) journal: JournalArgs,
    /// Write a versioned recovery bundle (`bundle.json`, format
    /// `brokkr.recovery-bundle.v1`) capturing pinned manifests, retained
    /// artifacts (when `--artifacts-root` is given), and referenced Git
    /// objects/anchors (when `--repo` is given).
    #[arg(long)]
    pub(crate) bundle: bool,
    /// Artifact root (or run-local directory containing `artifacts/sha256/`)
    /// from which retained referenced artifacts are captured (implies
    /// `--bundle`).
    #[arg(long)]
    pub(crate) artifacts_root: Option<PathBuf>,
    /// Git repository from which cited Git objects and `refs/forge/*` anchors
    /// are bundled read-only without copying working trees or `.git/config`
    /// (implies `--bundle`).
    #[arg(long)]
    pub(crate) repo: Option<PathBuf>,
    /// Maximum bytes per retained artifact included in a recovery bundle
    /// (default 8388608; larger references are recorded as unavailable).
    #[arg(long)]
    pub(crate) max_artifact_bytes: Option<u64>,
    /// Ed25519 private key file (PKCS8 PEM/DER or raw 32-byte seed, mode
    /// 0600) used to write a detached `bundle.json.sig` signature (implies
    /// `--bundle`).
    #[arg(long)]
    pub(crate) sign_key: Option<PathBuf>,
}

/// `brokkr journal restore`: accept a journal backup or recovery bundle into
/// new paths that must not exist yet.
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct RestoreArgs {
    /// The backup directory holding the snapshot and its inventory.
    #[arg(long)]
    pub(crate) from: PathBuf,
    /// The new journal path. It must not exist; a live journal is never a
    /// restore's destination.
    #[arg(long)]
    pub(crate) to: PathBuf,
    /// Optional absent or empty directory to restore pinned run manifests from
    /// a recovery bundle.
    #[arg(long)]
    pub(crate) manifests_to: Option<PathBuf>,
    /// Optional absent or empty directory to restore retained artifacts from a
    /// recovery bundle (laid out under `<dir>/artifacts/sha256/<hex>`).
    #[arg(long)]
    pub(crate) artifacts_to: Option<PathBuf>,
    /// Optional absent or empty directory to restore bundled Git objects and
    /// `refs/forge/*` refs into a new bare repository.
    #[arg(long)]
    pub(crate) repo_to: Option<PathBuf>,
    /// Ed25519 public key or multi-key PEM keyring file used to verify the
    /// detached `bundle.json.sig` signature offline before restoring.
    #[arg(long)]
    pub(crate) verify_key: Option<PathBuf>,
}

/// `brokkr journal prune`: evaluate configurable backup retention over a
/// directory of Brokkr backups, listing what would be removed with
/// `--dry-run` or deleting eligible backup directories otherwise.
#[derive(clap::Args)]
#[group(skip)]
#[command(group(ArgGroup::new("retention_rule").required(true).multiple(true)))]
pub(crate) struct PruneArgs {
    /// Directory containing Brokkr backup directories.
    #[arg(long)]
    pub(crate) dir: PathBuf,
    /// Keep at most the N newest valid backups.
    #[arg(long, group = "retention_rule")]
    pub(crate) keep_last: Option<usize>,
    /// Mark valid backups older than D days for removal.
    #[arg(long, group = "retention_rule")]
    pub(crate) max_age_days: Option<u64>,
    /// Mark oldest valid backups exceeding this cumulative byte budget for
    /// removal.
    #[arg(long, group = "retention_rule")]
    pub(crate) max_total_bytes: Option<u64>,
    /// Print the retention inventory without deleting anything.
    #[arg(long = "dry-run")]
    pub(crate) dry: bool,
}

/// `brokkr journal restore-drill`: execute a repeatable offline restore drill
/// into an isolated directory, verifying runs, manifests, retained artifacts,
/// and bundled Git objects/anchors, and reporting duration, size, and recovery
/// point.
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct RestoreDrillArgs {
    /// The backup or recovery bundle directory to drill offline.
    #[arg(long)]
    pub(crate) from: PathBuf,
    /// Optional absent or empty directory to keep the restored drill outputs;
    /// when omitted, a temporary directory is created and removed on exit.
    #[arg(long)]
    pub(crate) work_dir: Option<PathBuf>,
    /// Ed25519 public key or multi-key PEM keyring file used to verify the
    /// detached `bundle.json.sig` signature offline before accepting the drill.
    #[arg(long)]
    pub(crate) verify_key: Option<PathBuf>,
}

/// `brokkr journal verify-backup`: verify a recovery bundle (or journal-only
/// backup) completely offline without writing to any restore destination.
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct VerifyBackupArgs {
    /// The backup or recovery bundle directory to verify offline.
    #[arg(long)]
    pub(crate) from: PathBuf,
    /// Optional Ed25519 public key or multi-key PEM keyring file used to
    /// authenticate the detached `bundle.json.sig` signature offline.
    #[arg(long)]
    pub(crate) verify_key: Option<PathBuf>,
}

/// The journal backup, restore, retention, restore-drill, and offline
/// verification verbs grouped behind one `Cmd` entry, matching
/// [`super::analytics::CrossRunCmd`].
pub(crate) enum BackupCmd {
    Backup(BackupArgs),
    Restore(RestoreArgs),
    Prune(PruneArgs),
    RestoreDrill(RestoreDrillArgs),
    VerifyBackup(VerifyBackupArgs),
}

/// Dispatch one journal backup-family verb.
pub(crate) fn run(workspace: &Path, command: BackupCmd) -> Result<ExitCode> {
    match command {
        BackupCmd::Backup(args) => backup(workspace, args),
        BackupCmd::Restore(args) => restore(args),
        BackupCmd::Prune(args) => prune(args),
        BackupCmd::RestoreDrill(args) => restore_drill(args),
        BackupCmd::VerifyBackup(args) => verify_backup(args),
    }
}

/// `brokkr journal backup --to <dir>`.
pub(crate) fn backup(workspace: &Path, args: BackupArgs) -> Result<ExitCode> {
    let db = journal_of(workspace, args.journal.realms, args.journal.db)?;
    // The journal is read, never written: a backup must not migrate,
    // repair or otherwise touch the live file it copies.
    let store = open_journal(&db, Access::Read)?;
    let now = now_rfc3339();
    let wants_bundle = args.bundle
        || args.artifacts_root.is_some()
        || args.repo.is_some()
        || args.max_artifact_bytes.is_some()
        || args.sign_key.is_some();
    if wants_bundle {
        let (manifest, signature) = take_bundle_signed(
            &store,
            BundleOptions {
                to: &args.to,
                now: &now,
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root: args.artifacts_root.as_deref(),
                repo: args.repo.as_deref(),
                max_artifact_bytes: args
                    .max_artifact_bytes
                    .unwrap_or(DEFAULT_MAX_ARTIFACT_BYTES),
                sign_key: args.sign_key.as_deref(),
            },
        )?;
        println!("{}", serde_json::to_string_pretty(&manifest)?);
        let sig_note = match signature {
            Some(sig) => format!("; signed ed25519 key {}", sig.key_id),
            None => String::new(),
        };
        eprintln!(
            "backed up recovery bundle {} to {} ({} runs, {} events, {} manifests, {} artifacts, {} git refs){}",
            db.display(),
            args.to.display(),
            manifest.boundary.runs,
            manifest.boundary.events,
            manifest.manifests.len(),
            manifest.artifacts.len(),
            manifest.git.as_ref().map_or(0, |g| g.refs.len()),
            sig_note,
        );
        return Ok(Exit::Completed.into());
    }
    let report = take(
        &store,
        BackupOptions {
            to: &args.to,
            now: &now,
            projection: brokkr_view::VIEW_VERSION,
        },
    )?;
    println!("{}", serde_json::to_string_pretty(&backed_up(&report))?);
    eprintln!(
        "backed up {} to {} ({} runs, {} events)",
        db.display(),
        report.to.display(),
        report.runs,
        report.events
    );
    Ok(Exit::Completed.into())
}

/// `brokkr journal restore --from <dir> --to <journal path>`.
pub(crate) fn restore(args: RestoreArgs) -> Result<ExitCode> {
    restore_with(args, &mut || {})
}

/// [`restore`] with a seam invoked after staging a legacy snapshot and before
/// rechecking the backup layout, so tests bind the recheck call site.
pub(crate) fn restore_with(args: RestoreArgs, after_stage: &mut dyn FnMut()) -> Result<ExitCode> {
    let layout = detect_backup_layout(&args.from)?;
    refuse_verify_key_on_legacy_layout(&args.from, layout, args.verify_key.as_deref())?;
    let is_bundle = layout == BackupLayout::RecoveryBundle
        || args.manifests_to.is_some()
        || args.artifacts_to.is_some()
        || args.repo_to.is_some();
    if is_bundle {
        let report = restore_bundle(BundleRestoreOptions {
            from: &args.from,
            to: &args.to,
            manifests_to: args.manifests_to.as_deref(),
            artifacts_to: args.artifacts_to.as_deref(),
            repo_to: args.repo_to.as_deref(),
            verify_key: args.verify_key.as_deref(),
        })?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        eprintln!(
            "restored recovery bundle {} into {} ({} runs, {} events, {} manifests, {} artifacts, {} git refs); authenticity: {}; nothing was started",
            args.from.display(),
            report.restored,
            report.runs,
            report.events,
            report.manifests_restored,
            report.artifacts_restored,
            report.git_refs_restored,
            report.authenticity_status,
        );
        return Ok(Exit::Completed.into());
    }
    let staged = stage_legacy_journal(&args.from, &args.to)?;
    after_stage();
    recheck_legacy_layout(&args.from)?;
    let report = publish_staged_legacy_journal(staged, &args.to)?;
    println!("{}", serde_json::to_string_pretty(&restored(&report))?);
    eprintln!(
        "restored {} into {} ({} runs, {} events); nothing was started",
        args.from.display(),
        report.to.display(),
        report.runs,
        report.events
    );
    Ok(Exit::Completed.into())
}

/// `brokkr journal prune --dir <backups-root> ...`.
pub(crate) fn prune(args: PruneArgs) -> Result<ExitCode> {
    let now = now_rfc3339();
    let policy = RetentionPolicy {
        keep_last: args.keep_last,
        max_age_days: args.max_age_days,
        max_total_bytes: args.max_total_bytes,
    };
    let report = prune_backups(&args.dir, policy, &now, args.dry)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if args.dry {
        eprintln!(
            "dry-run retention on {}: keep {} ({} bytes), would remove {} ({} bytes), skipped {}",
            args.dir.display(),
            report.kept.len(),
            report.retained_bytes,
            report.remove.len(),
            report.reclaimable_bytes,
            report.skipped.len(),
        );
    } else {
        eprintln!(
            "pruned {}: kept {} ({} bytes), removed {} ({} bytes), skipped {}",
            args.dir.display(),
            report.kept.len(),
            report.retained_bytes,
            report.removed_count,
            report.reclaimable_bytes,
            report.skipped.len(),
        );
    }
    Ok(Exit::Completed.into())
}

/// `brokkr journal restore-drill --from <dir> [--work-dir <dir>] [--verify-key <path>]`.
pub(crate) fn restore_drill(args: RestoreDrillArgs) -> Result<ExitCode> {
    let report = run_restore_drill(
        &args.from,
        args.work_dir.as_deref(),
        args.verify_key.as_deref(),
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    eprintln!(
        "offline restore drill passed for {} in {} ms ({} bytes snapshot, {} runs, {} events, {} manifests, {} artifacts, {} git refs); authenticity: {}; no agents started",
        args.from.display(),
        report.duration_ms,
        report.snapshot_bytes,
        report.recovery_point.runs,
        report.recovery_point.events,
        report.manifests_verified,
        report.artifacts_verified,
        report.git_refs_verified,
        report.authenticity_status,
    );
    Ok(Exit::Completed.into())
}

/// Verify a recovery bundle or legacy journal-only backup offline and build the
/// structured [`VerifiedBackup`] report without writing to any destination.
pub(crate) fn verify_backup_report(
    from: &Path,
    verify_key: Option<&Path>,
) -> Result<VerifiedBackup, BundleError> {
    verify_backup_report_with(from, verify_key, &mut || {})
}

/// [`verify_backup_report`] with a seam invoked immediately after verifying a
/// legacy journal snapshot and before parsing its returned `inventory.json`
/// bytes and rechecking layout, so tests prove `inventory.json` is read once.
pub(crate) fn verify_backup_report_with(
    from: &Path,
    verify_key: Option<&Path>,
    after_verify: &mut dyn FnMut(),
) -> Result<VerifiedBackup, BundleError> {
    let layout = detect_backup_layout(from)?;
    refuse_verify_key_on_legacy_layout(from, layout, verify_key)?;
    let is_bundle = layout == BackupLayout::RecoveryBundle;
    if is_bundle {
        let (manifest, signature) = verify_bundle_offline(from, verify_key)?;
        let (verification, authenticity_status) = verification_for(&signature);
        Ok(VerifiedBackup {
            format: RECOVERY_BUNDLE_FORMAT.to_owned(),
            from: from.display().to_string(),
            runs: manifest.boundary.runs,
            events: manifest.boundary.events,
            manifests_verified: manifest.manifests.len(),
            artifacts_verified: manifest.artifacts.len(),
            git_refs_verified: manifest.git.as_ref().map_or(0, |g| g.refs.len()),
            authenticity_status,
            verification,
        })
    } else {
        let (verified, inv_bytes) = verify_legacy_journal(from)?;
        after_verify();
        let inv = parse_journal_inventory(&inv_bytes, &from.join(INVENTORY_FILE))?;
        recheck_legacy_layout(from)?;
        let (verification, authenticity_status) = verification_for(&SignatureStatus::Unsigned);
        Ok(VerifiedBackup {
            format: inv.format,
            from: from.display().to_string(),
            runs: verified.runs,
            events: verified.events,
            manifests_verified: 0,
            artifacts_verified: 0,
            git_refs_verified: 0,
            authenticity_status,
            verification,
        })
    }
}

/// `brokkr journal verify-backup --from <dir> [--verify-key <path>]`.
pub(crate) fn verify_backup(args: VerifyBackupArgs) -> Result<ExitCode> {
    let report = verify_backup_report(&args.from, args.verify_key.as_deref())?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    eprintln!(
        "verified backup {} ({} runs, {} events, {} manifests, {} artifacts, {} git refs); authenticity: {}",
        args.from.display(),
        report.runs,
        report.events,
        report.manifests_verified,
        report.artifacts_verified,
        report.git_refs_verified,
        report.authenticity_status,
    );
    Ok(Exit::Completed.into())
}

/// `brokkr journal verify-backup`'s document: format, verified counts, and
/// authenticity status.
#[derive(Serialize)]
pub(crate) struct VerifiedBackup {
    pub(crate) format: String,
    pub(crate) from: String,
    pub(crate) runs: u64,
    pub(crate) events: u64,
    pub(crate) manifests_verified: usize,
    pub(crate) artifacts_verified: usize,
    pub(crate) git_refs_verified: usize,
    pub(crate) authenticity_status: String,
    pub(crate) verification: VerificationNotice,
}

/// `brokkr journal backup`'s document: the format written, where, and the
/// boundary the inventory declares.
#[derive(Serialize)]
struct BackedUp {
    format: &'static str,
    to: String,
    snapshot: SnapshotOut,
    boundary: BoundaryOut,
}

#[derive(Serialize)]
struct SnapshotOut {
    bytes: u64,
    sha256: String,
}

#[derive(Serialize)]
struct BoundaryOut {
    runs: u64,
    events: u64,
}

fn backed_up(backup: &brokkr_store::backup::Backup) -> BackedUp {
    BackedUp {
        format: JOURNAL_BACKUP_FORMAT,
        to: backup.to.display().to_string(),
        snapshot: SnapshotOut {
            bytes: backup.bytes,
            sha256: backup.sha256.clone(),
        },
        boundary: BoundaryOut {
            runs: backup.runs,
            events: backup.events,
        },
    }
}

/// `brokkr journal restore`'s document: the journal written and what it holds.
#[derive(Serialize)]
struct Restored {
    restored: String,
    runs: u64,
    events: u64,
}

fn restored(restored: &brokkr_store::backup::Restored) -> Restored {
    Restored {
        restored: restored.to.display().to_string(),
        runs: restored.runs,
        events: restored.events,
    }
}

#[cfg(test)]
mod tests;
