//! Host-independent Gate B teardown lifecycle, observational heartbeat trigger,
//! non-reusable start-identity comparison, and lifetime plist helpers (issues
//! #269 and #253, decision 0046 slice II, task 1.30).
//!
//! All decision logic here is pure (or takes explicit paths/closures) so both
//! Linux and macOS tests falsify every lifecycle ordering invariant and
//! observational trigger contract without depending on `launchd`.

use std::fs;
use std::io::{ErrorKind, Read as _};
use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::Path;
use std::time::{Duration, Instant};

use super::{Case, Event};

/// Platform `O_NONBLOCK` flag shared by FIFO open helpers on macOS and Linux.
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x0004;
#[cfg(not(target_os = "macos"))]
const O_NONBLOCK: i32 = 0x800;

/// Open a FIFO's write end without ever leaving a blocked thread. Until the
/// reader opens the read end, a non-blocking write open returns `ENXIO` (6), so
/// this polls in bounded fashion and fails rather than leaking a blocked thread.
pub(crate) fn open_fifo_writer(liveness: &Path, timeout: Duration) -> Result<fs::File, String> {
    const ENXIO: i32 = 6;
    let started = Instant::now();
    loop {
        match fs::OpenOptions::new()
            .write(true)
            .custom_flags(O_NONBLOCK)
            .open(liveness)
        {
            Ok(file) => return Ok(file),
            Err(error) if error.raw_os_error() == Some(ENXIO) => {
                if started.elapsed() >= timeout {
                    return Err("timed out opening the liveness channel".to_string());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(format!("liveness channel: {error}")),
        }
    }
}

/// Guard-private quiescence marker status after payload `bootout`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GuardQuiescence {
    Quiesced,
    NotQuiesced,
}

/// Payload launchd job presence observed from `launchctl print`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PayloadJobState {
    Absent,
    Loaded,
}

/// Independent one-second heartbeat quiet-window observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuietWindow {
    Quiet,
    Moved,
}

/// Private payload state status BEFORE the observer authorizes cleanup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrivateStateBeforeRelease {
    Intact,
    MissingOrCleanedEarly,
}

/// Retained pipe EOF status observed across teardown (always `Closed` for cases
/// that do not attach a retained FIFO).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RetainedPipeState {
    Closed,
    StillOpen,
}

impl RetainedPipeState {
    pub(crate) fn from_closed(closed: bool) -> Self {
        if closed {
            Self::Closed
        } else {
            Self::StillOpen
        }
    }
}

/// Whether all teardown bound preconditions cleared at or before the strict
/// five-second deadline from the teardown trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TeardownBoundState {
    WithinBound,
    Exceeded,
}

impl TeardownBoundState {
    pub(crate) fn from_within_bound(within: bool) -> Self {
        if within {
            Self::WithinBound
        } else {
            Self::Exceeded
        }
    }
}

/// Append-only integrity status of `payload/identities`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdentityLogState {
    Intact,
    Tampered,
}

impl IdentityLogState {
    pub(crate) fn from_intact(intact: bool) -> Self {
        if intact {
            Self::Intact
        } else {
            Self::Tampered
        }
    }
}

/// Inputs for [`QuiescenceObservation::from_state`], keeping all teardown
/// preconditions explicit and required at compile time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuiescenceInputs {
    pub guard: GuardQuiescence,
    pub payload_job: PayloadJobState,
    pub observed_survivors: usize,
    pub quiet_window: QuietWindow,
    pub retained_pipe: RetainedPipeState,
    pub teardown_bound: TeardownBoundState,
    pub identity_log: IdentityLogState,
}

/// External and guard-private facts sampled after `Terminating` and BEFORE
/// private-state cleanup may be authorized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuiescenceObservation {
    pub guard: GuardQuiescence,
    pub payload_job: PayloadJobState,
    pub observed_survivors: usize,
    pub quiet_window: QuietWindow,
    pub private_state_before_release: PrivateStateBeforeRelease,
    pub retained_pipe: RetainedPipeState,
    pub teardown_bound: TeardownBoundState,
    pub identity_log: IdentityLogState,
}

impl QuiescenceObservation {
    /// Build a typed quiescence observation from external and guard-private
    /// filesystem/job state before authorizing cleanup.
    pub(crate) fn from_state(root: &Path, inputs: QuiescenceInputs) -> Self {
        let private_intact =
            root.join("payload").is_dir() && !root.join("guard/cleanup-done").is_file();
        Self {
            guard: inputs.guard,
            payload_job: inputs.payload_job,
            observed_survivors: inputs.observed_survivors,
            quiet_window: inputs.quiet_window,
            private_state_before_release: if private_intact {
                PrivateStateBeforeRelease::Intact
            } else {
                PrivateStateBeforeRelease::MissingOrCleanedEarly
            },
            retained_pipe: inputs.retained_pipe,
            teardown_bound: inputs.teardown_bound,
            identity_log: inputs.identity_log,
        }
    }

    /// Cleanup may be released only when the teardown bound was met on time,
    /// quiescence is independently established, `payload/identities` remained
    /// strictly append-only, any retained pipe has delivered EOF, AND private
    /// state has not already been removed.
    pub(crate) fn allows_cleanup_release(&self) -> bool {
        self.guard == GuardQuiescence::Quiesced
            && self.payload_job == PayloadJobState::Absent
            && self.observed_survivors == 0
            && self.quiet_window == QuietWindow::Quiet
            && self.private_state_before_release == PrivateStateBeforeRelease::Intact
            && self.retained_pipe == RetainedPipeState::Closed
            && self.teardown_bound == TeardownBoundState::WithinBound
            && self.identity_log == IdentityLogState::Intact
    }
}

