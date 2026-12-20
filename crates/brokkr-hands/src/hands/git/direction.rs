//! The arm-time direction manifest of a pinned Git directory, its common
//! directory, and the worktree's nested `.git` entries and index gitlinks
//! (commissions 1088b17 and 1088b18): a close-time comparison over every entry
//! Git could read as configuration, a program, or a path to another repository,
//! closing the whole class at once instead of naming one file per round.
//!
//! Ordinary Git worktree writes (`add`, `commit`, `reset`, `stash`,
//! `checkout`, `fetch`, `gc`) touch only object, ref, log, index, HEAD,
//! pseudoref, info/refs, gc, in-progress merge/rebase/sequencer and lfs
//! state. Those paths are named once below and skipped without descending:
//! Git reads none of them as configuration, a program, or a path to another
//! repository. The skipped directories are exactly `objects/`, `refs/`,
//! `logs/`, `sequencer/`, `rebase-merge/`, `rebase-apply/`, `lfs/objects/`
//! and `lfs/tmp/`; the skipped files are exactly `packed-refs`, `index`,
//! `HEAD`, `ORIG_HEAD`, `COMMIT_EDITMSG`, `AUTO_MERGE`, `FETCH_HEAD`,
//! `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `SQUASH_MSG`, `gc.pid`, `gc.log`,
//! `info/refs`, files whose name starts `MERGE_`, `REBASE_` or `BISECT_`, and
//! `*.lock` files. No directory is skipped merely because its name matches
//! one of those file patterns. LFS objects are content-addressed by hash and
//! its tmp tree is temporary upload state; neither holds a program,
//! configuration or path to another repository, and any other file under
//! `lfs/` stays in the manifest. `info/refs` is `git gc`/`update-server-info`
//! output, and `gc.pid`/`gc.log` are gc's lock and log. Two allow-listed
//! in-progress files, `rebase-merge/git-rebase-todo` and `sequencer/todo`, may
//! hold `exec` lines that run on an explicit `git rebase --continue` or
//! `git cherry-pick --continue`; they are allowed as ordinary in-progress
//! state because they require that explicit operator command. Every other
//! entry in the tree, symlinks included, is recorded by path, file type,
//! executable bit, device and inode for directories, bytes or a SHA-256
//! digest, and for a symlink also its target's identity and digest; a
//! symlinked directory's target is walked with the scope it would have in
//! place, under the same caps. Any added, removed, retyped or changed entry
//! refuses at close naming the path. A nested `.git` entry that is new,
//! removed, re-pointed or changed refuses the same way, its resolved git and
//! common directories are walked as administrative directories, and so does a
//! gitlink in the index that is new or removed at a path whose directory
//! holds a nested `.git` entry (the place the operator's Git would enter); a
//! changed gitlink object id for an unchanged nested entry is ordinary
//! submodule work and allowed. A new linked-worktree administration directory
//! under `worktrees/` is allowed only when its `commondir` and `gitdir` point
//! back into this repository.

mod observe;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::nested::observe_worktree_git;
use super::route::{gitfile_target, read_small_file, read_small_line, NextStepFile};
use super::{ArmRefusal, GitPinError, GitPinTrust};
#[cfg(test)]
use observe::MetadataReader;
use observe::{DirectionEntry, Observer};

pub(in crate::hands) use observe::DIRECTION_FILE_BYTE_LIMIT;
#[cfg(test)]
pub(in crate::hands) use observe::DIRECTION_TOTAL_BYTE_LIMIT;

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorktreeWatch {
    worktree: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    trust: GitPinTrust,
    nested_git: BTreeSet<PathBuf>,
}

fn watch_of(
    worktree: &Path,
    git_dir: &Path,
    common_dir: &Path,
    trust: GitPinTrust,
    nested_git: &[PathBuf],
) -> WorktreeWatch {
    WorktreeWatch {
        worktree: worktree.to_path_buf(),
        git_dir: git_dir.to_path_buf(),
        common_dir: common_dir.to_path_buf(),
        trust,
        nested_git: nested_git.iter().cloned().collect(),
    }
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

impl DirectionManifest {
    /// Observe the manifest of `roots` through `read_meta`, the closure seam
    /// whose production call is `symlink_metadata`.
    #[cfg(test)]
    pub(super) fn observe_with(
        roots: &[&Path],
        read_meta: MetadataReader<'_>,
    ) -> Result<Self, GitPinError> {
        let kept = dedup_roots(roots);
        let mut observer = Observer::new(read_meta);
        observer.walk_roots(&kept)?;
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
        let mut observer = Observer::new(&|path| std::fs::symlink_metadata(path));
        observer.walk_roots(&roots)?;
        let mut gitlinks = BTreeMap::new();
        let watch = match worktree {
            Some(worktree) => {
                let observed = observe_worktree_git(worktree, git_dir, common_dir, trust)?;
                if let Some(path) =
                    observer.observe_nested(worktree, &roots, &observed.nested_git)?
                {
                    return Err(ArmRefusal::InvalidNestedEntry { path }.into());
                }
                gitlinks = observed.gitlinks.clone();
                Some(watch_of(
                    worktree,
                    git_dir,
                    common_dir,
                    trust,
                    &observed.nested_git,
                ))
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
        let mut observer = Observer::new(&|path| std::fs::symlink_metadata(path));
        observer.walk_roots(&self.roots)?;
        let (watch_now, gitlinks, deferred) = match &self.worktree {
            Some(watch) => match observe_worktree_git(
                &watch.worktree,
                &watch.git_dir,
                &watch.common_dir,
                watch.trust,
            ) {
                Ok(observed) => {
                    if let Some(path) = observer.observe_nested(
                        &watch.worktree,
                        &self.roots,
                        &observed.nested_git,
                    )? {
                        return Err(GitPinError::DirectionChanged {
                            path: path.into_path(),
                        });
                    }
                    let watch_now = Some(watch_of(
                        &watch.worktree,
                        &watch.git_dir,
                        &watch.common_dir,
                        watch.trust,
                        &observed.nested_git,
                    ));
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
            }) => {
                return Err(GitPinError::DirectionChanged {
                    path: path.into_path(),
                })
            }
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
        let common_target = NextStepFile::Commondir.target(&commondir_path, &common);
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
        let gitfile = NextStepFile::AdminGitdir.target(&gitdir_path, &gitdir);
        let Some(bytes) = read_small_file(&gitfile)? else {
            return Ok(false);
        };
        let Some(target) = gitfile_target(&gitfile, &bytes) else {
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
            match now.gitlinks.get(path) {
                Some(after) if after == oid => {}
                // A changed object id for an unchanged nested entry is
                // ordinary submodule work: the entry and git dir carry which
                // configuration or program Git runs.
                Some(_) => {}
                None if enters_nested_git(watch, now_watch, path) => {
                    return Err(GitPinError::DirectionChanged {
                        path: watch.worktree.join(OsStr::from_bytes(path)),
                    });
                }
                None => {}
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
