//! Doctor's version probes on the host: a tool asked `--version`, with a
//! bound on how long it may take and on what it may leave behind (#1137).
//!
//! A probe runs the tool in a process group of its own with stdin null,
//! and waits at most [`VERSION_BOUND`] for it to exit. Then, while the
//! leader is still unreaped, the whole group is killed, whether the tool
//! answered or not, and so is the leader, in case it left the group; the
//! leader is then reaped within [`SETTLE`], and by the same settle the
//! kernel must answer that the group is gone ([`group_gone`]). After the
//! reap no signal but signal 0 is sent. A tool that never answers, or a shim
//! that resolves a tool to itself and forks without end, costs doctor the
//! bound and the settle and no more, and leaves no process of its group
//! behind it. A tool that did not answer within the bound, whose group
//! the kernel still holds a member of, or that was not reaped within the
//! settle, reads as one that gave no version.
//!
//! The kernel decides "gone", not a process table: under `hidepid` a
//! member that runs as another uid has no row in `/proc`. The probe reads
//! no table. `kill(-pgid, 0)` answers ESRCH only once no member of the
//! group lives, whoever it runs as and whatever a table shows; any other
//! answer, success or EPERM, is a member left.
//!
//! What a process group cannot do: a descendant that leaves the group
//! (`setsid`, `setpgid`) is out of the group kill's reach and survives it.
//! It may hold the tool's standard output or standard error open. Each
//! read ends at the bound all the same, whatever holds the pipe, so it
//! never holds doctor past the bound, and a tool whose output did not
//! close gave no version. A standard error still held says nothing.
//!
//! What a probe saw is a [`Probed`] (#515): a version only on exactly the
//! terms above, and otherwise the spawn's error, the leader's failing
//! status with the first line it wrote on standard error, a success that
//! printed no line, or no answer, so doctor can say which. A [`Probe`]
//! carries it with the file the probe spawned, which doctor names.
//!
//! SIGCHLD is at its default for a probe's life ([`ChildrenWaited`]), so
//! the kernel never reaps the leader itself: it stays the probe's zombie,
//! and its id the probe's, until doctor reaps it after both kills. A
//! host that refuses the default gets no probe: nothing is spawned, and
//! the tool gave no version. A disposition that could not be put back is
//! a line of doctor's report ([`restored`]). A leader that is no child to
//! wait for all the same (ECHILD) left no status to read, and its id may
//! already name another process: it is sent neither kill, and gave no
//! version.
//!
//! Every wait is polled by [`before`], which reads the clock before each
//! poll and again when the poll answers, so nothing first observed past a
//! deadline is accepted, however late a poll begun in time answers. The
//! one observation that vetoes rather than accepts, a leader that is no
//! child (ECHILD), is looked for once more just before the kills, whatever
//! the clock reads.

use std::ffi::OsStr;
use std::io::Read;
use std::os::fd::AsFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use brokkr_drivers::adapters::DshInvocation;
#[cfg(test)]
use brokkr_protocol::adapter_data::parse_observed_version;
use brokkr_protocol::adapter_data::ObservedVersionReader;
use rustix::event::PollFlags;
use rustix::fs::{access, Access};
use rustix::io::Errno;
use rustix::process::{
    kill_process, kill_process_group, test_kill_process_group, waitid, Pid, Signal, WaitId,
    WaitIdOptions,
};

use super::{safe_line, Report};
use crate::broker::ready;

/// How long doctor waits for a tool on the host to answer. A version
/// banner is milliseconds' work; a tool still running at this bound is
/// not going to answer.
pub(super) const VERSION_BOUND: Duration = Duration::from_secs(5);

/// How long doctor waits, after the kill, for the killed leader to be
/// reaped and the kernel to answer its group gone. A leader the kill
/// could not reach is left unreaped past it.
const SETTLE: Duration = Duration::from_secs(1);

/// The most of a tool's output a probe keeps: the report keeps one line,
/// and a tool that writes without end costs no more than this. What it
/// writes past the cap is read and discarded, so its pipe never ends it.
const READ_CAP: usize = 4096;

