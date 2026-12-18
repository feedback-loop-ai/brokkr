//! Bounded, per-launch cached `--version` probe for harness drivers (#1240;
//! decision 0149).
//!
//! Every launch-time `--version` probe goes through [`probe_version_with`] so:
//! - it uses the exact same command builder, resolved executable, working
//!   directory, staged environment, bound secrets, and credential removals as
//!   the session process;
//! - it enforces the active CPU budget and Linux CPU affinity mask fail-closed
//!   through [`run_with_cpu_budget`];
//! - it enforces a wall-clock deadline ([`VERSION_PROBE_DEADLINE`]) and stdout
//!   output cap ([`VERSION_PROBE_OUTPUT_CAP`]), closing stdout and killing and
//!   reaping the probe child via [`crate::adapters::stop_harness`] on any breach
//!   so a hung or runaway `--version` never hangs a launch;
//! - within one [`VersionCacheGuard`] scope, repeated probes for the same
//!   launch context reuse the single observed answer without spawning twice.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{ErrorKind, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use brokkr_protocol::process::MonoInstant;

use super::cpu::{budget_with_affinity, run_with_cpu_budget};
use super::{
    harness_command_clean, harness_command_in, set_nonblocking, HarnessCommandRefusal, Spawned,
    Unstarted,
};
use crate::adapters::{lost, stderr::CapturedStderr};
use crate::hands::cpu::{CpuBudget, CpuBudgetError};
use crate::secret;

/// Wall-clock bound for a launch-time `--version` probe (#1240 M2). Matches
/// `brokkr doctor`'s `VERSION_BOUND`; a probe still running past this bound is
/// killed, reaped, and treated as an unreadable version answer.
pub(crate) const VERSION_PROBE_DEADLINE: Duration = Duration::from_secs(5);

/// Compute the effective deadline for a bounded subcommand from `started`
/// (taken before spawn), capped at `local_limit` and clamped inside
/// `attempt_deadline` when the engine supplied an attempt budget.
pub(super) fn bounded_deadline(
    started: MonoInstant,
    local_limit: Duration,
    attempt_deadline: Option<MonoInstant>,
) -> MonoInstant {
    let local = started.saturating_add(local_limit);
    match attempt_deadline {
        Some(end) => local.min(end),
        None => local,
    }
}

/// Maximum stdout bytes kept from a launch-time `--version` probe (#1240 M2).
/// A probe writing past this cap is killed, reaped, and treated as unreadable.
pub(crate) const VERSION_PROBE_OUTPUT_CAP: usize = 8192;

/// Poll slice while waiting for non-blocking `--version` stdout readiness.
const PROBE_POLL_SLICE: Duration = Duration::from_millis(50);

/// Poll interval while waiting for a closed-stdout probe child to exit.
const PROBE_EXIT_POLL: Duration = Duration::from_millis(5);

/// Wall-clock deadline and stdout byte cap for one bounded `--version` probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VersionProbeLimits {
    pub(crate) deadline: Duration,
    pub(crate) output_cap: usize,
}

impl VersionProbeLimits {
    pub(crate) const DEFAULT: Self = Self {
        deadline: VERSION_PROBE_DEADLINE,
        output_cap: VERSION_PROBE_OUTPUT_CAP,
    };
}

/// Complete launch-context inputs for one bounded `--version` probe (decision
/// 0071 ruling 10).
pub(crate) struct VersionProbeCommand<'a> {
    pub(crate) command: &'a [String],
    pub(crate) workdir: &'a str,
    pub(crate) env: &'a [(&'a str, &'a str)],
    pub(crate) bindings: &'a [secret::BoundSecret],
}

/// Resolve a relative program path containing `/` against an absolute
/// `workdir` so Linux and macOS resolve relative overrides identically against
/// the seat's working directory rather than the driver's cwd (#1240 H1).
/// Working directory for planning-time `--version` probes (`qualify`,
/// `dsh_launch_with_gate`). Real launches always
/// pass an existing seat working directory and use it verbatim; pure planning
/// tests that supply a synthetic nonexistent workdir (e.g. `"/w"`) alongside
/// an absolute fixture binary fall back to `""` (`"."`), never for a relative
/// or `PATH`-looked-up executable (#1240 H1).
pub(crate) fn planning_probe_workdir<'a>(bin: &str, workdir: &'a str) -> &'a str {
    if !workdir.is_empty() && !Path::new(workdir).is_dir() && Path::new(bin).is_absolute() {
        ""
    } else {
        workdir
    }
}

