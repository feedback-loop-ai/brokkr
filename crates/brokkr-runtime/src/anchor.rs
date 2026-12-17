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
use brokkr_hands::hands::{git_command_for, GitPinError, GitPinTrust, GitPins, HandsBoundary};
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
    #[error(transparent)]
    Pin(#[from] GitPinError),
    #[error(transparent)]
    Store(#[from] brokkr_store::StoreError),
    #[error("anchor mismatch: {0}")]
    Mismatch(String),
    #[error("no anchor ref for run '{0}'")]
    NoAnchor(String),
}

fn git_io<T>(result: std::io::Result<T>, verb: &'static str) -> Result<T, AnchorError> {
    match result {
        Ok(value) => Ok(value),
        Err(error) => Err(match error.downcast::<GitPinError>() {
            Ok(pin) => AnchorError::Pin(pin),
            Err(error) => AnchorError::Git {
                verb,
                detail: error.to_string(),
            },
        }),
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

/// Run git and return its stdout byte for byte. A diff fed to `patch-id
/// --verbatim` must keep its final newline and any trailing space, or the
/// id here and the id the gate computes from a pipe disagree.
/// Spawn `git` in `repo` under `boundary` with piped stdin, stdout, and stderr
/// for plumbing helpers shared across `anchor` and `keep_refs`.
const FALLBACK_ANCHOR_AUTHOR_NAME: &str = "Brokkr Anchor";
const FALLBACK_ANCHOR_AUTHOR_EMAIL: &str = "brokkr-anchor@local";

pub(crate) fn spawn_piped_git(
    repo: &Path,
    boundary: HandsBoundary,
    args: &[&str],
) -> std::io::Result<std::process::Child> {
    let trust = GitPinTrust::from(boundary);
    // A std::io::Result is unavoidable here for the spawn boundary: keep the
    // typed pin error boxed in the io::Error so `git_io`/callers can recover
    // it by source/downcast instead of reading a stringified refusal.
    let pins = GitPins::resolve(repo, trust).map_err(std::io::Error::other)?;
    spawn_piped_git_with_env(&pins, trust, args, &[])
}

fn spawn_piped_git_with_env(
    pins: &GitPins,
    trust: GitPinTrust,
    args: &[&str],
    env: &[(String, String)],
) -> std::io::Result<std::process::Child> {
    git_command_for(pins, trust)
        .args(args)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
}

fn write_and_wait_piped(
    mut child: std::process::Child,
    args: &[&str],
    input: &str,
) -> Result<String, AnchorError> {
    use std::io::Write;
    let write = child
        .stdin
        .take()
        .expect("piped")
        .write_all(input.as_bytes());
    git_io(write, "write")?;
    let out = git_io(child.wait_with_output(), "wait")?;
    finish_git_output(args, out)
}

fn git_raw(
    pins: &GitPins,
    trust: GitPinTrust,
    args: &[&str],
    stdin: Option<&str>,
) -> Result<String, AnchorError> {
    if let Some(input) = stdin {
        let child = git_io(spawn_piped_git_with_env(pins, trust, args, &[]), "spawn")?;
        write_and_wait_piped(child, args, input)
    } else {
        let out = git_io(git_command_for(pins, trust).args(args).output(), "run")?;
        finish_git_output(args, out)
    }
}

fn anchor_commit_identity(repo: &Path, boundary: HandsBoundary) -> Vec<(String, String)> {
    let mut env = brokkr_hands::hands::git_facts_for(repo, boundary).identity;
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
    env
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
fn is_explicit_bare_repo(repo: &Path, boundary: HandsBoundary) -> Option<PathBuf> {
    if brokkr_hands::hands::has_local_git(repo) {
        return None;
    }
    let canonical_repo = std::fs::canonicalize(repo).ok()?;
    let trust = GitPinTrust::from(boundary);
    let pins = GitPins::resolve_explicit_bare(repo, trust).ok().flatten()?;
    let git_dir = pins.git_dir()?;
    (std::fs::canonicalize(git_dir).ok()? == canonical_repo).then_some(canonical_repo)
}

fn verify_git_pinned(
    pins: &GitPins,
    trust: GitPinTrust,
    args: &[&str],
) -> Result<String, AnchorError> {
    let mut cmd = git_command_for(pins, trust);
    let out = git_io(cmd.args(args).output(), "run")?;
    finish_git_output(args, out).map(|stdout| stdout.trim().to_string())
}

#[cfg(test)]
fn verify_git(
    repo: &Path,
    boundary: HandsBoundary,
    explicit_bare: Option<&Path>,
    args: &[&str],
) -> Result<String, AnchorError> {
    let trust = GitPinTrust::from(boundary);
    let pins = if let Some(git_dir) = explicit_bare {
        GitPins::from_dirs(repo, None, git_dir, git_dir)
    } else {
        GitPins::resolve(repo, trust)?
    };
    verify_git_pinned(&pins, trust, args)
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
fn default_branch_under(pins: &GitPins, trust: GitPinTrust) -> Option<String> {
    git_under(
        pins,
        trust,
        &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"],
        None,
    )
    .ok()
    .or_else(|| {
        ["main", "master"]
            .into_iter()
            .find(|name| {
                git_under(
                    pins,
                    trust,
                    &["rev-parse", "--verify", "-q", &format!("refs/heads/{name}")],
                    None,
                )
                .is_ok()
            })
            .map(str::to_string)
    })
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
    changed_paths_pinned(&pins, trust, from, to)
}

fn changed_paths_pinned(
    pins: &GitPins,
    trust: GitPinTrust,
    from: &str,
    to: &str,
) -> Option<Vec<String>> {
    let mut list = PATCH_DIFF.to_vec();
    list.extend(["--name-only", from, to]);
    let listed = git_under(pins, trust, &list, None).ok()?;
    Some(listed.lines().map(str::to_string).collect())
}

fn patch_identity(
    pins: &GitPins,
    trust: GitPinTrust,
    head: &str,
) -> Option<(String, Map<String, Value>)> {
    let branch = default_branch_under(pins, trust)?;
    let base = git_under(pins, trust, &["merge-base", &branch, head], None).ok()?;
    let mut patch = Map::new();
    for path in changed_paths_pinned(pins, trust, &base, head)? {
        let mut one = PATCH_DIFF.to_vec();
        one.extend([
            "--no-ext-diff",
            "--no-textconv",
            "-p",
            &base,
            head,
            "--",
            &path,
        ]);
        let diff = git_raw(pins, trust, &one, None).ok()?;
        let id = git_under(pins, trust, &["patch-id", "--verbatim"], Some(&diff)).ok()?;
        let id = id.split_whitespace().next()?.to_string();
        patch.insert(path, Value::String(id));
    }
    Some((base, patch))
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
    let parent = git_under(
        &pins,
        trust,
        &["rev-parse", "--verify", "--quiet", &reference],
        None,
    )
    .ok();
    let blob = git_under(
        &pins,
        trust,
        &["hash-object", "-w", "--stdin"],
        Some(journal),
    )?;
    let tree_entry = format!("100644 blob {blob}\t{run_id}.ndjson\n");
    let tree = git_under(&pins, trust, &["mktree"], Some(&tree_entry))?;
    let (base, patch) = match repo_head
        .as_deref()
        .and_then(|head| patch_identity(&pins, trust, head))
    {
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
    let identity = anchor_commit_identity(repo, boundary);
    let child = git_io(
        spawn_piped_git_with_env(&pins, trust, &args, &identity),
        "spawn",
    )?;
    let sha = write_and_wait_piped(child, &args, &message)?
        .trim()
        .to_string();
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
    let pins = match is_explicit_bare_repo(repo, boundary) {
        Some(git_dir) => GitPins::from_dirs(repo, None, &git_dir, &git_dir),
        None => GitPins::resolve(repo, trust)?,
    };
    let reference = ref_name(run_id);
    let tip = verify_git_pinned(
        &pins,
        trust,
        &["rev-parse", "--verify", "--quiet", &reference],
    )
    .map_err(|_| AnchorError::NoAnchor(run_id.to_string()))?;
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
    default_branch_under(&pins, trust)
}

#[cfg(test)]
mod tests;