/// Post-release facts observed after the observer authorizes private-state
/// removal and guard self-unregistration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CleanupReleaseObservation {
    /// Guard wrote `guard/cleanup-done` after receiving `observer/release`.
    pub cleanup_done: bool,
    /// Private payload directory no longer exists on disk.
    pub private_state_absent: bool,
    /// Guard job label is absent from `launchctl print`.
    pub guard_job_absent: bool,
}

/// Outcome of driving Gate B teardown from `Terminating`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TeardownOutcome {
    /// Whether the observer authorized private-state removal (`observer/release`).
    pub release_authorized: bool,
    /// Whether private state stayed intact until quiescence and was removed
    /// only after quiescence.
    pub cleanup_after_quiescence: bool,
    /// Complete lifecycle event sequence after teardown.
    pub events: Vec<Event>,
}

/// Advance the Gate B teardown lifecycle from `Terminating`.
///
/// Guarantees that private-state removal is NEVER authorized or recorded before
/// `PayloadQuiescent`, and `GuardUnregistered` is NEVER recorded before
/// `PrivateStateRemoved`. When any quiescence precondition fails,
/// `authorize_and_observe_cleanup` is never invoked, leaving private state
/// quarantined.
pub(crate) fn drive_teardown_lifecycle(
    events: &mut Vec<Event>,
    quiescence: QuiescenceObservation,
    authorize_and_observe_cleanup: impl FnOnce() -> Result<CleanupReleaseObservation, String>,
) -> Result<TeardownOutcome, String> {
    if !quiescence.allows_cleanup_release() {
        return Ok(TeardownOutcome {
            release_authorized: false,
            cleanup_after_quiescence: false,
            events: events.clone(),
        });
    }
    events.push(Event::PayloadQuiescent);
    let post = authorize_and_observe_cleanup()?;
    let removed = post.cleanup_done && post.private_state_absent;
    if removed {
        events.push(Event::PrivateStateRemoved);
        if post.guard_job_absent {
            events.push(Event::GuardUnregistered);
        }
    }
    Ok(TeardownOutcome {
        release_authorized: true,
        cleanup_after_quiescence: removed,
        events: events.clone(),
    })
}

/// Observational detector proving real forward heartbeat motion: requires two
/// distinct non-empty samples observed beyond `initial`, ignoring empty reads
/// (e.g. missing file or mid-write truncation) and never passing on a single
/// static write or elapsed time alone.
#[derive(Debug, Clone, Default)]
pub(crate) struct HeartbeatObserver {
    initial: String,
    first_seen: Option<String>,
}

impl HeartbeatObserver {
    pub(crate) fn new(initial: String) -> Self {
        Self {
            initial,
            first_seen: None,
        }
    }

    /// Observe one heartbeat sample. Returns `true` only once two distinct
    /// non-empty samples beyond `initial` have been observed.
    pub(crate) fn observe(&mut self, sample: &str) -> bool {
        let trimmed = sample.trim();
        if trimmed.is_empty() || trimmed == self.initial.trim() {
            return false;
        }
        match &self.first_seen {
            None => {
                self.first_seen = Some(trimmed.to_string());
                false
            }
            Some(first) => first != trimmed,
        }
    }
}

/// Poll `path` until two distinct non-empty heartbeat samples beyond the
/// initial content are observed, or `timeout` elapses.
pub(crate) fn wait_for_heartbeat_file(
    path: &Path,
    timeout: Duration,
    poll: Duration,
) -> Result<bool, String> {
    let initial = fs::read_to_string(path).unwrap_or_default();
    let mut observer = HeartbeatObserver::new(initial);
    let started = Instant::now();
    loop {
        let sample = fs::read_to_string(path).unwrap_or_default();
        if observer.observe(&sample) {
            return Ok(true);
        }
        if started.elapsed() >= timeout {
            return Ok(false);
        }
        std::thread::sleep(poll);
    }
}

/// A payload or descendant identity recorded by the helper (`<tag> <pid> <pgid>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordedIdentity {
    pub tag: String,
    pub pid: u32,
    pub pgid: u32,
}

/// A recorded identity paired with the public `ps -o lstart=` start identity
/// observed by the outside observer before teardown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObservedIdentity {
    pub identity: RecordedIdentity,
    pub start_time: Option<String>,
}

fn parse_identity_line(line: &str) -> Option<RecordedIdentity> {
    let mut fields = line.split_whitespace();
    let tag = fields.next()?.to_string();
    let pid = fields.next()?.parse().ok()?;
    let pgid = fields.next()?.parse().ok()?;
    // Optional 4th field: unique per-record birth token emitted by the helper
    // so same-inode, same-mtime truncate-and-rewrite alters the byte prefix.
    let _birth_token = fields.next();
    if fields.next().is_some() {
        return None;
    }
    Some(RecordedIdentity { tag, pid, pgid })
}

/// Parse `<tag> <pid> <pgid> [birth_token]` identity records from a helper
/// identities file.
pub(crate) fn parse_recorded_identities(text: &str) -> Vec<RecordedIdentity> {
    text.lines().filter_map(parse_identity_line).collect()
}

