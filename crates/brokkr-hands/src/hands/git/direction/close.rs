//! The close-time comparison (design DD6): compare records and additions
//! before asking Git any data question, then recompute scope.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::super::route::{CanonicalPath, NextStepFile};
use super::super::{GitPinError, GitPinTrust, GitPins};
use super::budget::Budgets;
use super::observe::Observer;
use super::record::{Barred, Record};
use super::walk::{self, WalkContext};
use super::DirectionManifest;

fn canonical_or(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn is_regular(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

/// Whether a location the arm could not read stands as the arm met it: the
/// same kind of entry, still closed to this process by the same test. A
/// symlink or another kind there, or a directory Git may search though it
/// cannot be listed, is a change (clarify Q69, Q107).
fn still_barred(path: &Path, barred: Barred) -> bool {
    match barred {
        Barred::Directory => {
            is_real_dir(path)
                && std::fs::symlink_metadata(path.join("."))
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
        }
        Barred::File => {
            is_regular(path)
                && matches!(
                    super::record::hash_regular(path),
                    Err(GitPinError::Io {
                        kind: std::io::ErrorKind::PermissionDenied,
                        ..
                    })
                )
        }
    }
}

/// The entry as it stands, or `None` where a directory above it no longer
/// lets it be looked up.
fn fresh_record(path: &Path, expected: &Record) -> Result<Option<Record>, GitPinError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Some(Record::Absent))
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return Ok(None),
        Err(error) => return Err(super::super::route::entry_io(path, error)),
    };
    if meta.is_dir() && *expected == Record::Present {
        return Ok(Some(Record::Present));
    }
    Record::observed(path, &meta, false).map(|(record, _)| Some(record))
}

fn missing(path: &Path) -> bool {
    matches!(
        std::fs::symlink_metadata(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    )
}

fn prune_allows_removal(manifest: &DirectionManifest, path: &Path) -> bool {
    for candidate in &manifest.prune {
        if !candidate.eligible {
            continue;
        }
        if path == candidate.admin && missing(path) {
            return true;
        }
        if path.starts_with(&candidate.admin) && missing(&candidate.admin) {
            return true;
        }
        if candidate.parent.as_deref() == Some(path) && missing(path) {
            let children: Vec<_> = manifest
                .prune
                .iter()
                .filter(|entry| entry.parent.as_deref() == Some(path))
                .collect();
            if !children.is_empty()
                && children
                    .iter()
                    .all(|entry| entry.eligible && missing(&entry.admin))
            {
                return true;
            }
        }
    }
    false
}

/// One close's comparison of the armed records. Each entry is read once, at
/// its own turn or as a step of a route another record hangs on.
struct Comparison<'a> {
    manifest: &'a DirectionManifest,
    compared: BTreeMap<&'a Path, Result<bool, GitPinError>>,
}

impl<'a> Comparison<'a> {
    fn unchanged(&mut self, path: &'a Path) -> Result<bool, GitPinError> {
        let manifest = self.manifest;
        self.compared
            .entry(path)
            .or_insert_with(|| {
                let armed = &manifest.entries[path].record;
                let same = match armed {
                    Record::Unreadable(barred) => still_barred(path, *barred),
                    armed => fresh_record(path, armed)?.as_ref() == Some(armed),
                };
                Ok(same || prune_allows_removal(manifest, path))
            })
            .clone()
    }

    /// Whether some route or walk still leads to `path`: one with every
    /// step before it unchanged. A tail its route left behind supplies no
    /// change of its own, since that route's first changed step does
    /// (clarify Q150).
    fn reached(&mut self, path: &'a Path) -> bool {
        let manifest = self.manifest;
        let prefixes = manifest.reaches.prefixes(path);
        let roots = manifest.reaches.roots(path);
        let stands_alone = prefixes.is_empty() && roots.is_empty();
        stands_alone
            || prefixes
                .into_iter()
                .any(|steps| steps.iter().all(|step| self.unchanged(step) == Ok(true)))
            || roots
                .into_iter()
                .any(|root| self.unchanged(root) == Ok(true) && self.reached(root))
    }
}

fn compare_existing(manifest: &DirectionManifest) -> Result<(), GitPinError> {
    let mut ordered: Vec<(&PathBuf, &super::record::ArmedEntry)> =
        manifest.entries.iter().collect();
    ordered.sort_by(|left, right| left.1.order.cmp(&right.1.order));
    let mut comparison = Comparison {
        manifest,
        compared: BTreeMap::new(),
    };
    let mut left_behind = None;
    for (path, _) in ordered {
        let refusal = match comparison.unchanged(path) {
            Ok(true) => continue,
            Ok(false) => GitPinError::DirectionChanged { path: path.clone() },
            Err(error) => error,
        };
        if comparison.reached(path) {
            return Err(refusal);
        }
        left_behind.get_or_insert(refusal);
    }
    // The step that left a tail behind is a record of its own, so the loop
    // names it. A tail alone still refuses.
    left_behind.map_or(Ok(()), Err)
}

