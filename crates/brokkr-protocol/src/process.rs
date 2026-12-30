//! Subprocess transport for `forge-driver/v1`: spawn and handshake with the driver,
//! offer the prior session if it can rejoin, send `start`, and drive to a terminal outcome.
//! A protocol violation in the handshake, before `start`, degrades to
//! `Failed` (the executor never began, so a retry is a new attempt).
//! Every end after `start` with no result read degrades to
//! `Indeterminate`: a protocol violation, a silent exit and a deadline
//! expiry, which kills the driver. A kill proves the process tree gone,
//! never what the attempt did, so it earns no retry (decision 0006's
//! 2026-10-11 addendum, ruling 1). A driver past the transport's limits (`limits`,
//! #433) degrades to `Indeterminate`, and a line the stdout reader
//! refused outranks every ending but the driver's result and a refused
//! checkpoint: a protocol violation read before it, a write to stdin
//! that failed, the deadline and the driver's exit (decision 0079
//! ruling 3). It is read once stdout is closed, so the refusal of
//! anything the driver wrote before its tree ended is never missed.
//!
//! The attempt is the driver's whole process tree (#403, `tree`). A report waits for proof
//! that the tree is gone so retries cannot overlap. An unproven end carries unresolved
//! `Cleanup` beside the outcome and parks.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;
use thiserror::Error;

use crate::adapter_data::{AdapterKind, DriverDispatch};
#[cfg(test)]
use crate::ResultStatus;
use crate::{
    AttemptOutcome, AttemptReport, Body, Cleanup, DriverMessage, EngineMessage, Message,
    PreSessionRefusal, Probe, PROTO,
};
mod attempts;
mod before;
mod deadline;
mod env;
mod evidence;
mod launched;
mod limits;
#[cfg(target_os = "linux")]
mod mark;
mod outcome;
mod own_engine;
mod queue;
#[cfg(target_os = "linux")]
pub mod reaper;
mod refusal;
pub mod spawned;
mod table;
mod tree;
pub mod usage;

use attempts::{Attempt, Unspawned};
use deadline::{Arm, Deadline, ForkDeadlineError};
pub use deadline::{By, MonoInstant};
pub use env::SpawnEnv;
pub use evidence::{DriverStderr, Evidence};
pub use launched::Launched;
use limits::{Exceeded, Frame, Limits, Retained, STDOUT_LINES};
use outcome::{out_of_turn, reached, refuse_foreign, unread, write_message};
#[cfg(all(target_os = "linux", feature = "test-support"))]
pub(crate) use {attempts::detach, table::child_states, table::snapshots};
// A test seam, hidden from documentation and outside the supported
// surface: the probe's tests and the runtime engine's play a test whose
// launches must see no other test's orphan through this one helper.
#[doc(hidden)]
pub use own_engine::{in_its_own_engine, in_its_own_engine_relaying_stderr};
use spawned::Spawned;
pub use tree::Unsettled;
use tree::{Bounds, Host};

/// Has this process confirmed that no descendant lives?
///
/// On Linux, a child subreaper adopts every orphan of its tree, so an empty
/// held-child registry and a clean `/proc` walk of its own subtree with no
/// descendants prove the tree is settled. Off Linux (macOS) or outside a
/// subreaper, orphans reparent away unseen, so this returns `false`.
pub fn tree_settled() -> bool {
    #[cfg(target_os = "linux")]
    {
        reaper::tree_settled()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// The end of a process that answers its own stop signals and asks Git
/// questions: every question still running is ended with its tree, as the
/// engine's stop ends its attempts, no other starts, and then `last` runs
/// and gives the exit status. One not proven over is said on stderr, and
/// exits with the engine's status for that, once `last` ran.
pub fn stop_and_exit(last: impl FnOnce() -> i32) -> ! {
    attempts::stop_and_exit(Host::REAL, last)
}

#[derive(Debug, Error)]
pub enum SpawnError {
    #[error("driver command is empty")]
    EmptyCommand,
    #[error("failed to spawn driver {command}: {source}")]
    Spawn {
        command: String,
        source: std::io::Error,
    },
    /// #403: the process table could not be read before the spawn, so the
    /// attempt's tree could not be told from what ran before it.
    #[error("refused to spawn driver {command}: {source}")]
    Unwatched { command: String, source: Unsettled },
    /// An absolute deadline ([`DriverProcess::spawn_by`]) the fork found
    /// already past, under the registry's lock as the last step before the
    /// spawn: nothing was spawned (fix round 0106b1r9, E1).
    #[error("refused to spawn driver {command}: its deadline passed before the fork")]
    Late { command: String },
    /// A timeout length that puts the watchdog deadline past what the host's
    /// monotonic clock can represent: refused before any child is forked.
    #[error(
        "refused to spawn driver {command}: its {seconds}s timeout puts its deadline past what \
         this host's clock can represent"
    )]
    DeadlineOverflow { command: String, seconds: u64 },
}

