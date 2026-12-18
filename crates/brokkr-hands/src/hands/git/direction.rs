//! The arm-time direction manifest of a pinned Git directory, its common
//! directory, and the worktree's nested `.git` entries and index gitlinks
//! (commissions 1088b17 and 1088b18): a close-time comparison over every entry
//! Git could read as configuration, a program, or a path to another repository,
//! closing the whole class at once instead of naming one file per round.
//!
//! Ordinary Git worktree writes (`add`, `commit`, `reset`, `stash`,
//! `checkout`) touch only object, ref, log, index, HEAD, pseudoref and
//! in-progress merge/rebase/sequencer state. Those paths are named once below
//! and skipped without descending: Git reads none of them as configuration, a
//! program, or a path to another repository. The skipped directories are
//! exactly `objects/`, `refs/`, `logs/`, `sequencer/`, `rebase-merge/` and
//! `rebase-apply/`; the skipped files are exactly `packed-refs`, `index`,
//! `HEAD`, `ORIG_HEAD`, `COMMIT_EDITMSG`, `AUTO_MERGE`, `FETCH_HEAD`,
//! `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `SQUASH_MSG`, files whose name starts
//! `MERGE_`, `REBASE_` or `BISECT_`, and `*.lock` files. No directory is
//! skipped merely because its name matches one of those file patterns. Two
//! allow-listed in-progress files, `rebase-merge/git-rebase-todo` and
//! `sequencer/todo`, may hold `exec` lines that run on an explicit
//! `git rebase --continue` or `git cherry-pick --continue`; they are allowed
//! as ordinary in-progress state because they require that explicit operator
//! command. Every other entry in the tree, symlinks included, is recorded by
//! path, file type, executable bit, device and inode for directories, bytes or
//! a SHA-256 digest, and for a symlink also its target's identity and digest;
//! any added, removed, retyped or changed entry refuses at close naming the
//! path. A nested `.git` entry that is new, removed, re-pointed or changed
//! refuses the same way, and so does a gitlink in the index that is new,
//! removed, re-pointed or changed at a path whose directory holds a nested
//! `.git` entry (the place the operator's Git would enter). A new linked-worktree
//! administration directory under `worktrees/` is allowed only when its
//! `commondir` and `gitdir` point back into this repository.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::Metadata;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::nested::observe_worktree_git;
use super::pins::{GitPinError, GitPinTrust};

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

/// The bytes hashed from one direction-bearing regular file. Configuration,
/// hooks and info files are text settings far smaller than this; a sparse
/// 1 TiB file refuses on its size before a byte is read.
pub(super) const DIRECTION_FILE_BYTE_LIMIT: u64 = 1024 * 1024;

/// The bytes hashed in total by one manifest observation (all files and
/// symlink targets). Eight MiB is far above any real `.git` direction files
/// while bounding a pathological tree; exceeding it refuses typed.
pub(super) const DIRECTION_TOTAL_BYTE_LIMIT: u64 = 8 * 1024 * 1024;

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
const VOLATILE_FILES: [&[u8]; 10] = [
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
    Plain,
}

/// The recorded identity of one direction-bearing entry.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DirectionEntry {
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
enum TargetEntry {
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorktreeWatch {
    worktree: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    trust: GitPinTrust,
    gitlinks: BTreeMap<Vec<u8>, Vec<u8>>,
    nested_git: BTreeSet<PathBuf>,
}

/// Every direction-bearing entry under the pinned directories, plus the
/// worktree's nested `.git` entries and index gitlinks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DirectionManifest {
    roots: Vec<PathBuf>,
    worktree: Option<WorktreeWatch>,
    entries: BTreeMap<PathBuf, DirectionEntry>,
    gitlinks: BTreeMap<Vec<u8>, Vec<u8>>,
}

struct Observer<'a> {
    entries: BTreeMap<PathBuf, DirectionEntry>,
    read_meta: MetadataReader<'a>,
    remaining: u64,
}

