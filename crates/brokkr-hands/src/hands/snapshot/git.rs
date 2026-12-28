//! Git-integrity metadata snapshotting for primary checkouts, symlinked `.git`
//! directories or gitfiles, and linked git worktrees (#1570).
//!
//! All `gitdir:`, `commondir`, `HEAD` symbolic ref, and `packed-refs` paths and
//! ref names are parsed from raw bytes via [`OsStr::from_bytes`] so non-UTF-8
//! paths and branch names are preserved losslessly without `from_utf8_lossy`.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
};

use super::{
    io_err, optional_hash_entry, optional_sorted_dir_names, optional_symlink_metadata,
    read_optional_loose_ref_bytes, read_optional_regular_file_bytes,
    read_optional_regular_file_with_mode, sha256_slice, sorted_dir_names, EntryDigest,
    SnapshotError, SnapshotKey, PERM_MODE_MASK,
};
use crate::hands::git::route::{parse_gitfile_target, strip_line_ending};

/// Maximum number of symbolic-ref hops followed before failing closed on a
/// cycle or excessive indirection depth (#1570).
const MAX_SYMREF_DEPTH: usize = 16;

/// Top-level entries inside any Git directory excluded from integrity
/// snapshotting because Git itself rewrites them during engine reads or
/// routine object/reflog maintenance:
/// - `objects`: Git object store (large and rewritten by packing/gc/commits).
/// - `index`: stat cache refreshed by read-only `git status`.
/// - `logs`: reflogs rewritten on ref updates and gc.
/// - `FETCH_HEAD`: rewritten by fetches.
/// - `ORIG_HEAD`: rewritten by reset/merge/worktree operations.
///
/// Transient `*.lock` files at any depth are also skipped because read-side
/// index refreshes create and remove lock files such as `index.lock`. Every
/// other file and directory (`config.worktree`, `info/attributes`,
/// `info/sparse-checkout`, `worktrees/*/config.worktree`, hooks, refs, etc.)
/// is hashed so any future file Git reads is covered by default.
const GIT_READ_VOLATILE_ENTRIES: [&str; 5] =
    ["objects", "index", "logs", "FETCH_HEAD", "ORIG_HEAD"];

/// Additional top-level entries skipped when walking a linked worktree's own
/// gitdir: `HEAD` and `commondir` are hashed explicitly to preserve symref
/// resolution and common-dir agreement checks, and `refs` is scoped to the
/// worktree's resolved `HEAD` branch ref (decision 0142 ruling 4).
const LINKED_WORKTREE_SKIP_ENTRIES: [&str; 3] = ["HEAD", "commondir", "refs"];

/// Additional top-level entries skipped when walking the shared `commondir`
/// for a linked worktree so concurrent commits or `git pack-refs --all` in
/// the main checkout or sibling worktrees never trigger false mutations
/// (decision 0142 ruling 4, decision 0164 ruling 1):
/// - `HEAD`, `refs`, `packed-refs`: main/sibling refs; this worktree's own
///   resolved branch ref is hashed under `SnapshotKey::GitBranchRef`.
/// - `worktrees`: sibling per-worktree gitdirs; this worktree's own gitdir
///   is walked under `SnapshotKey::GitWorktree`.
/// - `COMMIT_EDITMSG`, `MERGE_*`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`,
///   `REBASE_HEAD`, `rebase-merge`, `rebase-apply`, `SQUASH_MSG`,
///   `AUTO_MERGE`: main checkout's commit/merge/rebase state.
const LINKED_COMMON_SKIP_ENTRIES: [&str; 15] = [
    "HEAD",
    "refs",
    "packed-refs",
    "worktrees",
    "COMMIT_EDITMSG",
    "MERGE_HEAD",
    "MERGE_MSG",
    "MERGE_MODE",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "REBASE_HEAD",
    "rebase-merge",
    "rebase-apply",
    "SQUASH_MSG",
    "AUTO_MERGE",
];

/// Canonical paths fixed when the read-only guard arms (decision 0164).
#[derive(Debug, PartialEq, Eq)]
pub struct SnapshotGitScope {
    workdir: PathBuf,
    checkout: Option<CheckoutGit>,
}

#[derive(Debug, PartialEq, Eq)]
struct CheckoutGit {
    toplevel: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

impl SnapshotGitScope {
    /// Record the operated directory before resolving a checkout there.
    pub fn new(workdir: &Path) -> Result<Self, SnapshotError> {
        Ok(Self {
            workdir: io_err(workdir, fs::canonicalize(workdir))?,
            checkout: None,
        })
    }

