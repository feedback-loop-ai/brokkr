//! `brokkr queue dispatch` (decision 0110 rulings 3 to 6): the standing loop,
//! or one pass with `--once`, under the journal's dispatch lock, each run
//! it starts handed to this binary as `queue dispatch drive`, a process in a
//! session of its own; the driver itself; the bound's command; and the
//! holder's readout. The pass, the loop's logic, the binary's identity, the
//! driver's log and the driver's checks are brokkr-runtime's; this handler
//! resolves the journal, starts each driver's process, which needs one
//! call between fork and exec, keeps each driver's handle for the loop to
//! reap, supplies the loop's clock and its stop on SIGINT or SIGTERM, and
//! paints each line through [`Safe`](crate::render::Safe).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::store_target::journal::{resolve_run_backend, RunBackend};
use anyhow::{anyhow, Result};
use brokkr_runtime::argv::Executable;
use brokkr_runtime::dispatch::{
    self, Binary, Dispatcher, Exited, Seams, Spawn, SpawnFailed, Spawned, Stand, Tick,
};
use brokkr_runtime::{launch, Engine};
use brokkr_store::{Attribution, Claim, EntryId, Store};
use rustix::event::PollFlags;
use signal_hook::consts::{SIGINT, SIGTERM};

use super::delivery::operator_name;
use super::queue::{admission_target, on_this_host_with_secrets};
use crate::broker::ready;
use crate::cli_args::{DispatchArgs, DispatchCmd, DriveArgs, SetBoundArgs, StatusArgs};
use crate::{drive_to_end, open_journal, Access, Exit};

mod ports;
mod report;

/// The signals that stop the standing loop (decision 0110 ruling 5).
const STOPPING: [i32; 2] = [SIGINT, SIGTERM];

/// Run one `brokkr queue dispatch` command.
pub(crate) fn dispatch(
    workspace: &Path,
    args: DispatchArgs,
    out: &mut impl Write,
) -> Result<ExitCode> {
    match args.command {
        Some(DispatchCmd::Drive(args)) => drive(workspace, args),
        Some(DispatchCmd::SetBound(args)) => set_bound(workspace, args, out),
        Some(DispatchCmd::Status(args)) => status(workspace, args, out),
        None if args.once => once(workspace, args, out),
        None => standing(workspace, args, out),
    }
}

/// The boundary tool's search path every run this process starts reads,
/// as `brokkr run` hands it.
fn host_path() -> OsString {
    std::env::var_os("PATH").unwrap_or_default()
}

/// Borrow an invoking workspace's run state and keyed root for a dispatch pass.
fn as_workspace(
    local: &Option<(PathBuf, brokkr_hands::hands::Keyed)>,
) -> Option<brokkr_runtime::sweep::Workspace<'_>> {
    local
        .as_ref()
        .map(|(state, keyed)| (state.as_path(), keyed))
}

fn resolve_dispatch_port(
    workspace: &Path,
    store: Option<&str>,
    secrets_file: Option<&Path>,
    journal: &mut crate::cli_args::JournalArgs,
) -> Result<Option<crate::store_target::journal::PortTarget>> {
    match resolve_run_backend(
        workspace,
        store,
        journal.db.clone(),
        journal.realms.is_some(),
        secrets_file,
    )? {
        RunBackend::Port(target) => Ok(Some(target)),
        RunBackend::Sqlite(db) => {
            if let Some(db) = db {
                journal.db = Some(db);
            }
            Ok(None)
        }
    }
}

/// `brokkr queue dispatch --once`: take the journal's lock, run one pass whose
/// seams are this binary's identity and its driver's spawn, and paint the
/// pass's report. An ending exits non-zero.
fn once(workspace: &Path, mut args: DispatchArgs, out: &mut impl Write) -> Result<ExitCode> {
    if let Some(target) = resolve_dispatch_port(
        workspace,
        args.target.store.as_deref(),
        args.target.secrets_file.as_deref(),
        &mut args.target.journal,
    )? {
        return ports::once(&target, out);
    }
    let (journal, journals) = admission_target(workspace, args.target.journal)?;
    let (journal, binary, mut store, held) = taken(journal)?;
    let seams = Seams {
        stands: || binary.stands(),
        spawn: |spawn: &Spawn| driver(&binary, &journal, spawn).map(|child| spawned(&child)),
        claims: || true,
    };
    let passed = on_this_host_with_secrets(&journals, |host, host_secrets| {
        let local = super::sweep::workspace_state(workspace)?;
        let state = as_workspace(&local);
        Ok(dispatch::pass_in(
            &mut store,
            &held,
            host,
            host_path(),
            host_secrets,
            seams,
            state,
        ))
    })?;
    let (lines, exit) = match passed {
        Ok(passed) => (report::passed(&passed, &journal), Exit::Completed),
        Err(ended) => (report::ended(&ended, &journal), Exit::Failed),
    };
    out.write_all(lines.as_bytes())?;
    Ok(exit.into())
}

