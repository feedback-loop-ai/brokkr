//! Read-only Git plumbing, object-format detection, common object-store
//! resolution, and boundary-pinned anchor verification for recovery bundles
//! (decision 0141, #431).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use brokkr_runtime::anchor::parse_message;

use super::bundle::{open_regular_file, BundleError, BundleHead};

/// Maximum bytes inspected in a Git bundle header when detecting `@object-format`.
const BUNDLE_HEADER_MAX_BYTES: u64 = 64 * 1024;

/// Closed set of Git hash algorithms supported when staging or restoring bundles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitObjectFormat {
    Sha1,
    Sha256,
}

impl GitObjectFormat {
    pub(crate) fn as_arg(self) -> &'static str {
        match self {
            Self::Sha1 => "--object-format=sha1",
            Self::Sha256 => "--object-format=sha256",
        }
    }
}

/// Parse a Git object format string (`sha1` or `sha256`), refusing unknown formats.
pub(crate) fn parse_git_object_format(raw: &str) -> Result<GitObjectFormat, BundleError> {
    match raw.trim() {
        "sha1" => Ok(GitObjectFormat::Sha1),
        "sha256" => Ok(GitObjectFormat::Sha256),
        other => Err(BundleError::Git {
            verb: "object-format",
            detail: format!("unsupported git object format '{other}'"),
        }),
    }
}

/// Detect the source repository's Git object format (`sha1` or `sha256`).
pub(crate) fn detect_repo_object_format(repo: &Path) -> Result<GitObjectFormat, BundleError> {
    let out = git_cmd(repo, &["rev-parse", "--show-object-format"], None)?;
    parse_git_object_format(&out)
}

/// Detect a Git bundle file's object format from its v2/v3 header lines.
///
/// Git bundle v2 is always SHA-1; v3 declares `@object-format=sha256` (or
/// `sha1`) before the terminating blank line.
pub(crate) fn detect_bundle_object_format(
    bundle_path: &Path,
) -> Result<GitObjectFormat, BundleError> {
    let file = open_regular_file(bundle_path)?;
    let mut reader = BufReader::new(file.take(BUNDLE_HEADER_MAX_BYTES));
    let mut line = Vec::new();
    let mut format = GitObjectFormat::Sha1;
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&line);
        let trimmed = text.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some(value) = trimmed.strip_prefix("@object-format=") {
            format = parse_git_object_format(value)?;
        }
    }
    Ok(format)
}

/// Trim trailing ASCII CR/LF bytes directly from raw OS path output without
/// lossy UTF-8 conversion.
pub(crate) fn trim_trailing_line_endings(mut bytes: &[u8]) -> &[u8] {
    while let Some(&last) = bytes.last() {
        if last == b'\n' || last == b'\r' {
            bytes = &bytes[..bytes.len() - 1];
        } else {
            break;
        }
    }
    bytes
}

/// Resolve the common Git directory for `repo`, supporting both standard
/// repositories, linked Git worktrees (`--git-common-dir`), and non-UTF-8
/// filesystem paths on Unix.
pub(crate) fn resolve_git_common_dir(repo: &Path) -> Result<PathBuf, BundleError> {
    let raw = git_cmd_bytes(repo, &["rev-parse", "--git-common-dir"], None)?;
    let trimmed = Path::new(OsStr::from_bytes(trim_trailing_line_endings(&raw)));
    let common_dir = if trimmed.is_absolute() {
        trimmed.to_path_buf()
    } else {
        repo.join(trimmed)
    };
    Ok(common_dir.canonicalize()?)
}

/// Resolve the common Git object store for `repo`.
pub(crate) fn resolve_git_common_objects_dir(repo: &Path) -> Result<PathBuf, BundleError> {
    Ok(resolve_git_common_dir(repo)?.join("objects"))
}

/// Outcome of inspecting one anchor commit message against a snapshot boundary
/// head and the snapshot's recorded `(seq -> event_hash)` history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AnchorCheck {
    Matches,
    Ahead(u64),
    Behind(u64),
    Contradicts(String),
    Malformed(String),
}