pub(crate) fn resolve_program<'a>(program: &'a str, workdir: &str) -> Cow<'a, Path> {
    let path = Path::new(program);
    let base = Path::new(workdir);
    if base.is_absolute() && path.is_relative() && program.contains('/') {
        return Cow::Owned(base.join(path));
    }
    Cow::Borrowed(path)
}

type VersionCacheKey = (Vec<String>, String, Vec<(String, String)>, Vec<String>);
type VersionCache = BTreeMap<VersionCacheKey, Option<String>>;

thread_local! {
    /// Per-launch cache for [`observed_version_in`] (#1240). Active only while
    /// a [`VersionCacheGuard`] is held on this thread, so a launch that probes
    /// its harness binary both for a driver-specific check (resume
    /// qualification, `dsh` hands selection, `agy` root/rejoin) and for the
    /// shared major-version guard runs `--version` once, never twice.
    static VERSION_CACHE: RefCell<Option<VersionCache>> = const { RefCell::new(None) };
}

/// Scoped per-launch cache guard for [`observed_version_in`] (#1240). Restores
/// the prior thread-local slot on drop (including unwind).
pub(crate) struct VersionCacheGuard {
    prior: Option<VersionCache>,
}

impl VersionCacheGuard {
    pub(crate) fn enter() -> Self {
        let prior = VERSION_CACHE.with(|slot| slot.borrow_mut().replace(BTreeMap::new()));
        Self { prior }
    }
}

impl Drop for VersionCacheGuard {
    fn drop(&mut self) {
        VERSION_CACHE.with(|slot| *slot.borrow_mut() = self.prior.take());
    }
}

/// Ask a harness binary for its version through the exact session command
/// builder, CPU-budget/affinity door, wall-clock deadline, output cap, and
/// per-launch cache (#1240; decision 0149).
pub(crate) fn observed_version_in(
    command: &[String],
    workdir: &str,
    env: &[(&str, &str)],
    bindings: &[secret::BoundSecret],
) -> Option<String> {
    let key: VersionCacheKey = (
        command.to_vec(),
        workdir.to_string(),
        env.iter()
            .map(|&(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        bindings.iter().map(|b| b.name().to_string()).collect(),
    );
    let cached = VERSION_CACHE.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|map| map.get(&key).cloned())
    });
    if let Some(answer) = cached {
        return answer;
    }
    let answer = observed_version_with(
        VersionProbeCommand {
            command,
            workdir,
            env,
            bindings,
        },
        VersionProbeLimits::DEFAULT,
        CpuBudget::detect,
        budget_with_affinity,
    );
    VERSION_CACHE.with(|slot| {
        if let Some(map) = slot.borrow_mut().as_mut() {
            map.insert(key, answer.clone());
        }
    });
    answer
}

/// Outcome of reading a piped stdout stream within a wall-clock deadline and
/// byte cap.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BoundedStdout {
    Complete(Vec<u8>),
    TimedOut,
    ExceededCap,
    ReadError,
}

/// Why a spawned `--version` probe did not exit normally, leaving its
/// configuration diagnostics unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum VersionProbeHalt {
    #[error("deadline elapsed")]
    TimedOut,
    #[error("stdout exceeded 8192-byte cap")]
    StdoutCap,
    #[error("stdout read failed")]
    StdoutRead,
    #[error("terminated by signal {0}")]
    Signalled(i32),
}

/// Outcome of probing a clean-environment harness binary (`--version`), keeping
/// a probe that never spawned (decision 0149 ruling 4) separate from a spawned
/// probe that was halted, terminated by a signal, or whose stderr capture
/// failed to start (configuration diagnostics are then unknown and must refuse
/// before any turn spawns).
#[derive(Debug)]
pub(crate) enum CleanVersionProbe {
    NotSpawned,
    Spawned {
        version: Option<String>,
        stderr: CapturedStderr,
    },
    Halted(VersionProbeHalt),
    StderrCaptureFailed(std::io::Error),
}

impl CleanVersionProbe {
    pub(crate) fn version(self) -> Option<String> {
        match self {
            Self::Spawned { version, .. } => version,
            Self::NotSpawned | Self::Halted(_) | Self::StderrCaptureFailed(_) => None,
        }
    }
}