    /// Canonical operated directory fixed when this scope was constructed.
    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// Pin the checkout and metadata directories reported by Git.
    pub fn with_checkout(
        mut self,
        toplevel: &Path,
        git_dir: &Path,
        common_dir: &Path,
    ) -> Result<Self, SnapshotError> {
        let toplevel = io_err(toplevel, fs::canonicalize(toplevel))?;
        if !self.workdir.starts_with(&toplevel) {
            return Err(git_path_error(
                &toplevel,
                "Git checkout does not contain workspace",
            ));
        }
        self.checkout = Some(CheckoutGit {
            toplevel,
            git_dir: io_err(git_dir, fs::canonicalize(git_dir))?,
            common_dir: io_err(common_dir, fs::canonicalize(common_dir))?,
        });
        Ok(self)
    }
}

fn git_path_error(path: &Path, detail: &'static str) -> SnapshotError {
    SnapshotError::Io {
        path: path.to_path_buf(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidData, detail),
    }
}

/// Capture integrity-critical `.git` metadata for primary checkouts, symlinked
/// `.git` directories or gitfiles, and linked git worktrees so read-only
/// reviewers cannot move `HEAD`, rewrite watched refs/config, or plant hooks
/// undetected.
///
/// Linked worktrees scope the shared `commondir` snapshot to this worktree's
/// own `HEAD`, `commondir` pointer, `config.worktree`, and the single resolved
/// branch ref `HEAD` points to (loose ref if present, otherwise matching
/// `packed-refs` OID bytes), plus shared `config`, `hooks/`, and
/// `info/exclude`, so concurrent sibling worktrees committing on other branches
/// or running `git pack-refs --all` never trigger false `GATE-CHANGED-TREE`
/// (#1570).
pub(super) fn snapshot_git_integrity(
    workdir: &Path,
    scope: Option<&SnapshotGitScope>,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let Some(scope) = scope else {
        return snapshot_local_dot_git(workdir, entries);
    };
    if workdir != scope.workdir {
        return Err(git_path_error(
            workdir,
            "workspace changed its canonical path",
        ));
    }
    let checkout = scope.checkout.as_ref();
    for dir in workdir
        .ancestors()
        .take_while(|dir| checkout.is_none_or(|checkout| dir.starts_with(&checkout.toplevel)))
    {
        snapshot_local_dot_git_pointer(dir, entries)?;
    }
    if let Some(checkout) = checkout {
        snapshot_explicit_git_dirs(&checkout.git_dir, &checkout.common_dir, entries)?;
    }
    Ok(())
}

type DotGitHandler = fn(
    &Path,
    &Path,
    &fs::Metadata,
    &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError>;

fn snapshot_local_dot_git_with(
    workdir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
    handler: DotGitHandler,
) -> Result<(), SnapshotError> {
    let dot_git = workdir.join(".git");
    let Some(meta) = optional_symlink_metadata(&dot_git)? else {
        return Ok(());
    };
    handler(workdir, &dot_git, &meta, entries)
}

fn snapshot_local_dot_git_pointer(
    workdir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    snapshot_local_dot_git_with(workdir, entries, snapshot_dot_git_marker)
}

fn snapshot_dot_git_marker(
    workdir: &Path,
    dot_git: &Path,
    meta: &fs::Metadata,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    if meta.is_symlink() {
        return Err(git_path_error(
            dot_git,
            "symlinked .git marker is not permitted for read-only guard",
        ));
    }
    let digest = if meta.is_dir() {
        Some(EntryDigest::GitMarkerDirectory {
            mode: meta.permissions().mode() & PERM_MODE_MASK,
            bounds_discovery: crate::hands::has_local_git(workdir),
            device: meta.dev(),
            inode: meta.ino(),
        })
    } else if meta.file_type().is_file() {
        read_optional_regular_file_with_mode(dot_git)?.map(|(bytes, mode)| {
            EntryDigest::GitMarkerFile {
                sha256: sha256_slice(&bytes),
                mode,
                device: meta.dev(),
                inode: meta.ino(),
            }
        })
    } else {
        optional_hash_entry(dot_git, meta)?
    };
    if let Some(digest) = digest {
        entries.insert(SnapshotKey::GitMarker(dot_git.to_path_buf()), digest);
    }
    Ok(())
}

fn snapshot_explicit_git_dirs(
    git_dir: &Path,
    common_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    for (path, key) in [
        (git_dir, SnapshotKey::GitWorktree(PathBuf::new())),
        (common_dir, SnapshotKey::GitCommon(PathBuf::new())),
    ] {
        if io_err(path, fs::canonicalize(path))? != path {
            return Err(git_path_error(
                path,
                "pinned Git directory changed its canonical path",
            ));
        }
        entries.insert(
            key,
            EntryDigest::GitDirectory {
                canonical: path.to_path_buf(),
            },
        );
    }
    if let Some(resolved_common) = resolve_commondir(git_dir, entries)? {
        let marker = git_dir.join("commondir");
        if io_err(&marker, fs::canonicalize(&resolved_common))? != common_dir {
            return Err(git_path_error(
                &marker,
                "commondir disagrees with Git's reported common directory",
            ));
        }
    }
    if git_dir == common_dir {
        snapshot_primary_git_dir(git_dir, entries)
    } else {
        snapshot_linked_worktree_git(git_dir, common_dir, entries)
    }
}

fn snapshot_local_dot_git(
    workdir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    snapshot_local_dot_git_with(workdir, entries, snapshot_dot_git_meta)
}

pub(super) fn snapshot_dot_git_meta(
    workdir: &Path,
    dot_git: &Path,
    meta: &fs::Metadata,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    if meta.file_type().is_dir() {
        return snapshot_primary_git_dir(dot_git, entries);
    }
    if meta.file_type().is_file() {
        return record_gitfile(
            workdir,
            dot_git,
            SnapshotKey::Workspace(PathBuf::from(".git")),
            entries,
        );
    }
    let Some(digest) = optional_hash_entry(dot_git, meta)? else {
        return Ok(());
    };
    entries.insert(SnapshotKey::Workspace(PathBuf::from(".git")), digest);
    if meta.file_type().is_symlink() {
        snapshot_symlinked_dot_git(workdir, dot_git, entries)?;
    }
    Ok(())
}

fn record_gitfile(
    workdir: &Path,
    path: &Path,
    key: SnapshotKey,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let Some((bytes, mode)) = read_optional_regular_file_with_mode(path)? else {
        return Ok(());
    };
    entries.insert(
        key,
        EntryDigest::Regular {
            sha256: sha256_slice(&bytes),
            mode,
        },
    );
    snapshot_gitfile_bytes(workdir, &bytes, entries)
}

fn snapshot_gitfile_bytes(
    workdir: &Path,
    bytes: &[u8],
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    if let Some(git_dir) = parse_gitdir_bytes(workdir, bytes) {
        snapshot_resolved_git_dir(&git_dir, entries)?;
    }
    Ok(())
}

fn snapshot_symlinked_dot_git(
    workdir: &Path,
    dot_git: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let Ok(resolved) = fs::canonicalize(dot_git) else {
        return Ok(());
    };
    snapshot_symlinked_dot_git_target(workdir, &resolved, entries)
}

pub(super) fn snapshot_symlinked_dot_git_target(
    workdir: &Path,
    resolved: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let Some(target_meta) = optional_symlink_metadata(resolved)? else {
        return Ok(());
    };
    snapshot_symlinked_dot_git_target_meta(workdir, resolved, &target_meta, entries)
}

pub(super) fn snapshot_symlinked_dot_git_target_meta(
    workdir: &Path,
    resolved: &Path,
    target_meta: &fs::Metadata,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    if target_meta.file_type().is_dir() {
        return snapshot_resolved_git_dir(resolved, entries);
    }
    if target_meta.file_type().is_file() {
        return record_gitfile(workdir, resolved, SnapshotKey::GitLinkTarget, entries);
    }
    Ok(())
}

fn snapshot_resolved_git_dir(
    git_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    if let Some(common_dir) = resolve_commondir(git_dir, entries)?
        .filter(|resolved| resolved.is_dir() && resolved != git_dir)
    {
        snapshot_linked_worktree_git(git_dir, &common_dir, entries)
    } else {
        snapshot_primary_git_dir(git_dir, entries)
    }
}

pub(super) fn parse_gitdir_bytes(workdir: &Path, bytes: &[u8]) -> Option<PathBuf> {
    parse_gitfile_target(workdir, bytes).filter(|resolved| resolved.is_dir())
}

fn resolve_commondir(
    git_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<Option<PathBuf>, SnapshotError> {
    let Some((bytes, mode)) = read_optional_regular_file_with_mode(&git_dir.join("commondir"))?
    else {
        return Ok(None);
    };
    entries.insert(
        SnapshotKey::GitWorktree(PathBuf::from("commondir")),
        EntryDigest::Regular {
            sha256: sha256_slice(&bytes),
            mode,
        },
    );
    let path = PathBuf::from(OsStr::from_bytes(strip_line_ending(&bytes)));
    let resolved = if path.is_absolute() {
        path
    } else {
        git_dir.join(path)
    };
    Ok(Some(resolved))
}

pub(super) fn parse_symref_target(bytes: &[u8]) -> Option<Vec<u8>> {
    let refname = bytes.trim_ascii().strip_prefix(b"ref:")?.trim_ascii();
    let is_safe = !refname.is_empty()
        && Path::new(OsStr::from_bytes(refname))
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    is_safe.then(|| refname.to_vec())
}

pub(super) fn find_packed_ref_oid(bytes: &[u8], refname: &[u8]) -> Option<Vec<u8>> {
    for raw_line in bytes.split(|&b| b == b'\n') {
        let line = raw_line.trim_ascii();
        if line.starts_with(b"#") {
            continue;
        }
        if let Some(sep) = line.iter().position(|&b| b == b' ') {
            if line[sep + 1..].trim_ascii() == refname {
                return Some(line[..sep].to_vec());
            }
        }
    }
    None
}

fn is_pseudoref_name(refname: &[u8]) -> bool {
    !refname.is_empty()
        && refname
            .iter()
            .all(|&b| b.is_ascii_uppercase() || b == b'_' || b == b'-')
}

/// Per `gitrepository-layout(5)` (decision 0142 ruling 4), ONLY
/// single-level pseudorefs (`HEAD`, `FETCH_HEAD`, etc. — non-empty ASCII
/// uppercase, `_`, or `-`) and `refs/{bisect,worktree,rewritten}/*` live under
/// a linked worktree's per-worktree `gitdir`; all shared refs (`refs/heads/*`,
/// `refs/tags/*`, `refs/remotes/*`, and non-pseudoref slash-free names like
/// `foo`) resolve exclusively under `commondir`.
pub(super) fn is_per_worktree_ref(refname: &[u8]) -> bool {
    is_pseudoref_name(refname)
        || refname.starts_with(b"refs/bisect/")
        || refname.starts_with(b"refs/worktree/")
        || refname.starts_with(b"refs/rewritten/")
}

fn read_single_ref(
    git_dir: &Path,
    common_dir: &Path,
    refname: &[u8],
) -> Result<Option<Vec<u8>>, SnapshotError> {
    let ref_path = Path::new(OsStr::from_bytes(refname));
    if is_per_worktree_ref(refname) {
        return Ok(read_optional_loose_ref_bytes(&git_dir.join(ref_path))?
            .map(|bytes| strip_line_ending(&bytes).to_vec()));
    }
    if let Some(bytes) = read_optional_loose_ref_bytes(&common_dir.join(ref_path))? {
        return Ok(Some(strip_line_ending(&bytes).to_vec()));
    }
    let Some(packed) = read_optional_regular_file_bytes(&common_dir.join("packed-refs"))? else {
        return Ok(None);
    };
    Ok(find_packed_ref_oid(&packed, refname))
}

fn encode_branch_ref_resolution(chain: &[Vec<u8>], oid: Option<&[u8]>) -> Vec<u8> {
    let mut encoded = Vec::new();
    for link in chain {
        encoded.extend_from_slice(link);
        encoded.push(0);
    }
    if let Some(oid) = oid {
        encoded.push(1);
        encoded.extend_from_slice(oid);
    }
    encoded
}

fn symref_loop_err(refname: &[u8]) -> SnapshotError {
    SnapshotError::Io {
        path: PathBuf::from(OsStr::from_bytes(refname)),
        source: std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "symbolic ref cycle or depth limit exceeded",
        ),
    }
}

fn resolve_linked_branch_ref(
    git_dir: &Path,
    common_dir: &Path,
    initial_ref: &[u8],
) -> Result<Option<Vec<u8>>, SnapshotError> {
    let mut current = initial_ref.to_vec();
    let mut chain: Vec<Vec<u8>> = Vec::new();
    for _ in 0..MAX_SYMREF_DEPTH {
        if current == b"HEAD" || chain.contains(&current) {
            return Err(symref_loop_err(&current));
        }
        let value = read_single_ref(git_dir, common_dir, &current)?;
        chain.push(current);
        let Some(value) = value else {
            return Ok((chain.len() > 1).then(|| encode_branch_ref_resolution(&chain, None)));
        };
        let Some(next_ref) = parse_symref_target(&value) else {
            return Ok(Some(encode_branch_ref_resolution(&chain, Some(&value))));
        };
        current = next_ref;
    }
    Err(symref_loop_err(initial_ref))
}

fn is_git_lock_name(name: &OsStr) -> bool {
    name.as_bytes().ends_with(b".lock")
}

/// Skip volatile per-worktree stat caches at `worktrees/<name>/index` just as
/// the root `index` is skipped (decision 0164 ruling 4), so a timestamp-only
/// refresh in a linked worktree does not trip the primary checkout's guard.
fn is_nested_worktree_index(rel: &Path, name: &OsStr) -> bool {
    if name.as_bytes() != b"index" {
        return false;
    }
    let mut parts = rel.components();
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(Component::Normal(top)), Some(Component::Normal(_)), None)
            if top.as_bytes() == b"worktrees"
    )
}

