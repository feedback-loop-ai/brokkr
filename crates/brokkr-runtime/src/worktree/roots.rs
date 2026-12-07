//! Worktree root placement and safety validation (decision 0138 ruling 2).
//!
//! Default root: `$XDG_STATE_HOME/brokkr/worktrees/<realm>` (else
//! `$HOME/.local/state/brokkr/worktrees/<realm>`), with each tree at
//! `<root>/<key>`. Any candidate root on `tmpfs`, under `/tmp` (including via
//! symlinks), or inside any Git worktree (main checkout or linked worktree) is
//! refused by name.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use brokkr_core::worktree::TreeKey;
use thiserror::Error;

/// Subdirectory under `$XDG_STATE_HOME/brokkr` holding default worktree roots.
const WORKTREES_DIR: &str = "worktrees";

/// Filesystem classification relevant to worktree root safety.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsKind {
    /// Volatile in-memory filesystem (`tmpfs`), refused by ruling 2.
    Tmpfs,
    /// Persistent or non-tmpfs filesystem.
    Other,
}

/// Why a candidate worktree root is refused (decision 0138 ruling 2).
#[derive(Debug, Error)]
pub enum WorktreeRootRefusal {
    #[error(
        "no default worktree root can be found: neither XDG_STATE_HOME nor HOME names an absolute \
         directory"
    )]
    Unplaced,
    #[error("realm name '{0}' cannot be used as a worktree root directory segment")]
    InvalidRealm(String),
    #[error("worktree root '{}' is not an absolute path", .0.display())]
    NotAbsolute(PathBuf),
    #[error(
        "worktree root '{}' climbs via '..' beneath missing directory '{}'",
        path.display(),
        at.display()
    )]
    ClimbsMissing { path: PathBuf, at: PathBuf },
    #[error(
        "worktree root '{}' cannot stand beneath non-directory '{}'",
        path.display(),
        at.display()
    )]
    NotADirectory { path: PathBuf, at: PathBuf },
    #[error(
        "worktree root '{}' cannot be inspected at '{}': {source}",
        path.display(),
        at.display()
    )]
    Unreadable {
        path: PathBuf,
        at: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(
        "worktree root '{}' resolves to '{}', which is under /tmp (decision 0138 ruling 2)",
        path.display(),
        resolved.display()
    )]
    UnderTmp { path: PathBuf, resolved: PathBuf },
    #[error(
        "worktree root '{}' (resolved '{}') is on tmpfs (decision 0138 ruling 2)",
        path.display(),
        resolved.display()
    )]
    OnTmpfs { path: PathBuf, resolved: PathBuf },
    #[error(
        "worktree root '{}' is inside Git worktree '{}' (decision 0138 ruling 2)",
        path.display(),
        worktree.display()
    )]
    InsideWorktree { path: PathBuf, worktree: PathBuf },
}

/// Linux kernel `TMPFS_MAGIC` from `<linux/magic.h>`.
#[cfg(target_os = "linux")]
const LINUX_TMPFS_MAGIC: u64 = 0x0102_1994;

/// Probe the filesystem type of existing directory `path`.
#[cfg(target_os = "linux")]
pub fn probe_fs_kind(path: &Path) -> io::Result<FsKind> {
    let stat = rustix::fs::statfs(path)?;
    if stat.f_type as u64 == LINUX_TMPFS_MAGIC {
        Ok(FsKind::Tmpfs)
    } else {
        Ok(FsKind::Other)
    }
}

/// Probe the filesystem type of existing directory `path` on macOS.
#[cfg(target_os = "macos")]
pub fn probe_fs_kind(path: &Path) -> io::Result<FsKind> {
    let stat = rustix::fs::statfs(path)?;
    let bytes: Vec<u8> = stat
        .f_fstypename
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as u8)
        .collect();
    if bytes == b"tmpfs" {
        Ok(FsKind::Tmpfs)
    } else {
        Ok(FsKind::Other)
    }
}

