//! The one dsh invocation's lifecycle (#896): its spawn, fold, startup
//! report and commit promotion, moved out of `adapters.rs` when the
//! composed-tree and activation checks grew it past its measured ceiling.

use super::*;
use crate::transcript::DshHome;

/// Every dsh child's fixed environment: unsigned commits (CONTRIBUTING),
/// with any numbered git config group the engine inherited closed (#1109),
/// under the host's identity (decision 0043 ruling 6), and an engine-only
/// home (U1c2). Shared by version probes and session processes (#1240 H1).
pub(super) fn dsh_child_env_for<'a>(
    home: &'a DshHome,
    facts: &'a GitFacts,
    git_config: Option<&'a str>,
) -> Vec<(&'a str, &'a str)> {
    use crate::hands::environment::{inherited_git_group_closed, seat_git_environment};
    let (key, plain) = seat_git_environment();
    let mut env = vec![
        inherited_git_group_closed(),
        (key, git_config.unwrap_or(plain)),
    ];
    env.extend(home.child_home().map(|home| ("DSH_HOME", home)));
    for (key, value) in &facts.identity {
        env.push((key, value));
    }
    env
}

/// Launch input plus driver context passed into `dsh_launch_with` without
/// widening its parameter count (decision 0071 ruling 10).
pub(super) struct DshLaunchInput<'a> {
    pub(super) input: &'a Value,
    pub(super) bindings: &'a [secret::BoundSecret],
    pub(super) probe: bool,
}

impl<'a> From<&'a Value> for DshLaunchInput<'a> {
    fn from(input: &'a Value) -> Self {
        Self {
            input,
            bindings: &[],
            probe: false,
        }
    }
}

/// The per-invocation transcript fold state both dsh routes share, as one
/// parameter object so a drain call is never a seven-argument list.
pub(super) struct DshFoldState<'a> {
    pub(super) tail: &'a mut DshTail,
    pub(super) turns: &'a mut u64,
    pub(super) session_meta: &'a mut Map<String, Value>,
    pub(super) probe: &'a mut ProbeAnswer,
}

impl DshFoldState<'_> {
    /// Fold whatever the transcript has appended through the invocation's
    /// one probe bound, and return the pre-session refusal it read, if
    /// any. Both routes share this so a pass cannot differ from the other
    /// in which boundary it reads, which refusal it types or which answer
    /// it admits.
    pub(super) fn drain(
        &mut self,
        launch: &DshLaunch,
        watch: Option<&DshRootWatch>,
        bindings: &[secret::BoundSecret],
        emit: &mut impl FnMut(&Emitted),
    ) -> Option<PreSessionRefusal> {
        DshFold::new(
            self.tail,
            &launch.root,
            launch.first_seq,
            self.turns,
            self.session_meta,
            bindings,
            self.probe,
        )
        .targeting(
            watch.and_then(DshRootWatch::confirmed_session_id),
            watch.and_then(DshRootWatch::confirmed_file),
        )
        .drain(emit)
    }
}

/// What a finished attempt leaves: the hands startup gate's ruling on
/// it, then the seat's commits promoted out of the private store. Every
/// refusal before the promotion keeps the store and names it (decision
/// 0054 ruling 5).
fn dsh_promoted(
    attempt: Result<DshRun, String>,
    hands: Option<dsh_hands::Hands>,
    staged: Option<(String, dsh_sandbox::GitScope, dsh_sandbox::SeatGitStore)>,
) -> Result<Invocation, String> {
    let DshRun {
        mut invocation,
        startup,
    } = match attempt {
        Ok(run) => run,
        Err(problem) => return Err(dsh_failure_before_promotion(problem, staged)),
    };
    if let Some(hands) = hands {
        if let Err(refusal) =
            dsh_hands::startup_gate(startup, &mut invocation.session_meta, hands.mode)
        {
            return Err(dsh_failure_before_promotion(refusal.to_string(), staged));
        }
    }
    // The seat wrote its objects and moved its branch inside the private
    // common directory the driver staged; the shared repository was
    // read-only to it throughout. This is where the ONE ref the worktree
    // owns crosses over, outside every box (decision 0054 ruling 5). A
    // promotion that cannot happen is a driver failure with the store's
    // path in it, never a silent loss of the seat's commits.
    if let Some((_, scope, store)) = staged {
        if let Some(promotion) = dsh_sandbox::promote_seat_commits(store, &scope)? {
            invocation.stderr.push_str(&promotion.summary());
            invocation.stderr.push('\n');
        }
    }
    Ok(invocation)
}

