//! One spawned Qoder turn and its kept-session publication.

use std::path::Path;

use serde_json::{Map, Value};
use thiserror::Error;

use super::{kept::KeptRun, quota, KeptError, KeptTurn, LateKind, Launch, QoderFold, Stop};
use crate::adapters::escapes::plain_evidence;
use crate::adapters::spawn::FedChild;
use crate::adapters::stream_turn::{turn_read, Line, Observed, Turn};
use crate::adapters::{spawn_fed, Emitted, Invocation, LaunchTerminal};
use crate::secret;
use crate::transcript::{Kind as TranscriptKind, Transcript};
use crate::PreSessionRefusal;

/// Typed errors returned while running a kept Qoder turn.
#[derive(Debug, Error)]
pub(crate) enum TurnError {
    #[error(transparent)]
    Kept(#[from] KeptError),
    #[error("{0}")]
    Spawn(String),
    #[error(transparent)]
    Transcript(#[from] crate::transcript::TranscriptRefusal),
    #[error(transparent)]
    Read(#[from] crate::adapters::spawn::ConcludeError),
    #[error("{0}")]
    InitSessionMismatch(String),
    #[error("{0}")]
    ResultSessionMismatch(String),
    #[error("{0}")]
    ModelMismatch(String),
    #[error("{0}")]
    Exit42(String),
    #[error("{}", quota::EXHAUSTED)]
    QuotaExhausted,
    #[error("{0}")]
    LateOther(String),
}

/// Mutable fold state carried across one Qoder turn's streamed lines.
struct QoderTurn {
    fold: QoderFold,
    transcript: Transcript,
    session_meta: Map<String, Value>,
    refusal: Option<PreSessionRefusal>,
    stopped: Option<Stop>,
    kept: Option<KeptRun>,
}

/// Run one qoder turn: the prompt on stdin, every row through
/// [`QoderFold`], the harness stopped at a refusing row, and the turn's
/// end read for a refusal its stream did not state. `input` names the
/// workdir and the result path, as it does for every driver.
pub(crate) fn invoke(
    launch: &Launch,
    prompt: &str,
    input: &Value,
    bindings: &[secret::BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, String> {
    spawn_and_invoke(launch, None, prompt, input, bindings, emit).map_err(|err| err.to_string())
}

/// Run one kept-session qoder turn on the engine-owned config root.
pub(crate) fn invoke_kept(
    launch: &Launch,
    kept: KeptTurn,
    prompt: &str,
    input: &Value,
    bindings: &[secret::BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    spawn_and_invoke(launch, Some(kept), prompt, input, bindings, emit)
}

fn spawn_and_invoke(
    launch: &Launch,
    kept: Option<KeptTurn>,
    prompt: &str,
    input: &Value,
    bindings: &[secret::BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    let workdir = input.get("workdir").and_then(Value::as_str).unwrap_or("");
    let mut fed =
        spawn_fed(&launch.command, prompt, workdir, bindings).map_err(TurnError::Spawn)?;
    let stdout = std::io::BufReader::new(fed.take_stdout());
    invoke_on_inner((launch, input, bindings), kept, fed, stdout, emit)
}

/// Production body of [`invoke`] over an already-spawned [`FedChild`] and
/// stdout [`std::io::BufRead`] reader so tests can inject stdout read errors
/// or simulated stderr poll errors without bypassing any turn logic.
#[cfg(test)]
pub(crate) fn invoke_on(
    launch: &Launch,
    fed: FedChild,
    stdout: impl std::io::BufRead,
    input: &Value,
    bindings: &[secret::BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, String> {
    invoke_on_inner((launch, input, bindings), None, fed, stdout, emit)
        .map_err(|err| err.to_string())
}

fn open_qoder_turn(launch: &Launch, kept: Option<KeptTurn>, transcript: Transcript) -> QoderTurn {
    let fold = match &kept {
        Some(turn) => QoderFold::new_kept(&launch.pin, &launch.hands, &turn.id, turn.is_warm()),
        None => QoderFold::new(&launch.pin, &launch.hands),
    };
    QoderTurn {
        fold,
        transcript,
        session_meta: Map::new(),
        refusal: None,
        stopped: None,
        kept: kept.map(KeptRun::new),
    }
}

fn result_path_of(input: &Value) -> &str {
    input
        .get("result_path")
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn invoke_on_inner(
    (launch, input, bindings): (&Launch, &Value, &[secret::BoundSecret]),
    kept: Option<KeptTurn>,
    fed: FedChild,
    stdout: impl std::io::BufRead,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    let result_path = result_path_of(input);
    let transcript = Transcript::resolve(TranscriptKind::None)?;
    let warm = kept.as_ref().is_some_and(KeptTurn::is_warm);
    let mut state = open_qoder_turn(launch, kept, transcript);
    let Turn {
        exit_code,
        clean,
        unread,
        captured,
    } = turn_read(
        fed,
        stdout,
        &mut state,
        |state, line| read_turn_line(state, line, bindings, emit),
        |state| state.refusal.is_some() || state.fold.observed_work_or_result(),
    )?;
    if state.kept.is_none() {
        state.transcript.finish(&mut state.session_meta, emit);
    }
    // Read unmasked so no binding erases a marker (U2), and only matched:
    // no refusal, error or late message below carries a byte of it.
    let observed = Observed::of(captured.bytes());
    let ended = state.fold.ended_reading(
        state.stopped.take(),
        unread,
        &observed,
        captured.end(),
        exit_code,
    );
    retract_warm_exit_42(exit_code, &state, emit, bindings)?;
    // A seat refused behind a turn already folded, or a result already
    // written, is no refusal to start (Z5, H3, H4).
    let delivered = clean && Path::new(result_path).exists();
    if let Some((kind, late)) = ended.as_ref().filter(|_| state.fold.worked() || delivered) {
        return Err(late_turn_error(*kind, late.words().to_string()));
    }
    let exhausted = state.fold.quota_ended(&observed, exit_code);
    // A rejoin that failed is never a refusal to start, and leaves no
    // result of its own, so the allowance is the turn's error.
    if warm && ended.is_none() && exhausted {
        return Err(TurnError::QuotaExhausted);
    }
    let refusal = ended
        .map(|(_, refusal)| refusal)
        .or_else(|| state.refusal.take())
        .or_else(|| QoderFold::failed(&observed, exit_code));
    if refusal.is_none() && exit_code == 0 {
        publish_kept_if_ready(&mut state, emit, bindings, launch.pin.as_str())?;
    }
    let terminal = launch_terminal(warm, &state);
    Ok(Invocation {
        exit_code,
        session_meta: state.session_meta,
        notes: String::new(),
        // Behind work already folded it is no refusal to start: it names
        // the exit instead.
        failure_diagnostic: if exhausted { quota::EXHAUSTED } else { "" }.to_string(),
        stderr: captured.evidence(|raw| plain_evidence(raw, bindings)),
        state: None,
        refusal,
        refusal_after_start: None,
        answer: None,
        launch: terminal,
        result_exists: None,
    })
}

fn read_turn_line(
    state: &mut QoderTurn,
    line: &[u8],
    bindings: &[secret::BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Line {
    match state.fold.read(
        line,
        bindings,
        &mut state.session_meta,
        &mut state.transcript,
        &mut |data| emit(data),
    ) {
        Ok(classified) => {
            state.refusal = state.refusal.take().or(classified);
            Line::Read
        }
        Err(stop) => {
            state.stopped = Some(stop);
            Line::Unsettled
        }
    }
}

fn retract_warm_exit_42(
    exit_code: i32,
    state: &QoderTurn,
    emit: &mut dyn FnMut(&Emitted),
    bindings: &[secret::BoundSecret],
) -> Result<(), KeptError> {
    if exit_code == 42 {
        if let Some(kept) = state.kept.as_ref().filter(|kept| kept.turn.is_warm()) {
            kept.retract(emit, bindings)?;
        }
    }
    Ok(())
}

fn late_turn_error(kind: LateKind, words: String) -> TurnError {
    match kind {
        LateKind::InitSessionMismatch => TurnError::InitSessionMismatch(words),
        LateKind::ResultSessionMismatch => TurnError::ResultSessionMismatch(words),
        LateKind::ModelMismatch => TurnError::ModelMismatch(words),
        LateKind::Exit42 => TurnError::Exit42(words),
        LateKind::Other => TurnError::LateOther(words),
    }
}

fn launch_terminal(warm: bool, state: &QoderTurn) -> LaunchTerminal {
    let kept_published = state.kept.as_ref().is_some_and(|kept| kept.published);
    if !warm {
        LaunchTerminal::Cold
    } else if kept_published {
        LaunchTerminal::Resumed
    } else {
        LaunchTerminal::Unconfirmed
    }
}

fn publish_kept_if_ready(
    state: &mut QoderTurn,
    emit: &mut dyn FnMut(&Emitted),
    bindings: &[secret::BoundSecret],
    model: &str,
) -> Result<(), KeptError> {
    let Some(kept) = state.kept.as_mut().filter(|kept| !kept.published) else {
        return Ok(());
    };
    kept.publish(&mut state.session_meta, emit, bindings, model)
}
