//! Backend-agnostic operator annotation verbs (`classify`, `supersede`,
//! `repair`) over [`DynJournal`] (`#1455` Slice 2B), delegating validation and
//! payload construction to the single shared helpers in `classify`, `supersede`,
//! and `repair` (decision 0071 ruling 5).

use brokkr_core::envelope::EventType;
use brokkr_core::fold::fold;
use brokkr_core::EventEnvelope;
use brokkr_store::ports::DynJournal;
use serde_json::Value;

use super::super::classify::{classify_payload, prepare_classify};
use super::super::ending::{Named, Shaped};
use super::super::repair::prepare_repair;
use super::super::supersede::prepare_supersede;
use super::super::{Head, Repair, Supersede};
use super::{fenced_port_append, CitedStore};
use crate::engine::EngineError;

fn append_annotation(
    journal: &DynJournal,
    run_id: &str,
    head: &Head,
    payload: Value,
) -> Result<EventEnvelope, EngineError> {
    let ev = EventType::OperatorCommanded;
    let written = fenced_port_append(journal, run_id, head, &head.event_id, ev, payload)?;
    let _ = fold(&journal.load_verified(run_id)?)?;
    Ok(written)
}

/// Record how a stopped run ended (`brokkr runs operator classify`) in any [`DynJournal`].
pub fn operator_classify_in_journal(
    journal: &DynJournal,
    cited: &CitedStore<'_>,
    run_id: &str,
    ask: &Named<'_>,
) -> Result<EventEnvelope, EngineError> {
    let events = journal.load_verified(run_id)?;
    let state = fold(&events).map_err(|error| {
        EngineError::ClassifyRefused(format!(
            "run '{run_id}' does not fold, so its ending cannot be named: {error}"
        ))
    })?;
    let head = Head::tip(&events);
    let shaped = prepare_classify(run_id, state.run.status(), &ask.cause, |by_run| {
        cited.load(by_run).map(drop)
    })?;
    append_classify(journal, run_id, &head, &shaped, ask)
}

/// Record residual supersession (`brokkr runs operator supersede`) in any [`DynJournal`].
pub fn operator_supersede_in_journal(
    journal: &DynJournal,
    cited: &CitedStore<'_>,
    run_id: &str,
    ask: &Supersede<'_>,
) -> Result<EventEnvelope, EngineError> {
    let events = journal.load_verified(run_id)?;
    let state = fold(&events)?;
    let head = Head::tip(&events);
    let payload = prepare_supersede(run_id, &events, &state, ask, |by_run| cited.load(by_run))?;
    append_annotation(journal, run_id, &head, payload)
}

/// Record a late-tail repair annotation (`brokkr runs operator repair`) in any [`DynJournal`].
pub fn operator_repair_in_journal(
    journal: &DynJournal,
    run_id: &str,
    ask: &Repair<'_>,
) -> Result<EventEnvelope, EngineError> {
    let events = journal.load_verified(run_id)?;
    let (head, payload) = prepare_repair(run_id, &events, ask)?;
    append_annotation(journal, run_id, &head, payload)
}

pub(super) fn append_classify(
    journal: &DynJournal,
    run_id: &str,
    head: &Head,
    shaped: &Shaped<'_>,
    ask: &Named<'_>,
) -> Result<EventEnvelope, EngineError> {
    append_annotation(journal, run_id, head, classify_payload(shaped, ask))
}