/// A checked DSH command together with its optional stdin prompt payload.
/// Cold and native-JSON routes carry `"-"` in `argv` and feed the prompt on
/// stdin so prompts over Linux's 128 KiB `MAX_ARG_STRLEN` limit succeed
/// (#1674); the historical `LegacyPlugin` route carries the prompt in `argv`
/// with `stdin: None`.
pub(crate) struct DshCommand {
    pub(crate) argv: Vec<String>,
    pub(crate) stdin: Option<String>,
}

impl DshCommand {
    pub(crate) fn new(argv: Vec<String>, stdin: Option<String>) -> Self {
        Self { argv, stdin }
    }

    #[cfg(test)]
    pub(crate) fn argv_only(argv: Vec<String>) -> Self {
        Self { argv, stdin: None }
    }
}

/// `invoke_dsh_launch` with this ONE invocation's observer of the
/// confirmation's completed observations, spawning exactly `command`.
/// Production watches nothing; a test reads here exactly what the watcher
/// consumed — never a second walk of its own — and only once the watcher
/// has ruled on it.
pub(crate) fn invoke_dsh_launch_observed(
    mut launch: DshLaunch,
    command: DshCommand,
    bindings: &[secret::BoundSecret],
    probe: &mut ProbeAnswer,
    emit: &mut impl FnMut(&Emitted),
    wait: impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
    observer: &mut impl FnMut(&DshObservation),
) -> Result<Invocation, String> {
    let staged = launch.staged.take();
    let mut session_meta = Map::new();
    // Decision 0035 addendum 2026-09-11: a dsh seat with no `--effort`
    // pin compiles only on an effortless route, so the absence IS the
    // standing — no level to forward, none for any header to echo. It
    // is seeded so every fold row and the finishing record read `not
    // applicable` from the first row; a header that echoes a real level
    // overwrites the seed, which is the applied configuration ruling 3
    // asks the fold to read.
    if launch.effortless {
        session_meta.insert(
            "effort".into(),
            Value::String(EFFORT_NOT_APPLICABLE.to_string()),
        );
    }
    let mut hold = LaunchHold::new(AdapterKind::Dsh.checkpoint_harness(), launch.plan());
    let mut watch = prepare_dsh_watch(
        &launch,
        bindings,
        &mut hold,
        &mut session_meta,
        emit,
        observer,
    )
    .map_err(|refusal| secret::mask_text(refusal.to_string().as_bytes(), bindings))?;
    // The retained locator is published before anything spawns, exactly as
    // before; `run_seat` holds it until a turn begins (decision 0053). A
    // REJOIN holds it instead: an attempt that never confirms the offered
    // root publishes no locator either, because the row would address a
    // session this driver cannot say it was in (design D7).
    if !watch.confirming() {
        watch.record_locator(&mut hold, &mut session_meta, emit);
    }
    // The shipped cold route confirms nothing, so its one launch row is
    // published before the spawn — exactly where it always was, and the
    // only reason a spawn failure still flushes the held rows. The
    // stream-json route waits for the init event instead.
    if launch.stream_mode.is_none() {
        hold.finish(emit);
    }
    // Everything the seat committed lives in the private store and
    // nowhere else until the promotion below moves it. Returning early
    // would drop the store — and the seat's work with it — behind an
    // error naming neither (decision 0054 ruling 5).
    let attempt = if let Some(mode) = launch.stream_mode {
        invoke_dsh_stream_json(
            DshStreamCall {
                command: &command,
                mode,
                launch: &launch,
                bindings,
                probe,
                watch: &mut watch,
                hold: &mut hold,
                session_meta: &mut session_meta,
            },
            emit,
            observer,
            wait,
        )
    } else {
        invoke_dsh_shipped(
            &command,
            &launch,
            bindings,
            wait,
            probe,
            &mut session_meta,
            emit,
        )
    };
    let mut invocation = dsh_promoted(attempt, launch.hands, staged)?;
    // The qualified route's launch row was held until the harness named
    // its root, or until the invocation ended without one (`finish` is a
    // no-op once a confirmation has already published).
    if launch.stream_mode.is_some() {
        hold.finish(emit);
    }
    invocation.launch = if watch.mismatched && !watch.confirming() {
        LaunchTerminal::Mismatch
    } else {
        hold.terminal()
    };
    Ok(invocation)
}