fn is_git_root(manifest: &DirectionManifest, parent: &Path) -> bool {
    manifest.git_roots.iter().any(|root| root == parent)
        || manifest
            .content_roots
            .iter()
            .any(|root| root.is_root_git && root.root == parent)
}

fn lfs_first_add_allowed(manifest: &DirectionManifest, path: &Path) -> bool {
    if path.file_name() != Some(OsStr::new("lfs")) {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if !is_git_root(manifest, parent) {
        return false;
    }
    if manifest.entries.contains_key(path) {
        return false;
    }
    is_real_dir(path) && (is_real_dir(&path.join("objects")) || is_real_dir(&path.join("tmp")))
}

fn gitfile_points_to(target: &Path, admin: &Path) -> bool {
    if !is_regular(target) {
        return false;
    }
    let Ok(Some(bytes)) = super::super::route::read_regular_bounded(target) else {
        return false;
    };
    let Some(spelled) = super::super::route::gitfile_target(target, &bytes) else {
        return false;
    };
    canonical_or(&spelled) == canonical_or(admin)
}

/// The path an administration directory's back-pointer names, where the
/// pointer is a regular file as Git writes it.
fn back_pointer(file: &Path, rule: NextStepFile) -> Option<PathBuf> {
    if !is_regular(file) {
        return None;
    }
    let bytes = super::super::route::read_regular_bounded(file).ok()??;
    let value = bytes.trim_ascii();
    (!value.is_empty()).then(|| rule.target(file, value))
}

/// Whether `admin` administers a linked worktree of the common directory
/// `common` that lies outside the checkout and points back to it.
fn valid_external_worktree(manifest: &DirectionManifest, common: &Path, admin: &Path) -> bool {
    let named = back_pointer(&admin.join("commondir"), NextStepFile::Commondir);
    if !is_real_dir(admin) || named.map(|named| canonical_or(&named)).as_deref() != Some(common) {
        return false;
    }
    let Some(target) = back_pointer(&admin.join("gitdir"), NextStepFile::AdminGitdir) else {
        return false;
    };
    let target_canonical = canonical_or(&target);
    if let Some(watch) = &manifest.worktree {
        if target_canonical.starts_with(&watch.worktree)
            || target_canonical.starts_with(&watch.git_dir)
            || target_canonical.starts_with(&watch.common_dir)
        {
            return false;
        }
    }
    gitfile_points_to(&target, admin)
}

/// The operated common directory with every entry of its `worktrees/`, where
/// that is a real directory that can be listed.
fn worktree_admins(manifest: &DirectionManifest) -> Option<(&Path, Vec<PathBuf>)> {
    let common = manifest.git_roots.last()?;
    let worktrees = common.join("worktrees");
    if !is_real_dir(&worktrees) {
        return None;
    }
    let admins = std::fs::read_dir(&worktrees)
        .ok()?
        .map(|child| child.ok().map(|child| child.path()))
        .collect::<Option<Vec<_>>>()?;
    Some((common, admins))
}

/// CC7's worktree allowance: a new administration directory under the
/// operated repository's `worktrees/` that holds only data and its two
/// back-pointers, and a new `worktrees/` that holds one and nothing else.
fn worktree_additions_allowed(
    manifest: &DirectionManifest,
    additions: &BTreeMap<PathBuf, super::record::ArmedEntry>,
) -> BTreeSet<PathBuf> {
    let mut allowed = BTreeSet::new();
    let Some((common, admins)) = worktree_admins(manifest) else {
        return allowed;
    };
    for admin in &admins {
        let own = [admin.clone(), admin.join("commondir"), admin.join("gitdir")];
        let only_pointers = additions
            .keys()
            .filter(|path| path.starts_with(admin))
            .all(|path| own.contains(path));
        if additions.contains_key(admin)
            && only_pointers
            && valid_external_worktree(manifest, common, admin)
        {
            allowed.extend(own);
        }
    }
    if !admins.is_empty() && admins.iter().all(|admin| allowed.contains(admin)) {
        allowed.insert(common.join("worktrees"));
    }
    allowed
}

/// Scan the armed content roots again, opening no file and following no
/// symlink. The observer keeps the entries and what it could not scan.
fn fresh_content(manifest: &DirectionManifest) -> Result<Observer<'static>, GitPinError> {
    let mut observer = Observer::dry();
    for root in &manifest.content_roots {
        if matches!(
            std::fs::symlink_metadata(&root.root),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        ) {
            continue;
        }
        observer.start_content_root(
            &root.root,
            &root.spelled,
            root.scope,
            root.owner.clone(),
            super::observe::Place::new(
                root.phase,
                root.repository,
                if root.is_root_git {
                    super::record::RecordClass::Entry
                } else {
                    super::record::RecordClass::Content
                },
            ),
            root.is_root_git,
        )?;
    }
    Ok(observer)
}

