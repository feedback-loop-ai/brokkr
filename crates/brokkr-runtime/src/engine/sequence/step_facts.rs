//! The pure step facts a sequence's settling reads: its driver's stderr,
//! the step's own result vocabulary and its word's binding (decision 0109
//! ruling 2), the change a
//! dialect step expands, and a dialect step's outcome. Moved out of
//! `sequence.rs` mechanically so that file stays within ruling 4's 800-line
//! ceiling (decision 0103 slice 4c2b); no behaviour changed.

use brokkr_core::chain::StageIndex;
use brokkr_core::findings::WordRefusal;
use brokkr_protocol::AttemptOutcome;
use serde_json::Value;

use super::super::{verdict::bind_word, DriverRun, Unproven};
use crate::bundle::{DialectExecution, Invocation, SeatClass, SequenceStep, StepBody};

/// Whether a dialect step's argv or state names `{change}`.
pub(crate) fn needs_change(execution: &DialectExecution) -> bool {
    execution
        .argv
        .iter()
        .chain(execution.state.iter().flatten())
        .any(|token| token.contains("{change}"))
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum StepVocabularyProblem<'a> {
    #[error("has no 'result' string")]
    MissingWord,
    #[error("reported '{word}', outside its declared results {allowed:?}")]
    UndeclaredWord {
        word: &'a str,
        allowed: &'a [String],
    },
    #[error("reported a word that was refused: {0}")]
    Binding(#[source] WordRefusal),
}

/// What is wrong with a step's result against its own vocabulary, if
/// anything, and then, at a gate step or a panel step's engine-written
/// aggregate, against its word's binding to its findings and to the
/// residual pair its seat compiles (decision 0109 ruling 2). A refused
/// word is the step's failure; it is never rewritten.
pub(super) fn vocabulary_problem<'a>(
    step: &'a SequenceStep,
    result: &'a Value,
    gate_read: bool,
) -> Option<StepVocabularyProblem<'a>> {
    match result.get("result").and_then(Value::as_str) {
        None => Some(StepVocabularyProblem::MissingWord),
        Some(word) if !step.results.iter().any(|allowed| allowed == word) => {
            Some(StepVocabularyProblem::UndeclaredWord {
                word,
                allowed: &step.results,
            })
        }
        Some(word) if binds_its_word(step) => (result.as_object())
            .and_then(|result| bind_word(result, word, step.residual, gate_read).err())
            .map(StepVocabularyProblem::Binding),
        Some(_) => None,
    }
}

/// Whether `step`'s word is a verdict ruling 2 binds: a gate step's, or
/// the aggregate a panel step's engine writes, whatever its members' class.
pub(in crate::engine) fn binds_its_word(step: &SequenceStep) -> bool {
    step.class == SeatClass::Gate
        || matches!(step.body, StepBody::Invocation(Invocation::Panel { .. }))
}

/// Whether the sequence's seat declares `change`, as its steps were
/// compiled from the seat scope: a select case's sequence reads it the
/// same way a plain seat's does, never by its site label (#1221 E).
pub(super) fn declares_change(steps: &[SequenceStep]) -> bool {
    steps.iter().any(|step| step.declares_change)
}

pub(crate) fn nearest_change(
    context: &Value,
    stage_index: &StageIndex,
    phase: &str,
) -> Option<String> {
    crate::phase_name::change_source_phases(stage_index, phase)
        .into_iter()
        .find_map(|key| {
            context
                .pointer(&format!(
                    "/results/{key}/inputs/{}",
                    brokkr_core::policy::CHANGE
                ))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
}

pub(crate) fn expand_dialect_argv(argv: &[String], change: &str) -> Vec<String> {
    argv.iter()
        .map(|token| token.replace("{change}", change))
        .collect()
}

/// A step driver's retained stderr, which its settling tells once the
/// attempt's terminal event is appended (#1199); a driver that never
/// spawned retained none.
pub(super) fn retained_stderr(run: &DriverRun) -> Option<String> {
    match run {
        DriverRun::SpawnFailed(_) => None,
        DriverRun::Ran(report) => Some(report.stderr.clone()),
    }
}

/// A dialect step's outcome, and into `evidence` what its terminal event
/// carries when its tree is not proven over (#403).
pub(crate) fn dialect_attempt_outcome(run: DriverRun, evidence: &mut Unproven) -> AttemptOutcome {
    match run {
        DriverRun::SpawnFailed(error) => AttemptOutcome::Failed { error },
        DriverRun::Ran(report) => {
            *evidence = Unproven::seat(&report);
            report.settled_outcome()
        }
    }
}

/// Replay-safety facts extracted from a dialect step's driver run before
/// consuming it: executed site labels (empty only when the driver never began
/// work) and whether a decision 0079 transport limit was exceeded (#434).
pub(crate) fn dialect_step_replay_facts(run: &DriverRun, label: &str) -> (Vec<String>, bool) {
    match run {
        DriverRun::SpawnFailed(_) => (Vec::new(), false),
        DriverRun::Ran(report) => {
            let executed = if super::super::failed_to_start(report) {
                Vec::new()
            } else {
                vec![label.to_string()]
            };
            (executed, report.transport_limit_exceeded)
        }
    }
}

#[cfg(test)]
#[path = "step_facts_tests.rs"]
mod tests;
