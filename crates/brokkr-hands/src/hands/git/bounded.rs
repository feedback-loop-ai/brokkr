//! One Git child under one deadline and one answer bound. Every engine read
//! of a repository a seat may have written runs here, because any file Git
//! opens there can be a FIFO that nothing ever writes. The child's whole
//! process tree is ended and proved settled before a byte of its answer is
//! handed on, and a child that gave no answer says why ([`Unanswered`]).

use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{ChildStderr, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use brokkr_protocol::process::{Launched, Unsettled};

use super::ask::{ExitStatusKind, Unanswered};

const GIT_QUESTION_DEADLINE: Duration = Duration::from_secs(120);
const GIT_ANSWER_BOUND: usize = 64 * 1024 * 1024;
const DRAIN: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(2);

#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub(super) deadline: Duration,
    pub(super) answer_bound: usize,
}

impl Limits {
    pub(super) const PRODUCTION: Self = Self {
        deadline: GIT_QUESTION_DEADLINE,
        answer_bound: GIT_ANSWER_BOUND,
    };

    /// The deadline production paths use, with a scoped test-support
    /// override for tests that exercise a blocking answer without waiting
    /// the production 120 seconds. The guard restores the previous value
    /// on unwind.
    pub(super) fn production() -> Self {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(deadline) = TEST_QUESTION_DEADLINE.with(|slot| slot.get()) {
            return Self {
                deadline,
                ..Self::PRODUCTION
            };
        }
        Self::PRODUCTION
    }
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_QUESTION_DEADLINE: std::cell::Cell<Option<Duration>> =
        const { std::cell::Cell::new(None) };
    static TEST_DEADLINES_MET: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A guard restoring the previous test deadline on drop, including panic.
#[cfg(any(test, feature = "test-support"))]
struct QuestionDeadlineGuard {
    previous: Option<Duration>,
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for QuestionDeadlineGuard {
    fn drop(&mut self) {
        TEST_QUESTION_DEADLINE.with(|slot| slot.set(self.previous));
    }
}

/// Run `body` with the Git question deadline set to `deadline` for this
/// thread, restoring the prior override on return or unwind.
#[cfg(any(test, feature = "test-support"))]
pub fn with_question_deadline<T>(deadline: Duration, body: impl FnOnce() -> T) -> T {
    let previous = TEST_QUESTION_DEADLINE.with(|slot| slot.replace(Some(deadline)));
    let _guard = QuestionDeadlineGuard { previous };
    body()
}

/// [`with_question_deadline`], with how many of this thread's questions in
/// `body` ran out their deadline: a site that asks on past an unanswered
/// question waits more than once.
#[cfg(any(test, feature = "test-support"))]
pub fn counting_question_deadlines<T>(deadline: Duration, body: impl FnOnce() -> T) -> (T, usize) {
    let before = TEST_DEADLINES_MET.with(|met| met.get());
    let answer = with_question_deadline(deadline, body);
    (answer, TEST_DEADLINES_MET.with(|met| met.get()) - before)
}

/// A settled child: its status, its whole answer, and what was read of its
/// stderr.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Ended<E> {
    pub(super) status: ExitStatus,
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: E,
}

pub(super) fn read_answer(pipe: impl Read, bound: usize) -> Result<Vec<u8>, Unanswered> {
    let mut bytes = Vec::new();
    pipe.take(bound as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| Unanswered::ReadFailed(error.kind()))?;
    if bytes.len() > bound {
        return Err(Unanswered::OverBound);
    }
    Ok(bytes)
}

/// The first line of `pipe`, the rest read and dropped.
pub(super) fn diagnostic(mut pipe: impl Read) -> Result<Option<String>, Unanswered> {
    diagnostic_dyn(&mut pipe)
}

fn diagnostic_dyn(pipe: &mut dyn Read) -> Result<Option<String>, Unanswered> {
    let mut pipe = BufReader::new(pipe);
    let mut line = Vec::new();
    pipe.read_until(b'\n', &mut line)
        .and_then(|_| io::copy(&mut pipe, &mut io::sink()))
        .map_err(|error| Unanswered::ReadFailed(error.kind()))?;
    Ok((!line.is_empty())
        .then(|| String::from_utf8_lossy(line.strip_suffix(b"\n").unwrap_or(&line)).into_owned()))
}

/// Send failures immediately so a writer still running after a broken
/// read or an overrun cannot keep the question alive until its deadline.
struct Drain<T> {
    answer: Receiver<Result<T, Unanswered>>,
    outstanding: Unsettled,
}

impl<T: Send + 'static> Drain<T> {
    fn start(
        outstanding: Unsettled,
        stop: mpsc::Sender<()>,
        read: impl FnOnce() -> Result<T, Unanswered> + Send + 'static,
    ) -> Self {
        Self::start_with(std::thread::Builder::new(), outstanding, stop, read)
    }

    fn start_with(
        thread: std::thread::Builder,
        outstanding: Unsettled,
        stop: mpsc::Sender<()>,
        read: impl FnOnce() -> Result<T, Unanswered> + Send + 'static,
    ) -> Self {
        let (sender, answer) = mpsc::channel();
        let notify = stop.clone();
        let writer = sender.clone();
        if let Err(error) = thread.spawn(move || {
            let result = read();
            if result.is_err() {
                let _ = notify.send(());
            }
            let _ = writer.send(result);
        }) {
            let _ = stop.send(());
            let _ = sender.send(Err(Unanswered::ReadFailed(error.kind())));
        }
        Self {
            answer,
            outstanding,
        }
    }