/// Probe a launch whose environment is built from scratch, through the same
/// command builder as its session. The caller shares the observed answer and
/// inspects the captured stderr for configuration diagnostics.
pub(crate) fn observed_version_clean(
    command: &[String],
    workdir: &Path,
    env: &BTreeMap<String, OsString>,
    bindings: &[secret::BoundSecret],
    attempt_deadline: Option<MonoInstant>,
) -> CleanVersionProbe {
    observed_version_clean_with(
        command,
        workdir,
        env,
        bindings,
        VersionProbeLimits::DEFAULT,
        attempt_deadline,
        super::spawn_stderr_thread,
    )
}

/// Probe a clean-environment binary with explicit CPU-hint policy and an
/// optional inherited descriptor (used by Muse so the login lock stays held
/// across `--version`).
pub(crate) fn observed_version_isolated(
    command: &[String],
    workdir: &Path,
    env: &BTreeMap<String, OsString>,
    bindings: &[secret::BoundSecret],
    hints: super::Hints,
    inherit: Option<BorrowedFd<'_>>,
) -> Option<String> {
    probe_version_with(
        || {
            let mut builder = harness_command_clean(command, workdir, env, bindings)?;
            super::attach_inherit(&mut builder, inherit);
            Ok(builder)
        },
        VersionProbeLimits::DEFAULT,
        |builder| {
            run_with_cpu_budget(
                builder,
                hints,
                CpuBudget::detect,
                budget_with_affinity,
                crate::process::spawned::spawn,
            )
            .ok()
        },
    )
}

pub(crate) type CleanVersionProbeFn = fn(
    &[String],
    &Path,
    &BTreeMap<String, OsString>,
    &[secret::BoundSecret],
    Option<MonoInstant>,
) -> CleanVersionProbe;

pub(crate) type SpawnStderrFn = fn(super::Worker) -> super::WorkerThread;

pub(crate) fn observed_version_clean_with(
    command: &[String],
    workdir: &Path,
    env: &BTreeMap<String, OsString>,
    bindings: &[secret::BoundSecret],
    limits: VersionProbeLimits,
    attempt_deadline: Option<MonoInstant>,
    spawn_stderr: SpawnStderrFn,
) -> CleanVersionProbe {
    lost::observing(|| {
        let started = MonoInstant::now();
        let deadline = bounded_deadline(started, limits.deadline, attempt_deadline);
        if started >= deadline {
            return CleanVersionProbe::Halted(VersionProbeHalt::TimedOut);
        }
        let Ok(builder) = harness_command_clean(command, workdir, env, bindings) else {
            return CleanVersionProbe::NotSpawned;
        };
        let (mut child, stderr) = match super::spawn_draining_builder(
            builder,
            Stdio::null(),
            Stdio::piped(),
            spawn_stderr,
            super::Hints::Apply,
        ) {
            Ok(pair) => pair,
            Err(Unstarted::Stderr(err)) => return CleanVersionProbe::StderrCaptureFailed(err),
            Err(_) => return CleanVersionProbe::NotSpawned,
        };
        match collect_bounded_version_until(&mut child, deadline, limits.output_cap) {
            Ok(version) => {
                let captured = stderr.take_until(deadline);
                CleanVersionProbe::Spawned {
                    version,
                    stderr: captured,
                }
            }
            Err(reason) => {
                let _ = stderr.take(true);
                CleanVersionProbe::Halted(reason)
            }
        }
    })
}

#[cfg(test)]
pub(crate) fn observed_version_bounded(
    target: VersionProbeCommand<'_>,
    limits: VersionProbeLimits,
) -> Option<String> {
    observed_version_with(target, limits, CpuBudget::detect, budget_with_affinity)
}

/// Closure seam for [`observed_version_in`] accepting explicit probe limits,
/// CPU-budget detection, and affinity hooks so fail-closed and bound tests
/// need not mutate process-global `BROKKR_MAX_CPUS` or wait 5 seconds.
pub(crate) fn observed_version_with(
    target: VersionProbeCommand<'_>,
    limits: VersionProbeLimits,
    detect: impl FnOnce(Option<usize>) -> Result<CpuBudget, CpuBudgetError>,
    with_affinity: impl FnOnce(
        &CpuBudget,
        &mut dyn FnMut() -> std::io::Result<Spawned>,
    ) -> Result<std::io::Result<Spawned>, CpuBudgetError>,
) -> Option<String> {
    probe_version_with(
        || harness_command_in(target.command, target.workdir, target.env, target.bindings),
        limits,
        |builder| {
            run_with_cpu_budget(
                builder,
                super::Hints::Apply,
                detect,
                with_affinity,
                crate::process::spawned::spawn,
            )
            .ok()
        },
    )
}