/// The journal named whole, since a driver runs in its entry's workspace;
/// this binary's identity, recorded before anything else is read; and the
/// journal's store with its dispatch lock taken.
fn taken(journal: PathBuf) -> Result<(PathBuf, Binary, Store, Dispatcher)> {
    let journal = dispatch::resolve_lock_root(&journal)?;
    let binary = Binary::started(&Executable::current())?;
    let mut store = open_journal(&journal, Access::Append)?;
    match dispatch::take_dispatch(&mut store)? {
        Ok(held) => Ok((journal, binary, store, held)),
        Err(refused) => Err(anyhow!(refused)),
    }
}

/// The drivers the standing loop spawned and has not reaped: each one's
/// run, claim and handle, by its pid.
type Drivers = BTreeMap<u32, (String, Claim, Child)>;

/// `brokkr queue dispatch`: the standing loop (decision 0110 ruling 5), a pass
/// every `--every` seconds, each tick's report painted as `--once` paints
/// it, then a line per driver reaped. The first SIGINT or SIGTERM stops it
/// once the entry in flight has its driver, and it exits zero; a second
/// ends the process at once. The drivers still running are named, never
/// signalled, and the ending's words come last. Output that cannot be
/// written fails the verb on every path: a tick's ends the loop with its
/// ending, and the last lines' is the verb's error.
fn standing(workspace: &Path, mut args: DispatchArgs, out: &mut impl Write) -> Result<ExitCode> {
    let every = Duration::from_secs(args.every);
    if let Some(target) = resolve_dispatch_port(
        workspace,
        args.target.store.as_deref(),
        args.target.secrets_file.as_deref(),
        &mut args.target.journal,
    )? {
        return ports::standing(every, &target, out);
    }
    let stop = stopping()?;
    let (journal, journals) = admission_target(workspace, args.target.journal)?;
    let (journal, binary, mut store, held) = taken(journal)?;
    let drivers = RefCell::new(Drivers::new());
    let mut spawn = |spawn: &Spawn| {
        let child = driver(&binary, &journal, spawn)?;
        let started = spawned(&child);
        drivers
            .borrow_mut()
            .insert(started.pid, (spawn.run.clone(), spawn.claim, child));
        Ok(started)
    };
    let mut report = |tick: Tick<'_>| {
        let lines = match tick {
            Tick::Passed(passed) => report::passed(passed, &journal),
            Tick::Reaped(reaped) => report::reaped(reaped, &journal),
        };
        // A driver's exit and a resume command are printed nowhere else:
        // an unwritable stdout ends the loop.
        out.write_all(lines.as_bytes())
    };
    let local = super::sweep::workspace_state(workspace)?;
    let state = as_workspace(&local);
    let stand = Stand {
        every,
        stands: &mut || binary.stands(),
        spawn: &mut spawn,
        stopped: &|| stop.asked(),
        now: &mut Instant::now,
        sleep: &mut |rest| nap(&stop, rest),
        reap: &mut || reaped(&mut drivers.borrow_mut()),
        report: &mut report,
        workspace: state,
    };
    let path = host_path();
    let stood = on_this_host_with_secrets(&journals, |host, host_secrets| {
        Ok(dispatch::stand(
            &mut store,
            &held,
            host,
            &path,
            host_secrets,
            stand,
        ))
    })?;
    let mut lines = report::running(&drivers.into_inner());
    let exit = match stood {
        Ok(dispatch::Stopped) => {
            lines.push_str(&report::stopped());
            Exit::Completed
        }
        Err(ended) => {
            lines.push_str(&report::ending(&ended.ending));
            Exit::Failed
        }
    };
    out.write_all(lines.as_bytes())?;
    Ok(exit.into())
}

/// The stop [`STOPPING`]'s signals ask: the flag each one's handler sets,
/// and the end of a socket pair each handler then writes a byte to, which
/// a [`nap`] waits on.
struct Stop {
    asked: Arc<AtomicBool>,
    woken: UnixStream,
}