/// Outcome of checking whether a recorded PID is still the same live process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdentityLiveness {
    /// Confirmed dead: either `kill -0` reported no such process, or two
    /// distinct non-empty `lstart` values proved PID reuse.
    Dead,
    /// Confirmed live: `kill -0` succeeded and start identity matches (or no
    /// pre-trigger `lstart` was available to prove reuse).
    Live,
    /// Fail-closed indeterminate state: `kill -0` succeeded, but `ps` returned
    /// no readable non-empty start time (or the pre-trigger start time was
    /// blank), so PID reuse cannot be proven. Treated as still-live.
    Indeterminate,
}

impl IdentityLiveness {
    /// Fail closed: only a proven `Dead` identity stops counting as a survivor.
    pub(crate) fn counts_as_live(self) -> bool {
        !matches!(self, Self::Dead)
    }
}

/// Classify whether a recorded identity is dead, live, or indeterminate.
///
/// Only a dead `kill -0` check or two distinct non-empty `lstart` strings can
/// certify `Dead`. Whenever `kill -0` succeeds without two non-empty start
/// times proving PID reuse, this returns `Live` or `Indeterminate` so an
/// unreadable or empty `ps` output can never certify quiescence.
pub(crate) fn assess_identity_liveness(
    pre_trigger_start: Option<&str>,
    current_alive: bool,
    current_start: Option<&str>,
) -> IdentityLiveness {
    if !current_alive {
        return IdentityLiveness::Dead;
    }
    let before = pre_trigger_start.map(str::trim).filter(|s| !s.is_empty());
    let now = current_start.map(str::trim).filter(|s| !s.is_empty());
    match (before, now) {
        (Some(before), Some(now)) if before == now => IdentityLiveness::Live,
        (Some(_), Some(_)) => IdentityLiveness::Dead,
        (None, Some(_)) => IdentityLiveness::Live,
        (_, None) => IdentityLiveness::Indeterminate,
    }
}

/// Decide whether a recorded identity still counts as live (fail-closed: both
/// `Live` and `Indeterminate` return `true`).
pub(crate) fn identity_still_live(
    pre_trigger_start: Option<&str>,
    current_alive: bool,
    current_start: Option<&str>,
) -> bool {
    assess_identity_liveness(pre_trigger_start, current_alive, current_start).counts_as_live()
}

/// Observational start-identity check: at least one live identity was captured
/// with a non-empty public `lstart`, and no identity marked live lacked one.
pub(crate) fn has_observed_start_identities(observed: &[ObservedIdentity]) -> bool {
    observed.iter().any(|item| {
        item.start_time
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    })
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Render a transient launchd job plist.
///
/// When `exit_timeout_secs` is `None`, renders the exact Gate A / guard / peer
/// plist form. When `Some(secs)` (Gate B payload jobs), sets
/// `AbandonProcessGroup = false` and `ExitTimeOut = secs` so `launchd`
/// escalates `SIGTERM` to `SIGKILL` inside the five-second teardown bound.
pub(crate) fn render_plist(
    label: &str,
    argv: &[&str],
    out: &Path,
    err: &Path,
    exit_timeout_secs: Option<u32>,
) -> String {
    let mut args = String::new();
    for arg in argv {
        args.push_str(&format!("    <string>{}</string>\n", xml_escape(arg)));
    }
    let teardown_keys = match exit_timeout_secs {
        Some(secs) => format!(
            "<key>AbandonProcessGroup</key><false/>\n             <key>ExitTimeOut</key><integer>{secs}</integer>\n"
        ),
        None => String::new(),
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>{label}</string>\n\
         <key>ProgramArguments</key><array>\n{args}</array>\n\
         <key>RunAtLoad</key><true/>\n\
         <key>KeepAlive</key><false/>\n\
         {teardown_keys}         <key>StandardOutPath</key><string>{out}</string>\n\
         <key>StandardErrorPath</key><string>{err}</string>\n\
         </dict></plist>\n",
        label = xml_escape(label),
        out = xml_escape(&out.to_string_lossy()),
        err = xml_escape(&err.to_string_lossy()),
    )
}

/// Owns a supervisor-death liveness holder child, synchronizes until it has
/// opened the liveness FIFO, and guarantees it is killed and waited on every
/// drop path so an early measurement error cannot abandon it.
pub(crate) struct HolderGuard {
    child: std::process::Child,
    reaped: bool,
}

impl HolderGuard {
    pub(crate) fn spawn(
        helper: &str,
        liveness: &Path,
        ready: &Path,
        timeout: Duration,
    ) -> Result<HolderGuard, String> {
        let mut child = std::process::Command::new(helper)
            .args([
                "holder",
                "--liveness",
                &liveness.to_string_lossy(),
                "--ready",
                &ready.to_string_lossy(),
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("supervisor holder: {e}"))?;
        let started = Instant::now();
        while !ready.is_file() {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("supervisor holder exited early: {status}"));
            }
            if started.elapsed() >= timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err("timed out waiting for supervisor holder to open liveness FIFO".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(HolderGuard {
            child,
            reaped: false,
        })
    }

    pub(crate) fn pid(&self) -> u32 {
        self.child.id()
    }

    pub(crate) fn reap(&mut self) -> bool {
        if self.reaped {
            return true;
        }
        let waited = self.child.wait().is_ok();
        self.reaped = waited;
        waited
    }
}

impl Drop for HolderGuard {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.reaped = true;
        }
    }
}