fn probe_version_with(
    build: impl FnOnce() -> Result<Command, HarnessCommandRefusal>,
    limits: VersionProbeLimits,
    run: impl FnOnce(Command) -> Option<Spawned>,
) -> Option<String> {
    lost::observing(|| {
        let mut builder = build().ok()?;
        // Stay in the caller's process group, matching `spawn_harness` and
        // `budgeted_output`: an engine-side `process::attempts` tracker treats
        // any direct child outside the engine's process group as an adopted
        // orphan/stray and reaps its zombie out from under `child.try_wait()`.
        // On breach, `collect_bounded_version` drops stdout and kills and reaps
        // the direct child via `stop_harness` without waiting for descendants
        // (which, in a real driver, remain inside the driver's own tree).
        builder
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = run(builder)?;
        collect_bounded_version(&mut child, limits)
    })
}

fn collect_bounded_version(child: &mut Spawned, limits: VersionProbeLimits) -> Option<String> {
    let deadline = MonoInstant::now().saturating_add(limits.deadline);
    collect_bounded_version_until(child, deadline, limits.output_cap)
        .ok()
        .flatten()
}

fn child_signal(child: &mut Spawned) -> Option<i32> {
    child.try_wait().ok().flatten().and_then(|s| s.signal())
}

fn collect_bounded_version_until(
    child: &mut Spawned,
    deadline: MonoInstant,
    output_cap: usize,
) -> Result<Option<String>, VersionProbeHalt> {
    let mut stdout = child.stdout.take().expect("piped");
    let wait_readable = pipe_waiter(&mut stdout);
    let read = read_probe_stdout_with(
        &mut stdout,
        wait_readable,
        || child_signal(child),
        deadline,
        output_cap,
    );
    drop(stdout);
    match read {
        Ok(outcome) => finish_bounded_version(child, outcome, deadline),
        Err(signal) => halt_version_probe(child, VersionProbeHalt::Signalled(signal)),
    }
}

pub(super) fn finish_bounded_version(
    child: &mut Spawned,
    read: BoundedStdout,
    deadline: MonoInstant,
) -> Result<Option<String>, VersionProbeHalt> {
    let bytes = match read {
        BoundedStdout::Complete(bytes) => bytes,
        BoundedStdout::TimedOut => return halt_version_probe(child, VersionProbeHalt::TimedOut),
        BoundedStdout::ExceededCap => {
            return halt_version_probe(child, VersionProbeHalt::StdoutCap)
        }
        BoundedStdout::ReadError => return halt_version_probe(child, VersionProbeHalt::StdoutRead),
    };
    let Some(status) = wait_bounded_exit_with(|| child.try_wait(), deadline) else {
        return halt_version_probe(child, VersionProbeHalt::TimedOut);
    };
    if let Some(signal) = status.signal() {
        return Err(VersionProbeHalt::Signalled(signal));
    }
    if !status.success() {
        return Ok(None);
    }
    Ok(crate::adapters::parse_observed_version(&bytes))
}

fn halt_version_probe(
    child: &mut Spawned,
    reason: VersionProbeHalt,
) -> Result<Option<String>, VersionProbeHalt> {
    let _ = crate::adapters::stop_harness(child);
    Err(reason)
}

fn pipe_waiter(stdout: &mut std::process::ChildStdout) -> impl FnMut(Duration) -> bool {
    set_nonblocking(stdout.as_fd());
    let fd = stdout.as_raw_fd();
    move |slice: Duration| {
        let ms = slice.as_millis().min(50) as i32;
        poll_stdout_readable(fd, ms)
    }
}

pub(crate) fn read_bounded_pipe(
    stdout: &mut std::process::ChildStdout,
    deadline: MonoInstant,
    output_cap: usize,
) -> BoundedStdout {
    let wait_readable = pipe_waiter(stdout);
    read_bounded_stdout_with(stdout, wait_readable, deadline, output_cap)
}

fn poll_stdout_readable(fd: i32, timeout_ms: i32) -> bool {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `pfd` is a valid single-element pollfd for the duration of `poll`.
    unsafe { libc::poll(&mut pfd, 1, timeout_ms) > 0 }
}

