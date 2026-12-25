//! Runtime Git observation, seat-input projection, and complete patch summary
//! delivery for opt-in gate delta return reads (decision 0109; decision
//! 0154; #1088 Slice 1).
//!
//! All decision logic lives in pure `brokkr_core::gate_read`; this module
//! performs the Git reads (always `--no-renames`, `--literal-pathspecs`,
//! `-c core.attributesFile=/dev/null`, and `-c diff.ignoreSubmodules=none`,
//! never filtering against spoofable mutable branch refs, refusing dirty /
//! `assume-unchanged` / `skip-worktree` worktrees and incomplete/oversized
//! diffs), hydrates journaled records on recovery without re-running Git, and
//! materializes complete, request-scoped patch summaries under
//! `<run_local>/gate-reads/` without following symlinks.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::findings::Finding;
use brokkr_core::gate_read::{
    is_commit_id, plan_gate_read, prior_verdict, GateReadMode, GateReadPlan, GateReadPolicy,
    GateReadRecord, GateReadRecordError, GitDiffObservation, PatchObservation,
};
use brokkr_core::policy::Severity;
use serde_json::Value;
use thiserror::Error;

mod carry;
pub(super) use carry::stamp_follow_ups;
mod dispatch;
mod objects;
mod patch_file;
mod questions;

use super::input::{spelled, RunPath, Unspelled};

use brokkr_hands::hands::{bounded_output_with_input, GitPinError, Unanswered};
use questions::{read_bounded_output, BoundedReadError, Questions};

use crate::snapshot::{
    pin_unanswered, refuse_active_content_filters, verify_repository, SnapshotError,
};

/// Fail-closed dispatch refusal when a journaled delta `gate_read` plan no
/// longer matches the live worktree HEAD or cleanliness (decision 0109;
/// decision 0071 ruling 8).
#[derive(Debug, Error)]
pub(super) enum GateReadDispatchRefusal {
    #[error(
        "delta gate_read planned for HEAD {planned}, but live worktree HEAD is {observed}; \
         refusing stale delta dispatch (decision 0109)"
    )]
    HeadMoved { planned: String, observed: String },
    #[error(
        "delta gate_read planned for clean HEAD {planned}, but worktree is now dirty or \
         unreadable; refusing stale delta dispatch (decision 0109)"
    )]
    WorktreeDirty { planned: String },
    #[error(
        "delta gate_read planned for HEAD {planned}, but the live worktree was not read: \
         {source}; refusing stale delta dispatch (decision 0109)"
    )]
    Unread {
        planned: String,
        #[source]
        source: Box<GitPinError>,
    },
    #[error(
        "delta gate_read planned for HEAD {planned}, but armed gate span read {observed}; \
         refusing stale delta dispatch (decision 0109)"
    )]
    ArmedHeadMoved { planned: String, observed: String },
}

/// Active opt-in gate-read state for the currently dispatched attempt, spent
/// by its terminal event or abandoned span alongside [`super::Engine::covering`].
#[derive(Debug, Clone)]
pub(super) struct ActiveGateRead {
    /// Planned delta HEAD to verify against armed effect/step spans (`None` on `Full`).
    pub(super) planned_delta_head: Option<String>,
    /// True measured worktree cleanliness observed for this opting visit
    /// (`true` if dirty at request or dispatch/arm; stamped on `covered.dirty`).
    pub(super) worktree_dirty: bool,
    /// Why Git gave no answer of that cleanliness, where it gave none.
    pub(super) unread: Option<Unanswered>,
    pub(super) carried_findings: Vec<Finding>,
}

impl ActiveGateRead {
    pub(super) fn from_plan(plan: &GateReadPlan) -> Self {
        match plan {
            GateReadPlan::Delta {
                current_head,
                carried_findings,
                ..
            } => Self {
                planned_delta_head: Some(current_head.clone()),
                worktree_dirty: false,
                unread: None,
                carried_findings: carried_findings.clone(),
            },
            GateReadPlan::Full { worktree_dirty, .. } => Self {
                planned_delta_head: None,
                worktree_dirty: *worktree_dirty,
                unread: None,
                carried_findings: Vec::new(),
            },
        }
    }
}

