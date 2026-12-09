//! Recovery bundle collection (decision 0141, #431): takes a consistent SQLite
//! snapshot via `brokkr_store::backup`, then derives pinned manifests,
//! retained referenced artifacts, and referenced Git objects/anchors from that
//! exact snapshot without modifying any live source.

mod seal;
pub(super) use seal::publish_seal_files;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use brokkr_core::canonical::{sha256_bytes, ZERO_HASH};
use brokkr_core::keep_refs::cited_shas;
use brokkr_store::backup::{backup as snapshot_journal, parent_of, BackupOptions};
use brokkr_store::Store;
use zeroize::Zeroizing;

use super::bundle::{
    cited_artifact_digests, open_regular_file_with_stat, prepare_empty_dir, private_tempdir_in,
    publish_noclobber, publish_noclobber_dir_at, read_bounded_into, read_bounded_regular,
    read_journal_inventory, sync_dir_file, sync_directory, validate_run_id, write_synced_file,
    ArtifactEntry, BundleBoundary, BundleError, BundleExclusion, BundleHead, BundleManifest,
    FileEntry, GitBundleEntry, GitRefEntry, ManifestEntry, ManifestVerificationNotice,
    ReferenceKind, RetentionScope, UnavailableReason, UnavailableReference, ARTIFACTS_DIR,
    ARTIFACT_DIGESTS_DIR, BUNDLE_MANIFEST_FILE, BUNDLE_STAGE_PREFIX, GIT_BUNDLE_FILE,
    GIT_BUNDLE_MAX_BYTES, GIT_DIR, INVENTORY_FILE, MANIFESTS_DIR, MANIFEST_MAX_BYTES,
    RECOVERY_BUNDLE_FORMAT, SNAPSHOT_FILE,
};
use super::git::{
    detect_repo_object_format, git_cmd, git_cmd_os, pin_boundary_anchor, resolve_git_common_dir,
    resolve_git_common_objects_dir, PinnedAnchor,
};
use super::signature::{
    BundleSignature, SignatureError, SigningKey, SigningKeyGuard, BUNDLE_SIGNATURE_FILE,
};

/// Parameters for creating a versioned recovery bundle.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BundleOptions<'a> {
    pub(crate) to: &'a Path,
    pub(crate) now: &'a str,
    pub(crate) projection: u32,
    pub(crate) artifacts_root: Option<&'a Path>,
    pub(crate) repo: Option<&'a Path>,
    pub(crate) max_artifact_bytes: u64,
    pub(crate) sign_key: Option<&'a Path>,
}

/// Take a full recovery bundle into `options.to`, publishing `bundle.json` last,
/// and returning the optional detached signature when `--sign-key` was provided.
pub(crate) fn take_bundle_signed(
    store: &Store,
    options: BundleOptions<'_>,
) -> Result<(BundleManifest, Option<BundleSignature>), BundleError> {
    take_bundle_signed_with(store, options, &mut |_, _| Ok(()))
}

/// Take a full recovery bundle into `options.to`, publishing `bundle.json` last.
#[cfg(test)]
pub(crate) fn take_bundle(
    store: &Store,
    options: BundleOptions<'_>,
) -> Result<BundleManifest, BundleError> {
    Ok(take_bundle_signed(store, options)?.0)
}