/// One read of the driver's stdout, as its reader thread hands it over.
enum Stdout {
    Line(String),
    Failed(std::io::Error),
    /// A line past the frame limit (`limits`), whose refusal the reader
    /// has already put in its `Refused` slot.
    Exceeded,
    Eof,
}

/// The frame limit's refusal, as the stdout reader read it. It is held
/// beside the channel, not on it, so that an attempt which stopped
/// reading, a deadline's give-up or a failed write among them, still
/// ends on it (#433).
type Refused = Arc<OnceLock<Exceeded>>;

/// The outcome an attempt's end reached, and whether a line the stdout
/// reader refused outranks it (decision 0079 ruling 3).
enum Standing {
    /// The driver's result, or a checkpoint past a limit: what the
    /// driver sent after either is not protocol.
    Final(AttemptOutcome),
    /// Every other end, which a refused line outranks: a success with no
    /// payload among them, which carried no result.
    Yielding(AttemptOutcome),
}

/// How the attempt loop ended: a protocol violation in the handshake,
/// which fails the attempt; one after `start`, which leaves it
/// indeterminate (decision 0006's 2026-10-11 addendum, ruling 1); the
/// driver gone; the outcome its result reached; or a limit it exceeded,
/// which leaves the attempt indeterminate (#433).
enum Ended {
    Failed(String),
    Unread(String),
    Lost,
    Reached(Standing),
    Exceeded(Exceeded),
}

/// What the attempt loop has kept of the driver's account.
#[derive(Default)]
struct Account {
    accepted: bool,
    accepted_idempotency_key: Option<String>,
    session_ref: Option<String>,
    refusal: Option<PreSessionRefusal>,
    retained: Retained,
}

/// Terminal facts gathered by the attempt loop for [`DriverProcess::finish`]
/// (decision 0071 ruling 10 parameter object).
struct FinishParts {
    session_ref: Option<String>,
    checkpoints: Vec<Value>,
    accepted: bool,
    accepted_idempotency_key: Option<String>,
    transport_limit_exceeded: bool,
    refusal: Option<PreSessionRefusal>,
}

pub struct DriverProcess {
    /// The leader of the attempt's process group; reaped only by `finish`.
    child: Spawned,
    /// The attempt among the engine's live ones (`attempts`).
    attempt: Attempt,
    /// Selected by the caller's dispatch, independent of the advertised label.
    adapter: Option<AdapterKind>,
    stdin: Box<dyn Write + Send>,
    stdout: queue::Receiver<Stdout>,
    refused: Refused,
    stderr: mpsc::Receiver<String>,
    timed_out: Arc<AtomicBool>,
    /// Decision 0103 ruling 4(a): this invocation is a one-turn probe.
    /// `start` carries the marker, and only a driver that advertised it
    /// is ever sent one.
    probe: bool,
    /// Decision 0006's 2026-10-11 addendum, ruling 4 (`driver-replay/v1`):
    /// optional stable effect identity carried on `start` and `resume`.
    idempotency_key: Option<String>,
    /// Dropping the sender disarms the watchdog; `finish` joins the
    /// thread before it reaps, so no kill can land after the reap.
    watchdog: Option<(mpsc::Sender<()>, JoinHandle<()>)>,
    deadline: Option<Deadline>,
    bounds: Bounds,
    limits: Limits,
    host: Host,
}

