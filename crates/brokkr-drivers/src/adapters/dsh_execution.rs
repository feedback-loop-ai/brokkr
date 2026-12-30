use super::*;

/// How long the poll loop idles between passes over a running seat's
/// transcript.
pub(super) const DSH_POLL_IDLE: std::time::Duration = std::time::Duration::from_millis(25);

/// Carry a running seat to its exit code: sample the child's state, then
/// drain whatever it has appended. Exit is sampled BEFORE the drain, so
/// the pass that follows the last one reads a settled file — nothing the
/// child wrote can be missed by the driver losing a race with its own
/// child's exit.
///
/// A `wait` that ERRORS is terminal, never "not finished yet". Folding
/// that error back into the loop is exactly how a seat goes silent
/// forever: a persistent `waitpid` failure — ECHILD, if anything in the
/// process reaps children out from under this one — would spin here at
/// `DSH_POLL_IDLE` with no result, no error and no exit, which is the
/// invisible seat this whole driver change exists to end. The buffered
/// path this loop replaced surfaced such a failure as `agent CLI did not
/// conclude`; so does this one.
/// `drain` returns whether the probe admitted its first answer, in which
/// case the harness is stopped at once and the answer's exit code stands
/// (decision 0103 ruling 4(a)); no later pass can admit a second.
fn poll_until_exit(
    child: &mut spawn::FedChild,
    mut wait: impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
    mut drain: impl FnMut() -> bool,
) -> Result<Option<i32>, String> {
    loop {
        let finished = io_context(child.poll_exit(&mut wait), stream_turn::UNCONCLUDED)?;
        if drain() {
            return Ok(None);
        }
        if let Some(code) = finished {
            return Ok(Some(code));
        }
        std::thread::sleep(DSH_POLL_IDLE);
    }
}

/// `invoke_dsh` over an already-settled launch, so the qualified
/// stream-json arm is reachable from a test without a real composite
/// install and its node probe. Production never reaches it: its launches
/// come through `dsh_launch`, which still performs every qualification
/// check, and are served through [`dsh_launch_command`].
///
/// The one question the OS answers — "is the child still running?" — is
/// injectable too, the way `stage_prompt_with` and
/// `dsh_transcript_root_in` make their own syscalls injectable. A real
/// `waitpid` failure cannot be provoked from a test, and the arm that
/// handles it is the difference between a seat that reports a refusal
/// and a seat that spins in silence forever, so it is reachable here.
#[cfg(test)]
pub(super) fn invoke_dsh_launch(
    mut launch: DshLaunch,
    prompt: &str,
    workdir: &str,
    bindings: &[secret::BoundSecret],
    emit: &mut impl FnMut(&Emitted),
    wait: impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
) -> Result<Invocation, String> {
    let argv_prompt = dsh_argv_prompt(launch.stream_mode, prompt).expect("test prompt fits");
    let mut command = launch.command.clone();
    command.push(argv_prompt.to_string());
    let stdin = dsh_stdin_prompt(launch.stream_mode, prompt).map(str::to_owned);
    let mut probe = ProbeAnswer::new(false);
    launch.workdir = workdir.to_string();
    dsh_launch::invoke_dsh_launch_observed(
        launch,
        dsh_launch::DshCommand::new(command, stdin),
        bindings,
        &mut probe,
        emit,
        wait,
        &mut |_| {},
    )
}

/// The shipped cold route: stdout is `/dev/null` (the headless runner
/// prints only its final answer, which this driver has never journaled),
/// and the surviving signal is the JSONL transcript the persistence
/// plugin appends as the session runs.
pub(super) fn invoke_dsh_shipped(
    command: &dsh_launch::DshCommand,
    launch: &DshLaunch,
    bindings: &[secret::BoundSecret],
    mut wait: impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
    probe: &mut ProbeAnswer,
    session_meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
) -> Result<DshRun, String> {
    let mut fed = spawn_dsh(command, &launch.workdir, Stdio::null(), launch, bindings)?;
    let mut turns = 0u64;
    let mut tail = DshTail::default();
    let mut refusal = None;
    let end = poll_until_exit(
        &mut fed,
        |child| wait(child),
        || {
            let read = dsh_launch::DshFoldState {
                tail: &mut tail,
                turns: &mut turns,
                session_meta,
                probe,
            }
            .drain(launch, None, bindings, emit);
            refusal = refusal.take().or(read);
            probe.answered()
        },
    )?;
    let (exit_code, captured) = match end {
        None => {
            let (status, stderr) = fed.conclude(spawn::FoldDisposition::Stopped)?;
            (lost::exit_code(status), stderr.take(true))
        }
        Some(code) => {
            let observed = turns > 0 || refusal.is_some();
            let stderr = fed.finish_exited(code, spawn::FoldDisposition::of(false, observed))?;
            (code, stderr.take(false))
        }
    };
    finish_dsh(
        session_meta,
        exit_code,
        captured,
        refusal,
        probe.take(),
        bindings,
    )
}