impl Stop {
    /// A stop not yet asked, and the end its handlers write to.
    fn unasked() -> std::io::Result<(Stop, UnixStream)> {
        let (woken, waker) = UnixStream::pair()?;
        let asked = Arc::new(AtomicBool::new(false));
        Ok((Stop { asked, woken }, waker))
    }

    /// Whether a signal has asked the stop.
    fn asked(&self) -> bool {
        self.asked.load(Ordering::SeqCst)
    }
}

/// The stop the first of [`STOPPING`]'s signals asks, its handlers setting
/// a flag, then writing a byte that wakes a [`nap`], and nothing else. A
/// second while it is asked ends the process at once, exiting 128 plus the
/// signal's number: a crash, which the next dispatcher's reconciliation
/// settles (decision 0095 ruling 3).
fn stopping() -> Result<Stop> {
    let (stop, waker) = Stop::unasked()?;
    for signal in STOPPING {
        let asked = || Arc::clone(&stop.asked);
        signal_hook::flag::register_conditional_shutdown(signal, 128 + signal, asked())?;
        signal_hook::flag::register(signal, asked())?;
        signal_hook::low_level::pipe::register(signal, waker.try_clone()?)?;
    }
    Ok(stop)
}

/// Sleep `rest`, or less once `stop` is asked: a wait on the byte its
/// handlers write, so it wakes as the signal lands ([`nap_with`]).
fn nap(stop: &Stop, rest: Duration) {
    nap_with(
        rest,
        &|| stop.asked(),
        &mut Instant::now,
        &mut |left| ready(&stop.woken, PollFlags::IN, left),
        &mut std::thread::sleep,
    );
}

/// The longest a [`nap_with`] whose wait failed pauses before it looks at
/// the stop again.
const UNWAITABLE: Duration = Duration::from_secs(1);

/// Sleep `rest` by `now`'s clock, or less once `asked`: `wait` for the
/// time left, which says whether the stop's byte arrived. A wait that
/// times out early or that a signal interrupted waits again for the time
/// left, and one that finds the byte ends the sleep. One that fails
/// `pause`s the time left, at most [`UNWAITABLE`], and looks again, so the
/// loop keeps its pace and still sees the stop's flag.
fn nap_with(
    rest: Duration,
    asked: &dyn Fn() -> bool,
    now: &mut dyn FnMut() -> Instant,
    wait: &mut dyn FnMut(Duration) -> std::io::Result<bool>,
    pause: &mut dyn FnMut(Duration),
) {
    let until = now() + rest;
    loop {
        let left = until.saturating_duration_since(now());
        if asked() || left.is_zero() {
            return;
        }
        match wait(left) {
            Ok(true) => return,
            Ok(false) => {}
            Err(_) => pause(left.min(UNWAITABLE)),
        }
    }
}

/// Each driver in `drivers` that has exited, taken out of it without
/// waiting on any. A handle whose state does not read, as when SIGCHLD was
/// inherited ignored and the system reaped the driver itself, is taken out
/// too, with why: its run's journal says whether it needs a resume.
fn reaped(drivers: &mut Drivers) -> Vec<Exited> {
    let mut exited = Vec::new();
    drivers.retain(|pid, (run, claim, child)| {
        let exit = match child.try_wait() {
            Ok(None) => return true,
            Ok(Some(status)) => Ok(status),
            Err(error) => Err(error),
        };
        let (run, claim, pid) = (run.clone(), *claim, *pid);
        exited.push(Exited {
            run,
            claim,
            pid,
            exit,
        });
        false
    });
    exited
}

/// What the pass reads of a driver it started: its pid.
fn spawned(child: &Child) -> Spawned {
    Spawned { pid: child.id() }
}

/// The journal's flag of a driver's argv, attached to its value.
const DRIVE_DB: &str = "--db=";

/// The words after `brokkr` that drive the run linked under `claim`, but
/// for [`DRIVE_DB`] and its journal, which come last: the argv a driver is
/// started with and the command a report pastes are both made of them.
fn drive_words(claim: Claim) -> [String; 5] {
    let (entry, seq) = claim.parts();
    let (entry, claim) = (format!("--entry={entry}"), format!("--claim={seq}"));
    [
        "queue".into(),
        "dispatch".into(),
        "drive".into(),
        entry,
        claim,
    ]
}

