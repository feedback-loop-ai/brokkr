//! Repository observations shared by the carry, verify and ship decisions
//! (0093 ruling 6).
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use brokkr_core::realms::Boundary;
use brokkr_hands::hands::{
    expected_git_dirs, git_command_for, refuse_primary_commondir, worktree_config_enabled,
    GitPinError, GitPinTrust, GitPins, HandsBoundary, SnapshotError, SnapshotGitScope,
};
use serde::{Deserialize, Serialize};

use crate::snapshot::is_excluded_path;

/// Which ownership policy applies to host-side engine Git observations
/// (decision 0071 ruling 5; decision 0162 ruling 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GitTrust {
    Ownership,
    VerifySnapshot,
    Container,
}

impl GitTrust {
    pub(super) fn for_bundle(bundle: &crate::bundle::Bundle) -> Self {
        if bundle.boundary == Boundary::Container {
            Self::Container
        } else if crate::snapshot::verify_snapshot(bundle).is_some() {
            Self::VerifySnapshot
        } else {
            Self::Ownership
        }
    }

    pub(super) fn for_boundary_and_excludes(boundary: HandsBoundary, excludes: &[String]) -> Self {
        if boundary == HandsBoundary::Container {
            Self::Container
        } else if !excludes.is_empty() {
            Self::VerifySnapshot
        } else {
            Self::Ownership
        }
    }
}

/// What git answered, before a caller decides what that answer permits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TreeReading {
    Clean,
    Dirty,
    Refused,
    Unrun,
}

/// Whether status groups untracked directory contents or lists every file
/// to apply exact exclusions and check verified candidates (decision 0122 ruling 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Untracked {
    AsConfigured,
    All,
}

/// [`read_tree_under`] through an arm-time checkout pin: a replaced `.git`
/// entry refuses with [`TreeReading::Refused`] before any status read.
pub(super) fn read_tree_under_pinned(
    repo: &Path,
    boundary: HandsBoundary,
    pinned: Option<&PinnedCheckout>,
) -> TreeReading {
    read_tree_with_pinned(
        repo,
        Untracked::AsConfigured,
        &[],
        GitTrust::for_boundary_and_excludes(boundary, &[]),
        pinned,
    )
}

/// Arm-time repository coordinates pinned onto subsequent engine Git commands
/// so a seat-written `commondir` cannot redirect config, refs, or objects
/// (decision 0164 ruling 4). The arm-time [`GitPins`] also carries the
/// physical `.git` entry identity checked at close (commission 1088b15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PinnedCheckout {
    pins: GitPins,
}

impl PinnedCheckout {
    fn toplevel(&self) -> Option<&Path> {
        self.pins.toplevel()
    }

    /// Refuse a close-time read when the checkout's `.git` entry is no longer
    /// the arm-time entry (device, inode, and gitfile bytes), keeping the
    /// typed [`GitPinError::EntryChanged`] reason for the park evidence.
    pub(in crate::engine) fn verify_entry(&self) -> Result<(), GitPinError> {
        self.pins.verify_entry()
    }

