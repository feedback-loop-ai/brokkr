//! Private Git common-directory lifecycle for boxed attempts in linked Git
//! worktrees (decision 0138 ruling 7 and decision 0153, closing #851).
//!
//! At admission, any boxed attempt whose workspace is a linked worktree
//! validates the worktree fail-closed and stages a private common directory
//! (with shared `objects/` read-only, private `refs/`/`HEAD`/`config`/
//! `packed-refs`/`worktrees/<name>/`, and pre-attempt baselines for the
//! branch and the run's `refs/forge/*` anchors). At attempt end, only new
//! objects reachable from the tree's branch and the run's own anchors are
//! promoted back via atomic compare-and-swap before the attempt concludes.

use std::io::Write;
use std::path::Path;

use brokkr_core::gate_moved_head::{self, MovedHead};
use brokkr_hands::hands::{
    detect_linked_scope, keep_store, keep_store_unsettled, promote_seat_commits,
    stage_seat_store_for_box, validate_linked_scope, BranchPolicy, GitFacts, GitScope, KeptStore,
    Promotion, ScopeRefusal, SeatGitStore, StoreError,
};
use brokkr_protocol::{AttemptOutcome, Cleanup};
use thiserror::Error;

use super::{DriverRun, Engine, EngineError};

/// Why a boxed attempt's private Git common directory could not be staged.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PrivateGitError {
    #[error(transparent)]
    Scope(#[from] ScopeRefusal),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Why a sequence's private Git store could not promote at normal completion.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum SequencePrivateGitError {
    #[error("{}", gate_moved_head::encode(.moved))]
    GateMovedHead { moved: MovedHead },
    #[error(transparent)]
    Promotion(#[from] Box<KeptStore<StoreError>>),
}

/// Why a sequence's private Git store was kept on disk when a gate step
/// tripped `GATE-MOVED-HEAD` or `GATE-CHANGED-TREE`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum GateDefectKeep {
    #[error(
        "a gate step tripped a HEAD/tree defect while child processes were not proven settled"
    )]
    UnsettledGateDefect,
    #[error("a gate step tripped a HEAD/tree defect after an earlier work step committed in the private store")]
    PriorWorkCommitted,
}

/// Why an attempt's leftover private Git store was kept on disk during
/// fallback settlement (such as an `EngineError` exit or unsettled probe).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum SettlementKeep {
    #[error("attempt settlement aborted with an engine error while child processes were not proven settled: {cause}")]
    UnsettledEngineError { cause: String },
    #[error("attempt settlement aborted with an engine error after commits advanced the private branch: {cause}")]
    EngineErrorWithCommits { cause: String },
    #[error("the attempt's processes were not proven settled at settlement")]
    UnsettledLeftover,
    #[error("unpromoted commits remained in the private store at attempt settlement")]
    UnpromotedCommits,
}

/// Validate `workdir` and stage a private Git common directory when it is a
/// linked Git worktree (including any Brokkr worktree record from Slice 1).
/// Returns `Ok(None)` for non-Git workspaces, primary checkouts (root or
/// subdirectory), submodules, and `--separate-git-dir` checkouts.
pub(super) fn prepare_for_attempt(
    workdir: &Path,
    git: &GitFacts,
    run_id: &str,
    branch_policy: BranchPolicy,
) -> Result<Option<(GitScope, SeatGitStore)>, PrivateGitError> {
    let Some(scope) = detect_linked_scope(workdir, git)? else {
        return Ok(None);
    };
    validate_linked_scope(&scope)?;
    let store = stage_seat_store_for_box(&scope, Some(run_id), branch_policy)?;
    Ok(Some((scope, store)))
}

/// Whether `cleanup` proves every process of the attempt gone: the one
/// settled predicate a private store's promotion and a gate's private `HEAD`
/// check both read.
pub(super) fn settled(cleanup: &Cleanup) -> bool {
    matches!(cleanup, Cleanup::Settled)
}

