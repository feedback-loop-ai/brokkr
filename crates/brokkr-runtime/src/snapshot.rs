//! Built-in opt-in deterministic snapshot step and isolated verification
//! `TMPDIR` hygiene (decision 0139, #1571).
//!
//! Non-committing authoring workflows may opt into `snapshot` on the `verify`
//! seat so working-tree changes are staged and committed with a deterministic
//! local author identity before the verification gate arms its HEAD span,
//! leaving a clean `HEAD` commit for `verify` and `review` while excluding
//! configured scratch paths (`.forge/`, `.brokkr/`, `.tmp/`, `.pytest-tmp/`,
//! plus any recipe-declared exclusions). When `snapshot` is omitted or false,
//! nothing here runs and Brokkr's clean-tree refusal (decision 0122) stands
//! unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use brokkr_core::canonical::sha256_bytes;
use brokkr_hands::hands::{GitPinTrust, GitPins};
use thiserror::Error;

use crate::bundle::Bundle;

mod config;
mod temp_dir;

#[cfg(test)]
use config::parse_seat_snapshot_typed;
pub(crate) use config::{is_excluded_path, parse_seat_snapshot, SnapshotConfig};
#[cfg(test)]
pub(crate) use config::{
    SnapshotConfigError, DEFAULT_AUTHOR_EMAIL, DEFAULT_AUTHOR_NAME, DEFAULT_COMMIT_MESSAGE,
};
#[cfg(test)]
pub(crate) use temp_dir::prepare_verify_spawn;
use temp_dir::{canonical_or_abs, temp_dir_candidates};
pub(crate) use temp_dir::{is_verify_seat, overlay_env, spawn_site_isolated, VerifyTempDir};

/// Per-worktree `.git` state markers that indicate an unfinished Git operation
/// whose multi-parent or sequencer state must never be flattened into a single-
/// parent `commit-tree` snapshot (decision 0139, #1571).
const IN_PROGRESS_GIT_STATES: [&str; 6] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "REBASE_HEAD",
    "rebase-merge",
    "rebase-apply",
];

/// Result of running the deterministic snapshot step on a worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SnapshotOutcome {
    /// No non-excluded working-tree or index changes existed; `HEAD` is unchanged.
    Clean { head: String },
    /// Non-excluded changes were staged and committed into a clean `HEAD`.
    Committed { head: String, tree: String },
}

/// Why the deterministic snapshot step failed at runtime.
#[derive(Debug, Error)]
pub(crate) enum SnapshotError {
    #[error("snapshot requires a git worktree at '{}': {detail}", path.display())]
    NotRepository { path: PathBuf, detail: String },
    #[error(
        "snapshot requires a git worktree root at '{}', but enclosing repository root is '{}'",
        path.display(),
        toplevel.display()
    )]
    NotRepositoryRoot { path: PathBuf, toplevel: PathBuf },
    #[error("snapshot refused because git content filter '{key}' is configured")]
    ContentFilterConfigured { key: String },
    #[error("snapshot refused because extensions.worktreeConfig is enabled")]
    WorktreeConfigEnabled,
    #[error(transparent)]
    Pin(#[from] brokkr_hands::hands::GitPinError),
    #[error("snapshot refused because host git config could not be read: {detail}")]
    HostConfigUnreadable { detail: String },
    #[error(
        "snapshot refused because git operation state '{state}' is in progress in '{}'",
        git_dir.display()
    )]
    InProgressOperation {
        state: &'static str,
        git_dir: PathBuf,
    },
    #[error(
        "snapshot requires an existing HEAD commit at '{}', but HEAD is unborn and no deliverable changes were staged",
        path.display()
    )]
    UnbornHead { path: PathBuf },
    #[error("snapshot git `{step}` could not start: {source}")]
    Spawn {
        step: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("snapshot git `{step}` failed (exit {code:?}): {stderr}")]
    GitFailed {
        step: &'static str,
        code: Option<i32>,
        stderr: String,
    },
    #[error("snapshot could not prepare temporary index: {source}")]
    TempIndex {
        #[source]
        source: io::Error,
    },
    #[error("snapshot index lock already held at '{}'", path.display())]
    IndexLocked { path: PathBuf },
    #[error(
        "snapshot aborted because '{}' changed concurrently before commit",
        path.display()
    )]
    IndexModified { path: PathBuf },
    #[error(
        "snapshot aborted because HEAD changed concurrently from '{}' to '{}'",
        before,
        after.as_deref().unwrap_or("<unborn>")
    )]
    HeadMoved {
        before: String,
        after: Option<String>,
    },
}

