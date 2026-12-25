//! Native `dsh 0.2.2-rc.5` `--json --session-id` resume standing binding,
//! qualification, and cross-visit engine-home ownership validation
//! (proposed decision 0056 addendum of 2026-12-08).

use std::io::{BufRead, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::adapter_data::{dsh_route, split_route, DshRejoinStanding, DshStreamMode};
use crate::drivers::VersionProbeTarget;
use crate::native_controls::SealedBoundary;
use crate::secret;
use crate::transcript::DshHome;

use super::resume_gate::{resume_assessment, resume_gate, ResumeGate};
use super::{
    dsh_hands, dsh_row_seq, dsh_session_file_for, mcp, originating_boundary,
    originating_harness_version, originating_wrapper_digest, plain_dsh_session_id,
    recordable_digest, DshComposite, Row, DSH_HEADER_LIMIT, DSH_LOCATOR_LIMIT,
    DSH_SESSION_FILE_LIMIT, DSH_TRANSCRIPT, DSH_TRANSCRIPT_V4,
};

/// The listed DSH rejoin standing matching the `(boundary, hands)` markers
/// carried in `input`, or `None` when either marker is absent or the pair
/// is unlisted.
pub(super) fn dsh_rejoin_standing(input: &Value) -> Option<DshRejoinStanding> {
    let boundary = input.get("boundary").and_then(Value::as_str)?;
    let hands = input.get("hands").and_then(Value::as_str)?;
    DshRejoinStanding::parse(boundary, hands)
}

/// Which stored transcript file a DSH stream mode censuses and validates:
/// `session.v4.jsonl` for native `0.2.2-rc.5`, `session.v3.jsonl` for the
/// legacy `0.1.5-rc.1` plugin route.
pub(super) const fn stream_transcript_name(mode: Option<DshStreamMode>) -> &'static str {
    match mode {
        Some(DshStreamMode::NativeJson(_)) => DSH_TRANSCRIPT_V4,
        Some(DshStreamMode::LegacyPlugin) | None => DSH_TRANSCRIPT,
    }
}

/// Whether the concrete boxed-hands presence and sealed boundary match
/// `standing`.
fn standing_matches(
    standing: DshRejoinStanding,
    has_boxed_hands: bool,
    sealed_stands: Option<SealedBoundary>,
) -> bool {
    match standing {
        DshRejoinStanding::HeadlessBoxedNamespace => {
            has_boxed_hands && sealed_stands == Some(SealedBoundary::Namespace)
        }
        DshRejoinStanding::HeadlessWork => !has_boxed_hands,
    }
}

const MEASURED_DASHSCOPE: &[u8] = include_bytes!("route_overlay/dashscope.yml");

/// Whether the seat's route is live-measured for native `0.2.2-rc.5` resume
/// under `standing` (`docs/evidence/adapters/dsh-resume-0-2-2.md`):
/// - `HeadlessBoxedNamespace`: `deepseek-official/deepseek-flash` only.
/// - `HeadlessWork`: also `dashscope/qwen4-max` with its measured overlay.
fn native_route_refusal(
    standing: DshRejoinStanding,
    model: Option<&str>,
    route_overlay: Option<&[u8]>,
) -> Option<&'static str> {
    let route = model.map_or("deepseek-official", dsh_route);
    match (standing, route) {
        (_, "deepseek-official") => (model.map(|pin| split_route(pin).1) != Some("deepseek-flash")
            || route_overlay.is_some())
        .then_some("unverified-harness"),
        (DshRejoinStanding::HeadlessWork, "dashscope") => (model != Some("dashscope/qwen4-max")
            || route_overlay != Some(MEASURED_DASHSCOPE))
        .then_some("unverified-harness"),
        _ => Some("restrictions-unavailable"),
    }
}

pub(super) fn host_resume_gate(
    input: &Value,
    isolation: mcp::DshIsolation,
    has_boxed_hands: bool,
) -> (Option<DshRejoinStanding>, ResumeGate) {
    pre_version_gate(input, isolation, has_boxed_hands, std::env::consts::OS)
}

