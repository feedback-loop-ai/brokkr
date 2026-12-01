//! How the fold reads an operator's command and its acceptance, moved out
//! of `fold.rs`, which `release` would take past its 800 lines (decision
//! 0065 slice two, U8e3; operator ruling of 2026-10-11).

use super::{out_of_place, terminal, Cursor, EventEnvelope, FoldError, Run, RunState, Status};
use crate::payload;

/// The commands an operator gives a live run, through `brokkr runs operator`
/// or the Looper bridge, and the word the journal records for each. A
/// word outside the set can still reach the journal as an
/// `operator/commanded` on a live run (the bridge journals the word it
/// was sent), and an acceptance of one folds to
/// [`FoldError::UnknownCommand`]. The bridge's door answers a word it
/// does not take on a terminal run, and a reserved annotation word, with
/// nothing journaled (decision 0108 ruling 4, #440 fix round 440c4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperatorCommand {
    /// Moves a parked run back to running, into the phase it parked in.
    Retry,
    /// Concludes the run wherever it stands, riding an in-flight attempt
    /// to its boundary first.
    Stop,
    /// Releases the writer reservation of a run's ended attempts on the
    /// operator's attestation that every process they owned has ended
    /// (decision 0065 slice two, U8e3). It moves nothing: the attempts stay
    /// as they ended, and the run where it stands.
    Release,
    /// Lifts a waiting run's recorded provider cool-down on its open effect
    /// (decision 0106 ruling 3, slice 0106c3b). It moves nothing: the run
    /// stays at `ExecuteEffect`, and the acceptance's grant rows authorize
    /// one early probe per cooled site.
    Lift,
}

impl OperatorCommand {
    /// Every command, in the order `brokkr runs operator` names them.
    pub const ALL: [OperatorCommand; 4] = [
        OperatorCommand::Retry,
        OperatorCommand::Stop,
        OperatorCommand::Release,
        OperatorCommand::Lift,
    ];

    /// The word `operator/commanded` records.
    pub const fn as_str(self) -> &'static str {
        match self {
            OperatorCommand::Retry => "retry",
            OperatorCommand::Stop => "stop",
            OperatorCommand::Release => "release",
            OperatorCommand::Lift => "lift",
        }
    }

    /// The command a typed or journaled word names, or `None` for a word
    /// outside the set.
    pub fn parse(word: &str) -> Option<OperatorCommand> {
        Self::ALL
            .into_iter()
            .find(|command| command.as_str() == word)
    }
}

/// Why an operator command was refused: the word `operator/rejected`
/// journals as its `reason`. Two kinds of refusal share it. A command
/// the run could never have taken names its condition; a command that
/// was legal when asked and illegal by the time its disposition was
/// written is [`Refusal::LostFence`], a run that moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not a word in [`OperatorCommand`].
    CommandNotAllowed,
    /// The run had already reached `Completed`/`Stopped`. Named for the
    /// [`FoldError`] an acceptance there would mint, since that error is
    /// what the refusal exists to prevent.
    AfterTerminal,
    /// `retry` asked of a run that is not parked.
    RunNotAwaitingOperator,
    /// `lift` asked of a run that is not waiting on a recorded cool-down at
    /// an open effect (decision 0106 ruling 3).
    RunNotWaiting,
    /// `retry` asked of a run parked before it entered any phase (a
    /// selector with no strategy and no default parks at `Start`), so
    /// there is no phase to return to.
    NoPhaseToRetry,
    /// The run moved beneath the command: legal when the operator asked,
    /// illegal by the time the disposition was written.
    LostFence,
    /// The caller's cursor no longer describes the run's head: the
    /// fenced path's word for a race, `LostFence`'s counterpart on the
    /// side that HAS a cursor to be stale.
    StaleCursor,
    /// A replayed command id whose `operator/commanded` is journaled with
    /// no disposition after it.
    IncompleteCommandReplay,
    /// A replayed rejection whose journaled payload carries no reason.
    PreviouslyRejected,
    /// A retry or lift was asked without a nonblank operator.
    EmptyOperator,
    /// A retry or lift was asked without a nonblank reason.
    EmptyReason,
}

impl Refusal {
    pub(super) const WORDS: [(Refusal, &'static str); Refusal::EmptyReason as usize + 1] = [
        (Refusal::CommandNotAllowed, "command_not_allowed"),
        (Refusal::AfterTerminal, "after_terminal"),
        (Refusal::RunNotAwaitingOperator, "run_not_awaiting_operator"),
        (Refusal::RunNotWaiting, "run_not_waiting"),
        (Refusal::NoPhaseToRetry, "no_phase_to_retry"),
        (Refusal::LostFence, "lost_fence"),
        (Refusal::StaleCursor, "stale_cursor"),
        (
            Refusal::IncompleteCommandReplay,
            "incomplete_command_replay",
        ),
        (Refusal::PreviouslyRejected, "previously_rejected"),
        (Refusal::EmptyOperator, "empty_operator"),
        (Refusal::EmptyReason, "empty_reason"),
    ];

    /// The word the journal or a refusal receipt records.
    pub const fn word(self) -> &'static str {
        Self::WORDS[self as usize].1
    }
}