/// How often the wait looks whether the tool has exited.
const POLL: Duration = Duration::from_millis(10);

/// What a closed stdout pipe carried: the first [`READ_CAP`] bytes for
/// terminal-safe display, and the version token streamed across every raw byte
/// of stdout by [`ObservedVersionReader`].
#[derive(Debug, PartialEq, Eq)]
struct StdoutCapture {
    head: Vec<u8>,
    token: Option<String>,
}

/// What a `--version` probe answered: the terminal-safe first line for display
/// (unchanged from `safe_line`, so non-provider rows keep byte-for-byte
/// identical output) and the version token streamed from the probe's complete
/// raw stdout bytes by [`ObservedVersionReader`] (#1240).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct VersionAnswer {
    pub(super) display: String,
    pub(super) token: Option<String>,
}

impl VersionAnswer {
    fn from_capture(capture: StdoutCapture) -> Self {
        Self {
            display: safe_line(&capture.head),
            token: capture.token,
        }
    }

    #[cfg(test)]
    pub(super) fn from_bytes(stdout: &[u8]) -> Self {
        Self {
            display: safe_line(stdout),
            token: parse_observed_version(stdout),
        }
    }
}

#[cfg(test)]
impl From<&str> for VersionAnswer {
    fn from(raw: &str) -> Self {
        Self::from_bytes(raw.as_bytes())
    }
}

#[cfg(test)]
impl From<String> for VersionAnswer {
    fn from(raw: String) -> Self {
        Self::from_bytes(raw.as_bytes())
    }
}

/// What one probe saw of a tool (#515). `V` is its version: the answered
/// display line and raw-byte token, or the bytes the tool wrote where a test
/// reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Probed<V = VersionAnswer> {
    /// It exited 0 within the bound, its output closed, it was reaped and
    /// its group answered gone within the settle, and it said this.
    Answered(V),
    /// As [`Probed::Answered`], but the line it printed is empty.
    Silent,
    /// The spawn failed, and no file of that name is there ([`there`]).
    NotFound,
    /// The spawn failed with this error where a file is there: ENOENT
    /// included, where its `#!` interpreter is not ([`spawned`]).
    Unstarted(String),
    /// SIGCHLD's default was refused, so nothing was spawned.
    NotAsked,
    /// As [`Probed::Answered`], but its status was not success: how it
    /// ended, and the first line of its standard error through `Safe`,
    /// empty when it wrote none.
    Exited { ended: Ended, said: String },
    /// Anything else: the bound passed, the output did not close, the
    /// group was not gone or the status not read by the settle, or the
    /// leader was reaped by someone else.
    Unanswered,
}

/// How a leader whose status was read and is not success ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ended {
    /// It exited with this code.
    Code(i32),
    /// This signal ended it.
    Signal(i32),
}

impl Ended {
    /// How `status` ended. The reap asks for no stopped child, so a
    /// status with no exit code is a signalled one.
    fn of(status: ExitStatus) -> Ended {
        match status.code() {
            Some(code) => Ended::Code(code),
            None => Ended::Signal(libc::WTERMSIG(status.into_raw())),
        }
    }
}

impl<V> Probed<V> {
    /// The version, only where the tool answered with one.
    pub(super) fn answer(self) -> Option<V> {
        match self {
            Probed::Answered(version) => Some(version),
            Probed::Silent
            | Probed::NotFound
            | Probed::Unstarted(_)
            | Probed::NotAsked
            | Probed::Exited { .. }
            | Probed::Unanswered => None,
        }
    }
}

impl Probed {
    /// The version as [`tool_version`] gives it: an empty line where the
    /// tool answered with none, and `None` where it did not answer.
    pub(super) fn version(&self) -> Option<String> {
        let silent = (*self == Probed::Silent).then(String::new);
        self.clone()
            .answer()
            .map(|answer| answer.display)
            .or(silent)
    }
}

