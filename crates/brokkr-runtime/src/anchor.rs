//! Git-ref anchoring: tamper-EVIDENCE, not tamper-proofing (the
//! referee-era lore in reference/handoff-protocol.md, ported). Every
//! anchor is a commit on `refs/forge/<run_id>` recording the journal's
//! seq, head hash, and the repository HEAD it vouches for. Its tree
//! carries the canonical NDJSON, so the ref can be pushed under
//! `refs/heads/brokkr-runs/<run_id>` and verified without publishing the
//! operator's SQLite journal (decision 0033). Commit objects are
//! content-addressed, so a consistent rewrite of the database still
//! fails against the ref chain. Built with plumbing on a dedicated ref:
//! the index, working tree, and checked-out branch are never touched.
//! The ref carries no signature — anyone able to run git here can
//! rebuild it; it raises the cost of forgery and makes honest corruption
//! visible (the signing service stays deferred, decision 0008).

use std::path::{Path, PathBuf};

use brokkr_core::decision::ReviewedHeads;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_hands::hands::{
    bounded_output, bounded_output_with_input, git_command_for, GitPinError, GitPinTrust, GitPins,
    HandsBoundary, Unanswered,
};
use brokkr_store::Store;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use thiserror::Error;

/// Every anchor version this engine has written and still reads. An
/// anchor naming any other version is refused, never guessed at.
const KNOWN_ANCHORS: [&str; 3] = [
    "forge.journal-anchor/v1",
    "forge.journal-anchor/v2",
    "forge.journal-anchor/v3",
];