/// The driver's stdout, read on a thread of its own so that waiting on it
/// can be bounded: a process that left the group while holding the pipe
/// would otherwise hold the attempt open. `Eof` is sent only at EOF.
fn read_stdout(
    stdout: impl Read + Send + 'static,
    limits: Limits,
) -> (queue::Receiver<Stdout>, Refused) {
    let (tx, rx) = queue::bounded(STDOUT_LINES, limits.stdout_bytes);
    let refused = Refused::default();
    let slot = Arc::clone(&refused);
    std::thread::spawn(move || forward(BufReader::new(stdout), limits.frame_bytes, &tx, &slot));
    (rx, refused)
}

/// Hand each line over, waiting while `STDOUT_LINES` are unread or the
/// next line would take what is unread past the byte bound, so a flooding
/// driver meets backpressure, and each no longer than `frame_bytes`. A
/// line weighs its bytes before its newline, as the frame limit counts
/// them. Once the engine has stopped listening, nothing more is
/// read: the pipe closes on the writer. A read that fails, a line that is
/// not UTF-8 and a line past the limit are handed over as such, the last
/// put in `refused` first, and the rest of the pipe is drained unread to
/// its EOF.
fn forward(
    mut reader: impl BufRead,
    frame_bytes: usize,
    tx: &queue::Sender<Stdout>,
    refused: &OnceLock<Exceeded>,
) {
    let refusal = loop {
        match limits::read_frame(&mut reader, frame_bytes) {
            Ok(Frame::Line(line)) => match String::from_utf8(line) {
                Ok(line) => {
                    let bytes = line.strip_suffix('\n').unwrap_or(&line).len();
                    if tx.send(Stdout::Line(line), bytes).is_err() {
                        return;
                    }
                }
                Err(_) => {
                    break Stdout::Failed(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "stream did not contain valid UTF-8",
                    ))
                }
            },
            Ok(Frame::Eof) => break Stdout::Eof,
            Ok(Frame::Over(evidence)) => {
                // The reader is the slot's only writer, and writes it once.
                let _ = refused.set(Exceeded::Frame {
                    limit: frame_bytes,
                    evidence,
                });
                break Stdout::Exceeded;
            }
            Err(error) => break Stdout::Failed(error),
        }
    };
    if !matches!(refusal, Stdout::Eof) {
        drop(tx.send(refusal, 0));
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
    }
    drop(tx.send(Stdout::Eof, 0));
}

/// The driver's stderr once its pipe reaches EOF, no more than
/// `stderr_bytes` of it kept (`limits::retained_stderr`).
fn read_stderr(stderr: impl Read + Send + 'static, stderr_bytes: usize) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        drop(tx.send(limits::retained_stderr(stderr, stderr_bytes)));
    });
    rx
}

impl DriverProcess {
    /// The process group the driver leads: its own pid, because it is
    /// spawned as a session leader (`attempts`). The settlement proof
    /// records it before the driver is told anything, so a later release
    /// can ask the host whether it is gone (decision 0108 ruling 3).
    pub fn group(&self) -> u32 {
        self.child.id()
    }

    /// The host `CLOCK_MONOTONIC` millisecond timestamp at which this driver's
    /// watchdog kills the attempt, if a deadline was armed. Derived from the
    /// exact instant the watchdog armed with (one sample, one clock).
    pub fn deadline_mono_ms(&self) -> Option<u64> {
        self.deadline.map(Deadline::mono_ms)
    }

    /// Spawn the driver as the leader of a session, and so a process
    /// group, of its own (`attempts`). With a
    /// deadline, a watchdog kills the group when it expires; the attempt
    /// then reports Indeterminate(timeout) rather than hanging the run
    /// forever.
    pub fn spawn(
        command: &[String],
        workdir: &std::path::Path,
        deadline: Option<Duration>,
        env: &SpawnEnv,
    ) -> Result<Self, SpawnError> {
        Self::spawn_with(command, workdir, deadline, env, Host::REAL)
    }

