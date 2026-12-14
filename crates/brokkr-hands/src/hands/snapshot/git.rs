//! Git-integrity metadata snapshotting for primary checkouts, symlinked `.git`
//! directories or gitfiles, and linked git worktrees (#1570).
//!
//! All `gitdir:`, `commondir`, `HEAD` symbolic ref, and `packed-refs` paths and
//! ref names are parsed from raw bytes via [`OsStr::from_bytes`] so non-UTF-8
//! paths and branch names are preserved losslessly without `from_utf8_lossy`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

use super::{
    hash_entry, io_err, optional_symlink_metadata, read_optional_loose_ref_bytes,
    read_optional_regular_file_bytes, read_optional_regular_file_with_mode,
    read_regular_file_with_mode, sha256_slice, sorted_dir_names, EntryDigest, SnapshotError,
    SnapshotKey, PERM_MODE_MASK,
};

/// Maximum number of symbolic-ref hops followed before failing closed on a
/// cycle or excessive indirection depth (#1570).
const MAX_SYMREF_DEPTH: usize = 16;

/// Integrity-critical files inside a primary `.git` directory watched for
/// read-only seat mutations (`git reset --soft`, `git config`,
/// `.git/info/exclude`, etc.).
const GIT_INTEGRITY_FILES: [&str; 4] = ["HEAD", "packed-refs", "config", "info/exclude"];

/// Integrity-critical directories inside a primary `.git` directory watched
/// recursively for read-only seat mutations (ref moves, planted hooks, etc.).
const GIT_INTEGRITY_DIRS: [&str; 2] = ["refs", "hooks"];

/// Per-worktree files watched in a linked worktree's gitdir beside `HEAD` and
/// `commondir`.
const WORKTREE_INTEGRITY_FILES: [&str; 1] = ["config.worktree"];

/// Shared common-dir files watched for a linked worktree (never common `HEAD`
/// or unrelated sibling `refs/`).
const COMMON_INTEGRITY_FILES: [&str; 2] = ["config", "info/exclude"];

/// Shared common-dir directories watched recursively for a linked worktree.
const COMMON_INTEGRITY_DIRS: [&str; 1] = ["hooks"];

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
    git_dirs: Option<(&Path, &Path)>,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    match git_dirs {
        Some((git_dir, common_dir)) => {
            snapshot_local_dot_git_pointer(workdir, entries)?;
            snapshot_explicit_git_dirs(git_dir, common_dir, entries)
        }
        None => snapshot_local_dot_git(workdir, entries),
    }
}

fn snapshot_local_dot_git_pointer(
    workdir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let dot_git = workdir.join(".git");
    let Some(meta) = optional_symlink_metadata(&dot_git)? else {
        return Ok(());
    };
    if meta.file_type().is_dir() {
        return Ok(());
    }
    entries.insert(
        SnapshotKey::Workspace(PathBuf::from(".git")),
        hash_entry(&dot_git, &meta)?,
    );
    if meta.file_type().is_symlink() {
        if let Some((resolved, target_meta)) = symlink_regular_target(&dot_git)? {
            entries.insert(
                SnapshotKey::GitLinkTarget,
                hash_entry(&resolved, &target_meta)?,
            );
        }
    }
    Ok(())
}

fn symlink_regular_target(
    dot_git: &Path,
) -> Result<Option<(PathBuf, fs::Metadata)>, SnapshotError> {
    let Ok(resolved) = fs::canonicalize(dot_git) else {
        return Ok(None);
    };
    let target_meta = io_err(&resolved, fs::symlink_metadata(&resolved))?;
    Ok(target_meta
        .file_type()
        .is_file()
        .then_some((resolved, target_meta)))
}

fn snapshot_explicit_git_dirs(
    git_dir: &Path,
    common_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    if let Some(resolved_common) = resolve_commondir(git_dir, entries)? {
        return snapshot_linked_worktree_git(git_dir, &resolved_common, entries);
    }
    if same_git_dir(git_dir, common_dir) {
        snapshot_primary_git_dir(git_dir, entries)
    } else {
        snapshot_linked_worktree_git(git_dir, common_dir, entries)
    }
}

fn same_git_dir(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (fs::canonicalize(a), fs::canonicalize(b)),
            (Ok(ca), Ok(cb)) if ca == cb
        )
}

