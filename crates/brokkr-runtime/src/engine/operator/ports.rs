//! Backend-agnostic operator verbs over [`DynJournal`] (`#1455` Slice 2B).
//!
//! Shares fold admission ([`acceptance_refusal`], [`concluded`],
//! [`retry_command`]), input preflight ([`input_refusal`]), run locking
//! ([`run_lock::take_for_journal`]), broker reservation release
//! ([`attested_with`]), cause validation ([`checked_with`]), and typed
//! event-payload writers ([`payloads`]) with the monolithic SQLite verbs while
//! committing `operator/commanded` + its disposition atomically in one fenced
//! batch via [`brokkr_store::ports::Journal::append_envelopes_if_head`].

use std::path::Path;

use brokkr_core::{
    ending::ended,
    envelope::EventType,
    fold::{
        acceptance_refusal, concluded, fold, retry_command, Cursor, OperatorCommand, Refusal, Run,
        RunState,
    },
    EventEnvelope,
};
use brokkr_store::ports::{CooldownPorts, DynJournal, NewEvent, ProviderLifts};
use brokkr_store::{QueueRefusal, Store, StoreError};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use super::conclusion::{operator_stop_reason, ConcludeRefusal};
use super::disposition::{input_refusal, Commanded};
use super::ending::{checked_with, Cause, CauseRefusal, Named, Shaped, Verb};
use super::lift;
use super::{FencedCommandOutcome, Head, FENCE_ATTEMPTS};
use crate::engine::broker::settlement::{attested_with, Refused, Unreleased};
use crate::engine::journal::now_rfc3339;
use crate::engine::{payloads, EngineError};
use crate::run_lock::{self, RunLockError};

mod annotations;
pub use annotations::{
    operator_classify_in_journal, operator_repair_in_journal, operator_supersede_in_journal,
};

/// Target journal checked for `--by-run` / `--by-realm` citations on port
/// operator verbs: either the same [`DynJournal`] or a read-only SQLite hearth
/// resolved from `--realms`.
pub enum CitedStore<'a> {
    Journal(&'a DynJournal),
    Sqlite(&'a Store),
}

impl CitedStore<'_> {
    pub(super) fn load(&self, run_id: &str) -> Result<Vec<EventEnvelope>, StoreError> {
        match self {
            CitedStore::Journal(journal) => journal.load_verified(run_id),
            CitedStore::Sqlite(store) => store.load(run_id),
        }
    }

    pub(super) fn check_ending<'a>(
        &self,
        verb: Verb,
        cause: &Cause<'a>,
    ) -> Result<Shaped<'a>, CauseRefusal> {
        checked_with(verb, cause, |by_run| self.load(by_run).map(drop))
    }
}

pub(super) fn fenced_port_append(
    journal: &DynJournal,
    run_id: &str,
    head: &Head,
    cause: &str,
    event_type: EventType,
    payload: Value,
) -> Result<EventEnvelope, StoreError> {
    let ts = now_rfc3339();
    journal.append_if_head(
        run_id,
        (head.seq, &head.hash),
        NewEvent {
            event_type,
            payload,
            causation_id: Some(cause),
            attempt_id: None,
            ts: &ts,
        },
    )
}

/// Record `[operator/commanded, operator/accepted | operator/rejected]`
/// atomically in ONE fenced batch so a concurrent `HeadMoved` never leaves
/// `operator/commanded` orphaned without a disposition.
fn seal_commanded(
    run_id: &str,
    head: &Head,
    (command_id, command, operator, ts): (&str, OperatorCommand, &str, &str),
    args: Value,
) -> EventEnvelope {
    NewEvent {
        event_type: EventType::OperatorCommanded,
        payload: payloads::into_value(&payloads::OperatorCommandedPayload {
            command_id,
            command: command.as_str(),
            operator,
            args: &args,
        }),
        causation_id: Some(&head.event_id),
        attempt_id: None,
        ts,
    }
    .seal(run_id, head.seq + 1, Uuid::new_v4().to_string(), &head.hash)
}