/// Subdirectory under `<run_local>` where delta patch summaries live.
pub(super) const GATE_READS_DIR: &str = "gate-reads";

/// Maximum byte size of a complete delta patch summary (256 KiB). Diffs
/// exceeding this cap trigger a full read (`delta_bytes_gt`) instead of
/// truncating a delta patch.
pub(super) const MAX_PATCH_BYTES: usize = 262_144;

/// Typed fail-closed error when materializing a delta patch summary fails
/// (decision 0071 ruling 8).
#[derive(Debug, Error)]
pub(super) enum GateReadPatchError {
    #[error("failed to create gate-read patch directory '{}': {source}", path.display())]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "git diff failed while building delta patch for {since_head}..{current_head}: {detail}"
    )]
    GitDiff {
        since_head: String,
        current_head: String,
        detail: String,
    },
    #[error("delta patch for {since_head}..{current_head} is incomplete: {reason}")]
    IncompleteDelta {
        since_head: String,
        current_head: String,
        reason: &'static str,
    },
    #[error("failed to write gate-read patch '{}': {source}", path.display())]
    WriteFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Deterministic patch summary path for `effect_id` under `run_local`.
pub(super) fn patch_summary_path(run_local: &Path, effect_id: &str) -> PathBuf {
    run_local
        .join(GATE_READS_DIR)
        .join(format!("{effect_id}.patch"))
}

/// A request's plan and stable path scope. Deduplicated retries carry a new
/// request sequence even when they reuse the effect identifier.
#[derive(Debug)]
pub(super) struct GateReadRequest {
    pub(super) plan: GateReadPlan,
    /// Original locators used to verify translated carries at publication.
    pub(super) prior_findings: Vec<Finding>,
    retry_seq: Option<u64>,
}

impl GateReadRequest {
    pub(super) fn new(
        plan: GateReadPlan,
        before: &[EventEnvelope],
        effect_id: &str,
        seq: u64,
    ) -> Self {
        Self {
            plan,
            prior_findings: Vec::new(),
            retry_seq: before
                .iter()
                .any(|event| is_effect_request(event, effect_id))
                .then_some(seq),
        }
    }

    pub(super) fn patch_path(&self, run_local: &Path, effect_id: &str) -> PathBuf {
        match self.retry_seq {
            Some(seq) => patch_summary_path(run_local, &format!("{effect_id}-{seq}")),
            None => patch_summary_path(run_local, effect_id),
        }
    }
}

fn is_effect_request(event: &EventEnvelope, effect_id: &str) -> bool {
    event.event_type == EventType::EffectRequested
        && event.payload.get("effect_id").and_then(Value::as_str) == Some(effect_id)
}

/// Compute a fresh [`GateReadPlan`] at `effect/requested` time for an opting
/// gate seat.
pub(super) fn plan_for_request(
    repo: &Path,
    trust: GitTrust,
    events: &[EventEnvelope],
    phase: (&str, Option<Severity>),
    policy: &GateReadPolicy,
) -> GateReadPlan {
    let (phase, threshold) = phase;
    let prior = prior_verdict(events, phase);
    let prior_head = prior.as_ref().and_then(|verdict| verdict.delta_base());
    let mut objects = objects::ObjectReader::new(repo, trust);
    let git = observe_git_diff(repo, prior_head, trust, &mut objects);
    let changed = match &git {
        GitDiffObservation::Delta { changed_files, .. } => changed_files.clone(),
        GitDiffObservation::Unreadable
        | GitDiffObservation::HeadOnly { .. }
        | GitDiffObservation::AncestorLost { .. }
        | GitDiffObservation::WorktreeDirty { .. } => Vec::new(),
    };
    let plan = plan_gate_read(policy, prior.as_ref(), git);
    carry::place(plan, &changed, threshold, &mut objects)
}