    /// `spawn` on `host`, which the watchdog's kill and the attempt's end
    /// call, and which the tracker and the stop handler call when this
    /// is the engine's first attempt.
    fn spawn_with(
        command: &[String],
        workdir: &std::path::Path,
        deadline: Option<Duration>,
        env: &SpawnEnv,
        host: Host,
    ) -> Result<Self, SpawnError> {
        let deadline = deadline.map(Arm::After);
        Self::spawn_limited(command, workdir, deadline, env, host, Limits::DEFAULT)
    }

    /// `spawn_with`, holding what the driver sends to `limits` (#433).
    fn spawn_limited(
        command: &[String],
        workdir: &std::path::Path,
        deadline: Option<Arm<'_>>,
        env: &SpawnEnv,
        host: Host,
        limits: Limits,
    ) -> Result<Self, SpawnError> {
        let (program, args) = command.split_first().ok_or(SpawnError::EmptyCommand)?;
        let mut builder = Command::new(program);
        builder
            .args(args)
            .current_dir(workdir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        env.apply(&mut builder);
        // Armed at the fork, under the registry's lock (fix round 0106b1r9).
        let at_fork = || match deadline {
            None => Ok(None),
            Some(arm) => arm.at_fork().map(Some).map_err(|err| match err {
                ForkDeadlineError::Late => Unspawned::Late,
                ForkDeadlineError::Overflow { seconds } => Unspawned::DeadlineOverflow { seconds },
            }),
        };
        let spawned = Attempt::spawn_at(&mut builder, host, at_fork);
        let (mut child, attempt, deadline) = spawned.map_err(|unspawned| {
            let command = command.join(" ");
            match unspawned {
                Unspawned::Table(source) => SpawnError::Unwatched { command, source },
                Unspawned::Spawn(source) => SpawnError::Spawn { command, source },
                Unspawned::Late => SpawnError::Late { command },
                Unspawned::DeadlineOverflow { seconds } => {
                    SpawnError::DeadlineOverflow { command, seconds }
                }
            }
        })?;
        let stdin = child.stdin.take().expect("piped stdin");
        let (stdout, refused) = read_stdout(child.stdout.take().expect("piped stdout"), limits);
        let stderr = read_stderr(
            child.stderr.take().expect("piped stderr"),
            limits.stderr_bytes,
        );
        let timed_out = Arc::new(AtomicBool::new(false));
        let watched = (&*child, attempt.key(), host);
        let watchdog = deadline.map(|deadline| deadline.watch(&timed_out, watched));
        Ok(DriverProcess {
            child,
            attempt,
            adapter: match DriverDispatch::parse(command) {
                DriverDispatch::Driver { kind, .. } => AdapterKind::parse(kind),
                DriverDispatch::Raw => None,
            },
            stdin: Box::new(stdin),
            stdout,
            refused,
            stderr,
            timed_out,
            probe: false,
            idempotency_key: None,
            watchdog,
            deadline,
            bounds: Bounds::DEFAULT,
            limits,
            host,
        })
    }

    /// Mark this invocation as a probe (decision 0103 ruling 4(a)). The
    /// driver must have advertised it; one that did not is refused the
    /// probe by name before any `start` is sent. The engine's cool-down
    /// wait is the runtime caller (decision 0103 slice 4c1), in
    /// brokkr-runtime's `engine::cooldown`.
    pub fn probing(mut self) -> Self {
        self.probe = true;
        self
    }

    /// Attach the effect's stable `idempotency_key` to this invocation's
    /// `start` and `resume` messages (`driver-replay/v1`, decision 0006's
    /// 2026-10-11 addendum, ruling 4).
    pub fn with_idempotency_key(mut self, key: Option<String>) -> Self {
        self.idempotency_key = key;
        self
    }

    fn send(&mut self, message: EngineMessage) -> std::io::Result<()> {
        write_message(&mut self.stdin, message)
    }

    /// Send `shutdown`, waiting for the write no later than `until`: a
    /// driver that stopped reading its stdin must not hold the attempt
    /// open on a full pipe. A write still blocked is left to its thread,
    /// which the kill releases, and closing stdin follows the write.
    fn shutdown(&mut self, until: Instant) {
        let mut stdin = std::mem::replace(&mut self.stdin, Box::new(std::io::sink()));
        let (written, done) = mpsc::channel();
        std::thread::spawn(move || {
            drop(write_message(&mut stdin, EngineMessage::Shutdown));
            let _ = written.send(());
        });
        let _ = done.recv_timeout(until.saturating_duration_since(Instant::now()));
    }

    /// The next read of stdout. With a deadline it is waited on until the
    /// deadline plus the drain bound and no longer: by then the watchdog
    /// has killed the tree, and only a process outside it can still hold
    /// the pipe. Giving up reads as EOF, whatever is still unread, except
    /// a line the reader refused, which `finish` reads from `refused`.
    fn next_stdout(&self) -> Option<Stdout> {
        match self.deadline {
            None => self.stdout.recv().ok(),
            Some(deadline) => {
                let wait = deadline.remaining_with_drain(self.bounds.drain)?;
                self.stdout.recv_timeout(wait).ok()
            }
        }
    }

    /// The next message and the bytes of its line, or how reading ended.
    fn recv(&self) -> Result<(Message, usize), Ended> {
        loop {
            let line = match self.next_stdout() {
                Some(Stdout::Line(line)) => line,
                Some(Stdout::Failed(e)) => {
                    return Err(Ended::Failed(format!("driver stdout read failed: {e}")))
                }
                Some(Stdout::Exceeded | Stdout::Eof) | None => return Err(Ended::Lost),
            };
            if line.trim().is_empty() {
                continue;
            }
            let message = match serde_json::from_str::<Message>(&line) {
                Ok(message) => message,
                Err(error) => {
                    // A present refusal object that cannot be read refuses
                    // by name, never as absent (decision 0103 ruling 1(a)).
                    // The generic unreadable report names no field.
                    if let Some(named) = refusal::malformed(&line) {
                        return Err(Ended::Failed(named));
                    }
                    return Err(Ended::Failed(evidence::unreadable(&error, &line)));
                }
            };
            if message.proto != PROTO {
                return Err(Ended::Failed(evidence::mismatch(
                    "driver spoke another protocol",
                    "proto",
                    &message.proto,
                    PROTO,
                )));
            }
            return Ok((message, line.len()));
        }
    }

    /// Read stdout on to EOF by `until`, and not past it however much is
    /// ready. What the driver says after its terminal message is not
    /// protocol; only the pipe's closing counts.
    fn stdout_closed(&self, until: Instant) -> Result<(), Unsettled> {
        loop {
            let wait = until
                .checked_duration_since(Instant::now())
                .ok_or(Unsettled::Stdout)?;
            match self.stdout.recv_timeout(wait) {
                Ok(Stdout::Eof) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Ok(Stdout::Line(_) | Stdout::Failed(_) | Stdout::Exceeded) => {}
                Err(RecvTimeoutError::Timeout) => return Err(Unsettled::Stdout),
            }
        }
    }

    /// End the attempt's tree and report `standing`'s outcome, unless a
    /// line the reader refused outranks it. The slot is read once stdout
    /// is closed, when the reader has refused all it ever will.
    fn finish(mut self, standing: Standing, parts: FinishParts) -> AttemptReport {
        // Disarm the watchdog and wait it out before shutdown, so a slow
        // exit is not killed by it and no kill lands after the reap.
        if let Some((disarm, watchdog)) = self.watchdog.take() {
            drop(disarm);
            let _ = watchdog.join();
        }
        let grace = Instant::now() + self.bounds.grace;
        self.shutdown(grace);
        let ended = tree::end(
            &mut self.child,
            &self.attempt,
            grace,
            &self.bounds,
            self.host,
        );
        let ended = ended.and(self.attempt.remove_stage());
        let drain = Instant::now() + self.bounds.drain;
        let ended = ended.and(self.stdout_closed(drain));
        let (stderr, ended) = match self
            .stderr
            .recv_timeout(drain.saturating_duration_since(Instant::now()))
        {
            Ok(stderr) => (stderr, ended),
            Err(_) => (String::new(), ended.and(Err(Unsettled::Stderr))),
        };
        let (outcome, transport_limit_exceeded) = match standing {
            Standing::Final(outcome) => (outcome, parts.transport_limit_exceeded),
            Standing::Yielding(outcome) => match self.refused.get() {
                Some(exceeded) => (exceeded.outcome(), true),
                None => (outcome, parts.transport_limit_exceeded),
            },
        };
        AttemptReport {
            outcome,
            refused: None,
            refusal: parts.refusal.map(Box::new),
            cleanup: match ended {
                Ok(()) => Cleanup::Settled,
                Err(reason) => Cleanup::Unresolved { reason },
            },
            session_ref: parts.session_ref,
            checkpoints: parts.checkpoints,
            stderr,
            accepted: parts.accepted,
            accepted_idempotency_key: parts.accepted_idempotency_key,
            transport_limit_exceeded,
            // Read after the watchdog is joined and the tree ended, so
            // the bit is the one that decided this attempt's end.
            deadline_killed: self.timed_out.load(Ordering::SeqCst),
            usage: self.attempt.usage().map(Box::new),
        }
    }

    /// The outcome for an EOF, which is never a result: a deadline kill
    /// ended the tree, and says nothing of what the attempt did (decision
    /// 0006's 2026-10-11 addendum, ruling 6); anything else says whether
    /// the attempt was accepted.
    fn eof_outcome(&self, accepted: bool) -> AttemptOutcome {
        if self.timed_out.load(Ordering::SeqCst) {
            let secs = self
                .deadline
                .map(|d| d.armed().as_secs())
                .unwrap_or_default();
            return AttemptOutcome::Indeterminate {
                reason: format!(
                    "attempt exceeded its {secs}s deadline and was killed; its process \
                     tree is gone, and what it did is unknown"
                ),
            };
        }
        let reason = if accepted {
            "driver exited after accepting, before a result — attempt \
             cannot be established as complete"
        } else {
            "driver exited before accepting the attempt"
        };
        AttemptOutcome::Indeterminate {
            reason: reason.into(),
        }
    }

    /// A write to the driver that failed, `said` in its own words. A write
    /// the watchdog's kill broke is the deadline's end, not a failure a
    /// retry may repeat: `Lost`, which `eof_outcome` words (decision
    /// 0006's 2026-10-11 addendum, ruling 6).
    fn unsent(&self, said: String) -> Ended {
        if self.timed_out.load(Ordering::SeqCst) {
            return Ended::Lost;
        }
        Ended::Failed(said)
    }

    /// Run one attempt to a terminal outcome. `on_checkpoint` is called
    /// with each checkpoint payload so the engine can journal it before
    /// the attempt concludes.
    pub fn run_attempt(
        self,
        engine_version: &str,
        effect_id: &str,
        attempt_id: &str,
        seat: &str,
        input: Value,
        on_checkpoint: impl FnMut(&Value),
    ) -> AttemptReport {
        self.run_attempt_resuming(
            engine_version,
            effect_id,
            attempt_id,
            seat,
            input,
            None,
            on_checkpoint,
        )
    }

    /// The same attempt, offering the seat's prior session first when the
    /// engine has one to hand back (decision 0030). The offer rides
    /// `resume`, ahead of the `start` that describes the work, and it
    /// reaches the driver ONLY when the driver's own `capabilities`
    /// declared `resume`: a session handle belongs to the credential and
    /// client that opened it, so it is never posted to a driver that did
    /// not say it knows what to do with one.
    #[expect(clippy::too_many_arguments, reason = "baseline 2026-09, #288")]
    pub fn run_attempt_resuming(
        mut self,
        engine_version: &str,
        effect_id: &str,
        attempt_id: &str,
        seat: &str,
        mut input: Value,
        offered: Option<String>,
        mut on_checkpoint: impl FnMut(&Value),
    ) -> AttemptReport {
        // Declared before the first refusal so every terminal path — the
        // handshake failures included — reports whether the driver ever
        // accepted. That single bit is the engine's fail-to-start
        // predicate; leaving it out of a path would let one shape of
        // failure lie about which side of the mid-session boundary it is
        // on.
        let mut account = Account::default();

        macro_rules! fail {
            ($($arg:tt)*) => {
                return self.end(Ended::Failed(format!($($arg)*)), account)
            };
        }

        if let Err(e) = self.send(EngineMessage::Hello {
            engine_version: engine_version.to_string(),
        }) {
            // A pipe broken at the greeting is a driver already gone —
            // the same fact as exiting without accepting, so it takes
            // the same arm instead of racing the driver's exit for
            // which error the operator reads.
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                return self.end(Ended::Lost, account);
            }
            let ended = self.unsent(format!("could not greet driver: {e}"));
            return self.end(ended, account);
        }
        let (supports, advertised) = match self.recv() {
            Ok((
                Message {
                    body:
                        Body::Capabilities {
                            supports, probe, ..
                        },
                    ..
                },
                _,
            )) => (supports, probe.is_some()),
            Ok((other, _)) => fail!(
                "expected capabilities, got a {}",
                evidence::of_type(&other.body)
            ),
            Err(ended) => return self.end(ended, account),
        };
        // Decision 0103 ruling 4(a): a driver that does not advertise the
        // probe is refused a probe, by name. The advertisement is the
        // optional `probe` field, never a `supports` entry.
        if self.probe && !advertised {
            return self.end(
                Ended::Failed("driver does not advertise the probe; refusing to probe it".into()),
                account,
            );
        }
        if let Some(session_ref) =
            offered.filter(|_| supports.iter().any(|feature| feature == "resume"))
        {
            if let Err(e) = self.send(EngineMessage::Resume {
                effect_id: effect_id.to_string(),
                attempt_id: attempt_id.to_string(),
                session_ref,
                idempotency_key: self.idempotency_key.clone(),
            }) {
                let ended = self.unsent(format!("could not send resume: {e}"));
                return self.end(ended, account);
            }
        }
        if let Err(error) = self.attempt.bind_stage(self.adapter, &mut input) {
            fail!("could not prepare Vibe launch directory: {}", error.kind());
        }
        if let Err(e) = self.send(EngineMessage::Start {
            effect_id: effect_id.to_string(),
            attempt_id: attempt_id.to_string(),
            seat: seat.to_string(),
            input,
            probe: self.probe.then_some(Probe),
            idempotency_key: self.idempotency_key.clone(),
        }) {
            let ended = self.unsent(format!("could not send start: {e}"));
            return self.end(ended, account);
        }
        let ended = self.converse(effect_id, attempt_id, &mut account, &mut on_checkpoint);
        self.end(ended, account)
    }

