//! Versioned recovery bundle format (`brokkr.recovery-bundle.v1`) and shared
//! fail-closed filesystem and Git plumbing helpers (decision 0141, #431).
//!
//! A recovery bundle layers pinned manifests, retained referenced artifacts,
//! and referenced Git objects/anchors onto decision 0100's consistent SQLite
//! journal snapshot (`journal.db` + `inventory.json`). `bundle.json` is always
//! published LAST through a noclobber hard link after every payload file is
//! fsynced, so an interrupted or truncated backup never reads as complete.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use brokkr_core::canonical::is_sha256_hex;

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::backup::BackupError;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The recovery bundle inventory format this build writes and reads.
pub(crate) const RECOVERY_BUNDLE_FORMAT: &str = "brokkr.recovery-bundle.v1";
/// The bundle manifest file published LAST to seal completeness.
pub(crate) const BUNDLE_MANIFEST_FILE: &str = "bundle.json";
/// Decision 0100's journal snapshot inventory inside the backup directory.
pub(crate) const INVENTORY_FILE: &str = "inventory.json";
/// Decision 0100's consistent SQLite journal snapshot file.
pub(crate) const SNAPSHOT_FILE: &str = "journal.db";
/// Subdirectory holding one pinned manifest JSON per run in the boundary.
pub(crate) const MANIFESTS_DIR: &str = "manifests";
/// Subdirectory holding retained content-addressed artifacts (`artifacts/sha256/<hex>`).
pub(crate) const ARTIFACTS_DIR: &str = "artifacts";
/// Digest leaf directory under [`ARTIFACTS_DIR`].
pub(crate) const ARTIFACT_DIGESTS_DIR: &str = "sha256";
/// Subdirectory holding the self-contained Git bundle of referenced objects.
pub(crate) const GIT_DIR: &str = "git";
/// Self-contained Git bundle filename under [`GIT_DIR`].
pub(crate) const GIT_BUNDLE_FILE: &str = "objects.bundle";
/// Prefix used for temporary staging directories inside a recovery bundle destination.
pub(crate) const BUNDLE_STAGE_PREFIX: &str = ".brokkr-bundle-stage-";
/// Maximum bytes written or read for `bundle.json` or one pinned run manifest (16 MiB).
/// `inventory.json` uses `brokkr_store::backup::INVENTORY_MAX_BYTES` directly.
pub(crate) const MANIFEST_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Default retention scope cap per retained artifact (8 MiB, matching runtime).
pub(crate) const DEFAULT_MAX_ARTIFACT_BYTES: u64 = 8 * 1024 * 1024;
/// Upper bound when hashing a Git bundle into memory (512 MiB).
pub(crate) const GIT_BUNDLE_MAX_BYTES: u64 = 512 * 1024 * 1024;

/// A single file tracked in the bundle inventory with its exact byte length
/// and lowercase hex SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileEntry {
    pub(crate) path: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
}

/// One run's pinned manifest exported from the snapshot's `runs` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestEntry {
    pub(crate) run_id: String,
    pub(crate) file: FileEntry,
}

/// One retained content-addressed artifact captured within retention scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArtifactEntry {
    pub(crate) sha256: String,
    pub(crate) path: String,
    pub(crate) bytes: u64,
    pub(crate) referenced_by: Vec<String>,
}

/// One Git ref captured inside `git/objects.bundle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GitRefEntry {
    pub(crate) name: String,
    pub(crate) oid: String,
}

/// The bundled Git object closure and the exact `refs/forge/*` refs it carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GitBundleEntry {
    pub(crate) path: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
    pub(crate) refs: Vec<GitRefEntry>,
}

/// What kind of external reference a run's journal cited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ReferenceKind {
    Artifact,
    GitObject,
}

/// Why a cited external reference was not bundled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum UnavailableReason {
    ArtifactRootNotProvided,
    MissingInArtifactRoot,
    ExceedsRetentionScope,
    GitRepoNotProvided,
    MissingInRepository,
    BehindSnapshotBoundary,
    AheadOfSnapshotBoundary,
}

/// One external reference cited by the snapshot that could not be bundled.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnavailableReference {
    pub(crate) kind: ReferenceKind,
    pub(crate) run_id: String,
    pub(crate) reference: String,
    pub(crate) reason: UnavailableReason,
}

