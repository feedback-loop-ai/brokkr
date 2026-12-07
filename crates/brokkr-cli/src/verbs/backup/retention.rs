//! Configurable backup retention and dry-run inventory (decision 0141, #431).
//!
//! Scans a directory containing Brokkr backups (`brokkr.recovery-bundle.v1` or
//! `brokkr.journal-backup.v1`/`v2`), evaluates `keep_last`, `max_age_days`, and
//! `max_total_bytes`, and produces a deterministic inventory of kept, removable,
//! and skipped entries. Unmanaged files, symlinks, and incomplete backups are
//! always skipped and reported rather than deleted.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde::Serialize;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use brokkr_store::backup::verify as verify_journal;

use super::bundle::{
    detect_backup_layout, dir_regular_bytes, read_journal_inventory, BackupLayout, BundleError,
    INVENTORY_FILE, SNAPSHOT_FILE,
};
use super::restore::verify_bundle_for_retention;

/// Retention limits evaluated newest-first over valid backups in a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetentionPolicy {
    pub(crate) keep_last: Option<usize>,
    pub(crate) max_age_days: Option<u64>,
    pub(crate) max_total_bytes: Option<u64>,
}

impl RetentionPolicy {
    pub(crate) fn is_empty(&self) -> bool {
        self.keep_last.is_none() && self.max_age_days.is_none() && self.max_total_bytes.is_none()
    }
}

/// Why a valid backup is selected for removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) enum RemovalReason {
    #[serde(rename = "exceeds-keep-last")]
    KeepLast,
    #[serde(rename = "exceeds-max-age")]
    MaxAge,
    #[serde(rename = "exceeds-max-total-bytes")]
    MaxTotalBytes,
}

/// Why an entry in the backup root directory was left untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum SkippedReason {
    NotDirectory,
    Symlink,
    NotABackup,
    IncompleteBackup,
    UnreadableTimestamp,
}

/// One valid backup retained under the policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct BackupCandidate {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) format: String,
    pub(crate) taken_at: String,
    pub(crate) bytes: u64,
}

/// One valid backup selected for removal, with every rule that selected it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PlannedRemoval {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) format: String,
    pub(crate) taken_at: String,
    pub(crate) bytes: u64,
    pub(crate) reasons: Vec<RemovalReason>,
}

/// One entry in the backup root directory skipped by retention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SkippedEntry {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) reason: SkippedReason,
    pub(crate) detail: String,
}

/// The dry-run or applied retention inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PruneReport {
    pub(crate) dir: String,
    pub(crate) dry_run: bool,
    pub(crate) evaluated_at: String,
    pub(crate) kept: Vec<BackupCandidate>,
    pub(crate) remove: Vec<PlannedRemoval>,
    pub(crate) skipped: Vec<SkippedEntry>,
    pub(crate) retained_bytes: u64,
    pub(crate) reclaimable_bytes: u64,
    pub(crate) removed_count: usize,
}

struct ScannedBackup {
    raw_name: OsString,
    name: String,
    path: PathBuf,
    format: String,
    taken_at: String,
    timestamp: OffsetDateTime,
    bytes: u64,
}

struct ClassifiedBackups {
    kept: Vec<BackupCandidate>,
    remove: Vec<PlannedRemoval>,
    removal_paths: Vec<PathBuf>,
    retained_bytes: u64,
    reclaimable_bytes: u64,
}

/// Evaluate `policy` against `dir` at `now`, optionally deleting planned
/// removals when `dry_run` is `false`.
pub(crate) fn prune_backups(
    dir: &Path,
    policy: RetentionPolicy,
    now: &str,
    dry_run: bool,
) -> Result<PruneReport, BundleError> {
    if policy.is_empty() {
        return Err(BundleError::EmptyRetentionPolicy);
    }
    let evaluated_at = parse_timestamp(now)?;
    let (mut backups, skipped) = scan_backup_root(dir)?;
    backups.sort_by(|a, b| {
        b.timestamp
            .cmp(&a.timestamp)
            .then_with(|| b.raw_name.cmp(&a.raw_name))
    });
    let classified = classify_backups(backups, policy, evaluated_at);
    let mut removed_count = 0usize;
    if !dry_run {
        for target in &classified.removal_paths {
            removed_count += usize::from(remove_backup_dir(target)?);
        }
    }
    Ok(PruneReport {
        dir: dir.display().to_string(),
        dry_run,
        evaluated_at: now.to_owned(),
        kept: classified.kept,
        remove: classified.remove,
        skipped,
        retained_bytes: classified.retained_bytes,
        reclaimable_bytes: classified.reclaimable_bytes,
        removed_count,
    })
}

