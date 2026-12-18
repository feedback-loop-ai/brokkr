//! Deterministic workspace tree SHA-256 snapshotting for read-only seat
//! confinement under `boundary: container` (decision 0142 ruling 4;
//! #1570).
//!
//! Snapshots walk the workspace filesystem tree directly (never filtering
//! through `git ls-files --exclude-standard`), recording the checkout root
//! directory mode and every non-excluded directory mode (including ancestors
//! of excluded subtrees), regular files (content hash and full Unix mode bits
//! `mode & 0o7777`), symlinks (by target without following), and non-regular
//! entries (FIFOs, sockets, devices) via `symlink_metadata` without blocking
//! `File::open`. Regular files (including `.git` and `commondir` pointers,
//! `HEAD`, and `packed-refs`) are opened with `O_NONBLOCK | O_NOFOLLOW` and
//! re-verified via `file.metadata()?.file_type().is_file()` to close any
//! FIFO-swap TOCTOU window.
//!
//! Workspace entries and Git-integrity entries live in separate typed
//! [`SnapshotKey`] namespaces so tracked files literally named
//! `.git-worktree/...` or `.git-common/...` can never collide with Git
//! metadata. Only top-level `.git` (snapshotted separately for integrity-
//! critical metadata) and caller-configured active scratch/state subtrees
//! passed in `extra_excludes` are skipped from the general walk.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};
use thiserror::Error;

mod git;
use git::snapshot_git_integrity;
#[cfg(test)]
use git::{find_packed_ref_oid, is_per_worktree_ref, parse_gitdir_bytes, parse_symref_target};
pub use git::{parse_gitfile_target, SnapshotGitScope};

/// Permission bits masked onto regular files, directories, and special files
/// (user/group/other rwx + setuid/setgid/sticky).
const PERM_MODE_MASK: u32 = 0o7777;

