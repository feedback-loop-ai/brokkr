//! Git questions use one tracked launch. An answer must be complete and
//! the whole process tree settled before any bytes pass to a parser.

use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use brokkr_protocol::process::{Launched, Unsettled};

use super::answers::{self, CountObjects, GitVersion, WorktreeList};
use super::answers::{AnswerShape, ConfigListing, Ignored, IndexStage};
use super::env::{EngineReadEnv, ObservedEnv};
use super::route::{destination, entry_io};
use super::{ArmRefusal, CanonicalPath, GitEnvironment, GitPinError, GitPinTrust, GitPins};

const GIT_QUESTION_DEADLINE: Duration = Duration::from_secs(120);
const GIT_ANSWER_BOUND: usize = 64 * 1024 * 1024;
const DRAIN: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(2);

/// Route-question answers already collected while resolving a checkout,
/// reused by the arm's typed report (design DD7).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct DiscoveryAnswers {
    pub(super) git_dir: PathBuf,
    pub(super) common_dir: PathBuf,
    pub(super) toplevel: Option<PathBuf>,
}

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

    /// The deadline production paths use, with a scoped test-support
    /// override for tests that exercise a blocking answer without waiting
    /// the production 120 seconds. The guard restores the previous value
    /// on unwind.
    fn production() -> Self {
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

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RouteQuestion {
    #[error("git-dir")]
    GitDir,
    #[error("common-dir")]
    CommonDir,
    #[error("toplevel")]
    Toplevel,
    #[error("hooks-path")]
    HooksPath,
    #[error("config-list")]
    ConfigList,
    #[error("config-file")]
    ConfigFile(#[serde(skip)] CanonicalPath),
    #[error("count-objects")]
    CountObjects,
    #[error("worktree-list")]
    WorktreeList,
    #[error("version")]
    Version,
    #[error("var-global")]
    VarGlobal,
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error, serde::Serialize)]
#[serde(untagged)]
pub enum Question {
    #[error(transparent)]
    Route(RouteQuestion),
    #[error(transparent)]
    Engine(EngineQuestion),
}

impl Question {
    fn answers(&self, status: ExitStatusKind, stdout: &[u8]) -> bool {
        status == ExitStatusKind::Code(0)
            || (matches!(self, Self::Route(RouteQuestion::VarGlobal))
                && status == ExitStatusKind::Code(1)
                && stdout.is_empty())
    }
}

/// A route is asked from the directory of the entry, even when the
/// operated directory is farther down in the checkout.
pub(super) struct Routes<'a> {
    pub(super) git: &'a GitEnvironment,
    pub(super) observed: &'a ObservedEnv<'a>,
    pub(super) entry: &'a Path,
    pub(super) trust: GitPinTrust,
}

fn route_argv(routes: &Routes<'_>, question: &RouteQuestion) -> Command {
    let mut cmd = routes.observed.command(&routes.git.program);
    super::apply_trust(&mut cmd, routes.entry, routes.trust);
    if let Some(parent) = routes.entry.parent() {
        super::pins::pin_unresolved_ceiling(&mut cmd, parent);
    }
    let rev_parse = |cmd: &mut Command, args: &[&str]| {
        cmd.args(["rev-parse", "--path-format=absolute"]).args(args);
    };
    match question {
        RouteQuestion::GitDir => rev_parse(&mut cmd, &["--absolute-git-dir"]),
        RouteQuestion::CommonDir => rev_parse(&mut cmd, &["--git-common-dir"]),
        RouteQuestion::Toplevel => rev_parse(&mut cmd, &["--show-toplevel"]),
        RouteQuestion::HooksPath => rev_parse(&mut cmd, &["--git-path", "hooks"]),
        RouteQuestion::ConfigList => {
            cmd.args(["config", "--list", "--show-origin", "--show-scope", "-z"]);
        }
        RouteQuestion::ConfigFile(path) => {
            cmd.args(["config", "--file"]).arg(path.as_path()).args([
                "--no-includes",
                "--list",
                "-z",
            ]);
        }
        RouteQuestion::CountObjects => {
            cmd.args(["count-objects", "-v"]);
        }
        RouteQuestion::WorktreeList => {
            cmd.args(["worktree", "list", "--porcelain", "-z"]);
        }
        RouteQuestion::Version => {
            cmd.arg("version");
        }
        RouteQuestion::VarGlobal => {
            cmd.args(["var", "GIT_CONFIG_GLOBAL"]);
        }
    }
    cmd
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct DataAnswers {
    pub(super) stage: IndexStage,
    pub(super) ignored: Ignored,
}

pub(super) enum Invocation<'a> {
    Route {
        routes: &'a Routes<'a>,
        question: RouteQuestion,
    },
    Engine(EngineInvocation<'a>),
}

pub(super) enum EngineInvocation<'a> {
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
    pub(super) fn question(&self) -> Question {
        match self {
            Self::Route { question, .. } => Question::Route(question.clone()),
            Self::Engine(engine) => Question::Engine(engine.question()),
        }
    }

    fn argv(&self) -> Command {
        match self {
            Self::Route { routes, question } => route_argv(routes, question),
            Self::Engine(engine) => engine_argv(engine),
        }
    }
}