    /// Read the driver's account of the attempt to its end. Each message
    /// is admitted as this invocation's by `refuse_foreign` before
    /// anything of it is kept. Each checkpoint is kept within the limits
    /// before `on_checkpoint` journals it, so a checkpoint past them is
    /// neither. `start` has been sent, so a violation here is `Unread`,
    /// whichever read found it.
    fn converse(
        &self,
        effect_id: &str,
        attempt_id: &str,
        account: &mut Account,
        on_checkpoint: &mut impl FnMut(&Value),
    ) -> Ended {
        let current = (effect_id, attempt_id);
        loop {
            let (message, bytes) = match self.recv() {
                Ok(received) => received,
                Err(Ended::Failed(error)) => return Ended::Unread(error),
                Err(ended) => return ended,
            };
            let driver = match DriverMessage::try_from(message.body) {
                Ok(driver) => driver,
                Err(engine) => return Ended::Unread(out_of_turn(engine)),
            };
            if let Some(ended) =
                self.converse_message(driver, bytes, current, account, on_checkpoint)
            {
                return ended;
            }
        }
    }

    /// Process one driver message received during [`DriverProcess::converse`],
    /// returning `Some(ended)` when the conversation terminates.
    fn converse_message(
        &self,
        driver: DriverMessage,
        bytes: usize,
        current: (&str, &str),
        account: &mut Account,
        on_checkpoint: &mut impl FnMut(&Value),
    ) -> Option<Ended> {
        match driver {
            DriverMessage::Accepted {
                effect_id: eid,
                attempt_id: aid,
                session_ref,
                idempotency_key,
            } => {
                if let Some(ended) =
                    refuse_foreign("driver accepted a different", current, (&eid, &aid))
                {
                    return Some(ended);
                }
                account.accepted = true;
                account.accepted_idempotency_key = idempotency_key;
                account.session_ref = session_ref;
                None
            }
            DriverMessage::Checkpoint {
                data,
                effect_id: eid,
                attempt_id: aid,
            } => {
                if let Some(ended) = refuse_foreign("checkpoint for foreign", current, (&eid, &aid))
                {
                    return Some(ended);
                }
                match account.retained.keep(data, bytes, &self.limits) {
                    Ok(kept) => {
                        on_checkpoint(kept);
                        None
                    }
                    Err(exceeded) => Some(Ended::Exceeded(exceeded)),
                }
            }
            DriverMessage::Result {
                refusal,
                effect_id: eid,
                attempt_id: aid,
                status,
                result,
                error,
            } => {
                if let Some(ended) = refuse_foreign("result for foreign", current, (&eid, &aid)) {
                    return Some(ended);
                }
                account.refusal = refusal;
                Some(Ended::Reached(reached(status, result, error)))
            }
            other @ (DriverMessage::Capabilities { .. } | DriverMessage::Cancelled { .. }) => {
                Some(Ended::Unread(out_of_turn(Body::from(other))))
            }
        }
    }