/// Reconstruct the journaled [`GateReadPlan`] for an already-requested
/// `effect_id` purely from `events` (zero Git calls on recovery/execution).
/// Scans from the latest `effect/requested` for `effect_id` so retried
/// deduplicated effects read the fresh plan. Fails closed if malformed.
pub(super) fn plan_for_existing_effect(
    events: &[EventEnvelope],
    phase: &str,
    effect_id: &str,
) -> Result<Option<GateReadRequest>, GateReadRecordError> {
    let Some(index) = events
        .iter()
        .rposition(|event| is_effect_request(event, effect_id))
    else {
        return Ok(None);
    };
    let event = &events[index];
    let Some(record) = GateReadRecord::read(&event.payload)? else {
        return Ok(None);
    };
    let before = &events[..index];
    let prior = prior_verdict(before, phase);
    let plan = GateReadPlan::from_record(&record, prior.as_ref())?;
    let mut request = GateReadRequest::new(plan, before, effect_id, event.seq);
    request.prior_findings = prior.map_or_else(Vec::new, |verdict| verdict.findings);
    Ok(Some(request))
}

/// Project the journal plan into the gate-read field of a seat's input.
/// A delta requires a patch path that can be spelled as text. A full read
/// needs no path.
pub(super) fn input_for_plan(
    plan: &GateReadPlan,
    patch_path: &Path,
) -> Result<brokkr_core::gate_read::GateReadInput, Unspelled> {
    let patch_path = match plan.mode() {
        GateReadMode::Full => String::new(),
        GateReadMode::Delta => spelled(patch_path, RunPath::GateReadPatch)?.to_owned(),
    };
    Ok(plan.to_input(patch_path))
}

/// Forward `gate_read` metadata from a seat input to a panel member or
/// sequence step input when present.
pub(super) fn forward_input(target: &mut Value, seat_input: &Value) {
    if !seat_input["gate_read"].is_null() {
        target["gate_read"] = seat_input["gate_read"].clone();
    }
}

use super::worktree::CheckoutError;
pub(super) use super::worktree::GitTrust;

/// Disable repo hooks, fsmonitor, replace refs, and lazy fetches on all
/// gate-read paths.
fn git_cmd(repo: &Path, trust: GitTrust) -> Result<Command, brokkr_hands::hands::GitPinError> {
    let mut cmd = super::worktree::git_command(repo, trust)?;
    cmd.env("GIT_NO_LAZY_FETCH", "1");
    Ok(cmd)
}

/// The trust preflight Git reads use: container keeps its exact trust, while
/// namespace ownership reads widen to the verify-snapshot exact scope.
fn preflight_trust(trust: GitTrust) -> GitTrust {
    match trust {
        GitTrust::Container => GitTrust::Container,
        GitTrust::Ownership | GitTrust::VerifySnapshot => GitTrust::VerifySnapshot,
    }
}

/// Gate-read preflights share the snapshot checks and keep their original
/// command outside container. Under container, every read uses exact trust.
fn preflight_git(
    repo: &Path,
    trust: GitTrust,
) -> Result<Command, brokkr_hands::hands::GitPinError> {
    git_cmd(repo, preflight_trust(trust))
}

/// Observe repository HEAD, worktree cleanliness (on every visit including
/// `first_visit`), ancestry from `prior_head`, exact commit-to-commit changed
/// file list (`prior_head..HEAD`), and complete bounded patch status.
fn observe_git_diff(
    repo: &Path,
    prior_head: Option<&str>,
    trust: GitTrust,
    objects: &mut objects::ObjectReader,
) -> GitDiffObservation {
    let asked = objects.questions();
    let resolve = || super::worktree::resolve_pins(repo, trust);
    let Some(pins) = asked.ask(resolve, pin_unanswered) else {
        return GitDiffObservation::Unreadable;
    };
    let make = || {
        let mut cmd = super::worktree::command_from_pins(&pins, trust);
        cmd.env("GIT_NO_LAZY_FETCH", "1");
        cmd
    };
    let read_patch = |args: &[&str]| {
        let patch = || read_bounded_patch(make().args(args));
        asked.ask(patch, BoundedReadError::unanswered)
    };
    observe_git_diff_with(
        prior_head,
        observe_worktree(repo, trust, true, &asked),
        |args| asked.output(make().args(args)),
        |since, head| is_ancestor(since, head, objects),
        read_patch,
    )
}

