use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::gate_moved_head;
use brokkr_hands::hands::{
    git_answer, ArmRefusal, ArmRefusalKind, CanonicalPath, DataQuestion, EngineQuestion,
    GitPinError, Question, Unanswered,
};
use serde::Serialize;

use super::super::worktree::{command_from_pins, resolve_pins, GitTrust};

pub(crate) const PATH_LIMIT: usize = 50;

type Diff = BTreeMap<Vec<u8>, String>;
type Flagged = BTreeMap<Vec<u8>, (IndexFlags, FileReading)>;

/// Keep the three readings separate when a path appears in more than one.
#[derive(Debug, Default, Clone)]
pub(in crate::engine) struct Snapshot {
    worktree: Diff,
    index: Diff,
    flagged: Flagged,
}

#[cfg(test)]
impl From<Diff> for Snapshot {
    fn from(worktree: Diff) -> Self {
        Self {
            worktree,
            ..Self::default()
        }
    }
}

impl Snapshot {
    fn paths(&self) -> impl Iterator<Item = &Vec<u8>> {
        self.worktree
            .keys()
            .chain(self.index.keys())
            .chain(self.flagged.keys())
    }

    fn differs(&self, end: &Self, path: &[u8]) -> bool {
        self.worktree.get(path) != end.worktree.get(path)
            || self.index.get(path) != end.index.get(path)
            || self.flagged.get(path) != end.flagged.get(path)
    }
}

/// Parameters for reading the tracked tree against a boxed seat's private Git
/// store without ever letting `git` load box-writable config or `commondir`.
pub(super) struct PrivateTreeContext<'a> {
    pub(super) program: std::ffi::OsString,
    pub(super) git_dir: &'a Path,
    pub(super) common_dir: &'a Path,
    pub(super) work_tree: &'a Path,
    pub(super) index_bytes: &'a [u8],
    pub(super) objects_dir: &'a Path,
    pub(super) head_oid: &'a str,
}

/// Why a tracked tree did not read. Every reader stops at the first.
enum Unread {
    /// The checkout's pin refused, or Git gave no answer, and why.
    Refused(GitPinError),
    /// Git, or a file it names, answered with what is no tree.
    NoTree,
}

impl From<GitPinError> for Unread {
    fn from(error: GitPinError) -> Self {
        Self::Refused(error)
    }
}

/// A reading for the span that asked: a tree that did not read is none, and
/// a refusal keeps its cause.
fn reading(read: Result<Snapshot, Unread>) -> Result<Option<Snapshot>, GitPinError> {
    match read {
        Ok(tree) => Ok(Some(tree)),
        Err(Unread::NoTree) => Ok(None),
        Err(Unread::Refused(error)) => Err(error),
    }
}

pub(super) fn read(repo: &Path, trust: GitTrust) -> Result<Option<Snapshot>, GitPinError> {
    let pins = resolve_pins(repo, trust)?;
    reading(read_with_pins(&pins, trust, repo, "HEAD"))
}

/// Read the host tree through an arm-time checkout pin: a replaced `.git`
/// entry refuses through the one check before any content-filter preflight
/// or diff read.
pub(super) fn read_pinned(
    repo: &Path,
    trust: GitTrust,
    pinned: &super::PinnedCheckout,
) -> Result<Option<Snapshot>, GitPinError> {
    pinned.verify_entry()?;
    reading(read_with_pins(pinned.pins(), trust, repo, "HEAD"))
}

fn read_with_pins(
    pins: &brokkr_hands::hands::GitPins,
    trust: GitTrust,
    repo: &Path,
    rev: &str,
) -> Result<Snapshot, Unread> {
    preflight(pins, trust, repo)?;
    let make = || git_from_pins(pins, trust);
    read_with(&make, repo, rev)
}