/// Build a pinned `git` command scoped to `repo` with `-c
/// safe.directory=<repo>` (and its canonical path when it differs, never a
/// wildcard), host hardening, and the resolved repository directories
/// (decision 0164 ruling 4). The shared invocation clears ambient Git path
/// overrides and refuses a primary Git directory carrying `commondir`.
#[cfg(test)]
pub(crate) fn git_in_worktree(repo: &Path) -> Result<Command, SnapshotError> {
    let trust = GitPinTrust::VerifySnapshot;
    let pins = GitPins::resolve(repo, trust)?;
    Ok(git_in_worktree_pinned(&pins, trust))
}

fn git_in_worktree_pinned(pins: &GitPins, trust: GitPinTrust) -> Command {
    brokkr_hands::hands::git_command_for(pins, trust)
}

fn git_with_index(pins: &GitPins, trust: GitPinTrust, index: &Path) -> Command {
    let mut cmd = git_in_worktree_pinned(pins, trust);
    cmd.env("GIT_INDEX_FILE", index);
    cmd
}

/// Read the opt-in `verify` snapshot configuration compiled onto `bundle`'s
/// canonical site table, or `None` when snapshotting is omitted or false.
pub(crate) fn verify_snapshot(bundle: &Bundle) -> Option<&SnapshotConfig> {
    bundle.sites.iter().find_map(|(key, facts)| {
        is_verify_seat(key)
            .then_some(facts.snapshot.as_ref())
            .flatten()
    })
}

fn restore_host_git_config_with(cmd: &mut Command, get: impl Fn(&str) -> Option<OsString>) {
    for key in [
        "HOME",
        "XDG_CONFIG_HOME",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_GLOBAL",
    ] {
        cmd.env_remove(key);
        if let Some(value) = get(key) {
            cmd.env(key, value);
        }
    }
}

/// Validate that `repo` is a git worktree root with no active disallowed
/// content filters and no in-progress merge, cherry-pick, revert, or rebase
/// state (decision 0139, #1571).
///
/// Called both inside [`run`] and by `Engine::start_dispatch` *before* arming
/// the pre-attempt gate observation span so `git diff` / `git status` never
/// execute an untrusted `clean` filter on a modified tracked file.
pub(crate) fn preflight(repo: &Path) -> Result<PathBuf, SnapshotError> {
    preflight_pinned(repo).map(|(git_dir, _)| git_dir)
}

fn preflight_pinned(repo: &Path) -> Result<(PathBuf, GitPins), SnapshotError> {
    let trust = GitPinTrust::VerifySnapshot;
    let pins = GitPins::resolve(repo, trust)?;
    let command = || git_in_worktree_pinned(&pins, trust);
    verify_repository(repo, command())?;
    refuse_active_content_filters(command)?;
    refuse_bound_host_content_filters(&pins, trust)?;
    let git_dir = git_dir_path(repo, &pins, trust)?;
    refuse_in_progress_operation(&git_dir)?;
    Ok((git_dir, pins))
}