/// Refusal when a workspace tree snapshot cannot be taken. Callers must fail
/// closed rather than admitting a read-only seat without a proven snapshot.
#[derive(Debug, Error)]
pub enum SnapshotError {
    #[error("workspace snapshot root {} is not a directory", path.display())]
    NotADirectory { path: PathBuf },
    #[error("workspace snapshot entry {} ceased to be a regular file before read", path.display())]
    NotRegularFile { path: PathBuf },
    #[error(
        "read-only guard refused because extensions.worktreeConfig is enabled at {}",
        path.display()
    )]
    WorktreeConfigEnabled { path: PathBuf },
    #[error(transparent)]
    Pin(#[from] crate::hands::GitPinError),
    #[error("workspace snapshot I/O failure at {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn io_err<T>(path: &Path, result: std::io::Result<T>) -> Result<T, SnapshotError> {
    match result {
        Ok(value) => Ok(value),
        Err(source) => Err(SnapshotError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Typed key separating real workspace paths from Git-integrity entries so
/// tracked files literally named `.git-worktree/...` or `.git-common/...` can
/// never collide with or be overwritten by Git metadata (#1570).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SnapshotKey {
    /// Entry inside the checkout tree (empty path denotes the checkout root).
    Workspace(PathBuf),
    /// Integrity-critical entry inside a primary `.git` directory or linked
    /// worktree's per-worktree gitdir.
    GitWorktree(PathBuf),
    /// Integrity-critical entry inside a linked worktree's shared `commondir`.
    GitCommon(PathBuf),
    /// Resolved target of a linked worktree's own branch ref (chained symrefs
    /// plus final loose or `packed-refs` OID bytes), keyed by raw initial ref
    /// bytes so loose-to-packed transitions with the same OID produce no diff.
    GitBranchRef(Vec<u8>),
    /// External regular gitfile targeted by a symlinked top-level `.git`.
    GitLinkTarget,
    /// Entry named `.git` on the discovery path to the checkout.
    GitMarker(PathBuf),
}

impl SnapshotKey {
    fn digest_parts(&self) -> (&'static str, &[u8]) {
        match self {
            SnapshotKey::Workspace(rel) => ("ws", rel.as_os_str().as_bytes()),
            SnapshotKey::GitWorktree(rel) => ("git-wt", rel.as_os_str().as_bytes()),
            SnapshotKey::GitCommon(rel) => ("git-common", rel.as_os_str().as_bytes()),
            SnapshotKey::GitBranchRef(refname) => ("git-ref", refname.as_slice()),
            SnapshotKey::GitLinkTarget => ("git-link", b".git".as_slice()),
            SnapshotKey::GitMarker(path) => ("git-marker", path.as_os_str().as_bytes()),
        }
    }

    fn display_path(&self) -> PathBuf {
        match self {
            SnapshotKey::Workspace(rel) if rel.as_os_str().is_empty() => PathBuf::from("."),
            SnapshotKey::Workspace(rel) if rel.as_os_str().as_bytes().starts_with(b"[") => {
                Path::new("[workspace]").join(rel)
            }
            SnapshotKey::Workspace(rel) => rel.clone(),
            SnapshotKey::GitWorktree(rel) => Path::new("[git-worktree]").join(rel),
            SnapshotKey::GitCommon(rel) => Path::new("[git-common]").join(rel),
            SnapshotKey::GitBranchRef(refname) => {
                Path::new("[git-ref]").join(OsStr::from_bytes(refname))
            }
            SnapshotKey::GitLinkTarget => PathBuf::from("[git-link]"),
            SnapshotKey::GitMarker(path) => path.clone(),
        }
    }
}

/// Closed kind vocabulary for non-regular, non-symlink filesystem entries
/// (decision 0071 ruling 3): recorded without opening the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpecialKind {
    Fifo,
    Socket,
    BlockDevice,
    CharDevice,
    Other,
}

fn special_kind_from_flags(flags: [bool; 4]) -> SpecialKind {
    match flags {
        [true, _, _, _] => SpecialKind::Fifo,
        [_, true, _, _] => SpecialKind::Socket,
        [_, _, true, _] => SpecialKind::BlockDevice,
        [_, _, _, true] => SpecialKind::CharDevice,
        _ => SpecialKind::Other,
    }
}

fn special_kind(file_type: fs::FileType) -> SpecialKind {
    special_kind_from_flags([
        file_type.is_fifo(),
        file_type.is_socket(),
        file_type.is_block_device(),
        file_type.is_char_device(),
    ])
}

impl SpecialKind {
    fn tag(self) -> &'static str {
        match self {
            SpecialKind::Fifo => "fifo",
            SpecialKind::Socket => "socket",
            SpecialKind::BlockDevice => "block",
            SpecialKind::CharDevice => "char",
            SpecialKind::Other => "special",
        }
    }
}

/// Content-addressed fingerprint of one relative workspace entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EntryDigest {
    Regular {
        sha256: String,
        mode: u32,
    },
    Directory {
        mode: u32,
    },
    GitDirectory {
        canonical: PathBuf,
    },
    GitMarkerDirectory {
        mode: u32,
        bounds_discovery: bool,
        device: u64,
        inode: u64,
    },
    GitMarkerFile {
        sha256: String,
        mode: u32,
        device: u64,
        inode: u64,
    },
    Symlink {
        target_sha256: String,
    },
    Special {
        kind: SpecialKind,
        mode: u32,
        rdev: u64,
    },
}

