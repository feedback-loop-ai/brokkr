//! Per-run operator cool-down lift writer (decision 0106 ruling 3, slice
//! 0106c3b): derives one grant per cooled site at its current round and writes
//! the grants atomically with `operator/accepted` under the deciding head's
//! fence.

use brokkr_core::envelope::EventType;
use brokkr_core::fold::{acceptance_refusal, OperatorCommand, RunState};
use brokkr_core::{EventEnvelope, ProviderWait};
use brokkr_store::{CooldownAppend, EffectLifts, NewLiftGrant, Store, StoreError};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{fenced_append, EngineError, Head};
use crate::engine::cooldown::lift::{answer_recooled, current_round, grant_matches, site_key};
use crate::engine::cooldown::{sites, CooldownError};

pub(super) struct LiftAccept<'a> {
    pub(super) run_id: &'a str,
    pub(super) command_id: &'a str,
    pub(super) operator: &'a str,
    pub(super) reason: &'a str,
    pub(super) cause: &'a str,
    pub(super) head: &'a Head,
    pub(super) payload: Value,
}

struct OwnedGrant {
    effect_id: String,
    site: String,
    rounds: u64,
    probe: String,
    provider: String,
    route: String,
    until_at: OffsetDateTime,
}

impl OwnedGrant {
    fn as_new<'a>(&'a self, target: &'a LiftAccept<'a>) -> NewLiftGrant<'a> {
        NewLiftGrant {
            command_id: target.command_id,
            run_id: target.run_id,
            effect_id: &self.effect_id,
            site: &self.site,
            rounds: self.rounds,
            probe: &self.probe,
            provider: &self.provider,
            route: &self.route,
            until_at: self.until_at,
            operator: target.operator,
            reason: target.reason,
        }
    }
}

fn lift_invariant(err: impl std::fmt::Display) -> EngineError {
    EngineError::Invariant("lift", err.to_string())
}

/// Refuse unreadable recorded waits before `operator/commanded` lands.
pub(super) fn preflight(store: &Store, run_id: &str, asked: &RunState) -> Result<(), EngineError> {
    if acceptance_refusal(asked, OperatorCommand::Lift).is_none() {
        let events = store.load(run_id)?;
        let waiting_seq = asked.waiting.expect("acceptance_refusal checked waiting");
        let _ = read_waits(&events, waiting_seq).map_err(lift_invariant)?;
    }
    Ok(())
}

fn read_waits(
    events: &[EventEnvelope],
    waiting_seq: u64,
) -> Result<(String, Vec<ProviderWait>), CooldownError> {
    let event = events
        .iter()
        .find(|event| event.seq == waiting_seq)
        .expect("waiting seq came from folded events");
    let effect_id = event
        .payload
        .get("effect_id")
        .and_then(Value::as_str)
        .expect("fold verified effect_id on terminal event");
    let waits = sites::read_waits(event)?.expect("fold saw non-empty waits array");
    Ok((effect_id.to_string(), waits))
}

fn already_covered(
    store: &Store,
    existing: &EffectLifts,
    rounds: u64,
    wait: &ProviderWait,
) -> Result<bool, StoreError> {
    existing
        .unconsumed
        .iter()
        .find(|grant| grant_matches(rounds, wait, grant))
        .map_or_else(
            || answered_covers(store, existing, rounds, wait),
            |_| Ok(true),
        )
}

fn answered_covers(
    store: &Store,
    existing: &EffectLifts,
    rounds: u64,
    wait: &ProviderWait,
) -> Result<bool, StoreError> {
    let latest = existing
        .answered
        .iter()
        .filter(|answer| grant_matches(rounds, wait, &answer.grant))
        .map(|answer| answer.answered_at)
        .max();
    latest.map_or(Ok(false), |answered_at| {
        store
            .cooldown(&wait.provider, &wait.route, OffsetDateTime::now_utc())
            .map(|aggregate| !answer_recooled(aggregate.as_ref(), answered_at))
    })
}