/// What one probe saw, and the file it spawned to see it (#515): the
/// path a found line names. `None` where nothing was spawned by a path:
/// `execvp`'s own search spawned it, or nothing was spawned at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Probe {
    pub(super) probed: Probed,
    pub(super) at: Option<PathBuf>,
}

impl From<Probed> for Probe {
    fn from(probed: Probed) -> Probe {
        Probe { probed, at: None }
    }
}

impl Probe {
    /// [`Probed::version`].
    pub(super) fn version(&self) -> Option<String> {
        self.probed.version()
    }
}

pub(super) fn tool_version(program: &str) -> Option<String> {
    tool_probed(program).version()
}

/// What `program` did when doctor asked its version (#515), looked up on
/// `PATH` ([`probed_on`]).
pub(super) fn tool_probed(program: &str) -> Probe {
    let path = std::env::var_os("PATH");
    probed_on(program, path.as_deref())
}

/// [`tool_probed`], with `program` looked up on `search`.
pub(super) fn probed_on(program: &str, search: Option<&OsStr>) -> Probe {
    // POSIX `sh` has no portable `--version`; dash exits 2 for it even
    // though the executable is healthy. The exec adapter needs presence,
    // not a shell brand, so probe the one operation every `sh` promises.
    let sh = program == "sh";
    let args: &[&str] = match sh {
        true => &["-c", "printf 'POSIX shell'"],
        false => &["--version"],
    };
    let read: fn(StdoutCapture) -> VersionAnswer = match sh {
        true => |out| VersionAnswer {
            display: String::from_utf8_lossy(&out.head).into(),
            token: None,
        },
        false => VersionAnswer::from_capture,
    };
    let line = |out: StdoutCapture| (!out.head.is_empty()).then(|| read(out));
    let mut at = None;
    let spawn = || spawned(program, search, args, &mut at);
    let probed = probed_by(spawn, VERSION_BOUND, &mut sent, disposed, line);
    Probe { probed, at }
}

/// The child spawned for `program` with `args`, and in `at` the file it
/// is, searched for as `execvp` searches. Each file of that name on
/// `search` that this user may execute ([`candidates`]) is spawned in
/// turn by its path, with `program` as its argv[0]. A spawn that fails
/// with an error [`passed_over`] holds (ENOENT where its `#!` interpreter
/// or its loader is missing, EACCES where its exec is denied) goes on to
/// the next, as `execvp` does: no child exists after a failed spawn, so
/// nothing is killed, settled or reaped twice. The first whose spawn does
/// anything else is the one spawned and named; when every one failed so,
/// it could not be started, and the one [`reported`] is named. With no
/// candidate, `program` is spawned as it is: a path is its own file, and
/// a name keeps `execvp`'s own search, naming no file. Its failed spawn
/// could not start it only where a file of that name is [`there`], and
/// is otherwise not found, whatever the errno ([`unspawned`]).
fn spawned<V>(
    program: &str,
    search: Option<&OsStr>,
    args: &[&str],
    at: &mut Option<PathBuf>,
) -> Result<Child, Probed<V>> {
    let command = |file: &Path| {
        let mut command = Command::new(file);
        command.arg0(program).args(args);
        command
    };
    let mut unstarted = None;
    for candidate in candidates(program, search) {
        match spawn(&mut command(&candidate)) {
            Err(error) if passed_over(&error) => {
                unstarted = Some(reported(unstarted, (candidate, error)));
            }
            spawned => {
                *at = Some(candidate);
                return spawned.map_err(|error| Probed::Unstarted(error.to_string()));
            }
        }
    }
    if let Some((candidate, error)) = unstarted {
        *at = Some(candidate);
        return Err(Probed::Unstarted(error.to_string()));
    }
    *at = program.contains('/').then(|| PathBuf::from(program));
    let spawned = spawn(&mut command(Path::new(program)));
    spawned.map_err(|error| unspawned(error, there(program, search)))
}