fn compare_additions(manifest: &DirectionManifest) -> Result<(), GitPinError> {
    let Observer {
        entries, unscanned, ..
    } = fresh_content(manifest)?;
    let mut additions: BTreeMap<PathBuf, super::record::ArmedEntry> = entries
        .into_iter()
        .filter(|(path, _)| !manifest.entries.contains_key(path))
        .collect();
    let allowed_worktrees = worktree_additions_allowed(manifest, &additions);
    let lfs_allowed: BTreeSet<PathBuf> = additions
        .keys()
        .filter(|path| lfs_first_add_allowed(manifest, path))
        .cloned()
        .collect();
    additions.retain(|path, _| !allowed_worktrees.contains(path) && !lfs_allowed.contains(path));
    let mut budgets = manifest.budgets_snapshot();
    for (path, entry) in &additions {
        Budgets::check_file_size(path, entry.bytes as u64)?;
        budgets.charge(entry.owners[0].clone(), path, Some(entry.bytes as u64))?;
    }
    // Only a scan that read everything can name the least addition (Q148).
    if let Some(error) = unscanned.into_values().next() {
        return Err(error);
    }
    match additions.into_keys().next() {
        Some(path) => Err(GitPinError::DirectionChanged { path }),
        None => Ok(()),
    }
}

fn check_scope_links(manifest: &DirectionManifest) -> Result<(), GitPinError> {
    let mut scope: Vec<&PathBuf> = manifest.scope.iter().collect();
    scope.sort();
    for dir in scope {
        match std::fs::symlink_metadata(dir) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(GitPinError::DirectionChanged { path: dir.clone() })
            }
            _ => {}
        }
    }
    Ok(())
}

fn walk_context(manifest: &DirectionManifest) -> Option<WalkContext> {
    let watch = manifest.worktree.as_ref()?;
    Some(WalkContext {
        git: watch.git.clone(),
        trust: watch.trust,
        operated_top: watch.worktree.clone(),
        operated_git: watch.git_dir.clone(),
        operated_common: watch.common_dir.clone(),
    })
}

fn first_lost_scope(manifest: &DirectionManifest, walked: &walk::ScopeWalk) -> Option<PathBuf> {
    let mut scope: Vec<&PathBuf> = manifest.scope.iter().collect();
    scope.sort();
    for dir in scope {
        let Ok(meta) = std::fs::symlink_metadata(dir) else {
            continue;
        };
        if !meta.file_type().is_dir() {
            continue;
        }
        // A directory that now carries a nested `.git` entry is reported by
        // step 6 or 7 with that entry's canonical path, not as lost scope.
        if walked.nested_entries.contains(&dir.join(".git")) {
            continue;
        }
        if !walked.scope.contains(dir) {
            return Some(dir.clone());
        }
    }
    None
}

fn first_refused_shape(
    manifest: &DirectionManifest,
    ctx: &WalkContext,
    walked: &walk::ScopeWalk,
) -> Option<PathBuf> {
    let mut roots = vec![
        ctx.operated_top.clone(),
        ctx.operated_git.clone(),
        ctx.operated_common.clone(),
    ];
    for region in &manifest.regions {
        roots.push(region.git_dir.clone());
        roots.push(region.common_dir.clone());
    }
    let escaping = walked
        .symlinks
        .iter()
        .filter(|(link, _)| !manifest.entries.contains_key(link))
        .filter(|(_, target)| {
            roots.iter().any(|root| target.starts_with(root)) && !walked.scope.contains(target)
        })
        .map(|(link, _)| link.clone());
    walked
        .aliases
        .iter()
        .chain(walked.bares.iter())
        .cloned()
        .chain(escaping)
        .min()
}

fn first_walk_addition(manifest: &DirectionManifest, walked: &walk::ScopeWalk) -> Option<PathBuf> {
    let new_nested = walked
        .nested_entries
        .iter()
        .filter(|path| !manifest.nested_entries.contains(*path))
        .cloned();
    // A gitlink change counts only at a nested entry the arm recorded; a new
    // entry is named itself, and a gitlink with no entry is data.
    let changed_links = walked
        .gitlinks
        .symmetric_difference(&manifest.gitlinks)
        .filter(|link| {
            manifest
                .nested_entries
                .contains(&canonical_or(&link.join(".git")))
        })
        .cloned();
    new_nested.chain(changed_links).min()
}

pub(super) fn verify(manifest: &DirectionManifest) -> Result<(), GitPinError> {
    compare_existing(manifest)?;
    compare_additions(manifest)?;
    check_scope_links(manifest)?;
    let Some(ctx) = walk_context(manifest) else {
        return Ok(());
    };
    let answers = walk::close_region_answers(&ctx, &manifest.regions)?;
    let walked = walk::walk_close(&ctx, &manifest.regions, &answers);
    // Step 5: lost scope eligibility; scope-only removals are allowed.
    if let Some(path) = first_lost_scope(manifest, &walked) {
        return Err(GitPinError::DirectionChanged { path });
    }
    // Step 6: shapes the arm refuses, by canonical path.
    if let Some(path) = first_refused_shape(manifest, &ctx, &walked) {
        return Err(GitPinError::DirectionChanged { path });
    }
    // Step 7: repositories that came into scope and changed gitlinks.
    if let Some(path) = first_walk_addition(manifest, &walked) {
        return Err(GitPinError::DirectionChanged { path });
    }
    let _ = GitPins::from_dirs;
    let _ = GitPinTrust::Namespace;
    Ok(())
}