/// Evaluate the fail-closed pre-version resume gate for a DSH launch, BEFORE
/// any `dsh --version` probe runs for resume planning (unboxed or boxed).
pub(super) fn pre_version_gate(
    input: &Value,
    isolation: mcp::DshIsolation,
    has_boxed_hands: bool,
    host_os: &str,
) -> (Option<DshRejoinStanding>, ResumeGate) {
    if resume_assessment(input).is_none() {
        return (None, ResumeGate::Disabled("unsupported-resume"));
    }
    let Some(standing) = dsh_rejoin_standing(input) else {
        return (None, ResumeGate::Disabled("restrictions-unavailable"));
    };
    let sealed_stands = mcp::Edge::new(input)
        .sealed()
        .and_then(|res| res.as_ref().ok())
        .and_then(|sealed| sealed.dialect.stands);
    if !standing_matches(standing, has_boxed_hands, sealed_stands) {
        return (
            Some(standing),
            ResumeGate::Disabled("restrictions-unavailable"),
        );
    }
    let gate = isolation.gate(standing, resume_gate(input, standing.shape()));
    let gate = match gate {
        ResumeGate::Enabled { .. }
            if host_os != "linux"
                && legacy_wrapper_digest(input, standing).is_none()
                && matches!(isolation, mcp::DshIsolation::Engine { .. }) =>
        {
            ResumeGate::Disabled("restrictions-unavailable")
        }
        other => other,
    };
    (Some(standing), gate)
}

/// The outcome of qualifying a DSH launch's harness identity and stream mode.
pub(super) struct QualifiedLaunch {
    pub(super) mode: Option<DshStreamMode>,
    pub(super) observed: Option<String>,
    pub(super) wrapper_digest: Option<String>,
    pub(super) refusal: Option<&'static str>,
}

/// Context for qualifying a DSH launch once its pre-version gate is settled.
pub(super) struct QualifyContext<'a> {
    pub(super) home: &'a Path,
    pub(super) session: Option<&'a str>,
    pub(super) input: &'a Value,
    pub(super) isolation: mcp::DshIsolation,
    pub(super) version: &'a VersionProbeTarget<'a>,
    pub(super) bindings: &'a [secret::BoundSecret],
    pub(super) selection: &'a dsh_hands::Selection,
    pub(super) model: Option<&'a str>,
    pub(super) route_overlay: Option<&'a [u8]>,
}

/// Qualify the launch's harness version and choose between `LegacyPlugin`
/// (declared `identity.wrapper_digest`) and `NativeJson` (absent
/// `identity.wrapper_digest` under `DshIsolation::Engine` only).
pub(super) fn qualify_launch(
    ctx: &QualifyContext<'_>,
    standing: Option<DshRejoinStanding>,
    gate: &ResumeGate,
    composite: impl FnOnce(&Path) -> Result<DshComposite, String>,
) -> QualifiedLaunch {
    match gate {
        ResumeGate::Disabled(reason) => QualifiedLaunch {
            mode: None,
            observed: None,
            wrapper_digest: None,
            refusal: ctx.session.map(|_| *reason),
        },
        ResumeGate::Enabled { pin } => {
            let Some(standing) = standing else {
                return declined_unverified(ctx.session, None);
            };
            if let Some(raw) = legacy_wrapper_digest(ctx.input, standing) {
                qualify_legacy(ctx, &pin.applies_to, raw, composite)
            } else {
                qualify_native(ctx, standing, &pin.applies_to)
            }
        }
    }
}

fn legacy_wrapper_digest(input: &Value, standing: DshRejoinStanding) -> Option<&Value> {
    input
        .pointer(&format!(
            "/resume_context/assessment/{}/identity/wrapper_digest",
            standing.shape()
        ))
        .filter(|value| !value.is_null())
}

fn declined_with(
    session: Option<&str>,
    reason: &'static str,
    observed: Option<String>,
) -> QualifiedLaunch {
    QualifiedLaunch {
        mode: None,
        observed,
        wrapper_digest: None,
        refusal: session.map(|_| reason),
    }
}

fn declined_unverified(session: Option<&str>, observed: Option<String>) -> QualifiedLaunch {
    declined_with(session, "unverified-harness", observed)
}