/// Whether a regular file `program` names is there, after links: the
/// file a path names, and for a name one of that name in some entry of
/// `search`, split as [`candidates`] splits it. A directory is no file,
/// and neither is one this user cannot stat.
fn there(program: &str, search: Option<&OsStr>) -> bool {
    if program.contains('/') {
        return file(Path::new(program));
    }
    (search.into_iter().flat_map(std::env::split_paths)).any(|dir| file(&dir.join(program)))
}

/// The errors after which glibc's `execvpe` (posix/execvpe.c) tries the
/// next file on PATH; any other ends its search there.
const PASSED_OVER: [Errno; 6] = [
    Errno::ACCESS,
    Errno::NOENT,
    Errno::STALE,
    Errno::NOTDIR,
    Errno::NODEV,
    Errno::TIMEDOUT,
];

/// Whether a candidate whose spawn failed with `error` is passed over for
/// the next, as `execvp` passes it over ([`PASSED_OVER`]).
fn passed_over(error: &std::io::Error) -> bool {
    Errno::from_io_error(error).is_some_and(|errno| PASSED_OVER.contains(&errno))
}

/// A candidate and the error its spawn failed with.
type Failed = (PathBuf, std::io::Error);

/// Which failed candidate a walk in which every spawn failed reports, of
/// `kept` (the earlier ones' choice) and `failed` (the next): the first
/// that failed with EACCES, as `execvpe` reports EACCES when any file
/// gave it, and otherwise the first.
fn reported(kept: Option<Failed>, failed: Failed) -> Failed {
    let denied = |error: &std::io::Error| Errno::from_io_error(error) == Some(Errno::ACCESS);
    match kept {
        Some(kept) if denied(&kept.1) || !denied(&failed.1) => kept,
        _ => failed,
    }
}

/// What a spawn that failed with `error` saw, where `there` says whether
/// a file of the name it spawned is [`there`]: it could not be started
/// only where one is, a file whose `#!` interpreter is missing (ENOENT)
/// included, and otherwise it is not found, whatever the errno (EACCES
/// from a directory this user may not search, ENOTDIR from a file listed
/// as one).
fn unspawned<V>(error: std::io::Error, there: bool) -> Probed<V> {
    match there {
        true => Probed::Unstarted(error.to_string()),
        false => Probed::NotFound,
    }
}

/// `command` spawned as a probe spawns it: stdin null, both outputs
/// piped, in a process group of its own.
fn spawn(command: &mut Command) -> std::io::Result<Child> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
}

/// The version of a SELECTED executable, asked as native asks it: the
/// candidate the seam's search found, under the name it was looked up
/// by. Probing the canonical target instead reported `env`'s version for
/// a `dsh` symlinked to it, where native exits 1 on the name mismatch
/// (review of run `124cca78`, R2). Nothing is searched for again: the
/// invocation's program is a path.
pub(super) fn invocation_version(invocation: &DshInvocation) -> Option<VersionAnswer> {
    let mut command = invocation.command();
    command.arg("--version");
    let read =
        |out: StdoutCapture| (!out.head.is_empty()).then(|| VersionAnswer::from_capture(out));
    probed_with(command, VERSION_BOUND, &mut sent, disposed, read).answer()
}

/// What `command` wrote on its standard output (capped to [`READ_CAP`]), with
/// every kill and every question about the group put to `call`, and SIGCHLD's
/// disposition set through `set`. A default that `set` refuses spawns nothing.
#[cfg(test)]
fn answered_with(
    command: Command,
    bound: Duration,
    call: &mut Calls<'_>,
    set: Sigaction,
) -> Option<Vec<u8>> {
    probed_with(command, bound, call, set, |out| Some(out.head)).answer()
}

/// What `command` did, probed with every kill and group question put to `call`
/// and SIGCHLD set through `set`, with its captured stdout read by `read`:
/// `None` from `read` is a silent tool. A default that `set` refuses spawns
/// nothing.
fn probed_with<V>(
    mut command: Command,
    bound: Duration,
    call: &mut Calls<'_>,
    set: Sigaction,
    read: impl FnOnce(StdoutCapture) -> Option<V>,
) -> Probed<V> {
    let spawned = || spawn(&mut command).map_err(|error| unspawned(error, false));
    probed_by(spawned, bound, call, set, read)
}