    /// End the attempt as it ended. A protocol violation or a failed
    /// write keeps nothing of the driver's account but whether it
    /// accepted. Any end short of the driver's result or a refused
    /// checkpoint, a success with no payload included, yields to the
    /// line the reader refused, if it refused
    /// one: what the driver sent past a limit outranks how the engine
    /// stopped listening (#433, decision 0079 ruling 3).
    fn end(self, ended: Ended, account: Account) -> AttemptReport {
        let Account {
            accepted,
            accepted_idempotency_key,
            session_ref,
            refusal,
            retained,
        } = account;
        let (standing, transport_limit_exceeded) = match ended {
            Ended::Failed(error) => {
                return self.broken(
                    AttemptOutcome::Failed { error },
                    accepted,
                    accepted_idempotency_key,
                )
            }
            Ended::Unread(error) => {
                return self.broken(unread(&error), accepted, accepted_idempotency_key)
            }
            Ended::Lost => (Standing::Yielding(self.eof_outcome(accepted)), false),
            Ended::Reached(standing) => (standing, false),
            Ended::Exceeded(exceeded) => (Standing::Final(exceeded.outcome()), true),
        };
        self.finish(
            standing,
            FinishParts {
                session_ref,
                checkpoints: retained.checkpoints,
                accepted,
                accepted_idempotency_key,
                transport_limit_exceeded,
                refusal,
            },
        )
    }

    /// End an attempt the driver broke off with a protocol violation.
    fn broken(
        self,
        outcome: AttemptOutcome,
        accepted: bool,
        accepted_idempotency_key: Option<String>,
    ) -> AttemptReport {
        self.finish(
            Standing::Yielding(outcome),
            FinishParts {
                session_ref: None,
                checkpoints: Vec::new(),
                accepted,
                accepted_idempotency_key,
                transport_limit_exceeded: false,
                refusal: None,
            },
        )
    }
}

/// A launch that was not spawned, in its own words: the spawn's error,
/// or the read before it, which refuses the launch as it does a driver.
impl From<Unspawned> for std::io::Error {
    fn from(unspawned: Unspawned) -> Self {
        match unspawned {
            Unspawned::Table(unwatched) => std::io::Error::other(unwatched),
            Unspawned::Spawn(error) => error,
            Unspawned::Late => std::io::Error::other("its deadline passed before the fork"),
            Unspawned::DeadlineOverflow { seconds } => std::io::Error::other(format!(
                "its {seconds}s timeout puts its deadline past what \
         this host's clock can represent"
            )),
        }
    }
}

#[cfg(test)]
mod queue_tests;
#[cfg(test)]
mod tests;
