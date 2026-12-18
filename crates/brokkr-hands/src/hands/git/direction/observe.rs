//! The direction walker: one observation of a pinned Git directory tree, its
//! nested `.git` entries and indirections, its allow-list and its per-git-dir
//! budget, hashing every direction-bearing entry.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::Metadata;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::super::nested::{is_git_dir_with, resolve_commondir, resolve_nested_git};
use super::super::pins::GitPinError;

/// How a walk asks a directory entry what it is: the production call is
/// `symlink_metadata`, and the `_with` seam lets a test supply a vanished
/// or unreadable entry deterministically.
pub(in crate::hands) type MetadataReader<'a> = &'a dyn Fn(&Path) -> std::io::Result<Metadata>;

/// The most direction-bearing entries one git directory may carry: the
/// top-level git/common directory, each module git directory, each linked
/// worktree administration directory and each nested repository's git
/// directory each get their own budget. A git directory with an ordinary
/// layout carries tens of entries (config, hooks samples, info, worktree
/// administration); 512 bounds each directory's arm-time and close-time walk
/// against a pathological tree while refusing an attacker-created flood with
/// a typed error instead of unbounded work.
pub(in crate::hands) const DIRECTION_ENTRY_LIMIT: usize = 512;

/// The bytes hashed from one direction-bearing regular file. Configuration,
/// hooks and info files are text settings far smaller than this; a sparse
/// 1 TiB file refuses on its size before a byte is read.
pub(in crate::hands) const DIRECTION_FILE_BYTE_LIMIT: u64 = 1024 * 1024;

/// The bytes hashed in total by one git directory's manifest observation
/// (all its files and symlink targets). Eight MiB is far above any real
/// `.git` direction files while bounding a pathological tree; exceeding it
/// refuses typed. Each git directory gets its own budget.
pub(in crate::hands) const DIRECTION_TOTAL_BYTE_LIMIT: u64 = 8 * 1024 * 1024;

/// Directories Git's ordinary `add`/`commit`/`reset`/`stash`/`checkout` and
/// in-progress rebase/sequencer write under a git directory or common
/// directory, skipped with their subtrees without descending: Git reads each
/// as Git data or in-progress state, never as configuration, a program, or a
/// path to another repository. `rebase-merge/git-rebase-todo` and
/// `sequencer/todo` can carry `exec` lines, but only an explicit `--continue`
/// runs them.
const VOLATILE_DIRS: [&[u8]; 6] = [
    b"objects",
    b"refs",
    b"logs",
    b"sequencer",
    b"rebase-merge",
    b"rebase-apply",
];

/// Files Git's ordinary commands write beside those directories: Git reads
/// each as ref, index, commit-edit, fetch or in-progress state, never as
/// configuration, a program, or another repository's path.
const VOLATILE_FILES: [&[u8]; 12] = [
    b"packed-refs",
    b"index",
    b"HEAD",
    b"ORIG_HEAD",
    b"COMMIT_EDITMSG",
    b"AUTO_MERGE",
    b"FETCH_HEAD",
    b"CHERRY_PICK_HEAD",
    b"REVERT_HEAD",
    b"SQUASH_MSG",
    b"gc.pid",
    b"gc.log",
];

/// File-name prefixes ordinary merge, rebase and bisect write (`MERGE_HEAD`,
/// `REBASE_HEAD`, `BISECT_LOG`, ...). They are pseudorefs or state files, never
/// programs; directories with these prefixes are not skipped.
const VOLATILE_FILE_PREFIXES: [&[u8]; 3] = [b"MERGE_", b"REBASE_", b"BISECT_"];

/// Which part of a Git metadata tree the walk is in: an administrative git
/// or common directory where only the allow-listed volatile names are
/// skipped, the `worktrees/` container whose every directory child is itself
/// an administrative directory, the `modules/` container whose module git
/// dirs are found by holding `HEAD` and `config` (not by depth, so a slashed
/// submodule name such as `vendor/lib` works), or a plain subtree such as
/// `info/` or `hooks/` where every entry is direction-bearing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Admin,
    Worktrees,
    Modules,
    Info,
    Lfs,
    Plain,
}