fn qualify_legacy(
    ctx: &QualifyContext<'_>,
    applies_to: &str,
    raw_digest: &Value,
    composite: impl FnOnce(&Path) -> Result<DshComposite, String>,
) -> QualifiedLaunch {
    let Some(declared) = raw_digest.as_str().filter(|value| recordable_digest(value)) else {
        return declined_unverified(ctx.session, None);
    };
    let Some(version) = ctx.selection.resume_version(ctx.version, ctx.bindings) else {
        return declined_unverified(ctx.session, None);
    };
    let observed = Some(version.clone());
    let mut digest = None;
    let mut qualified = false;
    if version == applies_to {
        if let Ok(value) = composite(ctx.home) {
            if value.canonical() == declared {
                digest = Some(value.canonical().to_string());
                qualified = true;
            }
        }
    }
    if qualified && ctx.session.is_some() {
        qualified = originating_harness_version(ctx.input) == observed.as_deref()
            && originating_wrapper_digest(ctx.input) == digest.as_deref();
    }
    QualifiedLaunch {
        mode: qualified.then_some(DshStreamMode::LegacyPlugin),
        observed,
        wrapper_digest: digest,
        refusal: (!qualified && ctx.session.is_some()).then_some("unverified-harness"),
    }
}

fn qualify_native(
    ctx: &QualifyContext<'_>,
    standing: DshRejoinStanding,
    applies_to: &str,
) -> QualifiedLaunch {
    // NativeJson is admitted ONLY under a fresh empty engine-only DSH_HOME,
    // never under an operator home that could carry unmeasured plugins.
    if !matches!(ctx.isolation, mcp::DshIsolation::Engine { .. }) {
        return declined_unverified(ctx.session, None);
    }
    if let Some(reason) = native_route_refusal(standing, ctx.model, ctx.route_overlay) {
        return declined_with(ctx.session, reason, None);
    }
    if ctx.session.is_some() && originating_boundary(ctx.input) != Some(standing.resume_boundary())
    {
        return declined_with(ctx.session, "restrictions-unavailable", None);
    }
    let Some(version) = ctx.selection.resume_version(ctx.version, ctx.bindings) else {
        return declined_unverified(ctx.session, None);
    };
    let observed = Some(version.clone());
    let mut qualified = version == applies_to;
    if qualified && ctx.session.is_some() {
        let no_originating_digest = ctx
            .input
            .pointer("/resume_context/originating_wrapper_digest")
            .is_none_or(Value::is_null);
        qualified =
            originating_harness_version(ctx.input) == observed.as_deref() && no_originating_digest;
    }
    QualifiedLaunch {
        mode: qualified.then_some(DshStreamMode::NativeJson(standing)),
        observed,
        wrapper_digest: None,
        refusal: (!qualified && ctx.session.is_some()).then_some("unverified-harness"),
    }
}

/// Stable file identity captured on the first admission selection and required
/// to match on the second selection so a symlink swap or directory replacement
/// between the two reads always fails closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FileIdentity {
    pub(super) canonical: PathBuf,
    dev: u64,
    ino: u64,
}

impl FileIdentity {
    pub(super) fn last_seq(&self) -> Option<u64> {
        self.sequence()?.complete()
    }

    /// Read the sequence from the open file whose inode is checked.
    pub(super) fn sequence(&self) -> Option<DshSequence> {
        let file = std::fs::File::open(&self.canonical).ok()?;
        let meta = file.metadata().ok()?;
        if (meta.dev(), meta.ino()) != (self.dev, self.ino) {
            return None;
        }
        read_sequence(file, DSH_SESSION_FILE_LIMIT)
    }
}

/// Maximum sequence among whole rows, with or without an unfinished suffix.
pub(super) enum DshSequence {
    Complete(u64),
    Partial(u64),
}

impl DshSequence {
    pub(super) fn complete(self) -> Option<u64> {
        match self {
            Self::Complete(last) => Some(last),
            Self::Partial(_) => None,
        }
    }
}

pub(super) fn read_sequence(file: std::fs::File, event_budget: u64) -> Option<DshSequence> {
    if file.metadata().ok()?.len() > DSH_SESSION_FILE_LIMIT {
        return None;
    }
    let mut reader = std::io::BufReader::new(file);
    let mut line = Vec::new();
    // The header is the first row and stays inside the header budget. It
    // names the session and carries no `seq`; it is not part of the
    // current-work boundary. A missing or cut header, or one that is not a
    // session row, has no usable sequence reading.
    let read = read_row(&mut reader, DSH_HEADER_LIMIT, &mut line)?;
    if read == 0 || line.last() != Some(&b'\n') {
        return None;
    }
    let header = serde_json::from_slice::<Value>(&line).ok()?;
    if !Row::new(&header, &[]).is("/type", "session") {
        return None;
    }
    read_event_sequence(reader, event_budget)
}

