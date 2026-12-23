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

/// `invoke_dsh_launch` with this ONE invocation's observer of the
/// confirmation's completed observations, spawning exactly `command`.
/// Production watches nothing; a test reads here exactly what the watcher
/// consumed — never a second walk of its own — and only once the watcher
/// has ruled on it.
pub(crate) fn invoke_dsh_launch_observed(
    mut launch: DshLaunch,
    command: Vec<String>,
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
        if self.watch.confirming()
            && self.watch.named_offer_display.is_some()
            && !self.watch.settled
        {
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
        child: &mut Spawned,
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
            if let Some(code) = wait(child)? {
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
    pub(super) command: &'a [String],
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
    let (mut child, stderr_thread) =
        spawn_dsh(command, &launch.workdir, Stdio::piped(), launch, bindings)?;
    let reads = read_stdout(child.stdout.take().expect("piped"));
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
    let mut stopped = false;
    // Every exit from this loop either answered or saw the child's status,
    // so the ONE status comes out of the loop and no wait after it is
    // unreachable.
    let status = loop {
        match io_context(
            state.pass(&mut open, &reads, &mut child, &mut wait, emit, observer),
            super::stream_turn::UNCONCLUDED,
        )? {
            DshPass::Continue => {}
            DshPass::Answered => {
                stopped = true;
                break lost::exit_code(conclude_harness(&mut child)?);
            }
            DshPass::Exited(code) => break code,
        }
    };
    state.settle(dsh_stream_ending(stopped, status), emit, observer);
    if !stopped {
        state.drain(emit);
    }
    let captured = stderr_thread.take(stopped);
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

/// Spawn one dsh child with the given stdout disposition, and drain its
/// stderr on a thread so a chatty session cannot deadlock the fold.
pub(super) fn spawn_dsh(
    command: &[String],
    workdir: &str,
    stdout: Stdio,
    launch: &DshLaunch,
    bindings: &[secret::BoundSecret],
) -> Result<(Spawned, StderrCapture), String> {
    let env = dsh_child_env(launch);
    spawn_draining(command, workdir, Stdio::null(), stdout, &env, bindings)
}

pub(crate) fn dsh_child_env(launch: &DshLaunch) -> Vec<(&str, &str)> {
    dsh_child_env_for(&launch.home, &launch.facts, launch.git_config.as_deref())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::adapters::tests::binding;
    use crate::env_guard::EnvGuard;
    use crate::transcript::{DshHome, DshHomeError};

    /// The hands launch a pre-spawn refusal is judged on: a driver the
    /// probe cannot run, atop `home`.
    fn hands_launch(dir: &std::path::Path, home: DshHome) -> DshLaunch {
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        DshLaunch {
            git_config: None,
            command: vec!["/nonexistent/dsh".to_string()],
            rejoining: None,
            refusal: None,
            observed: Some("0.2.1-rc.2".to_string()),
            wrapper_digest: None,
            stream_mode: None,
            first_seq: None,
            engine_file: None,
            locator: "seat".to_string(),
            root: root.clone(),
            persistence_home: home.path().to_path_buf(),
            workdir: ".".to_string(),
            overlay: dsh_seat_overlay_with(None, None, &root, None, None).unwrap(),
            effortless: true,
            facts: crate::hands::GitFacts::default(),
            staged: None,
            home,
            hands: Some(dsh_hands::Hands {
                release: dsh_hands::Release::V0_2_1,
                mode: dsh_hands::Mode::ReadOnly,
            }),
        }
    }

    #[test]
    fn composition_probe_keeps_the_launch_prefix_and_removes_the_session_tail() {
        let dir = tempfile::tempdir().unwrap();
        let mut launch = hands_launch(dir.path(), DshHome::operator().unwrap());
        for (profile, name, patch) in [
            ("--profile", "headless", "--patch"),
            ("--other", "headless", "--patch"),
            ("--profile", "other", "--patch"),
            ("--profile", "headless", "--other"),
        ] {
            let prefix = [profile, name, patch, "/o.yml"];
            let tail = ["--json", "--session-id", "session-1"];
            launch.command = ["dsh"]
                .into_iter()
                .chain(prefix)
                .chain(tail)
                .map(str::to_owned)
                .collect();
            let canonical = (profile, name, patch) == ("--profile", "headless", "--patch");
            let mut expected = prefix.to_vec();
            if !canonical {
                expected.extend(tail);
            }
            expected.push("--dump-config");
            let probe = probe_command(&launch, "", &[]).unwrap();
            assert_eq!(probe.get_args().collect::<Vec<_>>(), expected);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn completed_dsh_launch_promotes_the_staged_seat_ref() {
        use crate::adapters::tests::{dsh_stream_launch, real_linked_worktree};

        let _env = EnvGuard::lock();
        let (dir, workdir, facts) = real_linked_worktree();
        let scope = dsh_sandbox::GitScope {
            workspace: workdir.clone(),
            git_dir: facts.git_dir.unwrap(),
            common_dir: facts.common_dir.unwrap(),
        };
        let git = |common: &Path, args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("--git-dir")
                .arg(common)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        let branch = "refs/heads/slice";
        let rev = ["rev-parse", branch];
        let from = git(&scope.common_dir, &rev);
        for changed in [false, true] {
            let store = dsh_sandbox::stage_seat_store(&scope).unwrap();
            if changed {
                let tree = git(
                    store.store_path(),
                    &["rev-parse", "refs/heads/slice^{tree}"],
                );
                let commit = git(
                    store.store_path(),
                    &["commit-tree", &tree, "-p", &from, "-m", "seat work"],
                );
                git(store.store_path(), &["update-ref", branch, &commit]);
            }
            let to = git(store.store_path(), &rev);
            assert_eq!(git(&scope.common_dir, &rev), from);
            let mut launch = dsh_stream_launch(Path::new("/bin/true"), dir.path(), None, None);
            launch.staged = Some((String::new(), scope.clone(), store));
            let inv = invoke_dsh_launch_observed(
                launch,
                vec!["/bin/true".into()],
                &[],
                &mut ProbeAnswer::new(false),
                &mut |_| {},
                |child| child.wait().map(|status| status.code()),
                &mut |_| {},
            )
            .unwrap();
            assert_eq!(git(&scope.common_dir, &rev), to);
            let expected = if changed {
                format!("brokkr seat: promoted the seat's commits to {branch} ({from} -> {to})")
            } else {
                String::new()
            };
            assert_eq!(inv.stderr.trim(), expected);
        }
    }

    /// A binding the injector refuses because its value is not UTF-8.
    fn invalid_utf8() -> Vec<secret::BoundSecret> {
        let store = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(store.path(), b"TOKEN=abcd\xff\n").unwrap();
        secret::resolve_bindings(store.path(), &["TOKEN".into()]).unwrap()
    }

    /// A hands seat whose driver cannot compose its tree is refused before
    /// any child spawns: the composed-tree check is on this launch's path,
    /// not only in a helper.
    #[test]
    fn a_hands_launch_is_refused_before_it_spawns_when_its_tree_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let launch = hands_launch(dir.path(), DshHome::operator().unwrap());
        // The refused launch never reaches its three observers, so each is
        // exercised once here and then handed to the invocation, whose
        // refusal proves they were not needed.
        let mut emit = |_: &Emitted| {};
        let wait = |_: &mut Spawned| Ok(None);
        let mut observer = |_: &DshObservation| {};
        emit(&Emitted::new(Step::SeatTurn, json!({})));
        let mut child =
            crate::process::spawned::spawn(&mut std::process::Command::new("true")).unwrap();
        assert_eq!(wait(&mut child).unwrap(), None);
        let _ = child.wait();
        observer(&DshObservation {
            line: DshStreamLine::End,
            census: None,
            last_seq: None,
            disposition: DshDisposition::Cold,
        });
        let problem = invoke_dsh_launch_observed(
            launch,
            vec!["/nonexistent/dsh".to_string()],
            &[],
            &mut ProbeAnswer::new(false),
            &mut emit,
            wait,
            &mut observer,
        )
        .err()
        .expect("the unreadable composed tree refuses");
        assert_eq!(problem, dsh_hands::Composition::Unreadable.to_string());
    }

    /// Each pre-spawn refusal is typed by the error it carries, matched by
    /// variant, and prints today's full words (#896 round 6; decision 0071
    /// ruling 8).
    #[test]
    fn the_pre_spawn_refusals_are_typed_and_keep_their_words() {
        let mut env = EnvGuard::lock();
        let dir = tempfile::tempdir().unwrap();
        let workdir = dir.path().to_str().unwrap();
        let unreadable = refused_before_spawn(
            &hands_launch(dir.path(), DshHome::operator().unwrap()),
            workdir,
            &[],
        )
        .unwrap_err();
        assert!(matches!(
            unreadable,
            PreSpawnRefusal::Composition(dsh_hands::Composition::Unreadable)
        ));
        assert_eq!(
            unreadable.to_string(),
            dsh_hands::Composition::Unreadable.to_string()
        );

        env.set("HOME", dir.path());
        let engine = DshHome::stage(workdir).unwrap();
        let fixed = refused_before_spawn(
            &hands_launch(dir.path(), engine),
            workdir,
            &[binding("DSH_HOME", "elsewhere")],
        )
        .unwrap_err();
        // The variant here, the name in its words below: a guard on the
        // name would be a branch no refusal takes.
        assert!(matches!(
            fixed,
            PreSpawnRefusal::Home(DshHomeError::FixedBinding(_))
        ));
        assert_eq!(
            fixed.to_string(),
            DshHomeError::FixedBinding("DSH_HOME".into()).to_string()
        );

        let invalid = invalid_utf8();
        let refused = refused_before_spawn(
            &hands_launch(dir.path(), DshHome::operator().unwrap()),
            workdir,
            &invalid,
        )
        .unwrap_err();
        assert!(matches!(
            refused,
            PreSpawnRefusal::Command(HarnessCommandRefusal::Secret(secret::BindError::NotUtf8(_)))
        ));
        assert_eq!(refused.to_string(), "secret 'TOKEN' is not valid UTF-8");
    }

    /// The between-lines poll is driven by the watch's three conditions:
    /// a cold seat has no offer to confirm, a rejoin whose init event has
    /// not named the offer has nothing to settle, a settled watch is not
    /// revisited, and only a named, unsettled rejoin settles on the idle
    /// tick (decision 0103 ruling 4(a); design D7). It holds with no `HOME`
    /// and no `DSH_HOME` in the process, as while another test holds them
    /// away, which a rerun of itself in a process without them proves
    /// (#1224).
    #[test]
    fn the_between_lines_poll_settles_only_a_named_unsettled_offer() {
        fn poll_once(launch: &DshLaunch, watch: &mut DshRootWatch) -> (bool, usize) {
            let mut hold = LaunchHold::new("deepseek", launch.plan());
            let mut tail = DshTail::default();
            let mut turns = 0u64;
            let mut meta = Map::new();
            let mut probe = ProbeAnswer::new(true);
            let mut observed = 0usize;
            let mut state = DshStreamState {
                mode: crate::adapter_data::DshStreamMode::LegacyPlugin,
                launch,
                bindings: &[],
                watch,
                hold: &mut hold,
                tail: &mut tail,
                turns: &mut turns,
                session_meta: &mut meta,
                probe: &mut probe,
                refusal: None,
            };
            let answered = state.poll(&mut |_| {}, &mut |_: &DshObservation| {
                observed += 1;
            });
            (answered, observed)
        }

        // A homeless rerun is homeless: neither name reached it.
        if std::env::var_os(HOMELESS).is_some() {
            assert_eq!(std::env::var_os("HOME"), None);
            assert_eq!(std::env::var_os("DSH_HOME"), None);
        }
        let dir = tempfile::tempdir().unwrap();
        crate::adapters::tests::plant_dsh_session(dir.path(), "seat", "--w--", "session-1", 27);
        let root = dir.path().join("seat");
        let shim =
            crate::adapters::tests::executable(dir.path(), "dsh-poll", "#!/bin/sh\nexit 0\n");

        // A cold launch never enters the confirmation poll.
        let cold = crate::adapters::tests::dsh_stream_launch(&shim, &root, None, None);
        let mut cold_watch = DshRootWatch::new(&cold, Transcript::dsh(&cold.home));
        assert_eq!(poll_once(&cold, &mut cold_watch), (false, 0));

        // A named, unsettled rejoin settles on the idle tick.
        let launch =
            crate::adapters::tests::dsh_stream_launch(&shim, &root, Some("session-1"), Some(27));
        let mut pending = DshRootWatch::new(&launch, Transcript::dsh(&launch.home));
        assert!(pending.confirming());
        assert!(!pending.settled);
        pending.named_offer_display = Some("session-1".into());
        assert_eq!(poll_once(&launch, &mut pending), (false, 1));

        // An offer the init event has not named has nothing to settle.
        let mut unnamed = DshRootWatch::new(&launch, Transcript::dsh(&launch.home));
        unnamed.named_offer_display = None;
        assert_eq!(poll_once(&launch, &mut unnamed), (false, 0));

        // A settled watch is terminal: no later idle tick revisits it.
        let mut settled = DshRootWatch::new(&launch, Transcript::dsh(&launch.home));
        settled.named_offer_display = Some("session-1".into());
        settled.refuse();
        assert_eq!(poll_once(&launch, &mut settled), (false, 0));

        // Run as itself, it reruns its binary, filtered to itself, with no
        // `HOME` and no `DSH_HOME`, so this process's own stay with the
        // tests that read them unguarded. Each is set first, so a removal
        // left out reaches the rerun whatever this process holds.
        if std::env::var_os(HOMELESS).is_some() {
            return;
        }
        let rerun = std::process::Command::new(std::env::current_exe().unwrap())
            .args([UNHOMED, "--exact", "--test-threads=1"])
            .env(HOMELESS, "1")
            .env("HOME", dir.path())
            .env("DSH_HOME", dir.path())
            .env_remove("HOME")
            .env_remove("DSH_HOME")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&rerun.stdout);
        // A filter that matches nothing exits zero and asserts nothing.
        assert!(said.contains("1 passed"), "{said}");
    }

    /// What a homeless run of this binary reads: that it is one.
    const HOMELESS: &str = "BROKKR_TEST_HOMELESS";

    /// [`the_between_lines_poll_settles_only_a_named_unsettled_offer`] by
    /// its full name, which a homeless run is filtered to.
    const UNHOMED: &str =
        "adapters::dsh_launch::tests::the_between_lines_poll_settles_only_a_named_unsettled_offer";

    /// The one harness spawn builder's refusals are typed, carry the
    /// injector's own error, and print exactly the words both existing text
    /// boundaries printed before (#896 round 4; decision 0071 ruling 8).
    #[test]
    fn harness_command_refusals_are_typed_and_keep_their_words() {
        let empty = harness_command(&[], "", &[], &[]).unwrap_err();
        assert_eq!(empty, HarnessCommandRefusal::Empty);
        assert_eq!(empty.to_string(), "empty command");

        let invalid = invalid_utf8();
        let refused = harness_command(&["true".into()], "", &[], &invalid).unwrap_err();
        assert_eq!(
            refused,
            HarnessCommandRefusal::Secret(secret::BindError::NotUtf8("TOKEN".into()))
        );
        assert_eq!(refused.to_string(), "secret 'TOKEN' is not valid UTF-8");
    }
}
