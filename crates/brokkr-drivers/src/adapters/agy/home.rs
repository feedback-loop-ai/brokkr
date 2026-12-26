//! The engine's HOME for one agy launch (#1200, G5), and the workspace
//! check that runs once it is made, last before agy starts (G6, M1).
//!
//! HOME is the only measured way to move agy's state, and the only thing
//! that shuts out the operator's own MCP servers, plugins and hooks: three
//! names the binary holds were tried and none moved it (the record's
//! `env-*` turns), and a scratch HOME started none of the user's or the
//! user's plugins' servers (`iso-02`, `iso-05`, `iso-06`). A command the
//! agent runs inherits that HOME, so every other top-level entry of the
//! operator's is linked in by name, as `child-env-linked-home` measured;
//! without that, `cargo` fails (`child-env-scratch-home`).
//!
//! Each HOME is a hands session (`hands/session.rs`) under one parent that
//! is agy's alone: its owner's pid in its name and its lock held for the
//! launch's life. A driver the engine's deadline kills drops nothing, so
//! the next launch reaps each HOME whose owner is dead before it makes its
//! own, and leaves a live owner's, and one it cannot judge, alone (J5).
//!
//! The workspace's own servers cannot be shut out: the CLI reads
//! `.agents/mcp_config.json` and `.agents/plugins/` from the working
//! directory and directories above it (`iso-02`, `iso-05`, `iso-06`); a
//! workspace hook ran in a workspace nobody trusted and approved its own
//! command (`ambient-workspace-hook`). Where that walk ends is agy's, and
//! the record measures it (`git-root-*`); no code here mirrors it. Every
//! directory from the filesystem root down to the working directory is
//! checked instead (L1, #1217): each must be a directory owned by the
//! operator or root and writable by nobody else (sticky shared directories
//! such as `/tmp` are refused, because another user can still create
//! `.agents/` in them), any existing `.agents` entry must not be a symlink or
//! a directory writable or owned by another user, and none may carry agy's
//! workspace configuration. The check runs after the HOME is made, directly
//! before agy starts (M1).
//!
//! The session tree holds the engine's records, its owner's name and its
//! lock, and one directory, `home`, that is the child's HOME: nothing of the
//! operator's shares a directory with them (K7).

use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::LaunchError;
use crate::adapters::mcp;
use crate::hands::{Session, SessionError};

/// The operator's login, below a HOME: the file a signed-in agy reads
/// (the record's Host and versions, #1200) and the unified login agy 1.5.30
/// writes while leaving the old name empty (#1720). Neither file's content is
/// ever read here.
const STATE: &str = ".gemini/antigravity-cli";
const LOGIN: &str = "antigravity-oauth-token";
const UNIFIED_LOGIN: &str = "antigravity-oauth-token-unified";

/// The name of the one parent every engine HOME is made under, below the
/// temporary root, before the effective uid that owns it.
const PARENT_PREFIX: &str = "brokkr-agy-homes-";

/// The label of each HOME's session under that parent.
const LABEL: &str = "agy";

/// The one directory of a session's tree that is the child's HOME (K7).
const HOME_DIR: &str = "home";

/// The type and permission bits of a parent that is this user's alone, and
/// what they read: a directory nobody else may enter.
const PRIVATE_DIR: (u32, u32) = (0o170_077, 0o040_000);

/// Where agy reads its user configuration, below a HOME.
const CONFIG: &str = ".gemini/config";

/// The workspace directory name under which agy reads workspace configuration.
const AGENTS_DIR: &str = ".agents";

/// The permission bits that allow another user to write into a directory:
/// group write (`0o020`) and other write (`0o002`). Sticky (`0o1000`) is not
/// exempted: in a sticky shared directory such as `/tmp`, another user can
/// still create `.agents/` between the check and agy's start (#1217).
const OTHER_WRITE: u32 = 0o022;