/// Would an `operator/accepted` for `command` fold against this state,
/// and if not, which condition refuses it? The one rule both sides read:
/// [`fold`](super::fold) refuses an acceptance this names, and the engine asks it
/// before writing one, because events are immutable and an acceptance
/// that lands where fold refuses it is a journal that stops folding from
/// that seq on.
///
/// Whether the acceptance disposes of the command still pending is the
/// other half of fold's check, and is the writer's to fence: this rule
/// reads the run, not the command queue.
/// - A run that has gone `Completed`/`Stopped` takes no acceptance.
/// - `retry` moves a run from parked back to running, so it needs the
///   run still parked, and a phase to return to.
/// - `stop` is a live kill switch and lands wherever a live run stands, and
///   `release`, which moves nothing, lands wherever one stands too.
/// - `lift` moves nothing and lands only while the run is executing an open
///   effect with a recorded provider wait.
pub fn acceptance_refusal(state: &RunState, command: OperatorCommand) -> Option<Refusal> {
    if terminal(state.run.status()) {
        return Some(Refusal::AfterTerminal);
    }
    match command {
        OperatorCommand::Retry if state.run.status() != Status::AwaitingOperator => {
            Some(Refusal::RunNotAwaitingOperator)
        }
        OperatorCommand::Retry if state.phase.is_none() => Some(Refusal::NoPhaseToRetry),
        OperatorCommand::Lift if !is_waiting(state) => Some(Refusal::RunNotWaiting),
        OperatorCommand::Retry
        | OperatorCommand::Stop
        | OperatorCommand::Release
        | OperatorCommand::Lift => None,
    }
}

fn is_waiting(state: &RunState) -> bool {
    matches!(state.run, Run::Running(Cursor::ExecuteEffect { .. })) && state.waiting.is_some()
}

/// Which command `brokkr runs operator retry` journals for `state`:
/// [`OperatorCommand::Lift`] when the run is waiting on a recorded provider
/// cool-down at an open effect, and [`OperatorCommand::Retry`] everywhere
/// else (decision 0106 ruling 3, slice 0106c3b).
pub fn retry_command(state: &RunState) -> OperatorCommand {
    match is_waiting(state) {
        true => OperatorCommand::Lift,
        false => OperatorCommand::Retry,
    }
}

pub(super) fn command(state: &mut RunState, event: &EventEnvelope) -> Result<(), FoldError> {
    let commanded = payload::OperatorCommanded::read(event)?;
    let (command_id, command) = (commanded.command_id, commanded.command);
    state.pending_command = Some((command_id.to_string(), command.to_string()));
    Ok(())
}

pub(super) fn accept(state: &mut RunState, event: &EventEnvelope) -> Result<(), FoldError> {
    let command_id = payload::OperatorAccepted::read(event)?.command_id;
    let Some((pending_id, command)) = state.pending_command.take() else {
        return Err(FoldError::NoMatchingCommand { seq: event.seq });
    };
    if pending_id != command_id {
        return Err(FoldError::NoMatchingCommand { seq: event.seq });
    }
    let Some(command) = OperatorCommand::parse(&command) else {
        return Err(FoldError::UnknownCommand {
            seq: event.seq,
            command,
        });
    };
    // `acceptance_refusal`'s terminal answer never reaches here: the
    // relation refuses every event after a terminal first. What is left
    // is a retry with nothing to return to.
    if acceptance_refusal(state, command).is_some() {
        return Err(out_of_place(state, event));
    }
    match command {
        OperatorCommand::Retry => {
            state.stop_accepted_seq = None;
            state.run = Run::Running(Cursor::RequestEffect);
        }
        // `brokkr runs operator` is a live kill switch: it journals the
        // command AND its acceptance without reading the run's cursor
        // first, so a stop legitimately lands wherever the run stands.
        // It always reaches a conclusion; only WHEN differs. Mid-flight
        // it rides — the attempt is untouched, its checkpoints keep
        // applying, and the effect's own boundary (result, failure, or
        // indeterminate close) concludes the run per it, so decision
        // 0006's attempt bounds are never truncated. Anywhere else there
        // is no attempt to wait for, so the run concludes where it
        // stands: parked (the operator answering a park with "stop") and
        // running between effects are the same sentence, finished at the
        // first position the journal offers.
        OperatorCommand::Stop => {
            state.stop_accepted_seq = Some(event.seq);
            if let Run::Running(Cursor::EffectInFlight { stop_rides, .. }) = &mut state.run {
                *stop_rides = true;
            } else {
                state.run = Run::Running(Cursor::Stop);
            }
        }
        // The reservation's release and a provider cool-down's lift are the
        // engine's to effect; the run and its open or ended effects stand as
        // they were.
        OperatorCommand::Release | OperatorCommand::Lift => {}
    }
    Ok(())
}