    fn finish(self, until: Instant) -> Result<Result<T, Unanswered>, Unanswered> {
        let timeout = until.saturating_duration_since(Instant::now());
        match self.answer.recv_timeout(timeout) {
            Ok(result) => Ok(result),
            Err(_) => Err(Unanswered::Unsettled(self.outstanding)),
        }
    }
}

/// Write `bytes` to a child's stdin beside the reads of its answer, never
/// before them: Git may fill its answer's pipe while it still reads a batch.
/// Where the host refuses `thread`, the pipe closes unwritten and says so.
fn feed(
    thread: std::thread::Builder,
    mut pipe: impl Write + Send + 'static,
    bytes: Vec<u8>,
) -> Receiver<io::Result<()>> {
    let (sender, fed) = mpsc::channel();
    let writer = sender.clone();
    if let Err(refused) = thread.spawn(move || writer.send(pipe.write_all(&bytes))) {
        let _ = sender.send(Err(refused));
    }
    fed
}

/// Whether a settled child took its whole input. An answer to part of a
/// batch is no answer to the batch.
fn taken(fed: &Receiver<io::Result<()>>, until: Instant) -> Result<(), Unanswered> {
    let written = fed.recv_timeout(until.saturating_duration_since(Instant::now()));
    let written = written.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
    written.map_err(|error| Unanswered::InputRefused(error.kind()))
}

/// Run `command` through `spawn` under `limits`, `input` on its stdin where
/// there is one and `read_stderr` reading what it says beside its answer.
pub(super) fn run<E: Send + 'static>(
    command: &mut Command,
    limits: Limits,
    input: Option<Vec<u8>>,
    read_stderr: impl FnOnce(ChildStderr) -> Result<E, Unanswered> + Send + 'static,
    spawn: impl FnOnce(&mut Command) -> io::Result<Launched>,
) -> Result<Ended<E>, Unanswered> {
    command
        .stdin(input.as_ref().map_or_else(Stdio::null, |_| Stdio::piped()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let mut launched = spawn(command).map_err(|error| Unanswered::NotStarted(error.kind()))?;
    let stdin = launched.child.stdin.take();
    let stdout = launched.child.stdout.take().expect("piped stdout");
    let stderr = launched.child.stderr.take().expect("piped stderr");
    let (stop, failed) = mpsc::channel();
    let out = Drain::start(Unsettled::Stdout, stop.clone(), move || {
        read_answer(stdout, limits.answer_bound)
    });
    let err = Drain::start(Unsettled::Stderr, stop, move || read_stderr(stderr));
    let fed = stdin
        .zip(input)
        .map(|(pipe, bytes)| feed(std::thread::Builder::new(), pipe, bytes));
    let deadline = loop {
        if failed.try_recv().is_ok() || launched.exited() {
            break false;
        }
        if started.elapsed() >= limits.deadline {
            break true;
        }
        std::thread::sleep(POLL);
    };
    let status = launched.end();
    let until = Instant::now() + DRAIN;
    let stdout = out.finish(until);
    let stderr = err.finish(until);
    let status = status.map_err(Unanswered::Unsettled)?;
    let (stdout, stderr) = (stdout?, stderr?);
    if deadline {
        #[cfg(any(test, feature = "test-support"))]
        TEST_DEADLINES_MET.with(|met| met.set(met.get() + 1));
        return Err(Unanswered::Deadline);
    }
    let ended = Ended {
        status,
        stdout: stdout?,
        stderr: stderr?,
    };
    match fed {
        // Git's own complaint is the better news of a batch it refused.
        Some(fed) if status.success() => taken(&fed, until).map(|()| ended),
        _ => Ok(ended),
    }
}

/// [`Command::output`] for one engine read of a repository, under the
/// deadline, the answer bound and the settlement of a Git question. An exit
/// code is an answer; a child killed, stalled or never started gave none.
pub fn bounded_output(command: &mut Command) -> Result<Output, Unanswered> {
    asked(command, None, Limits::production())
}

/// [`bounded_output`] whose answer is held to `answer_bound` bytes, never
/// more than a Git question's own.
pub fn bounded_output_within(
    command: &mut Command,
    answer_bound: usize,
) -> Result<Output, Unanswered> {
    let mut limits = Limits::production();
    limits.answer_bound = limits.answer_bound.min(answer_bound);
    asked(command, None, limits)
}

/// [`bounded_output`] with `input` on the child's stdin.
pub fn bounded_output_with_input(
    command: &mut Command,
    input: &[u8],
) -> Result<Output, Unanswered> {
    asked(command, Some(input.to_vec()), Limits::production())
}

fn asked(
    command: &mut Command,
    input: Option<Vec<u8>>,
    limits: Limits,
) -> Result<Output, Unanswered> {
    let stderr = |pipe| read_answer(pipe, GIT_ANSWER_BOUND);
    let ended = run(command, limits, input, stderr, Launched::question)?;
    match ExitStatusKind::from(ended.status) {
        ExitStatusKind::Code(_) => Ok(Output {
            status: ended.status,
            stdout: ended.stdout,
            stderr: ended.stderr,
        }),
        signal @ ExitStatusKind::Signal(_) => Err(Unanswered::Failed(signal)),
    }
}

/// The process tracker reads one table for the whole test process; a suite
/// whose tests all arm concurrently lets one test's question edge another
/// attempt's end. Questions stay one at a time in tests.
#[cfg(test)]
pub(super) fn question_lock() -> std::sync::MutexGuard<'static, ()> {
    static QUESTION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    QUESTION_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
#[path = "tests/bounded.rs"]
mod tests;