/// Promote commits and scoped run anchors after a boxed seat has finished.
/// When `settled` is false, refuses promotion and preserves the staged
/// store intact WITHOUT running `reclaim` so a live child process's
/// `worktrees/<name>` and private index are never mutated underneath it.
pub(super) fn promote_after_run(
    private_git: Option<(GitScope, SeatGitStore)>,
    settled: bool,
) -> Result<Option<Promotion>, Box<KeptStore<StoreError>>> {
    let Some((scope, store)) = private_git else {
        return Ok(None);
    };
    if !settled {
        return Err(Box::new(keep_store_unsettled(
            store,
            StoreError::UnsettledAttempt,
        )));
    }
    promote_seat_commits(store, &scope)
}

/// Apply post-run private-git promotion to a single-driver attempt result
/// before `conclude_single_at` observes `HEAD` or appends its terminal event.
/// Preserves an already-`Indeterminate` seat outcome rather than downgrading
/// it to `Failed` when promotion also fails.
pub(super) fn apply_to_single(private_git: Option<(GitScope, SeatGitStore)>, run: &mut DriverRun) {
    let DriverRun::Ran(report) = run else {
        drop(private_git);
        return;
    };
    match promote_after_run(private_git, settled(&report.cleanup)) {
        Ok(Some(promotion)) => {
            report.stderr.push_str(&promotion.summary());
            report.stderr.push('\n');
        }
        Ok(None) => {}
        Err(kept) => {
            let reason = kept.to_string();
            report.stderr.push_str(&reason);
            report.stderr.push('\n');
            let refused = match report.refused.as_ref().unwrap_or(&report.outcome) {
                AttemptOutcome::Indeterminate { reason: existing } => {
                    AttemptOutcome::Indeterminate {
                        reason: format!("{existing}; {reason}"),
                    }
                }
                AttemptOutcome::Succeeded { .. } | AttemptOutcome::Failed { .. } => {
                    AttemptOutcome::Failed { error: reason }
                }
            };
            report.refused = Some(refused);
        }
    }
}

impl Engine {
    /// Whether a gate's private `HEAD` check judges an attempt whose
    /// processes `settled`: only a settled one, over a staged private store,
    /// under an armed effect span.
    pub(super) fn judges_private_head(&self, settled: bool) -> bool {
        settled && self.attempt.private_git.is_some() && self.attempt.spans.is_effect_armed()
    }

    /// Close the armed effect span over a gate's private store. When it found
    /// a moved `HEAD` or a changed tree, which it journaled, the store is
    /// dropped unpromoted and the attempt ends there.
    pub(super) fn private_head_defect(
        &mut self,
        effect_id: &str,
        attempt_id: &str,
    ) -> Result<bool, EngineError> {
        let defect = self.finish_gate_head_check(
            super::heads::Span::Effect,
            effect_id,
            Some(attempt_id.to_string()),
        )?;
        if defect.is_some() {
            let _ = self.attempt.private_git.take();
        }
        Ok(defect.is_some())
    }

    /// Promote or refuse a sequence's private Git store at normal sequence
    /// completion (`finish_sequence_with`). Checks `gate_only` against the
    /// private store BEFORE promoting so a gate commit can never land on the
    /// host branch.
    pub(super) fn promote_sequence_private_git(
        &mut self,
        gate_only: bool,
        all_settled: bool,
    ) -> Result<(), SequencePrivateGitError> {
        if gate_only
            && self
                .attempt
                .private_git
                .as_ref()
                .is_some_and(|(_, store)| store.branch_moved())
        {
            let (_, store) = self.attempt.private_git.take().expect("checked above");
            let moved = MovedHead {
                head_at_start: store.baseline().map(str::to_string),
                head_at_end: store.read_head(),
            };
            if !all_settled {
                let kept = keep_store_unsettled(store, StoreError::UnsettledAttempt);
                self.append_kept_notice_to_stderr(&kept.to_string());
            }
            return Err(SequencePrivateGitError::GateMovedHead { moved });
        }
        promote_after_run(self.attempt.private_git.take(), all_settled)
            .map(|_| ())
            .map_err(SequencePrivateGitError::Promotion)
    }

    /// Observe the work step's private HEAD before a later step can reset it.
    pub(super) fn changed_private_head(&self) -> Option<String> {
        let (_, store) = self.attempt.private_git.as_ref()?;
        store
            .read_head()
            .filter(|head| Some(head.as_str()) != store.baseline())
    }

