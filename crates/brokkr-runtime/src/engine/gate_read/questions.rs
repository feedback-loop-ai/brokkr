//! The Git questions of one gate-read observation, each under the one
//! deadline and answer bound of a Git question (#1088).

use std::cell::Cell;
use std::process::{Command, ExitStatus, Output};
use std::rc::Rc;

use brokkr_hands::hands::{bounded_output, bounded_output_within, GitPinError, Unanswered};
use thiserror::Error;

use crate::snapshot::SnapshotError;

/// Whether every question of one observation was answered so far. Once one
/// was not, no other is asked: a repository that stalls one read stalls the
/// next, and the observation is unreadable either way. Its clones are the
/// same observation's.
#[derive(Clone, Debug, Default)]
pub(super) struct Questions {
    unanswered: Rc<Cell<bool>>,
}

impl Questions {
    /// The answer `question` gets, or none where it, or one before it, got
    /// none.
    pub(super) fn ask<T, E>(
        &self,
        question: impl FnOnce() -> Result<T, E>,
        stalled: impl FnOnce(&E) -> bool,
    ) -> Option<T> {
        if self.unanswered.get() {
            return None;
        }
        let answer = question();
        if let Err(error) = &answer {
            self.unanswered.set(stalled(error));
        }
        answer.ok()
    }

    /// The output `command` gives this observation.
    pub(super) fn output(&self, command: &mut Command) -> Option<Output> {
        self.ask(|| bounded_output(command), |_| true)
    }
}

/// Did `error` come of a Git that gave no answer?
pub(super) fn pin_unanswered(error: &GitPinError) -> bool {
    matches!(error, GitPinError::Unanswered { .. })
}

/// [`pin_unanswered`] for the checks the snapshot shares.
pub(super) fn check_unanswered(error: &SnapshotError) -> bool {
    match error {
        SnapshotError::Pin(error) => pin_unanswered(error),
        error => matches!(error, SnapshotError::Unanswered { .. }),
    }
}

#[derive(Debug, Error)]
pub(super) enum BoundedReadError {
    #[error(transparent)]
    Unanswered(#[from] Unanswered),
    #[error("exit status {0}")]
    Git(ExitStatus),
}

impl BoundedReadError {
    /// Did Git give no answer at all? An answer past its caller's own limit
    /// is one.
    pub(super) fn stalled(&self) -> bool {
        matches!(self, Self::Unanswered(cause) if *cause != Unanswered::OverBound)
    }
}

/// What `command` prints on a success, or none where that is longer than
/// `limit`.
pub(super) fn read_bounded_output(
    command: &mut Command,
    limit: usize,
) -> Result<Option<Vec<u8>>, BoundedReadError> {
    match bounded_output_within(command, limit) {
        Ok(out) if out.status.success() => Ok(Some(out.stdout)),
        Ok(out) => Err(BoundedReadError::Git(out.status)),
        Err(Unanswered::OverBound) => Ok(None),
        Err(cause) => Err(cause.into()),
    }
}