impl EntryDigest {
    fn tag(&self) -> &'static str {
        match self {
            EntryDigest::Regular { .. } => "file",
            EntryDigest::Directory { .. } => "dir",
            EntryDigest::GitDirectory { .. } => "git-dir",
            EntryDigest::GitMarkerDirectory { .. } => "git-marker-dir",
            EntryDigest::GitMarkerFile { .. } => "git-marker-file",
            EntryDigest::Symlink { .. } => "link",
            EntryDigest::Special { kind, .. } => kind.tag(),
        }
    }

    fn write_digest(&self, hasher: &mut Sha256) {
        match self {
            EntryDigest::Regular { sha256, mode } => {
                hasher.update(format!("{mode:04o}:{sha256}").as_bytes());
            }
            EntryDigest::Directory { mode } => {
                hasher.update(format!("{mode:04o}").as_bytes());
            }
            EntryDigest::GitDirectory { canonical } => {
                hasher.update(canonical.as_os_str().as_bytes());
            }
            EntryDigest::GitMarkerDirectory {
                mode,
                bounds_discovery,
                device,
                inode,
            } => {
                hasher.update(format!("{mode:04o}:{bounds_discovery}:{device}:{inode}").as_bytes());
            }
            EntryDigest::GitMarkerFile {
                sha256,
                mode,
                device,
                inode,
            } => {
                hasher.update(format!("{mode:04o}:{sha256}:{device}:{inode}").as_bytes());
            }
            EntryDigest::Symlink { target_sha256 } => hasher.update(target_sha256.as_bytes()),
            EntryDigest::Special { mode, rdev, .. } => {
                hasher.update(format!("{mode:04o}:{rdev}").as_bytes());
            }
        }
    }
}

/// Deterministic SHA-256 snapshot of a workspace tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSnapshot {
    pub root_sha256: String,
    pub(crate) entries: BTreeMap<SnapshotKey, EntryDigest>,
}

/// Observed workspace mutation between a before- and after-snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeMutation {
    pub added: Vec<PathBuf>,
    pub modified: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
    pub before_sha256: String,
    pub after_sha256: String,
}

impl TreeMutation {
    /// Every mutated relative path across `added`, `modified`, and `removed`,
    /// sorted and deduplicated.
    pub fn all_paths(&self) -> Vec<&Path> {
        let mut set: BTreeSet<&Path> = BTreeSet::new();
        set.extend(self.added.iter().map(PathBuf::as_path));
        set.extend(self.modified.iter().map(PathBuf::as_path));
        set.extend(self.removed.iter().map(PathBuf::as_path));
        set.into_iter().collect()
    }
}

impl fmt::Display for TreeMutation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let head = format!(
            "read-only seat under `container` boundary mutated the workspace tree (before sha256={}, after sha256={}",
            self.before_sha256, self.after_sha256
        );
        f.write_str(&head)?;
        write_paths(f, "added", &self.added)?;
        write_paths(f, "modified", &self.modified)?;
        write_paths(f, "removed", &self.removed)?;
        f.write_str(")")
    }
}

fn write_paths(f: &mut fmt::Formatter<'_>, label: &str, paths: &[PathBuf]) -> fmt::Result {
    if paths.is_empty() {
        return Ok(());
    }
    let joined: Vec<String> = paths
        .iter()
        .take(10)
        .map(|p| p.display().to_string())
        .collect();
    let suffix = if paths.len() > 10 {
        format!(", ... ({} total)", paths.len())
    } else {
        String::new()
    };
    write!(f, "; {label}: [{}]{suffix}", joined.join(", "))
}

impl WorkspaceSnapshot {
    /// Compare `self` (before) against `after`. Returns `None` if and only if
    /// both the root digest and every entry match identically.
    pub fn diff(&self, after: &WorkspaceSnapshot) -> Option<TreeMutation> {
        if self.entries == after.entries {
            return None;
        }
        let mut added = Vec::new();
        let mut modified = Vec::new();
        let mut removed = Vec::new();
        for (key, before_entry) in &self.entries {
            match after.entries.get(key) {
                None => removed.push(key.display_path()),
                Some(after_entry) if after_entry != before_entry => {
                    modified.push(key.display_path());
                }
                Some(_) => {}
            }
        }
        for key in after.entries.keys() {
            if !self.entries.contains_key(key) {
                added.push(key.display_path());
            }
        }
        Some(TreeMutation {
            added,
            modified,
            removed,
            before_sha256: self.root_sha256.clone(),
            after_sha256: after.root_sha256.clone(),
        })
    }
}