/// Whether `repo` is clean of tracked edits, non-`.forge` untracked files,
/// `assume-unchanged` entries, and `skip-worktree` entries. A Git that gave no
/// answer says why.
fn worktree_clean(repo: &Path, trust: GitTrust) -> Result<bool, Unanswered> {
    let asked = Questions::default();
    let state = observe_worktree(repo, trust, true, &asked);
    let clean = state == WorktreeState::Clean;
    asked.cause().map_or(Ok(clean), |cause| Err(cause.clone()))
}

/// Filter preflight must precede Git's first worktree inspection. In particular,
/// disabling global attributes still leaves repository attributes active.
fn observe_worktree(
    repo: &Path,
    trust: GitTrust,
    allow_forge: bool,
    asked: &Questions,
) -> WorktreeState {
    let resolve = || super::worktree::resolve_pinned_checkout(repo, trust);
    let Some(pinned) = asked.ask(resolve, CheckoutError::unanswered) else {
        return WorktreeState::Unreadable;
    };
    let pinned_cmd = || {
        let mut cmd = super::worktree::pinned_git_command(repo, trust, &pinned);
        cmd.env("GIT_NO_LAZY_FETCH", "1");
        cmd
    };
    let filters = || refuse_active_content_filters(pinned_cmd);
    if asked.ask(filters, SnapshotError::unanswered).is_none() {
        return WorktreeState::Unreadable;
    }
    let run_git = |args: &[&str]| asked.output(pinned_cmd().args(args));
    let check_ignore = |stdin: &[u8]| {
        let mut cmd = pinned_cmd();
        cmd.args(CHECK_IGNORE_ARGS);
        let answer = || bounded_output_with_input(&mut cmd, stdin);
        asked.ask(answer, |cause| Some(cause))
    };
    worktree_state(&run_git, check_ignore, allow_forge, |gitlinks| {
        observe_submodules((repo, trust), asked, &run_git, gitlinks)
    })
}

/// `check-ignore` naming, for each `-z` path on stdin, the rule that decides
/// it, a path no rule matches included (`-n`), with user configuration's
/// exclude file switched off.
const CHECK_IGNORE_ARGS: [&str; 7] = [
    "-c",
    "core.excludesFile=/dev/null",
    "check-ignore",
    "-v",
    "-n",
    "-z",
    "--stdin",
];

/// Inspect populated submodules individually so each one's filter preflight
/// runs before Git inspects that worktree.
fn observe_submodules(
    (repo, trust): (&Path, GitTrust),
    asked: &Questions,
    run_git: &impl Fn(&[&str]) -> Option<Output>,
    gitlinks: Vec<&[u8]>,
) -> WorktreeState {
    if gitlinks.is_empty() {
        return WorktreeState::Clean;
    }
    let Some(top) = git_stdout(run_git, &["rev-parse", "--show-toplevel"]) else {
        return WorktreeState::Unreadable;
    };
    let top = repo.join(OsStr::from_bytes(top.strip_suffix(b"\n").unwrap_or(&top)));
    for path in gitlinks {
        let submodule = match super::worktree::populated_submodule(&top, path) {
            Ok(Some(sub)) => sub,
            Ok(None) => continue,
            Err(()) => return WorktreeState::Unreadable,
        };
        let own_root = || verify_repository(&submodule, preflight_git(&submodule, trust)?);
        if asked.ask(own_root, SnapshotError::unanswered).is_none() {
            return WorktreeState::Unreadable;
        }
        let state = observe_worktree(&submodule, trust, false, asked);
        if state != WorktreeState::Clean {
            return state;
        }
    }
    WorktreeState::Clean
}

