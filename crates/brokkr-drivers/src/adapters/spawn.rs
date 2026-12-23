//! The one door every harness spawns through. It lives here so
//! `adapters.rs` stays inside its measured ceiling.

use std::io::{PipeWriter, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex};

use rustix::process::{kill_process, waitid, Pid, Signal, WaitId, WaitIdOptions};
use thiserror::Error;

mod cpu;
#[cfg(test)]
mod cpu_tests;
#[cfg(test)]
mod inherit_tests;
mod version;
#[cfg(test)]
mod version_tests;

use cpu::{budget_with_affinity, run_with_cpu_budget};
pub(crate) use cpu::{budgeted_output, budgeted_succeeds, Hints};
pub(crate) use version::{
    observed_version_clean, observed_version_in, observed_version_isolated, planning_probe_workdir,
    read_bounded_pipe, resolve_program, wait_bounded_exit_with, BoundedStdout, CleanVersionProbe,
    CleanVersionProbeFn, VersionCacheGuard, VersionProbeHalt,
};
#[cfg(test)]
pub(crate) use version::{
    observed_version_clean_with, observed_version_with, read_bounded_stdout_on,
    VersionProbeCommand, VersionProbeLimits,
};

pub(crate) use super::stderr::StderrCapture;
pub(crate) use super::stderr::WaitReady;
#[cfg(test)]
pub(crate) use super::stderr::{
    capture_fd_with, capture_reader, capture_reader_ready, capture_settled_probe,
    wait_ready_for_test, StderrEnd,
};
use super::stderr::{
    set_nonblocking, spawn_stderr_thread, start_cancelable_worker, try_drain_stderr_with,
    wait_ready,
};
use super::stream_turn::Unconcluded;
use super::{harness_command, lost, HarnessCommandRefusal};
use crate::hands::cpu::{CpuBudget, CpuBudgetError};
pub(crate) use crate::process::spawned::Spawned;
use crate::secret;

/// How long a concluded or aborted harness's prompt writer is given to finish
/// after the direct child exits before its cancel pipe wakes `poll` so the
/// writer closes stdin and joins cleanly. A descendant that inherited stdin
/// can keep the pipe open past the direct child's death; cancelling and
/// joining removes both the hang and detached worker threads (decision 0133
/// ruling 4).
const PROMPT_SETTLE: std::time::Duration = std::time::Duration::from_millis(100);

/// Every harness spawns here: the shared [`harness_command`], the child's
/// stdio, and the one spawn fact every route reports. It spawns through
/// `process::spawned`, so the driver's reaper leaves it to this handle
/// (#1133).
pub(super) fn spawn_harness(
    command: &[String],
    workdir: &str,
    stdin: Stdio,
    stdout: Stdio,
    env: &[(&str, &str)],
    bindings: &[secret::BoundSecret],
) -> Result<Spawned, String> {
    let builder = harness_command(command, workdir, env, bindings)?;
    Ok(spawned(builder, stdin, stdout, Hints::Apply)?)
}

/// Spawn a harness and start draining its stderr on a fallible, cancellable
/// worker thread, killing and reaping the child if stderr capture startup fails.
pub(super) fn spawn_draining(
    command: &[String],
    workdir: &str,
    stdin: Stdio,
    stdout: Stdio,
    env: &[(&str, &str)],
    bindings: &[secret::BoundSecret],
) -> Result<(Spawned, StderrCapture), String> {
    let builder = harness_command(command, workdir, env, bindings)?;
    Ok(spawn_draining_builder(
        builder,
        stdin,
        stdout,
        spawn_stderr_thread,
        Hints::Apply,
    )?)
}

