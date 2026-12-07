//! Restore destination conflict, SQLite sidecar, Unicode normalization-probe,
//! and atomic journal publication helpers (decision 0141, #431).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

pub(crate) use brokkr_store::backup::parent_of;
use brokkr_store::backup::{file_identity, remove_if_same_file, BackupError};
use icu_normalizer::ComposingNormalizer;
use tempfile::Builder;

use super::BundleRestoreOptions;
use crate::verbs::backup::bundle::{
    check_absent_or_empty_dir, publish_noclobber, BundleError, BundleManifest,
};

/// SQLite sidecar suffixes beside a journal path that restore refuses to occupy
/// or overlap with any other output destination.
const SQLITE_SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut name = base.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn check_absent_path(path: &Path) -> Result<(), BundleError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Err(BackupError::RestoreDestinationExists(path.to_path_buf()).into()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

/// Refuse if any SQLite sidecar (`-journal`, `-wal`, `-shm`) occupies `to`.
pub(crate) fn refuse_occupied_sidecars(to: &Path) -> Result<(), BundleError> {
    for suffix in SQLITE_SIDECARS {
        check_absent_path(&sidecar_path(to, suffix))?;
    }
    Ok(())
}

/// Refuse if `to` itself or any SQLite sidecar beside it already exists.
pub(crate) fn refuse_occupied_journal(to: &Path) -> Result<(), BundleError> {
    check_absent_path(to)?;
    refuse_occupied_sidecars(to)
}

/// Publish `staged` at `to` without clobbering, mapping `AlreadyExists` to
/// [`BackupError::RestoreDestinationExists`].
pub(crate) fn publish_restored_journal(staged: &Path, to: &Path) -> Result<(), BundleError> {
    publish_noclobber(staged, to).map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            BundleError::Backup(BackupError::RestoreDestinationExists(to.to_path_buf()))
        } else {
            BundleError::Io(err)
        }
    })
}

/// Re-check destination sidecar absence, publish `staged` at `to` without
/// clobbering, sync `parent_of(to)`, and re-check sidecar absence after sync;
/// remove `to` only if its `(dev, ino)` still matches the published inode when
/// syncing fails or a sidecar appeared concurrently, so retries do not hit
/// `RestoreDestinationExists`, no stale sidecar can attach, and a concurrent
/// writer's atomic replacement is never unlinked.
pub(crate) fn publish_and_sync_journal(
    staged: &Path,
    to: &Path,
    sync: &mut dyn FnMut(&Path) -> Result<(), BundleError>,
) -> Result<(), BundleError> {
    refuse_occupied_sidecars(to)?;
    let published_id = file_identity(staged)?;
    publish_restored_journal(staged, to)?;
    if let Err(err) = sync(parent_of(to)).and_then(|()| refuse_occupied_sidecars(to)) {
        remove_if_same_file(to, published_id);
        return Err(err);
    }
    Ok(())
}

/// Check every destination is unoccupied and distinct before verifying or
/// writing any file.
pub(crate) fn check_destinations(options: &BundleRestoreOptions<'_>) -> Result<(), BundleError> {
    refuse_occupied_journal(options.to)?;
    if let Some(dir) = options.manifests_to {
        check_absent_or_empty_dir(dir)?;
    }
    if let Some(dir) = options.artifacts_to {
        check_absent_or_empty_dir(dir)?;
    }
    if let Some(dir) = options.repo_to {
        check_absent_or_empty_dir(dir)?;
    }
    check_distinct_destinations_with(options, &mut probe_normalization_insensitive)
}

struct ResolvedTarget<'a> {
    flag: &'static str,
    raw: &'a Path,
    resolved: PathBuf,
    case_key: Vec<Vec<u8>>,
    nfc_key: Vec<Vec<u8>>,
}

impl<'a> ResolvedTarget<'a> {
    fn new(flag: &'static str, raw: &'a Path, path_to_resolve: &Path) -> Result<Self, BundleError> {
        let resolved = resolve_destination_path(path_to_resolve)?;
        let case_key = fold_path_key(&resolved, false);
        let nfc_key = fold_path_key(&resolved, true);
        Ok(Self {
            flag,
            raw,
            resolved,
            case_key,
            nfc_key,
        })
    }
}