/// Default base directory for managed worktrees: `$XDG_STATE_HOME/brokkr/worktrees`,
/// else `$HOME/.local/state/brokkr/worktrees`. Relative env values are passed over
/// per the XDG base directory specification.
pub(crate) fn default_worktree_base(
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, WorktreeRootRefusal> {
    let state_base =
        crate::places::xdg_brokkr_state(xdg_state, home).ok_or(WorktreeRootRefusal::Unplaced)?;
    Ok(state_base.join(WORKTREES_DIR))
}

/// Default worktree root for one realm: `<default_worktree_base>/<realm>`.
pub fn default_worktree_root(
    xdg_state: Option<OsString>,
    home: Option<OsString>,
    realm: &str,
) -> Result<PathBuf, WorktreeRootRefusal> {
    if !is_safe_segment(realm) {
        return Err(WorktreeRootRefusal::InvalidRealm(realm.to_string()));
    }
    Ok(default_worktree_base(xdg_state, home)?.join(realm))
}

/// Full path of one managed worktree under a realm's root: `<root>/<key>`.
pub fn worktree_path_for(root: &Path, key: &TreeKey) -> PathBuf {
    root.join(key.to_string())
}

fn is_safe_segment(segment: &str) -> bool {
    if segment.is_empty() || segment.contains('\0') {
        return false;
    }
    let mut components = Path::new(segment).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// Lexically normalize an absolute path without touching the filesystem.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::RootDir | Component::Prefix(_) | Component::CurDir => {
                out.push(comp.as_os_str());
            }
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

/// Resolve `candidate`'s deepest existing ancestor (canonicalized) and the
/// non-existent normalized tail beneath it, failing closed on dangling links,
/// non-directory ancestors, or `..` climbs beneath missing components.
fn advance_existing(
    candidate: &Path,
    current: &mut PathBuf,
    missing_at: &mut Option<PathBuf>,
    tail: &mut Vec<OsString>,
    part: &std::ffi::OsStr,
) -> Result<(), WorktreeRootRefusal> {
    if missing_at.is_some() {
        tail.push(part.to_os_string());
        return Ok(());
    }
    let next = current.join(part);
    match std::fs::symlink_metadata(&next) {
        Ok(_) => {
            *current =
                std::fs::canonicalize(&next).map_err(|source| WorktreeRootRefusal::Unreadable {
                    path: candidate.to_path_buf(),
                    at: next,
                    source,
                })?;
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            *missing_at = Some(next);
            tail.push(part.to_os_string());
            Ok(())
        }
        Err(source) => Err(WorktreeRootRefusal::Unreadable {
            path: candidate.to_path_buf(),
            at: next,
            source,
        }),
    }
}

fn resolve_root_target(candidate: &Path) -> Result<(PathBuf, PathBuf), WorktreeRootRefusal> {
    let mut current = PathBuf::new();
    let mut missing_at: Option<PathBuf> = None;
    let mut tail = Vec::new();
    for comp in candidate.components() {
        match comp {
            Component::RootDir | Component::Prefix(_) | Component::CurDir => {
                current.push(comp.as_os_str());
            }
            Component::ParentDir => {
                if let Some(at) = &missing_at {
                    return Err(WorktreeRootRefusal::ClimbsMissing {
                        path: candidate.to_path_buf(),
                        at: at.clone(),
                    });
                }
                current.pop();
            }
            Component::Normal(part) => {
                advance_existing(candidate, &mut current, &mut missing_at, &mut tail, part)?;
            }
        }
    }
    if !current.is_dir() {
        return Err(WorktreeRootRefusal::NotADirectory {
            path: candidate.to_path_buf(),
            at: current,
        });
    }
    let mut resolved = current.clone();
    for part in tail {
        resolved.push(part);
    }
    Ok((current, resolved))
}

fn is_under_tmp(candidate: &Path, resolved: &Path) -> bool {
    let tmp = Path::new("/tmp");
    let real_tmp = std::fs::canonicalize(tmp);
    let tmp_target = real_tmp.as_deref().unwrap_or(tmp);
    lexical_normalize(candidate).starts_with(tmp) || resolved.starts_with(tmp_target)
}

fn enclosing_git_worktree(
    candidate: &Path,
    real_ancestor: &Path,
) -> Result<Option<PathBuf>, WorktreeRootRefusal> {
    enclosing_git_worktree_with(candidate, real_ancestor, |path| {
        std::fs::symlink_metadata(path)
    })
}

pub(super) fn enclosing_git_worktree_with(
    candidate: &Path,
    real_ancestor: &Path,
    probe: impl Fn(&Path) -> io::Result<std::fs::Metadata>,
) -> Result<Option<PathBuf>, WorktreeRootRefusal> {
    for dir in real_ancestor.ancestors() {
        let dot_git = dir.join(".git");
        match probe(&dot_git) {
            Ok(_) => return Ok(Some(dir.to_path_buf())),
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(source) => {
                return Err(WorktreeRootRefusal::Unreadable {
                    path: candidate.to_path_buf(),
                    at: dot_git,
                    source,
                });
            }
        }
    }
    Ok(None)
}

/// Validate a candidate worktree root using the host's filesystem probe
/// (decision 0138 ruling 2).
pub fn validate_worktree_root(candidate: &Path) -> Result<PathBuf, WorktreeRootRefusal> {
    validate_worktree_root_with(candidate, probe_fs_kind)
}

/// Validate a candidate worktree root with an injectable filesystem probe
/// (decision 0071 ruling 2 closure seam for hermetic tests).
pub fn validate_worktree_root_with(
    candidate: &Path,
    probe: impl Fn(&Path) -> io::Result<FsKind>,
) -> Result<PathBuf, WorktreeRootRefusal> {
    if !candidate.is_absolute() {
        return Err(WorktreeRootRefusal::NotAbsolute(candidate.to_path_buf()));
    }
    let (real_ancestor, resolved) = resolve_root_target(candidate)?;
    if is_under_tmp(candidate, &resolved) {
        return Err(WorktreeRootRefusal::UnderTmp {
            path: candidate.to_path_buf(),
            resolved,
        });
    }
    match probe(&real_ancestor) {
        Ok(FsKind::Tmpfs) => {
            return Err(WorktreeRootRefusal::OnTmpfs {
                path: candidate.to_path_buf(),
                resolved,
            });
        }
        Ok(FsKind::Other) => {}
        Err(source) => {
            return Err(WorktreeRootRefusal::Unreadable {
                path: candidate.to_path_buf(),
                at: real_ancestor,
                source,
            });
        }
    }
    if let Some(worktree) = enclosing_git_worktree(candidate, &real_ancestor)? {
        return Err(WorktreeRootRefusal::InsideWorktree {
            path: candidate.to_path_buf(),
            worktree,
        });
    }
    Ok(resolved)
}

/// Resolve and validate the effective worktree root for `realm`: its declared
/// host override when present, else the default under `$XDG_STATE_HOME` / `$HOME`.
pub fn resolve_worktree_root(
    declared: &BTreeMap<String, PathBuf>,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
    realm: &str,
) -> Result<PathBuf, WorktreeRootRefusal> {
    resolve_worktree_root_with(declared, xdg_state, home, realm, probe_fs_kind)
}

/// [`resolve_worktree_root`] with an injectable filesystem probe.
pub(crate) fn resolve_worktree_root_with(
    declared: &BTreeMap<String, PathBuf>,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
    realm: &str,
    probe: impl Fn(&Path) -> io::Result<FsKind>,
) -> Result<PathBuf, WorktreeRootRefusal> {
    let raw = match declared.get(realm) {
        Some(path) => path.clone(),
        None => default_worktree_root(xdg_state, home, realm)?,
    };
    validate_worktree_root_with(&raw, probe)
}