/// One row of at most `budget` bytes into `line`, answering how many bytes
/// it read; `None` when the reader fails.
fn read_row(reader: &mut impl BufRead, budget: u64, line: &mut Vec<u8>) -> Option<usize> {
    line.clear();
    reader.take(budget).read_until(b'\n', line).ok()
}

/// The highest `seq` among the event rows after the header: every row is
/// a whole event bounded by `budget`, and a short unterminated last event
/// is an incomplete suffix.
fn read_event_sequence(mut reader: impl BufRead, budget: u64) -> Option<DshSequence> {
    let mut last = 0u64;
    let mut line = Vec::new();
    loop {
        let read = read_row(&mut reader, budget, &mut line)?;
        if read == 0 {
            return Some(DshSequence::Complete(last));
        }
        // A row at its budget has no usable sequence reading.
        if line.last() != Some(&b'\n') {
            return ((read as u64) < budget).then_some(DshSequence::Partial(last));
        }
        let event = serde_json::from_slice::<Value>(&line).ok()?;
        if let Some(seq) = dsh_row_seq(&Row::new(&event, &[])).ok()? {
            last = last.max(seq);
        }
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum DshStoreError {
    #[error("dsh driver: the retained root is unreadable")]
    RootUnreadable,
    #[error("dsh driver: the retained root exceeds its enumeration budget")]
    EnumerationBudget,
    #[error("dsh driver: a retained project path is unreadable")]
    ProjectUnreadable,
    #[error("dsh driver: a retained project path escapes the owned root")]
    ProjectEscape,
    #[error("dsh driver: a retained project path is not a directory")]
    ProjectNotDirectory,
    #[error("dsh driver: a retained session path is unreadable")]
    SessionUnreadable,
    #[error("dsh driver: a retained session path escapes the owned root")]
    SessionEscape,
    #[error("dsh driver: a retained session path is not a directory")]
    SessionNotDirectory,
    #[error("dsh driver: the stored session file is unreadable")]
    FileUnreadable,
    #[error("dsh driver: the stored session file escapes the owned root")]
    FileEscape,
    #[error("dsh driver: the stored session file is not a regular file")]
    FileNotRegular,
    #[error("dsh driver: a retained session header is unreadable")]
    HeaderUnreadable,
    #[error("dsh driver: no stored depth-zero session names the offered id")]
    NoOfferedHeader,
    #[error("dsh driver: more than one stored session names the offered id")]
    AmbiguousOfferedHeader,
    #[error("dsh driver: the native retained root has more than one depth-zero session")]
    MultipleNativeRoots,
    #[error("dsh driver: the stored session drifted between admission reads")]
    SelectionDrift,
    #[error("dsh driver: the stored session sequence is unreadable")]
    SequenceUnreadable,
}

pub(super) fn file_identity(path: &Path) -> Result<FileIdentity, DshStoreError> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| DshStoreError::FileUnreadable)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(DshStoreError::FileNotRegular);
    }
    let canonical = std::fs::canonicalize(path).map_err(|_| DshStoreError::FileUnreadable)?;
    Ok(FileIdentity {
        canonical,
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

struct ResolvedDshRoot {
    root: PathBuf,
    file: FileIdentity,
}

struct OwnedDshTarget<'a> {
    locator: &'a str,
    recorded_home: &'a str,
}

/// Validated cross-visit engine-home admission result for `NativeJson`.
#[derive(Debug)]
pub(super) struct ValidatedEngineRoot {
    pub(super) recorded_home: PathBuf,
    pub(super) root: PathBuf,
    pub(super) first_seq: u64,
    pub(super) file: FileIdentity,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum OwnedDshTargetError {
    #[error("dsh driver: the offered session id is outside the admitted grammar")]
    InvalidSessionId,
    #[error("dsh driver: the owned target carries no provider id")]
    MissingProviderId,
    #[error("dsh driver: the owned target names a different root")]
    DifferentRoot,
    #[error("dsh driver: the owned target carries no persistence locator")]
    MissingLocator,
    #[error("dsh driver: the owned target carries no persistence home")]
    MissingHome,
    #[error("dsh driver: the owned target names a different persistence home")]
    DifferentHome,
    #[error(
        "dsh driver: the owned target names a persistence home outside this host's engine homes"
    )]
    OutsideEngineHomes,
    #[error("dsh driver: the recorded persistence home is owned by another user")]
    OtherOwner,
    #[error("dsh driver: the recorded persistence home carries a trailing slash")]
    TrailingSeparator,
    #[error("dsh driver: the recorded persistence home contains traversal")]
    NonNormalHome,
    #[error("dsh driver: the engine homes base is unset")]
    EngineHomesUnset,
    #[error("dsh driver: the engine homes base is unreadable")]
    EngineHomesUnreadable,
    #[error("dsh driver: the admitted dsh home is unreadable")]
    AdmittedHomeUnreadable,
    #[error("dsh driver: the recorded persistence home is unreadable")]
    RecordedHomeUnreadable,
    #[error("dsh driver: the recorded persistence home does not match the engine-home prefix")]
    WrongHomePrefix,
    #[error("dsh driver: the recorded persistence home is not a real directory")]
    HomeNotDirectory,
    #[error("dsh driver: the recorded persistence home is group- or world-writable")]
    WritableHome,
    #[error("dsh driver: the owned persistence locator exceeds the admitted bound")]
    LocatorTooLong,
    #[error("dsh driver: the owned persistence locator is not a bounded relative path")]
    AbsoluteLocator,
    #[error(
        "dsh driver: the owned persistence locator is not a bounded, round-tripping relative path"
    )]
    NonNormalLocator,
    #[error("dsh driver: the owned persistence locator does not resolve")]
    LocatorUnresolved,
    #[error("dsh driver: the owned persistence locator escapes the dsh home")]
    LocatorEscape,
    #[error("dsh driver: the owned persistence locator is not a directory")]
    LocatorNotDirectory,
    #[error("dsh driver: the owned persistence locator traverses a symlink")]
    LocatorSymlink,
    #[error(transparent)]
    Store(#[from] DshStoreError),
}