/// The content-filter preflight of a tree read. A filter it refuses leaves
/// no tree to read; a Git that gave it no answer refuses with the cause.
fn preflight(
    pins: &brokkr_hands::hands::GitPins,
    trust: GitTrust,
    repo: &Path,
) -> Result<(), Unread> {
    let checked = super::super::worktree::preflight_content_filters(pins, trust);
    checked.map_err(|error| match error.unanswered() {
        Some(cause) => GitPinError::unanswered(repo, cause.clone()).into(),
        None => Unread::NoTree,
    })
}

struct TempIndexFile(PathBuf);

impl Drop for TempIndexFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Read the tracked tree using the private store's index (copied into a
/// trusted temporary file) and private objects as a read-only alternate while
/// anchoring `GIT_DIR` / `GIT_COMMON_DIR` on the trusted host repository.
pub(super) fn read_private(
    ctx: &PrivateTreeContext<'_>,
    trust: GitTrust,
) -> Result<Option<Snapshot>, GitPinError> {
    let index_path =
        std::env::temp_dir().join(format!("brokkr-gate-index-{}.idx", uuid::Uuid::new_v4()));
    read_private_with_index_path(ctx, trust, index_path)
}

fn read_private_with_index_path(
    ctx: &PrivateTreeContext<'_>,
    trust: GitTrust,
    index_path: PathBuf,
) -> Result<Option<Snapshot>, GitPinError> {
    let _guard = TempIndexFile(index_path.clone());
    if copy_index(&index_path, ctx.index_bytes).is_err() {
        return Ok(None);
    }
    let pins = brokkr_hands::hands::GitPins::from_dirs(
        ctx.work_tree,
        Some(ctx.work_tree),
        ctx.git_dir,
        ctx.common_dir,
    )
    .with_program(ctx.program.clone());
    let make = || git_in_private(ctx, &index_path, trust, &pins);
    let read = preflight(&pins, trust, ctx.work_tree)
        .and_then(|()| read_with(&make, ctx.work_tree, ctx.head_oid));
    reading(read)
}

fn copy_index(to: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    let mut file = options.write(true).create_new(true).open(to)?;
    file.write_all(bytes)?;
    file.flush()
}

fn read_with(make: &dyn Fn() -> Command, repo: &Path, rev: &str) -> Result<Snapshot, Unread> {
    Ok(Snapshot {
        worktree: read_diff(make, repo, &[], rev)?,
        index: read_diff(make, repo, &["--cached"], rev)?,
        flagged: read_flags(make, repo)?,
    })
}

fn git_from_pins(pins: &brokkr_hands::hands::GitPins, trust: GitTrust) -> Command {
    let mut command = command_from_pins(pins, trust);
    apply_tree_flags(&mut command);
    command
}

fn git_in_private(
    ctx: &PrivateTreeContext<'_>,
    index_path: &Path,
    trust: GitTrust,
    pins: &brokkr_hands::hands::GitPins,
) -> Command {
    let mut command = git_from_pins(pins, trust);
    command
        .arg("-c")
        .arg("core.commitGraph=false")
        .env("GIT_DIR", ctx.git_dir)
        .env("GIT_COMMON_DIR", ctx.common_dir)
        .env("GIT_WORK_TREE", ctx.work_tree)
        .env("GIT_INDEX_FILE", index_path)
        .env("GIT_OBJECT_DIRECTORY", ctx.common_dir.join("objects"))
        .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", ctx.objects_dir);
    command
}

fn apply_tree_flags(command: &mut Command) {
    command.args([
        "-c",
        "core.fileMode=true",
        "-c",
        "diff.autoRefreshIndex=true",
        "-c",
        "core.fsmonitor=false",
        // Command-line config outranks the repository's, so Git before 2.42,
        // which lets `core.useReplaceRefs` undo the option below, still
        // reads the real objects.
        "-c",
        "core.useReplaceRefs=false",
        "--no-optional-locks",
        "--no-replace-objects",
    ]);
}