/// Check whether a `refs/forge/<run_id>` commit message matches `head`'s exact
/// snapshot boundary `(run_id, seq, chain_head)`, lags cleanly behind it on
/// the same recorded chain, is ahead of it, or contradicts/fails parsing.
pub(crate) fn check_anchor_message(
    body: &str,
    head: &BundleHead,
    history: &BTreeMap<u64, String>,
) -> AnchorCheck {
    let msg = match parse_message(body) {
        Ok(msg) => msg,
        Err(err) => return AnchorCheck::Malformed(err.to_string()),
    };
    if msg.run_id != head.run_id {
        return AnchorCheck::Malformed(format!(
            "anchor run_id '{}' disagrees with '{}'",
            msg.run_id, head.run_id
        ));
    }
    if msg.seq == head.seq {
        if msg.journal_head_hash == head.chain_head {
            AnchorCheck::Matches
        } else {
            AnchorCheck::Contradicts(format!(
                "anchor at seq {} records hash '{}' but snapshot head is '{}'",
                msg.seq, msg.journal_head_hash, head.chain_head
            ))
        }
    } else if msg.seq > head.seq {
        AnchorCheck::Ahead(msg.seq)
    } else if history.get(&msg.seq).map(String::as_str) == Some(msg.journal_head_hash.as_str()) {
        AnchorCheck::Behind(msg.seq)
    } else {
        AnchorCheck::Contradicts(format!(
            "anchor at seq {} records hash '{}' which contradicts snapshot history",
            msg.seq, msg.journal_head_hash
        ))
    }
}

/// Outcome of pinning a run's `refs/forge/<run_id>` first-parent anchor chain
/// to the snapshot boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PinnedAnchor {
    /// Exact boundary commit `(seq == N, journal_head_hash == chain_head)` found.
    Pinned(String),
    /// Anchor chain lags the snapshot boundary (`seq < N`) on the same history.
    BehindBoundary,
    /// Every commit on the ref was strictly ahead of the snapshot boundary (`seq > N`).
    AheadOfBoundary,
}

/// Classification of one validated anchor commit relative to the snapshot
/// boundary.
enum ValidAnchorKind {
    Matches,
    Ahead,
    Behind,
}

/// Parse and validate one `%H\x1f%B` commit record from `git log`, failing
/// closed on malformed, unknown-version, or contradicting anchors.
fn classify_anchor_record<'a>(
    trimmed: &'a str,
    head: &BundleHead,
    history: &BTreeMap<u64, String>,
) -> Result<(&'a str, u64, ValidAnchorKind), BundleError> {
    let Some((oid, body)) = trimmed.split_once('\x1f') else {
        return Err(BundleError::AnchorVerificationFailed {
            run_id: head.run_id.clone(),
            detail: "malformed git log anchor record".into(),
        });
    };
    let (seq, kind) = match check_anchor_message(body, head, history) {
        AnchorCheck::Matches => (head.seq, ValidAnchorKind::Matches),
        AnchorCheck::Ahead(seq) => (seq, ValidAnchorKind::Ahead),
        AnchorCheck::Behind(seq) => (seq, ValidAnchorKind::Behind),
        AnchorCheck::Contradicts(detail) | AnchorCheck::Malformed(detail) => {
            return Err(BundleError::AnchorVerificationFailed {
                run_id: head.run_id.clone(),
                detail,
            });
        }
    };
    Ok((oid.trim(), seq, kind))
}