impl OwnedDshTargetError {
    pub(super) fn refusal(&self) -> &'static str {
        match self {
            Self::InvalidSessionId => "invalid-session-id",
            Self::DifferentHome | Self::OutsideEngineHomes | Self::OtherOwner => "instance-changed",
            Self::MissingProviderId
            | Self::DifferentRoot
            | Self::MissingLocator
            | Self::MissingHome
            | Self::TrailingSeparator
            | Self::NonNormalHome
            | Self::EngineHomesUnset
            | Self::EngineHomesUnreadable
            | Self::AdmittedHomeUnreadable
            | Self::RecordedHomeUnreadable
            | Self::WrongHomePrefix
            | Self::HomeNotDirectory
            | Self::WritableHome
            | Self::LocatorTooLong
            | Self::AbsoluteLocator
            | Self::NonNormalLocator
            | Self::LocatorUnresolved
            | Self::LocatorEscape
            | Self::LocatorNotDirectory
            | Self::LocatorSymlink
            | Self::Store(_) => "unverified-harness",
        }
    }
}

fn parse_owned_dsh_target<'a>(
    input: &'a Value,
    id: &str,
) -> Result<OwnedDshTarget<'a>, OwnedDshTargetError> {
    use OwnedDshTargetError::*;
    if !plain_dsh_session_id(id) {
        return Err(InvalidSessionId);
    }
    let provider = input
        .pointer("/resume_context/owned_target/provider_id")
        .and_then(Value::as_str)
        .ok_or(MissingProviderId)?;
    if provider != id {
        return Err(DifferentRoot);
    }
    let locator = input
        .pointer("/resume_context/owned_target/persistence_locator")
        .and_then(Value::as_str)
        .filter(|locator| !locator.is_empty())
        .ok_or(MissingLocator)?;
    let recorded_home = input
        .pointer("/resume_context/owned_target/persistence_home")
        .and_then(Value::as_str)
        .filter(|home| !home.is_empty())
        .ok_or(MissingHome)?;
    Ok(OwnedDshTarget {
        locator,
        recorded_home,
    })
}

fn validate_locator_components(locator: &str) -> Result<&Path, OwnedDshTargetError> {
    if locator.is_empty() {
        return Err(OwnedDshTargetError::MissingLocator);
    }
    if locator.chars().count() > DSH_LOCATOR_LIMIT {
        return Err(OwnedDshTargetError::LocatorTooLong);
    }
    let relative = Path::new(locator);
    if relative.is_absolute() {
        return Err(OwnedDshTargetError::AbsoluteLocator);
    }
    for component in relative.components() {
        match component {
            Component::Normal(name) if !name.to_string_lossy().contains('\\') => {}
            _ => {
                return Err(OwnedDshTargetError::NonNormalLocator);
            }
        }
    }
    Ok(relative)
}