/// The recorded identity of one direction-bearing entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) enum DirectionEntry {
    Directory,
    GitDirectory { device: u64, inode: u64 },
    Regular { digest: [u8; 32], executable: bool },
    Symlink { link: Vec<u8>, target: TargetEntry },
    Special { format: u64 },
    Absent,
}

/// What a direction symlink targets, observed without following for an open
/// that could block (`O_NONBLOCK`, then `fstat` checked regular before read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) enum TargetEntry {
    Missing,
    Directory {
        device: u64,
        inode: u64,
    },
    Regular {
        device: u64,
        inode: u64,
        digest: [u8; 32],
        executable: bool,
    },
    Special {
        device: u64,
        inode: u64,
        format: u64,
    },
}

pub(in crate::hands) struct Observer<'a> {
    pub(in crate::hands) entries: BTreeMap<PathBuf, DirectionEntry>,
    read_meta: MetadataReader<'a>,
    remaining: u64,
    budget_entries: usize,
    outer_budgets: Vec<(usize, u64)>,
}

impl<'a> Observer<'a> {
    pub(in crate::hands) fn new(read_meta: MetadataReader<'a>) -> Self {
        Self {
            entries: BTreeMap::new(),
            read_meta,
            remaining: DIRECTION_TOTAL_BYTE_LIMIT,
            budget_entries: 0,
            outer_budgets: Vec::new(),
        }
    }

    /// Start a fresh per-git-dir entry and byte budget, restoring the outer
    /// directory's budget when the walk returns.
    fn begin_git_dir(&mut self) {
        self.outer_budgets
            .push((self.budget_entries, self.remaining));
        self.budget_entries = 0;
        self.remaining = DIRECTION_TOTAL_BYTE_LIMIT;
    }

    fn end_git_dir(&mut self) {
        if let Some((entries, remaining)) = self.outer_budgets.pop() {
            self.budget_entries = entries;
            self.remaining = remaining;
        }
    }

    pub(in crate::hands) fn walk_roots(&mut self, roots: &[PathBuf]) -> Result<(), GitPinError> {
        for root in roots {
            self.begin_git_dir();
            let result = self.walk(root, Scope::Admin);
            self.end_git_dir();
            result?;
        }
        Ok(())
    }
}

pub(in crate::hands) fn read_small_line(path: &Path) -> Result<Option<Vec<u8>>, GitPinError> {
    let Some(bytes) = read_small_file(path)? else {
        return Ok(None);
    };
    let trimmed = bytes.trim_ascii();
    let line = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
    Ok((!line.is_empty()).then(|| line.to_vec()))
}

pub(in crate::hands) fn read_small_file(path: &Path) -> Result<Option<Vec<u8>>, GitPinError> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(observe_error(path, error)),
    };
    let meta = file
        .metadata()
        .map_err(|error| observe_error(path, error))?;
    if !meta.file_type().is_file() || meta.len() > DIRECTION_FILE_BYTE_LIMIT {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| observe_error(path, error))?;
    Ok(Some(bytes))
}

impl<'a> Observer<'a> {
    fn entry_meta(&self, path: &Path) -> Result<Option<Metadata>, GitPinError> {
        match (self.read_meta)(path) {
            Ok(meta) => Ok(Some(meta)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(observe_error(path, error)),
        }
    }

    fn record(&mut self, path: PathBuf, entry: DirectionEntry) -> Result<(), GitPinError> {
        if !self.entries.contains_key(&path) {
            if self.budget_entries >= DIRECTION_ENTRY_LIMIT {
                return Err(GitPinError::DirectionManifestTooLarge {
                    path,
                    limit: DIRECTION_ENTRY_LIMIT,
                });
            }
            self.budget_entries += 1;
        }
        self.entries.insert(path, entry);
        Ok(())
    }

    fn walk(&mut self, dir: &Path, scope: Scope) -> Result<(), GitPinError> {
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
            let Some(meta) = self.entry_meta(&path)? else {
                continue;
            };
            let file_type = meta.file_type();
            if is_volatile_name(scope, name, file_type.is_dir(), file_type.is_file()) {
                continue;
            }
            self.record_entry(&path, name, &meta, scope)?;
        }
        Ok(())
    }