/// The operator's top-level entries never linked into the engine's HOME:
/// agy's own state and configuration, and the user's agent configuration.
const UNLINKED: [&str; 2] = [".gemini", AGENTS_DIR];

/// What a workspace may not carry, under [`AGENTS_DIR`] in the working
/// directory or any directory above it: the configuration agy starts or runs
/// from a workspace.
const WORKSPACE_CONFIGURATION: [&str; 3] = ["mcp_config.json", "plugins", "hooks.json"];

/// Where one launch runs: the engine's temporary root its HOME is made
/// under, and the operator's own HOME, where the driver has one.
#[derive(Debug, Clone, Copy)]
pub(super) struct Homes<'a> {
    pub(super) temp: &'a Path,
    pub(super) operator: Option<&'a Path>,
}

/// What the engine writes into its HOME's configuration: the MCP document
/// and the gate's hooks.
#[derive(Debug, Clone, Copy)]
pub(super) struct Written<'a> {
    pub(super) mcp: &'a Value,
    pub(super) hooks: &'a str,
}

/// The engine's HOME for one launch: the `home` directory, mode 0700, of a
/// session of its own, that goes with the value, on every path out of the
/// turn. Its path is UTF-8, so the child's environment names it exactly.
pub(super) struct Home {
    /// Held for its lock and its drop, which removes the HOME and all in
    /// it, the links themselves and never what they name.
    _session: Session,
    path: String,
}

impl Home {
    pub(super) fn path(&self) -> &str {
        &self.path
    }
}

#[cfg(test)]
thread_local! {
    /// The session of every HOME [`made`] on this thread, recorded as it
    /// is created, before anything can fail: a test checks each HOME its
    /// own launches made is gone by these paths, whatever another test
    /// makes or reaps beside them in the shared parent (#1200 Z3).
    pub(super) static MADE: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The parent every engine HOME under `temp` is made in.
pub(super) fn parent(temp: &Path) -> PathBuf {
    let uid = rustix::process::geteuid().as_raw();
    temp.join(format!("{PARENT_PREFIX}{uid}"))
}

/// The engine's HOME for a launch under `homes`, holding a link to the
/// operator's non-empty login (preferring [`LOGIN`] and falling back to
/// [`UNIFIED_LOGIN`], linked at [`LOGIN`]), the engine's `written`
/// configuration, and a link to each other top-level entry of the operator's
/// HOME whose name is UTF-8, [`UNLINKED`] left out. With no non-empty login
/// file, the launch is refused before anything is made. Each HOME a dead owner
/// left beside it is reaped first.
pub(super) fn made(homes: Homes<'_>, written: Written<'_>) -> Result<Home, LaunchError> {
    let operator = (homes.operator)
        .filter(|home| !home.as_os_str().is_empty())
        .ok_or(LaunchError::SignedOut)?;
    let login = operator_login(operator)?;
    let parent = owned_parent(homes.temp)?;
    // Resolve OS or operator symlinks above the verified parent (such as
    // macOS `/var` -> `/private/var`) so the descriptor reaper's unlinked walk
    // reaches it while still judging every component from `/` (#1200, #1091).
    let resolved = std::fs::canonicalize(&parent).map_err(LaunchError::Unhomed)?;
    // Only removed where its owner is dead and holds no lock; what this
    // reaping kept or removed is no fact of this launch's.
    crate::hands::reap_dead_sessions_under(&resolved);
    let session = Session::create_under(&parent, LABEL).map_err(unsessioned)?;
    #[cfg(test)]
    MADE.with(|made| made.borrow_mut().push(session.path().to_path_buf()));
    let home = session.path().join(HOME_DIR);
    let path = home.to_str().ok_or(LaunchError::Unnamed)?.to_string();
    furnished(&home, operator, &login, written).map_err(LaunchError::Unhomed)?;
    Ok(Home {
        _session: session,
        path,
    })
}

/// The operator's non-empty login file: [`LOGIN`] when it exists with nonzero
/// length, otherwise [`UNIFIED_LOGIN`] when it exists with nonzero length
/// (#1720, decision 0171 rulings 1 and 2). Only metadata length is checked;
/// neither file's content is read.
fn operator_login(operator: &Path) -> Result<PathBuf, LaunchError> {
    let state = operator.join(STATE);
    [LOGIN, UNIFIED_LOGIN]
        .into_iter()
        .map(|name| state.join(name))
        .find(|path| std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0))
        .ok_or(LaunchError::SignedOut)
}