fn reject_symlink_segments(
    canonical_home: &Path,
    relative: &Path,
) -> Result<(), OwnedDshTargetError> {
    let mut cursor = canonical_home.to_path_buf();
    // `resolve_dsh_root_checked` first calls `validate_locator_components`.
    // `dsh_owned_locators_resolve_only_beneath_the_home_and_name_the_offered_root`
    // binds the validated-relative-path invariant.
    for name in relative {
        cursor.push(name);
        let meta = std::fs::symlink_metadata(&cursor)
            .map_err(|_| OwnedDshTargetError::LocatorUnresolved)?;
        if meta.file_type().is_symlink() {
            return Err(OwnedDshTargetError::LocatorSymlink);
        }
    }
    Ok(())
}

/// Resolve one owned DSH persistence locator beneath `home`, verifying
/// canonical containment, rejecting symlink segments inside the home, and
/// capturing the first selected file's `(canonical, dev, ino)` identity.
fn resolve_dsh_root_checked(
    home: &Path,
    locator: &str,
    expected: &str,
    filename: &str,
) -> Result<ResolvedDshRoot, OwnedDshTargetError> {
    let relative = validate_locator_components(locator)?;
    let canonical_home =
        std::fs::canonicalize(home).map_err(|_| OwnedDshTargetError::AdmittedHomeUnreadable)?;
    let resolved = std::fs::canonicalize(canonical_home.join(relative))
        .map_err(|_| OwnedDshTargetError::LocatorUnresolved)?;
    if !resolved.starts_with(&canonical_home) {
        return Err(OwnedDshTargetError::LocatorEscape);
    }
    reject_symlink_segments(&canonical_home, relative)?;
    if !resolved.is_dir() {
        return Err(OwnedDshTargetError::LocatorNotDirectory);
    }
    let first_file = dsh_session_file_for(&resolved, expected, filename)?;
    let file = file_identity(&first_file)?;
    Ok(ResolvedDshRoot {
        root: resolved,
        file,
    })
}

/// Resolve one owned DSH persistence locator beneath the admitted home.
/// The locator is a bounded relative path; an absolute path, a `..`
/// component, a symlink escape or a locator over the 80-character bound is
/// refused, and the resolved directory must hold exactly one depth-zero
/// session header naming the offered id (task 8.8(d)).
///
/// The returned root keeps the caller's admitted-home spelling (rather
/// than the canonical target) so the planned locator can be recomputed
/// from the same address without a lossy conversion: a symlinked spelling
/// of the same canonical home is equivalent, and the canonical containment
/// check is what rejects an escape.
#[cfg(test)]
pub(super) fn resolve_dsh_root(
    home: &Path,
    locator: &str,
    expected: &str,
) -> Result<PathBuf, OwnedDshTargetError> {
    resolve_dsh_root_checked(home, locator, expected, DSH_TRANSCRIPT)?;
    Ok(home.join(locator))
}

fn verify_second_selection(
    resolved: &ResolvedDshRoot,
    id: &str,
    select_file: &dyn Fn(&Path, &str) -> Result<PathBuf, DshStoreError>,
) -> Result<u64, OwnedDshTargetError> {
    let second = select_file(&resolved.root, id)?;
    let second_id = file_identity(&second)?;
    if second_id != resolved.file {
        return Err(DshStoreError::SelectionDrift.into());
    }
    second_id
        .last_seq()
        .ok_or(DshStoreError::SequenceUnreadable.into())
}

/// Validate a cross-visit retained transcript root owned by a prior
/// `DshHome::Engine` directory under the current host's `ENGINE_HOMES` base.
pub(super) fn owned_dsh_root_engine(
    input: &Value,
    id: &str,
    select_file: &dyn Fn(&Path, &str) -> Result<PathBuf, DshStoreError>,
) -> Result<ValidatedEngineRoot, OwnedDshTargetError> {
    let base = DshHome::engine_homes_base();
    let euid = rustix::process::geteuid().as_raw();
    owned_dsh_root_engine_with(base.as_deref(), euid, input, id, select_file)
}