fn seal_disposition(
    run_id: &str,
    commanded: &EventEnvelope,
    event_type: EventType,
    (command_id, operator, reason, ts): (&str, &str, &str, &str),
) -> EventEnvelope {
    NewEvent {
        event_type,
        payload: payloads::into_value(&payloads::OperatorDispositionPayload {
            command_id,
            operator,
            reason,
        }),
        causation_id: Some(&commanded.event_id),
        attempt_id: None,
        ts,
    }
    .seal(
        run_id,
        commanded.seq + 1,
        Uuid::new_v4().to_string(),
        &commanded.event_hash,
    )
}

fn prepare_port_lift(
    journal: &DynJournal,
    run_id: &str,
    events: &[EventEnvelope],
    state: &RunState,
    command: OperatorCommand,
    accepted: bool,
) -> Result<Option<lift::PlannedPortLift>, EngineError> {
    if command != OperatorCommand::Lift || !accepted {
        return Ok(None);
    }
    lift::preflight_events(events, state)?;
    let ports = CooldownPorts::new(journal.coordination());
    if ports.lift_high_water()?.is_none() {
        return Err(StoreError::from(QueueRefusal::LiftUnstorable).into());
    }
    lift::plan_grants_in_journal(&ports, run_id, events, state).map(Some)
}

fn persist_port_lifts(
    lifts: &dyn ProviderLifts,
    run_id: &str,
    command_id: &str,
    operator: &str,
    reason: &str,
    planned: Option<lift::PlannedPortLift>,
) -> Result<(), StoreError> {
    let Some(planned) = planned else {
        return Ok(());
    };
    lift::persist_grants(
        lifts,
        run_id,
        command_id,
        operator,
        reason,
        &planned.grants,
        OffsetDateTime::now_utc(),
    )
}

enum TypedDispatchOutcome {
    Accepted {
        head_seq: u64,
        head_hash: String,
    },
    Rejected {
        refusal: Refusal,
        head_seq: u64,
        head_hash: String,
    },
}

impl TypedDispatchOutcome {
    fn into_fenced(self) -> FencedCommandOutcome {
        match self {
            Self::Accepted {
                head_seq,
                head_hash,
            } => FencedCommandOutcome::Accepted {
                head_seq,
                head_hash,
            },
            Self::Rejected {
                refusal,
                head_seq,
                head_hash,
            } => FencedCommandOutcome::Rejected {
                reason: refusal.word().to_string(),
                head_seq,
                head_hash,
            },
        }
    }
}

enum DispatchStep {
    Done(TypedDispatchOutcome),
    Moved(u64, u64),
}

fn try_dispatch_command(
    journal: &DynJournal,
    run_id: &str,
    asked_command: OperatorCommand,
    (operator, reason): (&str, &str),
    args: &Value,
) -> Result<DispatchStep, EngineError> {
    let events = journal.load_verified(run_id)?;
    let state = fold(&events)?;
    let head = Head::tip(&events);
    // Member retries seal their own pair at the panel's deciding head.
    // Only plain retries come through this dispatch and can become lifts.
    let command = match asked_command {
        OperatorCommand::Retry => retry_command(&state),
        OperatorCommand::Lift | OperatorCommand::Release | OperatorCommand::Stop => asked_command,
    };
    if let Some(status) = concluded(&state) {
        return Err(EngineError::AlreadyConcluded {
            run_id: run_id.to_string(),
            status,
            verb: command,
        });
    }
    let mut request = Commanded {
        command,
        operator,
        reason,
        args: args.clone(),
    };
    if let Some(refusal) = input_refusal(&request) {
        return Ok(DispatchStep::Done(TypedDispatchOutcome::Rejected {
            refusal,
            head_seq: head.seq,
            head_hash: head.hash,
        }));
    }
    let refusal = acceptance_refusal(&state, command);
    let planned_grants =
        prepare_port_lift(journal, run_id, &events, &state, command, refusal.is_none())?;
    if let Some(planned) = &planned_grants {
        request.args =
            serde_json::to_value(&planned.scope).expect("LiftScope always serializes to JSON");
    }
    let command_id = Uuid::new_v4().to_string();
    let batch = seal_pair(run_id, &head, &command_id, &request, refusal);
    finish_dispatch_append(
        journal,
        run_id,
        &head,
        &batch,
        (&command_id, operator, reason, planned_grants),
        refusal,
    )
}