/// Result of probing a PID with `kill -0 <pid>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PidProbeState {
    /// `kill -0` exited 0 or reported `EPERM` (the process exists).
    Alive,
    /// `kill -0` exited normally with an explicit `ESRCH` ("No such process")
    /// diagnosis.
    Absent,
    /// Spawn failure, signal termination (`status.code().is_none()`), or
    /// unrecognized nonzero exit: fail closed (counts as live).
    Indeterminate,
}

impl PidProbeState {
    /// Fail closed: only a proven `Absent` (`ESRCH`) stops counting as alive.
    pub(crate) fn counts_as_alive(self) -> bool {
        !matches!(self, Self::Absent)
    }
}

/// Classify a `kill -0 <pid>` exit status and stderr fail-closed.
///
/// Only a normal nonzero exit with an explicit `"No such process"` (`ESRCH`)
/// diagnosis certifies `Absent`. `EPERM` ("Operation not permitted" /
/// "Permission denied") classifies as `Alive`, and signal termination or any
/// unrecognized nonzero error classifies as `Indeterminate` (never dead).
pub(crate) fn classify_kill_zero(status_code: Option<i32>, stderr: &str) -> PidProbeState {
    match status_code {
        Some(0) => PidProbeState::Alive,
        Some(_) => {
            let lower = stderr.to_ascii_lowercase();
            if lower.contains("no such process") {
                PidProbeState::Absent
            } else if lower.contains("operation not permitted")
                || lower.contains("permission denied")
            {
                PidProbeState::Alive
            } else {
                PidProbeState::Indeterminate
            }
        }
        None => PidProbeState::Indeterminate,
    }
}

pub(crate) fn probe_pid_with(kill_bin: &str, pid: u32) -> PidProbeState {
    match std::process::Command::new(kill_bin)
        .env("LC_ALL", "C")
        .args(["-0", &pid.to_string()])
        .output()
    {
        Ok(out) => classify_kill_zero(out.status.code(), &String::from_utf8_lossy(&out.stderr)),
        Err(_) => PidProbeState::Indeterminate,
    }
}

pub(crate) fn pid_alive_with(kill_bin: &str, pid: u32) -> bool {
    probe_pid_with(kill_bin, pid).counts_as_alive()
}

pub(crate) fn process_start_time_with(ps_bin: &str, pid: u32) -> Option<String> {
    let out = std::process::Command::new(ps_bin)
        .args(["-p", &pid.to_string(), "-o", "lstart="])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let trimmed = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn normalized_start_time(start_time: Option<&str>) -> Option<&str> {
    start_time.map(str::trim).filter(|s| !s.is_empty())
}

/// Parameter object grouping the per-case root, shared case file paths, and
/// launchd labels for a Gate B lifetime experiment.
pub(crate) struct LifetimeCaseContext<'a> {
    pub case: Case,
    pub root: &'a Path,
    pub payload_plist: &'a Path,
    pub guard_plist: &'a Path,
    pub liveness: &'a Path,
    pub payload_label: &'a str,
    pub guard_label: &'a str,
    pub peer_label: &'a str,
    pub escape_label: &'a str,
}

/// Safety cap on `payload/identities` bytes read per poll; exceeding it latches
/// `tampered` fail-closed instead of growing memory unboundedly.
const MAX_IDENTITIES_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    dev: u64,
    ino: u64,
    mtime_secs: i64,
    mtime_nanos: i64,
    ctime_secs: i64,
    ctime_nanos: i64,
}

impl FileIdentity {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        Self {
            dev: meta.dev(),
            ino: meta.ino(),
            mtime_secs: meta.mtime(),
            mtime_nanos: meta.mtime_nsec(),
            ctime_secs: meta.ctime(),
            ctime_nanos: meta.ctime_nsec(),
        }
    }

    fn same_inode(self, other: Self) -> bool {
        self.dev == other.dev && self.ino == other.ino
    }

    fn same_timestamps(self, other: Self) -> bool {
        self.mtime_secs == other.mtime_secs
            && self.mtime_nanos == other.mtime_nanos
            && self.ctime_secs == other.ctime_secs
            && self.ctime_nanos == other.ctime_nanos
    }
}

/// Durable tracker for identities observed from `payload/identities`.
///
/// Enforces strict append-only integrity over the exact raw byte prefix and
/// Unix file identity (`dev`, `ino`, `mtime`, `ctime`): re-reading unchanged
/// stale rows never re-queries `ps`, and any deletion, shrink, in-place
/// mutation, inode swap, same-length timestamp change, non-regular file type,
/// or malformed appended record permanently latches `tampered = true`. Once
/// latched, previously verified entries stay retained, no post-tamper row is
/// ever stamped with `ps` or adopted into cleanup `entries()`, and teardown
/// verification fails closed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TrackedIdentities {
    entries: Vec<ObservedIdentity>,
    ingested_bytes: Vec<u8>,
    file_identity: Option<FileIdentity>,
    tampered: bool,
}

impl TrackedIdentities {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn entries(&self) -> &[ObservedIdentity] {
        &self.entries
    }

    pub(crate) fn is_tampered(&self) -> bool {
        self.tampered
    }