fn prepare_dsh_watch(
    launch: &DshLaunch,
    bindings: &[secret::BoundSecret],
    hold: &mut LaunchHold,
    session_meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
    observer: &mut impl FnMut(&DshObservation),
) -> Result<DshRootWatch, PreSpawnRefusal> {
    let transcript = || Transcript::dsh_at(launch.persistence_home.clone());
    // The store is censused BEFORE anything spawns, so a session the
    // plugin opens instead of rejoining the offered one is visible as a
    // session that was not there (task 8.8(d), Pass C).
    let mut watch = DshRootWatch::new(launch, transcript());
    require_dsh_baseline(&mut watch, hold, session_meta, emit, observer)?;
    refused_before_spawn(launch, &launch.workdir, bindings)?;
    // The boxed composition probe also ran dsh. Recheck the retained store
    // against the admitted identity immediately before serving the session.
    if launch.hands.is_some() && watch.confirming() {
        watch = DshRootWatch::new(launch, transcript());
        require_dsh_baseline(&mut watch, hold, session_meta, emit, observer)?;
    }
    Ok(watch)
}

fn require_dsh_baseline(
    watch: &mut DshRootWatch,
    hold: &mut LaunchHold,
    meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
    observer: &mut impl FnMut(&DshObservation),
) -> Result<(), PreSpawnRefusal> {
    if watch.settled {
        watch.settle(DshStreamLine::End, hold, meta, emit, observer);
        return Err(PreSpawnRefusal::Baseline);
    }
    Ok(())
}

/// One qualified invocation's live state: the launch, the root watch, the
/// launch hold, the transcript fold and the probe. A parameter object, so
/// the between-lines poll is one call rather than an eight-argument list
/// (decision 0071 rulings 4 and 10).
struct DshStreamState<'a> {
    mode: crate::adapter_data::DshStreamMode,
    launch: &'a DshLaunch,
    bindings: &'a [secret::BoundSecret],
    watch: &'a mut DshRootWatch,
    hold: &'a mut LaunchHold,
    tail: &'a mut DshTail,
    turns: &'a mut u64,
    session_meta: &'a mut Map<String, Value>,
    probe: &'a mut ProbeAnswer,
    /// The pre-session refusal the transcript's first error named, if
    /// any (decision 0053; decision 0103 ruling 1(a)).
    refusal: Option<PreSessionRefusal>,
}

/// What one pass over the qualified child found: an answer, an ordinary
/// tick, or a child that ended.
enum DshPass {
    Answered,
    Continue,
    Exited(i32),
}

