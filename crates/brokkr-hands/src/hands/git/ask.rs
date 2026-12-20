//! Git questions use one tracked launch. An answer must be complete and
//! the whole process tree settled before any bytes pass to a parser.

use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use brokkr_protocol::process::{Launched, Unsettled};

use super::answers::{AnswerShape, ConfigListing};
use super::env::EngineReadEnv;
use super::{GitEnvironment, GitPinTrust, GitPins};

const GIT_QUESTION_DEADLINE: Duration = Duration::from_secs(120);
const GIT_ANSWER_BOUND: usize = 64 * 1024 * 1024;
const DRAIN: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(2);

#[derive(Clone, Copy)]
pub(super) struct Limits {
    deadline: Duration,
    answer_bound: usize,
}

impl Limits {
    const PRODUCTION: Self = Self {
        deadline: GIT_QUESTION_DEADLINE,
        answer_bound: GIT_ANSWER_BOUND,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ExitStatusKind {
    #[error("exit code {0}")]
    Code(i32),
    #[error("signal {0}")]
    Signal(i32),
}

impl From<ExitStatus> for ExitStatusKind {
    fn from(status: ExitStatus) -> Self {
        match status.code() {
            Some(code) => Self::Code(code),
            None => Self::Signal(status.signal().expect("reaped Unix process")),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Unanswered {
    #[error("git failed with {0}")]
    Failed(ExitStatusKind),
    #[error("git question reached its deadline")]
    Deadline,
    #[error("git could not start: {0}")]
    NotStarted(io::ErrorKind),
    #[error("git process tree unsettled: {0}")]
    Unsettled(Unsettled),
    #[error("git answer could not be read: {0}")]
    ReadFailed(io::ErrorKind),
    #[error("git answer exceeds the byte limit")]
    OverBound,
    #[error("malformed git answer: {0}")]
    Malformed(#[from] AnswerShape),
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Ran {
    Exited {
        status: ExitStatusKind,
        stdout: Vec<u8>,
        first_line: Option<String>,
    },
    Deadline,
    NotStarted(io::ErrorKind),
    Unsettled(Unsettled),
    ReadFailed(io::ErrorKind),
    OverBound,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub(in crate::hands) enum Listing {
    #[error("guard")]
    Guard,
    #[error("own file")]
    OwnFile,
    #[error("including file")]
    IncludingFile,
}

pub(super) enum Invocation<'a> {
    Guard {
        pins: &'a GitPins,
        trust: GitPinTrust,
    },
    File {
        git: &'a GitEnvironment,
        path: &'a Path,
        listing: Listing,
    },
}

impl Invocation<'_> {
    fn listing(&self) -> Listing {
        match self {
            Self::Guard { .. } => Listing::Guard,
            Self::File { listing, .. } => *listing,
        }
    }
}

fn engine_argv(invocation: &Invocation<'_>) -> Command {
    let mut cmd = match invocation {
        Invocation::Guard { pins, trust } => super::git_command_for(pins, *trust),
        Invocation::File { git, .. } => EngineReadEnv(&git.inherited).command(&git.program),
    };
    cmd.arg("config");
    if let Invocation::File { path, .. } = invocation {
        cmd.arg("--file").arg(path);
    }
    cmd.arg(match invocation.listing() {
        Listing::OwnFile => "--no-includes",
        Listing::IncludingFile => "--includes",
        Listing::Guard => "--show-scope",
    })
    .args(["--null", "--list"]);
    cmd
}

fn read_answer(pipe: impl Read, bound: usize) -> Result<Vec<u8>, Ran> {
    let mut bytes = Vec::new();
    pipe.take(bound as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| Ran::ReadFailed(error.kind()))?;
    if bytes.len() > bound {
        return Err(Ran::OverBound);
    }
    Ok(bytes)
}

fn diagnostic(pipe: impl Read) -> Result<Option<String>, Ran> {
    let mut pipe = BufReader::new(pipe);
    let mut line = Vec::new();
    pipe.read_until(b'\n', &mut line)
        .and_then(|_| io::copy(&mut pipe, &mut io::sink()))
        .map_err(|error| Ran::ReadFailed(error.kind()))?;
    Ok((!line.is_empty())
        .then(|| String::from_utf8_lossy(line.strip_suffix(b"\n").unwrap_or(&line)).into_owned()))
}

/// Send failures immediately so a writer still running after a broken
/// read or an overrun cannot keep the question alive until its deadline.
struct Drain<T> {
    answer: Receiver<Result<T, Ran>>,
    outstanding: Unsettled,
}

impl<T: Send + 'static> Drain<T> {
    fn start(
        outstanding: Unsettled,
        stop: mpsc::Sender<()>,
        read: impl FnOnce() -> Result<T, Ran> + Send + 'static,
    ) -> Self {
        let (sender, answer) = mpsc::channel();
        let notify = stop.clone();
        let writer = sender.clone();
        if let Err(error) = std::thread::Builder::new().spawn(move || {
            let result = read();
            if result.is_err() {
                let _ = notify.send(());
            }
            let _ = writer.send(result);
        }) {
            let _ = stop.send(());
            let _ = sender.send(Err(Ran::ReadFailed(error.kind())));
        }
        Self {
            answer,
            outstanding,
        }
    }

    fn finish(self, until: Instant) -> Result<Result<T, Ran>, Ran> {
        self.answer
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .map_err(|_| Ran::Unsettled(self.outstanding))
    }
}

fn launch_question(invocation: &Invocation<'_>, limits: Limits) -> Ran {
    launch(engine_argv(invocation), limits)
}

fn launch(mut command: Command, limits: Limits) -> Ran {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let mut launched = match Launched::spawn(&mut command) {
        Ok(child) => child,
        Err(error) => return Ran::NotStarted(error.kind()),
    };
    let stdout = launched.child.stdout.take().expect("piped stdout");
    let stderr = launched.child.stderr.take().expect("piped stderr");
    let (stop, failed) = mpsc::channel();
    let out = Drain::start(Unsettled::Stdout, stop.clone(), move || {
        read_answer(stdout, limits.answer_bound)
    });
    let err = Drain::start(Unsettled::Stderr, stop, move || diagnostic(stderr));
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
    let outcome = || {
        let status = status.map_err(Ran::Unsettled)?;
        let stdout = stdout?;
        let first_line = stderr?;
        if deadline {
            return Err(Ran::Deadline);
        }
        Ok(Ran::Exited {
            status: status.into(),
            stdout: stdout?,
            first_line: first_line?,
        })
    };
    outcome().unwrap_or_else(|failure| failure)
}

fn ask_with(
    invocation: &Invocation<'_>,
    limits: Limits,
    launch: impl FnOnce(&Invocation<'_>, Limits) -> Ran,
) -> Result<ConfigListing, Unanswered> {
    let stdout = match launch(invocation, limits) {
        Ran::Exited {
            status: ExitStatusKind::Code(0),
            stdout,
            ..
        } => stdout,
        Ran::Exited { status, .. } => return Err(Unanswered::Failed(status)),
        Ran::Deadline => return Err(Unanswered::Deadline),
        Ran::NotStarted(kind) => return Err(Unanswered::NotStarted(kind)),
        Ran::Unsettled(reason) => return Err(Unanswered::Unsettled(reason)),
        Ran::ReadFailed(kind) => return Err(Unanswered::ReadFailed(kind)),
        Ran::OverBound => return Err(Unanswered::OverBound),
    };
    Ok(ConfigListing::parse(&stdout, invocation.listing())?)
}

pub fn guard_listing(pins: &GitPins, trust: GitPinTrust) -> Result<ConfigListing, Unanswered> {
    ask_with(
        &Invocation::Guard { pins, trust },
        Limits::PRODUCTION,
        launch_question,
    )
}

pub(in crate::hands) fn config_file_enables_worktree_config(config: &Path) -> io::Result<bool> {
    check_file_with(config, launch_question)
}

fn check_file_with(
    config: &Path,
    launch: impl Fn(&Invocation<'_>, Limits) -> Ran,
) -> io::Result<bool> {
    use crate::hands::namespace::workspace::GitArmRefusal;

    if matches!(std::fs::symlink_metadata(config), Err(err) if err.kind() == io::ErrorKind::NotFound)
    {
        return Ok(false);
    }
    let git = GitEnvironment::capture();
    for listing in [Listing::OwnFile, Listing::IncludingFile] {
        let invocation = Invocation::File {
            git: &git,
            path: config,
            listing,
        };
        let report = ask_with(&invocation, Limits::PRODUCTION, &launch).map_err(|cause| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                GitArmRefusal::ConfigUnanswered {
                    path: config.to_path_buf(),
                    listing,
                    cause,
                },
            )
        })?;
        if report.enables_worktree_config() {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "tests/ask.rs"]
mod tests;