/// What the child `spawn` gives did, probed as [`probed_with`] probes it;
/// `spawn` runs only once SIGCHLD's default is held, and a default that `set`
/// refuses spawns nothing.
fn probed_by<V>(
    spawn: impl FnOnce() -> Result<Child, Probed<V>>,
    bound: Duration,
    call: &mut Calls<'_>,
    set: Sigaction,
    read: impl FnOnce(StdoutCapture) -> Option<V>,
) -> Probed<V> {
    let Some(_waited) = ChildrenWaited::held(set) else {
        return Probed::NotAsked;
    };
    let deadline = Instant::now() + bound;
    match spawn() {
        Ok(child) => settled_with(child, deadline, call, read),
        Err(unspawned) => unspawned,
    }
}

/// Each file `execvp` may run for `binary` on `search`, in its order:
/// every regular file of that name this user may execute. A binary that
/// names a path is not searched for, and has none. `boundary::on_path`
/// asks no execute permission, so it is asked here.
pub(super) fn candidates<'a>(
    binary: &'a str,
    search: Option<&'a OsStr>,
) -> impl Iterator<Item = PathBuf> + 'a {
    let search = search.filter(|_| !binary.contains('/'));
    (search.into_iter().flat_map(std::env::split_paths))
        .map(move |dir| dir.join(binary))
        .filter(|candidate| executable(candidate))
}

/// A regular file, after links, that this user may execute: `execvp`
/// skips one whose execute bit is someone else's.
fn executable(candidate: &Path) -> bool {
    file(candidate) && access(candidate, Access::EXEC_OK).is_ok()
}

/// A regular file, after links, that this user may stat.
fn file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// What the spawned `child` did by `deadline`, once its group and it are
/// killed and it is reaped. Both kills are sent before the reap, while
/// the leader is unreaped and its zombie pins the group's id, so neither
/// lands on a recycled id; a leader the probe cannot wait for is sent
/// neither. After the reap the group is only asked ([`group_gone`]).
///
/// One group kill is enough, so it is not repeated: once the kernel has
/// delivered SIGKILL to a group, no member of it can fork a new one. A
/// member doctor may not signal (EPERM) is not killed, keeps the group,
/// and so the read is unanswered: fail-closed. Its standard error is read
/// only once all of that is settled, so it moves no kill.
fn settled_with<V>(
    mut child: Child,
    deadline: Instant,
    call: &mut Calls<'_>,
    read: impl FnOnce(StdoutCapture) -> Option<V>,
) -> Probed<V> {
    let out = drained(child.stdout.take(), deadline, kept_stdout);
    let err = drained(child.stderr.take(), deadline, kept);
    let exited = match exited_by(&child, deadline) {
        Leader::Reaped => return Probed::Unanswered,
        Leader::Exited => true,
        Leader::Running => false,
    };
    let left = deadline.saturating_duration_since(Instant::now());
    let output = exited.then(|| out.recv_timeout(left).ok()).flatten();
    let leader = Pid::from_child(&child);
    // One last look just before the kills, whatever the clock reads: a
    // leader that is no child to wait for is sent neither, even when its
    // ECHILD was first seen past the deadline, which `before` refuses.
    if seen(leader) == Some(Leader::Reaped) {
        return Probed::Unanswered;
    }
    // Neither kill's own answer is read: the bounded reap shows whether
    // the leader ended, and the kernel's answer whether the group did.
    call(Call::KillGroup, leader).ok();
    call(Call::KillLeader, leader).ok();
    let settle = Instant::now() + SETTLE;
    // The group is asked after every reap, whatever the leader's status,
    // so a killed group's end is observed on the timed-out path too.
    let status = reaped(&mut child, settle);
    let gone = status.is_some() && group_gone(leader, settle, call);
    match (output, status.filter(|_| gone)) {
        (Some(Answer::Closed(bytes)), Some(status)) if status.success() => {
            read(bytes).map_or(Probed::Silent, Probed::Answered)
        }
        (Some(Answer::Closed(_)), Some(status)) => Probed::Exited {
            ended: Ended::of(status),
            said: said(err, deadline),
        },
        (Some(Answer::Expired) | None, _) | (_, None) => Probed::Unanswered,
    }
}