/// Closure seam for [`observe_git_diff`] (decision 0071 ruling 2).
fn observe_git_diff_with(
    prior_head: Option<&str>,
    wt: WorktreeState,
    run_git: impl Fn(&[&str]) -> Option<Output>,
    ancestry: impl FnOnce(&str, &str) -> Ancestry,
    read_patch: impl Fn(&[&str]) -> Option<Option<Vec<u8>>>,
) -> GitDiffObservation {
    let current_head = git_commit_output(&run_git, &["rev-parse", "--verify", "--quiet", "HEAD"]);
    let worktree_dirty = wt != WorktreeState::Clean;
    let Some(since_head) = prior_head else {
        return GitDiffObservation::HeadOnly {
            current_head,
            worktree_dirty,
        };
    };
    let Some(current_head) = current_head else {
        return GitDiffObservation::Unreadable;
    };
    let ancestry_exceeds_budget = match ancestry(since_head, &current_head) {
        Ancestry::Proven => false,
        Ancestry::BudgetExceeded => true,
        Ancestry::Lost => {
            return GitDiffObservation::AncestorLost {
                current_head,
                worktree_dirty,
            }
        }
    };
    match wt {
        WorktreeState::Clean => {}
        WorktreeState::Dirty => return GitDiffObservation::WorktreeDirty { current_head },
        WorktreeState::Unreadable => return GitDiffObservation::Unreadable,
    }
    let Some((changed_files, has_binary)) = diff_numstat(&run_git, since_head, &current_head)
    else {
        return GitDiffObservation::Unreadable;
    };
    let Some(has_gitlink) = diff_has_gitlink(&run_git, since_head, &current_head) else {
        return GitDiffObservation::Unreadable;
    };
    let Some(patch) = observe_patch(
        &read_patch,
        since_head,
        &current_head,
        &changed_files,
        has_binary || has_gitlink,
    ) else {
        return GitDiffObservation::Unreadable;
    };
    // A clean checkout still supplies the earlier trigger facts after the
    // ancestry budget runs out. The byte limit then prevents delta admission.
    let patch = if patch == PatchObservation::Complete && ancestry_exceeds_budget {
        PatchObservation::ExceedsMaxBytes
    } else {
        patch
    };
    GitDiffObservation::Delta {
        current_head,
        changed_files,
        patch,
    }
}

/// `read_patch` gives none where Git gives no patch, and an inner none where
/// it is over the cap. `incomplete` holds when the set has a binary entry or a gitlink, neither
/// of which a text patch can carry.
fn observe_patch(
    read_patch: &impl Fn(&[&str]) -> Option<Option<Vec<u8>>>,
    since_head: &str,
    current_head: &str,
    changed_files: &[String],
    incomplete: bool,
) -> Option<PatchObservation> {
    if incomplete {
        return Some(PatchObservation::IncompleteBinary);
    }
    if changed_files.is_empty() {
        return Some(PatchObservation::Complete);
    }
    let patch = read_patch(&diff_patch_args(since_head, current_head))?;
    Some(classify_patch(patch.as_deref()))
}

enum Ancestry {
    Proven,
    Lost,
    BudgetExceeded,
}