    /// Settle a sequence's private Git store when a gate step trips
    /// `GATE-MOVED-HEAD` or `GATE-CHANGED-TREE`: preserves the store intact
    /// without reclaiming whenever any child is unsettled, preserves prior
    /// settled work commits via `keep_store` so they are never destroyed, and
    /// discards only pure settled gate stores with no prior work commits.
    pub(super) fn settle_gate_defect_private_git(
        &mut self,
        work_head: Option<String>,
        all_settled: bool,
    ) -> Option<Box<KeptStore<GateDefectKeep>>> {
        let (_, store) = self.attempt.private_git.take()?;
        if !all_settled {
            return Some(Box::new(keep_store_unsettled(
                store,
                GateDefectKeep::UnsettledGateDefect,
            )));
        }
        if let Some(head) = work_head {
            let mut kept = keep_store(store, GateDefectKeep::PriorWorkCommitted);
            if let KeptStore::Reclaimed { reference, .. } = &mut kept {
                // Reclaim removes reflogs. Give the operator the observed
                // object ID even if the gate moved the branch back.
                *reference = head;
            }
            return Some(Box::new(kept));
        }
        drop(store);
        None
    }

    /// Append a `KeptStore` recovery notice onto the active attempt stderr
    /// before `append_gate_defect` names and tells it to the operator.
    pub(super) fn append_kept_notice_to_stderr(&mut self, notice: &str) {
        match &mut self.attempt.stderr.active {
            Some(existing) if !existing.is_empty() => {
                if !existing.ends_with('\n') {
                    existing.push('\n');
                }
                existing.push_str(notice);
            }
            slot => *slot = Some(notice.to_string()),
        }
    }

    /// Settle a sequence's private Git store on non-success / early exit
    /// (step failure, indeterminate, dialect error, vocabulary refusal), and
    /// append the kept store's notice to `words`, the step's error or
    /// reason, when the store is kept.
    pub(super) fn settle_non_success_sequence_private_git(
        &mut self,
        work_ran: bool,
        all_settled: bool,
        words: &mut String,
    ) {
        if let Some(kept) = self.non_success_kept_store(work_ran, all_settled) {
            words.push_str("; ");
            words.push_str(&kept.to_string());
        }
    }

    /// Promotes settled work-step commits consistently with the single-seat
    /// path, NEVER promotes a gate-only branch move, and preserves the store
    /// intact without reclaiming whenever any step was unsettled.
    fn non_success_kept_store(
        &mut self,
        work_ran: bool,
        all_settled: bool,
    ) -> Option<Box<KeptStore<StoreError>>> {
        self.attempt.private_git.as_ref()?;
        if !all_settled {
            return promote_after_run(self.attempt.private_git.take(), false).err();
        }
        if !work_ran
            && self
                .attempt
                .private_git
                .as_ref()
                .is_some_and(|(_, store)| store.branch_moved())
        {
            let _ = self.attempt.private_git.take();
            return None;
        }
        promote_after_run(self.attempt.private_git.take(), true).err()
    }

    /// Settle any private Git store still held when `Engine::settle` or
    /// `Engine::settle_probe` exits (including `EngineError` exits): keeps
    /// the store intact without reclaiming when processes are unsettled,
    /// keeps it reclaimed when the branch advanced without promotion, and
    /// drops it cleanly only when settled with no commits.
    pub(super) fn settle_leftover_private_git(&mut self, unproven: bool, engine_err: Option<&str>) {
        let Some((_, store)) = self.attempt.private_git.take() else {
            return;
        };
        if unproven {
            let cause = match engine_err {
                Some(err) => SettlementKeep::UnsettledEngineError {
                    cause: err.to_string(),
                },
                None => SettlementKeep::UnsettledLeftover,
            };
            let kept = keep_store_unsettled(store, cause);
            let _ = writeln!(self.told, "{kept}");
        } else if store.branch_moved() {
            let cause = match engine_err {
                Some(err) => SettlementKeep::EngineErrorWithCommits {
                    cause: err.to_string(),
                },
                None => SettlementKeep::UnpromotedCommits,
            };
            let kept = keep_store(store, cause);
            let _ = writeln!(self.told, "{kept}");
        } else {
            drop(store);
        }
    }
}

#[cfg(test)]
mod tests;
