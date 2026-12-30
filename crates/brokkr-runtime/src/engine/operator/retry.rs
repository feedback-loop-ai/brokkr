//! Member retry admission over the deciding fold (0093 rulings 1 and 2).
use brokkr_core::fold::{concluded, fold, ReceiptReason, Refusal};
use brokkr_store::StoreError;
use uuid::Uuid;

use super::{
    acceptance_refusal, accepted_at, disposition::input_refusal, ports::seal_pair, receipt,
    Commanded, EngineError, EventEnvelope, FencedCommandOutcome, Head, OperatorCommand, RunState,
    FENCE_ATTEMPTS,
};
use crate::engine::carry::{
    carry_plan,
    facts::{read_visit, PanelAttempt},
    record::{RetryArgs, Tag},
    CarryRefusal,
};
use crate::engine::{Engine, EngineStore};

/// A refusal writes nothing; a disposition was journaled under the operator fence.
#[derive(Debug)]
pub enum MemberRetryOutcome {
    FoldRefused(brokkr_core::fold::Refusal),
    CarryRefused(CarryRefusal),
    Disposed(FencedCommandOutcome),
}

pub(crate) struct RetryRead {
    deciding: (RunState, Head),
    events: Vec<EventEnvelope>,
    attempts: Vec<PanelAttempt>,
}

impl Engine {
    pub(crate) fn read_member_retry(
        store: &mut EngineStore,
        run: &str,
    ) -> Result<Result<RetryRead, MemberRetryOutcome>, EngineError> {
        let events = store.load(run)?;
        let deciding = deciding_fold(store, run, &events)?;
        if let Some(refusal) = acceptance_refusal(&deciding.0, OperatorCommand::Retry) {
            return Ok(Err(MemberRetryOutcome::FoldRefused(refusal)));
        }
        let attempts = match read_visit(&events, &deciding.0, u64::MAX) {
            Ok(attempts) => attempts,
            Err(refusal) => return Ok(Err(MemberRetryOutcome::CarryRefused(refusal))),
        };
        Ok(Ok(RetryRead {
            deciding,
            events,
            attempts,
        }))
    }

    pub(crate) fn retry_members(
        &mut self,
        read: RetryRead,
        names: &[String],
        operator: &str,
        reason: &str,
    ) -> Result<MemberRetryOutcome, EngineError> {
        self.retry_members_racing(read, names, operator, reason, |_| {})
    }

    pub(crate) fn retry_members_racing(
        &mut self,
        read: RetryRead,
        names: &[String],
        operator: &str,
        reason: &str,
        before_command: impl FnMut(&str),
    ) -> Result<MemberRetryOutcome, EngineError> {
        let facts = match self.carry_facts(&read.events, &read.deciding.0, read.attempts) {
            Ok(facts) => facts,
            Err(refusal) => return Ok(MemberRetryOutcome::CarryRefused(refusal)),
        };
        let names: Vec<_> = names.iter().cloned().map(Tag).collect();
        let plan = match carry_plan(&facts, &names) {
            Ok(plan) => plan,
            Err(refusal) => return Ok(MemberRetryOutcome::CarryRefused(refusal)),
        };
        let args = serde_json::to_value(RetryArgs {
            members: Some(plan.fresh()),
        })
        .expect("retry args serialize");
        let request = Commanded {
            command: OperatorCommand::Retry,
            operator,
            reason,
            args,
        };
        dispose(
            &mut self.store,
            &self.run_id,
            read.deciding.1,
            request,
            before_command,
        )
    }
}

fn deciding_fold(
    store: &mut EngineStore,
    run: &str,
    events: &[EventEnvelope],
) -> Result<(RunState, Head), EngineError> {
    super::decided_with(run, events, |account| store.carry(account))
}

/// Only the head whose panel facts we checked can accept the retry. A peer
/// can take that head away, but a re-read can only fence the rejection.
/// The hook sees the same command id on every attempt, including a lost fence.
fn dispose(
    store: &mut EngineStore,
    run: &str,
    mut head: Head,
    request: Commanded<'_>,
    mut before_command: impl FnMut(&str),
) -> Result<MemberRetryOutcome, EngineError> {
    let rejected = |why, at: &Head| receipt::answered(ReceiptReason::Refusal(why), at);
    if let Some(why) = input_refusal(&request) {
        return Ok(MemberRetryOutcome::Disposed(rejected(why, &head)));
    }
    let id = Uuid::new_v4().to_string();
    let mut refusal = None;
    let mut remaining = FENCE_ATTEMPTS;
    loop {
        let pair = seal_pair(run, &head, &id, &request, refusal);
        before_command(&id);
        match store.append_member_retry(run, (head.seq, &head.hash), &pair) {
            Ok(()) => {
                fold(&store.load(run)?)?;
                let outcome = match refusal {
                    None => accepted_at(&pair[1]),
                    Some(why) => rejected(why, &Head::of(&pair[1])),
                };
                return Ok(MemberRetryOutcome::Disposed(outcome));
            }
            Err(StoreError::HeadMoved {
                expected_seq,
                found_seq,
            }) => {
                remaining -= 1;
                if remaining == 0 {
                    return Err(EngineError::JournalMoved {
                        run_id: run.into(),
                        expected_seq,
                        found_seq,
                    });
                }
                let events = store.load(run)?;
                let (state, tip) = deciding_fold(store, run, &events)?;
                if concluded(&state).is_some() {
                    return Ok(MemberRetryOutcome::FoldRefused(Refusal::AfterTerminal));
                }
                head = tip;
                refusal = Some(Refusal::LostFence);
            }
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests;
