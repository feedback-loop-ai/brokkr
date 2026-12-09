//! Fenced disposition, shared by the plain and member retry commands.
use super::*;

pub(super) struct Commanded<'a> {
    pub(super) command: OperatorCommand,
    pub(super) operator: &'a str,
    pub(super) reason: &'a str,
    pub(super) args: Value,
}

pub(super) enum Disposition {
    Accepted(FencedCommandOutcome),
    Refused(Refusal, FencedCommandOutcome),
}

impl Disposition {
    pub(super) fn outcome(self) -> FencedCommandOutcome {
        match self {
            Disposition::Accepted(outcome) | Disposition::Refused(_, outcome) => outcome,
        }
    }
}

enum AcceptanceWrite {
    Landed(Option<EngineError>),
    HeadMoved,
}

pub(super) fn input_refusal(request: &Commanded<'_>) -> Option<Refusal> {
    match request.command {
        OperatorCommand::Retry | OperatorCommand::Lift if request.operator.trim().is_empty() => {
            Some(Refusal::EmptyOperator)
        }
        OperatorCommand::Retry | OperatorCommand::Lift | OperatorCommand::Stop
            if request.reason.trim().is_empty() =>
        {
            Some(Refusal::EmptyReason)
        }
        OperatorCommand::Retry
        | OperatorCommand::Lift
        | OperatorCommand::Stop
        | OperatorCommand::Release => None,
    }
}

fn preflight(
    store: &Store,
    run_id: &str,
    request: &Commanded<'_>,
    asked: &RunState,
) -> Result<Option<Refusal>, EngineError> {
    // A command writes a disposition the fold refuses on a concluded run,
    // so it is judged before its first append: a stop or retry on a run
    // that already ended names the conclusion and appends nothing (#440).
    // An annotation never takes this path: classify and supersede write
    // only `operator/commanded`.
    if let Some(status) = concluded(asked) {
        return Err(EngineError::AlreadyConcluded {
            run_id: run_id.to_string(),
            status,
            verb: request.command,
        });
    }
    let refused = input_refusal(request);
    match (request.command, refused) {
        (OperatorCommand::Lift, None) => lift::preflight(store, run_id, asked).map(|()| None),
        (OperatorCommand::Lift, Some(_))
        | (OperatorCommand::Retry | OperatorCommand::Stop | OperatorCommand::Release, _) => {
            Ok(refused)
        }
    }
}

pub(super) fn payload(command_id: &str, operator: &str, reason: &str) -> Value {
    crate::engine::payloads::into_value(&crate::engine::payloads::OperatorDispositionPayload {
        command_id,
        operator,
        reason,
    })
}

fn append_acceptance(
    store: &mut Store,
    events: &[EventEnvelope],
    state: &RunState,
    head: &Head,
    request: &Commanded<'_>,
    (run_id, command_id, cause): (&str, &str, &str),
) -> Result<AcceptanceWrite, EngineError> {
    let payload = payload(command_id, request.operator, request.reason);
    let (written, error) = match request.command {
        OperatorCommand::Lift => {
            let target = lift::LiftAccept {
                run_id,
                command_id,
                operator: request.operator,
                reason: request.reason,
                cause,
                head,
                payload,
            };
            lift::accept(store, events, state, target)
        }
        OperatorCommand::Retry | OperatorCommand::Stop | OperatorCommand::Release => (
            fenced_append(
                store,
                run_id,
                head,
                cause,
                EventType::OperatorAccepted,
                payload,
                None,
            ),
            None,
        ),
    };
    match written {
        Ok(_) => Ok(AcceptanceWrite::Landed(error)),
        Err(StoreError::HeadMoved { .. }) => Ok(AcceptanceWrite::HeadMoved),
        Err(error) => Err(error.into()),
    }
}

fn landed(
    store: &mut Store,
    run_id: &str,
    plan_error: Option<EngineError>,
) -> Result<Disposition, EngineError> {
    match plan_error {
        None => accepted(store, run_id).map(Disposition::Accepted),
        Some(error) => {
            read_back(store, run_id)?;
            Err(error)
        }
    }
}

pub(super) fn disposed(
    store: &mut Store,
    run_id: &str,
    request: Commanded<'_>,
    (asked, head): (RunState, Head),
    mut between: impl FnMut(&mut Store),
) -> Result<Disposition, EngineError> {
    if let Some(refusal) = preflight(store, run_id, &request, &asked)? {
        let outcome = receipt::answered(ReceiptReason::Refusal(refusal), &head);
        return Ok(Disposition::Refused(refusal, outcome));
    }
    let Commanded {
        command,
        operator,
        reason: _,
        ref args,
    } = request;
    let command_id = Uuid::new_v4().to_string();
    // A journal that does not fold cannot host a legal acceptance at
    // all, so refuse before writing anything rather than adding to it.
    // What the run already refused before the command was even journaled
    // is not a race, and is not reported as one.
    let illegal_when_asked = acceptance_refusal(&asked, command).is_some();
    let commanded_payload =
        crate::engine::payloads::into_value(&crate::engine::payloads::OperatorCommandedPayload {
            command_id: &command_id,
            command: command.as_str(),
            operator,
            args,
        });
    let commanded = store.append_next(
        run_id,
        EventType::OperatorCommanded,
        commanded_payload,
        Some(head.event_id),
        None,
    )?;

    let mut lost = 0;
    // One line per refusal callsite: the exact-coverage gate reads a
    // multi-line call's `?` edges as their own regions, and a refusal
    // whose failure edge cannot be reached deterministically would read
    // as an uncovered line forever. Sharing the line makes the gate see
    // what is actually exercised.
    let refusal_of = |store: &mut Store, why: Refusal| {
        let (command_id, cause) = (&command_id, &commanded.event_id);
        let rejection = Rejection {
            command_id,
            operator,
            refusal: why,
            cause,
        };
        refuse(store, run_id, rejection).map(|outcome| Disposition::Refused(why, outcome))
    };
    let disposition = loop {
        let (events, state, head) = folded_events(store, run_id)?;
        between(store);
        if let Some(refusal) = standing_refusal(&state, command, &command_id, illegal_when_asked) {
            break refusal_of(store, refusal)?;
        }
        let ids = (run_id, command_id.as_str(), commanded.event_id.as_str());
        let outcome = append_acceptance(store, &events, &state, &head, &request, ids)?;
        match outcome {
            AcceptanceWrite::Landed(error) => break landed(store, run_id, error)?,
            // A peer appended between the fold and the write. The
            // acceptance was never written; decide again against what it
            // wrote, and refuse rather than spin forever.
            AcceptanceWrite::HeadMoved if lost < FENCE_ATTEMPTS => lost += 1,
            AcceptanceWrite::HeadMoved => break refusal_of(store, Refusal::LostFence)?,
        }
    };
    // The pair that just landed must read back. Same proof the fenced
    // path takes before it acknowledges anything to Looper.
    read_back(store, run_id).map(|_| disposition)
}