pub(super) fn seal_pair(
    run_id: &str,
    head: &Head,
    command_id: &str,
    request: &Commanded<'_>,
    refusal: Option<Refusal>,
) -> [EventEnvelope; 2] {
    let ts = now_rfc3339();
    let operator = request.operator;
    let commanded = seal_commanded(
        run_id,
        head,
        (command_id, request.command, operator, &ts),
        request.args.clone(),
    );
    let (kind, reason) = match refusal {
        None => (EventType::OperatorAccepted, request.reason),
        Some(why) => (EventType::OperatorRejected, why.word()),
    };
    let disp = seal_disposition(
        run_id,
        &commanded,
        kind,
        (command_id, operator, reason, &ts),
    );
    [commanded, disp]
}

fn finish_dispatch_append(
    journal: &DynJournal,
    run_id: &str,
    head: &Head,
    batch: &[EventEnvelope; 2],
    (command_id, operator, reason, planned_grants): (
        &str,
        &str,
        &str,
        Option<lift::PlannedPortLift>,
    ),
    refusal: Option<Refusal>,
) -> Result<DispatchStep, EngineError> {
    match journal.append_envelopes_if_head(run_id, (head.seq, &head.hash), batch) {
        Ok(()) => {
            persist_port_lifts(
                &CooldownPorts::new(journal.coordination()),
                run_id,
                command_id,
                operator,
                reason,
                planned_grants,
            )?;
            let _ = fold(&journal.load_verified(run_id)?)?;
            let landed = &batch[1];
            Ok(DispatchStep::Done(match refusal {
                None => TypedDispatchOutcome::Accepted {
                    head_seq: landed.seq,
                    head_hash: landed.event_hash.clone(),
                },
                Some(why) => TypedDispatchOutcome::Rejected {
                    refusal: why,
                    head_seq: landed.seq,
                    head_hash: landed.event_hash.clone(),
                },
            }))
        }
        Err(lag @ StoreError::ProjectionLag { .. }) => {
            // `[commanded, accepted]` already landed durably in the event log;
            // best-effort persist lift grants now (and `sync_port_lifts` will
            // idempotently recover them on the next wait probe if this fails).
            let _ = persist_port_lifts(
                &CooldownPorts::new(journal.coordination()),
                run_id,
                command_id,
                operator,
                reason,
                planned_grants,
            );
            Err(lag.into())
        }
        Err(StoreError::HeadMoved {
            expected_seq,
            found_seq,
        }) => Ok(DispatchStep::Moved(expected_seq, found_seq)),
        Err(err) => Err(err.into()),
    }
}

fn dispatch_command_typed(
    journal: &DynJournal,
    run_id: &str,
    asked_command: OperatorCommand,
    operator: &str,
    reason: &str,
    args: Value,
) -> Result<TypedDispatchOutcome, EngineError> {
    let mut last_move = (0u64, 0u64);
    for _ in 0..FENCE_ATTEMPTS {
        match try_dispatch_command(journal, run_id, asked_command, (operator, reason), &args)? {
            DispatchStep::Done(outcome) => return Ok(outcome),
            DispatchStep::Moved(expected_seq, found_seq) => last_move = (expected_seq, found_seq),
        }
    }
    Err(EngineError::JournalMoved {
        run_id: run_id.to_string(),
        expected_seq: last_move.0,
        found_seq: last_move.1,
    })
}

fn dispatch_command_in_journal(
    journal: &DynJournal,
    run_id: &str,
    asked_command: OperatorCommand,
    operator: &str,
    reason: &str,
    args: Value,
) -> Result<FencedCommandOutcome, EngineError> {
    dispatch_command_typed(journal, run_id, asked_command, operator, reason, args)
        .map(TypedDispatchOutcome::into_fenced)
}

