//! Git questions use one tracked launch. An answer must be complete and
//! the whole process tree settled before any bytes pass to a parser.

use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use brokkr_protocol::process::{Launched, Unsettled};

use super::answers::{AnswerShape, ConfigListing, Ignored, IndexStage};
use super::env::EngineReadEnv;
use super::{ArmRefusal, CanonicalPath, GitEnvironment, GitPinError, GitPinTrust, GitPins};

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

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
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

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unanswered {
    #[error("git failed with {0}")]
    Failed(ExitStatusKind),
    #[error("git question reached its deadline")]
    Deadline,
    #[error("git could not start: {0}")]
    NotStarted(#[serde(serialize_with = "serialize_kind")] io::ErrorKind),
    #[error("git process tree unsettled: {0}")]
    Unsettled(Unsettled),
    #[error("git answer could not be read: {0}")]
    ReadFailed(#[serde(serialize_with = "serialize_kind")] io::ErrorKind),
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

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Listing {
    #[error("guard")]
    Guard,
    #[error("own file")]
    OwnFile,
    #[error("including file")]
    IncludingFile,
}

fn serialize_kind<S: serde::Serializer>(
    kind: &io::ErrorKind,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_str(kind)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DataQuestion {
    #[error("index-stage")]
    IndexStage,
    #[error("ignored")]
    Ignored,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error, serde::Serialize)]
#[serde(untagged)]
pub enum EngineQuestion {
    #[error(transparent)]
    Data(DataQuestion),
    #[error(transparent)]
    Decision0164(Listing),
}

pub(super) enum Stage {
    Arm,
    Close,
}

pub(super) struct Region<'a> {
    pub(super) git: &'a GitEnvironment,
    pub(super) pins: &'a GitPins,
    pub(super) trust: GitPinTrust,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct DataAnswers {
    pub(super) stage: IndexStage,
    pub(super) ignored: Ignored,
}

pub(super) enum Invocation<'a> {
    Data {
        region: &'a Region<'a>,
        question: DataQuestion,
    },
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
    fn question(&self) -> EngineQuestion {
        match self {
            Self::Data { question, .. } => EngineQuestion::Data(*question),
            Self::Guard { .. } => EngineQuestion::Decision0164(Listing::Guard),
            Self::File { listing, .. } => EngineQuestion::Decision0164(*listing),
        }
    }
}

fn engine_argv(invocation: &Invocation<'_>) -> Command {
    let mut cmd = match invocation {
        Invocation::Guard { pins, trust } => super::git_command_for(pins, *trust),
        Invocation::File { git, .. } => EngineReadEnv(&git.inherited).command(&git.program),
        Invocation::Data { region, .. } => {
            let cmd = EngineReadEnv(&region.git.inherited).command(&region.git.program);
            super::pinned_command(cmd, region.pins, region.trust)
        }
    };
    match invocation.question() {
        EngineQuestion::Decision0164(listing) => {
            cmd.arg("config");
            if let Invocation::File { path, .. } = invocation {
                cmd.arg("--file").arg(path);
            }
            cmd.arg(match listing {
                Listing::OwnFile => "--no-includes",
                Listing::IncludingFile => "--includes",
                Listing::Guard => "--show-scope",
            })
            .args(["--null", "--list"]);
        }
        EngineQuestion::Data(DataQuestion::IndexStage) => {
            cmd.args(["ls-files", "--stage", "-z"]);
        }
        EngineQuestion::Data(DataQuestion::Ignored) => {
            cmd.args([
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
            ]);
        }
    }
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
    launch_with(engine_argv(invocation), limits, Launched::spawn)
}

fn launch_with(
    mut command: Command,
    limits: Limits,
    spawn: impl FnOnce(&mut Command) -> io::Result<Launched>,
) -> Ran {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let mut launched = match spawn(&mut command) {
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

#[derive(Debug, PartialEq, Eq)]
struct Failure {
    cause: Unanswered,
    diagnostic: Option<String>,
}

impl From<Unanswered> for Failure {
    fn from(cause: Unanswered) -> Self {
        Self {
            cause,
            diagnostic: None,
        }
    }
}

fn ask_with<T>(
    invocation: &Invocation<'_>,
    limits: Limits,
    launch: impl FnOnce(&Invocation<'_>, Limits) -> Ran,
    parse: impl FnOnce(&[u8]) -> Result<T, AnswerShape>,
) -> Result<T, Failure> {
    match launch(invocation, limits) {
        Ran::Exited {
            status: ExitStatusKind::Code(0),
            stdout,
            first_line,
        } => parse(&stdout).map_err(|shape| Failure {
            cause: Unanswered::Malformed(shape),
            diagnostic: first_line,
        }),
        Ran::Exited {
            status, first_line, ..
        } => Err(Failure {
            cause: Unanswered::Failed(status),
            diagnostic: first_line,
        }),
        Ran::Deadline => Err(Unanswered::Deadline.into()),
        Ran::NotStarted(kind) => Err(Unanswered::NotStarted(kind).into()),
        Ran::Unsettled(reason) => Err(Unanswered::Unsettled(reason).into()),
        Ran::ReadFailed(kind) => Err(Unanswered::ReadFailed(kind).into()),
        Ran::OverBound => Err(Unanswered::OverBound.into()),
    }
}

pub(super) fn data(region: &Region<'_>, stage: Stage) -> Result<DataAnswers, GitPinError> {
    data_with(region, stage, Limits::PRODUCTION, launch_question)
}

fn data_with(
    region: &Region<'_>,
    stage: Stage,
    limits: Limits,
    launch: impl Fn(&Invocation<'_>, Limits) -> Ran,
) -> Result<DataAnswers, GitPinError> {
    let repository = CanonicalPath::of(region.pins.cwd())?;
    let error = |question, Failure { cause, diagnostic }| match stage {
        Stage::Arm => GitPinError::Arm(ArmRefusal::Question {
            repository: repository.clone(),
            question: EngineQuestion::Data(question),
            cause,
            diagnostic,
        }),
        Stage::Close => GitPinError::CloseQuestion {
            repository: repository.clone(),
            question,
            cause,
            diagnostic,
        },
    };
    let ask = |question| Invocation::Data { region, question };
    let index = DataQuestion::IndexStage;
    let ignored = DataQuestion::Ignored;
    let stage = ask_with(&ask(index), limits, &launch, IndexStage::parse)
        .map_err(|failure| error(index, failure))?;
    let ignored = ask_with(&ask(ignored), limits, launch, Ignored::parse)
        .map_err(|failure| error(ignored, failure))?;
    Ok(DataAnswers { stage, ignored })
}

fn listing_with(
    invocation: &Invocation<'_>,
    limits: Limits,
    launch: impl FnOnce(&Invocation<'_>, Limits) -> Ran,
) -> Result<ConfigListing, Unanswered> {
    ask_with(invocation, limits, launch, |bytes| {
        ConfigListing::parse(
            bytes,
            if matches!(invocation, Invocation::Guard { .. }) {
                Listing::Guard
            } else {
                Listing::OwnFile
            },
        )
    })
    .map_err(|failure| failure.cause)
}

pub fn guard_listing(pins: &GitPins, trust: GitPinTrust) -> Result<ConfigListing, Unanswered> {
    listing_with(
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
        let report = listing_with(&invocation, Limits::PRODUCTION, &launch).map_err(|cause| {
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