/// Check that no pair of restore destinations (including SQLite sidecars of
/// `--to`) aliases or overlaps, using `probe` to test whether an existing
/// parent directory is Unicode normalization-insensitive when two destinations
/// differ only by NFC vs NFD encoding.
pub(crate) fn check_distinct_destinations_with(
    options: &BundleRestoreOptions<'_>,
    probe: &mut dyn FnMut(&Path) -> bool,
) -> Result<(), BundleError> {
    let mut journal_targets = vec![ResolvedTarget::new("--to", options.to, options.to)?];
    for suffix in SQLITE_SIDECARS {
        let sc = sidecar_path(options.to, suffix);
        journal_targets.push(ResolvedTarget::new("--to", options.to, &sc)?);
    }
    let mut dir_targets = Vec::new();
    for (flag, opt) in [
        ("--manifests-to", options.manifests_to),
        ("--artifacts-to", options.artifacts_to),
        ("--repo-to", options.repo_to),
    ] {
        if let Some(path) = opt {
            let target = ResolvedTarget::new(flag, path, path)?;
            for jtarget in &journal_targets {
                check_pair_distinct(jtarget, &target, probe)?;
            }
            dir_targets.push(target);
        }
    }
    for i in 0..dir_targets.len() {
        for j in (i + 1)..dir_targets.len() {
            check_pair_distinct(&dir_targets[i], &dir_targets[j], probe)?;
        }
    }
    Ok(())
}

fn check_pair_distinct(
    a: &ResolvedTarget<'_>,
    b: &ResolvedTarget<'_>,
    probe: &mut dyn FnMut(&Path) -> bool,
) -> Result<(), BundleError> {
    let aliases = keys_overlap(&a.case_key, &b.case_key)
        || (keys_overlap(&a.nfc_key, &b.nfc_key) && probe_resolved_parent(&a.resolved, probe));
    if aliases {
        return Err(BundleError::AliasedRestoreDestination {
            first_flag: a.flag,
            first: a.raw.to_path_buf(),
            second_flag: b.flag,
            second: b.raw.to_path_buf(),
        });
    }
    Ok(())
}

fn existing_ancestor_dir(path: &Path) -> Option<&Path> {
    path.ancestors()
        .skip(1)
        .find(|dir| std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_dir()))
}

pub(crate) fn probe_resolved_parent(resolved: &Path, probe: &mut dyn FnMut(&Path) -> bool) -> bool {
    match existing_ancestor_dir(resolved) {
        Some(dir) => probe(dir),
        None => true,
    }
}

/// Probe whether `dir` treats two sibling filenames differing only by
/// `needle` vs `alias` as the same directory entry. Fails closed (`true`)
/// if a temporary probe file cannot be created inside `dir`.
fn probe_alias_insensitive(
    dir: &Path,
    prefix: &str,
    suffix: &str,
    needle: &str,
    alias: &str,
) -> bool {
    let Ok(probe) = Builder::new()
        .prefix(prefix)
        .suffix(suffix)
        .tempfile_in(dir)
    else {
        return true;
    };
    let name = probe
        .path()
        .file_name()
        .and_then(OsStr::to_str)
        .expect("tempfile_in with valid UTF-8 prefix and suffix");
    std::fs::symlink_metadata(dir.join(name.replace(needle, alias))).is_ok()
}

/// Probe whether `dir` treats Unicode NFC (`nfc-\u{00e9}`) and NFD
/// (`nfc-e\u{0301}`) sibling filenames as the same entry (such as macOS APFS)
/// or distinct entries (such as Linux `ext4`/`tmpfs`). Fails closed (`true`)
/// if a temporary probe file cannot be created inside `dir`.
pub(crate) fn probe_normalization_insensitive(dir: &Path) -> bool {
    probe_alias_insensitive(
        dir,
        ".brokkr-nfc-probe-",
        "-nfc-\u{00e9}",
        "nfc-\u{00e9}",
        "nfc-e\u{0301}",
    )
}

/// Probe whether `dir` treats ASCII-case-differing sibling filenames (`-A` vs
/// `-a`) as the same entry (such as default macOS APFS) or distinct entries
/// (such as Linux `ext4`/`tmpfs`). Fails closed (`true`) if a temporary probe
/// file cannot be created inside `dir`.
pub(crate) fn probe_case_insensitive(dir: &Path) -> bool {
    probe_alias_insensitive(dir, ".brokkr-case-probe-", "-A", "-A", "-a")
}

