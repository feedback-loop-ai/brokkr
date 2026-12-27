//! The Git questions of one gate-read observation, each under the one
//! deadline and answer bound of a Git question (#1088).

use std::cell::OnceCell;
use std::process::{Command, ExitStatus, Output};
use std::rc::Rc;

use brokkr_hands::hands::{
    bounded_output, bounded_output_with_input, bounded_output_within, Unanswered,
};
use thiserror::Error;

/// Why a question of one observation got no answer, once one got none.
/// After it no other is asked: a repository that stalls one read stalls the
/// next, and the observation is unreadable either way. Its clones are the
/// same observation's.
#[derive(Clone, Debug, Default)]
pub(super) struct Questions {
    unanswered: Rc<OnceCell<Unanswered>>,
}

impl Questions {
    /// The answer `question` gets, or none where it, or one before it, got
    /// none.
    pub(super) fn ask<T, E>(
        &self,
        question: impl FnOnce() -> Result<T, E>,
        unanswered: impl FnOnce(&E) -> Option<&Unanswered>,
    ) -> Option<T> {
        if self.cause().is_some() {
            return None;
        }
        let answer = question();
        if let Some(cause) = answer.as_ref().err().and_then(unanswered) {
            self.unanswered.get_or_init(|| cause.clone());
        }
        answer.ok()
    }

    /// Why Git gave this observation no answer, where it gave none.
    pub(super) fn cause(&self) -> Option<&Unanswered> {
        self.unanswered.get()
    }

    /// The output `command` gives this observation.
    pub(super) fn output(&self, command: &mut Command) -> Option<Output> {
        self.ask(|| bounded_output(command), all_unanswered)
    }

    /// The output `command` gives this observation for `stdin`.
    pub(super) fn output_with_input(&self, command: &mut Command, stdin: &[u8]) -> Option<Output> {
        self.ask(|| bounded_output_with_input(command, stdin), all_unanswered)
    }
}

fn all_unanswered(cause: &Unanswered) -> Option<&Unanswered> {
    Some(cause)
}

#[derive(Debug, Error)]
pub(super) enum BoundedReadError {
    #[error(transparent)]
    Unanswered(#[from] Unanswered),
    #[error("exit status {0}")]
    Git(ExitStatus),
}

impl BoundedReadError {
    /// Why Git gave no answer at all. An answer past its caller's own limit
    /// is one.
    pub(super) fn unanswered(&self) -> Option<&Unanswered> {
        match self {
            Self::Unanswered(Unanswered::OverBound) | Self::Git(_) => None,
            Self::Unanswered(cause) => Some(cause),
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn bounded_read_error_unanswered_classifies_all_variants() {
        let over = BoundedReadError::Unanswered(Unanswered::OverBound);
        assert!(over.unanswered().is_none());

        let git = BoundedReadError::Git(ExitStatus::from_raw(1 << 8));
        assert!(git.unanswered().is_none());

        let deadline = BoundedReadError::Unanswered(Unanswered::Deadline);
        assert_eq!(deadline.unanswered(), Some(&Unanswered::Deadline));
    }
}