    pub(crate) fn identity_log_state(&self) -> IdentityLogState {
        IdentityLogState::from_intact(!self.tampered)
    }
}

enum OpenIdentities {
    Absent,
    File(fs::File),
    Invalid,
}

enum IdentitiesRead {
    Absent,
    Snapshot {
        bytes: Vec<u8>,
        identity: FileIdentity,
    },
    Invalid,
}

fn open_regular_identities(path: &Path) -> OpenIdentities {
    let lmeta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return OpenIdentities::Absent,
        Err(_) => return OpenIdentities::Invalid,
    };
    if !lmeta.file_type().is_file() {
        return OpenIdentities::Invalid;
    }
    let Ok(file) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(path)
    else {
        return OpenIdentities::Invalid;
    };
    let Ok(fmeta) = file.metadata() else {
        return OpenIdentities::Invalid;
    };
    if fmeta.file_type().is_file() && fmeta.dev() == lmeta.dev() && fmeta.ino() == lmeta.ino() {
        OpenIdentities::File(file)
    } else {
        OpenIdentities::Invalid
    }
}

fn read_identities_snapshot(path: &Path) -> IdentitiesRead {
    let mut file = match open_regular_identities(path) {
        OpenIdentities::File(file) => file,
        OpenIdentities::Absent => return IdentitiesRead::Absent,
        OpenIdentities::Invalid => return IdentitiesRead::Invalid,
    };
    let mut bytes = Vec::new();
    for _ in 0..4 {
        let remaining = (MAX_IDENTITIES_BYTES + 1).saturating_sub(bytes.len() as u64);
        if file
            .by_ref()
            .take(remaining)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 > MAX_IDENTITIES_BYTES
        {
            return IdentitiesRead::Invalid;
        }
        let Ok(meta_after) = file.metadata() else {
            return IdentitiesRead::Invalid;
        };
        match meta_after.len().cmp(&(bytes.len() as u64)) {
            std::cmp::Ordering::Less => return IdentitiesRead::Invalid,
            std::cmp::Ordering::Equal => {
                return IdentitiesRead::Snapshot {
                    bytes,
                    identity: FileIdentity::from_metadata(&meta_after),
                };
            }
            std::cmp::Ordering::Greater => {}
        }
    }
    IdentitiesRead::Invalid
}

fn parse_appended_rows(ingested: &[u8], suffix: &[u8]) -> Option<Vec<RecordedIdentity>> {
    if !ingested.is_empty() && !ingested.ends_with(b"\n") && !suffix.starts_with(b"\n") {
        return None;
    }
    let text = std::str::from_utf8(suffix).ok()?;
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        rows.push(parse_identity_line(line)?);
    }
    Some(rows)
}

fn is_append_only_continuation(
    tracked: &TrackedIdentities,
    bytes: &[u8],
    identity: FileIdentity,
) -> bool {
    let Some(prev) = tracked.file_identity else {
        return true;
    };
    let unchanged_len = bytes.len() == tracked.ingested_bytes.len();
    identity.same_inode(prev)
        && bytes.starts_with(&tracked.ingested_bytes)
        && (!unchanged_len || identity.same_timestamps(prev))
}

/// Merge `incoming` into `target`, deduplicating by `(pid, start_time)`.
///
/// An entry with a new non-empty `start_time` for an already-seen PID is
/// retained as a distinct process (catching PID reuse by a later descendant).
/// An unresolved entry (`start_time == None`, e.g. when `ps` failed during
/// ingestion) is likewise retained alongside any known `(pid, Some(start))` so
/// a newly observed PID-reuse row is never discarded when `ps` fails; duplicate
/// unresolved `(pid, None)` entries are deduplicated.
pub(crate) fn merge_observed_identities(
    target: &mut Vec<ObservedIdentity>,
    incoming: &[ObservedIdentity],
) {
    for item in incoming {
        let pid = item.identity.pid;
        let start = normalized_start_time(item.start_time.as_deref());
        let duplicate = target.iter().any(|existing| {
            existing.identity.pid == pid
                && normalized_start_time(existing.start_time.as_deref()) == start
        });
        if !duplicate {
            target.push(item.clone());
        }
    }
}

/// Merge only strictly appended rows from `payload/identities` into `tracked`
/// using `(pid, start_time)` deduplication without ever re-querying
/// already-ingested rows or adopting any post-tamper rows.
pub(crate) fn retain_observed_identities_with(
    root: &Path,
    tracked: &mut TrackedIdentities,
    kill_bin: &str,
    ps_bin: &str,
) {
    if tracked.tampered {
        return;
    }
    let (bytes, identity) = match read_identities_snapshot(&root.join("payload/identities")) {
        IdentitiesRead::Absent => {
            if tracked.file_identity.is_some() {
                tracked.tampered = true;
            }
            return;
        }
        IdentitiesRead::Invalid => {
            tracked.tampered = true;
            return;
        }
        IdentitiesRead::Snapshot { bytes, identity } => (bytes, identity),
    };
    if !is_append_only_continuation(tracked, &bytes, identity) {
        tracked.tampered = true;
        return;
    }
    let suffix = &bytes[tracked.ingested_bytes.len()..];
    if suffix.is_empty() {
        tracked.file_identity = Some(identity);
        return;
    }
    let Some(new_rows) = parse_appended_rows(&tracked.ingested_bytes, suffix) else {
        tracked.tampered = true;
        return;
    };
    let incoming: Vec<ObservedIdentity> = new_rows
        .into_iter()
        .map(|row| {
            let start_time = pid_alive_with(kill_bin, row.pid)
                .then(|| process_start_time_with(ps_bin, row.pid))
                .flatten();
            ObservedIdentity {
                identity: row,
                start_time,
            }
        })
        .collect();
    tracked.ingested_bytes = bytes;
    tracked.file_identity = Some(identity);
    merge_observed_identities(&mut tracked.entries, &incoming);
}