/// Why a harness did not start: its command could not be built, it could
/// not be spawned, its stderr reader could not start, or its prompt could
/// not be written, each cause carried and printed in typed form (decision
/// 0071 ruling 8).
#[derive(Debug, Error)]
pub(crate) enum Unstarted {
    #[error(transparent)]
    Command(#[from] HarnessCommandRefusal),
    #[error("could not apply CPU budget: {0}")]
    CpuBudget(#[from] CpuBudgetError),
    #[error("could not invoke the agent CLI: {0}")]
    Spawn(std::io::Error),
    #[error("could not capture agent CLI stderr: {0}")]
    Stderr(std::io::Error),
    #[error("could not write the prompt: {0}")]
    Prompt(std::io::Error),
}

/// [`Unstarted`] at the text boundary every driver but agy's reads.
impl From<Unstarted> for String {
    fn from(unstarted: Unstarted) -> String {
        unstarted.to_string()
    }
}

/// Why concluding a [`FedChild`] failed: either waiting on the child failed
/// ([`Unconcluded`]) or delivering its prompt failed ([`Unstarted::Prompt`]),
/// each cause carried in its existing typed error (decision 0071 ruling 8).
#[derive(Debug, Error)]
pub(crate) enum ConcludeError {
    #[error(transparent)]
    Unconcluded(#[from] Unconcluded),
    #[error(transparent)]
    Unstarted(#[from] Unstarted),
}

impl From<ConcludeError> for String {
    fn from(error: ConcludeError) -> String {
        error.to_string()
    }
}

/// What a stdin-fed model harness's live stdout fold observed before
/// concluding [`FedChild`]. Every stdin-fed model harness (`claude`/
/// `lanetally`, `codex`, `qoder`, `agy`) reports its fold through this single
/// vocabulary so none drifts from the shared prompt-`BrokenPipe` absorb rule
/// (decision 0071 rulings 2 and 5; decision 0133 ruling 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FoldDisposition {
    /// The driver stopped the harness early (probe answer, refusal stop, or
    /// unsettled rejoin).
    Stopped,
    /// Stdout reached EOF after observing a typed refusal or concluded
    /// work/result row.
    ObservedOutcome,
    /// Stdout reached EOF with neither a typed refusal nor any work/result row.
    Empty,
}

impl FoldDisposition {
    pub(crate) const fn of(stopped: bool, observed_outcome: bool) -> Self {
        if stopped {
            Self::Stopped
        } else if observed_outcome {
            Self::ObservedOutcome
        } else {
            Self::Empty
        }
    }

    const fn is_stopped(self) -> bool {
        matches!(self, Self::Stopped)
    }

    const fn absorbs_epipe(self) -> bool {
        matches!(self, Self::Stopped | Self::ObservedOutcome)
    }
}

/// `builder` given its stdio and spawned: [`spawn_harness`]'s own end.
fn spawned(
    mut builder: Command,
    stdin: Stdio,
    stdout: Stdio,
    hints: Hints,
) -> Result<Spawned, Unstarted> {
    builder.stdin(stdin).stdout(stdout).stderr(Stdio::piped());
    let child = run_with_cpu_budget(
        builder,
        hints,
        CpuBudget::detect,
        budget_with_affinity,
        crate::process::spawned::spawn,
    )?;
    lost::spawned();
    Ok(child)
}

fn spawn_draining_builder(
    builder: Command,
    stdin: Stdio,
    stdout: Stdio,
    spawn_stderr: impl FnOnce(
        Box<dyn FnOnce() + Send + 'static>,
    ) -> std::io::Result<std::thread::JoinHandle<()>>,
    hints: Hints,
) -> Result<(Spawned, StderrCapture), Unstarted> {
    let mut child = spawned(builder, stdin, stdout, hints)?;
    // Start draining stderr BEFORE feeding stdin so a large prompt plus a
    // chatty wrapper cannot fill both pipes and deadlock.
    match try_drain_stderr_with(&mut child, spawn_stderr) {
        Ok(stderr) => Ok((child, stderr)),
        Err(err) => {
            let _ = super::stop_harness(&mut child);
            Err(Unstarted::Stderr(err))
        }
    }
}

/// Spawn a harness with its stderr already draining on its own thread and
/// `prompt` written to its stdin concurrently on a dedicated thread, closing
/// stdin on completion or error. Every stdin-fed model harness shares this
/// prologue so none can differ from another in how it feeds a child.
pub(super) fn spawn_fed(
    command: &[String],
    prompt: &str,
    workdir: &str,
    bindings: &[secret::BoundSecret],
) -> Result<FedChild, String> {
    Ok(spawn_fed_in(command, prompt, (workdir, &[]), bindings)?)
}

/// Build a harness command through [`harness_command`] (applying bindings and
/// [`super::mcp::unbind`]), then set `env` last so engine-owned variables
/// (such as agy's `HOME`, `PWD`, and update switch) cannot be replaced by
/// bindings or removals (#1200 J1, #1227).
pub(super) fn harness_command_in(
    command: &[String],
    workdir: &str,
    env: &[(&str, &str)],
    bindings: &[secret::BoundSecret],
) -> Result<Command, HarnessCommandRefusal> {
    let mut builder = harness_command(command, workdir, &[], bindings)?;
    builder.envs(env.iter().copied());
    Ok(builder)
}

/// Guarded kill handle shared between [`FedChild`] and its [`PromptFeed`] so a
/// fatal (non-`BrokenPipe`) prompt-write error kills the unreaped child and
/// unblocks a live stdout fold or post-EOF wait immediately. Disarmed before
/// reaping (and on [`FedChild`]'s `Drop` during unwind) so no signal can ever
/// target a recycled PID.
#[derive(Clone)]
pub(crate) struct ChildKillGate {
    pid: Arc<Mutex<Option<Pid>>>,
}

impl ChildKillGate {
    fn new(pid: Pid) -> Self {
        Self {
            pid: Arc::new(Mutex::new(Some(pid))),
        }
    }

    fn kill(&self) {
        let guard = self.pid.lock().expect("child kill gate");
        if let Some(pid) = *guard {
            let _ = kill_process(pid, Signal::KILL);
        }
    }

    fn disarm(&self) {
        *self.pid.lock().expect("child kill gate") = None;
    }

    #[cfg(test)]
    pub(crate) fn is_armed(&self) -> bool {
        self.pid.lock().expect("child kill gate").is_some()
    }

    #[cfg(test)]
    pub(crate) fn disarm_for_test(&self) {
        self.disarm();
    }

    #[cfg(test)]
    pub(crate) fn kill_for_test(&self) {
        self.kill();
    }
}

fn child_pid(child: &Spawned) -> Pid {
    let raw = i32::try_from(child.id()).expect("spawned child pid fits in i32");
    Pid::from_raw(raw).expect("spawned child pid is positive")
}

struct PromptBuffer {
    result: Mutex<Option<std::io::Result<()>>>,
    done: Condvar,
}

fn new_prompt_buffer() -> Arc<PromptBuffer> {
    Arc::new(PromptBuffer {
        result: Mutex::new(None),
        done: Condvar::new(),
    })
}

/// How a background [`PromptFeed`] writer ended when settled and joined.
enum PromptOutcome {
    /// The writer thread finished its write (or encountered an I/O error) and
    /// was joined cleanly.
    Done(std::io::Result<()>),
    /// The writer thread was cancelled after [`PROMPT_SETTLE`] elapsed while a
    /// descendant held stdin open, closed stdin, and was joined cleanly.
    Incomplete,
}

/// Background stdin writer feeding a child's prompt concurrently with live
/// stdout folding and stderr draining, closing stdin as soon as the write
/// completes, fails, or is cancelled.
struct PromptFeed {
    buffer: Arc<PromptBuffer>,
    cancel: Option<PipeWriter>,
    handle: std::thread::JoinHandle<()>,
}

fn spawn_prompt_thread(
    job: Box<dyn FnOnce() + Send + 'static>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("brokkr-prompt".into())
        .spawn(job)
}

/// Write `prompt` to `writer`, checking `ready()` before each chunk so a
/// non-blocking pipe writer can be cancelled cleanly once the direct child has
/// exited while surfacing any non-`EINTR` poll error as a fatal `io::Error`.
/// Returns `None` when cancelled, or `Some(io::Result<()>)` on completion,
/// poll error, or write error.
pub(crate) fn write_prompt_ready(
    mut writer: impl Write,
    prompt: &[u8],
    mut ready: impl FnMut() -> WaitReady,
) -> Option<std::io::Result<()>> {
    let mut written = 0;
    while written < prompt.len() {
        match ready() {
            WaitReady::Ready => {}
            WaitReady::Cancelled => return None,
            WaitReady::Error(err) => return Some(Err(err)),
        }
        match writer.write(&prompt[written..]) {
            Ok(0) => {
                return Some(Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "failed to write whole prompt",
                )));
            }
            Ok(n) => written += n,
            Err(err)
                if err.kind() == std::io::ErrorKind::Interrupted
                    || err.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(err) => return Some(Err(err)),
        }
    }
    Some(Ok(()))
}

fn run_prompt_worker(
    writer: impl Write,
    prompt: Vec<u8>,
    ready: impl FnMut() -> WaitReady,
    buffer: &PromptBuffer,
    kill_gate: &ChildKillGate,
) {
    let outcome = write_prompt_ready(writer, &prompt, ready);
    if let Some(result) = outcome {
        let fatal = matches!(
            &result,
            Err(err) if err.kind() != std::io::ErrorKind::BrokenPipe
        );
        let mut guard = buffer.result.lock().expect("prompt buffer");
        *guard = Some(result);
        drop(guard);
        buffer.done.notify_all();
        if fatal {
            kill_gate.kill();
        }
    }
}

impl PromptFeed {
    /// Spawn a dedicated thread that writes `prompt` to a non-blocking pipe
    /// descriptor `writer`, drops `writer` (closing stdin) on completion,
    /// error, or cancellation, and triggers `kill_gate` on any non-`BrokenPipe`
    /// write error or non-`EINTR` `poll` error.
    fn start_fd_with<W: Write + AsFd + AsRawFd + Send + 'static>(
        writer: W,
        prompt: Vec<u8>,
        kill_gate: ChildKillGate,
        spawn_thread: impl FnOnce(
            Box<dyn FnOnce() + Send + 'static>,
        ) -> std::io::Result<std::thread::JoinHandle<()>>,
    ) -> std::io::Result<Self> {
        set_nonblocking(writer.as_fd());
        let fd = writer.as_raw_fd();
        let buffer = new_prompt_buffer();
        let worker_buf = Arc::clone(&buffer);
        let (cancel, handle) = start_cancelable_worker(spawn_thread, |cancel_r| {
            Box::new(move || {
                let cancel_fd = cancel_r.as_raw_fd();
                run_prompt_worker(
                    writer,
                    prompt,
                    || wait_ready(fd, libc::POLLOUT, cancel_fd),
                    &worker_buf,
                    &kill_gate,
                );
            })
        })?;
        Ok(Self {
            buffer,
            cancel: Some(cancel),
            handle,
        })
    }