fn read_stdout_step(
    reader: &mut impl Read,
    buf: &mut Vec<u8>,
    output_cap: usize,
    remaining: Duration,
    wait_readable: &mut dyn FnMut(Duration) -> bool,
) -> Option<BoundedStdout> {
    let mut chunk = [0u8; 1024];
    match reader.read(&mut chunk) {
        Ok(0) => Some(BoundedStdout::Complete(std::mem::take(buf))),
        Ok(n) => {
            if buf.len() + n > output_cap {
                return Some(BoundedStdout::ExceededCap);
            }
            buf.extend_from_slice(&chunk[..n]);
            None
        }
        Err(err) if err.kind() == ErrorKind::WouldBlock => {
            let _ = wait_readable(remaining.min(PROBE_POLL_SLICE));
            None
        }
        Err(err) if err.kind() == ErrorKind::Interrupted => None,
        Err(_) => Some(BoundedStdout::ReadError),
    }
}

/// Shared bounded stdout read loop for both `--version` probes (which poll
/// `check_stop` for child signal death) and `session export` (which passes
/// `|| None::<Infallible>`). Both enforce the exact same `CLOCK_MONOTONIC`
/// deadline expiry rule (`now() >= deadline` -> `BoundedStdout::TimedOut`).
fn read_stdout_until_on<S>(
    reader: &mut impl Read,
    mut wait_readable: impl FnMut(Duration) -> bool,
    mut check_stop: impl FnMut() -> Option<S>,
    now: impl Fn() -> MonoInstant,
    deadline: MonoInstant,
    output_cap: usize,
) -> Result<BoundedStdout, S> {
    let mut buf = Vec::new();
    loop {
        if let Some(stop) = check_stop() {
            return Err(stop);
        }
        let remaining = deadline.saturating_duration_since(now());
        if remaining.is_zero() {
            return Ok(BoundedStdout::TimedOut);
        }
        if let Some(done) =
            read_stdout_step(reader, &mut buf, output_cap, remaining, &mut wait_readable)
        {
            return Ok(done);
        }
    }
}

pub(crate) fn read_bounded_stdout_on(
    reader: &mut impl Read,
    wait_readable: impl FnMut(Duration) -> bool,
    now: impl Fn() -> MonoInstant,
    deadline: MonoInstant,
    output_cap: usize,
) -> BoundedStdout {
    let Ok(outcome) = read_stdout_until_on(
        reader,
        wait_readable,
        || None::<std::convert::Infallible>,
        now,
        deadline,
        output_cap,
    );
    outcome
}

pub(super) fn read_bounded_stdout_with(
    reader: &mut impl Read,
    wait_readable: impl FnMut(Duration) -> bool,
    deadline: MonoInstant,
    output_cap: usize,
) -> BoundedStdout {
    read_bounded_stdout_on(
        reader,
        wait_readable,
        MonoInstant::now,
        deadline,
        output_cap,
    )
}

pub(super) fn read_probe_stdout_on(
    reader: &mut impl Read,
    wait_readable: impl FnMut(Duration) -> bool,
    check_signal: impl FnMut() -> Option<i32>,
    now: impl Fn() -> MonoInstant,
    deadline: MonoInstant,
    output_cap: usize,
) -> Result<BoundedStdout, i32> {
    read_stdout_until_on(
        reader,
        wait_readable,
        check_signal,
        now,
        deadline,
        output_cap,
    )
}

pub(super) fn read_probe_stdout_with(
    reader: &mut impl Read,
    wait_readable: impl FnMut(Duration) -> bool,
    check_signal: impl FnMut() -> Option<i32>,
    deadline: MonoInstant,
    output_cap: usize,
) -> Result<BoundedStdout, i32> {
    read_probe_stdout_on(
        reader,
        wait_readable,
        check_signal,
        MonoInstant::now,
        deadline,
        output_cap,
    )
}

pub(crate) fn wait_bounded_exit_with(
    mut try_wait: impl FnMut() -> std::io::Result<Option<ExitStatus>>,
    deadline: MonoInstant,
) -> Option<ExitStatus> {
    loop {
        match try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {
                let remaining = deadline.saturating_duration_since(MonoInstant::now());
                if remaining.is_zero() {
                    return None;
                }
                std::thread::sleep(remaining.min(PROBE_EXIT_POLL));
            }
            Err(_) => return None,
        }
    }
}