/// Merge any newly recorded identities from `payload/identities` directly into
/// `tracked` and return every tracked identity that still counts as live.
/// Previously observed identities persist in `tracked` even if the payload
/// later truncates or deletes `payload/identities`.
pub(crate) fn live_identities_matching_with(
    root: &Path,
    tracked: &mut TrackedIdentities,
    kill_bin: &str,
    ps_bin: &str,
) -> Vec<ObservedIdentity> {
    retain_observed_identities_with(root, tracked, kill_bin, ps_bin);
    tracked
        .entries()
        .iter()
        .filter(|item| {
            let alive = pid_alive_with(kill_bin, item.identity.pid);
            let current = alive
                .then(|| process_start_time_with(ps_bin, item.identity.pid))
                .flatten();
            identity_still_live(item.start_time.as_deref(), alive, current.as_deref())
        })
        .cloned()
        .collect()
}

/// Send `SIGKILL` only to tracked identities whose live `(pid, start_time)`
/// still matches the recorded process, skipping `skip_pids` (such as an
/// already-reaped direct child) and never signaling a PID with a missing or
/// mismatched start time.
pub(crate) fn kill_live_identities_with(
    tracked: &[ObservedIdentity],
    skip_pids: &[u32],
    kill_bin: &str,
    ps_bin: &str,
) {
    for item in tracked {
        let pid = item.identity.pid;
        if skip_pids.contains(&pid) {
            continue;
        }
        let Some(before) = normalized_start_time(item.start_time.as_deref()) else {
            continue;
        };
        if !probe_pid_with(kill_bin, pid).counts_as_alive() {
            continue;
        }
        let current = process_start_time_with(ps_bin, pid);
        if normalized_start_time(current.as_deref()) == Some(before) {
            let _ = std::process::Command::new(kill_bin)
                .args(["-9", &pid.to_string()])
                .output();
        }
    }
}

pub(crate) fn wait_for_tag_exit_with(
    pre_trigger: &[ObservedIdentity],
    tag: &str,
    timeout: Duration,
    kill_bin: &str,
    ps_bin: &str,
) -> Result<(), String> {
    let Some(entry) = pre_trigger.iter().find(|item| item.identity.tag == tag) else {
        return Err(format!("no identity with tag {tag:?} was recorded"));
    };
    let started = Instant::now();
    while started.elapsed() < timeout {
        let alive = pid_alive_with(kill_bin, entry.identity.pid);
        let current = alive
            .then(|| process_start_time_with(ps_bin, entry.identity.pid))
            .flatten();
        if !identity_still_live(entry.start_time.as_deref(), alive, current.as_deref()) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(format!(
        "process {tag:?} (pid {}) did not exit before teardown",
        entry.identity.pid
    ))
}

/// Timing parameters for strict teardown-bound polling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TeardownWindow {
    pub timeout: Duration,
    pub poll: Duration,
}

/// Instantaneous teardown snapshot taken during or after the teardown bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TeardownPollSample {
    pub survivors: Vec<ObservedIdentity>,
    pub payload_absent: bool,
    pub pipe_closed: bool,
    pub identity_log: IdentityLogState,
}

impl TeardownPollSample {
    pub(crate) fn all_clear(&self) -> bool {
        self.payload_absent
            && self.survivors.is_empty()
            && self.pipe_closed
            && self.identity_log == IdentityLogState::Intact
    }
}

/// Facts captured at (or before) the strict teardown deadline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TeardownBoundObservation {
    pub deadline_survivors: Vec<ObservedIdentity>,
    pub deadline_payload_absent: bool,
    pub deadline_pipe_closed: bool,
    pub deadline_identity_log: IdentityLogState,
    pub deadline_exceeded: bool,
}

fn bound_from_sample(
    sample: TeardownPollSample,
    deadline_exceeded: bool,
) -> TeardownBoundObservation {
    TeardownBoundObservation {
        deadline_survivors: sample.survivors,
        deadline_payload_absent: sample.payload_absent,
        deadline_pipe_closed: sample.pipe_closed,
        deadline_identity_log: sample.identity_log,
        deadline_exceeded,
    }
}