/// [`take_bundle`] with a pre-publish hook run before each noclobber link so
/// interruption tests can inject failures before `bundle.json` lands
/// (decision 0071 ruling 2 & ruling 9).
#[cfg(test)]
pub(crate) fn take_bundle_with(
    store: &Store,
    options: BundleOptions<'_>,
    before_publish: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<BundleManifest, BundleError> {
    Ok(take_bundle_signed_with(store, options, before_publish)?.0)
}

/// [`take_bundle_signed`] with a pre-publish hook run before each noclobber
/// link (a no-op in production) so interruption tests can inject failures
/// before `bundle.json` lands (decision 0071 ruling 2 & ruling 9).
pub(crate) fn take_bundle_signed_with(
    store: &Store,
    options: BundleOptions<'_>,
    before_publish: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(BundleManifest, Option<BundleSignature>), BundleError> {
    // Validate and load the signing key upfront so bad/world-readable keys fail
    // closed without creating or touching the backup destination directory.
    let signer = options.sign_key.map(SigningKey::load).transpose()?;
    prepare_empty_dir(options.to)?;
    let stage = private_tempdir_in(options.to, BUNDLE_STAGE_PREFIX)?;
    let stage_journal = stage.path().join("journal");
    let snap_opts = BackupOptions {
        to: &stage_journal,
        now: options.now,
        projection: options.projection,
    };
    let snap = snapshot_journal(store, snap_opts)?;
    let (journal_inv, inv_bytes) = read_journal_inventory(&stage_journal)?;
    let snapshot_store = Store::open_read_only(&stage_journal.join(SNAPSHOT_FILE))?;
    let mut unavailable = Vec::new();
    let manifests = collect_manifests(
        &snapshot_store,
        &journal_inv.boundary,
        stage.path(),
        options.to,
    )?;
    let citations = scan_citations(&snapshot_store, &journal_inv.boundary)?;
    drop(snapshot_store);
    let artifacts = collect_artifacts(
        options.artifacts_root,
        options.max_artifact_bytes,
        &citations.artifacts,
        stage.path(),
        signer.as_ref().map(SigningKey::guard),
        &mut unavailable,
    )?;
    let git = collect_git(
        options.repo,
        &journal_inv.boundary,
        &citations,
        stage.path(),
        &mut unavailable,
    )?;
    unavailable.sort();
    let manifest = BundleManifest {
        format: RECOVERY_BUNDLE_FORMAT.into(),
        engine: journal_inv.engine,
        journal_inventory_format: journal_inv.format,
        schemas: journal_inv.schemas,
        boundary: journal_inv.boundary,
        snapshot: FileEntry {
            path: SNAPSHOT_FILE.into(),
            bytes: snap.bytes,
            sha256: snap.sha256,
        },
        journal_inventory: FileEntry {
            path: INVENTORY_FILE.into(),
            bytes: inv_bytes.len() as u64,
            sha256: sha256_bytes(&inv_bytes),
        },
        manifests,
        artifacts,
        git,
        retention_scope: RetentionScope {
            max_artifact_bytes: options.max_artifact_bytes,
            artifacts_included: options.artifacts_root.is_some(),
            git_included: options.repo.is_some(),
        },
        unavailable_references: unavailable,
        excluded: declared_exclusions(options.artifacts_root.is_some(), options.repo.is_some()),
        verification: ManifestVerificationNotice::integrity_only(),
    };
    let signature = publish_bundle_signed(
        stage.path(),
        options.to,
        &manifest,
        signer.as_ref(),
        before_publish,
    )?;
    Ok((manifest, signature))
}

struct Citations {
    artifacts: BTreeMap<String, BTreeSet<String>>,
    git: BTreeMap<String, BTreeSet<String>>,
    histories: BTreeMap<String, BTreeMap<u64, String>>,
}

/// Extract all cited retained-artifact digests, Git object SHAs, and per-run
/// `(seq -> event_hash)` history from the exact snapshot database.
fn scan_citations(store: &Store, boundary: &BundleBoundary) -> Result<Citations, BundleError> {
    let mut artifacts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut git: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut histories: BTreeMap<String, BTreeMap<u64, String>> = BTreeMap::new();
    for head in &boundary.heads {
        let events = store.load(&head.run_id)?;
        let mut history = BTreeMap::new();
        history.insert(0, ZERO_HASH.to_owned());
        for event in &events {
            history.insert(event.seq, event.event_hash.clone());
        }
        histories.insert(head.run_id.clone(), history);
        for digest in cited_artifact_digests(&events) {
            artifacts
                .entry(digest)
                .or_default()
                .insert(head.run_id.clone());
        }
        let shas = cited_shas(&events);
        if !shas.is_empty() {
            git.insert(head.run_id.clone(), shas);
        }
    }
    Ok(Citations {
        artifacts,
        git,
        histories,
    })
}

/// Export each run's pinned manifest from the snapshot into `stage/manifests/`,
/// enforcing [`MANIFEST_MAX_BYTES`] on write so backup never emits a manifest
/// that restore or retention would refuse to read.
fn collect_manifests(
    store: &Store,
    boundary: &BundleBoundary,
    stage: &Path,
    to: &Path,
) -> Result<Vec<ManifestEntry>, BundleError> {
    let dir = stage.join(MANIFESTS_DIR);
    if !boundary.heads.is_empty() {
        std::fs::create_dir_all(&dir)?;
    }
    let mut entries = Vec::with_capacity(boundary.heads.len());
    for head in &boundary.heads {
        validate_run_id(&head.run_id)?;
        let value = store.manifest(&head.run_id)?;
        let bytes = serde_json::to_vec_pretty(&value)?;
        let filename = format!("{}.manifest.json", head.run_id);
        if bytes.len() as u64 > MANIFEST_MAX_BYTES {
            return Err(BundleError::FileTooLarge {
                path: to.join(MANIFESTS_DIR).join(&filename),
                bound: MANIFEST_MAX_BYTES,
            });
        }
        let target = dir.join(&filename);
        write_synced_file(&target, &bytes)?;
        entries.push(ManifestEntry {
            run_id: head.run_id.clone(),
            file: FileEntry {
                path: format!("{MANIFESTS_DIR}/{filename}"),
                bytes: bytes.len() as u64,
                sha256: sha256_bytes(&bytes),
            },
        });
    }
    Ok(entries)
}

/// Resolve where content-addressed artifacts live under `root`: either
/// `<root>/sha256` directly or `<root>/artifacts/sha256` under a run-local dir.
fn resolve_digests_dir(root: &Path) -> Option<PathBuf> {
    let direct = root.join(ARTIFACT_DIGESTS_DIR);
    if std::fs::symlink_metadata(&direct).is_ok_and(|m| m.file_type().is_dir()) {
        return Some(direct);
    }
    let nested = root.join(ARTIFACTS_DIR).join(ARTIFACT_DIGESTS_DIR);
    if std::fs::symlink_metadata(&nested).is_ok_and(|m| m.file_type().is_dir()) {
        return Some(nested);
    }
    None
}

/// Capture cited retained artifacts within `max_artifact_bytes`, recording
/// missing or out-of-scope digests as unavailable and failing closed on
/// corrupted source files.
fn collect_artifacts(
    artifacts_root: Option<&Path>,
    max_artifact_bytes: u64,
    cited: &BTreeMap<String, BTreeSet<String>>,
    stage: &Path,
    sign_key_guard: Option<&SigningKeyGuard>,
    unavailable: &mut Vec<UnavailableReference>,
) -> Result<Vec<ArtifactEntry>, BundleError> {
    let Some(root) = artifacts_root else {
        record_unavailable_artifacts(
            cited,
            UnavailableReason::ArtifactRootNotProvided,
            unavailable,
        );
        return Ok(Vec::new());
    };
    let Some(digests_dir) = resolve_digests_dir(root) else {
        record_unavailable_artifacts(cited, UnavailableReason::MissingInArtifactRoot, unavailable);
        return Ok(Vec::new());
    };
    let out_dir = stage.join(ARTIFACTS_DIR).join(ARTIFACT_DIGESTS_DIR);
    let mut entries = Vec::new();
    for (sha, runs) in cited {
        let src = digests_dir.join(sha);
        match read_artifact_candidate(&src, sha, max_artifact_bytes, sign_key_guard)? {
            ArtifactCandidate::Captured(bytes) => {
                std::fs::create_dir_all(&out_dir)?;
                write_synced_file(&out_dir.join(sha), &bytes)?;
                entries.push(ArtifactEntry {
                    sha256: sha.clone(),
                    path: format!("{ARTIFACTS_DIR}/{ARTIFACT_DIGESTS_DIR}/{sha}"),
                    bytes: bytes.len() as u64,
                    referenced_by: runs.iter().cloned().collect(),
                });
            }
            ArtifactCandidate::Unavailable(reason) => {
                push_unavailable_runs(ReferenceKind::Artifact, runs, sha, reason, unavailable);
            }
        }
    }
    Ok(entries)
}

enum ArtifactCandidate {
    Captured(Zeroizing<Vec<u8>>),
    Unavailable(UnavailableReason),
}

/// Read candidate artifact bytes into a [`Zeroizing`] buffer after checking
/// `(dev, ino)` against `--sign-key`, so any separate-inode copy of signing key
/// material is wiped on drop if the subsequent digest guard refuses it.
pub(super) fn read_artifact_bytes(
    src: &Path,
    max_bytes: u64,
    sign_key_guard: Option<&SigningKeyGuard>,
) -> Result<Zeroizing<Vec<u8>>, BundleError> {
    let (file, stat) = open_regular_file_with_stat(src)?;
    if sign_key_guard.is_some_and(|guard| guard.matches_identity(stat.identity)) {
        return Err(SignatureError::SigningKeyInBundlePayload {
            path: src.to_path_buf(),
        }
        .into());
    }
    let mut bytes = Zeroizing::new(Vec::new());
    read_bounded_into(src, file, max_bytes, &mut bytes)?;
    Ok(bytes)
}

fn read_artifact_candidate(
    src: &Path,
    expected_sha: &str,
    max_bytes: u64,
    sign_key_guard: Option<&SigningKeyGuard>,
) -> Result<ArtifactCandidate, BundleError> {
    match read_artifact_bytes(src, max_bytes, sign_key_guard) {
        Ok(bytes) => {
            let found = sha256_bytes(&bytes);
            if sign_key_guard.is_some_and(|guard| guard.matches_digest(&found)) {
                return Err(SignatureError::SigningKeyInBundlePayload {
                    path: src.to_path_buf(),
                }
                .into());
            }
            if found != expected_sha {
                return Err(BundleError::CorruptSourceArtifact {
                    sha256: expected_sha.to_owned(),
                    detail: format!("digest mismatch: found {found}"),
                });
            }
            Ok(ArtifactCandidate::Captured(bytes))
        }
        Err(BundleError::MissingBundleEntry(_)) => Ok(ArtifactCandidate::Unavailable(
            UnavailableReason::MissingInArtifactRoot,
        )),
        Err(BundleError::FileTooLarge { .. }) => Ok(ArtifactCandidate::Unavailable(
            UnavailableReason::ExceedsRetentionScope,
        )),
        Err(err @ BundleError::Signature(_)) => Err(err),
        Err(err) => Err(BundleError::CorruptSourceArtifact {
            sha256: expected_sha.to_owned(),
            detail: err.to_string(),
        }),
    }
}

fn push_unavailable_runs(
    kind: ReferenceKind,
    runs: &BTreeSet<String>,
    reference: &str,
    reason: UnavailableReason,
    unavailable: &mut Vec<UnavailableReference>,
) {
    for run_id in runs {
        unavailable.push(UnavailableReference {
            kind,
            run_id: run_id.clone(),
            reference: reference.to_owned(),
            reason,
        });
    }
}

fn record_unavailable_artifacts(
    cited: &BTreeMap<String, BTreeSet<String>>,
    reason: UnavailableReason,
    unavailable: &mut Vec<UnavailableReference>,
) {
    for (sha, runs) in cited {
        push_unavailable_runs(ReferenceKind::Artifact, runs, sha, reason, unavailable);
    }
}

/// Capture referenced Git objects and `refs/forge/*` anchors into a
/// self-contained Git bundle without mutating the source repository.
fn collect_git(
    repo: Option<&Path>,
    boundary: &BundleBoundary,
    citations: &Citations,
    stage: &Path,
    unavailable: &mut Vec<UnavailableReference>,
) -> Result<Option<GitBundleEntry>, BundleError> {
    let Some(repo) = repo else {
        for (run_id, shas) in &citations.git {
            for sha in shas {
                unavailable.push(UnavailableReference {
                    kind: ReferenceKind::GitObject,
                    run_id: run_id.clone(),
                    reference: sha.clone(),
                    reason: UnavailableReason::GitRepoNotProvided,
                });
            }
        }
        return Ok(None);
    };
    let mut refs = existing_forge_refs(repo, boundary, &citations.histories, unavailable)?;
    resolve_cited_git_objects(repo, &citations.git, &mut refs, unavailable);
    if refs.is_empty() {
        return Ok(None);
    }
    let bundle = build_verified_git_bundle(repo, stage, &refs)?;
    Ok(Some(bundle))
}

struct ForgeRefScan<'a> {
    heads: BTreeMap<&'a str, &'a BundleHead>,
    histories: &'a BTreeMap<String, BTreeMap<u64, String>>,
    seen_anchors: BTreeSet<String>,
    refs: BTreeMap<String, String>,
}

/// Read existing `refs/forge/<run_id>` anchors (pinned to each run's exact
/// snapshot boundary seq and chain head) and `refs/forge/keep/<run_id>/<sha>`
/// keep-refs belonging to runs in `boundary` from `repo` (read-only).
fn existing_forge_refs(
    repo: &Path,
    boundary: &BundleBoundary,
    histories: &BTreeMap<String, BTreeMap<u64, String>>,
    unavailable: &mut Vec<UnavailableReference>,
) -> Result<BTreeMap<String, String>, BundleError> {
    let mut scan = ForgeRefScan {
        heads: boundary
            .heads
            .iter()
            .map(|h| (h.run_id.as_str(), h))
            .collect(),
        histories,
        seen_anchors: BTreeSet::new(),
        refs: BTreeMap::new(),
    };
    let fmt_args = [
        "for-each-ref",
        "--format=%(refname) %(objecttype) %(objectname)",
        "refs/forge/",
    ];
    let out = git_cmd(repo, &fmt_args, None)?;
    for (name, obj_type, oid) in out.lines().filter_map(parse_forge_ref_line) {
        collect_one_forge_ref(repo, name, obj_type, oid, &mut scan, unavailable)?;
    }
    let common_dir = resolve_git_common_dir(repo)?;
    let loose_forge_dir = common_dir.join("refs").join("forge");
    for head in &boundary.heads {
        if !scan.seen_anchors.contains(&head.run_id) {
            match std::fs::symlink_metadata(loose_forge_dir.join(&head.run_id)) {
                Ok(meta) if !meta.file_type().is_dir() => {
                    return Err(BundleError::AnchorVerificationFailed {
                        run_id: head.run_id.clone(),
                        detail: "broken or unreadable loose anchor ref".into(),
                    });
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
            unavailable.push(UnavailableReference {
                kind: ReferenceKind::GitObject,
                run_id: head.run_id.clone(),
                reference: format!("refs/forge/{}", head.run_id),
                reason: UnavailableReason::MissingInRepository,
            });
        }
    }
    Ok(scan.refs)
}

pub(crate) fn parse_forge_ref_line(line: &str) -> Option<(&str, &str, &str)> {
    let (name, rest) = line.split_once(' ')?;
    let (obj_type, oid) = rest.split_once(' ')?;
    Some((name, obj_type, oid))
}

fn collect_one_forge_ref(
    repo: &Path,
    name: &str,
    obj_type: &str,
    oid: &str,
    scan: &mut ForgeRefScan<'_>,
    unavailable: &mut Vec<UnavailableReference>,
) -> Result<(), BundleError> {
    if let Some(rest) = name.strip_prefix("refs/forge/keep/") {
        if let Some((run_id, _)) = rest.split_once('/') {
            if scan.heads.contains_key(run_id) {
                scan.refs.insert(name.to_owned(), oid.to_owned());
            }
        }
        return Ok(());
    }
    // `git for-each-ref refs/forge/` only returns refs under `refs/forge/`.
    let run_id = name
        .strip_prefix("refs/forge/")
        .expect("for-each-ref refs/forge/ prefix");
    if run_id.contains('/') {
        return Ok(());
    }
    let Some(head) = scan.heads.get(run_id) else {
        return Ok(());
    };
    scan.seen_anchors.insert(head.run_id.clone());
    if obj_type != "commit" {
        return Err(BundleError::AnchorVerificationFailed {
            run_id: head.run_id.clone(),
            detail: format!("anchor ref resolves to '{obj_type}' instead of 'commit'"),
        });
    }
    let empty_history = BTreeMap::new();
    let history = scan.histories.get(run_id).unwrap_or(&empty_history);
    match pin_boundary_anchor(repo, oid, head, history)? {
        PinnedAnchor::Pinned(pinned_oid) => {
            scan.refs.insert(name.to_owned(), pinned_oid);
        }
        PinnedAnchor::BehindBoundary => {
            unavailable.push(UnavailableReference {
                kind: ReferenceKind::GitObject,
                run_id: head.run_id.clone(),
                reference: name.to_owned(),
                reason: UnavailableReason::BehindSnapshotBoundary,
            });
        }
        PinnedAnchor::AheadOfBoundary => {
            unavailable.push(UnavailableReference {
                kind: ReferenceKind::GitObject,
                run_id: head.run_id.clone(),
                reference: name.to_owned(),
                reason: UnavailableReason::AheadOfSnapshotBoundary,
            });
        }
    }
    Ok(())
}

/// Resolve each cited Git SHA in `repo`; add a keep-ref for commits/tags that
/// exist, and record missing objects in `unavailable`.
fn resolve_cited_git_objects(
    repo: &Path,
    cited: &BTreeMap<String, BTreeSet<String>>,
    refs: &mut BTreeMap<String, String>,
    unavailable: &mut Vec<UnavailableReference>,
) {
    for (run_id, shas) in cited {
        for sha in shas {
            match git_cmd(repo, &["cat-file", "-t", sha], None) {
                Ok(kind) if matches!(kind.trim(), "commit" | "tag") => {
                    let refname = format!("refs/forge/keep/{run_id}/{sha}");
                    refs.entry(refname).or_insert_with(|| sha.clone());
                }
                Ok(_) | Err(_) => {
                    unavailable.push(UnavailableReference {
                        kind: ReferenceKind::GitObject,
                        run_id: run_id.clone(),
                        reference: sha.clone(),
                        reason: UnavailableReason::MissingInRepository,
                    });
                }
            }
        }
    }
}

/// Build a self-contained Git bundle via a temporary bare staging repo using
/// `objects/info/alternates` (read-only on `repo`) and verify it in a fresh
/// alternate-free bare repository.
fn build_verified_git_bundle(
    repo: &Path,
    stage: &Path,
    refs: &BTreeMap<String, String>,
) -> Result<GitBundleEntry, BundleError> {
    let source_objects = resolve_git_common_objects_dir(repo)?;
    let object_format = detect_repo_object_format(repo)?;
    let work_bare = stage.join("git-work");
    std::fs::create_dir_all(&work_bare)?;
    let init_args = ["init", "--bare", "--quiet", object_format.as_arg()];
    git_cmd(&work_bare, &init_args, None)?;
    let alternates = work_bare.join("objects/info/alternates");
    let mut alt_bytes = source_objects.as_os_str().as_bytes().to_vec();
    alt_bytes.push(b'\n');
    std::fs::write(&alternates, alt_bytes)?;
    let mut batch = String::new();
    for (name, oid) in refs {
        batch.push_str(&format!("create {name} {oid}\n"));
    }
    git_cmd(&work_bare, &["update-ref", "--stdin"], Some(&batch))?;
    let out_dir = stage.join(GIT_DIR);
    std::fs::create_dir_all(&out_dir)?;
    let bundle_path = out_dir.join(GIT_BUNDLE_FILE);
    let create_args = [
        OsStr::new("bundle"),
        OsStr::new("create"),
        OsStr::new("--quiet"),
        bundle_path.as_os_str(),
        OsStr::new("--all"),
    ];
    git_cmd_os(&work_bare, &create_args, None)?;
    let verify_bare = stage.join("git-verify");
    std::fs::create_dir_all(&verify_bare)?;
    git_cmd(&verify_bare, &init_args, None)?;
    let verify_args = [
        OsStr::new("bundle"),
        OsStr::new("verify"),
        OsStr::new("--quiet"),
        bundle_path.as_os_str(),
    ];
    git_cmd_os(&verify_bare, &verify_args, None)?;
    let bytes = read_bounded_regular(&bundle_path, GIT_BUNDLE_MAX_BYTES)?;
    let git_refs = refs
        .iter()
        .map(|(name, oid)| GitRefEntry {
            name: name.clone(),
            oid: oid.clone(),
        })
        .collect();
    Ok(GitBundleEntry {
        path: format!("{GIT_DIR}/{GIT_BUNDLE_FILE}"),
        bytes: bytes.len() as u64,
        sha256: sha256_bytes(&bytes),
        refs: git_refs,
    })
}

fn declared_exclusions(artifacts_included: bool, git_included: bool) -> Vec<BundleExclusion> {
    let mut excluded = vec![
        BundleExclusion::Credentials,
        BundleExclusion::RawHarnessTranscripts,
        BundleExclusion::UnrelatedWorkingTrees,
    ];
    if !artifacts_included {
        excluded.push(BundleExclusion::ArtifactsOutsideTheJournal);
    }
    if !git_included {
        excluded.push(BundleExclusion::GitObjectsAndAnchors);
    }
    excluded.sort();
    excluded
}

fn stage_seal_files(
    stage: &Path,
    to: &Path,
    manifest: &BundleManifest,
    signer: Option<&SigningKey>,
) -> Result<(PathBuf, Option<BundleSignature>, Option<PathBuf>), BundleError> {
    let manifest_bytes = serde_json::to_vec_pretty(manifest)?;
    if manifest_bytes.len() as u64 > MANIFEST_MAX_BYTES {
        return Err(BundleError::FileTooLarge {
            path: to.join(BUNDLE_MANIFEST_FILE),
            bound: MANIFEST_MAX_BYTES,
        });
    }
    let staged_manifest = stage.join(format!("{BUNDLE_MANIFEST_FILE}.tmp"));
    write_synced_file(&staged_manifest, &manifest_bytes)?;
    let (signature, staged_sig) = match signer {
        Some(key) => {
            let sig = key.sign_manifest(&manifest_bytes);
            let sig_bytes = sig.to_canonical_bytes()?;
            // `BundleSignature` has fixed schema/algorithm/hex/base64 lengths (~340 bytes),
            // well within `SIGNATURE_SIDECAR_MAX_BYTES` (bound by
            // `signed_sidecar_fits_within_sidecar_byte_bound`).
            let path = stage.join(format!("{BUNDLE_SIGNATURE_FILE}.tmp"));
            write_synced_file(&path, &sig_bytes)?;
            (Some(sig), Some(path))
        }
        None => (None, None),
    };
    Ok((staged_manifest, signature, staged_sig))
}

/// Serialize `bundle.json` (enforcing its size bound first), optionally stage
/// `bundle.json.sig`, publish all payload files into `to`, and publish
/// `bundle.json` LAST.
pub(super) fn publish_bundle_signed(
    stage: &Path,
    to: &Path,
    manifest: &BundleManifest,
    signer: Option<&SigningKey>,
    publish: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<Option<BundleSignature>, BundleError> {
    let (staged_manifest, signature, staged_sig) = stage_seal_files(stage, to, manifest, signer)?;
    let manifest_paths: Vec<&str> = manifest
        .manifests
        .iter()
        .map(|m| m.file.path.as_str())
        .collect();
    // Create `manifests/` before publishing `journal.db`/`inventory.json` so
    // even a zero-run interrupted bundle leaves a recovery-bundle marker on
    // disk and never falls back to the legacy journal-only reader.
    let manifests_dir = to.join(MANIFESTS_DIR);
    std::fs::create_dir_all(&manifests_dir)?;
    sync_directory(&manifests_dir)?;
    publish_subdir_entries(stage, to, &manifest_paths, publish)?;
    let artifact_paths: Vec<&str> = manifest.artifacts.iter().map(|a| a.path.as_str()).collect();
    publish_subdir_entries(stage, to, &artifact_paths, publish)?;
    if let Some(git) = &manifest.git {
        publish_subdir_entries(stage, to, &[git.path.as_str()], publish)?;
    }
    let stage_journal = stage.join("journal");
    let (snap_src, snap_dst) = (stage_journal.join(SNAPSHOT_FILE), to.join(SNAPSHOT_FILE));
    publish_one(&snap_src, &snap_dst, to, publish)?;
    let (inv_src, inv_dst) = (stage_journal.join(INVENTORY_FILE), to.join(INVENTORY_FILE));
    publish_one(&inv_src, &inv_dst, to, publish)?;
    sync_directory(to)?;
    publish_seal_files(
        &staged_manifest,
        staged_sig.as_deref(),
        to,
        &mut |src_dir, src_name, src_path, dir_fd, name| {
            publish(src_path, &to.join(name))?;
            publish_noclobber_dir_at(src_dir, src_name, dir_fd, name)
        },
        &mut sync_dir_file,
    )?;
    Ok(signature)
}

fn publish_subdir_entries(
    stage: &Path,
    to: &Path,
    rel_paths: &[&str],
    before_publish: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), BundleError> {
    let mut dirs_to_sync = BTreeSet::new();
    for rel in rel_paths {
        let src = stage.join(rel);
        let dst = to.join(rel);
        let parent = parent_of(&dst);
        std::fs::create_dir_all(parent)?;
        dirs_to_sync.insert(parent.to_path_buf());
        publish_one(&src, &dst, to, before_publish)?;
    }
    for dir in dirs_to_sync {
        sync_directory(&dir)?;
    }
    Ok(())
}

fn map_publish_err(err: std::io::Error, to_root: &Path) -> BundleError {
    if err.kind() == std::io::ErrorKind::AlreadyExists {
        BundleError::DestinationNotEmpty(to_root.to_path_buf())
    } else {
        BundleError::Io(err)
    }
}

fn publish_one(
    src: &Path,
    dst: &Path,
    to_root: &Path,
    before_publish: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), BundleError> {
    before_publish(src, dst)
        .and_then(|()| publish_noclobber(src, dst))
        .map_err(|err| map_publish_err(err, to_root))
}