/// Stage and commit non-excluded working-tree changes in `repo` using `config`'s
/// deterministic local author identity, or return [`SnapshotOutcome::Clean`]
/// without creating an empty commit or touching `.git/index` when no
/// deliverable changes exist.
///
/// Before staging, [`preflight`] refuses active `filter.<name>.clean` or
/// `filter.<name>.process` commands (unconditionally for local, worktree, and
/// command scopes, and via `git check-attr filter` for ambient system/global
/// drivers such as runner-wide `git-lfs`) and any in-progress merge,
/// cherry-pick, revert, or rebase state. It captures `old_head` before copying
/// `.git/index`, stages into a private temporary `GIT_INDEX_FILE` outside
/// `repo` (cleaned up on drop), refuses a pre-existing `.git/index.lock` or
/// concurrent `HEAD` advance even on the clean path, acquires `.git/index.lock`
/// (`create_new`) before `commit-tree` / `update-ref`, re-checks in-progress
/// Git states under the lock, verifies `.git/index` still matches its initial
/// digest while re-reading its *current* Unix permissions, writes the updated
/// index preserving those live permissions and `mtime`, advances `HEAD` with
/// `git update-ref` CAS against `old_head`, and renames `.git/index.lock` into
/// place.
pub(crate) fn run(repo: &Path, config: &SnapshotConfig) -> Result<SnapshotOutcome, SnapshotError> {
    run_after_stage(repo, config, &mut || {})
}

fn run_after_stage(
    repo: &Path,
    config: &SnapshotConfig,
    after_stage: &mut dyn FnMut(),
) -> Result<SnapshotOutcome, SnapshotError> {
    let (git_dir, pins) = preflight_pinned(repo)?;
    let trust = GitPinTrust::VerifySnapshot;
    let real_index = git_dir.join("index");
    let old_head = head_in_snapshot(&pins, trust);
    let temp_index = TempIndex::from_existing(repo, &real_index)?;
    stage_excluding_scratch(&pins, trust, temp_index.path(), &config.ignore)?;
    after_stage();
    unstage_excluded(
        &pins,
        trust,
        temp_index.path(),
        old_head.as_deref(),
        &config.ignore,
    )?;
    if !has_staged_changes(&pins, trust, temp_index.path(), old_head.as_deref())? {
        ensure_index_unlocked(&real_index)?;
        let head = old_head.ok_or_else(|| SnapshotError::UnbornHead {
            path: repo.to_path_buf(),
        })?;
        let current_head = head_in_snapshot(&pins, trust);
        if current_head.as_deref() != Some(head.as_str()) {
            return Err(SnapshotError::HeadMoved {
                before: head,
                after: current_head,
            });
        }
        return Ok(SnapshotOutcome::Clean { head });
    }
    let tree = write_tree(&pins, trust, temp_index.path())?;
    let new_head = commit_index_and_head(
        &pins,
        trust,
        &git_dir,
        &temp_index,
        &tree,
        old_head.as_deref(),
        config,
    )?;
    Ok(SnapshotOutcome::Committed {
        head: new_head,
        tree,
    })
}