    fn record_entry(
        &mut self,
        path: &Path,
        name: &OsStr,
        meta: &Metadata,
        scope: Scope,
    ) -> Result<(), GitPinError> {
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            self.record_symlink(path, name, scope)?;
        } else if file_type.is_dir() {
            self.record(path.to_path_buf(), DirectionEntry::Directory)?;
            let (child, fresh) = self.child_scope(scope, name, path)?;
            if fresh {
                self.begin_git_dir();
            }
            let result = self.walk(path, child);
            if fresh {
                self.end_git_dir();
            }
            result?;
        } else if file_type.is_file() {
            let (digest, executable) = self.hash_file(path)?;
            self.record(
                path.to_path_buf(),
                DirectionEntry::Regular { digest, executable },
            )?;
        } else {
            self.record(
                path.to_path_buf(),
                DirectionEntry::Special {
                    format: u64::from(meta.mode()) & u64::from(libc::S_IFMT),
                },
            )?;
        }
        Ok(())
    }

    fn child_scope(
        &self,
        scope: Scope,
        name: &OsStr,
        path: &Path,
    ) -> Result<(Scope, bool), GitPinError> {
        Ok(match scope {
            Scope::Worktrees => (Scope::Admin, true),
            Scope::Modules => {
                if self.is_module_git_dir(path)? {
                    (Scope::Admin, true)
                } else {
                    (Scope::Modules, false)
                }
            }
            Scope::Admin if name == "worktrees" => (Scope::Worktrees, false),
            Scope::Admin if name == "modules" => (Scope::Modules, false),
            Scope::Admin if name == "info" => (Scope::Info, false),
            Scope::Admin if name == "lfs" => (Scope::Lfs, false),
            _ => (Scope::Plain, false),
        })
    }

    fn is_module_git_dir(&self, path: &Path) -> Result<bool, GitPinError> {
        is_git_dir_with(path, |at| (self.read_meta)(at)).map_err(|error| observe_error(path, error))
    }

    fn record_symlink(
        &mut self,
        path: &Path,
        name: &OsStr,
        scope: Scope,
    ) -> Result<(), GitPinError> {
        let target_scope = self.child_scope(scope, name, path)?;
        self.record_symlink_with(path, Some(target_scope))
    }

    fn record_symlink_raw(&mut self, path: &Path) -> Result<(), GitPinError> {
        self.record_symlink_with(path, None)
    }

    fn record_symlink_with(
        &mut self,
        path: &Path,
        walk_target: Option<(Scope, bool)>,
    ) -> Result<(), GitPinError> {
        let target = std::fs::read_link(path).map_err(|error| observe_error(path, error))?;
        let observed = self.observe_target(path, walk_target)?;
        self.record(
            path.to_path_buf(),
            DirectionEntry::Symlink {
                link: target.as_os_str().as_encoded_bytes().to_vec(),
                target: observed,
            },
        )
    }

    fn observe_target(
        &mut self,
        path: &Path,
        walk_target: Option<(Scope, bool)>,
    ) -> Result<TargetEntry, GitPinError> {
        use std::os::unix::fs::OpenOptionsExt;
        let meta = match std::fs::metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(TargetEntry::Missing)
            }
            Err(error) => return Err(observe_error(path, error)),
        };
        let file_type = meta.file_type();
        if file_type.is_dir() {
            if let Some((child, fresh)) = walk_target {
                if fresh {
                    self.begin_git_dir();
                }
                let result = self.walk(path, child);
                if fresh {
                    self.end_git_dir();
                }
                result?;
            }
            return Ok(TargetEntry::Directory {
                device: meta.dev(),
                inode: meta.ino(),
            });
        }
        if !file_type.is_file() {
            return Ok(TargetEntry::Special {
                device: meta.dev(),
                inode: meta.ino(),
                format: u64::from(meta.mode()) & u64::from(libc::S_IFMT),
            });
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)
            .map_err(|error| observe_error(path, error))?;
        let opened = file
            .metadata()
            .map_err(|error| observe_error(path, error))?;
        if !opened.file_type().is_file() {
            if opened.file_type().is_dir() {
                return Ok(TargetEntry::Directory {
                    device: opened.dev(),
                    inode: opened.ino(),
                });
            }
            return Ok(TargetEntry::Special {
                device: opened.dev(),
                inode: opened.ino(),
                format: u64::from(opened.mode()) & u64::from(libc::S_IFMT),
            });
        }
        let digest = self.hash_opened(path, file, opened.len())?;
        Ok(TargetEntry::Regular {
            device: opened.dev(),
            inode: opened.ino(),
            digest,
            executable: opened.mode() & 0o111 != 0,
        })
    }

    fn hash_file(&mut self, path: &Path) -> Result<([u8; 32], bool), GitPinError> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)
            .map_err(|error| observe_error(path, error))?;
        let meta = file
            .metadata()
            .map_err(|error| observe_error(path, error))?;
        if !meta.file_type().is_file() {
            return Err(observe_error(
                path,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "direction entry ceased to be a regular file",
                ),
            ));
        }
        let digest = self.hash_opened(path, file, meta.len())?;
        Ok((digest, meta.mode() & 0o111 != 0))
    }

    fn hash_opened(
        &mut self,
        path: &Path,
        mut file: std::fs::File,
        size: u64,
    ) -> Result<[u8; 32], GitPinError> {
        if size > DIRECTION_FILE_BYTE_LIMIT {
            return Err(GitPinError::DirectionEntryTooLarge {
                path: path.to_path_buf(),
                limit: DIRECTION_FILE_BYTE_LIMIT as usize,
            });
        }
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 8192];
        let mut read_total = 0u64;
        loop {
            let read = file
                .read(&mut buffer)
                .map_err(|error| observe_error(path, error))?;
            if read == 0 {
                break;
            }
            read_total += read as u64;
            if read_total > DIRECTION_FILE_BYTE_LIMIT {
                return Err(GitPinError::DirectionEntryTooLarge {
                    path: path.to_path_buf(),
                    limit: DIRECTION_FILE_BYTE_LIMIT as usize,
                });
            }
            if read as u64 > self.remaining {
                return Err(GitPinError::DirectionManifestBytesTooLarge {
                    path: path.to_path_buf(),
                    limit: DIRECTION_TOTAL_BYTE_LIMIT as usize,
                });
            }
            self.remaining -= read as u64;
            hasher.update(&buffer[..read]);
        }
        Ok(hasher.finalize().into())
    }

    pub(in crate::hands) fn observe_nested(
        &mut self,
        worktree: &Path,
        roots: &[PathBuf],
        nested: &[PathBuf],
    ) -> Result<(), GitPinError> {
        let worktree_canonical =
            std::fs::canonicalize(worktree).unwrap_or_else(|_| worktree.to_path_buf());
        let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
        for path in nested {
            let Some(meta) = self.entry_meta(path)? else {
                continue;
            };
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                self.record_symlink_raw(path)?;
                if let Some(resolved) = resolve_nested_git(path)? {
                    self.observe_git_dir(&resolved.git_dir, &worktree_canonical, roots, &mut seen)?;
                }
            } else if file_type.is_dir() {
                self.observe_git_dir(path, &worktree_canonical, roots, &mut seen)?;
            } else if file_type.is_file() {
                let Some(bytes) = read_small_file(path)? else {
                    return Err(GitPinError::DirectionEntryTooLarge {
                        path: path.clone(),
                        limit: DIRECTION_FILE_BYTE_LIMIT as usize,
                    });
                };
                let digest: [u8; 32] = Sha256::digest(&bytes).into();
                let executable = meta.mode() & 0o111 != 0;
                self.record(path.clone(), DirectionEntry::Regular { digest, executable })?;
                self.observe_gitfile_target(path, &bytes, &worktree_canonical, roots, &mut seen)?;
            } else {
                self.record(
                    path.clone(),
                    DirectionEntry::Special {
                        format: u64::from(meta.mode()) & u64::from(libc::S_IFMT),
                    },
                )?;
            }
        }
        Ok(())
    }

    /// Walk a resolved git directory (or a top-level directory a gitfile
    /// points into) as `Admin` under its own budget, then follow its
    /// `commondir` the way Git does. A directory already walked as a root or
    /// seen earlier only has its `commondir` followed.
    fn observe_git_dir(
        &mut self,
        dir: &Path,
        worktree: &Path,
        roots: &[PathBuf],
        seen: &mut BTreeSet<PathBuf>,
    ) -> Result<(), GitPinError> {
        let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !seen.insert(dir.clone()) {
            return Ok(());
        }
        if !roots.iter().any(|root| dir.starts_with(root)) {
            if dir == worktree || worktree.starts_with(&dir) {
                return Ok(());
            }
            let meta =
                std::fs::symlink_metadata(&dir).map_err(|error| observe_error(&dir, error))?;
            self.record(
                dir.clone(),
                DirectionEntry::GitDirectory {
                    device: meta.dev(),
                    inode: meta.ino(),
                },
            )?;
            self.begin_git_dir();
            let result = self.walk(&dir, Scope::Admin);
            self.end_git_dir();
            result?;
        }
        let common = resolve_commondir(&dir)?;
        if common != dir {
            self.observe_git_dir(&common, worktree, roots, seen)?;
        }
        Ok(())
    }

    fn observe_gitfile_target(
        &mut self,
        gitfile: &Path,
        bytes: &[u8],
        worktree: &Path,
        roots: &[PathBuf],
        seen: &mut BTreeSet<PathBuf>,
    ) -> Result<(), GitPinError> {
        let parent = gitfile.parent().unwrap_or(gitfile);
        let Some(raw_target) = crate::hands::snapshot::parse_gitfile_target(parent, bytes) else {
            return Ok(());
        };
        let absolute = std::path::absolute(&raw_target).unwrap_or(raw_target);
        if !absolute.is_dir() {
            self.record(absolute, DirectionEntry::Absent)?;
            return Ok(());
        }
        let target = std::fs::canonicalize(&absolute).unwrap_or(absolute);
        self.observe_git_dir(&target, worktree, roots, seen)
    }
}

/// Whether `name` is one of the ordinary Git writes skipped in an
/// administrative directory by the direction manifest: an allow-listed
/// directory, an allow-listed file (by name, prefix or `.lock` suffix), or a
/// pseudoref file. Directories never match the file rules.
fn is_volatile_name(scope: Scope, name: &OsStr, is_dir: bool, is_file: bool) -> bool {
    let bytes = name.as_encoded_bytes();
    if scope == Scope::Info {
        return is_file && bytes == b"refs";
    }
    if scope == Scope::Lfs {
        return is_dir && (bytes == b"objects" || bytes == b"tmp");
    }
    if scope != Scope::Admin {
        return false;
    }
    if is_dir {
        return VOLATILE_DIRS.contains(&bytes);
    }
    if !is_file {
        return false;
    }
    VOLATILE_FILES.contains(&bytes)
        || bytes.ends_with(b".lock")
        || VOLATILE_FILE_PREFIXES
            .iter()
            .any(|prefix| bytes.starts_with(prefix))
}

fn observe_error(path: &Path, error: std::io::Error) -> GitPinError {
    GitPinError::Io {
        path: path.to_path_buf(),
        kind: error.kind(),
        detail: error.to_string(),
    }
}