impl DirectionManifest {
    /// Observe the manifest of `roots` through `read_meta`, the closure seam
    /// whose production call is `symlink_metadata`.
    #[cfg(test)]
    pub(super) fn observe_with(
        roots: &[&Path],
        read_meta: MetadataReader<'_>,
    ) -> Result<Self, GitPinError> {
        let kept = dedup_roots(roots);
        let mut observer = Observer {
            entries: BTreeMap::new(),
            read_meta,
            remaining: DIRECTION_TOTAL_BYTE_LIMIT,
        };
        for root in &kept {
            observer.walk(root, Scope::Admin)?;
        }
        Ok(Self {
            roots: kept,
            worktree: None,
            entries: observer.entries,
            gitlinks: BTreeMap::new(),
        })
    }

    /// Observe the whole direction manifest for a pin: the pinned git and
    /// common directories, the worktree's nested `.git` entries, and the
    /// index's gitlinks.
    pub(super) fn observe_for_pin(
        git_dir: &Path,
        common_dir: &Path,
        worktree: Option<&Path>,
        trust: GitPinTrust,
    ) -> Result<Self, GitPinError> {
        let roots = dedup_roots(&[git_dir, common_dir]);
        let mut observer = Observer {
            entries: BTreeMap::new(),
            read_meta: &|path| std::fs::symlink_metadata(path),
            remaining: DIRECTION_TOTAL_BYTE_LIMIT,
        };
        for root in &roots {
            observer.walk(root, Scope::Admin)?;
        }
        let mut gitlinks = BTreeMap::new();
        let watch = match worktree {
            Some(worktree) => {
                let observed = observe_worktree_git(worktree, git_dir, common_dir, trust)?;
                observer.observe_nested(worktree, &roots, &observed.nested_git)?;
                gitlinks = observed.gitlinks.clone();
                Some(WorktreeWatch {
                    worktree: worktree.to_path_buf(),
                    git_dir: git_dir.to_path_buf(),
                    common_dir: common_dir.to_path_buf(),
                    trust,
                    gitlinks: observed.gitlinks,
                    nested_git: observed.nested_git.iter().cloned().collect(),
                })
            }
            None => None,
        };
        Ok(Self {
            roots,
            worktree: watch,
            entries: observer.entries,
            gitlinks,
        })
    }

    fn reobserve(&self) -> Result<(Self, Option<GitPinError>), GitPinError> {
        let mut observer = Observer {
            entries: BTreeMap::new(),
            read_meta: &|path| std::fs::symlink_metadata(path),
            remaining: DIRECTION_TOTAL_BYTE_LIMIT,
        };
        for root in &self.roots {
            observer.walk(root, Scope::Admin)?;
        }
        let (watch_now, gitlinks, deferred) = match &self.worktree {
            Some(watch) => match observe_worktree_git(
                &watch.worktree,
                &watch.git_dir,
                &watch.common_dir,
                watch.trust,
            ) {
                Ok(observed) => {
                    observer.observe_nested(&watch.worktree, &self.roots, &observed.nested_git)?;
                    let nested_git: BTreeSet<PathBuf> =
                        observed.nested_git.iter().cloned().collect();
                    let watch_now = Some(WorktreeWatch {
                        worktree: watch.worktree.clone(),
                        git_dir: watch.git_dir.clone(),
                        common_dir: watch.common_dir.clone(),
                        trust: watch.trust,
                        gitlinks: observed.gitlinks.clone(),
                        nested_git,
                    });
                    (watch_now, observed.gitlinks, None)
                }
                // Git refuses to read the index of a repository whose HEAD
                // vanished; still compare the recorded direction entries
                // first, then return this typed refusal if they all hold.
                Err(error) => (None, BTreeMap::new(), Some(error)),
            },
            None => (None, BTreeMap::new(), None),
        };
        Ok((
            Self {
                roots: self.roots.clone(),
                worktree: watch_now,
                entries: observer.entries,
                gitlinks,
            },
            deferred,
        ))
    }