    #[cfg(test)]
    fn start_custom(
        writer: impl Write + Send + 'static,
        prompt: Vec<u8>,
        ready: impl FnMut() -> WaitReady + Send + 'static,
        kill_gate: ChildKillGate,
    ) -> Self {
        let buffer = new_prompt_buffer();
        let worker_buf = Arc::clone(&buffer);
        let handle = spawn_prompt_thread(Box::new(move || {
            run_prompt_worker(writer, prompt, ready, &worker_buf, &kill_gate);
        }))
        .expect("custom prompt writer thread");
        Self {
            buffer,
            cancel: None,
            handle,
        }
    }

    /// Wait up to [`PROMPT_SETTLE`] for the writer thread to finish on its own,
    /// then close the cancel pipe so `poll` wakes immediately if a descendant
    /// still holds stdin open, and join the writer thread unconditionally.
    fn settle(self) -> PromptOutcome {
        let guard = self.buffer.result.lock().expect("prompt buffer");
        let (guard, _) = self
            .buffer
            .done
            .wait_timeout_while(guard, PROMPT_SETTLE, |res| res.is_none())
            .expect("prompt buffer");
        drop(guard);
        drop(self.cancel);
        let _ = self.handle.join();
        match self.buffer.result.lock().expect("prompt buffer").take() {
            Some(result) => PromptOutcome::Done(result),
            None => PromptOutcome::Incomplete,
        }
    }
}

