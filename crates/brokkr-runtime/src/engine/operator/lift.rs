//! Per-run operator cool-down lift writer (decision 0106 ruling 3, slice
//! 0106c3b): derives one grant per cooled site at its current round and writes
//! the grants atomically with `operator/accepted` under the deciding head's
//! fence.

use brokkr_core::envelope::EventType;
use brokkr_core::fold::{acceptance_refusal, OperatorCommand, RunState};
use brokkr_core::{EventEnvelope, ProviderWait};
use brokkr_store::{CooldownAppend, EffectLifts, LiftGrant, NewLiftGrant, Store, StoreError};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{EngineError, Head};
use crate::engine::cooldown::lift::current_round;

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

/// Validate a lift before `operator/commanded` lands so an empty operator, an
/// empty reason, or unreadable recorded waits refuse with nothing written.
pub(super) fn preflight(
    store: &Store,
    run_id: &str,
    asked: &RunState,
    operator: &str,
    reason: &str,
) -> Result<(), EngineError> {
    if operator.trim().is_empty() {
        return Err(lift_invariant("operator must not be empty"));
    }
    if reason.trim().is_empty() {
        return Err(lift_invariant("reason must not be empty"));
    }
    if acceptance_refusal(asked, OperatorCommand::Lift).is_none() {
        let events = store.load(run_id)?;
        let waiting_seq = asked.waiting.expect("acceptance_refusal checked waiting");
        let _ = read_waits(&events, waiting_seq)?;
    }
    Ok(())
}

fn read_waits(
    events: &[EventEnvelope],
    waiting_seq: u64,
) -> Result<(String, Vec<ProviderWait>), EngineError> {
    let event = events
        .iter()
        .find(|event| event.seq == waiting_seq)
        .expect("waiting seq came from folded events");
    let effect_id = event
        .payload
        .get("effect_id")
        .and_then(Value::as_str)
        .expect("fold verified effect_id on terminal event");
    let parsed = brokkr_core::provider_waits(event).map_err(lift_invariant);
    let waits = parsed?.expect("fold saw non-empty waits array");
    if waits.len() > 1 && waits.iter().any(|wait| wait.site.is_none()) {
        return Err(lift_invariant(format!(
            "event {waiting_seq}: a single seat carries at most one wait, not {}",
            waits.len()
        )));
    }
    Ok((effect_id.to_string(), waits))
}

fn grant_covers(grant: &LiftGrant, site: &str, rounds: u64, wait: &ProviderWait) -> bool {
    (
        grant.site.as_str(),
        grant.rounds,
        grant.provider.as_str(),
        grant.route.as_str(),
    ) == (site, rounds, wait.provider.as_str(), wait.route.as_str())
}

fn already_covered(existing: &EffectLifts, site: &str, rounds: u64, wait: &ProviderWait) -> bool {
    existing
        .unconsumed
        .iter()
        .chain(existing.answered.iter().map(|ans| &ans.grant))
        .any(|grant| grant_covers(grant, site, rounds, wait))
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
    let (effect_id, waits) = read_waits(events, waiting_seq)?;
    let existing = store.effect_lifts(run_id, &effect_id)?;
    let mut grants = Vec::new();
    for wait in &waits {
        let site = wait.site.as_deref().unwrap_or("");
        let round = current_round(store, run_id, events, &effect_id, wait).map_err(lift_invariant);
        let rounds = round?;
        if already_covered(&existing, site, rounds, wait) {
            continue;
        }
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

/// Plan the uncovered grants for `state`'s waiting effect and append
/// `operator/accepted` with them in one fenced transaction.
pub(super) fn accept(
    store: &mut Store,
    events: &[EventEnvelope],
    state: &RunState,
    mut target: LiftAccept<'_>,
) -> Result<Result<EventEnvelope, StoreError>, EngineError> {
    let owned = plan_grants(store, target.run_id, events, state)?;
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
    Ok(store
        .append_with_lifts(append, &grants, now)
        .map(|(env, _)| env))
}

#[cfg(test)]
mod tests;
