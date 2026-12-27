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
//! Entries that vanish (`ErrorKind::NotFound`) between directory listing and
//! inspection/read (for example a background `git maintenance` removing
//! `maintenance.lock` mid-walk, #1692; decision 0181) are treated as absent
//! rather than failing the snapshot. Listing the checkout root itself, type
//! swaps (`NotRegularFile`, `ELOOP`, `ENOTDIR`, `EINVAL`), all other I/O
//! errors, and cross-snapshot disappearance still fail closed.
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

use rustix::fs::{Dir, Mode, OFlags};
use sha2::{Digest, Sha256};
use thiserror::Error;

mod git;
pub use crate::hands::git::route::parse_gitfile_target;
use git::snapshot_git_integrity;
pub use git::SnapshotGitScope;
#[cfg(test)]
use git::{
    find_packed_ref_oid, is_per_worktree_ref, parse_gitdir_bytes, parse_symref_target,
    record_git_entry_meta, record_worktree_head_meta, snapshot_dot_git_meta,
    snapshot_symlinked_dot_git_target, snapshot_symlinked_dot_git_target_meta,
};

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

fn ignore_not_found<T>(result: Result<T, SnapshotError>) -> Result<Option<T>, SnapshotError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(SnapshotError::Io { source, .. }) if source.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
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
    let ctx = WalkContext {
        root: workdir,
        extra_excludes: &rel_excludes,
        ledger,
    };
    let root_children = sorted_dir_names(workdir)?;
    walk_dir_entries(&ctx, Path::new(""), root_children, &mut entries)?;
    snapshot_git_integrity(&resolved_root, git_scope, &mut entries)?;
    let root_sha256 = compute_root_sha256(&entries);
    Ok(WorkspaceSnapshot {
        root_sha256,
        entries,
    })
}

struct WalkContext<'a> {
    root: &'a Path,
    extra_excludes: &'a [PathBuf],
    ledger: Option<&'a Path>,
}

const ROOT_DIR_OPEN_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);
const CHILD_DIR_OPEN_FLAGS: OFlags = ROOT_DIR_OPEN_FLAGS.union(OFlags::NOFOLLOW);

fn sorted_dir_names_with_flags(
    dir_path: &Path,
    flags: OFlags,
) -> Result<Vec<std::ffi::OsString>, SnapshotError> {
    let fd = io_err(
        dir_path,
        rustix::fs::open(dir_path, flags, Mode::empty()).map_err(std::io::Error::from),
    )?;
    let dir = io_err(dir_path, Dir::new(fd).map_err(std::io::Error::from))?;
    let mut children = Vec::new();
    for entry in dir {
        let entry = io_err(dir_path, entry.map_err(std::io::Error::from))?;
        let bytes = entry.file_name().to_bytes();
        if matches!(bytes, b"." | b"..") {
            continue;
        }
        children.push(OsStr::from_bytes(bytes).to_os_string());
    }
    children.sort();
    Ok(children)
}

fn sorted_dir_names(dir_path: &Path) -> Result<Vec<std::ffi::OsString>, SnapshotError> {
    sorted_dir_names_with_flags(dir_path, ROOT_DIR_OPEN_FLAGS)
}

/// List a walked subdirectory without following symlinks (`O_RDONLY | O_DIRECTORY |
/// O_NOFOLLOW | O_CLOEXEC`) so swapping a directory mid-walk for either a dangling
/// or live symlink fails closed with `ELOOP`/`ENOTDIR`, while a truly vanished
/// directory (`ENOENT`) counts as absent (#1692; decision 0181).
fn optional_sorted_dir_names(
    dir_path: &Path,
) -> Result<Option<Vec<std::ffi::OsString>>, SnapshotError> {
    ignore_not_found(sorted_dir_names_with_flags(dir_path, CHILD_DIR_OPEN_FLAGS))
}

fn walk_dir_entries(
    ctx: &WalkContext<'_>,
    rel: &Path,
    children: Vec<std::ffi::OsString>,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    for name in children {
        let child_rel = rel.join(&name);
        if is_excluded_rel(&child_rel, ctx.extra_excludes) {
            continue;
        }
        let child_abs = ctx.root.join(&child_rel);
        let Some(meta) = optional_symlink_metadata(&child_abs)? else {
            continue;
        };
        record_workspace_entry(ctx, &child_rel, &child_abs, &meta, entries)?;
    }
    Ok(())
}

fn record_workspace_entry(
    ctx: &WalkContext<'_>,
    child_rel: &Path,
    child_abs: &Path,
    meta: &fs::Metadata,
    entries: &mut BTreeMap<SnapshotKey, EntryDigest>,
) -> Result<(), SnapshotError> {
    if meta.file_type().is_dir() {
        let Some(children) = optional_sorted_dir_names(child_abs)? else {
            return Ok(());
        };
        if ctx.ledger.and_then(Path::parent) != Some(child_rel) {
            entries.insert(
                SnapshotKey::Workspace(child_rel.to_path_buf()),
                EntryDigest::Directory {
                    mode: meta.permissions().mode() & PERM_MODE_MASK,
                },
            );
        }
        walk_dir_entries(ctx, child_rel, children, entries)?;
    } else if ctx.ledger != Some(child_rel) || !meta.is_file() {
        if let Some(digest) = optional_hash_entry(child_abs, meta)? {
            entries.insert(SnapshotKey::Workspace(child_rel.to_path_buf()), digest);
        }
    }
    Ok(())
}

fn optional_symlink_metadata(path: &Path) -> Result<Option<fs::Metadata>, SnapshotError> {
    ignore_not_found(io_err(path, fs::symlink_metadata(path)))
}

fn optional_hash_entry(
    abs: &Path,
    meta: &fs::Metadata,
) -> Result<Option<EntryDigest>, SnapshotError> {
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let Some(target) = ignore_not_found(io_err(abs, fs::read_link(abs)))? else {
            return Ok(None);
        };
        return Ok(Some(EntryDigest::Symlink {
            target_sha256: sha256_slice(target.as_os_str().as_bytes()),
        }));
    }
    let mode = meta.permissions().mode() & PERM_MODE_MASK;
    if file_type.is_file() {
        let Some(sha256) = ignore_not_found(sha256_file(abs))? else {
            return Ok(None);
        };
        return Ok(Some(EntryDigest::Regular { sha256, mode }));
    }
    Ok(Some(EntryDigest::Special {
        kind: special_kind(file_type),
        mode,
        rdev: meta.rdev(),
    }))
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

fn read_optional_file(
    path: &Path,
    skip_dir: bool,
) -> Result<Option<(Vec<u8>, u32)>, SnapshotError> {
    let Some((mut file, meta)) = ignore_not_found(open_no_follow(path))? else {
        return Ok(None);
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