#[derive(Debug, Error)]
pub enum AnchorError {
    #[error("git {verb} failed: {detail}")]
    Git { verb: &'static str, detail: String },
    /// Git never started, or stalled: what it was asked is unknown.
    #[error("git gave no answer: {0}")]
    Unanswered(#[from] Unanswered),
    #[error(transparent)]
    Pin(#[from] GitPinError),
    #[error(transparent)]
    Store(#[from] brokkr_store::StoreError),
    #[error("anchor mismatch: {0}")]
    Mismatch(String),
    #[error("no anchor ref for run '{0}'")]
    NoAnchor(String),
}

/// `asked`'s answer, or none where Git answered with a failure: a ref or an
/// object it does not hold. A Git that gave no answer refuses, and nothing
/// after it is asked.
fn answered<T>(asked: Result<T, AnchorError>) -> Result<Option<T>, AnchorError> {
    match asked {
        Err(AnchorError::Git { .. }) => Ok(None),
        asked => asked.map(Some),
    }
}

/// Run git and return its stdout trimmed: a sha, a ref name, a message.
fn git_under(
    pins: &GitPins,
    trust: GitPinTrust,
    args: &[&str],
    stdin: Option<&str>,
) -> Result<String, AnchorError> {
    git_raw(pins, trust, args, stdin).map(|out| out.trim().to_string())
}

const FALLBACK_ANCHOR_AUTHOR_NAME: &str = "Brokkr Anchor";
const FALLBACK_ANCHOR_AUTHOR_EMAIL: &str = "brokkr-anchor@local";

/// Ask `command` one question, `stdin` on its input, for the plumbing
/// helpers `anchor` and `keep_refs` share.
pub(crate) fn ask_git(
    command: &mut std::process::Command,
    stdin: Option<&str>,
) -> Result<std::process::Output, Unanswered> {
    match stdin {
        Some(input) => bounded_output_with_input(command, input.as_bytes()),
        None => bounded_output(command),
    }
}

/// Run git and return its stdout byte for byte. A diff fed to `patch-id
/// --verbatim` must keep its final newline and any trailing space, or the
/// id here and the id the gate computes from a pipe disagree.
fn git_raw(
    pins: &GitPins,
    trust: GitPinTrust,
    args: &[&str],
    stdin: Option<&str>,
) -> Result<String, AnchorError> {
    let out = ask_git(git_command_for(pins, trust).args(args), stdin)?;
    finish_git_output(args, out)
}

fn anchor_commit_identity(
    repo: &Path,
    boundary: HandsBoundary,
) -> Result<Vec<(String, String)>, GitPinError> {
    let mut env = brokkr_hands::hands::git_facts_for(repo, boundary)?.identity;
    if !env.iter().any(|(k, _)| k == "GIT_AUTHOR_NAME") {
        env.push(("GIT_AUTHOR_NAME".into(), FALLBACK_ANCHOR_AUTHOR_NAME.into()));
        env.push((
            "GIT_COMMITTER_NAME".into(),
            FALLBACK_ANCHOR_AUTHOR_NAME.into(),
        ));
    }
    if !env.iter().any(|(k, _)| k == "GIT_AUTHOR_EMAIL") {
        env.push((
            "GIT_AUTHOR_EMAIL".into(),
            FALLBACK_ANCHOR_AUTHOR_EMAIL.into(),
        ));
        env.push((
            "GIT_COMMITTER_EMAIL".into(),
            FALLBACK_ANCHOR_AUTHOR_EMAIL.into(),
        ));
    }
    Ok(env)
}

fn finish_git_output(args: &[&str], out: std::process::Output) -> Result<String, AnchorError> {
    if !out.status.success() {
        return Err(AnchorError::Git {
            verb: "command",
            detail: format!("{args:?}: {}", String::from_utf8_lossy(&out.stderr).trim()),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Canonical path when `repo` itself (never an ancestor) is an explicit bare
/// Git repository (`core.bare = true`, no local `.git` entry) that passes Git's
/// `safe.directory` ownership check for `boundary`. Allows `verify` to inspect
/// restored bare repositories (decision 0141) — including relative `--repo`
/// paths — under `safe.bareRepository=explicit` while preserving namespace
/// ownership refusals (decision 0162 ruling 4) and refusing implicit ancestor
/// discovery or planted `core.bare=false` directories (decision 0164).
/// A repository the pin refuses, or Git gave no answer of, refuses with that
/// cause and is asked nothing more.
fn is_explicit_bare_repo(
    repo: &Path,
    boundary: HandsBoundary,
) -> Result<Option<PathBuf>, GitPinError> {
    if brokkr_hands::hands::has_local_git(repo) {
        return Ok(None);
    }
    let pins = GitPins::resolve_explicit_bare(repo, GitPinTrust::from(boundary))?;
    let canonical = |path: &Path| std::fs::canonicalize(path).ok();
    let git_dir = pins.and_then(|pins| canonical(pins.git_dir()?));
    Ok(git_dir.filter(|git_dir| canonical(repo).as_ref() == Some(git_dir)))
}

fn verify_git_pinned(
    pins: &GitPins,
    trust: GitPinTrust,
    args: &[&str],
) -> Result<String, AnchorError> {
    git_under(pins, trust, args, None)
}

fn ref_name(run_id: &str) -> String {
    format!("refs/forge/{run_id}")
}

/// The run, not the caller's current checkout, says which commit was
/// reviewed and then drift-checked at ship. One repository is the
/// delivered shape today, so more than one recorded realm is ambiguous
/// and vouches for nothing rather than picking one by map order.
fn vouched_head(events: &[EventEnvelope]) -> Option<String> {
    let recorded = events.iter().rev().find_map(|event| {
        (event.event_type == EventType::TransitionDecided)
            .then(|| ReviewedHeads::recorded_in(&event.payload))
            .flatten()
    })?;
    let head = recorded.sole()?;
    (head.len() == 40 && head.chars().all(|character| character.is_ascii_hexdigit()))
        .then(|| head.to_ascii_lowercase())
}

/// The branch a slice is measured against (decision 0038 ruling 1): the
/// remote's HEAD when the repository names one, else a local `main`,
/// else a local `master`. A repository with none of them has no branch
/// to measure against, and says so with `None`.
fn default_branch_under(pins: &GitPins, trust: GitPinTrust) -> Result<Option<String>, AnchorError> {
    let remote = ["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"];
    if let Some(named) = answered(git_under(pins, trust, &remote, None))? {
        return Ok(Some(named));
    }
    for name in ["main", "master"] {
        let local = format!("refs/heads/{name}");
        let args = ["rev-parse", "--verify", "-q", &local];
        if answered(git_under(pins, trust, &args, None))?.is_some() {
            return Ok(Some(name.to_string()));
        }
    }
    Ok(None)
}

/// What the slice changed, per file (decision 0038 ruling 1): the
/// merge-base of the vouched head with the default branch, and for every
/// path the diff from that base touches, the stable patch id of that
/// file's diff. Ancestry is not in the id, so a clean rebase keeps every
/// entry; a changed hunk moves exactly the entry it lives in. Whitespace
/// IS in the id (`--verbatim`): a space is semantic in shell, YAML and
/// Python, and `--stable` alone strips it, so a re-indented hunk would
/// keep a vouch it no longer earns. Renames are never paired: a moved
/// file is a deletion and an addition, each a path like any other, so no
/// path leaves the map by being moved. `None` when there is no branch to
/// measure against.
///
/// The diff is plumbing (`diff-tree`), so no reader's `diff.*`
/// configuration — `noprefix`, `external`, `algorithm` — moves the id
/// between the machine that anchored and the machine that judges; the
/// pathspec is literal, so `:`, `*` and `[` in a path name that path and
/// nothing else; the path is unquoted, so a non-ASCII name is looked up as
/// itself. The gate (`scripts/delivered-by-brokkr.sh`) takes the same
/// diff, and a test holds the two invocations equal.
const PATCH_DIFF: [&str; 6] = [
    "--literal-pathspecs",
    "-c",
    "core.quotePath=false",
    "diff-tree",
    "-r",
    "--no-renames",
];

/// Every path the tree at `to` differs from the tree at `from` in, under
/// `PATCH_DIFF`: renames unpaired, names unquoted, no reader config. The
/// one reader for both the anchor's patch map and the docs tier inside
/// the run (decision 0039) — a second diff, taken through porcelain,
/// would quote a non-ASCII name into one no class pattern matches.
/// `None` when git cannot take the diff (a commit it does not have).
pub(crate) fn changed_paths_under(
    repo: &Path,
    from: &str,
    to: &str,
    boundary: HandsBoundary,
) -> Option<Vec<String>> {
    let trust = GitPinTrust::from(boundary);
    let pins = GitPins::resolve(repo, trust).ok()?;
    changed_paths_pinned(&pins, trust, from, to).ok().flatten()
}

fn changed_paths_pinned(
    pins: &GitPins,
    trust: GitPinTrust,
    from: &str,
    to: &str,
) -> Result<Option<Vec<String>>, AnchorError> {
    let mut list = PATCH_DIFF.to_vec();
    list.extend(["--name-only", from, to]);
    let listed = answered(git_under(pins, trust, &list, None))?;
    Ok(listed.map(|listed| listed.lines().map(str::to_string).collect()))
}

type PatchIdentity = (String, Map<String, Value>);

fn patch_identity(
    pins: &GitPins,
    trust: GitPinTrust,
    head: &str,
) -> Result<Option<PatchIdentity>, AnchorError> {
    patch_identity_with(
        || default_branch_under(pins, trust),
        |branch| answered(git_under(pins, trust, &["merge-base", branch, head], None)),
        |base| changed_paths_pinned(pins, trust, base, head),
        |base, path| answered(patch_id(pins, trust, [base, head], path)),
    )
}

fn patch_identity_with(
    default_branch: impl FnOnce() -> Result<Option<String>, AnchorError>,
    merge_base: impl FnOnce(&str) -> Result<Option<String>, AnchorError>,
    changed_paths: impl FnOnce(&str) -> Result<Option<Vec<String>>, AnchorError>,
    mut patch_id_for: impl FnMut(&str, &str) -> Result<Option<String>, AnchorError>,
) -> Result<Option<PatchIdentity>, AnchorError> {
    let Some(branch) = default_branch()? else {
        return Ok(None);
    };
    let Some(base) = merge_base(&branch)? else {
        return Ok(None);
    };
    let Some(paths) = changed_paths(&base)? else {
        return Ok(None);
    };
    let mut patch = Map::new();
    for path in paths {
        let Some(id) = patch_id_for(&base, &path)? else {
            return Ok(None);
        };
        let Some(id) = id.split_whitespace().next() else {
            return Ok(None);
        };
        patch.insert(path, Value::String(id.to_string()));
    }
    Ok(Some((base, patch)))
}

/// What `patch-id` prints of `path`'s diff between the two commits.
fn patch_id(
    pins: &GitPins,
    trust: GitPinTrust,
    [base, head]: [&str; 2],
    path: &str,
) -> Result<String, AnchorError> {
    let mut one = PATCH_DIFF.to_vec();
    one.extend([
        "--no-ext-diff",
        "--no-textconv",
        "-p",
        base,
        head,
        "--",
        path,
    ]);
    let diff = git_raw(pins, trust, &one, None)?;
    git_under(pins, trust, &["patch-id", "--verbatim"], Some(&diff))
}

/// Append an anchor commit for the run's current journal head. Chains to
/// the previous anchor when one exists. Returns the commit sha.
pub fn anchor(store: &Store, repo: &Path, run_id: &str) -> Result<String, AnchorError> {
    let head = store.head_hash(run_id)?;
    let journal = store.export_ndjson(run_id)?;
    let events = store.load(run_id)?;
    let boundary = crate::container::manifest_boundary(&events);
    anchor_verified(head, &journal, &events, repo, run_id, boundary)
}

pub(crate) fn anchor_in_store(
    store: &crate::engine::EngineStore,
    repo: &Path,
    run_id: &str,
    boundary: HandsBoundary,
) -> Result<String, AnchorError> {
    let head = store.head(run_id)?;
    let journal = store.export_ndjson(run_id)?;
    let events = store.load(run_id)?;
    anchor_verified(head, &journal, &events, repo, run_id, boundary)
}

fn anchor_verified(
    (seq, head_hash): (u64, String),
    journal: &str,
    events: &[EventEnvelope],
    repo: &Path,
    run_id: &str,
    boundary: HandsBoundary,
) -> Result<String, AnchorError> {
    let trust = GitPinTrust::from(boundary);
    let pins = GitPins::resolve(repo, trust)?;
    let repo_head = vouched_head(events);
    let reference = ref_name(run_id);
    let tip = ["rev-parse", "--verify", "--quiet", &reference];
    let parent = answered(git_under(&pins, trust, &tip, None))?;
    let blob = git_under(
        &pins,
        trust,
        &["hash-object", "-w", "--stdin"],
        Some(journal),
    )?;
    let tree_entry = format!("100644 blob {blob}\t{run_id}.ndjson\n");
    let tree = git_under(&pins, trust, &["mktree"], Some(&tree_entry))?;
    let identified = match repo_head.as_deref() {
        Some(head) => patch_identity(&pins, trust, head)?,
        None => None,
    };
    let (base, patch) = match identified {
        Some((base, patch)) => (Value::String(base), Value::Object(patch)),
        None => (Value::Null, Value::Null),
    };
    let message = json!({
        "anchor": "forge.journal-anchor/v3",
        "run_id": run_id,
        "seq": seq,
        "journal_head_hash": head_hash,
        "repo_head": repo_head,
        "base": base,
        "patch": patch,
    })
    .to_string();
    let mut args = vec!["commit-tree", &tree];
    if let Some(parent_sha) = parent.as_deref() {
        args.extend(["-p", parent_sha]);
    }
    let mut commit = git_command_for(&pins, trust);
    commit
        .args(&args)
        .envs(anchor_commit_identity(repo, boundary)?);
    let out = ask_git(&mut commit, Some(&message))?;
    let sha = finish_git_output(&args, out)?.trim().to_string();
    git_under(&pins, trust, &["update-ref", &reference, &sha], None)?;
    Ok(sha)
}

/// Parsed identity fields of a `forge.journal-anchor/v1..v3` commit message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorMessage {
    pub run_id: String,
    pub seq: u64,
    pub journal_head_hash: String,
}

#[derive(Deserialize)]
struct RawAnchorHeader {
    #[serde(default)]
    anchor: String,
}

#[derive(Deserialize)]
struct RawAnchorMessage {
    anchor: String,
    run_id: String,
    seq: u64,
    journal_head_hash: String,
    #[serde(default)]
    repo_head: Value,
    #[serde(default)]
    base: Value,
    #[serde(default)]
    patch: Value,
}

fn parse_raw_message(body: &str) -> Result<RawAnchorMessage, AnchorError> {
    let trimmed = body.trim();
    let header: RawAnchorHeader = serde_json::from_str(trimmed)
        .map_err(|e| AnchorError::Mismatch(format!("unreadable anchor message: {e}")))?;
    if !KNOWN_ANCHORS.contains(&header.anchor.as_str()) {
        return Err(AnchorError::Mismatch(format!(
            "unknown anchor version {:?}; this engine reads {}",
            header.anchor,
            KNOWN_ANCHORS.join(", ")
        )));
    }
    serde_json::from_str(trimmed)
        .map_err(|e| AnchorError::Mismatch(format!("unreadable anchor message: {e}")))
}

/// Parse and version-validate an anchor commit message body using the
/// runtime's single known-version list. Any unreadable message or unknown
/// anchor version is refused, never guessed at.
pub fn parse_message(body: &str) -> Result<AnchorMessage, AnchorError> {
    let parsed = parse_raw_message(body)?;
    Ok(AnchorMessage {
        run_id: parsed.run_id,
        seq: parsed.seq,
        journal_head_hash: parsed.journal_head_hash,
    })
}

/// Verify the anchor tip against the journal's current head: same seq,
/// same head hash. A mismatch distinguishes a moved journal (stale
/// anchor) from agreement; either way the caller gets the facts.
pub fn verify(store: &Store, repo: &Path, run_id: &str) -> Result<Value, AnchorError> {
    let boundary = store.load(run_id).as_deref().map_or(
        HandsBoundary::Namespace,
        crate::container::manifest_boundary,
    );
    let trust = GitPinTrust::from(boundary);
    let pins = match is_explicit_bare_repo(repo, boundary)? {
        Some(git_dir) => GitPins::from_dirs(repo, None, &git_dir, &git_dir),
        None => GitPins::resolve(repo, trust)?,
    };
    let reference = ref_name(run_id);
    let tip = ["rev-parse", "--verify", "--quiet", &reference];
    let tip = match verify_git_pinned(&pins, trust, &tip) {
        // No repository stands there to start Git in, or it holds no such ref.
        Err(AnchorError::Git { .. } | AnchorError::Unanswered(Unanswered::NotStarted(_))) => {
            return Err(AnchorError::NoAnchor(run_id.to_string()));
        }
        tip => tip?,
    };
    let message = verify_git_pinned(&pins, trust, &["log", "-1", "--format=%B", &tip])?;
    let recorded = parse_raw_message(&message)?;
    let (seq, head_hash) = store.head_hash(run_id)?;
    if recorded.run_id != run_id || recorded.seq != seq || recorded.journal_head_hash != head_hash {
        return Err(AnchorError::Mismatch(format!(
            "anchor records run '{}' seq {} hash {}; journal has run '{}' \
             seq {seq} hash {head_hash} — the journal moved after anchoring, or \
             was rewritten",
            recorded.run_id, recorded.seq, recorded.journal_head_hash, run_id
        )));
    }
    let chain_length = verify_git_pinned(&pins, trust, &["rev-list", "--count", &tip])?;
    Ok(json!({
        "ref": reference,
        "tip": tip,
        "anchor": recorded.anchor,
        "seq": seq,
        "journal_head_hash": head_hash,
        "repo_head": recorded.repo_head,
        "base": recorded.base,
        "patch": recorded.patch,
        "chain_length": chain_length.parse::<u64>().unwrap_or(0),
        "verdict": "anchored",
    }))
}

#[cfg(test)]
fn git(repo: &Path, args: &[&str], stdin: Option<&str>) -> Result<String, AnchorError> {
    let trust = GitPinTrust::from(HandsBoundary::Namespace);
    let pins = GitPins::resolve(repo, trust)?;
    git_under(&pins, trust, args, stdin)
}

#[cfg(test)]
fn default_branch(repo: &Path) -> Option<String> {
    let trust = GitPinTrust::from(HandsBoundary::Namespace);
    let pins = GitPins::resolve(repo, trust).ok()?;
    default_branch_under(&pins, trust).unwrap()
}

#[cfg(test)]
mod patch_identity_tests {
    use super::*;

    #[test]
    fn patch_identity_with_returns_none_at_each_missing_step() {
        let ok_branch = || Ok(Some("main".to_string()));
        let ok_base = |_: &str| Ok(Some("a".repeat(40)));
        let ok_paths = |_: &str| Ok(Some(vec!["a.rs".to_string()]));

        assert_eq!(
            patch_identity_with(|| Ok(None), ok_base, ok_paths, |_, _| Ok(None)).unwrap(),
            None
        );
        assert_eq!(
            patch_identity_with(ok_branch, |_| Ok(None), ok_paths, |_, _| Ok(None)).unwrap(),
            None
        );
        assert_eq!(
            patch_identity_with(ok_branch, ok_base, |_| Ok(None), |_, _| Ok(None)).unwrap(),
            None
        );
        assert_eq!(
            patch_identity_with(ok_branch, ok_base, ok_paths, |_, _| Ok(None)).unwrap(),
            None
        );
        assert_eq!(
            patch_identity_with(ok_branch, ok_base, ok_paths, |_, _| Ok(Some("   ".into())))
                .unwrap(),
            None
        );
    }
}

#[cfg(test)]
mod tests;