    /// Compare against a fresh walk: any non-volatile entry added, removed,
    /// retyped or changed refuses naming its path. Changes to recorded
    /// entries are reported before added or removed ones so a copied subtree
    /// with one edited direction file names that file. A new linked-worktree
    /// administration directory is allowed only when its `commondir` and
    /// `gitdir` point back into this repository.
    pub(super) fn verify(&self) -> Result<(), GitPinError> {
        let (now, deferred) = match self.reobserve() {
            Ok(observed) => observed,
            Err(GitPinError::Io {
                path,
                kind: std::io::ErrorKind::NotFound,
                ..
            }) => return Err(GitPinError::DirectionChanged { path }),
            Err(error) => return Err(error),
        };
        for (path, before) in &self.entries {
            match now.entries.get(path) {
                Some(after) if after == before => {}
                _ => return Err(GitPinError::DirectionChanged { path: path.clone() }),
            }
        }
        self.verify_added_entries(&now)?;
        self.verify_gitlinks(&now)?;
        match deferred {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn verify_added_entries(&self, now: &Self) -> Result<(), GitPinError> {
        let added: Vec<PathBuf> = now
            .entries
            .keys()
            .filter(|path| !self.entries.contains_key(*path))
            .cloned()
            .collect();
        if added.is_empty() {
            return Ok(());
        }
        let allowed = self.allowed_new_worktrees(now, &added)?;
        for path in &added {
            if allowed.iter().any(|prefix| path.starts_with(prefix))
                || self.is_new_worktrees_container(path, &added)
                || self.is_new_worktree_root_with_files(path, &added)
            {
                continue;
            }
            return Err(GitPinError::DirectionChanged { path: path.clone() });
        }
        Ok(())
    }

    fn is_new_worktrees_container(&self, path: &Path, added: &[PathBuf]) -> bool {
        path.file_name() == Some(OsStr::new("worktrees"))
            && added
                .iter()
                .any(|other| other.starts_with(path) && other != path)
    }

    fn is_new_worktree_root_with_files(&self, path: &Path, added: &[PathBuf]) -> bool {
        let Some(parent) = path.parent() else {
            return false;
        };
        if parent.file_name() != Some(OsStr::new("worktrees")) {
            return false;
        }
        added.iter().any(|other| {
            other.parent() == Some(path)
                && matches!(other.file_name(), Some(name) if name == "commondir" || name == "gitdir")
        })
    }

    fn allowed_new_worktrees(
        &self,
        now: &Self,
        added: &[PathBuf],
    ) -> Result<Vec<PathBuf>, GitPinError> {
        let mut candidates: BTreeSet<PathBuf> = BTreeSet::new();
        for path in added {
            for root in &self.roots {
                let Ok(rel) = path.strip_prefix(root) else {
                    continue;
                };
                let components: Vec<_> = rel.components().collect();
                if components.len() >= 2
                    && components[0] == std::path::Component::Normal(OsStr::new("worktrees"))
                {
                    let prefix: PathBuf = components[..2].iter().collect();
                    candidates.insert(root.join(prefix));
                }
            }
        }
        let mut allowed = Vec::new();
        for admin in candidates {
            if !self.is_back_pointing_worktree(now, &admin)? {
                continue;
            }
            let all_allowed = added
                .iter()
                .filter(|path| path.starts_with(&admin))
                .all(|path| {
                    path == &admin
                        || path.parent() == Some(admin.as_path())
                            && matches!(
                                path.file_name(),
                                Some(name) if name == "commondir" || name == "gitdir"
                            )
                });
            if all_allowed {
                allowed.push(admin);
            }
        }
        Ok(allowed)
    }

    fn is_back_pointing_worktree(&self, now: &Self, admin: &Path) -> Result<bool, GitPinError> {
        let commondir_path = admin.join("commondir");
        let gitdir_path = admin.join("gitdir");
        if !matches!(
            now.entries.get(&commondir_path),
            Some(DirectionEntry::Regular { .. })
        ) || !matches!(
            now.entries.get(&gitdir_path),
            Some(DirectionEntry::Regular { .. })
        ) {
            return Ok(false);
        }
        let Some(common) = read_small_line(&commondir_path)? else {
            return Ok(false);
        };
        let common_target = if Path::new(OsStr::from_bytes(&common)).is_absolute() {
            PathBuf::from(OsStr::from_bytes(&common))
        } else {
            admin.join(OsStr::from_bytes(&common))
        };
        let Ok(common_target) = std::fs::canonicalize(common_target) else {
            return Ok(false);
        };
        if !self
            .roots
            .iter()
            .any(|root| std::fs::canonicalize(root).is_ok_and(|root| root == common_target))
        {
            return Ok(false);
        }
        let Some(gitdir) = read_small_line(&gitdir_path)? else {
            return Ok(false);
        };
        let gitfile = if Path::new(OsStr::from_bytes(&gitdir)).is_absolute() {
            PathBuf::from(OsStr::from_bytes(&gitdir))
        } else {
            admin.join(OsStr::from_bytes(&gitdir))
        };
        let Some(bytes) = read_small_file(&gitfile)? else {
            return Ok(false);
        };
        let Some(target) = crate::hands::snapshot::parse_gitfile_target(
            gitfile.parent().unwrap_or(&gitfile),
            &bytes,
        ) else {
            return Ok(false);
        };
        Ok(std::fs::canonicalize(target)
            .is_ok_and(|target| std::fs::canonicalize(admin).is_ok_and(|admin| target == admin)))
    }

    fn verify_gitlinks(&self, now: &Self) -> Result<(), GitPinError> {
        let Some(watch) = &self.worktree else {
            return Ok(());
        };
        let Some(now_watch) = &now.worktree else {
            return Ok(());
        };
        for (path, oid) in &self.gitlinks {
            if now.gitlinks.get(path) == Some(oid) {
                continue;
            }
            if enters_nested_git(watch, now_watch, path) {
                return Err(GitPinError::DirectionChanged {
                    path: watch.worktree.join(OsStr::from_bytes(path)),
                });
            }
        }
        for path in now.gitlinks.keys() {
            if !self.gitlinks.contains_key(path) && enters_nested_git(watch, now_watch, path) {
                return Err(GitPinError::DirectionChanged {
                    path: watch.worktree.join(OsStr::from_bytes(path)),
                });
            }
        }
        Ok(())
    }
}

/// Whether Git would enter a nested repository at this gitlink path: its
/// directory holds a nested `.git` entry now or at arm. A gitlink whose
/// directory holds no `.git` entry cannot run a program or read a repository's
/// configuration, so ordinary commits that bump or add one (as the delta suite
/// does for a bare gitlink) are not direction changes.
fn enters_nested_git(arm: &WorktreeWatch, now: &WorktreeWatch, path: &[u8]) -> bool {
    let entry = arm.worktree.join(OsStr::from_bytes(path)).join(".git");
    arm.nested_git.contains(&entry) || now.nested_git.contains(&entry)
}

fn dedup_roots(roots: &[&Path]) -> Vec<PathBuf> {
    let mut unique: Vec<PathBuf> = roots.iter().map(|root| root.to_path_buf()).collect();
    unique.sort_by_key(|path| path.components().count());
    unique.dedup();
    let mut kept: Vec<PathBuf> = Vec::new();
    for root in unique {
        if kept.iter().any(|outer| root.starts_with(outer)) {
            continue;
        }
        kept.push(root);
    }
    kept
}

fn read_small_line(path: &Path) -> Result<Option<Vec<u8>>, GitPinError> {
    let Some(bytes) = read_small_file(path)? else {
        return Ok(None);
    };
    let trimmed = bytes.trim_ascii();
    let line = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
    Ok((!line.is_empty()).then(|| line.to_vec()))
}

fn read_small_file(path: &Path) -> Result<Option<Vec<u8>>, GitPinError> {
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
        if !self.entries.contains_key(&path) && self.entries.len() >= DIRECTION_ENTRY_LIMIT {
            return Err(GitPinError::DirectionManifestTooLarge {
                path,
                limit: DIRECTION_ENTRY_LIMIT,
            });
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
            if scope == Scope::Admin
                && is_volatile_name(name, file_type.is_dir(), file_type.is_file())
            {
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
            self.record_symlink(path)?;
        } else if file_type.is_dir() {
            self.record(path.to_path_buf(), DirectionEntry::Directory)?;
            let child = self.child_scope(scope, name, path)?;
            self.walk(path, child)?;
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

    fn child_scope(&self, scope: Scope, name: &OsStr, path: &Path) -> Result<Scope, GitPinError> {
        Ok(match scope {
            Scope::Worktrees => Scope::Admin,
            Scope::Modules => {
                if self.is_module_git_dir(path)? {
                    Scope::Admin
                } else {
                    Scope::Modules
                }
            }
            Scope::Admin if name == "worktrees" => Scope::Worktrees,
            Scope::Admin if name == "modules" => Scope::Modules,
            _ => Scope::Plain,
        })
    }

    fn is_module_git_dir(&self, path: &Path) -> Result<bool, GitPinError> {
        let head = self.entry_meta(&path.join("HEAD"))?;
        let config = self.entry_meta(&path.join("config"))?;
        Ok(head.is_some_and(|meta| meta.file_type().is_file())
            && config.is_some_and(|meta| meta.file_type().is_file()))
    }

    fn record_symlink(&mut self, path: &Path) -> Result<(), GitPinError> {
        let target = std::fs::read_link(path).map_err(|error| observe_error(path, error))?;
        let observed = self.observe_target(path)?;
        self.record(
            path.to_path_buf(),
            DirectionEntry::Symlink {
                link: target.as_os_str().as_encoded_bytes().to_vec(),
                target: observed,
            },
        )
    }

    fn observe_target(&mut self, path: &Path) -> Result<TargetEntry, GitPinError> {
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

    fn observe_nested(
        &mut self,
        worktree: &Path,
        roots: &[PathBuf],
        nested: &[PathBuf],
    ) -> Result<(), GitPinError> {
        let worktree_canonical =
            std::fs::canonicalize(worktree).unwrap_or_else(|_| worktree.to_path_buf());
        let mut walked_targets: BTreeSet<PathBuf> = BTreeSet::new();
        for path in nested {
            let Some(meta) = self.entry_meta(path)? else {
                continue;
            };
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                self.record_symlink(path)?;
            } else if file_type.is_dir() {
                self.record(
                    path.clone(),
                    DirectionEntry::GitDirectory {
                        device: meta.dev(),
                        inode: meta.ino(),
                    },
                )?;
                self.walk(path, Scope::Admin)?;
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
                self.observe_gitfile_target(
                    path,
                    &bytes,
                    &worktree_canonical,
                    roots,
                    &mut walked_targets,
                )?;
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

    fn observe_gitfile_target(
        &mut self,
        gitfile: &Path,
        bytes: &[u8],
        worktree: &Path,
        roots: &[PathBuf],
        walked: &mut BTreeSet<PathBuf>,
    ) -> Result<(), GitPinError> {
        let parent = gitfile.parent().unwrap_or(gitfile);
        let Some(raw_target) = crate::hands::snapshot::parse_gitfile_target(parent, bytes) else {
            return Ok(());
        };
        let absolute = std::path::absolute(&raw_target).unwrap_or(raw_target);
        let Ok(target) = std::fs::canonicalize(&absolute) else {
            self.record(absolute, DirectionEntry::Absent)?;
            return Ok(());
        };
        let Ok(meta) = std::fs::symlink_metadata(&target) else {
            self.record(target, DirectionEntry::Absent)?;
            return Ok(());
        };
        if !meta.is_dir() {
            self.record(target, DirectionEntry::Absent)?;
            return Ok(());
        }
        if roots.iter().any(|root| target.starts_with(root)) || walked.contains(&target) {
            return Ok(());
        }
        walked.insert(target.clone());
        self.record(
            target.clone(),
            DirectionEntry::GitDirectory {
                device: meta.dev(),
                inode: meta.ino(),
            },
        )?;
        if target != worktree && !worktree.starts_with(&target) {
            self.walk(&target, Scope::Admin)?;
        }
        Ok(())
    }
}

/// Whether `name` is one of the ordinary Git writes skipped in an
/// administrative directory by the direction manifest: an allow-listed
/// directory, an allow-listed file (by name, prefix or `.lock` suffix), or a
/// pseudoref file. Directories never match the file rules.
fn is_volatile_name(name: &OsStr, is_dir: bool, is_file: bool) -> bool {
    let bytes = name.as_encoded_bytes();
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