/// The argv after this binary that drives `spawn`'s run.
fn drive_args(journal: &Path, spawn: &Spawn) -> Vec<OsString> {
    let mut args: Vec<OsString> = drive_words(spawn.claim).map(OsString::from).into();
    let mut db = OsString::from(DRIVE_DB);
    db.push(journal.as_os_str());
    args.push(db);
    args
}

/// Start `spawn`'s driver (decision 0110 ruling 3): `binary` as `dispatch
/// drive` of the run, in its entry's workspace, in a session of its own,
/// its stdin `/dev/null` and its stdout and stderr the run's log, with this
/// process's environment and no other descriptor of it. A spawn that fails
/// is reported, and its run is never spawned again.
fn driver(binary: &Binary, journal: &Path, spawn: &Spawn) -> Result<Child, SpawnFailed> {
    let log = dispatch::driver_log(journal, &spawn.run).map_err(refused)?;
    let errors = log.try_clone().map_err(refused)?;
    let cwd = dispatch::workspace(journal, spawn.entry).map_err(refused)?;
    let mut command = Command::new(binary.path());
    (command.args(drive_args(journal, spawn)))
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(errors);
    // SAFETY: `lead` runs between fork and exec, and makes one system call
    // and allocates nothing.
    unsafe { command.pre_exec(lead) };
    command.spawn().map_err(refused)
}

/// A driver's spawn refused, in the refusal's own words.
fn refused(error: impl std::fmt::Display) -> SpawnFailed {
    SpawnFailed::Refused(error.to_string())
}

/// Run in each driver between its fork and its exec: lead a session of
/// its own, so a signal to the dispatcher's session or group never reaches
/// it. The driver is not made a subreaper. Async-signal-safe: one system
/// call, and an error that allocates nothing. `tests` plays it in a child
/// that exits normally, since what it covers is lost at the exec.
fn lead() -> std::io::Result<()> {
    rustix::process::setsid()?;
    Ok(())
}

/// `brokkr queue dispatch drive`: resume the run `entry` is linked to under
/// `claim`, once its `spawn` row has landed, rebuilt from the entry's
/// payload as the start rebuilt it, and drive it as `brokkr resume
/// --no-view` does. Refused, writing nothing, otherwise.
fn drive(
    workspace: &Path,
    DriveArgs {
        mut target,
        entry,
        claim,
    }: DriveArgs,
) -> Result<ExitCode> {
    if let Some(target) = resolve_dispatch_port(
        workspace,
        target.store.as_deref(),
        target.secrets_file.as_deref(),
        &mut target.journal,
    )? {
        return ports::drive(&target, entry, claim);
    }
    let journal = target.journal.journal(workspace)?;
    let (request, run) = dispatch::driven(&journal, EntryId(entry), claim, host_path())?;
    let mut engine = launch::resume(request, &run)?;
    drive_to_end(&mut engine, None, Engine::drive)
}

/// `brokkr queue dispatch set-bound`: the journal's bound on counted refusals,
/// set as the operator's journaled command.
fn set_bound(
    workspace: &Path,
    SetBoundArgs {
        bound,
        reason,
        journal,
    }: SetBoundArgs,
    out: &mut impl Write,
) -> Result<ExitCode> {
    let mut store = open_journal(&journal.journal(workspace)?, Access::Append)?;
    let operator = operator_name();
    let by = Attribution {
        operator: &operator,
        reason: &reason,
    };
    store.set_dispatch_bound(bound, by)?;
    writeln!(out, "bound: {bound} counted refusals hold an entry")?;
    Ok(Exit::Completed.into())
}

/// `brokkr queue dispatch status`: the journal opened read-only, its latest
/// holder, whether its lock is held now, its bound and what a dispatcher
/// left unsettled. Writes and migrates nothing.
fn status(
    workspace: &Path,
    StatusArgs { journal }: StatusArgs,
    out: &mut impl Write,
) -> Result<ExitCode> {
    let journal = journal.journal(workspace)?;
    let store = open_journal(&journal, Access::Read)?;
    let holder = store.dispatch_holder()?;
    let held = dispatch::dispatched(&journal);
    let bound = store.dispatch_bound()?;
    let unspawned = store.queue_unspawned()?;
    let lines = report::status(held, holder.as_ref(), bound, &unspawned);
    out.write_all(lines.as_bytes())?;
    Ok(Exit::Completed.into())
}

#[cfg(test)]
mod tests;
