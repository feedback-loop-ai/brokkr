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

/// Canonical paths fixed when the read-only guard arms (decision 0164).
#[derive(Debug)]
pub struct SnapshotGitScope {
    workdir: PathBuf,
    checkout: Option<CheckoutGit>,
}

#[derive(Debug)]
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

fn snapshot_local_dot_git_pointer(
    workdir: &Path,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let dot_git = workdir.join(".git");
    let Some(meta) = optional_symlink_metadata(&dot_git)? else {
        return Ok(());
    };
    let digest = if meta.is_dir() {
        EntryDigest::GitMarkerDirectory {
            mode: meta.permissions().mode() & PERM_MODE_MASK,
            bounds_discovery: crate::hands::has_local_git(workdir),
        }
    } else {
        hash_entry(&dot_git, &meta)?
    };
    if meta.is_symlink() {
        if let Some((resolved, target_meta)) = symlink_regular_target(&dot_git)? {
            entries.insert(
                SnapshotKey::GitMarkerTarget(dot_git.clone()),
                hash_entry(&resolved, &target_meta)?,
            );
        }
    }
    entries.insert(SnapshotKey::GitMarker(dot_git), digest);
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
    if let Some(common_dir) = resolve_commondir(git_dir, entries)?
        .filter(|resolved| resolved.is_dir() && resolved != git_dir)
    {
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