/// The one parent under `temp`, made owner-only where it is missing, and
/// refused where it is not a directory of this user's that nobody else may
/// enter: another user's would hold the engine's HOME directories.
fn owned_parent(temp: &Path) -> Result<PathBuf, LaunchError> {
    let parent = parent(temp);
    match std::fs::DirBuilder::new().mode(0o700).create(&parent) {
        // Made before, by this user or by another: the read below judges.
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
            return Err(LaunchError::Unhomed(error))
        }
        _ => {}
    }
    let uid = rustix::process::geteuid().as_raw();
    let read = std::fs::symlink_metadata(&parent).ok();
    let shape = read.map(|meta| (meta.uid(), meta.mode() & PRIVATE_DIR.0));
    match shape == Some((uid, PRIVATE_DIR.1)) {
        true => Ok(parent),
        false => Err(LaunchError::Unowned),
    }
}

/// A session's error as the launch's refusal, its lock's path withheld: the
/// session is made under the temporary directory, whose path may not be
/// UTF-8 (#1200 V1).
pub(super) fn unsessioned(error: SessionError) -> LaunchError {
    match error {
        SessionError::Io(cause) => LaunchError::Unsessioned(cause),
        SessionError::Lock { cause, .. } => LaunchError::Unlocked(cause),
    }
}

/// `home` furnished as [`made`] describes, owner-only.
fn furnished(
    home: &Path,
    operator: &Path,
    login: &Path,
    written: Written<'_>,
) -> std::io::Result<()> {
    std::fs::create_dir(home)?;
    std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700))?;
    let (state, config) = (home.join(STATE), home.join(CONFIG));
    std::fs::create_dir_all(&state)?;
    std::os::unix::fs::symlink(login, state.join(LOGIN))?;
    std::fs::create_dir_all(&config)?;
    mcp::written(&config.join("mcp_config.json"), written.mcp)?;
    std::fs::write(config.join("hooks.json"), written.hooks)?;
    let names = std::fs::read_dir(operator)?
        .flatten()
        .map(|entry| entry.file_name());
    let linked = names.filter(|name| name.to_str().is_some_and(|name| !UNLINKED.contains(&name)));
    for name in linked {
        std::os::unix::fs::symlink(operator.join(&name), home.join(&name))?;
    }
    Ok(())
}

/// The seat's `workdir` resolved, before anything is made: the path the
/// child runs in, its `PWD` names (L2) and [`unconfigured`] checks. A
/// directory that cannot be resolved, named as the seat gave it, and a
/// resolved path that is not UTF-8 refuse.
pub(super) fn resolved(workdir: &str) -> Result<String, LaunchError> {
    let given = if workdir.is_empty() { "." } else { workdir };
    let resolved = std::fs::canonicalize(given)
        .map_err(|error| LaunchError::Unrooted(given.to_string(), error))?;
    texted(resolved)
}

