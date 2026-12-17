//! The arm-time direction manifest of a pinned Git directory and its common
//! directory (commission 1088b17 item 1): a close-time comparison over every
//! entry Git could read as configuration, a program, or a path to another
//! repository, closing the whole class at once instead of naming one file
//! per round.
//!
//! Ordinary Git worktree writes (`add`, `commit`, `reset`, `stash`,
//! `checkout`) touch only object, ref, log, index, HEAD and in-progress
//! merge/rebase state. Those paths are named once below and skipped without
//! descending: Git reads none of them as configuration, a program, or a path
//! to another repository. Everything else in the tree, symlinks included, is
//! recorded by path, file type and bytes or SHA-256 digest, and any added,
//! removed, retyped or changed entry refuses at close naming the path.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::Metadata;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::pins::GitPinError;

/// How a walk asks a directory entry what it is: the production call is
/// `symlink_metadata`, and the `_with` seam lets a test supply a vanished
/// or unreadable entry deterministically.
type MetadataReader<'a> = &'a dyn Fn(&Path) -> std::io::Result<Metadata>;

/// The most direction-bearing entries a pinned tree may carry. A repository
/// with an ordinary object/ref/log layout has only tens of entries here
/// (config, hooks samples, info, worktree administration); 512 bounds the
/// arm-time and close-time walk against a pathological tree while refusing
/// an attacker-created flood with a typed error instead of unbounded work.
pub(super) const DIRECTION_ENTRY_LIMIT: usize = 512;

/// Directories Git's ordinary `add`/`commit`/`reset`/`stash`/`checkout`
/// write under a git directory or common directory, skipped with their
/// subtrees without descending: Git reads each as Git data or state, never
/// as configuration, a program, or a path to another repository.
const VOLATILE_DIRS: [&[u8]; 4] = [b"objects", b"refs", b"logs", b"sequencer"];

/// Files Git's ordinary `add`/`commit`/`reset`/`stash`/`checkout` write
/// beside those directories: Git reads each as ref, index, commit-edit or
/// in-progress state, never as configuration, a program, or another
/// repository's path.
const VOLATILE_FILES: [&[u8]; 6] = [
    b"packed-refs",
    b"index",
    b"HEAD",
    b"ORIG_HEAD",
    b"COMMIT_EDITMSG",
    b"AUTO_MERGE",
];

/// Which part of a Git metadata tree the walk is in: an administrative git
/// or common directory where only the allow-listed volatile names are
/// skipped, the `worktrees/` or `modules/` container whose every directory
/// child is itself an administrative directory, or a plain subtree such as
/// `info/` or `hooks/` where every entry is direction-bearing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Admin,
    Worktrees,
    Modules,
    Plain,
}

/// The recorded identity of one direction-bearing entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DirectionEntry {
    kind: DirectionKind,
    digest: Option<[u8; 32]>,
    link: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DirectionKind {
    Directory,
    Regular,
    Symlink,
    Special(u64),
}

/// Every non-volatile entry under the pinned git and common directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DirectionManifest {
    roots: Vec<PathBuf>,
    entries: BTreeMap<PathBuf, DirectionEntry>,
}

impl DirectionManifest {
    /// Observe the manifest of `roots`, refusing with a typed error past
    /// [`DIRECTION_ENTRY_LIMIT`] and never following a symlink.
    pub(super) fn observe(roots: &[&Path]) -> Result<Self, GitPinError> {
        Self::observe_with(roots, &|path| std::fs::symlink_metadata(path))
    }

    /// Observe the manifest of `roots` through `read_meta`, the closure seam
    /// whose production call is `symlink_metadata`.
    pub(super) fn observe_with(
        roots: &[&Path],
        read_meta: MetadataReader<'_>,
    ) -> Result<Self, GitPinError> {
        let mut unique: Vec<PathBuf> = Vec::new();
        for root in roots {
            unique.push(root.to_path_buf());
        }
        unique.sort_by_key(|path| path.components().count());
        unique.dedup();
        let mut kept: Vec<PathBuf> = Vec::new();
        for root in unique {
            if kept.iter().any(|outer| root.starts_with(outer)) {
                continue;
            }
            kept.push(root);
        }
        let mut entries = BTreeMap::new();
        for root in &kept {
            walk(root, Scope::Admin, &mut entries, read_meta)?;
        }
        Ok(Self {
            roots: kept,
            entries,
        })
    }

    /// Compare against a fresh walk: any non-volatile entry added, removed,
    /// retyped or changed refuses naming its path. Changes to recorded
    /// entries are reported before added or removed ones so a copied subtree
    /// with one edited direction file names that file.
    pub(super) fn verify(&self) -> Result<(), GitPinError> {
        let roots: Vec<&Path> = self.roots.iter().map(PathBuf::as_path).collect();
        let now = match Self::observe(&roots) {
            Ok(manifest) => manifest,
            Err(GitPinError::Io {
                path,
                kind: std::io::ErrorKind::NotFound,
                ..
            }) => {
                return Err(GitPinError::DirectionChanged { path });
            }
            Err(error) => return Err(error),
        };
        for (path, before) in &self.entries {
            match now.entries.get(path) {
                Some(after) if after == before => {}
                _ => return Err(GitPinError::DirectionChanged { path: path.clone() }),
            }
        }
        for path in now.entries.keys() {
            if !self.entries.contains_key(path) {
                return Err(GitPinError::DirectionChanged { path: path.clone() });
            }
        }
        Ok(())
    }
}