/// The first line a tool that failed wrote on its standard error, through
/// `Safe`; empty when it wrote none, or its pipe was still held open at
/// `deadline`. Its group is gone by now, so only a descendant that left
/// the group can hold the pipe, and only to `deadline`.
fn said(err: Receiver<Answer>, deadline: Instant) -> String {
    let left = deadline.saturating_duration_since(Instant::now());
    match err.recv_timeout(left) {
        Ok(Answer::Closed(bytes)) => safe_line(&bytes),
        Ok(Answer::Expired) | Err(_) => String::new(),
    }
}

/// What a probe asks of the kernel about the group its leader leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    /// SIGKILL to every member of the group.
    KillGroup,
    /// SIGKILL to the leader by its pid, in case it left the group.
    KillLeader,
    /// `kill(-pgid, 0)`: does any member of the group live?
    AskGroup,
}

/// The closure seam a probe's calls go through ([`answered_with`]).
type Calls<'a> = dyn FnMut(Call, Pid) -> rustix::io::Result<()> + 'a;

/// `call` made of the kernel, for the group `leader` leads.
fn sent(call: Call, leader: Pid) -> rustix::io::Result<()> {
    match call {
        Call::KillGroup => kill_process_group(leader, Signal::KILL),
        Call::KillLeader => kill_process(leader, Signal::KILL),
        Call::AskGroup => test_kill_process_group(leader),
    }
}

/// Is the group `group` gone by `until`, by the kernel's own answer? It is
/// asked only once its leader is reaped, so no zombie leader answers for
/// it, and only with signal 0, which delivers nothing. ESRCH within the
/// settle is gone. Any other answer, success or EPERM, is a member left,
/// whether a table could see it or not, and at the settle's end the group
/// is not gone.
///
/// Why it sends no kill: the group's id is pinned only while the leader
/// is unreaped, as the engine's process tree rules (process/tree.rs,
/// lines 8 to 13: the group is signalled only while the leader is
/// unreaped, never a signal to a stranger). Once the leader is reaped, a
/// success or an EPERM pins the id only at the moment it is given: the
/// last member may end, and the id be handed to a new group, before the
/// next call. A kill then would reach a stranger; signal 0 harms none.
fn group_gone(group: Pid, until: Instant, call: &mut Calls<'_>) -> bool {
    let gone = before(until, |left| {
        let gone = call(Call::AskGroup, group) == Err(Errno::SRCH);
        napped(gone.then_some(()), left)
    });
    gone.is_some()
}

/// What `observe` first answers before `until`; `None` once the clock
/// reads `until`. The clock is read before each poll, so no poll begins
/// past the deadline, the rule of the tests' `exited_before`
/// (tests/support/reaped.rs), and again when a poll answers, so an
/// observation a poll begun in time first makes past the deadline is not
/// accepted either. Each poll is given what is left of the bound.
fn before<T>(until: Instant, mut observe: impl FnMut(Duration) -> Option<T>) -> Option<T> {
    loop {
        let left = until.checked_duration_since(Instant::now());
        if let Some(seen) = observe(left.filter(|left| !left.is_zero())?) {
            return (Instant::now() < until).then_some(seen);
        }
    }
}

/// `seen`, after a nap of at most `left` when there is nothing yet: the
/// pause between two polls that do not block.
fn napped<T>(seen: Option<T>, left: Duration) -> Option<T> {
    if seen.is_none() {
        std::thread::sleep(POLL.min(left));
    }
    seen
}