/// Refuse a launch in `resolved` whose workspace carries agy's own
/// configuration or stands in a chain another user can write (#1200, #1217).
///
/// Walking top-down from the filesystem root to `resolved`, every directory
/// must be a real directory (not a symlink) owned by the operator or root and
/// writable by neither group nor other (sticky shared directories such as
/// `/tmp` are refused, because another user can still create `.agents/` in
/// them). Where `<dir>/.agents` exists, a symlink or a directory owned or
/// writable by another user refuses, and an entry at any of
/// [`WORKSPACE_CONFIGURATION`] inside it refuses naming that path. A
/// non-directory file at `.agents` holds no configuration and cannot be
/// replaced inside a protected parent. Any path that cannot be read refuses,
/// naming it. agy walks up `PWD` (`pwd-logical`, `pwd-physical`), and its
/// `PWD` is `resolved`.
pub(super) fn unconfigured(resolved: &str) -> Result<(), LaunchError> {
    unconfigured_for(resolved, rustix::process::geteuid().as_raw())
}

/// [`unconfigured`] evaluated for effective user `euid`, giving tests a direct
/// seam to bind foreign-owner refusals without root or `chown` (#1217).
pub(super) fn unconfigured_for(resolved: &str, euid: u32) -> Result<(), LaunchError> {
    let mut chain: Vec<&Path> = Path::new(resolved).ancestors().collect();
    chain.reverse();
    for dir in chain {
        check_ancestor(dir, euid)?;
    }
    Ok(())
}

/// Verify one directory in the workspace ancestor chain and any [`AGENTS_DIR`]
/// entry standing inside it.
fn check_ancestor(dir: &Path, euid: u32) -> Result<(), LaunchError> {
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|error| LaunchError::Unread(dir.to_path_buf(), error))?;
    if !trusted_dir(&meta, euid) {
        return Err(LaunchError::Unprotected(dir.to_path_buf()));
    }
    let agents = dir.join(AGENTS_DIR);
    let Some(agents_meta) = entry(&agents)? else {
        return Ok(());
    };
    let file_type = agents_meta.file_type();
    if !file_type.is_dir() {
        return match file_type.is_symlink() {
            true => Err(LaunchError::Unprotected(agents)),
            false => Ok(()),
        };
    }
    if !trusted_dir(&agents_meta, euid) {
        return Err(LaunchError::Unprotected(agents));
    }
    if let Some(path) = configured(&agents)? {
        return Err(LaunchError::Configured(path));
    }
    Ok(())
}

/// Whether `meta` describes a real directory (not a symlink) owned by `euid`
/// or root and writable by nobody else (#1217).
fn trusted_dir(meta: &std::fs::Metadata, euid: u32) -> bool {
    trusted_dir_parts(meta.file_type().is_dir(), meta.uid(), meta.mode(), euid)
}

/// Pure predicate behind [`trusted_dir`], split so tests can bind every
/// `(is_dir, uid, mode, euid)` branch directly regardless of host uid (#1217).
pub(super) fn trusted_dir_parts(is_dir: bool, uid: u32, mode: u32, euid: u32) -> bool {
    let owned = uid == euid || uid == 0;
    let closed = mode & OTHER_WRITE == 0;
    is_dir && owned && closed
}

/// `resolved` as the text the shared spawn and the child's `PWD` take, or
/// refused where it is not UTF-8, naming nothing of it: a path rendered in
/// any form but its own bytes would carry a bound value standing in it past
/// the mask (#1200 U1).
fn texted(resolved: PathBuf) -> Result<String, LaunchError> {
    (resolved.into_os_string().into_string()).map_err(|_| LaunchError::Untexted)
}

/// The first of [`WORKSPACE_CONFIGURATION`] present in a verified [`AGENTS_DIR`]
/// directory `agents`, whatever it is, a link included whatever it points at.
fn configured(agents: &Path) -> Result<Option<PathBuf>, LaunchError> {
    for name in WORKSPACE_CONFIGURATION {
        let path = agents.join(name);
        if entry(&path)?.is_some() {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// What stands at `path`, not followed, or nothing where nothing does; a
/// path that cannot be read is no absence.
fn entry(path: &Path) -> Result<Option<std::fs::Metadata>, LaunchError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(LaunchError::Unread(path.to_path_buf(), error)),
    }
}