/// Whether `rel` is top-level `.git` (snapshotted separately for `.git`
/// integrity) or lies under one of the caller-configured `extra_excludes`.
/// Nested `.git` entries inside submodules or nested repos are NOT excluded
/// because only the first normal component is inspected.
pub(crate) fn is_excluded_rel(rel: &Path, extra_excludes: &[PathBuf]) -> bool {
    let is_top_git =
        rel.components().next() == Some(Component::Normal(std::ffi::OsStr::new(".git")));
    is_top_git || extra_excludes.iter().any(|prefix| rel.starts_with(prefix))
}

fn normalize_excludes(
    workdir: &Path,
    resolved_root: &Path,
    extra_excludes: &[&Path],
) -> Vec<PathBuf> {
    let mut rel_excludes = Vec::new();
    for exclude in extra_excludes {
        let candidate = if let Ok(rel) = exclude.strip_prefix(workdir) {
            Some(rel.to_path_buf())
        } else if let Ok(canon) = fs::canonicalize(exclude) {
            canon
                .strip_prefix(resolved_root)
                .ok()
                .map(Path::to_path_buf)
        } else if exclude.is_relative() {
            Some(exclude.to_path_buf())
        } else {
            None
        };
        if let Some(rel) = candidate.filter(|p| !p.as_os_str().is_empty()) {
            rel_excludes.push(rel);
        }
    }
    rel_excludes
}

/// Take a deterministic SHA-256 snapshot of every file, directory, symlink,
/// special file, and `.git` integrity entry in `workdir`, excluding nothing
/// beyond top-level `.git`'s non-integrity internals.
pub fn snapshot_workspace(workdir: &Path) -> Result<WorkspaceSnapshot, SnapshotError> {
    snapshot_workspace_excluding(workdir, &[])
}

/// [`snapshot_workspace`] with explicit caller-configured workspace-relative or
/// absolute active scratch/state exclusions.
pub fn snapshot_workspace_excluding(
    workdir: &Path,
    extra_excludes: &[&Path],
) -> Result<WorkspaceSnapshot, SnapshotError> {
    snapshot_workspace_with_ledger(workdir, extra_excludes, None)
}

/// Snapshot with a workspace-relative run ledger file and its directory entry
/// exempted. The walk still visits the directory and hashes every other entry.
pub fn snapshot_workspace_with_ledger(
    workdir: &Path,
    extra_excludes: &[&Path],
    ledger: Option<&Path>,
) -> Result<WorkspaceSnapshot, SnapshotError> {
    snapshot_workspace_with_git_dirs(workdir, extra_excludes, ledger, None)
}

/// Snapshot with an optional run ledger exemption and an armed Git scope
/// (decisions 0142 ruling 4, 0162 ruling 4 and 0164). Without a scope it
/// inspects only the workspace's local Git metadata.
pub fn snapshot_workspace_with_git_dirs(
    workdir: &Path,
    extra_excludes: &[&Path],
    ledger: Option<&Path>,
    git_scope: Option<&SnapshotGitScope>,
) -> Result<WorkspaceSnapshot, SnapshotError> {
    if !workdir.is_dir() {
        return Err(SnapshotError::NotADirectory {
            path: workdir.to_path_buf(),
        });
    }
    let resolved_root = io_err(workdir, fs::canonicalize(workdir))?;
    let rel_excludes = normalize_excludes(workdir, &resolved_root, extra_excludes);
    let mut entries = BTreeMap::new();
    let root_meta = io_err(workdir, fs::metadata(workdir))?;
    entries.insert(
        SnapshotKey::Workspace(PathBuf::new()),
        EntryDigest::Directory {
            mode: root_meta.permissions().mode() & PERM_MODE_MASK,
        },
    );
    walk_dir(workdir, Path::new(""), &rel_excludes, ledger, &mut entries)?;
    snapshot_git_integrity(&resolved_root, git_scope, &mut entries)?;
    let root_sha256 = compute_root_sha256(&entries);
    Ok(WorkspaceSnapshot {
        root_sha256,
        entries,
    })
}