impl DshStreamState<'_> {
    /// The watcher's settle with this invocation's own hold and metadata.
    fn settle(
        &mut self,
        line: DshStreamLine,
        emit: &mut impl FnMut(&Emitted),
        observer: &mut impl FnMut(&DshObservation),
    ) {
        self.watch.settle(
            line,
            &mut *self.hold,
            &mut *self.session_meta,
            emit,
            observer,
        );
    }

    /// Fold whatever the transcript appended, when the hold permits it,
    /// latching the first pre-session refusal it reads. Returns whether
    /// the probe admitted its first answer.
    fn drain(&mut self, emit: &mut impl FnMut(&Emitted)) -> bool {
        let awaiting_native_cold = self.watch.native()
            && !self.watch.confirming()
            && self.watch.cold_file.is_none()
            && (!self.probe.requested() || self.watch.confirmed_session_id().is_none());
        if self.watch.may_fold() && !awaiting_native_cold && !self.watch.mismatched {
            let read = DshFoldState {
                tail: &mut *self.tail,
                turns: &mut *self.turns,
                session_meta: &mut *self.session_meta,
                probe: &mut *self.probe,
            }
            .drain(self.launch, Some(self.watch), self.bindings, emit);
            self.refusal = self.refusal.take().or(read);
        }
        self.probe.answered()
    }

    /// Poll the transcript between stdout lines: settle a held root once
    /// its init event named the offer, then fold at the shipped route's
    /// cadence. An answer never waits for stdout to speak (fix round
    /// 430s4a3 M2; decision 0103 ruling 4(a)).
    fn poll(
        &mut self,
        emit: &mut impl FnMut(&Emitted),
        observer: &mut impl FnMut(&DshObservation),
    ) -> bool {
        if !self.probe.requested() {
            return false;
        }
        if self.watch.confirming() && self.watch.named_offer.is_some() && !self.watch.settled {
            self.settle(DshStreamLine::Idle, emit, observer);
        }
        self.drain(emit)
    }

    /// One pass over stdout and the transcript. `open` flips false at
    /// stdout's clean end or on a line the reader cannot decode, and a
    /// closed stdout still ticks on the transcript alone: an answer never
    /// waits for stdout to speak (fix round 430s4a3 M2 and M1; decision
    /// 0103 ruling 4(a)).
    fn pass(
        &mut self,
        open: &mut bool,
        reads: &std::sync::mpsc::Receiver<std::io::Result<String>>,
        child: &mut spawn::FedChild,
        wait: &mut impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
        emit: &mut impl FnMut(&Emitted),
        observer: &mut impl FnMut(&DshObservation),
    ) -> Result<DshPass, std::io::Error> {
        let read = if *open {
            match reads.recv_timeout(DSH_POLL_IDLE) {
                Ok(Ok(line)) => {
                    // Decode a line before the store behind it (design D7).
                    let read = fold_dsh_line(
                        line,
                        self.mode,
                        &mut *self.watch,
                        &mut *self.hold,
                        &mut *self.session_meta,
                        self.bindings,
                        emit,
                    );
                    // Settle before every drain; never drain while the hold
                    // is closed (design D7, task 7.4).
                    self.settle(read, emit, observer);
                    Some(read)
                }
                Ok(Err(_)) => {
                    self.watch.unread(DshStreamLine::Unreadable);
                    self.settle(DshStreamLine::Unreadable, emit, observer);
                    // The stream ends here, but stdout closing never ends
                    // the transcript's wait (fix round 430s4a3 M1).
                    *open = false;
                    None
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    *open = false;
                    None
                }
            }
        } else {
            std::thread::sleep(DSH_POLL_IDLE);
            None
        };
        let answered = match read {
            Some(DshStreamLine::Event) => self.drain(emit),
            // Every other reading — noise, an unreadable line, an idle
            // tick, the settle behind an exit, or no line at all — polls
            // the transcript. Enumerated so a new reading needs its own
            // disposition (#430 L3; decision 0071 ruling 2).
            Some(
                DshStreamLine::Malformed
                | DshStreamLine::Unreadable
                | DshStreamLine::Idle
                | DshStreamLine::End
                | DshStreamLine::FailedExit
                | DshStreamLine::ProbeStopped,
            )
            | None => self.poll(emit, observer),
        };
        // The answer is the whole report: stop here, not at EOF.
        if answered {
            return Ok(DshPass::Answered);
        }
        if !*open {
            if let Some(code) = child.poll_exit(wait)? {
                return Ok(DshPass::Exited(code));
            }
        }
        Ok(DshPass::Continue)
    }
}

/// One qualified stream-json invocation's inputs: the command it spawns,
/// the launch and bindings it serves, and the mutable state its passes fold
/// into. A parameter object, so the route takes one bundle rather than ten
/// positional arguments (decision 0071 rulings 4 and 10).
pub(super) struct DshStreamCall<'a> {
    pub(super) command: &'a DshCommand,
    pub(super) mode: crate::adapter_data::DshStreamMode,
    pub(super) launch: &'a DshLaunch,
    pub(super) bindings: &'a [secret::BoundSecret],
    pub(super) probe: &'a mut ProbeAnswer,
    pub(super) watch: &'a mut DshRootWatch,
    pub(super) hold: &'a mut LaunchHold,
    pub(super) session_meta: &'a mut Map<String, Value>,
}