fn snapshot_local_dot_git(
    workdir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let dot_git = workdir.join(".git");
    let Some(meta) = optional_symlink_metadata(&dot_git)? else {
        return Ok(());
    };
    if meta.file_type().is_dir() {
        return snapshot_primary_git_dir(&dot_git, entries);
    }
    if meta.file_type().is_file() {
        let (bytes, mode) = read_regular_file_with_mode(&dot_git)?;
        entries.insert(
            SnapshotKey::Workspace(PathBuf::from(".git")),
            EntryDigest::Regular {
                sha256: sha256_slice(&bytes),
                mode,
            },
        );
        return snapshot_gitfile_bytes(workdir, &bytes, entries);
    }
    entries.insert(
        SnapshotKey::Workspace(PathBuf::from(".git")),
        hash_entry(&dot_git, &meta)?,
    );
    if meta.file_type().is_symlink() {
        snapshot_symlinked_dot_git(workdir, &dot_git, entries)?;
    }
    Ok(())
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
    let target_meta = io_err(&resolved, fs::symlink_metadata(&resolved))?;
    if target_meta.file_type().is_dir() {
        return snapshot_resolved_git_dir(&resolved, entries);
    }
    if target_meta.file_type().is_file() {
        let (bytes, mode) = read_regular_file_with_mode(&resolved)?;
        entries.insert(
            SnapshotKey::GitLinkTarget,
            EntryDigest::Regular {
                sha256: sha256_slice(&bytes),
                mode,
            },
        );
        return snapshot_gitfile_bytes(workdir, &bytes, entries);
    }
    Ok(())
}

fn snapshot_resolved_git_dir(
    git_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    if let Some(common_dir) = resolve_commondir(git_dir, entries)? {
        snapshot_linked_worktree_git(git_dir, &common_dir, entries)
    } else {
        snapshot_primary_git_dir(git_dir, entries)
    }
}

fn strip_line_ending(mut bytes: &[u8]) -> &[u8] {
    while let Some(&b'\n' | &b'\r') = bytes.last() {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

pub(super) fn parse_gitdir_bytes(workdir: &Path, bytes: &[u8]) -> Option<PathBuf> {
    let target = strip_line_ending(bytes).strip_prefix(b"gitdir: ")?;
    if target.is_empty() {
        return None;
    }
    let path = PathBuf::from(OsStr::from_bytes(target));
    let resolved = if path.is_absolute() {
        path
    } else {
        workdir.join(path)
    };
    resolved.is_dir().then_some(resolved)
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
    Ok((resolved.is_dir() && resolved != git_dir).then_some(resolved))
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

fn record_git_entries(
    base: &Path,
    rels: &[&str],
    make_key: fn(PathBuf) -> SnapshotKey,
    recurse: bool,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    for rel in rels {
        let abs = base.join(rel);
        record_git_entry(&abs, make_key, Path::new(rel), recurse, entries)?;
    }
    Ok(())
}

fn snapshot_primary_git_dir(
    git_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let k = SnapshotKey::GitWorktree;
    record_git_entries(git_dir, &GIT_INTEGRITY_FILES, k, false, entries)?;
    record_git_entries(git_dir, &GIT_INTEGRITY_DIRS, k, true, entries)
}

fn record_worktree_head(
    git_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<Option<Vec<u8>>, SnapshotError> {
    let head_path = git_dir.join("HEAD");
    let Some(meta) = optional_symlink_metadata(&head_path)? else {
        return Ok(None);
    };
    if meta.file_type().is_file() {
        let (bytes, mode) = read_regular_file_with_mode(&head_path)?;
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
    record_git_entry(&head_path, key, Path::new("HEAD"), false, entries)?;
    Ok(None)
}

fn snapshot_linked_worktree_git(
    git_dir: &Path,
    common_dir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let symref = record_worktree_head(git_dir, entries)?;
    let wt_key = SnapshotKey::GitWorktree;
    record_git_entries(git_dir, &WORKTREE_INTEGRITY_FILES, wt_key, false, entries)?;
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
    let k = SnapshotKey::GitCommon;
    record_git_entries(common_dir, &COMMON_INTEGRITY_FILES, k, false, entries)?;
    record_git_entries(common_dir, &COMMON_INTEGRITY_DIRS, k, true, entries)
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
    if meta.file_type().is_dir() {
        entries.insert(
            make_key(rel.to_path_buf()),
            EntryDigest::Directory {
                mode: meta.permissions().mode() & PERM_MODE_MASK,
            },
        );
        if recurse {
            for name in sorted_dir_names(abs)? {
                record_git_entry(&abs.join(&name), make_key, &rel.join(&name), true, entries)?;
            }
        }
    } else {
        entries.insert(make_key(rel.to_path_buf()), hash_entry(abs, &meta)?);
    }
    Ok(())
}