fn head_in_snapshot(pins: &GitPins, trust: GitPinTrust) -> Option<String> {
    let out = git_in_worktree_pinned(pins, trust)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn temp_index_err(source: io::Error) -> SnapshotError {
    SnapshotError::TempIndex { source }
}

#[derive(Debug, PartialEq, Eq)]
struct IndexSnapshot {
    digest: String,
    permissions: Permissions,
}

struct TempIndex {
    _dir: VerifyTempDir,
    path: PathBuf,
    orig_digest: Option<String>,
}

impl TempIndex {
    fn from_existing(repo: &Path, real_index: &Path) -> Result<Self, SnapshotError> {
        let candidates = temp_dir_candidates();
        Self::from_existing_in(repo, real_index, &candidates)
    }

    fn from_existing_in(
        repo: &Path,
        real_index: &Path,
        candidates: &[PathBuf],
    ) -> Result<Self, SnapshotError> {
        let dir = VerifyTempDir::create_outside_from(repo, candidates).map_err(temp_index_err)?;
        let path = dir.path().join("index");
        let orig_digest = copy_index_preserving_mtime(real_index, &path).map_err(temp_index_err)?;
        Ok(Self {
            _dir: dir,
            path,
            orig_digest,
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

struct IndexLock {
    path: PathBuf,
    active: bool,
}

impl IndexLock {
    fn acquire(path: PathBuf) -> Result<(Self, std::fs::File), SnapshotError> {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => Ok((Self { path, active: true }, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                Err(SnapshotError::IndexLocked { path })
            }
            Err(err) => Err(temp_index_err(err)),
        }
    }

    fn commit(mut self, target: &Path) -> io::Result<()> {
        std::fs::rename(&self.path, target)?;
        self.active = false;
        Ok(())
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        if self.active {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn index_lock_path(real_index: &Path) -> PathBuf {
    let mut lock = real_index.as_os_str().to_os_string();
    lock.push(".lock");
    PathBuf::from(lock)
}

fn ensure_index_unlocked(real_index: &Path) -> Result<(), SnapshotError> {
    let lock_path = index_lock_path(real_index);
    if std::fs::symlink_metadata(&lock_path).is_ok() {
        return Err(SnapshotError::IndexLocked { path: lock_path });
    }
    Ok(())
}

fn open_existing(path: &Path) -> io::Result<Option<std::fs::File>> {
    match std::fs::File::open(path) {
        Ok(file) => Ok(Some(file)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn read_index_snapshot(path: &Path) -> io::Result<Option<IndexSnapshot>> {
    let Some(mut file) = open_existing(path)? else {
        return Ok(None);
    };
    let permissions = file.metadata()?.permissions();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(IndexSnapshot {
        digest: sha256_bytes(&bytes),
        permissions,
    }))
}

/// Copy `real_index` into `dst_path` when it exists, preserving its `mtime` so
/// Git's racy-git check still catches same-tick, same-size edits in the worktree
/// even if the copy crosses a wall-clock second boundary, and return the
/// SHA-256 digest of the existing index (or `None` when no real index existed).
fn copy_index_preserving_mtime(real_index: &Path, dst_path: &Path) -> io::Result<Option<String>> {
    let Some(mut src) = open_existing(real_index)? else {
        return Ok(None);
    };
    let modified = src.metadata()?.modified()?;
    let mut bytes = Vec::new();
    src.read_to_end(&mut bytes)?;
    let mut dst = std::fs::File::create(dst_path)?;
    dst.write_all(&bytes)?;
    dst.set_modified(modified)?;
    Ok(Some(sha256_bytes(&bytes)))
}

fn write_index_preserving_mtime(
    src_path: &Path,
    mut dst: std::fs::File,
    permissions: Option<&Permissions>,
) -> io::Result<()> {
    let mut src = std::fs::File::open(src_path)?;
    let modified = src.metadata()?.modified()?;
    io::copy(&mut src, &mut dst)?;
    if let Some(perms) = permissions {
        dst.set_permissions(perms.clone())?;
    }
    dst.set_modified(modified)
}

fn commit_index_and_head(
    pins: &GitPins,
    trust: GitPinTrust,
    git_dir: &Path,
    temp_index: &TempIndex,
    tree: &str,
    old_head: Option<&str>,
    config: &SnapshotConfig,
) -> Result<String, SnapshotError> {
    let real_index = git_dir.join("index");
    let (lock, lock_file) = IndexLock::acquire(index_lock_path(&real_index))?;
    refuse_in_progress_operation(git_dir)?;
    let current = read_index_snapshot(&real_index).map_err(temp_index_err)?;
    let current_digest = current.as_ref().map(|snap| snap.digest.as_str());
    if current_digest != temp_index.orig_digest.as_deref() {
        return Err(SnapshotError::IndexModified { path: real_index });
    }
    let current_perms = current.as_ref().map(|snap| &snap.permissions);
    write_index_preserving_mtime(temp_index.path(), lock_file, current_perms)
        .map_err(temp_index_err)?;
    let new_head = commit_tree(pins, trust, tree, old_head, config)?;
    update_head_cas(pins, trust, &new_head, old_head, &config.message)?;
    lock.commit(&real_index).map_err(temp_index_err)?;
    Ok(new_head)
}

pub(crate) fn verify_repository(repo: &Path, mut cmd: Command) -> Result<(), SnapshotError> {
    cmd.args(["rev-parse", "--show-toplevel"]);
    let out = git_output(cmd, "rev-parse")?;
    if !out.status.success() {
        return Err(SnapshotError::NotRepository {
            path: repo.to_path_buf(),
            detail: stderr_text(&out),
        });
    }
    let raw = strip_trailing_lf(&out.stdout);
    let toplevel = Path::new(OsStr::from_bytes(raw));
    if canonical_or_abs(toplevel) != canonical_or_abs(repo) {
        return Err(SnapshotError::NotRepositoryRoot {
            path: repo.to_path_buf(),
            toplevel: toplevel.to_path_buf(),
        });
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum ContentFilterCheck {
    Clear,
    Refuse(String),
    CheckAmbient(BTreeMap<Vec<u8>, Vec<u8>>),
}

/// Refuse active non-empty `filter.<name>.clean` or `filter.<name>.process`
/// commands before running any worktree-inspecting Git command so untrusted
/// content filters never execute in the host engine process and legitimate
/// filters (such as `git-lfs`) are never silently bypassed or corrupted
/// (decision 0139, #1571).
///
/// Uses `git config --show-scope --null --list` with raw byte keys so distinct
/// non-UTF-8 subsection names never collide under lossy UTF-8 decoding and are
/// never skipped by locale-sensitive `--get-regexp` matching. Non-ambient
/// scopes (`local`, `worktree`, `command`, etc.) are refused unconditionally;
/// ambient `system`/`global` drivers (such as runner-wide `git-lfs`) are
/// refused when bound to any candidate path by `git check-attr filter`.
pub(crate) fn refuse_active_content_filters(
    git: impl Fn() -> Command,
) -> Result<(), SnapshotError> {
    let mut cmd = git();
    cmd.args(["config", "--show-scope", "--null", "--list"]);
    let stdout = git_stdout(cmd, "config")?;
    if brokkr_hands::hands::worktree_config_enabled(&stdout, true) {
        return Err(SnapshotError::WorktreeConfigEnabled);
    }
    match classify_content_filters(&stdout) {
        ContentFilterCheck::Clear => Ok(()),
        ContentFilterCheck::Refuse(key) => Err(SnapshotError::ContentFilterConfigured { key }),
        ContentFilterCheck::CheckAmbient(ambient) => match bound_ambient_filter(&git, &ambient)? {
            Some(key) => Err(SnapshotError::ContentFilterConfigured { key }),
            None => Ok(()),
        },
    }
}

fn filter_driver_name(key: &[u8]) -> Option<&[u8]> {
    let rest = key.strip_prefix(b"filter.")?;
    rest.strip_suffix(b".clean")
        .or_else(|| rest.strip_suffix(b".process"))
}

fn parse_config_record(record: &[u8]) -> (&[u8], bool) {
    match record.iter().position(|&b| b == b'\n') {
        Some(pos) => (&record[..pos], !record[pos + 1..].is_empty()),
        None => (record, true),
    }
}

/// Classify effectively active `filter.<name>.{clean,process}` entries from
/// `git config --show-scope --null --list` output using raw byte keys, honoring
/// Git's last-value-wins precedence so a later empty `""` override disables an
/// earlier command.
fn classify_content_filters(stdout: &[u8]) -> ContentFilterCheck {
    let mut effective: BTreeMap<Vec<u8>, (bool, bool)> = BTreeMap::new();
    let fields: Vec<&[u8]> = stdout.split(|&b| b == 0).collect();
    for &[scope, record] in fields.as_chunks::<2>().0 {
        let (key, active) = parse_config_record(record);
        if filter_driver_name(key).is_some() {
            let ambient = matches!(scope, b"system" | b"global");
            effective.insert(key.to_vec(), (active, ambient));
        }
    }
    let mut ambient_drivers: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
    for (key, (active, ambient)) in effective {
        if !active {
            continue;
        }
        let driver = filter_driver_name(&key).expect("filtered above");
        if !ambient || matches!(driver, b"unspecified" | b"unset" | b"set") {
            return ContentFilterCheck::Refuse(String::from_utf8_lossy(&key).into_owned());
        }
        ambient_drivers.entry(driver.to_vec()).or_insert(key);
    }
    if ambient_drivers.is_empty() {
        ContentFilterCheck::Clear
    } else {
        ContentFilterCheck::CheckAmbient(ambient_drivers)
    }
}

fn check_attr_filter_output(git: &impl Fn() -> Command) -> Result<Option<Vec<u8>>, SnapshotError> {
    let mut ls = git();
    ls.args([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        ":/",
    ]);
    let paths = git_stdout(ls, "ls-files")?;
    if paths.is_empty() {
        return Ok(None);
    }
    let mut check = git();
    // `-a` emits only attributes explicitly present on a path (including literal
    // `filter=unset`, `filter=unspecified`, `filter=set`, `filter`, and `-filter`)
    // while omitting paths with no `filter` attribute at all.
    check.args(["check-attr", "-a", "--stdin", "-z"]);
    git_stdout_with_stdin(check, &paths, "check-attr").map(Some)
}

fn collect_bound_filter_drivers(check_attr_stdout: &[u8]) -> BTreeSet<Vec<u8>> {
    let fields: Vec<&[u8]> = check_attr_stdout.split(|&b| b == 0).collect();
    fields
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|&&[_, attr, _]| attr == b"filter")
        .map(|&[_, _, value]| value.to_vec())
        .collect()
}

fn bound_ambient_filter(
    git: impl Fn() -> Command,
    ambient_drivers: &BTreeMap<Vec<u8>, Vec<u8>>,
) -> Result<Option<String>, SnapshotError> {
    let Some(attrs) = check_attr_filter_output(&git)? else {
        return Ok(None);
    };
    Ok(first_bound_ambient_filter(&attrs, ambient_drivers))
}

fn first_bound_ambient_filter(
    check_attr_stdout: &[u8],
    ambient_drivers: &BTreeMap<Vec<u8>, Vec<u8>>,
) -> Option<String> {
    let fields: Vec<&[u8]> = check_attr_stdout.split(|&b| b == 0).collect();
    fields
        .as_chunks::<3>()
        .0
        .iter()
        .find_map(|&[_, attr, value]| {
            (attr == b"filter")
                .then(|| ambient_drivers.get(value))
                .flatten()
                .map(|key| String::from_utf8_lossy(key).into_owned())
        })
}

/// Refuse ambient host-scope content filters (such as runner-wide `git-lfs`,
/// decision 0139 ruling 1) ONLY when the worktree actually binds a `filter`
/// attribute to at least one candidate path. Repositories with no bound
/// `filter` attribute never read host config, so an invalid host config file
/// cannot decide whether preflight succeeds; when a filter IS bound and host
/// config is unreadable, fail closed with [`SnapshotError::HostConfigUnreadable`].
fn refuse_bound_host_content_filters(
    pins: &GitPins,
    trust: GitPinTrust,
) -> Result<(), SnapshotError> {
    refuse_bound_host_content_filters_with(
        || git_in_worktree_pinned(pins, trust),
        || {
            let mut cmd = git_in_worktree_pinned(pins, trust);
            restore_host_git_config_with(&mut cmd, |key| std::env::var_os(key));
            cmd
        },
    )
}

fn refuse_bound_host_content_filters_with(
    isolated: impl Fn() -> Command,
    host: impl Fn() -> Command,
) -> Result<(), SnapshotError> {
    let Some(attrs) = check_attr_filter_output(&isolated)? else {
        return Ok(());
    };
    let bound = collect_bound_filter_drivers(&attrs);
    if bound.is_empty() {
        return Ok(());
    }
    let mut cmd = host();
    cmd.args(["config", "--show-scope", "--null", "--list"]);
    let out = git_output(cmd, "config")?;
    if !out.status.success() {
        return Err(SnapshotError::HostConfigUnreadable {
            detail: stderr_text(&out),
        });
    }
    match classify_content_filters(&out.stdout) {
        ContentFilterCheck::Clear => Ok(()),
        ContentFilterCheck::Refuse(key) => Err(SnapshotError::ContentFilterConfigured { key }),
        ContentFilterCheck::CheckAmbient(ambient) => {
            if let Some(key) = bound.iter().find_map(|driver| ambient.get(driver)) {
                return Err(SnapshotError::ContentFilterConfigured {
                    key: String::from_utf8_lossy(key).into_owned(),
                });
            }
            Ok(())
        }
    }
}

fn git_dir_path(repo: &Path, pins: &GitPins, trust: GitPinTrust) -> Result<PathBuf, SnapshotError> {
    let mut cmd = git_in_worktree_pinned(pins, trust);
    cmd.args(["rev-parse", "--git-dir"]);
    let stdout = git_stdout(cmd, "rev-parse")?;
    let raw = strip_trailing_lf(&stdout);
    Ok(repo.join(Path::new(OsStr::from_bytes(raw))))
}

fn refuse_in_progress_operation(git_dir: &Path) -> Result<(), SnapshotError> {
    for state in IN_PROGRESS_GIT_STATES {
        if git_dir.join(state).exists() {
            return Err(SnapshotError::InProgressOperation {
                state,
                git_dir: git_dir.to_path_buf(),
            });
        }
    }
    Ok(())
}

fn strip_trailing_lf(bytes: &[u8]) -> &[u8] {
    bytes.strip_suffix(b"\n").unwrap_or(bytes)
}

fn stage_excluding_scratch(
    pins: &GitPins,
    trust: GitPinTrust,
    index: &Path,
    excludes: &[String],
) -> Result<(), SnapshotError> {
    let mut cmd = git_with_index(pins, trust, index);
    cmd.args(["add", "-A", "--", "."]);
    for pattern in excludes {
        cmd.arg(format!(":(exclude,top){pattern}"));
        if !pattern.contains('/') {
            cmd.arg(format!(":(exclude,glob)**/{pattern}"));
            cmd.arg(format!(":(exclude,glob)**/{pattern}/**"));
        }
    }
    run_git_command(cmd, "add")
}

/// Unstage any already-staged index entries matching `excludes` (for example
/// scratch files staged earlier by an authoring seat's `git add -A`) so they
/// can never enter the deterministic snapshot commit. Uses `--literal-pathspecs`
/// before the subcommand so paths like `:(literal)pkg/.tmp/cache` are never
/// misinterpreted as Git pathspec magic, and `--cached -f --ignore-unmatch` on
/// unborn `HEAD` so staged-then-edited scratch files unstage from the private
/// index without touching working-tree files.
fn unstage_excluded(
    pins: &GitPins,
    trust: GitPinTrust,
    index: &Path,
    old_head: Option<&str>,
    excludes: &[String],
) -> Result<(), SnapshotError> {
    let mut diff_cmd = git_with_index(pins, trust, index);
    diff_cmd.args([
        "diff",
        "--cached",
        "--name-only",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
    ]);
    if let Some(head_oid) = old_head {
        diff_cmd.arg(head_oid);
    }
    let stdout = git_stdout(diff_cmd, "diff")?;
    let staged_excluded: Vec<OsString> = stdout
        .split(|&byte| byte == 0)
        .filter(|path| !path.is_empty())
        .filter(|path| is_excluded_path(&String::from_utf8_lossy(path), excludes))
        .map(|path| OsStr::from_bytes(path).to_os_string())
        .collect();
    if staged_excluded.is_empty() {
        return Ok(());
    }
    let mut cmd = git_with_index(pins, trust, index);
    cmd.arg("--literal-pathspecs");
    let step = if let Some(head_oid) = old_head {
        cmd.args(["reset", "-q", head_oid, "--"]);
        "reset"
    } else {
        cmd.args(["rm", "--cached", "-f", "--ignore-unmatch", "-q", "--"]);
        "rm"
    };
    cmd.args(&staged_excluded);
    run_git_command(cmd, step)
}

fn has_staged_changes(
    pins: &GitPins,
    trust: GitPinTrust,
    index: &Path,
    old_head: Option<&str>,
) -> Result<bool, SnapshotError> {
    let mut cmd = git_with_index(pins, trust, index);
    cmd.args([
        "diff",
        "--cached",
        "--quiet",
        "--no-ext-diff",
        "--no-textconv",
    ]);
    if let Some(head_oid) = old_head {
        cmd.arg(head_oid);
    }
    let out = git_output(cmd, "diff")?;
    match out.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        code => Err(SnapshotError::GitFailed {
            step: "diff",
            code,
            stderr: stderr_text(&out),
        }),
    }
}

fn write_tree(pins: &GitPins, trust: GitPinTrust, index: &Path) -> Result<String, SnapshotError> {
    let mut cmd = git_with_index(pins, trust, index);
    cmd.arg("write-tree");
    let stdout = git_stdout(cmd, "write-tree")?;
    Ok(String::from_utf8_lossy(&stdout).trim().to_string())
}

fn commit_tree(
    pins: &GitPins,
    trust: GitPinTrust,
    tree: &str,
    parent: Option<&str>,
    config: &SnapshotConfig,
) -> Result<String, SnapshotError> {
    let mut cmd = git_in_worktree_pinned(pins, trust);
    cmd.args([
        "-c",
        &format!("user.name={}", config.author_name),
        "-c",
        &format!("user.email={}", config.author_email),
        "-c",
        "commit.gpgsign=false",
        "-c",
        "tag.gpgSign=false",
        "commit-tree",
        tree,
    ]);
    if let Some(parent_oid) = parent {
        cmd.args(["-p", parent_oid]);
    }
    cmd.args(["-m", &config.message])
        .env("GIT_AUTHOR_NAME", &config.author_name)
        .env("GIT_AUTHOR_EMAIL", &config.author_email)
        .env("GIT_COMMITTER_NAME", &config.author_name)
        .env("GIT_COMMITTER_EMAIL", &config.author_email);
    let stdout = git_stdout(cmd, "commit-tree")?;
    Ok(String::from_utf8_lossy(&stdout).trim().to_string())
}

fn update_head_cas(
    pins: &GitPins,
    trust: GitPinTrust,
    new_head: &str,
    old_head: Option<&str>,
    message: &str,
) -> Result<(), SnapshotError> {
    let summary = message.split('\n').next().unwrap_or("");
    let mut cmd = git_in_worktree_pinned(pins, trust);
    cmd.args([
        "update-ref",
        "-m",
        &format!("commit: {summary}"),
        "HEAD",
        new_head,
        old_head.unwrap_or(""),
    ]);
    run_git_command(cmd, "update-ref")
}

fn map_spawn(result: io::Result<Output>, step: &'static str) -> Result<Output, SnapshotError> {
    result.map_err(|source| SnapshotError::Spawn { step, source })
}

fn checked_stdout(out: Output, step: &'static str) -> Result<Vec<u8>, SnapshotError> {
    if !out.status.success() {
        return Err(SnapshotError::GitFailed {
            step,
            code: out.status.code(),
            stderr: stderr_text(&out),
        });
    }
    Ok(out.stdout)
}

fn git_output(mut cmd: Command, step: &'static str) -> Result<Output, SnapshotError> {
    map_spawn(cmd.output(), step)
}

fn git_stdout(cmd: Command, step: &'static str) -> Result<Vec<u8>, SnapshotError> {
    checked_stdout(git_output(cmd, step)?, step)
}

pub(crate) fn run_with_stdin(mut cmd: Command, input: &[u8]) -> io::Result<Output> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("stdin piped");
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let _ = stdin.write_all(input);
        });
        child.wait_with_output()
    })
}

fn git_stdout_with_stdin(
    cmd: Command,
    input: &[u8],
    step: &'static str,
) -> Result<Vec<u8>, SnapshotError> {
    checked_stdout(map_spawn(run_with_stdin(cmd, input), step)?, step)
}

fn run_git_command(cmd: Command, step: &'static str) -> Result<(), SnapshotError> {
    git_stdout(cmd, step).map(|_| ())
}

fn stderr_text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).trim().to_string()
}

#[cfg(test)]
pub(crate) mod tests;