/// One line of the plugin's stream-json envelope. The init event names the
/// session the plugin actually opened after `agents.resume`; that is one
/// of the four facts the launch hold waits for, and on its own it is
/// nothing but a value the request asked for. The result envelope carries
/// no per-message boundary, so the transcript fold — not this event —
/// owns usage.
pub(super) fn fold_dsh_stream_event(
    event: &Row<'_>,
    mode: crate::adapter_data::DshStreamMode,
    watch: &mut DshRootWatch,
    hold: &mut LaunchHold,
    session_meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
) {
    let captured = match mode {
        crate::adapter_data::DshStreamMode::LegacyPlugin => {
            CapturedId::init(event).filter(|identity| !identity.ident.is_offered(""))
        }
        crate::adapter_data::DshStreamMode::NativeJson(_) => CapturedId::dsh_native_session(event)
            .filter(|identity| identity.ident.is_plain_dsh_session_id()),
    };
    if let Some(identity) = captured {
        if watch.named(&identity.ident, &identity.display, hold, emit) {
            session_meta.insert("session_id".into(), Value::String(identity.display));
        }
    }
}

pub(super) fn fold_dsh_line(
    line: String,
    mode: crate::adapter_data::DshStreamMode,
    watch: &mut DshRootWatch,
    hold: &mut LaunchHold,
    session_meta: &mut Map<String, Value>,
    bindings: &[secret::BoundSecret],
    emit: &mut impl FnMut(&Emitted),
) -> DshStreamLine {
    let Ok(event) = serde_json::from_str::<Value>(&line) else {
        watch.unread(DshStreamLine::Malformed);
        return DshStreamLine::Malformed;
    };
    fold_dsh_stream_event(
        &Row::new(&event, bindings),
        mode,
        watch,
        hold,
        session_meta,
        emit,
    );
    DshStreamLine::Event
}

/// One dsh route's conclusion: the invocation the journal reads, and dsh's
/// startup outcome classified from the RAW stderr before masking (#896 H1;
/// decision 0098 ruling 4).
pub(super) struct DshRun {
    pub(super) invocation: Invocation,
    pub(super) startup: dsh_hands::Startup,
}

/// The common tail of both dsh invocations: the harness and profile the
/// lane always is, the redacted stderr, and the first probe answer when
/// there was one. No pin lands in `session_meta`: `model` there is only
/// ever what the transcript said served (decision 0031). The RAW stderr is
/// what the caller kept on every stopped path, so an answer never erases a
/// startup refusal (fix round 430s4a3 H1; decision 0098 ruling 4).
pub(super) fn finish_dsh(
    session_meta: &mut Map<String, Value>,
    exit_code: i32,
    captured: CapturedStderr,
    refusal: Option<PreSessionRefusal>,
    answer: Option<Value>,
    bindings: &[secret::BoundSecret],
) -> Result<DshRun, String> {
    session_meta.insert(
        "harness".into(),
        Value::String(AdapterKind::Dsh.checkpoint_harness().into()),
    );
    session_meta.insert("profile".into(), Value::String("headless".into()));
    // Decision 0053: dsh's headless profile puts no refusal on stdout,
    // but its session record's `turn/end` carries the error's machine
    // fields, and the transcript fold reads them (`dsh_refusal`). The
    // stderr prose is never sniffed; a refusal before the first turn
    // with no such row follows decision 0006 unchanged.
    // Classified ONCE, from the child's own bytes, before masking or
    // reasoning redaction can rewrite the marker words the gate reads
    // (#896 H1; decision 0098 ruling 4). The raw text goes no further.
    let startup = dsh_hands::startup_report(&captured);
    let stderr = captured.evidence(|raw| redact_dsh_reasoning(&secret::mask_text(raw, bindings)));
    // The promotion that moves the seat's commits out of the private
    // store happens in `invoke_dsh_launch_observed`, which owns the store
    // for the seat's whole life and is the one place both routes return
    // through.
    Ok(DshRun {
        invocation: Invocation {
            answer,
            exit_code,
            session_meta: session_meta.clone(),
            notes: String::new(),
            failure_diagnostic: String::new(),
            stderr,
            state: None,
            refusal,
            refusal_after_start: None,
            launch: LaunchTerminal::Cold,
            result_exists: None,
        },
        startup,
    })
}

/// A driver failure that reaches a seat BEFORE its promotion keeps the
/// private store and names it, exactly as a promotion that cannot happen
/// does: the store holds the only copy of the seat's commits until the
/// promotion moves them. A seat with no scoped store has nothing to lose,
/// so its failure travels unchanged.
pub(super) fn dsh_failure_before_promotion(
    problem: String,
    staged: Option<(String, dsh_sandbox::GitScope, dsh_sandbox::SeatGitStore)>,
) -> String {
    match staged {
        Some((_, _, staged)) => dsh_sandbox::keep_store(staged, problem).to_string(),
        None => problem,
    }
}