/// A success's answer. A Git that gave none refuses with its cause.
fn stdout(repo: &Path, command: &mut Command) -> Result<Vec<u8>, Unread> {
    git_answer(repo, command)?.ok_or(Unread::NoTree)
}

/// One diff supplies both the NUL-delimited paths and the corresponding
/// binary-capable patches. Hashing each patch separately lets us name changes
/// to an already dirty tree, including paths restored to HEAD.
fn read_diff(
    make: &dyn Fn() -> Command,
    repo: &Path,
    options: &[&str],
    rev: &str,
) -> Result<Diff, Unread> {
    let bytes = stdout(
        repo,
        make()
            .args([
                "diff",
                "--raw",
                "--binary",
                "--full-index",
                "-z",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--no-relative",
                "--ignore-submodules=dirty",
                "--submodule=short",
            ])
            .args(options)
            .args([rev, "--"]),
    )?;
    parse(&bytes).ok_or(Unread::NoTree)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum IndexFlags {
    AssumeUnchanged,
    SkipWorktree,
    Both,
}

impl IndexFlags {
    fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            b'S' => Some(Self::SkipWorktree),
            b's' => Some(Self::Both),
            b'a'..=b'z' => Some(Self::AssumeUnchanged),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FileReading {
    Regular { digest: String, executable: bool },
    Link(String),
    Missing,
}

fn read_flags(make: &dyn Fn() -> Command, repo: &Path) -> Result<Flagged, Unread> {
    let listing = ["ls-files", "-v", "-z", "--full-name", "--", ":/"];
    let bytes = stdout(repo, make().args(listing))?;
    let paths = flagged_paths(&bytes).ok_or(Unread::NoTree)?;
    if paths.is_empty() {
        return Ok(Flagged::new());
    }

    // Git paths above are relative to the worktree even when the operated
    // directory is below it. Git names that worktree, skipping any invalid
    // .git on the way up.
    let output = git_answer(repo, make().args(["rev-parse", "--show-toplevel"]))?;
    let root = worktree_root(repo, output.as_deref()).ok_or(Unread::NoTree)?;
    let flagged = paths
        .into_iter()
        .map(|(path, flags)| Some((path.to_vec(), (flags, read_flagged_file(&root, path)?))))
        .collect::<Option<Flagged>>();
    flagged.ok_or(Unread::NoTree)
}

/// The root Git printed, without its one trailing newline, resolved as
/// the flagged-file reading compares parents to their resolved form.
fn worktree_root(repo: &Path, output: Option<&[u8]>) -> Option<PathBuf> {
    let root = OsStr::from_bytes(output?.strip_suffix(b"\n")?);
    repo.join(root).canonicalize().ok()
}

fn flagged_paths(output: &[u8]) -> Option<Vec<(&[u8], IndexFlags)>> {
    let mut flagged = Vec::new();
    for record in output.split_inclusive(|&byte| byte == 0) {
        let (&tag, rest) = record.split_first()?;
        let path = rest.strip_prefix(b" ")?.strip_suffix(b"\0")?;
        if let Some(flags) = IndexFlags::from_tag(tag) {
            flagged.push((path, flags));
        }
    }
    Some(flagged)
}

fn read_flagged_file(root: &Path, path: &[u8]) -> Option<FileReading> {
    let path = Path::new(OsStr::from_bytes(path));
    if !path
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let file = root.join(path);
    let parent = file.parent()?;
    match parent.canonicalize() {
        Ok(resolved) if resolved == parent => {}
        Ok(_) => return Some(FileReading::Missing),
        Err(error) => return missing(error),
    }
    let metadata = match file.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) => return missing(error),
    };
    if metadata.is_symlink() {
        let target = file.read_link().ok()?;
        Some(FileReading::Link(sha256_bytes(
            target.as_os_str().as_bytes(),
        )))
    } else if metadata.is_file() {
        Some(FileReading::Regular {
            digest: sha256_bytes(&fs::read(file).ok()?),
            executable: metadata.permissions().mode() & 0o100 != 0,
        })
    } else {
        Some(FileReading::Missing)
    }
}