/// Closed vocabulary of classes explicitly excluded from a recovery bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum BundleExclusion {
    Credentials,
    RawHarnessTranscripts,
    UnrelatedWorkingTrees,
    GitObjectsAndAnchors,
    ArtifactsOutsideTheJournal,
}

/// Retention scope declared when the bundle was captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetentionScope {
    pub(crate) max_artifact_bytes: u64,
    pub(crate) artifacts_included: bool,
    pub(crate) git_included: bool,
}

/// Explicit distinction between integrity verification and authenticated provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum VerificationKind {
    IntegrityOnly,
}

/// Structured statement carried in bundle manifests and drill reports so no
/// reader mistakes checksum/chain integrity for signed cryptographic provenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VerificationNotice {
    pub(crate) kind: VerificationKind,
    pub(crate) integrity_verified: bool,
    pub(crate) authenticated_provenance: bool,
    pub(crate) note: String,
}

impl VerificationNotice {
    pub(crate) fn integrity_only() -> Self {
        Self {
            kind: VerificationKind::IntegrityOnly,
            integrity_verified: true,
            authenticated_provenance: false,
            note: "Integrity verification only: SHA-256 digests, SQLite integrity_check, \
                   journal hash chains, pinned manifests, retained artifacts, and bundled Git \
                   objects are verified for internal consistency. This format does not provide \
                   cryptographically authenticated provenance against an adversary who can \
                   rewrite the bundle and its inventory together."
                .into(),
        }
    }
}

/// One run's head inside the snapshot boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BundleHead {
    pub(crate) run_id: String,
    pub(crate) seq: u64,
    pub(crate) chain_head: String,
}

/// The snapshot instant declared by the bundle, copied from `inventory.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BundleBoundary {
    pub(crate) taken_at: String,
    pub(crate) runs: u64,
    pub(crate) events: u64,
    pub(crate) heads: Vec<BundleHead>,
}

/// Schema versions carried from the underlying journal snapshot inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JournalSchemas {
    pub(crate) database: u32,
    pub(crate) queue: u32,
    pub(crate) projection: u32,
    #[serde(default)]
    pub(crate) orders: Option<u32>,
}

/// The top-level `bundle.json` manifest written LAST to seal a recovery bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BundleManifest {
    pub(crate) format: String,
    pub(crate) engine: String,
    pub(crate) journal_inventory_format: String,
    pub(crate) schemas: JournalSchemas,
    pub(crate) boundary: BundleBoundary,
    pub(crate) snapshot: FileEntry,
    pub(crate) journal_inventory: FileEntry,
    pub(crate) manifests: Vec<ManifestEntry>,
    pub(crate) artifacts: Vec<ArtifactEntry>,
    pub(crate) git: Option<GitBundleEntry>,
    pub(crate) retention_scope: RetentionScope,
    pub(crate) unavailable_references: Vec<UnavailableReference>,
    pub(crate) excluded: Vec<BundleExclusion>,
    pub(crate) verification: VerificationNotice,
}