/// The qualified `--output-format stream-json` exchange (task 8.8(d)):
/// stdout is the pinned plugin's two-event envelope, whose
/// post-`await agents.resume` init event is the ONLY root confirmation this
/// driver accepts. The retained transcript is folded alongside it, only
/// past the offered root's own sequence boundary, so a warm session never
/// re-counts its restored history.
///
/// stdout is read on its own thread, and the transcript is polled on EVERY
/// pass — a decoded line, noise, silence or EOF — so a probe reports its
/// answer at the answer rather than at stdout's end (fix round 430s4a3 M2;
/// decision 0103 ruling 4(a)).
fn invoke_dsh_stream_json(
    call: DshStreamCall<'_>,
    emit: &mut impl FnMut(&Emitted),
    observer: &mut impl FnMut(&DshObservation),
    wait: impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
) -> Result<DshRun, String> {
    invoke_dsh_stream_json_with(call, read_stdout_lines, emit, observer, wait)
}

/// [`invoke_dsh_stream_json`] with a substitutable stdout line reader, so a
/// test can supply a pre-populated channel without a reader thread racing the
/// idle poll timeout (decision 0071 ruling 2).
pub(super) fn invoke_dsh_stream_json_with(
    call: DshStreamCall<'_>,
    read_stdout: impl FnOnce(
        std::process::ChildStdout,
    ) -> std::sync::mpsc::Receiver<std::io::Result<String>>,
    emit: &mut impl FnMut(&Emitted),
    observer: &mut impl FnMut(&DshObservation),
    mut wait: impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
) -> Result<DshRun, String> {
    let DshStreamCall {
        command,
        mode,
        launch,
        bindings,
        probe,
        watch,
        hold,
        session_meta,
    } = call;
    let mut fed = spawn_dsh(command, &launch.workdir, Stdio::piped(), launch, bindings)?;
    let reads = read_stdout(fed.take_stdout());
    let mut turns = 0u64;
    let mut tail = DshTail::default();
    let mut state = DshStreamState {
        mode,
        launch,
        bindings,
        watch,
        hold,
        tail: &mut tail,
        turns: &mut turns,
        session_meta,
        probe,
        refusal: None,
    };
    // stdout may close before the child does (or stay open while it
    // sleeps): once it is closed, the transcript alone carries the answer
    // and the child's own exit ends the wait.
    let mut open = true;
    // Every exit from this loop either answered or saw the child's status,
    // so the ONE status comes out of the loop and no wait after it is
    // unreachable.
    let end = loop {
        match io_context(
            state.pass(&mut open, &reads, &mut fed, &mut wait, emit, observer),
            super::stream_turn::UNCONCLUDED,
        )? {
            DshPass::Continue => {}
            DshPass::Answered => break None,
            DshPass::Exited(code) => break Some(code),
        }
    };
    let (status, captured) = match end {
        None => {
            let (exit, stderr) = fed.conclude(spawn::FoldDisposition::Stopped)?;
            let code = lost::exit_code(exit);
            state.settle(dsh_stream_ending(true, code), emit, observer);
            (code, stderr.take(true))
        }
        Some(code) => {
            state.settle(dsh_stream_ending(false, code), emit, observer);
            state.drain(emit);
            let observed = *state.turns > 0
                || state.refusal.is_some()
                || state.watch.confirmed_session_id().is_some();
            let stderr = fed.finish_exited(code, spawn::FoldDisposition::of(false, observed))?;
            (code, stderr.take(false))
        }
    };
    let answer = state.probe.take().filter(|_| !state.watch.mismatched);
    finish_dsh(
        state.session_meta,
        status,
        captured,
        state.refusal.take(),
        answer,
        bindings,
    )
}

/// The child's stdout, read line by line on its own thread so the
/// transcript is polled on every pass whether stdout speaks or not.
pub(super) fn read_stdout_lines(
    stdout: std::process::ChildStdout,
) -> std::sync::mpsc::Receiver<std::io::Result<String>> {
    let (lines, reads) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines() {
            let failed = line.is_err();
            if lines.send(line).is_err() {
                return;
            }
            // A line the reader could not return ends stdout here, after
            // sending it: the thread returns, dropping the pipe, so a
            // child that keeps writing meets a closed stdout instead of
            // filling a channel nothing reads (#430 M1; decision 0103
            // ruling 4(a)).
            if failed {
                return;
            }
        }
    });
    reads
}

/// How the stream-json exchange ended: a probe the driver stopped by
/// signal, a clean exit, or a failed one.
fn dsh_stream_ending(stopped: bool, status: i32) -> DshStreamLine {
    if stopped && lost::by_signal(status) {
        DshStreamLine::ProbeStopped
    } else if status == 0 {
        DshStreamLine::End
    } else {
        DshStreamLine::FailedExit
    }
}