fn released_in_journal(
    journal: &DynJournal,
    local_path: Option<&Path>,
    run_id: &str,
    operator: &str,
    reason: &str,
) -> Result<FencedCommandOutcome, EngineError> {
    let root = crate::engine::broker::settlement::open_root()?;
    let Some(journal_path) = local_path else {
        return Err(Unreleased::refused(Refused::Unreserved(run_id.to_string())).into());
    };
    let mut final_head: Option<(u64, String)> = None;
    let mut read = super::release::Reading::Quarantined;
    let mut unit = ();
    let attested = attested_with(
        &root,
        run_id,
        journal_path,
        &mut unit,
        |_| Ok(journal.load_verified(run_id)?),
        |_, events| {
            read = super::release::reading(fold(events).as_ref());
            let head = Head::tip(events);
            let command_id = Uuid::new_v4().to_string();
            let ts = now_rfc3339();
            let args = payloads::into_value(&payloads::ReasonArgs { reason });
            let commanded = seal_commanded(
                run_id,
                &head,
                (&command_id, OperatorCommand::Release, operator, &ts),
                args,
            );
            let batch = match &read {
                super::release::Reading::Live => {
                    let accepted = seal_disposition(
                        run_id,
                        &commanded,
                        EventType::OperatorAccepted,
                        (&command_id, operator, reason, &ts),
                    );
                    vec![commanded, accepted]
                }
                super::release::Reading::Concluded | super::release::Reading::Quarantined => {
                    vec![commanded]
                }
            };
            match journal.append_envelopes_if_head(run_id, (head.seq, &head.hash), &batch) {
                Ok(()) => {
                    let tip = batch.last().expect("batch non-empty");
                    final_head = Some((tip.seq, tip.event_hash.clone()));
                    Ok(())
                }
                Err(StoreError::HeadMoved { .. }) => {
                    Err(Unreleased::refused(Refused::Moved).into())
                }
                Err(err) => Err(err.into()),
            }
        },
    );
    attested?;
    let back = journal.load_verified(run_id)?;
    match read {
        super::release::Reading::Live | super::release::Reading::Concluded => {
            let _ = fold(&back)?;
        }
        super::release::Reading::Quarantined => {}
    }
    let (head_seq, head_hash) = final_head.expect("attested_with ran attest");
    Ok(FencedCommandOutcome::Accepted {
        head_seq,
        head_hash,
    })
}

/// Record a fenced operator command (`retry`, `release`, etc.) in any [`DynJournal`].
pub fn operator_command_in_journal(
    journal: &DynJournal,
    local_path: Option<&Path>,
    run_id: &str,
    command: OperatorCommand,
    operator: &str,
    reason: &str,
) -> Result<FencedCommandOutcome, EngineError> {
    match command {
        OperatorCommand::Release => {
            released_in_journal(journal, local_path, run_id, operator, reason)
        }
        OperatorCommand::Stop => Err(CauseRefusal::Missing { verb: Verb::Stop }.into()),
        OperatorCommand::Retry | OperatorCommand::Lift => {
            let args = payloads::into_value(&payloads::EmptyArgs {});
            dispatch_command_in_journal(journal, run_id, command, operator, reason, args)
        }
    }
}

/// Record a fenced operator `stop` with its typed ending cause in any [`DynJournal`].
pub fn operator_stop_in_journal(
    journal: &DynJournal,
    cited: &CitedStore<'_>,
    run_id: &str,
    named: &Named<'_>,
) -> Result<FencedCommandOutcome, EngineError> {
    let shaped = cited.check_ending(Verb::Stop, &named.cause)?;
    dispatch_command_in_journal(
        journal,
        run_id,
        OperatorCommand::Stop,
        named.operator,
        named.reason,
        shaped.args(),
    )
}

fn ensure_stop_commanded(
    journal: &DynJournal,
    run_id: &str,
    state: &RunState,
    shaped: &Shaped<'_>,
    named: &Named<'_>,
) -> Result<(), EngineError> {
    if matches!(
        state.run,
        Run::Running(
            Cursor::Stop
                | Cursor::EffectInFlight {
                    stop_rides: true,
                    ..
                }
        )
    ) {
        return Ok(());
    }
    match dispatch_command_typed(
        journal,
        run_id,
        OperatorCommand::Stop,
        named.operator,
        named.reason,
        shaped.args(),
    ) {
        Ok(TypedDispatchOutcome::Accepted { .. }) => Ok(()),
        Ok(TypedDispatchOutcome::Rejected { refusal, .. }) => {
            Err(ConcludeRefusal::StopRefused { refusal }.of(run_id))
        }
        Err(EngineError::AlreadyConcluded { status, .. }) => {
            Err(ConcludeRefusal::AlreadyConcluded { status }.of(run_id))
        }
        Err(EngineError::JournalMoved { .. }) => Err(ConcludeRefusal::JournalMoved.of(run_id)),
        Err(err) => Err(err),
    }
}