/// Whether `name` is one of the ordinary Git worktree writes skipped in an
/// administrative directory by the direction manifest: a volatile directory
/// or file, an in-progress merge/rebase state name, or any `*.lock` file.
fn is_volatile_name(name: &OsStr, is_dir: bool) -> bool {
    let bytes = name.as_encoded_bytes();
    if bytes.ends_with(b".lock") {
        return true;
    }
    if is_dir && VOLATILE_DIRS.contains(&bytes) {
        return true;
    }
    (!is_dir && VOLATILE_FILES.contains(&bytes))
        || bytes.starts_with(b"MERGE_")
        || bytes.starts_with(b"REBASE_")
        || bytes.starts_with(b"rebase-")
}

/// The scope a directory child of `scope` named `name` walks in.
fn child_scope(scope: Scope, name: &OsStr) -> Scope {
    match scope {
        Scope::Worktrees | Scope::Modules => Scope::Admin,
        Scope::Admin if name == "worktrees" => Scope::Worktrees,
        Scope::Admin if name == "modules" => Scope::Modules,
        _ => Scope::Plain,
    }
}

fn observe_error(path: &Path, error: std::io::Error) -> GitPinError {
    GitPinError::Io {
        path: path.to_path_buf(),
        kind: error.kind(),
        detail: error.to_string(),
    }
}

fn record(
    entries: &mut BTreeMap<PathBuf, DirectionEntry>,
    path: PathBuf,
    entry: DirectionEntry,
) -> Result<(), GitPinError> {
    if entries.len() >= DIRECTION_ENTRY_LIMIT {
        return Err(GitPinError::DirectionManifestTooLarge {
            path,
            limit: DIRECTION_ENTRY_LIMIT,
        });
    }
    entries.insert(path, entry);
    Ok(())
}

fn walk(
    dir: &Path,
    scope: Scope,
    entries: &mut BTreeMap<PathBuf, DirectionEntry>,
    read_meta: MetadataReader<'_>,
) -> Result<(), GitPinError> {
    let read = std::fs::read_dir(dir).map_err(|error| observe_error(dir, error))?;
    let mut children: Vec<PathBuf> = Vec::new();
    for child in read {
        let entry = child.map_err(|error| observe_error(dir, error))?;
        children.push(entry.path());
    }
    children.sort();
    for path in children {
        let Some(name) = path.file_name() else {
            continue;
        };
        // An entry listed before an ordinary Git write renamed it away (for
        // example its transient `index.lock`) is not in the tree now: skip
        // it instead of turning a concurrent write into an observation race.
        let meta = match read_meta(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(observe_error(&path, error)),
        };
        let file_type = meta.file_type();
        // Skip the allow-listed subtrees without descending: Git reads none
        // of them as configuration, a program, or a path to another
        // repository. A symlink with an allow-listed name is still recorded:
        // symlinks count and are never followed.
        if scope == Scope::Admin
            && (file_type.is_dir() || file_type.is_file())
            && is_volatile_name(name, file_type.is_dir())
        {
            continue;
        }
        if file_type.is_symlink() {
            let target = std::fs::read_link(&path).map_err(|error| observe_error(&path, error))?;
            record(
                entries,
                path,
                DirectionEntry {
                    kind: DirectionKind::Symlink,
                    digest: None,
                    link: Some(target.as_os_str().as_encoded_bytes().to_vec()),
                },
            )?;
        } else if file_type.is_dir() {
            record(
                entries,
                path.clone(),
                DirectionEntry {
                    kind: DirectionKind::Directory,
                    digest: None,
                    link: None,
                },
            )?;
            walk(&path, child_scope(scope, name), entries, read_meta)?;
        } else if file_type.is_file() {
            let digest = file_digest(&path)?;
            record(
                entries,
                path,
                DirectionEntry {
                    kind: DirectionKind::Regular,
                    digest: Some(digest),
                    link: None,
                },
            )?;
        } else {
            record(
                entries,
                path,
                DirectionEntry {
                    kind: DirectionKind::Special(u64::from(meta.mode()) & u64::from(libc::S_IFMT)),
                    digest: None,
                    link: None,
                },
            )?;
        }
    }
    Ok(())
}

fn file_digest(path: &Path) -> Result<[u8; 32], GitPinError> {
    let mut file = open_no_follow(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| observe_error(path, error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().into())
}

fn open_no_follow(path: &Path) -> Result<std::fs::File, GitPinError> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| observe_error(path, error))
}