fn finish_prompt(
    outcome: PromptOutcome,
    disposition: FoldDisposition,
    status: ExitStatus,
    stderr: StderrCapture,
) -> Result<(ExitStatus, StderrCapture), ConcludeError> {
    let absorb_epipe =
        disposition.absorbs_epipe() || lost::exited_non_zero(lost::exit_code(status));
    match outcome {
        PromptOutcome::Done(Ok(())) => Ok((status, stderr)),
        PromptOutcome::Incomplete if absorb_epipe => Ok((status, stderr)),
        PromptOutcome::Incomplete => {
            let _ = stderr.take(true);
            Err(ConcludeError::Unstarted(Unstarted::Prompt(
                std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "prompt writer cancelled after child exited",
                ),
            )))
        }
        PromptOutcome::Done(Err(err))
            if absorb_epipe && err.kind() == std::io::ErrorKind::BrokenPipe =>
        {
            Ok((status, stderr))
        }
        PromptOutcome::Done(Err(err)) => {
            let _ = stderr.take(true);
            Err(ConcludeError::Unstarted(Unstarted::Prompt(err)))
        }
    }
}

/// Wait for `wait_once` to observe the child exit unreaped while keeping
/// `kill_gate` armed across `EINTR`, disarm `kill_gate` unconditionally before
/// reaping (even when `waitid(WNOWAIT)` fails with a non-`EINTR` error or
/// returns `Ok(false)`), and then run `reap` so no signal can ever target a
/// reaped or recycled PID.
fn wait_then_reap_with<T>(
    kill_gate: &ChildKillGate,
    wait_once: &mut dyn FnMut() -> rustix::io::Result<bool>,
    reap: impl FnOnce() -> T,
) -> T {
    while matches!(wait_once(), Err(rustix::io::Errno::INTR)) {}
    kill_gate.disarm();
    reap()
}