    /// The arm-time pins this close-time reader invokes.
    pub(in crate::engine) fn pins(&self) -> &GitPins {
        &self.pins
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CheckoutError {
    Spawn,
    Refused,
}

pub(super) fn pin_trust(trust: GitTrust) -> GitPinTrust {
    match trust {
        GitTrust::Ownership => GitPinTrust::Namespace,
        GitTrust::VerifySnapshot => GitPinTrust::VerifySnapshot,
        GitTrust::Container => GitPinTrust::Container,
    }
}

/// Resolve the repository pins for `repo` under `trust`.
pub(super) fn resolve_pins(repo: &Path, trust: GitTrust) -> Result<GitPins, GitPinError> {
    GitPins::resolve(repo, pin_trust(trust))
}

/// Build the shared engine Git invocation from already resolved pins.
pub(super) fn command_from_pins(pins: &GitPins, trust: GitTrust) -> Command {
    git_command_for(pins, pin_trust(trust))
}

/// Build a pinned `git` command in `repo` under `trust` (host hardening and
/// repository directory pins are applied unconditionally by
/// [`git_command_for`], decision 0164 ruling 4).
pub(super) fn git_command(repo: &Path, trust: GitTrust) -> Result<Command, GitPinError> {
    let pins = resolve_pins(repo, trust)?;
    Ok(command_from_pins(&pins, trust))
}

pub(super) fn pinned_git_command(repo: &Path, trust: GitTrust, pinned: &PinnedCheckout) -> Command {
    let pins = pinned.pins.with_cwd(repo);
    git_command_for(&pins, pin_trust(trust))
}

/// Refuse active content filters before any worktree-reading Git command
/// (decision 0139 ruling 1; commission 1088b15 item 2). One shared preflight
/// for every engine reader: tree diff reads, status, folder readouts and
/// gate reads.
///
/// Measured on Git 2.53.0 with a marker-writing `filter.z.clean` and
/// `* filter=z` in `.git/info/attributes`: `git diff --raw --binary` and
/// `git status --porcelain` on a stat-dirty tracked file run the clean
/// filter, and `--no-textconv`, `GIT_ATTR_NOSYSTEM=1`,
/// `core.attributesFile=/dev/null`, `GIT_CONFIG_NOSYSTEM=1` +
/// `GIT_CONFIG_GLOBAL=/dev/null`, and `-c core.bigFileThreshold=0` do not
/// stop it (the in-tree/info attributes stay active and a clean filter is
/// not a textconv or big-file decision). Git 2.53 has no global switch that
/// disables every `filter.<name>.clean` program, and a `filter.<name>.clean=`
/// pin cannot enumerate unknown names. The class closes by refusing every
/// active `filter.<name>.clean`/`.process` entry in the checked config before
/// the read, so no filter command exists to bind through any attributes
/// file, with `core.attributesFile=/dev/null` and `GIT_ATTR_NOSYSTEM=1`
/// pinned; `--no-ext-diff`/`--no-textconv` on every diff/patch read block
/// diff drivers and textconv, and `core.fsmonitor`/`core.hooksPath`/
/// `core.sshCommand` are pinned in the shared invocation.
pub(super) fn preflight_content_filters(
    pins: &GitPins,
    trust: GitTrust,
) -> Result<(), crate::snapshot::SnapshotError> {
    crate::snapshot::refuse_active_content_filters(|| {
        let mut cmd = command_from_pins(pins, trust);
        cmd.env("GIT_NO_LAZY_FETCH", "1");
        cmd
    })
}

/// Resolve the checkout pin when `repo` lies in a Git repository: `Ok(None)`
/// when no local `.git` entry marks a repository, `Ok(Some)` when pinned, and
/// a refusal when an entry exists but cannot be pinned.
pub(super) fn resolve_checkout_pin(
    repo: &Path,
    trust: GitTrust,
) -> Result<Option<PinnedCheckout>, CheckoutError> {
    let pins = resolve_pins(repo, trust).map_err(|err| match err {
        GitPinError::Io {
            kind: std::io::ErrorKind::NotFound,
            ..
        } => CheckoutError::Spawn,
        _ => CheckoutError::Refused,
    })?;
    if !pins.is_repository() {
        // A local `.git` entry that exists while Git resolves no repository
        // (for example a seat removed HEAD before the next span armed) arms
        // as refused, never unchecked; only a path with no `.git` entry
        // between it and the filesystem root arms unchecked.
        if repo.exists() && has_dot_git_entry(repo) {
            return Err(CheckoutError::Refused);
        }
        return Ok(None);
    }
    if pins.toplevel().is_none() || pins.git_dir().is_none() || pins.common_dir().is_none() {
        return Err(CheckoutError::Refused);
    }
    Ok(Some(PinnedCheckout { pins }))
}

/// Whether a physical `.git` entry stands at `repo` or any ancestor up to the
/// filesystem root, whether or not Git can read it as a repository.
fn has_dot_git_entry(repo: &Path) -> bool {
    let absolute = std::fs::canonicalize(repo)
        .or_else(|_| std::path::absolute(repo))
        .unwrap_or_else(|_| repo.to_path_buf());
    absolute
        .ancestors()
        .any(|dir| std::fs::symlink_metadata(dir.join(".git")).is_ok())
}

/// Resolve and verify the checkout's canonical `(toplevel, git_dir, common_dir)`
/// under `trust`, refusing a primary `.git` that carries a `commondir` file
/// (decision 0164 ruling 4).
pub(super) fn resolve_pinned_checkout(
    repo: &Path,
    trust: GitTrust,
) -> Result<PinnedCheckout, CheckoutError> {
    match resolve_checkout_pin(repo, trust)? {
        Some(pinned) => Ok(pinned),
        None if repo.exists() => Err(CheckoutError::Refused),
        None => Err(CheckoutError::Spawn),
    }
}

/// Pin the checkout's directories at span arm time when `repo` is a valid
/// checkout under `boundary`.
pub(super) fn arm_pinned_checkout(repo: &Path, boundary: HandsBoundary) -> Option<PinnedCheckout> {
    let trust = GitTrust::for_boundary_and_excludes(boundary, &[]);
    resolve_pinned_checkout(repo, trust).ok()
}

/// Extract gitlink (`160000`) paths from `git ls-files --stage -z --full-name`.
fn stage_gitlink_paths(stdout: &[u8]) -> impl Iterator<Item = &[u8]> {
    stdout.split(|&byte| byte == 0).filter_map(|record| {
        let entry = record.strip_prefix(b"160000 ")?;
        let tab = entry.iter().position(|&b| b == b'\t')?;
        Some(&entry[tab + 1..])
    })
}

/// Resolve a gitlink path to its populated submodule directory (`Ok(None)` when
/// uninitialized, `Err(())` when metadata cannot be inspected).
pub(super) fn populated_submodule(toplevel: &Path, rel: &[u8]) -> Result<Option<PathBuf>, ()> {
    let submodule = toplevel.join(OsStr::from_bytes(rel));
    match submodule.join(".git").symlink_metadata() {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
        Ok(_) => Ok(Some(submodule)),
    }
}

/// Preflight a pinned repository and every populated submodule recursively
/// before any `git status` descends into them (decision 0154 ruling 3,
/// decision 0164 ruling 4).
fn preflight_pinned_tree(
    repo: &Path,
    trust: GitTrust,
    pinned: &PinnedCheckout,
) -> Result<(), CheckoutError> {
    pinned.verify_entry().map_err(|_| CheckoutError::Refused)?;
    let Some(toplevel) = pinned.toplevel() else {
        return Err(CheckoutError::Refused);
    };
    if refuse_primary_commondir(&toplevel.join(".git")).is_err() {
        return Err(CheckoutError::Refused);
    }
    match preflight_content_filters(&pinned.pins, trust) {
        Ok(()) => {}
        Err(crate::snapshot::SnapshotError::Spawn { .. }) => return Err(CheckoutError::Spawn),
        Err(_) => return Err(CheckoutError::Refused),
    }
    let mut ls = pinned_git_command(repo, trust, pinned);
    ls.args(["ls-files", "--stage", "-z", "--full-name", "--", ":/"]);
    let out = ls.output().map_err(|_| CheckoutError::Spawn)?;
    if !out.status.success() {
        return Err(CheckoutError::Refused);
    }
    for rel in stage_gitlink_paths(&out.stdout) {
        let Some(submodule) =
            populated_submodule(toplevel, rel).map_err(|()| CheckoutError::Refused)?
        else {
            continue;
        };
        let sub_pinned = resolve_pinned_checkout(&submodule, trust)?;
        preflight_pinned_tree(&submodule, trust, &sub_pinned)?;
    }
    Ok(())
}

fn with_status_args(mut status: Command, untracked: Untracked, excludes: &[String]) -> Command {
    status.args(["status", "--porcelain", "--ignore-submodules=none"]);
    if !excludes.is_empty() {
        status.arg("-z");
    }
    if untracked == Untracked::All {
        status.arg("--untracked-files=all");
    }
    status
}

#[cfg(test)]
fn status_command(repo: &Path, untracked: Untracked, excludes: &[String]) -> Command {
    let trust = GitTrust::for_boundary_and_excludes(HandsBoundary::Namespace, excludes);
    let status = git_command(repo, trust).expect("test status command resolves");
    with_status_args(status, untracked, excludes)
}

fn status_command_scoped(
    repo: &Path,
    untracked: Untracked,
    excludes: &[String],
    trust: GitTrust,
    pinned: &PinnedCheckout,
) -> Command {
    let status = pinned_git_command(repo, trust, pinned);
    with_status_args(status, untracked, excludes)
}

#[cfg(test)]
pub(super) fn read_tree_with_excludes(
    repo: &Path,
    untracked: Untracked,
    excludes: &[String],
) -> TreeReading {
    read_tree_with_excludes_under(repo, untracked, excludes, HandsBoundary::Namespace)
}

pub(super) fn read_tree_pinned(
    repo: &Path,
    boundary: HandsBoundary,
    pinned: Option<&PinnedCheckout>,
) -> TreeReading {
    let trust = GitTrust::for_boundary_and_excludes(boundary, &[]);
    read_tree_with_pinned(repo, Untracked::AsConfigured, &[], trust, pinned)
}

/// Read the worktree's porcelain status, ignoring ONLY untracked (`??`) paths
/// that match `excludes` (used when a verify seat explicitly opts into
/// deterministic snapshotting with configured scratch exclusions;
/// decision 0139, #1571), and scoping `safe.directory` under
/// [`HandsBoundary::Container`] (#1570) or non-empty snapshot `excludes`. Any
/// tracked modification, staged change, or non-excluded untracked file still
/// reports [`TreeReading::Dirty`].
#[cfg(test)]
pub(super) fn read_tree_with_excludes_under(
    repo: &Path,
    untracked: Untracked,
    excludes: &[String],
    boundary: HandsBoundary,
) -> TreeReading {
    read_tree_with_excludes_under_pinned(repo, untracked, excludes, boundary, None)
}

/// [`read_tree_with_excludes_under`] through an arm-time checkout pin, so a
/// close-time reader refuses a replaced `.git` entry through the one check.
pub(super) fn read_tree_with_excludes_under_pinned(
    repo: &Path,
    untracked: Untracked,
    excludes: &[String],
    boundary: HandsBoundary,
    pinned: Option<&PinnedCheckout>,
) -> TreeReading {
    let trust = GitTrust::for_boundary_and_excludes(boundary, excludes);
    read_tree_with_pinned(repo, untracked, excludes, trust, pinned)
}

fn read_tree_with_pinned(
    repo: &Path,
    untracked: Untracked,
    excludes: &[String],
    trust: GitTrust,
    armed: Option<&PinnedCheckout>,
) -> TreeReading {
    let owned;
    let pinned = match armed {
        Some(dirs) => dirs,
        None => match resolve_pinned_checkout(repo, trust) {
            Ok(dirs) => {
                owned = dirs;
                &owned
            }
            Err(CheckoutError::Spawn) => return TreeReading::Unrun,
            Err(CheckoutError::Refused) => return TreeReading::Refused,
        },
    };
    match preflight_pinned_tree(repo, trust, pinned) {
        Ok(()) => {}
        Err(CheckoutError::Spawn) => return TreeReading::Unrun,
        Err(CheckoutError::Refused) => return TreeReading::Refused,
    }
    let mut status = status_command_scoped(repo, untracked, excludes, trust, pinned);
    match status.output() {
        Ok(out) if excludes.is_empty() => {
            if !out.stdout.is_empty() {
                TreeReading::Dirty
            } else if out.status.success() {
                TreeReading::Clean
            } else {
                TreeReading::Refused
            }
        }
        Ok(out) if !out.status.success() => TreeReading::Refused,
        Ok(out) => classify_porcelain_z(&out.stdout, excludes),
        Err(_) => TreeReading::Unrun,
    }
}

/// Classify NUL-delimited `git status --porcelain -z` bytes against scratch
/// `excludes`: only untracked (`?? `) records whose path matches `excludes`
/// are skipped; any other record (tracked edit, staged change, rename, or
/// non-excluded untracked path) reports [`TreeReading::Dirty`].
fn classify_porcelain_z(stdout: &[u8], excludes: &[String]) -> TreeReading {
    for record in stdout.split(|&byte| byte == 0) {
        if record.is_empty() {
            continue;
        }
        if record.len() < 4 || record[2] != b' ' {
            return TreeReading::Dirty;
        }
        let status = &record[..2];
        if status != b"??" {
            return TreeReading::Dirty;
        }
        let Ok(path) = std::str::from_utf8(&record[3..]) else {
            return TreeReading::Dirty;
        };
        if !is_excluded_path(path, excludes) {
            return TreeReading::Dirty;
        }
    }
    TreeReading::Clean
}

/// The repository's observed HEAD, or nothing when there is no readable
/// git tree there. Public because `brokkr system realms` reads out the same
/// fact the ship gate compares against — one reader, not two.
pub fn git_head(repo: &Path) -> Option<String> {
    git_head_scoped(repo, GitTrust::Ownership)
}

/// Read `HEAD` under `boundary`, blocking upward discovery past a local
/// `<repo>/.git` without relying on colon-splittable `GIT_CEILING_DIRECTORIES`
/// (#1570).
pub(super) fn git_head_under(repo: &Path, boundary: HandsBoundary) -> Option<String> {
    git_head_scoped(repo, GitTrust::for_boundary_and_excludes(boundary, &[]))
}

pub(super) fn git_head_pinned(
    repo: &Path,
    boundary: HandsBoundary,
    pinned: Option<&PinnedCheckout>,
) -> Option<String> {
    let Some(dirs) = pinned else {
        return git_head_under(repo, boundary);
    };
    let trust = GitTrust::for_boundary_and_excludes(boundary, &[]);
    git_head_pinned_trust(repo, trust, dirs)
}

/// Read `HEAD` through an arm-time checkout pin under `trust`.
pub(super) fn git_head_pinned_trust(
    repo: &Path,
    trust: GitTrust,
    pinned: &PinnedCheckout,
) -> Option<String> {
    pinned.verify_entry().ok()?;
    let mut cmd = pinned_git_command(repo, trust, pinned);
    cmd.args(["rev-parse", "HEAD"]);
    let out = command_stdout_bytes(cmd)?;
    Some(String::from_utf8_lossy(&out).trim().to_string())
}

/// Read `HEAD` under `trust`, never climbing above a local `<repo>/.git` entry
/// (even when a parent directory contains `:`).
pub(super) fn git_head_scoped(repo: &Path, trust: GitTrust) -> Option<String> {
    rev_parse_bounded(repo, &["HEAD"], trust)
}

/// What Git answers when asked for the repository's candidate commit and its
/// root tree object (#1570): distinguishes an absent/unborn repository
/// (`NoCommit`) from an existing repository whose `HEAD` or `HEAD^{tree}` is
/// malformed, corrupt, or unreadable (`UnreadableTree`), so callers fail closed
/// instead of collapsing corruption into `NoCommit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GitCandidate {
    Present { head: String, tree: String },
    NoCommit,
    OwnershipRefused,
    UnreadableTree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MissingCandidateProbe {
    NotAGitRepo,
    UnbornHead,
    OwnershipRefused,
    Unreadable,
}

fn parse_candidate(
    both: Option<&str>,
    probe: impl FnOnce() -> MissingCandidateProbe,
) -> GitCandidate {
    if let Some((head, tree)) = both.and_then(|out| out.split_once('\n')) {
        return GitCandidate::Present {
            head: head.to_string(),
            tree: tree.to_string(),
        };
    }
    match probe() {
        MissingCandidateProbe::NotAGitRepo | MissingCandidateProbe::UnbornHead => {
            GitCandidate::NoCommit
        }
        MissingCandidateProbe::OwnershipRefused => GitCandidate::OwnershipRefused,
        MissingCandidateProbe::Unreadable => GitCandidate::UnreadableTree,
    }
}

fn is_unborn_symref(refname: Option<&str>) -> bool {
    refname.is_some_and(|name| name.starts_with("refs/"))
}

/// Delegate local `.git` boundary detection to the single shared helper in
/// `brokkr-hands` so `safe.directory` anchoring and discovery checks agree
/// (decision 0071 ruling 5; #1570).
fn has_local_git(repo: &Path) -> bool {
    brokkr_hands::hands::has_local_git(repo)
}

/// Verify Git's reported `--show-toplevel` resolves to the exact same canonical
/// directory as `repo`. Unlike `GIT_CEILING_DIRECTORIES` (which splits on `:`)
/// this handles colons in parent paths losslessly, and unlike passing
/// `--git-dir` directly it preserves Git's `safe.directory` ownership check
/// when `safe_directory` is `false` (#1570, #1571).
fn same_canonical_dir(repo: &Path, discovered: &[u8]) -> bool {
    let top = Path::new(OsStr::from_bytes(discovered));
    matches!(
        (std::fs::canonicalize(repo), std::fs::canonicalize(top)),
        (Ok(expected), Ok(actual)) if expected == actual
    )
}

fn same_canonical_toplevel(repo: &Path, stdout: Option<&[u8]>) -> bool {
    stdout
        .and_then(|bytes| bytes.strip_suffix(b"\n"))
        .is_some_and(|raw| same_canonical_dir(repo, raw))
}

fn split_toplevel_and_tail(stdout: &[u8], tail_lines: usize) -> Option<(&[u8], String)> {
    let trimmed = stdout.strip_suffix(b"\n")?;
    let mut split_at = trimmed.len();
    for _ in 0..tail_lines {
        split_at = trimmed[..split_at].iter().rposition(|&b| b == b'\n')?;
    }
    let top = &trimmed[..split_at];
    let tail = String::from_utf8_lossy(&trimmed[split_at + 1..]).into_owned();
    Some((top, tail))
}

fn bounded_tail(repo: &Path, stdout: Option<&[u8]>, tail_lines: usize) -> Option<String> {
    let (top, tail) = split_toplevel_and_tail(stdout?, tail_lines)?;
    same_canonical_dir(repo, top).then_some(tail)
}

fn command_stdout_bytes(mut cmd: Command) -> Option<Vec<u8>> {
    let out = cmd.output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn rev_parse_command(repo: &Path, specs: &[&str], trust: GitTrust) -> Result<Command, GitPinError> {
    let mut cmd = git_command(repo, trust)?;
    cmd.arg("rev-parse").args(specs);
    Ok(cmd)
}

fn rev_parse_scoped(repo: &Path, specs: &[&str], trust: GitTrust) -> Option<String> {
    let out = command_stdout_bytes(rev_parse_command(repo, specs, trust).ok()?)?;
    Some(String::from_utf8_lossy(&out).trim().to_string())
}

fn nearest_enclosing_checkout(repo: &Path) -> Option<PathBuf> {
    let canonical = std::fs::canonicalize(repo);
    let base = canonical.as_deref().unwrap_or(repo);
    base.ancestors()
        .find(|dir| has_local_git(dir))
        .map(Path::to_path_buf)
}

/// Run `git rev-parse` for `specs`. Whenever `repo` lies at or inside a
/// physical `.git` boundary (primary directory, linked-worktree gitfile, or
/// symlink), prepend `--show-toplevel` in the same invocation and verify Git
/// did not walk upward past a corrupt or unreadable nearest `.git` into an
/// enclosing repository (#1570, decision 0164).
fn rev_parse_bounded(repo: &Path, specs: &[&str], trust: GitTrust) -> Option<String> {
    let Some(expected_top) = nearest_enclosing_checkout(repo) else {
        return rev_parse_scoped(repo, specs, trust);
    };
    let mut full = Vec::with_capacity(specs.len() + 1);
    full.push("--show-toplevel");
    full.extend_from_slice(specs);
    let stdout = rev_parse_command(repo, &full, trust)
        .ok()
        .and_then(command_stdout_bytes);
    bounded_tail(&expected_top, stdout.as_deref(), specs.len())
}

fn fatal_line(stderr: &[u8]) -> Option<&[u8]> {
    stderr
        .split(|&byte| byte == b'\n')
        .find(|line| line.starts_with(b"fatal: "))
}

fn is_ownership_refusal(stderr: &[u8]) -> bool {
    fatal_line(stderr).is_some_and(|line| {
        line.starts_with(b"fatal: detected dubious ownership in repository at ")
    })
}

fn is_not_a_git_repo(stderr: &[u8]) -> bool {
    fatal_line(stderr).is_some_and(|line| line.starts_with(b"fatal: not a git repository"))
}

fn rev_parse_output_full(
    repo: &Path,
    args: &[&str],
    trust: GitTrust,
) -> std::io::Result<std::process::Output> {
    // A std::io::Result is unavoidable for the spawn boundary; keep the
    // typed pin refusal inside the io::Error so callers can reach it by
    // source/downcast.
    let mut cmd = git_command(repo, trust).map_err(std::io::Error::other)?;
    cmd.args(args);
    cmd.env("LC_ALL", "C");
    cmd.output()
}

fn rev_parse_output(
    repo: &Path,
    specs: &[&str],
    trust: GitTrust,
) -> std::io::Result<std::process::Output> {
    let mut args = Vec::with_capacity(specs.len() + 1);
    args.push("rev-parse");
    args.extend_from_slice(specs);
    rev_parse_output_full(repo, &args, trust)
}

fn classify_local_toplevel(
    repo: &Path,
    out: std::io::Result<std::process::Output>,
) -> Option<MissingCandidateProbe> {
    let Ok(out) = out else {
        return Some(MissingCandidateProbe::Unreadable);
    };
    if out.status.success() {
        (!same_canonical_toplevel(repo, Some(&out.stdout)))
            .then_some(MissingCandidateProbe::Unreadable)
    } else if is_ownership_refusal(&out.stderr) {
        Some(MissingCandidateProbe::OwnershipRefused)
    } else {
        Some(MissingCandidateProbe::Unreadable)
    }
}

fn classify_missing_git_dir(
    out: std::io::Result<std::process::Output>,
    enclosing_git: bool,
) -> Option<MissingCandidateProbe> {
    let Ok(out) = out else {
        return Some(MissingCandidateProbe::Unreadable);
    };
    if out.status.success() {
        return None;
    }
    if is_ownership_refusal(&out.stderr) {
        Some(MissingCandidateProbe::OwnershipRefused)
    } else if !enclosing_git && is_not_a_git_repo(&out.stderr) {
        Some(MissingCandidateProbe::NotAGitRepo)
    } else {
        Some(MissingCandidateProbe::Unreadable)
    }
}

fn probe_presence_with(
    expected_top: Option<&Path>,
    mut ask: impl FnMut(&[&str]) -> std::io::Result<std::process::Output>,
) -> Option<MissingCandidateProbe> {
    if let Some(expected_top) = expected_top {
        return classify_local_toplevel(expected_top, ask(&["rev-parse", "--show-toplevel"]));
    }
    classify_missing_git_dir(ask(&["rev-parse", "--git-dir"]), false)
}

fn probe_missing_candidate_with(
    mut ask: impl FnMut(&[&str]) -> std::io::Result<std::process::Output>,
) -> MissingCandidateProbe {
    let head_missing = !matches!(
        ask(&["rev-parse", "--verify", "HEAD"]),
        Ok(out) if out.status.success()
    );
    let symref = ask(&["symbolic-ref", "-q", "HEAD"])
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string());
    if head_missing && is_unborn_symref(symref.as_deref()) {
        MissingCandidateProbe::UnbornHead
    } else {
        MissingCandidateProbe::Unreadable
    }
}

fn probe_missing_candidate(repo: &Path, trust: GitTrust) -> MissingCandidateProbe {
    let expected = nearest_enclosing_checkout(repo);
    if let Some(early) = probe_presence_with(expected.as_deref(), |args| {
        rev_parse_output_full(repo, args, trust)
    }) {
        return early;
    }
    probe_missing_candidate_with(|args| rev_parse_output_full(repo, args, trust))
}

/// HEAD and the tree it identifies, read in one answer: the commit that
/// names a verified candidate and the immutable content it binds.
#[cfg(test)]
pub(super) fn git_candidate(repo: &Path) -> GitCandidate {
    git_candidate_under(repo, HandsBoundary::Namespace)
}

#[cfg(test)]
pub(super) fn git_candidate_under(repo: &Path, boundary: HandsBoundary) -> GitCandidate {
    git_candidate_scoped(repo, GitTrust::for_boundary_and_excludes(boundary, &[]))
}

/// [`git_candidate`] under `trust`, never climbing above a local `<repo>/.git`
/// entry.
pub(super) fn git_candidate_scoped(repo: &Path, trust: GitTrust) -> GitCandidate {
    let both = rev_parse_bounded(repo, &["HEAD", "HEAD^{tree}"], trust);
    parse_candidate(both.as_deref(), || probe_missing_candidate(repo, trust))
}

/// The candidate commit and tree read through an arm-time checkout pin, so a
/// nearer `.git` planted after arming cannot supply the head while the tree
/// is read through the pinned checkout.
pub(super) fn git_candidate_pinned(
    repo: &Path,
    trust: GitTrust,
    pinned: &PinnedCheckout,
) -> GitCandidate {
    if pinned.verify_entry().is_err() {
        return GitCandidate::UnreadableTree;
    }
    let mut cmd = pinned_git_command(repo, trust, pinned);
    cmd.args(["rev-parse", "HEAD", "HEAD^{tree}"]);
    let both = command_stdout_bytes(cmd).map(|bytes| {
        let text = String::from_utf8_lossy(&bytes);
        text.trim_end().to_string()
    });
    parse_candidate(both.as_deref(), || {
        probe_missing_candidate_pinned(repo, trust, pinned)
    })
}

fn pinned_output(
    repo: &Path,
    trust: GitTrust,
    pinned: &PinnedCheckout,
    args: &[&str],
) -> std::io::Result<std::process::Output> {
    let mut cmd = pinned_git_command(repo, trust, pinned);
    cmd.args(args);
    cmd.env("LC_ALL", "C");
    cmd.output()
}

fn probe_missing_candidate_pinned(
    repo: &Path,
    trust: GitTrust,
    pinned: &PinnedCheckout,
) -> MissingCandidateProbe {
    if let Some(early) = probe_presence_with(pinned.toplevel(), |args| {
        pinned_output(repo, trust, pinned, args)
    }) {
        return early;
    }
    probe_missing_candidate_with(|args| pinned_output(repo, trust, pinned, args))
}

#[cfg(test)]
pub(super) fn git_dirty(repo: &Path) -> bool {
    git_dirty_with_excludes(repo, &[])
}

#[cfg(test)]
pub(super) fn git_dirty_with_excludes(repo: &Path, excludes: &[String]) -> bool {
    git_dirty_with_excludes_under(repo, excludes, HandsBoundary::Namespace)
}

#[cfg(test)]
pub(super) fn git_dirty_with_excludes_under(
    repo: &Path,
    excludes: &[String],
    boundary: HandsBoundary,
) -> bool {
    let untracked = if excludes.is_empty() {
        Untracked::AsConfigured
    } else {
        Untracked::All
    };
    matches!(
        read_tree_with_excludes_under(repo, untracked, excludes, boundary),
        TreeReading::Dirty | TreeReading::Unrun
    )
}

fn guard_git_path(workdir: &Path, stdout: &[u8]) -> Result<PathBuf, SnapshotError> {
    brokkr_hands::hands::parse_git_directory(stdout).ok_or_else(|| {
        guard_git_error(
            workdir,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "malformed absolute Git directory answer",
            ),
        )
    })
}

fn guard_git_error(workdir: &Path, source: std::io::Error) -> SnapshotError {
    SnapshotError::Io {
        path: workdir.to_path_buf(),
        source,
    }
}

fn guard_pin_error(error: GitPinError) -> SnapshotError {
    SnapshotError::Pin(error)
}

fn classify_ro_guard_git_dirs(
    workdir: &Path,
    enclosing_git: bool,
    out: std::io::Result<std::process::Output>,
) -> Result<Option<PathBuf>, SnapshotError> {
    let out = out.map_err(|source| guard_git_error(workdir, source))?;
    if out.status.success() {
        return guard_git_path(workdir, &out.stdout).map(Some);
    }
    if !enclosing_git && is_not_a_git_repo(&out.stderr) {
        return Ok(None);
    }
    Err(guard_git_error(
        workdir,
        std::io::Error::other("git directory unreadable"),
    ))
}

fn read_guard_git_path(
    workdir: &Path,
    question: &str,
    ask: &mut impl FnMut(&Path, &[&str]) -> std::io::Result<std::process::Output>,
) -> Result<PathBuf, SnapshotError> {
    let out = ask(workdir, &["--path-format=absolute", question])
        .map_err(|source| guard_git_error(workdir, source))?;
    if !out.status.success() {
        return Err(guard_git_error(
            workdir,
            std::io::Error::other(format!("git directory unreadable ({question})")),
        ));
    }
    guard_git_path(workdir, &out.stdout)
}

/// Pin the checkout and metadata directories used by HEAD and tree reads
/// (decisions 0142 ruling 4, 0162 ruling 4 and 0164).
pub(crate) fn git_dirs_for_ro_guard(workdir: &Path) -> Result<SnapshotGitScope, SnapshotError> {
    git_dirs_for_ro_guard_with(workdir, |dir, specs| {
        rev_parse_output(dir, specs, GitTrust::Container)
    })
}

fn guard_io<T>(path: &Path, result: std::io::Result<T>) -> Result<T, SnapshotError> {
    result.map_err(|source| guard_git_error(path, source))
}

fn expected_enclosing_git_dir(enclosing: &Path) -> Result<(PathBuf, PathBuf), SnapshotError> {
    let dot_git = enclosing.join(".git");
    let meta = guard_io(&dot_git, std::fs::symlink_metadata(&dot_git))?;
    if meta.file_type().is_symlink() {
        return Err(guard_git_error(
            &dot_git,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "enclosing .git must not be a symbolic link",
            ),
        ));
    }
    expected_git_dirs(enclosing).map_err(guard_pin_error)
}