/// Walk a `git log --first-parent --format=%H%x1f%B%x1e` stream and verify
/// every visited first-parent anchor commit (including ancestors `<= N`
/// included in the bundle), failing closed on any contradicting, malformed,
/// unknown-version, non-monotonic (`parent seq > child seq`), or empty anchor
/// history. Consecutive first-parent re-anchors at the same `seq` are
/// accepted, pinning the first (tip-nearest) matching commit.
pub(crate) fn pin_anchor_from_log(
    log: &str,
    head: &BundleHead,
    history: &BTreeMap<u64, String>,
) -> Result<PinnedAnchor, BundleError> {
    let mut pinned: Option<String> = None;
    let mut saw_behind = false;
    let mut saw_ahead = false;
    let mut child_seq: Option<u64> = None;
    for record in log.split('\x1e') {
        let trimmed = record.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (oid, seq, kind) = classify_anchor_record(trimmed, head, history)?;
        if let Some(prev) = child_seq {
            if seq > prev {
                return Err(BundleError::AnchorVerificationFailed {
                    run_id: head.run_id.clone(),
                    detail: format!(
                        "non-monotonic anchor history: parent seq {seq} exceeds child seq {prev}"
                    ),
                });
            }
        }
        child_seq = Some(seq);
        match kind {
            ValidAnchorKind::Matches => {
                if pinned.is_none() {
                    pinned = Some(oid.to_owned());
                }
            }
            ValidAnchorKind::Ahead => saw_ahead = true,
            ValidAnchorKind::Behind => saw_behind = true,
        }
    }
    if let Some(oid) = pinned {
        Ok(PinnedAnchor::Pinned(oid))
    } else if saw_behind {
        Ok(PinnedAnchor::BehindBoundary)
    } else if saw_ahead {
        Ok(PinnedAnchor::AheadOfBoundary)
    } else {
        Err(BundleError::AnchorVerificationFailed {
            run_id: head.run_id.clone(),
            detail: "anchor ref resolved to no commit history".into(),
        })
    }
}

/// Walk the first-parent anchor chain starting at `tip` and classify it against
/// `head`'s exact snapshot boundary `(seq, chain_head)`. Never returns a
/// concurrent `N+1` commit and refuses contradicting or unreadable anchors.
pub(crate) fn pin_boundary_anchor(
    repo: &Path,
    tip: &str,
    head: &BundleHead,
    history: &BTreeMap<u64, String>,
) -> Result<PinnedAnchor, BundleError> {
    let log = git_cmd(
        repo,
        &["log", "--first-parent", "--format=%H%x1f%B%x1e", tip],
        None,
    )?;
    pin_anchor_from_log(&log, head, history)
}

fn git_io<T>(result: std::io::Result<T>, verb: &'static str) -> Result<T, BundleError> {
    match result {
        Ok(value) => Ok(value),
        Err(err) => Err(BundleError::Git {
            verb,
            detail: err.to_string(),
        }),
    }
}

/// Run a read-only or staging `git` command in `cwd` with arbitrary OS-string
/// arguments, returning raw stdout bytes.
pub(crate) fn git_cmd_os(
    cwd: &Path,
    args: &[&OsStr],
    stdin: Option<&str>,
) -> Result<Vec<u8>, BundleError> {
    let trust = brokkr_hands::hands::GitPinTrust::Namespace;
    let pins =
        brokkr_hands::hands::GitPins::resolve(cwd, trust).map_err(|err| BundleError::Git {
            verb: "pin",
            detail: err.to_string(),
        })?;
    let pins = if pins.is_repository() {
        pins
    } else {
        brokkr_hands::hands::GitPins::resolve_explicit_bare(cwd, trust)
            .map_err(|err| BundleError::Git {
                verb: "pin",
                detail: err.to_string(),
            })?
            .unwrap_or(pins)
    };
    let mut cmd = brokkr_hands::hands::git_command_for(&pins, trust);
    cmd.args(args);
    let output = if let Some(input) = stdin {
        let mut child = git_io(
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn(),
            "spawn",
        )?;
        let mut sink = child.stdin.take().expect("piped");
        git_io(sink.write_all(input.as_bytes()), "write")?;
        drop(sink);
        git_io(child.wait_with_output(), "wait")?
    } else {
        git_io(cmd.output(), "run")?
    };
    if !output.status.success() {
        return Err(BundleError::Git {
            verb: "command",
            detail: format!(
                "{args:?}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        });
    }
    Ok(output.stdout)
}

/// Run a read-only or staging `git` command in `cwd`, returning raw stdout bytes.
pub(crate) fn git_cmd_bytes(
    cwd: &Path,
    args: &[&str],
    stdin: Option<&str>,
) -> Result<Vec<u8>, BundleError> {
    let os_args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    git_cmd_os(cwd, &os_args, stdin)
}

/// Run a read-only or staging `git` command in `cwd`, returning UTF-8 stdout.
pub(crate) fn git_cmd(
    cwd: &Path,
    args: &[&str],
    stdin: Option<&str>,
) -> Result<String, BundleError> {
    Ok(String::from_utf8_lossy(&git_cmd_bytes(cwd, args, stdin)?).into_owned())
}