fn is_ancestor(since: &str, head: &str, objects: &mut objects::ObjectReader) -> Ancestry {
    if objects::proves_ancestry(since, head, |id| objects.read("commit", id)) {
        Ancestry::Proven
    } else if objects.exceeded() {
        Ancestry::BudgetExceeded
    } else {
        Ancestry::Lost
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorktreeState {
    Clean,
    Dirty,
    Unreadable,
}

/// Use status for tracked edits, then admit an untracked path only under a
/// tracked ignore rule (decision 0109 ruling 9, the untracked rule). Every
/// untracked entry is listed with no ignore rule applied (`--directory`
/// collapses a wholly untracked directory to one entry), and `check-ignore`
/// names the rule that ignores each, so an untracked `.gitignore`, the
/// repository's `info/exclude` and user configuration hide nothing.
fn worktree_state(
    run_git: &impl Fn(&[&str]) -> Option<Output>,
    check_ignore: impl FnOnce(&[u8]) -> Option<Output>,
    allow_forge: bool,
    submodules: impl FnOnce(Vec<&[u8]>) -> WorktreeState,
) -> WorktreeState {
    let Some(status) = git_stdout(
        run_git,
        &[
            "-c",
            "core.attributesFile=/dev/null",
            "status",
            "--ignore-submodules=dirty",
            "--porcelain=v1",
            "-z",
            "--untracked-files=no",
        ],
    ) else {
        return WorktreeState::Unreadable;
    };
    if !status.is_empty() {
        return WorktreeState::Dirty;
    }
    let Some(index) = git_stdout(
        run_git,
        &["ls-files", "-v", "--stage", "-z", "--full-name", "--", ":/"],
    ) else {
        return WorktreeState::Unreadable;
    };
    if classify_ls_files_v_z(&index) != WorktreeState::Clean {
        return WorktreeState::Dirty;
    }
    let Some(untracked) = git_stdout(
        run_git,
        &[
            "ls-files",
            "-z",
            "--others",
            "--directory",
            "--no-empty-directory",
            "--full-name",
            "--",
            ":/",
        ],
    ) else {
        return WorktreeState::Unreadable;
    };
    let state = untracked_state(&untracked, &index, allow_forge, check_ignore);
    if state != WorktreeState::Clean {
        return state;
    }
    submodules(gitlink_paths(&index).collect())
}

fn gitlink_paths(index: &[u8]) -> impl Iterator<Item = &[u8]> {
    index.split(|&byte| byte == 0).filter_map(|record| {
        let entry = record.strip_prefix(b"H 160000 ")?;
        let tab = entry.iter().position(|&b| b == b'\t')?;
        Some(&entry[tab + 1..])
    })
}

/// Clean when every untracked entry, the engine's own top-level `.forge`
/// aside where `allow_forge`, is ignored by a tracked rule. Each entry goes to
/// `check-ignore` as a top-relative `:(top)` pathspec.
fn untracked_state(
    untracked: &[u8],
    index: &[u8],
    allow_forge: bool,
    check_ignore: impl FnOnce(&[u8]) -> Option<Output>,
) -> WorktreeState {
    let mut stdin = Vec::new();
    let mut entries = 0;
    for entry in untracked.split(|&byte| byte == 0) {
        if entry.is_empty()
            || (allow_forge && (entry == b".forge" || entry.starts_with(b".forge/")))
        {
            continue;
        }
        stdin.extend_from_slice(b":(top)");
        stdin.extend_from_slice(entry);
        stdin.push(0);
        entries += 1;
    }
    if entries == 0 {
        return WorktreeState::Clean;
    }
    let Some(out) = check_ignore(&stdin) else {
        return WorktreeState::Unreadable;
    };
    if !matches!(out.status.code(), Some(0 | 1)) {
        return WorktreeState::Unreadable;
    }
    let tracked = index
        .split(|&byte| byte == 0)
        .filter_map(|record| Some(&record[record.iter().position(|&b| b == b'\t')? + 1..]))
        .collect();
    classify_ignore_records(&out.stdout, entries, &tracked)
}

/// Each `-z` record is `source, line, pattern, path`, one per entry in order.
/// An entry is admitted only when its source is a tracked path and its pattern
/// is not a negation: a path matching `!keep.log` prints its record yet is not
/// ignored, and a path no rule matches prints an empty source.
fn classify_ignore_records(
    stdout: &[u8],
    entries: usize,
    tracked: &BTreeSet<&[u8]>,
) -> WorktreeState {
    let mut fields = stdout.split(|&byte| byte == 0);
    for _ in 0..entries {
        let (Some(source), Some(_), Some(pattern), Some(_)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return WorktreeState::Unreadable;
        };
        if pattern.starts_with(b"!") || !tracked.contains(source) {
            return WorktreeState::Dirty;
        }
    }
    match (fields.next(), fields.next()) {
        (Some([]), None) => WorktreeState::Clean,
        _ => WorktreeState::Unreadable,
    }
}

fn classify_ls_files_v_z(stdout: &[u8]) -> WorktreeState {
    for record in stdout.split(|&byte| byte == 0) {
        if record.is_empty() {
            continue;
        }
        if record.len() < 3 || record[0] != b'H' || record[1] != b' ' {
            return WorktreeState::Dirty;
        }
    }
    WorktreeState::Clean
}

fn git_stdout(run_git: &impl Fn(&[&str]) -> Option<Output>, args: &[&str]) -> Option<Vec<u8>> {
    let out = run_git(args)?;
    out.status.success().then_some(out.stdout)
}

fn git_text_output(run_git: &impl Fn(&[&str]) -> Option<Output>, args: &[&str]) -> Option<String> {
    let text = String::from_utf8(git_stdout(run_git, args)?)
        .ok()?
        .trim()
        .to_string();
    (!text.is_empty()).then_some(text)
}

fn git_commit_output(
    run_git: &impl Fn(&[&str]) -> Option<Output>,
    args: &[&str],
) -> Option<String> {
    git_text_output(run_git, args).filter(|sha| is_commit_id(sha))
}

fn diff_numstat(
    run_git: &impl Fn(&[&str]) -> Option<Output>,
    a: &str,
    b: &str,
) -> Option<(Vec<String>, bool)> {
    let stdout = git_stdout(run_git, &diff_listing_args("--numstat", a, b))?;
    let mut paths = Vec::new();
    let mut has_binary = false;
    for entry in stdout.split(|&byte| byte == 0) {
        if entry.is_empty() {
            continue;
        }
        let mut fields = entry.splitn(3, |&byte| byte == b'\t');
        let added = fields.next()?;
        let deleted = fields.next()?;
        let raw_path = fields.next()?;
        if added == b"-" || deleted == b"-" {
            has_binary = true;
        }
        let path = std::str::from_utf8(raw_path).ok()?;
        if path.is_empty() {
            return None;
        }
        paths.push(path.to_string());
    }
    paths.sort();
    paths.dedup();
    Some((paths, has_binary))
}

/// The commit-to-commit listing in `format`, under the same hardening as the
/// patch: no renames, no attribute or submodule configuration that hides an
/// entry, and paths as literal bytes.
fn diff_listing_args<'a>(format: &'a str, a: &'a str, b: &'a str) -> [&'a str; 14] {
    [
        "-c",
        "core.attributesFile=/dev/null",
        "--literal-pathspecs",
        "diff",
        "--ignore-submodules=none",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        format,
        "--no-abbrev",
        "-z",
        a,
        b,
        "--",
    ]
}

/// Whether any entry of the set has the gitlink mode `160000` on either side
/// (decision 0109 ruling 9, completeness rule 4): a submodule pointer is a
/// commit id in another repository, and no patch carries its text. Each `-z`
/// raw record is its `:<old mode> <new mode> ...` header then one path;
/// anything else is unreadable.
fn diff_has_gitlink(
    run_git: &impl Fn(&[&str]) -> Option<Output>,
    a: &str,
    b: &str,
) -> Option<bool> {
    let stdout = git_stdout(run_git, &diff_listing_args("--raw", a, b))?;
    Some(
        objects::raw_entries(&stdout)?
            .iter()
            .any(objects::RawEntry::has_gitlink),
    )
}

fn diff_patch_args<'a>(since_head: &'a str, current_head: &'a str) -> [&'a str; 22] {
    [
        "-c",
        "core.attributesFile=/dev/null",
        "-c",
        "diff.submodule=short",
        "diff",
        "--ignore-submodules=none",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--stat",
        "--patch",
        "--unified=3",
        "--output-indicator-new=+",
        "--output-indicator-old=-",
        "--output-indicator-context= ",
        "--no-color",
        "--no-relative",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        since_head,
        current_head,
        "--",
    ]
}