/// Return the first pair of names that collide under case-folding — either as
/// identical folded names (e.g. `Alpha` vs `alpha`) or as a `/`-delimited
/// file/directory prefix conflict (e.g. `refs/forge/KEEP` vs
/// `refs/forge/keep/run/<sha>`).
pub(crate) fn find_case_collision<'a>(
    names: impl IntoIterator<Item = &'a str>,
) -> Option<(String, String)> {
    let mut files: BTreeMap<String, &str> = BTreeMap::new();
    let mut dirs: BTreeMap<String, &str> = BTreeMap::new();
    for name in names {
        let folded = name.to_lowercase();
        if let Some(first) = files.insert(folded.clone(), name) {
            return Some((first.to_owned(), name.to_owned()));
        }
        if let Some(first) = dirs.get(&folded) {
            return Some(((*first).to_owned(), name.to_owned()));
        }
        for (idx, _) in folded.match_indices('/') {
            let prefix = &folded[..idx];
            if let Some(first) = files.get(prefix) {
                return Some(((*first).to_owned(), name.to_owned()));
            }
            dirs.entry(prefix.to_owned()).or_insert(name);
        }
    }
    None
}

fn check_target_case_collision<'a>(
    dir: &Path,
    names: impl IntoIterator<Item = &'a str>,
    probe: &mut dyn FnMut(&Path) -> bool,
) -> Result<(), BundleError> {
    if let Some((first, second)) = find_case_collision(names) {
        let resolved = resolve_destination_path(dir)?;
        // Entries are written inside `resolved`, so probe `resolved` itself
        // when it already exists (e.g. an empty mountpoint) or its nearest
        // existing ancestor otherwise.
        if probe_resolved_parent(&resolved.join("_"), probe) {
            return Err(BundleError::CaseCollision {
                destination: dir.to_path_buf(),
                first,
                second,
            });
        }
    }
    Ok(())
}

/// Check before publishing `--to` that neither `--manifests-to` nor `--repo-to`
/// would suffer a case-insensitive filename or ref collision on the destination
/// filesystem, using `probe` to test whether an existing ancestor directory is
/// case-insensitive.
pub(crate) fn check_output_case_collisions_with(
    options: &BundleRestoreOptions<'_>,
    manifest: &BundleManifest,
    probe: &mut dyn FnMut(&Path) -> bool,
) -> Result<(), BundleError> {
    if let Some(dir) = options.manifests_to {
        let names = manifest.manifests.iter().map(|entry| entry.run_id.as_str());
        check_target_case_collision(dir, names, probe)?;
    }
    if let (Some(dir), Some(git)) = (options.repo_to, &manifest.git) {
        let names = git.refs.iter().map(|entry| entry.name.as_str());
        check_target_case_collision(dir, names, probe)?;
    }
    Ok(())
}

fn fold_component(part: &OsStr, normalize_nfc: bool) -> Vec<u8> {
    match part.to_str() {
        Some(text) => {
            let folded = text.to_lowercase();
            if normalize_nfc {
                ComposingNormalizer::new_nfc()
                    .normalize(&folded)
                    .into_owned()
                    .into_bytes()
            } else {
                folded.into_bytes()
            }
        }
        None => part.as_bytes().to_ascii_lowercase(),
    }
}

fn fold_path_key(path: &Path, normalize_nfc: bool) -> Vec<Vec<u8>> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(fold_component(part, normalize_nfc)),
            Component::RootDir
            | Component::CurDir
            | Component::ParentDir
            | Component::Prefix(_) => None,
        })
        .collect()
}

fn keys_overlap(a: &[Vec<u8>], b: &[Vec<u8>]) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Canonicalize existing ancestor prefixes of `path` while preserving any
/// absent trailing components so symlinked parents and `..` aliases resolve
/// identically even when destinations do not exist yet.
pub(crate) fn resolve_destination_path(path: &Path) -> Result<PathBuf, BundleError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut resolved = PathBuf::from("/");
    for component in abs.components() {
        match component {
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                if let Ok(canon) = resolved.canonicalize() {
                    resolved = canon;
                }
                resolved.pop();
            }
            Component::Normal(part) => {
                resolved.push(part);
                if let Ok(canon) = resolved.canonicalize() {
                    resolved = canon;
                }
            }
        }
    }
    Ok(resolved)
}
