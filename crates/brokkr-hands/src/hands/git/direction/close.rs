//! The close-time comparison (design DD6): compare records and additions
//! before asking Git any data question, then recompute scope.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::super::route::{CanonicalPath, NextStepFile};
use super::super::{GitPinError, GitPinTrust, GitPins};
use super::budget::{BudgetOwner, DIRECTION_FILE_BYTE_LIMIT};
use super::observe::Observer;
use super::record::Record;
use super::walk::{self, WalkContext};
use super::DirectionManifest;

fn canonical_or(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
}

fn fresh_unreadable(path: &Path) -> Record {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Record::Absent,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Record::Unreadable
        }
        Err(_) => return Record::Unreadable,
    };
    if meta.file_type().is_file() {
        return match std::fs::File::open(path) {
            Ok(_) => Record::Regular {
                digest: [0; 32],
                executable: false,
            },
            Err(_) => Record::Unreadable,
        };
    }
    if meta.file_type().is_dir() {
        return match std::fs::read_dir(path) {
            Ok(_) => Record::Identified {
                device: meta.dev(),
                inode: meta.ino(),
            },
            Err(_) => Record::Unreadable,
        };
    }
    Record::Unreadable
}

fn fresh_record(path: &Path, expected: &Record) -> Result<Record, GitPinError> {
    if matches!(expected, Record::Unreadable) {
        return Ok(fresh_unreadable(path));
    }
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Record::Absent),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Ok(Record::Unreadable)
        }
        Err(error) => return Err(super::super::route::entry_io(path, error)),
    };
    if meta.file_type().is_symlink() {
        let target =
            std::fs::read_link(path).map_err(|error| super::super::route::entry_io(path, error))?;
        return Ok(Record::Symlink {
            link: target.as_os_str().as_encoded_bytes().to_vec(),
        });
    }
    fresh_meta_record(path, &meta, expected)
}

fn fresh_meta_record(
    path: &Path,
    meta: &std::fs::Metadata,
    expected: &Record,
) -> Result<Record, GitPinError> {
    if meta.file_type().is_dir() {
        return Ok(if matches!(expected, Record::Present) {
            Record::Present
        } else {
            Record::Identified {
                device: meta.dev(),
                inode: meta.ino(),
            }
        });
    }
    if meta.file_type().is_file() {
        let (digest, executable, _bytes) = super::record::hash_regular(path)?;
        return Ok(Record::Regular { digest, executable });
    }
    Ok(Record::Special {
        format: meta.mode() & libc::S_IFMT,
        rdev: meta.rdev(),
    })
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

fn compare_existing(manifest: &DirectionManifest) -> Result<(), GitPinError> {
    let mut ordered: Vec<(&PathBuf, &super::record::ArmedEntry)> =
        manifest.entries.iter().collect();
    ordered.sort_by(|left, right| left.1.order.cmp(&right.1.order));
    for (path, entry) in ordered {
        let fresh = fresh_record(path, &entry.record)?;
        if fresh != entry.record {
            if fresh == Record::Absent && prune_allows_removal(manifest, path) {
                continue;
            }
            return Err(GitPinError::DirectionChanged { path: path.clone() });
        }
    }
    Ok(())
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
    if !std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir()) {
        return false;
    }
    let real_dir = |name: &str| {
        std::fs::symlink_metadata(path.join(name)).is_ok_and(|meta| meta.file_type().is_dir())
    };
    real_dir("objects") || real_dir("tmp")
}