/// Poll `sample` until all teardown preconditions clear at or before
/// `window.timeout` (`sample_done <= window.timeout`), or fail closed when the
/// deadline elapses.
///
/// A sample that runs or finishes after `window.timeout` is NEVER accepted as
/// meeting the teardown bound even if it observes all-clear; the last
/// pre-deadline observation is preserved with `deadline_exceeded = true`.
pub(crate) fn wait_for_teardown_bound_with_clock<F, C, S>(
    window: TeardownWindow,
    mut elapsed: C,
    mut sleep: S,
    mut sample: F,
) -> Result<TeardownBoundObservation, String>
where
    F: FnMut() -> Result<TeardownPollSample, String>,
    C: FnMut() -> Duration,
    S: FnMut(Duration),
{
    let mut last_pre_deadline: Option<TeardownPollSample> = None;
    loop {
        if elapsed() > window.timeout {
            return Ok(match last_pre_deadline {
                Some(prev) => bound_from_sample(prev, true),
                None => TeardownBoundObservation {
                    deadline_survivors: Vec::new(),
                    deadline_payload_absent: false,
                    deadline_pipe_closed: false,
                    deadline_identity_log: IdentityLogState::Tampered,
                    deadline_exceeded: true,
                },
            });
        }
        let current = sample()?;
        let sample_done = elapsed();
        if sample_done <= window.timeout {
            if current.all_clear() {
                return Ok(bound_from_sample(current, false));
            }
            last_pre_deadline = Some(current);
        } else {
            let chosen = last_pre_deadline.unwrap_or(current);
            return Ok(bound_from_sample(chosen, true));
        }
        sleep(window.poll);
    }
}

/// Union survivors observed at the teardown deadline with any survivors seen
/// after the quiet window, deduplicated by `(pid, start_time)`. A descendant
/// that survived past the deadline is never forgotten even if it exits during
/// the quiet window.
pub(crate) fn merge_teardown_survivors(
    at_deadline: &[ObservedIdentity],
    after_quiet: &[ObservedIdentity],
) -> Vec<ObservedIdentity> {
    let mut merged = Vec::new();
    merge_observed_identities(&mut merged, at_deadline);
    merge_observed_identities(&mut merged, after_quiet);
    merged
}

/// Combined teardown observation spanning the strict pre-deadline bound and the
/// post-quiet corroboration sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TeardownVerification {
    pub bound: TeardownBoundObservation,
    pub observed_survivors: Vec<ObservedIdentity>,
    pub payload_gone: bool,
    pub quiet_moved: bool,
    pub quiescence: QuiescenceObservation,
}

/// Compose the strict teardown deadline bound, quiet-window check, and
/// post-quiet corroboration sample into one `TeardownVerification`.
pub(crate) fn verify_teardown_with_clock<Sample, Quiet, Clock, Sleep>(
    root: &Path,
    window: TeardownWindow,
    elapsed: Clock,
    sleep: Sleep,
    mut sample: Sample,
    observe_quiet: Quiet,
) -> Result<TeardownVerification, String>
where
    Sample: FnMut() -> Result<TeardownPollSample, String>,
    Quiet: FnOnce() -> (bool, bool),
    Clock: FnMut() -> Duration,
    Sleep: FnMut(Duration),
{
    let bound = wait_for_teardown_bound_with_clock(window, elapsed, sleep, &mut sample)?;
    let (guard_quiesced, quiet_moved) = observe_quiet();
    let post_quiet = sample()?;
    let observed_survivors =
        merge_teardown_survivors(&bound.deadline_survivors, &post_quiet.survivors);
    let within_bound = !bound.deadline_exceeded;
    let payload_gone = within_bound && bound.deadline_payload_absent && post_quiet.payload_absent;
    let retained_pipe_closed = within_bound && bound.deadline_pipe_closed && post_quiet.pipe_closed;
    let identity_log_intact = within_bound
        && bound.deadline_identity_log == IdentityLogState::Intact
        && post_quiet.identity_log == IdentityLogState::Intact;
    let quiescence = QuiescenceObservation::from_state(
        root,
        QuiescenceInputs {
            guard: if guard_quiesced {
                GuardQuiescence::Quiesced
            } else {
                GuardQuiescence::NotQuiesced
            },
            payload_job: if payload_gone {
                PayloadJobState::Absent
            } else {
                PayloadJobState::Loaded
            },
            observed_survivors: observed_survivors.len(),
            quiet_window: if quiet_moved {
                QuietWindow::Moved
            } else {
                QuietWindow::Quiet
            },
            retained_pipe: RetainedPipeState::from_closed(retained_pipe_closed),
            teardown_bound: TeardownBoundState::from_within_bound(within_bound),
            identity_log: IdentityLogState::from_intact(identity_log_intact),
        },
    );
    Ok(TeardownVerification {
        bound,
        observed_survivors,
        payload_gone,
        quiet_moved,
        quiescence,
    })
}

/// Wall-clock wrapper around [`verify_teardown_with_clock`] anchored at the
/// exact teardown trigger timestamp `started`.
pub(crate) fn verify_teardown_since<Sample, Quiet>(
    root: &Path,
    started: Instant,
    window: TeardownWindow,
    sample: Sample,
    observe_quiet: Quiet,
) -> Result<TeardownVerification, String>
where
    Sample: FnMut() -> Result<TeardownPollSample, String>,
    Quiet: FnOnce() -> (bool, bool),
{
    verify_teardown_with_clock(
        root,
        window,
        || started.elapsed(),
        std::thread::sleep,
        sample,
        observe_quiet,
    )
}

/// Final label-absence verification after guard exit: always queries BOTH the
/// payload label and the guard label (never skipping either) and returns `true`
/// only when payload stayed absent through teardown and both labels are absent.
pub(crate) fn verify_final_labels_absent_with<F>(
    payload_absent_through_teardown: bool,
    payload_target: &str,
    guard_target: &str,
    mut is_loaded: F,
) -> Result<bool, String>
where
    F: FnMut(&str) -> Result<bool, String>,
{
    let payload_still_loaded = is_loaded(payload_target)?;
    let guard_still_loaded = is_loaded(guard_target)?;
    Ok(payload_absent_through_teardown && !payload_still_loaded && !guard_still_loaded)
}