/// The patch `cmd` prints, or none where it is over the cap.
fn read_bounded_patch(cmd: &mut Command) -> Result<Option<Vec<u8>>, BoundedReadError> {
    read_bounded_output(cmd, MAX_PATCH_BYTES)
}

/// What a delta may make of `patch`, none where it is over the cap.
fn classify_patch(patch: Option<&[u8]>) -> PatchObservation {
    let Some(bytes) = patch else {
        return PatchObservation::ExceedsMaxBytes;
    };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return PatchObservation::IncompleteBinary;
    };
    if text.lines().any(is_git_binary_notice) {
        return PatchObservation::IncompleteBinary;
    }
    PatchObservation::Complete
}

fn is_git_binary_notice(line: &str) -> bool {
    (line.starts_with("Binary files ") && line.ends_with(" differ")) || line == "GIT binary patch"
}

/// Materialize a complete, non-truncated patch summary file for a `Delta` plan
/// at `path`, refusing symlinks in its path and publishing only a complete file.
pub(super) fn write_patch_summary(
    repo: &Path,
    trust: GitTrust,
    plan: &GateReadPlan,
    prior_findings: &[Finding],
    path: &Path,
) -> Result<(), GateReadPatchError> {
    let GateReadPlan::Delta {
        since_head,
        current_head,
        changed_files_total,
        standing_findings,
        carried_findings,
        ..
    } = plan
    else {
        return Ok(());
    };
    let text = render_patch_summary(repo, trust, since_head, current_head, *changed_files_total)?;
    let coverage = carry::PatchCoverage::new(repo, trust, since_head, current_head, &text);
    let reason = if !carry::covers_standing(&coverage, standing_findings) {
        Some("generated diff no longer covers a standing finding")
    } else if !carry::preserves_carried(&coverage, carried_findings, prior_findings) {
        Some("generated diff no longer preserves a carried finding")
    } else {
        None
    };
    if let Some(reason) = reason {
        return Err(GateReadPatchError::IncompleteDelta {
            since_head: since_head.clone(),
            current_head: current_head.clone(),
            reason,
        });
    }
    patch_file::write(repo, path, &text)
}