impl EngineInvocation<'_> {
    fn question(&self) -> EngineQuestion {
        match self {
            Self::Data { question, .. } => EngineQuestion::Data(*question),
            Self::Guard { .. } => EngineQuestion::Decision0164(Listing::Guard),
            Self::File { listing, .. } => EngineQuestion::Decision0164(*listing),
        }
    }
}

fn engine_argv(invocation: &EngineInvocation<'_>) -> Command {
    let mut cmd = match invocation {
        EngineInvocation::Guard { pins, trust } => super::git_command_for(pins, *trust),
        EngineInvocation::File { git, .. } => EngineReadEnv(&git.inherited).command(&git.program),
        EngineInvocation::Data { region, .. } => {
            let cmd = EngineReadEnv(&region.git.inherited).command(&region.git.program);
            super::pinned_command(cmd, region.pins, region.trust)
        }
    };
    match invocation.question() {
        EngineQuestion::Decision0164(listing) => {
            cmd.arg("config");
            if let EngineInvocation::File { path, .. } = invocation {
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

#[cfg(test)]
static QUESTION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn launch_question(invocation: &Invocation<'_>, limits: Limits) -> Ran {
    // The process tracker reads one table for the whole test process; a
    // suite whose tests all arm concurrently lets one test's question edge
    // another attempt's end. Questions stay one at a time in tests.
    #[cfg(test)]
    let _serial = QUESTION_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    #[cfg(test)]
    test_probe::record(invocation.question());
    launch_with(invocation.argv(), limits, Launched::question)
}

#[cfg(test)]
pub(crate) mod test_probe {
    use super::Question;
    use std::cell::RefCell;

    thread_local! {
        static QUESTIONS: RefCell<Vec<Question>> = const { RefCell::new(Vec::new()) };
    }

    pub(crate) fn start() {
        QUESTIONS.with(|questions| questions.borrow_mut().clear());
    }

    pub(crate) fn take() -> Vec<Question> {
        QUESTIONS.with(|questions| questions.borrow().clone())
    }

    pub(crate) fn record(question: Question) {
        QUESTIONS.with(|questions| questions.borrow_mut().push(question));
    }
}

fn launch_with(
    mut command: Command,
    limits: Limits,
    spawn: impl FnOnce(&mut Command) -> io::Result<Launched>,
) -> Ran {
    #[cfg(any(test, feature = "test-support"))]
    super::launch::record_attempt(&command);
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
            status,
            stdout,
            first_line,
        } if invocation.question().answers(status, &stdout) => {
            parse(&stdout).map_err(|shape| Failure {
                cause: Unanswered::Malformed(shape),
                diagnostic: first_line,
            })
        }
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

#[derive(Debug)]
pub(super) struct Step2Answers {
    pub(super) entry: PathBuf,
    pub(super) own: Option<(CanonicalPath, ConfigListing)>,
    pub(super) report: ConfigListing,
}

impl Routes<'_> {
    fn read<T>(
        &self,
        question: RouteQuestion,
        parse: impl FnOnce(&[u8]) -> Result<T, AnswerShape>,
    ) -> Result<T, GitPinError> {
        self.read_with(
            Invocation::Route {
                routes: self,
                question,
            },
            parse,
            launch_question,
        )
    }

    fn read_with<T>(
        &self,
        invocation: Invocation<'_>,
        parse: impl FnOnce(&[u8]) -> Result<T, AnswerShape>,
        launch: impl FnOnce(&Invocation<'_>, Limits) -> Ran,
    ) -> Result<T, GitPinError> {
        let repository = CanonicalPath::of(self.entry)?;
        ask_with(&invocation, Limits::production(), launch, parse).map_err(|failure| {
            GitPinError::Arm(ArmRefusal::Question {
                repository,
                question: invocation.question(),
                cause: failure.cause,
                diagnostic: failure.diagnostic,
            })
        })
    }

    pub(super) fn directory(&self, question: RouteQuestion) -> Result<PathBuf, GitPinError> {
        self.read(question, |bytes| {
            let path = answers::directory(bytes)?;
            path.is_absolute()
                .then_some(path)
                .ok_or(AnswerShape::UnknownLine)
        })
    }

    pub(super) fn file_listing(&self, path: &CanonicalPath) -> Result<ConfigListing, GitPinError> {
        self.read(RouteQuestion::ConfigFile(path.clone()), |bytes| {
            ConfigListing::parse(bytes, Listing::OwnFile)
        })
    }

    pub(super) fn config_list(&self) -> Result<ConfigListing, GitPinError> {
        self.read(RouteQuestion::ConfigList, ConfigListing::report)
    }

    pub(super) fn check_operated(&self, common: &Path) -> Result<Step2Answers, GitPinError> {
        self.check_operated_with(common, launch_question)
    }

    fn check_operated_with(
        &self,
        common: &Path,
        launch: impl Fn(&Invocation<'_>, Limits) -> Ran,
    ) -> Result<Step2Answers, GitPinError> {
        let config = common.join("config");
        let mut own = None;
        if let Some((path, kind)) = destination(&config)? {
            let path = CanonicalPath::of(&path)?;
            if !kind.is_file() {
                return Err(entry_io(path.as_path(), io::ErrorKind::InvalidData.into()));
            }
            let listing = self.read_with(
                Invocation::Route {
                    routes: self,
                    question: RouteQuestion::ConfigFile(path.clone()),
                },
                |bytes| ConfigListing::parse(bytes, Listing::OwnFile),
                &launch,
            )?;
            if listing.enables_worktree_config() {
                return Err(GitPinError::WorktreeConfigEnabled { path: path.clone() });
            }
            let included = self.read_with(
                Invocation::Engine(EngineInvocation::File {
                    git: self.git,
                    path: path.as_path(),
                    listing: Listing::IncludingFile,
                }),
                |bytes| ConfigListing::parse(bytes, Listing::IncludingFile),
                &launch,
            )?;
            if included.enables_worktree_config() {
                return Err(GitPinError::WorktreeConfigEnabled { path: path.clone() });
            }
            own = Some((path, listing));
        }
        let report = self.read_with(
            Invocation::Route {
                routes: self,
                question: RouteQuestion::ConfigList,
            },
            ConfigListing::report,
            &launch,
        )?;
        if let Some(file) = report.reported_worktree_file() {
            return Err(GitPinError::WorktreeConfigEnabled {
                path: CanonicalPath::of(&self.entry.join(file))?,
            });
        }
        Ok(Step2Answers {
            entry: self.entry.to_path_buf(),
            own,
            report,
        })
    }

    pub(super) fn directory_with(
        &self,
        question: RouteQuestion,
        launch: &impl Fn(&Invocation<'_>, Limits) -> Ran,
    ) -> Result<PathBuf, GitPinError> {
        self.read_with(
            Invocation::Route {
                routes: self,
                question,
            },
            |bytes| {
                let path = answers::directory(bytes)?;
                path.is_absolute()
                    .then_some(path)
                    .ok_or(AnswerShape::UnknownLine)
            },
            launch,
        )
    }

    pub(super) fn count_objects_with(
        &self,
        launch: &impl Fn(&Invocation<'_>, Limits) -> Ran,
    ) -> Result<CountObjects, GitPinError> {
        self.read_with(
            Invocation::Route {
                routes: self,
                question: RouteQuestion::CountObjects,
            },
            CountObjects::parse,
            launch,
        )
    }

    pub(super) fn worktree_list_with(
        &self,
        launch: &impl Fn(&Invocation<'_>, Limits) -> Ran,
    ) -> Result<WorktreeList, GitPinError> {
        self.read_with(
            Invocation::Route {
                routes: self,
                question: RouteQuestion::WorktreeList,
            },
            WorktreeList::parse,
            launch,
        )
    }

    pub(super) fn version_with(
        &self,
        launch: &impl Fn(&Invocation<'_>, Limits) -> Ran,
    ) -> Result<GitVersion, GitPinError> {
        self.read_with(
            Invocation::Route {
                routes: self,
                question: RouteQuestion::Version,
            },
            GitVersion::parse,
            launch,
        )
    }

    pub(super) fn var_global_with(
        &self,
        launch: &impl Fn(&Invocation<'_>, Limits) -> Ran,
    ) -> Result<Vec<PathBuf>, GitPinError> {
        self.read_with(
            Invocation::Route {
                routes: self,
                question: RouteQuestion::VarGlobal,
            },
            answers::global_paths,
            launch,
        )
    }
}

pub(super) fn data(region: &Region<'_>, stage: Stage) -> Result<DataAnswers, GitPinError> {
    data_with(region, stage, Limits::production(), launch_question)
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
            question: Question::Engine(EngineQuestion::Data(question)),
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
    let ask = |question| Invocation::Engine(EngineInvocation::Data { region, question });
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
            if matches!(
                invocation,
                Invocation::Engine(EngineInvocation::Guard { .. })
            ) {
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
        &Invocation::Engine(EngineInvocation::Guard { pins, trust }),
        Limits::production(),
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
    let canonical = std::fs::canonicalize(config).unwrap_or_else(|_| config.to_path_buf());
    let config = canonical.as_path();
    let git = GitEnvironment::capture();
    for listing in [Listing::OwnFile, Listing::IncludingFile] {
        let invocation = Invocation::Engine(EngineInvocation::File {
            git: &git,
            path: config,
            listing,
        });
        let report = listing_with(&invocation, Limits::production(), &launch).map_err(|cause| {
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