/// SIGCHLD held at its default disposition while a probe runs, and the
/// disposition it replaced put back once the last probe holding it ends.
/// Under SIGCHLD ignored the kernel reaps an exited child itself, and its
/// id is free at once; at the default, a leader stays the probe's zombie
/// until doctor reaps it, so no kill reaches a recycled id. The count lets
/// probes on several threads share the one process-wide disposition.
struct ChildrenWaited {
    /// How the disposition is put back.
    set: Sigaction,
}

/// The closure seam SIGCHLD's disposition is set through: it sets the one
/// given and answers the one it replaced. [`disposed`] on the host.
type Sigaction = fn(&Disposition) -> std::io::Result<Disposition>;

/// What the held [`ChildrenWaited`] share.
struct Waited {
    /// How many are held.
    held: usize,
    /// The disposition the first of them replaced.
    replaced: Option<Disposition>,
    /// Why the last to end could not put it back, until it is reported.
    unrestored: Option<std::io::Error>,
}

static WAITED: Mutex<Waited> = Mutex::new(Waited {
    held: 0,
    replaced: None,
    unrestored: None,
});

/// The shared [`Waited`], whatever a panicking holder left it.
fn waited() -> MutexGuard<'static, Waited> {
    WAITED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A SIGCHLD disposition, as `sigaction` reads and sets it.
struct Disposition(libc::sigaction);

impl ChildrenWaited {
    /// The default held, or `None` when `set` refused it: the probe then
    /// spawns nothing and gives no version (fail-closed), since a leader
    /// the kernel may reap itself could hand its id to a stranger.
    fn held(set: Sigaction) -> Option<ChildrenWaited> {
        let mut waited = waited();
        if waited.held == 0 {
            waited.replaced = Some(set(&defaulted()).ok()?);
        }
        waited.held += 1;
        Some(ChildrenWaited { set })
    }
}

impl Drop for ChildrenWaited {
    fn drop(&mut self) {
        let mut waited = waited();
        waited.held -= 1;
        if waited.held == 0 {
            let restored = waited.replaced.take().map(|prior| (self.set)(&prior));
            if let Some(Err(error)) = restored {
                waited.unrestored = Some(error);
            }
        }
    }
}

/// `report`, with one warning when a probe could not put back the SIGCHLD
/// disposition it replaced; the failure is reported once.
pub(super) fn restored(mut report: Report) -> Report {
    if let Some(error) = waited().unrestored.take() {
        let detail = format!("a version probe could not put back its disposition: {error}");
        report.warn("SIGCHLD", detail);
    }
    report
}

/// SIGCHLD's default disposition: no handler, no flags, an empty mask.
fn defaulted() -> Disposition {
    // SAFETY: `sigaction` is plain data, and all zeroes is SIG_DFL with
    // no flags and an empty mask on Linux and macOS.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = libc::SIG_DFL;
    Disposition(action)
}

/// Set SIGCHLD to `to`, answering the disposition it replaced, or the
/// error the host refused the call with.
fn disposed(to: &Disposition) -> std::io::Result<Disposition> {
    let mut prior = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: `to` is a whole action, and `prior` is memory sized for one
    // and zeroed, so it is initialised whatever the call does.
    unsafe {
        let set = libc::sigaction(libc::SIGCHLD, &to.0, prior.as_mut_ptr());
        let error = std::io::Error::last_os_error();
        (set == 0)
            .then_some(Disposition(prior.assume_init()))
            .ok_or(error)
    }
}

/// The leader's status, once it is reaped by `until`; `None` when it is
/// not, so a leader the kill could not reach never holds doctor past it.
fn reaped(child: &mut Child, until: Instant) -> Option<ExitStatus> {
    before(until, |left| napped(child.try_wait().ok().flatten(), left))
}

/// How a probe's read of the tool's output ended. Only a closed read is
/// a version.
#[derive(Debug, PartialEq, Eq)]
enum Answer<T = Vec<u8>> {
    /// Every holder closed the pipe: what the reader collected from it.
    Closed(T),
    /// The deadline passed with the pipe still open, or a read failed.
    Expired,
}