fn sorted_dir_names(dir_path: &Path) -> Result<Vec<std::ffi::OsString>, SnapshotError> {
    let read = io_err(dir_path, fs::read_dir(dir_path))?;
    let mut children = Vec::new();
    for entry in read {
        let entry = io_err(dir_path, entry)?;
        children.push(entry.file_name());
    }
    children.sort();
    Ok(children)
}

/// The one workspace tree traversal: every entry not excluded by the top-level
/// `.git` rule or `extra_excludes`, calling `visit` and descending only when
/// `visit` says to and `skip_dir` does not skip the directory. Both the
/// snapshot walk and the nested `.git` walk use this, so there is one walker.
fn walk_workspace(
    root: &Path,
    rel: &Path,
    extra_excludes: &[PathBuf],
    skip_dir: &mut dyn FnMut(&Path, &Path) -> bool,
    visit: &mut dyn FnMut(&Path, &Path, &fs::Metadata) -> Result<bool, SnapshotError>,
) -> Result<(), SnapshotError> {
    let dir_path = if rel.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    for name in sorted_dir_names(&dir_path)? {
        let child_rel = rel.join(&name);
        if is_excluded_rel(&child_rel, extra_excludes) {
            continue;
        }
        let child_abs = root.join(&child_rel);
        let meta = io_err(&child_abs, fs::symlink_metadata(&child_abs))?;
        if meta.file_type().is_dir() && skip_dir(&child_abs, &child_rel) {
            continue;
        }
        let descend = visit(&child_abs, &child_rel, &meta)?;
        if meta.file_type().is_dir() && descend {
            walk_workspace(root, &child_rel, extra_excludes, skip_dir, visit)?;
        }
    }
    Ok(())
}

fn walk_dir(
    root: &Path,
    rel: &Path,
    extra_excludes: &[PathBuf],
    ledger: Option<&Path>,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    let mut visit = |child_abs: &Path, child_rel: &Path, meta: &fs::Metadata| {
        if meta.file_type().is_dir() {
            if ledger.and_then(Path::parent) != Some(child_rel) {
                entries.insert(
                    SnapshotKey::Workspace(child_rel.to_path_buf()),
                    EntryDigest::Directory {
                        mode: meta.permissions().mode() & PERM_MODE_MASK,
                    },
                );
            }
        } else if ledger != Some(child_rel) || !meta.is_file() {
            let digest = hash_entry(child_abs, meta)?;
            entries.insert(SnapshotKey::Workspace(child_rel.to_path_buf()), digest);
        }
        Ok(true)
    };
    walk_workspace(root, rel, extra_excludes, &mut |_, _| false, &mut visit)
}

/// Every nested `.git` entry below `workdir`, never the top-level `.git`,
/// found through the one workspace walker. `skip_dir` is Git's own answer to
/// whether it descends into a directory (ignored build trees).
pub(crate) fn nested_git_paths(
    workdir: &Path,
    skip_dir: &mut dyn FnMut(&Path, &Path) -> bool,
) -> Result<Vec<PathBuf>, crate::hands::GitPinError> {
    let mut nested = Vec::new();
    let mut visit = |child_abs: &Path, child_rel: &Path, _meta: &fs::Metadata| {
        if child_rel.file_name() == Some(OsStr::new(".git")) {
            nested.push(child_abs.to_path_buf());
            return Ok(false);
        }
        Ok(true)
    };
    walk_workspace(workdir, Path::new(""), &[], skip_dir, &mut visit).map_err(
        |error| match error {
            SnapshotError::Io { path, source } => crate::hands::GitPinError::Io {
                path,
                kind: source.kind(),
                detail: source.to_string(),
            },
            SnapshotError::Pin(error) => error,
            other => crate::hands::GitPinError::Refused {
                path: workdir.to_path_buf(),
                detail: other.to_string(),
            },
        },
    )?;
    nested.sort();
    Ok(nested)
}