fn uncovered_round(
    store: &Store,
    existing: &EffectLifts,
    run_id: &str,
    events: &[EventEnvelope],
    effect_id: &str,
    wait: &ProviderWait,
) -> Result<Option<u64>, EngineError> {
    let round = current_round(store, run_id, events, effect_id, wait).map_err(lift_invariant);
    let rounds = round?;
    let covered = already_covered(store, existing, rounds, wait)?;
    Ok((!covered).then_some(rounds))
}

fn round_until(
    store: &Store,
    run_id: &str,
    waiting_seq: u64,
    site: &str,
    wait: &ProviderWait,
    rounds: u64,
) -> Result<OffsetDateTime, StoreError> {
    if rounds <= wait.rounds {
        return Ok(wait.until);
    }
    let rows = store.cooldown_rounds(run_id, waiting_seq, site)?;
    let found = rows.into_iter().rev().find(|row| row.rounds == rounds);
    Ok(found.map_or(wait.until, |row| row.until_at))
}

fn plan_grants(
    store: &Store,
    run_id: &str,
    events: &[EventEnvelope],
    state: &RunState,
) -> Result<Vec<OwnedGrant>, EngineError> {
    let waiting_seq = state.waiting.expect("standing_refusal checked waiting");
    let (effect_id, waits) = read_waits(events, waiting_seq).map_err(lift_invariant)?;
    let existing = store.effect_lifts(run_id, &effect_id)?;
    let mut grants = Vec::new();
    for wait in &waits {
        let site = site_key(wait);
        let round = uncovered_round(store, &existing, run_id, events, &effect_id, wait);
        let Some(rounds) = round? else {
            continue;
        };
        let until_at = round_until(store, run_id, waiting_seq, site, wait, rounds)?;
        grants.push(OwnedGrant {
            effect_id: effect_id.clone(),
            site: site.to_string(),
            rounds,
            probe: Uuid::new_v4().to_string(),
            provider: wait.provider.clone(),
            route: wait.route.clone(),
            until_at,
        });
    }
    Ok(grants)
}

/// Dispose of the lift at the deciding head. A planning defect still
/// records a rejection for the command already in the journal.
pub(super) fn accept(
    store: &mut Store,
    events: &[EventEnvelope],
    state: &RunState,
    target: LiftAccept<'_>,
) -> (Result<EventEnvelope, StoreError>, Option<EngineError>) {
    let plan = plan_grants(store, target.run_id, events, state);
    append_plan(store, target, plan)
}

fn append_plan(
    store: &mut Store,
    target: LiftAccept<'_>,
    plan: Result<Vec<OwnedGrant>, EngineError>,
) -> (Result<EventEnvelope, StoreError>, Option<EngineError>) {
    match plan {
        Ok(owned) => (append_grants(store, target, &owned), None),
        Err(error) => {
            let payload =
                super::disposition::payload(target.command_id, target.operator, &error.to_string());
            let written = fenced_append(
                store,
                target.run_id,
                target.head,
                target.cause,
                EventType::OperatorRejected,
                payload,
                None,
            );
            (written, Some(error))
        }
    }
}

fn append_grants(
    store: &mut Store,
    mut target: LiftAccept<'_>,
    owned: &[OwnedGrant],
) -> Result<EventEnvelope, StoreError> {
    let payload = std::mem::take(&mut target.payload);
    let grants: Vec<NewLiftGrant<'_>> = owned.iter().map(|grant| grant.as_new(&target)).collect();
    let append = CooldownAppend {
        run_id: target.run_id,
        fenced: Some((target.head.seq, &target.head.hash)),
        event_type: EventType::OperatorAccepted,
        payload,
        causation_id: Some(target.cause.to_string()),
        attempt_id: None,
    };
    let now = OffsetDateTime::now_utc();
    store
        .append_with_lifts(append, &grants, now)
        .map(|(env, _)| env)
}

#[cfg(test)]
pub(in crate::engine) mod tests;