/// How `pipe` ended by `deadline`, read on a thread of its own so the
/// wait keeps its bound.
fn drained<P, T>(
    pipe: Option<P>,
    deadline: Instant,
    read: fn(P, Instant) -> Answer<T>,
) -> Receiver<Answer<T>>
where
    P: Read + AsFd + Send + 'static,
    T: Send + 'static,
{
    let (sender, received) = channel();
    std::thread::spawn(move || {
        let answer = pipe.map_or(Answer::Expired, |pipe| read(pipe, deadline));
        sender.send(answer).ok();
    });
    received
}

/// Read `pipe` until its end or `deadline`, feeding each chunk to `on_chunk`
/// with bounded memory. A read waits only on what poll finds ready, so a pipe
/// that a descendant outside the group holds open ends the read at the
/// deadline, expired, and a close first seen at or past the deadline is
/// expired too ([`before`]).
fn read_pipe<S>(
    mut pipe: impl Read + AsFd,
    deadline: Instant,
    mut state: S,
    mut on_chunk: impl FnMut(&mut S, &[u8]),
) -> Answer<S> {
    let mut chunk = [0; READ_CAP];
    let ended = before(deadline, |left| {
        if !ready(&pipe, PollFlags::IN, left).unwrap_or(false) {
            return None;
        }
        match pipe.read(&mut chunk) {
            Ok(0) => Some(Answer::Closed(())),
            Err(_) => Some(Answer::Expired),
            Ok(read) => {
                on_chunk(&mut state, &chunk[..read]);
                None
            }
        }
    });
    match ended {
        Some(Answer::Closed(())) => Answer::Closed(state),
        Some(Answer::Expired) | None => Answer::Expired,
    }
}

fn append_capped(bytes: &mut Vec<u8>, chunk: &[u8]) {
    let room = READ_CAP - bytes.len();
    bytes.extend_from_slice(&chunk[..chunk.len().min(room)]);
}

/// Read `pipe` until its end or `deadline`, keeping the first [`READ_CAP`]
/// bytes and discarding the rest.
fn kept(pipe: impl Read + AsFd, deadline: Instant) -> Answer {
    read_pipe(pipe, deadline, Vec::new(), append_capped)
}

/// Read a probe's stdout pipe until its end or `deadline`, keeping the first
/// [`READ_CAP`] bytes for display while streaming every raw byte through
/// [`ObservedVersionReader`] so doctor reads the exact same token as the
/// drivers regardless of output length (#1240).
fn kept_stdout(pipe: impl Read + AsFd, deadline: Instant) -> Answer<StdoutCapture> {
    let state = (Vec::new(), ObservedVersionReader::new());
    match read_pipe(pipe, deadline, state, |state, chunk| {
        append_capped(&mut state.0, chunk);
        state.1.push(chunk);
    }) {
        Answer::Closed((head, reader)) => Answer::Closed(StdoutCapture {
            head,
            token: reader.finish(),
        }),
        Answer::Expired => Answer::Expired,
    }
}

/// What the wait saw of the probe's leader by its deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leader {
    /// It exited and is unreaped, so its group id is still the probe's.
    Exited,
    /// It still runs.
    Running,
    /// It is no child doctor can wait for (ECHILD): something reaped it
    /// first, and its id may already be another process's.
    Reaped,
}

/// What `child` did by `deadline`, observed with `WNOWAIT`, so an exited
/// leader stays unreaped and its group id stays the probe's until the
/// kill.
fn exited_by(child: &Child, deadline: Instant) -> Leader {
    let leader = Pid::from_child(child);
    let exited = before(deadline, |left| napped(seen(leader), left));
    exited.unwrap_or(Leader::Running)
}

/// What one `WNOWAIT` poll sees of `leader` now, leaving it unreaped:
/// exited, no child to wait for, or nothing yet.
fn seen(leader: Pid) -> Option<Leader> {
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(leader), options) {
        Ok(Some(_)) => Some(Leader::Exited),
        Err(Errno::CHILD) => Some(Leader::Reaped),
        Ok(None) | Err(_) => None,
    }
}

#[cfg(test)]
pub(super) mod tests;