/// Testable seam for [`owned_dsh_root_engine`] with explicit `ENGINE_HOMES`
/// base and expected effective UID.
pub(super) fn owned_dsh_root_engine_with(
    engine_homes_base: Option<&Path>,
    euid: u32,
    input: &Value,
    id: &str,
    select_file: &dyn Fn(&Path, &str) -> Result<PathBuf, DshStoreError>,
) -> Result<ValidatedEngineRoot, OwnedDshTargetError> {
    let target = parse_owned_dsh_target(input, id)?;
    let canonical_recorded = validate_engine_home(engine_homes_base, euid, target.recorded_home)?;
    let resolved =
        resolve_dsh_root_checked(&canonical_recorded, target.locator, id, DSH_TRANSCRIPT_V4)?;
    let first_seq = verify_second_selection(&resolved, id, select_file)?;
    Ok(ValidatedEngineRoot {
        recorded_home: canonical_recorded,
        root: resolved.root,
        first_seq,
        file: resolved.file,
    })
}

fn validate_engine_home(
    engine_homes_base: Option<&Path>,
    euid: u32,
    recorded_home: &str,
) -> Result<PathBuf, OwnedDshTargetError> {
    use OwnedDshTargetError::*;
    if recorded_home.ends_with('/') {
        return Err(TrailingSeparator);
    }
    // Path::components normalizes interior dots and trailing '/.' away.
    if recorded_home
        .split('/')
        .any(|part| matches!(part, "." | ".."))
    {
        return Err(NonNormalHome);
    }
    let base = engine_homes_base.ok_or(EngineHomesUnset)?;
    let canonical_base = std::fs::canonicalize(base).map_err(|_| EngineHomesUnreadable)?;
    let recorded = Path::new(recorded_home);
    let relative = recorded
        .strip_prefix(base)
        .or_else(|_| recorded.strip_prefix(&canonical_base))
        .map_err(|_| OutsideEngineHomes)?;
    let mut components = relative.components();
    let (Some(Component::Normal(leaf)), None) = (components.next(), components.next()) else {
        return Err(OutsideEngineHomes);
    };
    if !leaf
        .to_str()
        .is_some_and(|name| name.starts_with(brokkr_protocol::adapter_data::DSH_ENTRY_PREFIX))
    {
        return Err(WrongHomePrefix);
    }
    let canonical_recorded = canonical_base.join(leaf);
    let meta =
        std::fs::symlink_metadata(&canonical_recorded).map_err(|_| RecordedHomeUnreadable)?;
    if !meta.file_type().is_dir() {
        return Err(HomeNotDirectory);
    }
    if meta.uid() != euid {
        return Err(OtherOwner);
    }
    if meta.mode() & 0o022 != 0 {
        return Err(WritableHome);
    }
    Ok(canonical_recorded)
}

/// Production second-selection helper for `NativeJson` (`session.v4.jsonl`).
pub(super) fn dsh_session_file_v4(root: &Path, expected: &str) -> Result<PathBuf, DshStoreError> {
    dsh_session_file_for(root, expected, DSH_TRANSCRIPT_V4)
}

/// The offered root resolved beneath the admitted operator home, plus the
/// sequence boundary a warm fold starts after (legacy `0.1.5-rc.1` plugin
/// route; task 8.8(d); design D6 and D10).
pub(super) fn owned_dsh_root(
    home: &Path,
    input: &Value,
    id: &str,
    select_file: &dyn Fn(&Path, &str) -> Result<PathBuf, DshStoreError>,
) -> Result<(PathBuf, u64), OwnedDshTargetError> {
    use OwnedDshTargetError::*;
    let target = parse_owned_dsh_target(input, id)?;
    let canonical_home = std::fs::canonicalize(home).map_err(|_| AdmittedHomeUnreadable)?;
    let canonical_recorded =
        std::fs::canonicalize(target.recorded_home).map_err(|_| RecordedHomeUnreadable)?;
    if canonical_home != canonical_recorded {
        return Err(DifferentHome);
    }
    let resolved = resolve_dsh_root_checked(&canonical_home, target.locator, id, DSH_TRANSCRIPT)?;
    let boundary = verify_second_selection(&resolved, id, select_file)?;
    Ok((resolved.root, boundary))
}

#[cfg(test)]
mod host_os_tests;
#[cfg(test)]
mod tests;