/// Why a launch is refused before any row names its home or any child
/// spawns: the home's own refusal, the probe's argv refusal, or a composed
/// tree that does not hold (#896; decision 0071 ruling 8).
#[derive(Debug, thiserror::Error)]
enum PreSpawnRefusal {
    #[error("dsh driver: pre-spawn session baseline is missing, ambiguous, or drifted; refusing to spawn warm rejoin")]
    Baseline,
    #[error(transparent)]
    Home(#[from] crate::transcript::DshHomeError),
    #[error(transparent)]
    Command(#[from] HarnessCommandRefusal),
    #[error(transparent)]
    Composition(#[from] dsh_hands::Composition),
}

/// The refusals a launch meets before any row names its home or any child
/// spawns: a binding over the home's fixed env, then, for a hands seat, a
/// composed tree that does not hold (#896).
fn refused_before_spawn(
    launch: &DshLaunch,
    workdir: &str,
    bindings: &[secret::BoundSecret],
) -> Result<(), PreSpawnRefusal> {
    let declared = bindings.iter().map(secret::BoundSecret::name);
    let retain = launch.persistence_home == launch.home.path();
    launch
        .home
        .serve(&dsh_child_env(launch), declared, retain)?;
    if let Some(hands) = launch.hands {
        dsh_hands::composition_gate(
            probe_command(launch, workdir, bindings)?,
            hands.release,
            hands.mode,
        )?;
    }
    Ok(())
}

/// The composition probe's argv: the session's own argv prefix with
/// `--dump-config` where the session carries its task, built by the ONE
/// spawn builder under the seat's own working directory, environment,
/// bindings and removals, so the probe and the session cannot disagree
/// about the context they run in (#896 round 3).
fn probe_command(
    launch: &DshLaunch,
    workdir: &str,
    bindings: &[secret::BoundSecret],
) -> Result<std::process::Command, HarnessCommandRefusal> {
    // Strip any stream/session/policy tail so `--dump-config` always runs
    // with `<bin> --profile headless --patch <overlay> --dump-config` on
    // both cold and warm boxed launches.
    let mut command = match launch.command.as_slice() {
        [bin, p, h, patch, overlay, ..]
            if p == "--profile" && h == "headless" && patch == "--patch" =>
        {
            vec![
                bin.clone(),
                p.clone(),
                h.clone(),
                patch.clone(),
                overlay.clone(),
            ]
        }
        other => other.to_vec(),
    };
    command.push("--dump-config".to_string());
    harness_command(&command, workdir, &dsh_child_env(launch), bindings)
}

/// The Git facts and optional scoped environment for a dsh child.
pub(super) fn git_context(
    workdir: &str,
    input: &Value,
) -> Result<(GitFacts, Option<String>), GitPinError> {
    use crate::hands::{environment::seat_git_environment_for, git_facts_for, HandsBoundary};
    if workdir.is_empty() {
        return Ok((GitFacts::default(), None));
    }
    let path = Path::new(workdir);
    let Some(_) = mcp::sealed_container(input) else {
        return Ok((git_facts_for(path, HandsBoundary::Namespace)?, None));
    };
    let facts = git_facts_for(path, HandsBoundary::Container)?;
    Ok((facts, Some(seat_git_environment_for(path).1)))
}

/// Spawn one dsh child with the given stdout disposition, draining its
/// stderr on a background thread and feeding its stdin prompt concurrently
/// when `command.stdin` is `Some` (#1674).
pub(super) fn spawn_dsh(
    command: &DshCommand,
    workdir: &str,
    stdout: Stdio,
    launch: &DshLaunch,
    bindings: &[secret::BoundSecret],
) -> Result<spawn::FedChild, String> {
    let env = dsh_child_env(launch);
    Ok(spawn::spawn_draining_maybe_fed(
        &command.argv,
        command.stdin.as_deref(),
        (workdir, &env),
        stdout,
        bindings,
    )?)
}

pub(crate) fn dsh_child_env(launch: &DshLaunch) -> Vec<(&str, &str)> {
    dsh_child_env_for(&launch.home, &launch.facts, launch.git_config.as_deref())
}

#[cfg(all(test, unix))]
mod tests;