struct LiveFedChild {
    child: Spawned,
    stderr: StderrCapture,
    prompt: Option<PromptFeed>,
    kill_gate: ChildKillGate,
    pid: Pid,
}

impl LiveFedChild {
    fn abort(mut self) {
        self.kill_gate.disarm();
        let _ = super::stop_harness(&mut self.child);
        let _ = self.prompt.map(PromptFeed::settle);
        let _ = self.stderr.take(true);
    }

    fn conclude(
        mut self,
        disposition: FoldDisposition,
    ) -> Result<(ExitStatus, StderrCapture), ConcludeError> {
        let wait_result = if disposition.is_stopped() {
            self.kill_gate.disarm();
            super::stop_harness(&mut self.child)
        } else {
            // Keep `kill_gate` armed while the child is alive and unreaped so a
            // fatal prompt error arriving after stdout EOF kills it immediately;
            // loop `waitid(WNOWAIT)` on `EINTR`, then disarm unconditionally
            // BEFORE `child.wait()` so a reaped/recycled PID is never targeted
            // even if `waitid` fails with a non-`EINTR` error.
            wait_then_reap_with(
                &self.kill_gate,
                &mut || {
                    waitid(
                        WaitId::Pid(self.pid),
                        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
                    )
                    .map(|status| status.is_some())
                },
                || self.child.wait(),
            )
        };
        let status = match wait_result {
            Ok(status) => status,
            Err(err) => {
                let _ = self.prompt.map(PromptFeed::settle);
                let _ = self.stderr.take(true);
                return Err(ConcludeError::Unconcluded(Unconcluded(err)));
            }
        };
        let prompt_outcome = self
            .prompt
            .map_or(PromptOutcome::Done(Ok(())), PromptFeed::settle);
        finish_prompt(prompt_outcome, disposition, status, self.stderr)
    }
}

/// A spawned harness whose stderr is draining and whose prompt is fed
/// concurrently on cancellable background threads, armed with a
/// [`ChildKillGate`] so a fatal prompt error unblocks live stdout folding or a
/// post-EOF wait immediately. Dropping an unconcluded [`FedChild`] aborts it
/// cleanly (disarming the kill gate, killing and reaping the child, and
/// cancelling and joining both background threads).
pub(crate) struct FedChild {
    live: Option<LiveFedChild>,
}

impl Drop for FedChild {
    fn drop(&mut self) {
        if let Some(live) = self.live.take() {
            live.abort();
        }
    }
}

impl FedChild {
    fn new(
        child: Spawned,
        stderr: StderrCapture,
        prompt: Option<PromptFeed>,
        kill_gate: ChildKillGate,
        pid: Pid,
    ) -> Self {
        Self {
            live: Some(LiveFedChild {
                child,
                stderr,
                prompt,
                kill_gate,
                pid,
            }),
        }
    }

    #[cfg(test)]
    fn live(&self) -> &LiveFedChild {
        self.live.as_ref().expect("live fed child")
    }

    fn live_mut(&mut self) -> &mut LiveFedChild {
        self.live.as_mut().expect("live fed child")
    }

    /// Take the child's piped stdout handle for live folding.
    pub(crate) fn take_stdout(&mut self) -> std::process::ChildStdout {
        self.live_mut().child.stdout.take().expect("piped")
    }

    #[cfg(test)]
    pub(crate) fn child(&self) -> &Spawned {
        &self.live().child
    }

    #[cfg(test)]
    pub(crate) fn kill_gate(&self) -> ChildKillGate {
        self.live().kill_gate.clone()
    }

    /// Disarm the kill gate, kill and reap the child, and cancel/join both
    /// background threads so no post-spawn error path leaves a live child or
    /// detached worker thread.
    pub(crate) fn abort(self) {
        drop(self);
    }

    /// Conclude the child according to `disposition`, settle and join the
    /// prompt writer, and return `(status, stderr)`.
    ///
    /// On wait failure, cancels and joins both background threads before
    /// returning [`ConcludeError::Unconcluded`]. On prompt `BrokenPipe` (or
    /// post-exit descendant cancellation), absorbs the error only when
    /// `disposition` is [`FoldDisposition::Stopped`] or
    /// [`FoldDisposition::ObservedOutcome`], or when the child exited with its
    /// own non-zero code; on any other prompt error (or unabsorbed
    /// `BrokenPipe`/cancellation), settles and joins stderr and returns
    /// [`ConcludeError::Unstarted`].
    pub(crate) fn conclude(
        mut self,
        disposition: FoldDisposition,
    ) -> Result<(ExitStatus, StderrCapture), ConcludeError> {
        self.live
            .take()
            .expect("live fed child")
            .conclude(disposition)
    }
}