fn optional_symlink_metadata(path: &Path) -> Result<Option<fs::Metadata>, SnapshotError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(source) => Err(SnapshotError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn hash_entry(abs: &Path, meta: &fs::Metadata) -> Result<EntryDigest, SnapshotError> {
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let target = io_err(abs, fs::read_link(abs))?;
        return Ok(EntryDigest::Symlink {
            target_sha256: sha256_slice(target.as_os_str().as_bytes()),
        });
    }
    let mode = meta.permissions().mode() & PERM_MODE_MASK;
    if file_type.is_file() {
        let sha256 = sha256_file(abs)?;
        return Ok(EntryDigest::Regular { sha256, mode });
    }
    Ok(EntryDigest::Special {
        kind: special_kind(file_type),
        mode,
        rdev: meta.rdev(),
    })
}

fn sha256_slice(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Open a path with `O_NONBLOCK | O_NOFOLLOW` and read its descriptor metadata
/// without blocking on FIFOs or following symlinks (#1570).
fn open_no_follow(path: &Path) -> Result<(fs::File, fs::Metadata), SnapshotError> {
    let file = io_err(
        path,
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path),
    )?;
    let meta = io_err(path, file.metadata())?;
    Ok((file, meta))
}

/// Open a regular file with `O_NONBLOCK | O_NOFOLLOW` and re-verify via
/// `file.metadata()?.file_type().is_file()` before reading so swapping a
/// regular file for a FIFO or symlink between `symlink_metadata` and open can
/// never block indefinitely or follow an attacker symlink (#1570).
fn open_regular_file(path: &Path) -> Result<(fs::File, fs::Metadata), SnapshotError> {
    let (file, meta) = open_no_follow(path)?;
    if !meta.file_type().is_file() {
        return Err(SnapshotError::NotRegularFile {
            path: path.to_path_buf(),
        });
    }
    Ok((file, meta))
}

fn read_regular_file_with_mode(path: &Path) -> Result<(Vec<u8>, u32), SnapshotError> {
    let (mut file, meta) = open_regular_file(path)?;
    let mut bytes = Vec::new();
    io_err(path, file.read_to_end(&mut bytes))?;
    Ok((bytes, meta.permissions().mode() & PERM_MODE_MASK))
}

fn read_optional_file(
    path: &Path,
    skip_dir: bool,
) -> Result<Option<(Vec<u8>, u32)>, SnapshotError> {
    let (mut file, meta) = match open_no_follow(path) {
        Ok(opened) => opened,
        Err(SnapshotError::Io { source, .. }) if source.kind() == ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(err) => return Err(err),
    };
    if skip_dir && meta.file_type().is_dir() {
        return Ok(None);
    }
    if !meta.file_type().is_file() {
        return Err(SnapshotError::NotRegularFile {
            path: path.to_path_buf(),
        });
    }
    let mut bytes = Vec::new();
    io_err(path, file.read_to_end(&mut bytes))?;
    Ok(Some((bytes, meta.permissions().mode() & PERM_MODE_MASK)))
}

fn read_optional_regular_file_with_mode(
    path: &Path,
) -> Result<Option<(Vec<u8>, u32)>, SnapshotError> {
    read_optional_file(path, false)
}

fn read_optional_regular_file_bytes(path: &Path) -> Result<Option<Vec<u8>>, SnapshotError> {
    Ok(read_optional_file(path, false)?.map(|(bytes, _)| bytes))
}

fn read_optional_loose_ref_bytes(path: &Path) -> Result<Option<Vec<u8>>, SnapshotError> {
    Ok(read_optional_file(path, true)?.map(|(bytes, _)| bytes))
}

fn sha256_file(path: &Path) -> Result<String, SnapshotError> {
    let (mut file, _) = open_regular_file(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16384];
    loop {
        let read = io_err(path, file.read(&mut buf))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn compute_root_sha256(entries: &BTreeMap<SnapshotKey, EntryDigest>) -> String {
    let mut hasher = Sha256::new();
    for (key, entry) in entries {
        let (ns, raw_key) = key.digest_parts();
        hasher.update(ns.as_bytes());
        hasher.update(b"\0");
        hasher.update(raw_key);
        hasher.update(b"\0");
        hasher.update(entry.tag().as_bytes());
        hasher.update(b"\0");
        entry.write_digest(&mut hasher);
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests;