fn gitfile_points_to(target: &Path, admin: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(target) else {
        return false;
    };
    if !meta.file_type().is_file() {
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

fn valid_external_worktree(manifest: &DirectionManifest, admin: &Path) -> bool {
    let commondir = admin.join("commondir");
    let Ok(Some(bytes)) = super::super::route::read_regular_bounded(&commondir) else {
        return false;
    };
    let text = String::from_utf8_lossy(&bytes);
    let value = text.trim();
    if value.is_empty() {
        return false;
    }
    let common = NextStepFile::Commondir.target(&commondir, value.as_bytes());
    let common = canonical_or(&common);
    let common_ok = manifest
        .content_roots
        .iter()
        .any(|root| root.is_root_git && root.root == common)
        || manifest.git_roots.iter().any(|root| root == &common);
    if !common_ok {
        return false;
    }
    let gitdir = admin.join("gitdir");
    let Ok(Some(bytes)) = super::super::route::read_regular_bounded(&gitdir) else {
        return false;
    };
    let text = String::from_utf8_lossy(&bytes);
    let value = text.trim();
    if value.is_empty() {
        return false;
    }
    let target = NextStepFile::AdminGitdir.target(&gitdir, value.as_bytes());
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

fn worktree_additions_allowed(
    manifest: &DirectionManifest,
    additions: &BTreeMap<PathBuf, super::record::ArmedEntry>,
) -> BTreeSet<PathBuf> {
    let mut allowed = BTreeSet::new();
    let roots: BTreeSet<PathBuf> = manifest
        .git_roots
        .iter()
        .cloned()
        .chain(
            manifest
                .content_roots
                .iter()
                .filter(|root| root.is_root_git)
                .map(|root| root.root.clone()),
        )
        .collect();
    for root in roots {
        let worktrees = root.join("worktrees");
        let under: Vec<&PathBuf> = additions
            .keys()
            .filter(|path| path.starts_with(&worktrees))
            .collect();
        if under.is_empty() {
            continue;
        }
        let mut admins: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for path in under {
            let Ok(rel) = path.strip_prefix(&worktrees) else {
                continue;
            };
            let mut parts = rel.components();
            let Some(std::path::Component::Normal(name)) = parts.next() else {
                continue;
            };
            let admin = worktrees.join(name);
            admins.entry(admin).or_default().push(path.clone());
        }
        let mut all_valid = true;
        let mut local_allowed = BTreeSet::new();
        for (admin, paths) in &admins {
            if !valid_external_worktree(manifest, admin) {
                all_valid = false;
                continue;
            }
            let only_backpointers = paths.iter().all(|path| {
                path == admin
                    || path.file_name() == Some(OsStr::new("commondir"))
                    || path.file_name() == Some(OsStr::new("gitdir"))
            });
            if !only_backpointers {
                all_valid = false;
                continue;
            }
            local_allowed.extend(paths.iter().cloned());
            if additions.contains_key(admin) {
                local_allowed.insert(admin.clone());
            }
        }
        if all_valid && additions.contains_key(&worktrees) {
            local_allowed.insert(worktrees.clone());
        }
        allowed.extend(local_allowed);
    }
    allowed
}

fn invalid_worktree_backpointer(
    manifest: &DirectionManifest,
    additions: &BTreeMap<PathBuf, super::record::ArmedEntry>,
) -> Option<PathBuf> {
    let roots: BTreeSet<PathBuf> = manifest
        .git_roots
        .iter()
        .cloned()
        .chain(
            manifest
                .content_roots
                .iter()
                .filter(|root| root.is_root_git)
                .map(|root| root.root.clone()),
        )
        .collect();
    for path in additions.keys() {
        if path.file_name() != Some(OsStr::new("commondir")) {
            continue;
        }
        let Some(admin) = path.parent() else {
            continue;
        };
        let Some(worktrees) = admin.parent() else {
            continue;
        };
        if worktrees.file_name() != Some(OsStr::new("worktrees")) {
            continue;
        }
        let Some(root) = worktrees.parent() else {
            continue;
        };
        if !roots.contains(root) {
            continue;
        }
        let Ok(Some(bytes)) = super::super::route::read_regular_bounded(path) else {
            return Some(path.clone());
        };
        let text = String::from_utf8_lossy(&bytes);
        let value = text.trim();
        if value.is_empty() {
            return Some(path.clone());
        }
        let target = NextStepFile::Commondir.target(path, value.as_bytes());
        if !roots.contains(&canonical_or(&target)) {
            return Some(path.clone());
        }
    }
    None
}

fn fresh_content(
    manifest: &DirectionManifest,
) -> Result<BTreeMap<PathBuf, super::record::ArmedEntry>, GitPinError> {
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
    Ok(observer.entries)
}

fn compare_additions(manifest: &DirectionManifest) -> Result<(), GitPinError> {
    let fresh = fresh_content(manifest)?;
    let mut additions: BTreeMap<PathBuf, super::record::ArmedEntry> = fresh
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
    let invalid_backpointer = invalid_worktree_backpointer(manifest, &additions);
    let mut budgets = manifest.budgets_snapshot();
    let sorted: Vec<(PathBuf, super::record::ArmedEntry)> = additions
        .iter()
        .map(|(p, e)| (p.clone(), e.clone()))
        .collect();
    for (path, entry) in &sorted {
        if entry.bytes as u64 > DIRECTION_FILE_BYTE_LIMIT {
            return Err(GitPinError::DirectionEntryTooLarge {
                path: path.clone(),
                limit: DIRECTION_FILE_BYTE_LIMIT as usize,
            });
        }
        let owner = entry
            .owners
            .first()
            .cloned()
            .unwrap_or_else(|| BudgetOwner::Repository(path.clone()));
        budgets.charge(owner, path, Some(entry.bytes as u64))?;
    }
    if let Some(path) = invalid_backpointer {
        return Err(GitPinError::DirectionChanged { path });
    }
    if let Some(path) = additions.keys().min() {
        return Err(GitPinError::DirectionChanged { path: path.clone() });
    }
    Ok(())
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
    let new_links = walked
        .gitlinks
        .iter()
        .filter(|link| !manifest.gitlinks.contains(*link))
        .map(|link| {
            let nested_entry = canonical_or(&link.join(".git"));
            if manifest.nested_entries.contains(&nested_entry) {
                link.clone()
            } else {
                nested_entry
            }
        });
    new_nested.chain(new_links).min()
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
    // Step 7: repositories that came into scope and new gitlinks.
    if let Some(path) = first_walk_addition(manifest, &walked) {
        return Err(GitPinError::DirectionChanged { path });
    }
    let _ = GitPins::from_dirs;
    let _ = GitPinTrust::Namespace;
    Ok(())
}