type Worker = Box<dyn FnOnce() + Send + 'static>;
type WorkerThread = std::io::Result<std::thread::JoinHandle<()>>;

pub(crate) fn spawn_fed_with(
    command: &[String],
    prompt: &str,
    (workdir, env): (&str, &[(&str, &str)]),
    bindings: &[secret::BoundSecret],
    spawn_stderr: impl FnOnce(Worker) -> WorkerThread,
    spawn_prompt: impl FnOnce(Worker) -> WorkerThread,
) -> Result<FedChild, Unstarted> {
    let builder = harness_command_in(command, workdir, env, bindings)?;
    feed_builder(builder, prompt, spawn_stderr, spawn_prompt, Hints::Apply)
}

/// Inputs for spawning a child in a scratch-built environment (decision 0071 ruling 10).
pub(crate) struct CleanCommand<'a> {
    pub(crate) command: &'a [String],
    pub(crate) workdir: &'a std::path::Path,
    pub(crate) env: &'a std::collections::BTreeMap<String, std::ffi::OsString>,
    pub(crate) bindings: &'a [secret::BoundSecret],
}

/// Spawn a child with an engine-built environment and piped stdout/stderr,
/// closing stdin immediately and draining stderr on a background thread.
pub(crate) fn spawn_draining_clean(
    target: CleanCommand<'_>,
) -> Result<(Spawned, StderrCapture), Unstarted> {
    let builder =
        harness_command_clean(target.command, target.workdir, target.env, target.bindings)?;
    spawn_draining_builder(
        builder,
        Stdio::null(),
        Stdio::piped(),
        spawn_stderr_thread,
        Hints::Apply,
    )
}

/// Feed a child with an engine-built environment through the registered spawn path.
/// When `inherit` is given, its `FD_CLOEXEC` flag is cleared for that child alone.
pub(crate) fn spawn_fed_clean(
    command: &[String],
    prompt: &str,
    workdir: &std::path::Path,
    env: &std::collections::BTreeMap<String, std::ffi::OsString>,
    bindings: &[secret::BoundSecret],
    hints: Hints,
    inherit: Option<std::os::fd::BorrowedFd<'_>>,
) -> Result<FedChild, Unstarted> {
    let mut builder = harness_command_clean(command, workdir, env, bindings)?;
    attach_inherit(&mut builder, inherit);
    feed_builder(
        builder,
        prompt,
        spawn_stderr_thread,
        spawn_prompt_thread,
        hints,
    )
}

/// Clear `FD_CLOEXEC` on `inherit` for the child built from `builder` alone,
/// keeping the descriptor live across its spawn.
fn attach_inherit(builder: &mut Command, inherit: Option<std::os::fd::BorrowedFd<'_>>) {
    if let Some(fd) = inherit {
        let raw = fd.as_raw_fd();
        // SAFETY: `inherit_fd` runs between fork and exec and invokes only
        // async-signal-safe `fcntl(F_SETFD, 0)` on `raw`, kept live across spawn.
        unsafe { std::os::unix::process::CommandExt::pre_exec(builder, inherit_fd(raw)) };
    }
}