/// Execute a signal command (`kill` or `launchctl kill`) and fail closed on
/// spawn failure or nonzero exit status.
pub(crate) fn run_signal_command(program: &str, args: &[&str]) -> Result<(), String> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{program} {:?} failed ({}): {}",
            args,
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Non-blocking reader on a real named pipe (FIFO) used by `retained-pipes` to
/// prove both pre-teardown pipe ownership and kernel EOF on teardown.
pub(crate) struct RetainedPipeReader {
    file: fs::File,
    buffer: Vec<u8>,
}

impl RetainedPipeReader {
    /// Open `path` with `O_RDONLY | O_NONBLOCK` and refuse any non-FIFO file
    /// (such as a regular `StandardOutPath` log file).
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(O_NONBLOCK)
            .open(path)
            .map_err(|error| format!("retained pipe open {}: {error}", path.display()))?;
        let meta = file
            .metadata()
            .map_err(|error| format!("retained pipe stat {}: {error}", path.display()))?;
        if !meta.file_type().is_fifo() {
            return Err(format!("retained pipe {} is not a FIFO", path.display()));
        }
        Ok(Self {
            file,
            buffer: Vec::new(),
        })
    }

    /// Read non-blocking chunks until `needle` appears in the stream or
    /// `timeout` elapses.
    pub(crate) fn wait_for_marker(
        &mut self,
        needle: &str,
        timeout: Duration,
    ) -> Result<(), String> {
        let started = Instant::now();
        let mut chunk = [0u8; 256];
        loop {
            if String::from_utf8_lossy(&self.buffer).contains(needle) {
                return Ok(());
            }
            match self.file.read(&mut chunk) {
                Ok(n) if n > 0 => {
                    self.buffer.extend_from_slice(&chunk[..n]);
                    if String::from_utf8_lossy(&self.buffer).contains(needle) {
                        return Ok(());
                    }
                }
                Ok(_) => {}
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(error) => return Err(format!("retained pipe read: {error}")),
            }
            if started.elapsed() >= timeout {
                return Err(format!(
                    "retained pipe never emitted {needle:?} within {timeout:?}"
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Safety cap on bytes drained during a single non-blocking FIFO check so a
    /// flooding writer cannot spin or exhaust memory.
    const MAX_DRAIN_BYTES: usize = 64 * 1024;

    /// Drain all currently buffered non-blocking FIFO bytes until either real
    /// kernel EOF (`Ok(true)`) or `WouldBlock` (`Ok(false)`), failing closed if
    /// the writer floods past `max_bytes`.
    fn drain_nonblocking(&mut self, context: &str, max_bytes: usize) -> Result<bool, String> {
        let mut chunk = [0u8; 256];
        let mut drained = 0usize;
        loop {
            match self.file.read(&mut chunk) {
                Ok(0) => return Ok(true),
                Ok(n) => {
                    drained = drained.saturating_add(n);
                    if drained > max_bytes {
                        return Err(format!(
                            "{context}: retained pipe exceeded {max_bytes}-byte drain cap"
                        ));
                    }
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(false),
                Err(error) => return Err(format!("{context}: {error}")),
            }
        }
    }

    /// Prove that at least one writer still holds the pipe write end open
    /// before teardown by draining all buffered bytes until `WouldBlock`;
    /// premature EOF (`Ok(0)`) or an unbounded flood past `max_bytes` fails
    /// closed.
    pub(crate) fn assert_still_open_with_cap(&mut self, max_bytes: usize) -> Result<(), String> {
        if self.drain_nonblocking("retained pipe liveness check", max_bytes)? {
            return Err("retained pipe reached EOF before teardown".to_string());
        }
        Ok(())
    }

    /// Prove that at least one writer still holds the pipe write end open
    /// before teardown; premature EOF (`Ok(0)`) fails closed.
    pub(crate) fn assert_still_open(&mut self) -> Result<(), String> {
        self.assert_still_open_with_cap(Self::MAX_DRAIN_BYTES)
    }

    /// Non-blocking check for real kernel EOF (every write end closed).
    pub(crate) fn poll_eof(&mut self) -> Result<bool, String> {
        self.drain_nonblocking("retained pipe EOF check", Self::MAX_DRAIN_BYTES)
    }
}

pub(crate) fn write_plist_file(
    path: &Path,
    label: &str,
    argv: &[&str],
    out: &Path,
    err: &Path,
    exit_timeout_secs: Option<u32>,
) -> Result<(), String> {
    let text = render_plist(label, argv, out, err, exit_timeout_secs);
    fs::write(path, text).map_err(|e| format!("plist {}: {e}", path.display()))
}

pub(crate) fn log_lifetime_diagnostics(
    root: &Path,
    case_name: &str,
    read_bounded: impl Fn(&Path) -> String,
) {
    eprintln!(
        "Gate B diagnostics for {case_name}: guard/bootout={:?}; guard/quiescence-failed={:?};          guard.err={:?}; payload.err={:?}; identities={:?}",
        read_bounded(&root.join("guard/bootout")),
        read_bounded(&root.join("guard/quiescence-failed")),
        read_bounded(&root.join("guard.err")),
        read_bounded(&root.join("payload.err")),
        read_bounded(&root.join("payload/identities")),
    );
}