/// Typed reader for decision 0100's `inventory.json` (both v1 and v2).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JournalInventory {
    pub(crate) format: String,
    pub(crate) engine: String,
    pub(crate) schemas: JournalSchemas,
    pub(crate) snapshot: JournalSnapshot,
    pub(crate) boundary: BundleBoundary,
    pub(crate) excluded: Vec<JournalExcluded>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JournalSnapshot {
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum JournalExcluded {
    GitObjectsAndAnchors,
    ArtifactsOutsideTheJournal,
    HarnessTranscripts,
    Credentials,
}

impl JournalExcluded {
    pub(crate) fn into_bundle_exclusion(self) -> BundleExclusion {
        match self {
            Self::GitObjectsAndAnchors => BundleExclusion::GitObjectsAndAnchors,
            Self::ArtifactsOutsideTheJournal => BundleExclusion::ArtifactsOutsideTheJournal,
            Self::HarnessTranscripts => BundleExclusion::RawHarnessTranscripts,
            Self::Credentials => BundleExclusion::Credentials,
        }
    }
}

/// Typed errors for recovery bundle backup, restore, retention, and drill.
#[derive(Debug, Error)]
pub(crate) enum BundleError {
    #[error("refused: '{0}' already holds files and is not empty; nothing was written")]
    DestinationNotEmpty(PathBuf),
    #[error("refused: '{0}' exists and is not a directory; nothing was written")]
    DestinationNotDirectory(PathBuf),
    #[error(
        "the recovery bundle at '{0}' has no {BUNDLE_MANIFEST_FILE}: an interrupted bundle \
         backup is incomplete because {BUNDLE_MANIFEST_FILE} is written last"
    )]
    MissingBundleManifest(PathBuf),
    #[error(
        "refused: '{dir}' contains recovery-bundle entry '{entry}' without \
         {BUNDLE_MANIFEST_FILE}; this may be an interrupted recovery bundle or an unrelated \
         entry — remove it if this is a journal-only backup, or retake the recovery bundle"
    )]
    PartialBundleLayout { dir: PathBuf, entry: String },
    #[error(
        "refused: '{dir}' acquired {BUNDLE_MANIFEST_FILE} while reading it as a journal-only \
         backup; rerun the command so it reads the complete recovery bundle"
    )]
    BundleManifestAppeared { dir: PathBuf },
    #[error("cannot read '{path}': {source}")]
    UnreadableFile {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("refused: '{0}' is a symbolic link")]
    SymlinkNotAllowed(PathBuf),
    #[error("refused: '{0}' is not a directory")]
    NotDirectory(PathBuf),
    #[error("refused: '{0}' is not a regular file")]
    NotRegularFile(PathBuf),
    #[error("refused: '{path}' exceeds the {bound}-byte bound")]
    FileTooLarge { path: PathBuf, bound: u64 },
    #[error(
        "the recovery bundle's {BUNDLE_MANIFEST_FILE} is not valid JSON for this format: {source}"
    )]
    InvalidBundleManifest { source: serde_json::Error },
    #[error(
        "the recovery bundle format is '{found}'; this build reads '{RECOVERY_BUNDLE_FORMAT}'"
    )]
    UnknownBundleFormat { found: String },
    #[error("the journal inventory at '{path}' is invalid: {detail}")]
    InvalidJournalInventory { path: PathBuf, detail: String },
    #[error("refused: bundle entry path '{path}' is not a safe relative path")]
    UnsafeRelativePath { path: String },
    #[error("refused: run id '{0}' cannot name a bundle file")]
    UnsafeRunId(String),
    #[error("bundle entry '{0}' is missing")]
    MissingBundleEntry(PathBuf),
    #[error("bundle entry '{path}' is {found} bytes; manifest says {expected}")]
    EntrySizeMismatch {
        path: String,
        found: u64,
        expected: u64,
    },
    #[error("bundle entry '{path}' sha256 is {found}; manifest says {expected}")]
    EntryChecksumMismatch {
        path: String,
        found: String,
        expected: String,
    },
    #[error("bundle inventory disagrees with {INVENTORY_FILE}: {detail}")]
    InventoryDisagreement { detail: String },
    #[error("source artifact '{sha256}' is invalid or corrupt: {detail}")]
    CorruptSourceArtifact { sha256: String, detail: String },
    #[error("pinned manifest for run '{run_id}' disagrees with the restored journal")]
    ManifestMismatch { run_id: String },
    #[error("git {verb} failed: {detail}")]
    Git { verb: &'static str, detail: String },
    #[error(
        "restored git ref '{name}' does not match expected oid '{expected}' (found {found:?})"
    )]
    GitRefMismatch {
        name: String,
        expected: String,
        found: Option<String>,
    },
    #[error(
        "git bundle contains unlisted ref '{name}' ({oid}) absent from {BUNDLE_MANIFEST_FILE}"
    )]
    UnlistedGitRef { name: String, oid: String },
    #[error("anchor verification failed for run '{run_id}': {detail}")]
    AnchorVerificationFailed { run_id: String, detail: String },
    #[error("restored artifact '{sha256}' failed verification: {detail}")]
    ArtifactVerificationFailed { sha256: String, detail: String },
    #[error(
        "snapshot run '{run_id}' cites artifact '{sha256}' that is missing from both          bundle artifacts and unavailable_references"
    )]
    UndeclaredCitedArtifact { run_id: String, sha256: String },
    #[error(
        "refused: restore destinations {first_flag} ('{first}') and {second_flag} ('{second}')          alias or overlap; nothing was written"
    )]
    AliasedRestoreDestination {
        first_flag: &'static str,
        first: PathBuf,
        second_flag: &'static str,
        second: PathBuf,
    },
    #[error(
        "refused: restore destination '{destination}' is case-insensitive and entries '{first}' and '{second}' would collide; nothing was written"
    )]
    CaseCollision {
        destination: PathBuf,
        first: String,
        second: String,
    },
    #[error("retention policy must specify at least one of --keep-last, --max-age-days, or --max-total-bytes")]
    EmptyRetentionPolicy,
    #[error("invalid timestamp '{value}': {detail}")]
    InvalidTimestamp { value: String, detail: String },
    #[error("drill check failed: {detail}")]
    DrillCheckFailed { detail: String },
    #[error(transparent)]
    Backup(#[from] BackupError),
    #[error(transparent)]
    Store(#[from] brokkr_store::StoreError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

mod fs;
pub(crate) use fs::*;

/// Whether a backup directory is a complete recovery bundle or a legacy
/// journal-only backup. Partial or interrupted bundle layouts are refused
/// before selecting a reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackupLayout {
    RecoveryBundle,
    JournalOnly,
}

/// Classify `from` fail-closed: a present `bundle.json` selects the recovery
/// bundle reader; absent `bundle.json` with any partial bundle directory or
/// staging entry refuses with [`BundleError::PartialBundleLayout`] rather than
/// falling back to the legacy journal-only reader.
pub(crate) fn detect_backup_layout(from: &Path) -> Result<BackupLayout, BundleError> {
    match std::fs::symlink_metadata(from.join(BUNDLE_MANIFEST_FILE)) {
        Ok(_) => return Ok(BackupLayout::RecoveryBundle),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    if let Some(entry) = has_partial_bundle_entries(from)? {
        return Err(BundleError::PartialBundleLayout {
            dir: from.to_path_buf(),
            entry,
        });
    }
    Ok(BackupLayout::JournalOnly)
}

/// Re-confirm after validating `inventory.json` that `from` still holds neither
/// `bundle.json` nor any recovery-bundle layout entry, closing the TOCTOU window
/// on the legacy journal-only restore and drill branches.
pub(crate) fn recheck_legacy_layout(from: &Path) -> Result<(), BundleError> {
    match detect_backup_layout(from)? {
        BackupLayout::JournalOnly => Ok(()),
        BackupLayout::RecoveryBundle => Err(BundleError::BundleManifestAppeared {
            dir: from.to_path_buf(),
        }),
    }
}

/// Return the first recovery-bundle layout entry found directly under `from`
/// when `bundle.json` is absent, in deterministic sorted order.
fn has_partial_bundle_entries(from: &Path) -> Result<Option<String>, BundleError> {
    let entries = match std::fs::read_dir(from) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let mut matched = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if is_bundle_layout_entry(&name) {
            matched.push(name.to_string_lossy().into_owned());
        }
    }
    matched.sort();
    Ok(matched.into_iter().next())
}

fn is_bundle_layout_entry(name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    bytes == MANIFESTS_DIR.as_bytes()
        || bytes == ARTIFACTS_DIR.as_bytes()
        || bytes == GIT_DIR.as_bytes()
        || bytes.starts_with(BUNDLE_STAGE_PREFIX.as_bytes())
        || bytes.starts_with(BUNDLE_MANIFEST_FILE.as_bytes())
}

/// Extract lowercase 64-hex `response_sha256` citations from checkpoints.
pub(crate) fn cited_artifact_digests(events: &[EventEnvelope]) -> BTreeSet<String> {
    let mut digests = BTreeSet::new();
    for event in events {
        if event.event_type != EventType::EffectCheckpointed {
            continue;
        }
        let sha = event
            .payload
            .get("checkpoint")
            .and_then(|cp| cp.get("response_sha256"))
            .and_then(|v| v.as_str());
        if let Some(sha) = sha {
            if is_sha256_hex(sha) {
                digests.insert(sha.to_owned());
            }
        }
    }
    digests
}