fn inherit_fd(
    raw: std::os::fd::RawFd,
) -> impl FnMut() -> std::io::Result<()> + Send + Sync + 'static {
    move || {
        // SAFETY: `fcntl(F_SETFD, 0)` is async-signal-safe and validates `raw`
        // in the kernel without constructing a `BorrowedFd`.
        if unsafe { libc::fcntl(raw, libc::F_SETFD, 0) } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Run a file-fed harness in a scratch-built environment with the seat's
/// declared bound secrets and stdin at /dev/null.
pub(crate) fn spawn_null_clean(target: CleanCommand<'_>) -> Result<FedChild, Unstarted> {
    let (child, stderr) = spawn_draining_clean(target)?;
    let pid = child_pid(&child);
    Ok(FedChild::new(
        child,
        stderr,
        None,
        ChildKillGate::new(pid),
        pid,
    ))
}

/// A declared secret binding refused because its name would displace an
/// engine-owned isolation or harness configuration variable (decision 0012
/// layer 3; decision 0071 ruling 5).
#[derive(Debug, thiserror::Error)]
#[error("{harness} cannot bind the configuration variable {name}")]
pub(crate) struct BindingConflict {
    harness: &'static str,
    name: String,
}

/// Measured harness credential and configuration variable names a clean spawn
/// must never accept from a seat declaration: each would displace the
/// harness's linked login or provider configuration (decision 0012 layer 3;
/// decision 0071 ruling 5). Muse Code 1.4.28 measured `META_API_KEY` (which
/// wins over the linked login), `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and
/// `OTEL_EXPORTER_OTLP_ENDPOINT`; Grok Build 1.0.106 measured `XAI_API_KEY`;
/// Mistral Vibe 3.2.7 measured `MISTRAL_API_KEY` beside its staged OIDC tokens.
const DISPLACING_CONFIG_NAMES: [&str; 6] = [
    "META_API_KEY",
    "XAI_API_KEY",
    "MISTRAL_API_KEY",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "OTEL_EXPORTER_OTLP_ENDPOINT",
];

/// Measured provider credential prefixes with the same force: Muse Code
/// 1.4.28's record names `ANTHROPIC_*`, `OPENAI_*` and `OPENROUTER_*` keys and
/// base URLs.
const DISPLACING_CONFIG_PREFIXES: [&str; 3] = ["ANTHROPIC_", "OPENAI_", "OPENROUTER_"];

/// Whether declaring `name` would displace a harness credential or
/// configuration variable measured in its record.
fn displaces_config(name: &str) -> bool {
    DISPLACING_CONFIG_NAMES.contains(&name)
        || DISPLACING_CONFIG_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// Refuse a declared binding that would displace an engine-owned isolation or
/// harness configuration variable: an `XDG_*` base directory, a name under one
/// of the harness's configuration `prefixes`, a measured credential or
/// configuration variable the harness reads beside its linked login, or a key
/// already staged in the clean `env` other than `key` (the driver's own
/// declared auth name). Every harness whose spawn environment is engine-built
/// calls this from `pre_spawn_check` before its probe and turn.
pub(crate) fn refuse_config_bindings(
    harness: &'static str,
    bindings: &[secret::BoundSecret],
    env: &std::collections::BTreeMap<String, std::ffi::OsString>,
    prefixes: &[&str],
    key: Option<&str>,
) -> Result<(), BindingConflict> {
    refuse_config_names(
        harness,
        bindings.iter().map(secret::BoundSecret::name),
        env,
        prefixes,
        key,
    )
}

/// [`refuse_config_bindings`] over declared binding names, so a driver's own
/// mask-only staged secrets never conflict with its fixed configuration.
pub(crate) fn refuse_config_names<'a>(
    harness: &'static str,
    names: impl IntoIterator<Item = &'a str>,
    env: &std::collections::BTreeMap<String, std::ffi::OsString>,
    prefixes: &[&str],
    key: Option<&str>,
) -> Result<(), BindingConflict> {
    for name in names {
        if refuses_config_name(name, env, prefixes, key) {
            return Err(BindingConflict {
                harness,
                name: name.to_owned(),
            });
        }
    }
    Ok(())
}

/// Refuse a seat's own declared bindings beside the clean environment, using
/// the driver's own mask set before staged or observed secrets join it.
pub(crate) fn refuse_declared_bindings(
    harness: &'static str,
    secrets: &crate::drivers::secret_mask::AttemptSecrets,
    env: &std::collections::BTreeMap<String, std::ffi::OsString>,
    prefixes: &[&str],
) -> Result<(), BindingConflict> {
    let names = secrets.declared_names();
    refuse_config_names(
        harness,
        names.iter().map(String::as_str),
        env,
        prefixes,
        None,
    )
}

fn refuses_config_name(
    name: &str,
    env: &std::collections::BTreeMap<String, std::ffi::OsString>,
    prefixes: &[&str],
    key: Option<&str>,
) -> bool {
    name.starts_with("XDG_")
        || prefixes.iter().any(|prefix| name.starts_with(*prefix))
        || (Some(name) != key && displaces_config(name))
        || (env.contains_key(name) && Some(name) != key)
}

fn harness_command_clean(
    command: &[String],
    workdir: &std::path::Path,
    env: &std::collections::BTreeMap<String, std::ffi::OsString>,
    bindings: &[secret::BoundSecret],
) -> Result<Command, HarnessCommandRefusal> {
    let (program, args) = command.split_first().ok_or(HarnessCommandRefusal::Empty)?;
    let mut builder = Command::new(program);
    builder
        .args(args)
        .current_dir(workdir)
        .env_clear()
        .envs(env);
    secret::bind_environment(&mut builder, bindings)?;
    super::mcp::unbind(&mut builder);
    Ok(builder)
}

fn feed_builder(
    builder: Command,
    prompt: &str,
    spawn_stderr: impl FnOnce(Worker) -> WorkerThread,
    spawn_prompt: impl FnOnce(Worker) -> WorkerThread,
    hints: Hints,
) -> Result<FedChild, Unstarted> {
    let piped = Stdio::piped;
    let (mut child, stderr) =
        spawn_draining_builder(builder, piped(), piped(), spawn_stderr, hints)?;
    let pid = child_pid(&child);
    let kill_gate = ChildKillGate::new(pid);
    let stdin = child.stdin.take().expect("piped");
    let prompt = match PromptFeed::start_fd_with(
        stdin,
        prompt.as_bytes().to_vec(),
        kill_gate.clone(),
        spawn_prompt,
    ) {
        Ok(feed) => feed,
        Err(err) => {
            kill_gate.disarm();
            let _ = super::stop_harness(&mut child);
            let _ = stderr.take(true);
            return Err(Unstarted::Prompt(err));
        }
    };
    Ok(FedChild::new(child, stderr, Some(prompt), kill_gate, pid))
}

/// [`spawn_fed`] with `env` set for the child alone, beside its `workdir`:
/// the agy driver's engine HOME (#1200). It is set last, after the seat's
/// bindings and the attempt's removals, so no binding can replace it (J1);
/// with no `env`, as every other driver spawns, the child is the same.
pub(crate) fn spawn_fed_in(
    command: &[String],
    prompt: &str,
    (workdir, env): (&str, &[(&str, &str)]),
    bindings: &[secret::BoundSecret],
) -> Result<FedChild, Unstarted> {
    spawn_fed_with(
        command,
        prompt,
        (workdir, env),
        bindings,
        spawn_stderr_thread,
        spawn_prompt_thread,
    )
}

#[cfg(test)]
pub(crate) use spawn_fed_with as spawn_fed_with_spawners;

#[cfg(test)]
pub(crate) fn spawn_fed_custom(
    command: &[String],
    workdir: &str,
    stderr_override: Option<StderrCapture>,
    writer: impl Write + Send + 'static,
    prompt: Vec<u8>,
) -> FedChild {
    spawn_fed_custom_ready(command, workdir, stderr_override, writer, prompt, || {
        WaitReady::Ready
    })
}

#[cfg(test)]
pub(crate) fn spawn_fed_custom_ready(
    command: &[String],
    workdir: &str,
    stderr_override: Option<StderrCapture>,
    writer: impl Write + Send + 'static,
    prompt: Vec<u8>,
    ready: impl FnMut() -> WaitReady + Send + 'static,
) -> FedChild {
    let builder = harness_command_in(command, workdir, &[], &[]).unwrap();
    let mut child = spawned(builder, Stdio::piped(), Stdio::piped(), Hints::Apply).unwrap();
    drop(child.stdin.take());
    let stderr = match stderr_override {
        Some(custom) => {
            drop(child.stderr.take());
            custom
        }
        None => try_drain_stderr_with(&mut child, spawn_stderr_thread).unwrap(),
    };
    let pid = child_pid(&child);
    let kill_gate = ChildKillGate::new(pid);
    let prompt = PromptFeed::start_custom(writer, prompt, ready, kill_gate.clone());
    FedChild {
        live: Some(LiveFedChild {
            child,
            stderr,
            prompt: Some(prompt),
            kill_gate,
            pid,
        }),
    }
}

#[cfg(test)]
pub(crate) fn settle_prompt_fd_for_test<W: Write + AsFd + AsRawFd + Send + 'static>(
    writer: W,
    prompt: Vec<u8>,
) -> bool {
    let gate = ChildKillGate {
        pid: Arc::new(Mutex::new(None)),
    };
    let feed = PromptFeed::start_fd_with(writer, prompt, gate, spawn_prompt_thread).unwrap();
    matches!(feed.settle(), PromptOutcome::Incomplete)
}

#[cfg(test)]
pub(crate) fn wait_then_reap_for_test<T>(
    kill_gate: &ChildKillGate,
    mut wait_once: impl FnMut() -> rustix::io::Result<bool>,
    reap: impl FnOnce() -> T,
) -> T {
    wait_then_reap_with(kill_gate, &mut wait_once, reap)
}

#[cfg(test)]
pub(crate) fn armed_kill_gate_for_test() -> ChildKillGate {
    ChildKillGate::new(Pid::from_raw(1).expect("pid 1"))
}