fn missing(error: io::Error) -> Option<FileReading> {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Some(FileReading::Missing),
        _ => None,
    }
}

/// With renames disabled the raw records and patches are in the same
/// order. Git emits a deletion and an addition for a file type change.
fn parse(output: &[u8]) -> Option<Diff> {
    if output.is_empty() {
        return Some(Diff::new());
    }
    let separator = output.windows(2).position(|pair| pair == b"\0\0")?;
    let (raw, patch) = (&output[..separator], &output[separator + 2..]);
    let mut fields = raw.split(|&byte| byte == 0);
    let mut patches = patch_offsets(patch).peekable();
    let mut snapshot = Diff::new();
    while let Some(header) = fields.next() {
        let path = fields.next()?;
        let start = patches.next()?;
        if header.ends_with(b" T") {
            patches.next()?;
        }
        let end = patches.peek().copied().unwrap_or(patch.len());
        snapshot.insert(path.to_vec(), sha256_bytes(&patch[start..end]));
    }
    patches.peek().is_none().then_some(snapshot)
}

fn patch_offsets(patch: &[u8]) -> impl Iterator<Item = usize> + '_ {
    patch
        .split_inclusive(|&byte| byte == b'\n')
        .scan(0, |offset, line| {
            let start = *offset;
            *offset += line.len();
            Some((start, line))
        })
        .filter_map(|(offset, line)| line.starts_with(b"diff --git ").then_some(offset))
}

pub(super) fn defect(start: Option<Snapshot>, end: Option<Snapshot>) -> Option<String> {
    match (start, end) {
        (Some(start), Some(end)) => changed(&start, &end),
        (None, Some(_)) => Some(encode_tree_unreadable(Unreadable::Start)),
        (Some(_), None) => Some(encode_tree_unreadable(Unreadable::End)),
        (None, None) => Some(encode_tree_unreadable(Unreadable::Both)),
    }
}

fn changed(start: &Snapshot, end: &Snapshot) -> Option<String> {
    let distinct: BTreeSet<_> = start.paths().chain(end.paths()).collect();
    let mut changed = distinct.into_iter().filter(|path| start.differs(end, path));
    let paths: Vec<String> = changed
        .by_ref()
        .take(PATH_LIMIT)
        .map(|path| show(path))
        .collect();
    (!paths.is_empty()).then(|| {
        encode(&TreeEvidence::Changed {
            omitted: changed.count(),
            paths: &paths,
        })
    })
}

pub(crate) enum Unreadable {
    Start,
    End,
    Both,
}