fn render_patch_summary(
    repo: &Path,
    trust: GitTrust,
    since_head: &str,
    current_head: &str,
    changed_files_total: usize,
) -> Result<String, GateReadPatchError> {
    if changed_files_total == 0 {
        return Ok(format!(
            "# Empty delta: no changed files between {since_head} and {current_head}\n"
        ));
    }
    let mut cmd = git_cmd(repo, trust).map_err(|err| GateReadPatchError::GitDiff {
        since_head: since_head.to_string(),
        current_head: current_head.to_string(),
        detail: err.to_string(),
    })?;
    let patch =
        read_bounded_patch(cmd.args(diff_patch_args(since_head, current_head))).map_err(|err| {
            GateReadPatchError::GitDiff {
                since_head: since_head.to_string(),
                current_head: current_head.to_string(),
                detail: err.to_string(),
            }
        })?;
    match classify_patch(patch.as_deref()) {
        PatchObservation::Complete => {
            let bytes = patch.expect("classify_patch read a patch within the cap");
            Ok(String::from_utf8(bytes).expect("classify_patch verified valid UTF-8"))
        }
        PatchObservation::ExceedsMaxBytes => Err(GateReadPatchError::IncompleteDelta {
            since_head: since_head.to_string(),
            current_head: current_head.to_string(),
            reason: "generated diff exceeds 256 KiB cap",
        }),
        PatchObservation::IncompleteBinary => Err(GateReadPatchError::IncompleteDelta {
            since_head: since_head.to_string(),
            current_head: current_head.to_string(),
            reason: "generated diff contains binary or non-text changes",
        }),
    }
}

#[cfg(test)]
mod tests;