/// Close a parked or stopped run directly in any [`DynJournal`] with its typed
/// ending cause (`brokkr runs conclude`), holding the run lock (decision 0108
/// ruling 2) and writing `classify` when an existing stop named another cause
/// (decision 0064 choice 4a).
pub fn conclude_in_journal(
    journal: &DynJournal,
    cited: &CitedStore<'_>,
    local_path: Option<&Path>,
    run_id: &str,
    named: &Named<'_>,
) -> Result<RunState, EngineError> {
    let _driven = match run_lock::take_for_journal(journal, local_path, run_id) {
        Ok(lock) => lock,
        Err(EngineError::RunLock(RunLockError::Driven { holder, .. })) => {
            return Err(ConcludeRefusal::Driven { holder }.of(run_id));
        }
        Err(err) => return Err(err),
    };
    let shaped = cited.check_ending(Verb::Conclude, &named.cause)?;
    let events = journal.load_verified(run_id)?;
    let state = fold(&events)?;
    if let Some(status) = concluded(&state) {
        return Err(EngineError::ConcludeRefused {
            run_id: run_id.to_string(),
            why: ConcludeRefusal::AlreadyConcluded { status },
        });
    }
    ensure_stop_commanded(journal, run_id, &state, &shaped, named)?;
    let head = mark_riding_attempt_indeterminate(journal, run_id)?;
    append_run_stopped_and_classify(journal, run_id, &head, &shaped, named)
}

fn mark_riding_attempt_indeterminate(
    journal: &DynJournal,
    run_id: &str,
) -> Result<Head, EngineError> {
    let events = journal.load_verified(run_id)?;
    let state = fold(&events)?;
    let mut head = Head::tip(&events);
    if let Some((effect_id, attempt_id)) = super::riding_attempt(run_id, &state)? {
        let payload = payloads::effect_indeterminate(
            &effect_id,
            &attempt_id,
            "concluded by operator while attempt was in flight",
        );
        let landed = conclude_append(
            journal,
            run_id,
            &head,
            EventType::EffectIndeterminate,
            payload,
        )?;
        head = Head::of(&landed);
    }
    Ok(head)
}

fn append_run_stopped_and_classify(
    journal: &DynJournal,
    run_id: &str,
    head: &Head,
    shaped: &Shaped<'_>,
    named: &Named<'_>,
) -> Result<RunState, EngineError> {
    let events = journal.load_verified(run_id)?;
    let stop_reason = operator_stop_reason(&events);
    let stopped = conclude_append(
        journal,
        run_id,
        head,
        EventType::RunStopped,
        payloads::run_stopped(&stop_reason),
    )?;
    let events = journal.load_verified(run_id)?;
    let state = fold(&events)?;
    if ended(&events, &state) == Some(shaped.ended()) {
        return Ok(state);
    }
    let _ = append_classify_in_journal(journal, run_id, &Head::of(&stopped), shaped, named)?;
    Ok(fold(&journal.load_verified(run_id)?)?)
}

pub(super) fn append_classify_in_journal(
    journal: &DynJournal,
    run_id: &str,
    head: &Head,
    shaped: &Shaped<'_>,
    ask: &Named<'_>,
) -> Result<EventEnvelope, EngineError> {
    annotations::append_classify(journal, run_id, head, shaped, ask)
}

fn conclude_append(
    journal: &DynJournal,
    run_id: &str,
    head: &Head,
    event_type: EventType,
    payload: Value,
) -> Result<EventEnvelope, EngineError> {
    match fenced_port_append(journal, run_id, head, &head.event_id, event_type, payload) {
        Ok(env) => Ok(env),
        Err(err) => Err(map_conclude_move(run_id, err)),
    }
}

fn map_conclude_move(run_id: &str, err: StoreError) -> EngineError {
    match err {
        StoreError::HeadMoved { .. } => EngineError::ConcludeRefused {
            run_id: run_id.to_string(),
            why: ConcludeRefusal::JournalMoved,
        },
        other => other.into(),
    }
}