#[derive(Serialize)]
pub(crate) struct QuestionEvidence<'a> {
    question: Question,
    outcome: &'a Unanswered,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostic: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum RefusalLocation<'a> {
    Path(#[serde(serialize_with = "serialize_path")] &'a CanonicalPath),
    RawPath(String),
    Variable { variable: &'a str },
}

fn serialize_path<S: serde::Serializer>(
    path: &CanonicalPath,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&show(path.as_path().as_os_str().as_bytes()))
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum ArmCause<'a> {
    Numbered {
        refusal: u8,
        #[serde(skip_serializing_if = "Option::is_none")]
        precondition: Option<&'a str>,
        #[serde(flatten)]
        question: Option<QuestionEvidence<'a>>,
    },
    Decision0164 {
        decision0164: &'a str,
    },
    Resolution {
        errno: Option<i32>,
    },
    /// A read outside the direction questions that Git left unanswered.
    Unanswered {
        unanswered: &'a Unanswered,
    },
}

pub(super) fn encode_arm_refused(reason: &ArmRefusal) -> serde_json::Value {
    use brokkr_hands::hands::RouteOrigin;
    let refusal = reason.kind().number();
    let (arm_refused, question) = match reason {
        ArmRefusal::Question {
            repository,
            question,
            cause,
            diagnostic,
        } => (
            RefusalLocation::Path(repository),
            Some(QuestionEvidence {
                question: question.clone(),
                outcome: cause,
                diagnostic: diagnostic.as_deref(),
            }),
        ),
        ArmRefusal::Environment { variable, .. } => (
            RefusalLocation::Variable {
                variable: variable.name(),
            },
            None,
        ),
        ArmRefusal::UnsupportedRoute { origin, .. } => (
            match origin {
                RouteOrigin::File(path) => RefusalLocation::Path(path),
                RouteOrigin::Command(name) => RefusalLocation::Variable { variable: name },
            },
            None,
        ),
        ArmRefusal::InvalidNestedEntry { path }
        | ArmRefusal::DotGitAlias { path }
        | ArmRefusal::BareRepository { path }
        | ArmRefusal::NestedWorktree { path }
        | ArmRefusal::WorktreeInCheckout { path }
        | ArmRefusal::MainWorktreeUnnamed { path }
        | ArmRefusal::MainWorktreeConfig { path }
        | ArmRefusal::EscapingLink { path }
        | ArmRefusal::MissingDestination { path } => (RefusalLocation::Path(path), None),
    };
    encode_value(&TreeEvidence::ArmRefused {
        arm_refused,
        cause: ArmCause::Numbered {
            refusal,
            precondition: None,
            question,
        },
    })
}

pub(super) fn encode_non_regular_index(path: &CanonicalPath) -> serde_json::Value {
    encode_value(&TreeEvidence::NonRegularIndex {
        non_regular_index: show(path.as_path().as_os_str().as_bytes()),
    })
}

pub(super) fn encode_arm_decision(path: &CanonicalPath, kind: &str) -> serde_json::Value {
    encode_value(&TreeEvidence::ArmRefused {
        arm_refused: RefusalLocation::Path(path),
        cause: ArmCause::Decision0164 { decision0164: kind },
    })
}

pub(super) fn encode_arm_precondition(path: &CanonicalPath) -> serde_json::Value {
    encode_value(&TreeEvidence::ArmRefused {
        arm_refused: RefusalLocation::Path(path),
        cause: ArmCause::Numbered {
            refusal: ArmRefusalKind::Refusal10.number(),
            precondition: Some("non-regular-index"),
            question: None,
        },
    })
}

pub(super) fn encode_arm_budget(path: &Path) -> serde_json::Value {
    let cause = || ArmCause::Numbered {
        refusal: ArmRefusalKind::Refusal11.number(),
        precondition: None,
        question: None,
    };
    match CanonicalPath::of(path) {
        Ok(path) => encode_value(&TreeEvidence::ArmRefused {
            arm_refused: RefusalLocation::Path(&path),
            cause: cause(),
        }),
        Err(_) => encode_value(&TreeEvidence::ArmRefused {
            arm_refused: RefusalLocation::RawPath(show(path.as_os_str().as_bytes())),
            cause: cause(),
        }),
    }
}

pub(super) fn encode_arm_resolution(path: &CanonicalPath, errno: Option<i32>) -> serde_json::Value {
    encode_value(&TreeEvidence::ArmRefused {
        arm_refused: RefusalLocation::Path(path),
        cause: ArmCause::Resolution { errno },
    })
}

pub(super) fn encode_arm_unanswered(
    repository: &CanonicalPath,
    cause: &Unanswered,
) -> serde_json::Value {
    encode_value(&TreeEvidence::ArmRefused {
        arm_refused: RefusalLocation::Path(repository),
        cause: ArmCause::Unanswered { unanswered: cause },
    })
}

pub(super) fn encode_close_unanswered(
    repository: &CanonicalPath,
    cause: &Unanswered,
) -> serde_json::Value {
    encode_value(&TreeEvidence::CloseUnanswered {
        close_unanswered: show(repository.as_path().as_os_str().as_bytes()),
        cause,
    })
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum TreeEvidence<'a> {
    ArmRefused {
        arm_refused: RefusalLocation<'a>,
        cause: ArmCause<'a>,
    },
    CloseQuestion {
        close_question: String,
        cause: QuestionEvidence<'a>,
    },
    CloseUnanswered {
        close_unanswered: String,
        cause: &'a Unanswered,
    },
    Changed {
        omitted: usize,
        paths: &'a [String],
    },
    Unreadable {
        end_unreadable: bool,
        start_unreadable: bool,
    },
    EntryChanged {
        entry_changed: String,
    },
    DirectionChanged {
        direction_changed: String,
    },
    NearerGit {
        nearer_git: String,
    },
    DirectionManifestTooLarge {
        direction_manifest_too_large: String,
    },
    NonRegularIndex {
        non_regular_index: String,
    },
}

pub(super) fn encode_close_question(
    repository: &Path,
    question: DataQuestion,
    outcome: &Unanswered,
    diagnostic: Option<&str>,
) -> serde_json::Value {
    encode_value(&TreeEvidence::CloseQuestion {
        close_question: show(repository.as_os_str().as_bytes()),
        cause: QuestionEvidence {
            question: Question::Engine(EngineQuestion::Data(question)),
            outcome,
            diagnostic,
        },
    })
}

pub(crate) fn encode_tree_unreadable(unreadable: Unreadable) -> String {
    encode(&TreeEvidence::Unreadable {
        end_unreadable: matches!(unreadable, Unreadable::End | Unreadable::Both),
        start_unreadable: matches!(unreadable, Unreadable::Start | Unreadable::Both),
    })
}

pub(crate) fn tree_unreadable_value(unreadable: Unreadable) -> serde_json::Value {
    encode_value(&TreeEvidence::Unreadable {
        end_unreadable: matches!(unreadable, Unreadable::End | Unreadable::Both),
        start_unreadable: matches!(unreadable, Unreadable::Start | Unreadable::Both),
    })
}

/// The typed evidence for a checkout whose physical `.git` entry changed
/// since it was pinned, kept distinct from an unreadable tree.
pub(crate) fn encode_entry_changed(path: &Path) -> serde_json::Value {
    encode_value(&TreeEvidence::EntryChanged {
        entry_changed: show(path.as_os_str().as_encoded_bytes()),
    })
}

/// The typed evidence for a direction-bearing entry added, removed, retyped
/// or changed since the span was pinned, naming the path to remove.
pub(crate) fn encode_direction_changed(path: &Path) -> serde_json::Value {
    encode_value(&TreeEvidence::DirectionChanged {
        direction_changed: show(path.as_os_str().as_encoded_bytes()),
    })
}

/// The typed evidence for a nearer `.git` entry planted between the operated
/// directory and its pinned toplevel since the span armed.
pub(crate) fn encode_nearer_git(path: &Path) -> serde_json::Value {
    encode_value(&TreeEvidence::NearerGit {
        nearer_git: show(path.as_os_str().as_encoded_bytes()),
    })
}

/// The typed evidence for a direction manifest that outgrew its cap.
pub(crate) fn encode_direction_manifest_too_large(path: &Path) -> serde_json::Value {
    encode_value(&TreeEvidence::DirectionManifestTooLarge {
        direction_manifest_too_large: show(path.as_os_str().as_encoded_bytes()),
    })
}

pub(crate) fn encode(evidence: &TreeEvidence<'_>) -> String {
    gate_moved_head::encode_tree(evidence)
}

fn encode_value(evidence: &TreeEvidence<'_>) -> serde_json::Value {
    serde_json::to_value(evidence).expect("gate evidence always serializes")
}

fn show(path: &[u8]) -> String {
    match std::str::from_utf8(path) {
        Ok(path) => path.to_owned(),
        Err(_) => path.escape_ascii().to_string(),
    }
}

#[cfg(test)]
mod tests;