fn is_skipped_top_level(name: &OsStr, extra_skips: &[&str]) -> bool {
    let bytes = name.as_bytes();
    is_git_lock_name(name)
        || GIT_READ_VOLATILE_ENTRIES
            .iter()
            .chain(extra_skips.iter())
            .any(|entry| bytes == entry.as_bytes())
}

fn walk_git_dir(
    base: &Path,
    extra_top_skips: &[&str],
    make_key: fn(PathBuf) -> SnapshotKey,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    for name in sorted_dir_names(base)? {
        if is_skipped_top_level(&name, extra_top_skips) {
            continue;
        }
        let rel = PathBuf::from(&name);
        record_git_entry(&base.join(&name), make_key, &rel, true, entries)?;
    }
    Ok(())
}

fn snapshot_primary_git_dir(
    git_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    walk_git_dir(git_dir, &[], SnapshotKey::GitWorktree, entries)
}

fn record_worktree_head(
    git_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<Option<Vec<u8>>, SnapshotError> {
    let head_path = git_dir.join("HEAD");
    let Some(meta) = optional_symlink_metadata(&head_path)? else {
        return Ok(None);
    };
    record_worktree_head_meta(&head_path, &meta, entries)
}

pub(super) fn record_worktree_head_meta(
    head_path: &Path,
    meta: &fs::Metadata,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<Option<Vec<u8>>, SnapshotError> {
    if meta.file_type().is_file() {
        let Some((bytes, mode)) = read_optional_regular_file_with_mode(head_path)? else {
            return Ok(None);
        };
        entries.insert(
            SnapshotKey::GitWorktree(PathBuf::from("HEAD")),
            EntryDigest::Regular {
                sha256: sha256_slice(&bytes),
                mode,
            },
        );
        return Ok(parse_symref_target(&bytes));
    }
    let key = SnapshotKey::GitWorktree;
    record_git_entry(head_path, key, Path::new("HEAD"), false, entries)?;
    Ok(None)
}

fn snapshot_linked_worktree_git(
    git_dir: &Path,
    common_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let symref = record_worktree_head(git_dir, entries)?;
    let skips = &LINKED_WORKTREE_SKIP_ENTRIES;
    walk_git_dir(git_dir, skips, SnapshotKey::GitWorktree, entries)?;
    if let Some(refname) = symref {
        if let Some(target) = resolve_linked_branch_ref(git_dir, common_dir, &refname)? {
            entries.insert(
                SnapshotKey::GitBranchRef(refname),
                EntryDigest::Regular {
                    sha256: sha256_slice(&target),
                    mode: 0,
                },
            );
        }
    }
    walk_git_dir(
        common_dir,
        &LINKED_COMMON_SKIP_ENTRIES,
        SnapshotKey::GitCommon,
        entries,
    )
}

fn record_git_entry(
    abs: &Path,
    make_key: fn(PathBuf) -> SnapshotKey,
    rel: &Path,
    recurse: bool,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let Some(meta) = optional_symlink_metadata(abs)? else {
        return Ok(());
    };
    record_git_entry_meta(abs, &meta, make_key, rel, recurse, entries)
}

pub(super) fn record_git_entry_meta(
    abs: &Path,
    meta: &fs::Metadata,
    make_key: fn(PathBuf) -> SnapshotKey,
    rel: &Path,
    recurse: bool,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    if meta.file_type().is_dir() {
        let children = if recurse {
            let Some(children) = optional_sorted_dir_names(abs)? else {
                return Ok(());
            };
            children
        } else {
            Vec::new()
        };
        entries.insert(
            make_key(rel.to_path_buf()),
            EntryDigest::Directory {
                mode: meta.permissions().mode() & PERM_MODE_MASK,
            },
        );
        for name in children {
            if is_git_lock_name(&name) || is_nested_worktree_index(rel, &name) {
                continue;
            }
            record_git_entry(&abs.join(&name), make_key, &rel.join(&name), true, entries)?;
        }
    } else if let Some(digest) = optional_hash_entry(abs, meta)? {
        entries.insert(make_key(rel.to_path_buf()), digest);
    }
    Ok(())
}

#[cfg(test)]
#[path = "git_coverage_tests.rs"]
mod coverage_c_tests;