/// Remove a backup directory only when `symlink_metadata` confirms it is a
/// real directory (`FileType::is_dir` is always `false` for symlinks).
pub(super) fn remove_backup_dir(target: &Path) -> Result<bool, BundleError> {
    if std::fs::symlink_metadata(target)?.file_type().is_dir() {
        std::fs::remove_dir_all(target)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn parse_timestamp(raw: &str) -> Result<OffsetDateTime, BundleError> {
    OffsetDateTime::parse(raw, &Rfc3339).map_err(|err| BundleError::InvalidTimestamp {
        value: raw.to_owned(),
        detail: err.to_string(),
    })
}

fn scan_backup_root(dir: &Path) -> Result<(Vec<ScannedBackup>, Vec<SkippedEntry>), BundleError> {
    let mut children: Vec<PathBuf> = std::fs::read_dir(dir)?
        .map(|entry| Ok(entry?.path()))
        .collect::<Result<_, std::io::Error>>()?;
    children.sort();
    let mut backups = Vec::new();
    let mut skipped = Vec::new();
    for path in children {
        let raw_name = path
            .file_name()
            .map(OsStr::to_os_string)
            .unwrap_or_default();
        match inspect_child(&path, &raw_name)? {
            ChildOutcome::Backup(found) => backups.push(found),
            ChildOutcome::Skipped(entry) => skipped.push(entry),
        }
    }
    Ok((backups, skipped))
}

enum ChildOutcome {
    Backup(ScannedBackup),
    Skipped(SkippedEntry),
}

fn inspect_child(path: &Path, raw_name: &OsStr) -> Result<ChildOutcome, BundleError> {
    let name = raw_name.to_string_lossy().into_owned();
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(ChildOutcome::Skipped(skip(
            &name,
            path,
            SkippedReason::Symlink,
            "symlinks are never followed or deleted by retention",
        )));
    }
    if !meta.file_type().is_dir() {
        return Ok(ChildOutcome::Skipped(skip(
            &name,
            path,
            SkippedReason::NotDirectory,
            "not a backup directory",
        )));
    }
    let header = match validate_candidate_backup(path) {
        CandidateStatus::Valid(header) => header,
        CandidateStatus::Skip(reason, detail) => {
            return Ok(ChildOutcome::Skipped(skip(&name, path, reason, &detail)));
        }
    };
    let timestamp = match parse_timestamp(&header.taken_at) {
        Ok(ts) => ts,
        Err(err) => {
            return Ok(ChildOutcome::Skipped(skip(
                &name,
                path,
                SkippedReason::UnreadableTimestamp,
                &err.to_string(),
            )));
        }
    };
    let bytes = dir_regular_bytes(path)?;
    Ok(ChildOutcome::Backup(ScannedBackup {
        raw_name: raw_name.to_os_string(),
        name,
        path: path.to_path_buf(),
        format: header.format,
        taken_at: header.taken_at,
        timestamp,
        bytes,
    }))
}

struct ValidHeader {
    format: String,
    taken_at: String,
}

enum CandidateStatus {
    Valid(ValidHeader),
    Skip(SkippedReason, String),
}

fn validate_candidate_backup(path: &Path) -> CandidateStatus {
    let layout = match detect_backup_layout(path) {
        Ok(layout) => layout,
        Err(err) => return CandidateStatus::Skip(SkippedReason::IncompleteBackup, err.to_string()),
    };
    match layout {
        BackupLayout::RecoveryBundle => match validate_complete_bundle(path) {
            Ok(header) => CandidateStatus::Valid(header),
            Err(err) => CandidateStatus::Skip(SkippedReason::IncompleteBackup, err.to_string()),
        },
        BackupLayout::JournalOnly => validate_journal_only_candidate(path),
    }
}

fn validate_journal_only_candidate(path: &Path) -> CandidateStatus {
    let has_inventory = std::fs::symlink_metadata(path.join(INVENTORY_FILE)).is_ok();
    if !has_inventory {
        let has_snapshot = std::fs::symlink_metadata(path.join(SNAPSHOT_FILE)).is_ok();
        return if has_snapshot {
            CandidateStatus::Skip(
                SkippedReason::IncompleteBackup,
                "contains journal.db without inventory.json or bundle.json".into(),
            )
        } else {
            CandidateStatus::Skip(
                SkippedReason::NotABackup,
                "directory holds neither bundle.json nor inventory.json".into(),
            )
        };
    }
    match validate_complete_journal(path) {
        Ok(header) => CandidateStatus::Valid(header),
        Err(err) => CandidateStatus::Skip(SkippedReason::IncompleteBackup, err.to_string()),
    }
}

fn validate_complete_journal(path: &Path) -> Result<ValidHeader, BundleError> {
    verify_journal(path)?;
    let (inv, _) = read_journal_inventory(path)?;
    Ok(ValidHeader {
        format: inv.format,
        taken_at: inv.boundary.taken_at,
    })
}

fn validate_complete_bundle(path: &Path) -> Result<ValidHeader, BundleError> {
    let bundle = verify_bundle_for_retention(path)?;
    Ok(ValidHeader {
        format: bundle.format,
        taken_at: bundle.boundary.taken_at,
    })
}

fn skip(name: &str, path: &Path, reason: SkippedReason, detail: &str) -> SkippedEntry {
    SkippedEntry {
        name: name.to_owned(),
        path: path.display().to_string(),
        reason,
        detail: detail.to_owned(),
    }
}

fn classify_backups(
    backups: Vec<ScannedBackup>,
    policy: RetentionPolicy,
    now: OffsetDateTime,
) -> ClassifiedBackups {
    let mut kept = Vec::new();
    let mut remove = Vec::new();
    let mut removal_paths = Vec::new();
    let mut retained_bytes = 0u64;
    let mut reclaimable_bytes = 0u64;
    for (idx, item) in backups.into_iter().enumerate() {
        let reasons = removal_reasons(&item, idx, policy, now, retained_bytes);
        if reasons.is_empty() {
            retained_bytes = retained_bytes.saturating_add(item.bytes);
            kept.push(BackupCandidate {
                name: item.name,
                path: item.path.display().to_string(),
                format: item.format,
                taken_at: item.taken_at,
                bytes: item.bytes,
            });
        } else {
            reclaimable_bytes = reclaimable_bytes.saturating_add(item.bytes);
            let display_path = item.path.display().to_string();
            removal_paths.push(item.path);
            remove.push(PlannedRemoval {
                name: item.name,
                path: display_path,
                format: item.format,
                taken_at: item.taken_at,
                bytes: item.bytes,
                reasons,
            });
        }
    }
    ClassifiedBackups {
        kept,
        remove,
        removal_paths,
        retained_bytes,
        reclaimable_bytes,
    }
}

fn max_age_cutoff(now: OffsetDateTime, days: u64) -> Option<OffsetDateTime> {
    let seconds = days.checked_mul(86_400)?;
    let seconds_i64 = i64::try_from(seconds).ok()?;
    now.checked_sub(Duration::seconds(seconds_i64))
}

fn removal_reasons(
    item: &ScannedBackup,
    newest_rank: usize,
    policy: RetentionPolicy,
    now: OffsetDateTime,
    retained_bytes_so_far: u64,
) -> Vec<RemovalReason> {
    let mut reasons = Vec::new();
    if let Some(keep) = policy.keep_last {
        if newest_rank >= keep {
            reasons.push(RemovalReason::KeepLast);
        }
    }
    if let Some(days) = policy.max_age_days {
        if let Some(cutoff) = max_age_cutoff(now, days) {
            if item.timestamp < cutoff {
                reasons.push(RemovalReason::MaxAge);
            }
        }
    }
    if let Some(max_bytes) = policy.max_total_bytes {
        if retained_bytes_so_far.saturating_add(item.bytes) > max_bytes {
            reasons.push(RemovalReason::MaxTotalBytes);
        }
    }
    reasons
}