fn classify_ro_guard_config(
    toplevel: &Path,
    common_dir: &Path,
    out: std::io::Result<std::process::Output>,
) -> Result<(), SnapshotError> {
    let out = guard_io(toplevel, out)?;
    if !out.status.success() {
        return Err(guard_git_error(
            toplevel,
            std::io::Error::other("git config unreadable at guard arm"),
        ));
    }
    if worktree_config_enabled(&out.stdout, true) {
        return Err(SnapshotError::WorktreeConfigEnabled {
            path: common_dir.join("config"),
        });
    }
    Ok(())
}

fn refuse_ro_guard_worktree_config(
    toplevel: &Path,
    git_dir: &Path,
    common_dir: &Path,
) -> Result<(), SnapshotError> {
    let pins = GitPins::from_dirs(toplevel, Some(toplevel), git_dir, common_dir);
    let mut cmd = git_command_for(&pins, GitPinTrust::Container);
    cmd.args(["config", "--show-scope", "--null", "--list"]);
    classify_ro_guard_config(toplevel, common_dir, cmd.output())
}

fn git_dirs_for_ro_guard_with(
    workdir: &Path,
    mut ask: impl FnMut(&Path, &[&str]) -> std::io::Result<std::process::Output>,
) -> Result<SnapshotGitScope, SnapshotError> {
    let scope = SnapshotGitScope::new(workdir)?;
    let workdir = scope.workdir();
    let enclosing = workdir.ancestors().find(|dir| has_local_git(dir));
    if let Some(enclosing) = enclosing {
        refuse_primary_commondir(&enclosing.join(".git")).map_err(guard_pin_error)?;
    }
    let out = ask(workdir, &["--show-toplevel"]);
    let Some(toplevel) = classify_ro_guard_git_dirs(workdir, enclosing.is_some(), out)? else {
        return Ok(scope);
    };
    if enclosing != Some(toplevel.as_path()) {
        return Err(guard_git_error(
            workdir,
            std::io::Error::other("Git discovery escaped its checkout boundary"),
        ));
    }
    let (expected_git_dir, expected_common_dir) = expected_enclosing_git_dir(&toplevel)?;
    let git_dir = read_guard_git_path(workdir, "--git-dir", &mut ask)?;
    let canonical_git_dir = guard_io(&git_dir, std::fs::canonicalize(&git_dir))?;
    if canonical_git_dir != expected_git_dir {
        return Err(guard_git_error(
            workdir,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Git directory does not match enclosing .git",
            ),
        ));
    }
    let common_dir = read_guard_git_path(workdir, "--git-common-dir", &mut ask)?;
    let canonical_common_dir = guard_io(&common_dir, std::fs::canonicalize(&common_dir))?;
    if canonical_common_dir != expected_common_dir {
        return Err(guard_git_error(
            workdir,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Git common directory does not match enclosing .git",
            ),
        ));
    }
    refuse_ro_guard_worktree_config(&toplevel, &canonical_git_dir, &canonical_common_dir)?;
    scope.with_checkout(&toplevel, &canonical_git_dir, &canonical_common_dir)
}

#[cfg(test)]
pub(crate) mod tests;
