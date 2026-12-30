//! Per-run operator cool-down lift writer (decision 0106 ruling 3, slice
//! 0106c3b): derives one grant per cooled site at its current round and writes
//! the grants atomically with `operator/accepted` under the deciding head's
//! fence.

use brokkr_core::envelope::EventType;
use brokkr_core::fold::{acceptance_refusal, OperatorCommand, RunState};
use brokkr_core::{EventEnvelope, ProviderWait};
use brokkr_store::ports::{CooldownPorts, CooldownStore, DynJournal, ProviderLifts};
use brokkr_store::{
    CooldownAggregate, CooldownAppend, EffectLifts, NewLiftGrant, Store, StoreError,
};
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{fenced_append, EngineError, Head};
use crate::engine::cooldown::lift::{answer_recooled, current_round, grant_matches, site_key};
use crate::engine::cooldown::{sites, CooldownError, CooldownSource};

pub(super) struct LiftAccept<'a> {
    pub(super) run_id: &'a str,
    pub(super) command_id: &'a str,
    pub(super) operator: &'a str,
    pub(super) reason: &'a str,
    pub(super) cause: &'a str,
    pub(super) head: &'a Head,
    pub(super) payload: Value,
}

pub(super) struct OwnedGrant {
    effect_id: String,
    site: String,
    rounds: u64,
    probe: String,
    provider: String,
    route: String,
    until_at: OffsetDateTime,
}

impl OwnedGrant {
    fn as_new_for<'a>(
        &'a self,
        run_id: &'a str,
        command_id: &'a str,
        operator: &'a str,
        reason: &'a str,
    ) -> NewLiftGrant<'a> {
        NewLiftGrant {
            command_id,
            run_id,
            effect_id: &self.effect_id,
            site: &self.site,
            rounds: self.rounds,
            probe: &self.probe,
            provider: &self.provider,
            route: &self.route,
            until_at: self.until_at,
            operator,
            reason,
        }
    }

    fn new(
        effect_id: &str,
        site: &str,
        rounds: u64,
        wait: &ProviderWait,
        until_at: OffsetDateTime,
    ) -> Self {
        Self {
            effect_id: effect_id.to_string(),
            site: site.to_string(),
            rounds,
            probe: Uuid::new_v4().to_string(),
            provider: wait.provider.clone(),
            route: wait.route.clone(),
            until_at,
        }
    }

    fn as_new<'a>(&'a self, target: &'a LiftAccept<'a>) -> NewLiftGrant<'a> {
        self.as_new_for(
            target.run_id,
            target.command_id,
            target.operator,
            target.reason,
        )
    }
}

fn lift_invariant(err: impl std::fmt::Display) -> EngineError {
    EngineError::Invariant("lift", err.to_string())
}

/// Refuse unreadable recorded waits before `operator/commanded` lands on an
/// already-loaded event stream whose caller already verified
/// `acceptance_refusal(asked, OperatorCommand::Lift).is_none()`.
pub(super) fn preflight_events(
    events: &[EventEnvelope],
    asked: &RunState,
) -> Result<(), EngineError> {
    let waiting_seq = asked.waiting.expect("acceptance_refusal checked waiting");
    let _ = read_waits(events, waiting_seq).map_err(lift_invariant)?;
    Ok(())
}

/// Refuse unreadable recorded waits before `operator/commanded` lands.
pub(super) fn preflight(store: &Store, run_id: &str, asked: &RunState) -> Result<(), EngineError> {
    if acceptance_refusal(asked, OperatorCommand::Lift).is_none() {
        let events = store.load(run_id)?;
        preflight_events(&events, asked)?;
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
    let source = CooldownSource::Sqlite(store);
    let round = current_round(source, run_id, events, effect_id, wait).map_err(lift_invariant);
    let rounds = round?;
    let covered = already_covered(store, existing, rounds, wait)?;
    Ok((!covered).then_some(rounds))
}

fn round_until_with(
    wait: &ProviderWait,
    rounds: u64,
    load_rounds: impl FnOnce() -> Result<Vec<brokkr_store::Cooldown>, StoreError>,
) -> Result<OffsetDateTime, StoreError> {
    if rounds <= wait.rounds {
        return Ok(wait.until);
    }
    let found = load_rounds()?
        .into_iter()
        .rev()
        .find(|r| r.rounds == rounds);
    Ok(found.map_or(wait.until, |row| row.until_at))
}

fn collect_uncovered_grants(
    effect_id: &str,
    waits: &[ProviderWait],
    mut resolve: impl FnMut(&str, &ProviderWait) -> Result<Option<(u64, OffsetDateTime)>, EngineError>,
) -> Result<Vec<OwnedGrant>, EngineError> {
    let mut grants = Vec::new();
    for wait in waits {
        let site = site_key(wait);
        if let Some((rounds, until_at)) = resolve(site, wait)? {
            grants.push(OwnedGrant::new(effect_id, site, rounds, wait, until_at));
        }
    }
    Ok(grants)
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
    collect_uncovered_grants(&effect_id, &waits, |site, wait| {
        let Some(rounds) = uncovered_round(store, &existing, run_id, events, &effect_id, wait)?
        else {
            return Ok(None);
        };
        let load = || store.cooldown_rounds(run_id, waiting_seq, site);
        let until_at = round_until_with(wait, rounds, load)?;
        Ok(Some((rounds, until_at)))
    })
}

/// Wait, per-site round scope, and planned grant sites recorded in
/// `operator/commanded.args` for port-backed `lift` commands so crash-recovery
/// sync never replays a round-1 lift onto a later probe round or mints a fresh
/// grant for a zero-row lift whose sites were already covered at acceptance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct LiftScope {
    pub(super) waiting_seq: u64,
    pub(super) rounds: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) planned_sites: Option<BTreeSet<String>>,
}

enum PortGrantBasis<'a> {
    /// Initial acceptance planning: reuse the exact per-site round snapshot
    /// captured once for `LiftScope` without re-reading live rounds.
    Captured(&'a BTreeMap<String, u64>),
    /// Crash-recovery sync of an already-accepted lift command from the journal.
    Accepted(&'a AcceptedLift),
}

/// Grants planned for a port-backed `lift` command together with the wait/round
/// scope they were planned against.
pub(super) struct PlannedPortLift {
    pub(super) scope: LiftScope,
    pub(super) grants: Vec<OwnedGrant>,
}

#[derive(Debug, Deserialize)]
struct LiftCommandedPayload {
    operator: String,
    #[serde(default)]
    args: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct LiftAcceptedPayload {
    reason: String,
}

#[derive(Clone)]
enum ReplayLiftScope {
    Legacy,
    Scoped(LiftScope),
    PlannedWithoutRounds,
}

struct AcceptedLift {
    command_id: String,
    operator: String,
    reason: String,
    scope: ReplayLiftScope,
    accepted_at: OffsetDateTime,
}

/// Plan lift grants and their exact wait/round scope for a port-backed
/// [`DynJournal`] run (decision 0106 ruling 3; decision 0148).
pub(super) fn plan_grants_in_journal(
    ports: &CooldownPorts<'_>,
    run_id: &str,
    events: &[EventEnvelope],
    state: &RunState,
) -> Result<PlannedPortLift, EngineError> {
    let waiting_seq = state.waiting.expect("acceptance_refusal checked waiting");
    let (effect_id, waits) = read_waits(events, waiting_seq).map_err(lift_invariant)?;
    let mut rounds_by_site = BTreeMap::new();
    for wait in &waits {
        let source = CooldownSource::Ports(ports);
        let rounds =
            current_round(source, run_id, events, &effect_id, wait).map_err(lift_invariant)?;
        rounds_by_site.insert(site_key(wait).to_string(), rounds);
    }
    // Bound first and refused on its own line, as `uncovered_round` does:
    // the exact-coverage gate reads a multi-line call's `?` edge as its
    // own region.
    let planned = plan_port_grants_for(
        ports,
        run_id,
        events,
        waiting_seq,
        &effect_id,
        &waits,
        PortGrantBasis::Captured(&rounds_by_site),
    );
    let grants = planned?;
    let planned_sites: BTreeSet<String> = grants.iter().map(|g| g.site.clone()).collect();
    Ok(PlannedPortLift {
        scope: LiftScope {
            waiting_seq,
            rounds: rounds_by_site,
            planned_sites: Some(planned_sites),
        },
        grants,
    })
}

fn round_admitted_for_lift(
    ports: &dyn CooldownStore,
    run_id: &str,
    waiting_seq: u64,
    site: &str,
    rounds: u64,
    lift: &AcceptedLift,
) -> Result<bool, EngineError> {
    let scope = match &lift.scope {
        ReplayLiftScope::Legacy => None,
        ReplayLiftScope::Scoped(scope) => Some(scope),
        ReplayLiftScope::PlannedWithoutRounds => return Ok(false),
    };
    if let Some(scope) = scope {
        let round_matches =
            scope.waiting_seq == waiting_seq && scope.rounds.get(site) == Some(&rounds);
        let site_planned = scope
            .planned_sites
            .as_ref()
            .is_none_or(|sites| sites.contains(site));
        return Ok(round_matches && site_planned);
    }
    if rounds <= 1 {
        return Ok(true);
    }
    let stored = ports.cooldown_rounds(run_id, waiting_seq, site)?;
    let Some(row) = stored.iter().find(|r| r.rounds == rounds) else {
        return Ok(false);
    };
    Ok(lift.accepted_at >= row.recorded_at)
}

fn plan_port_grants_for(
    ports: &CooldownPorts<'_>,
    run_id: &str,
    events: &[EventEnvelope],
    waiting_seq: u64,
    effect_id: &str,
    waits: &[ProviderWait],
    basis: PortGrantBasis<'_>,
) -> Result<Vec<OwnedGrant>, EngineError> {
    let existing = ports.effect_lifts(run_id, effect_id)?;
    collect_uncovered_grants(effect_id, waits, |site, wait| {
        let rounds = match basis {
            PortGrantBasis::Captured(pinned) => *pinned
                .get(site)
                .expect("every wait site has a captured round"),
            PortGrantBasis::Accepted(lift) => {
                let source = CooldownSource::Ports(ports);
                let current = current_round(source, run_id, events, effect_id, wait)
                    .map_err(lift_invariant)?;
                if !round_admitted_for_lift(ports, run_id, waiting_seq, site, current, lift)? {
                    return Ok(None);
                }
                current
            }
        };
        if port_already_covered(ports, &existing, rounds, wait)? {
            return Ok(None);
        }
        let load = || ports.cooldown_rounds(run_id, waiting_seq, site);
        let until_at = round_until_with(wait, rounds, load)?;
        Ok(Some((rounds, until_at)))
    })
}

fn parse_lift_scope(args: Option<Value>) -> Result<ReplayLiftScope, EngineError> {
    let malformed = |err| EngineError::Invariant("lift", format!("malformed lift args: {err}"));
    match args {
        None | Some(Value::Null) => Ok(ReplayLiftScope::Legacy),
        Some(Value::Object(mut map))
            if !map.contains_key("waiting_seq") && !map.contains_key("rounds") =>
        {
            if let Some(planned) = map.remove("planned_sites") {
                serde_json::from_value::<BTreeSet<String>>(planned).map_err(malformed)?;
                // A disposition with no recorded wait or rounds authorizes no round.
                return Ok(ReplayLiftScope::PlannedWithoutRounds);
            }
            Ok(ReplayLiftScope::Legacy)
        }
        Some(other) => serde_json::from_value(other)
            .map(ReplayLiftScope::Scoped)
            .map_err(malformed),
    }
}

struct CommandedLift<'a> {
    command_id: &'a str,
    operator: String,
    scope: ReplayLiftScope,
}

fn parse_lift_commanded(ev: &EventEnvelope) -> Result<Option<CommandedLift<'_>>, EngineError> {
    let (command_id, word) = brokkr_core::operator_command(ev)?;
    if OperatorCommand::parse(word) != Some(OperatorCommand::Lift) {
        return Ok(None);
    }
    let fields: LiftCommandedPayload =
        serde_json::from_value(ev.payload.clone()).map_err(|err| {
            EngineError::Invariant(
                "lift",
                format!(
                    "malformed operator/commanded payload at seq {}: {err}",
                    ev.seq
                ),
            )
        })?;
    if fields.operator.trim().is_empty() {
        return Err(EngineError::Invariant(
            "lift",
            format!(
                "operator/commanded lift at seq {} names an empty operator",
                ev.seq
            ),
        ));
    }
    let scope = parse_lift_scope(fields.args)?;
    Ok(Some(CommandedLift {
        command_id,
        operator: fields.operator,
        scope,
    }))
}

fn parse_lift_accepted(
    ev: &EventEnvelope,
    command_id: &str,
    operator: &str,
    scope: &ReplayLiftScope,
) -> Result<AcceptedLift, EngineError> {
    let fields: LiftAcceptedPayload =
        serde_json::from_value(ev.payload.clone()).map_err(|err| {
            EngineError::Invariant(
                "lift",
                format!(
                    "malformed operator/accepted payload at seq {}: {err}",
                    ev.seq
                ),
            )
        })?;
    if fields.reason.trim().is_empty() {
        return Err(EngineError::Invariant(
            "lift",
            format!(
                "operator/accepted lift at seq {} names an empty reason",
                ev.seq
            ),
        ));
    }
    let accepted_at = OffsetDateTime::parse(&ev.recorded_at, &Rfc3339).map_err(|err| {
        EngineError::Invariant(
            "lift",
            format!("operator/accepted lift at seq {} has bad ts: {err}", ev.seq),
        )
    })?;
    Ok(AcceptedLift {
        command_id: command_id.to_string(),
        operator: operator.to_string(),
        reason: fields.reason,
        scope: scope.clone(),
        accepted_at,
    })
}

fn accepted_lifts_after(
    events: &[EventEnvelope],
    waiting_seq: u64,
) -> Result<Vec<AcceptedLift>, EngineError> {
    let mut commanded: BTreeMap<&str, (String, ReplayLiftScope)> = BTreeMap::new();
    let mut accepted = Vec::new();
    for ev in events.iter().filter(|e| e.seq > waiting_seq) {
        if ev.event_type == EventType::OperatorCommanded {
            if let Some(cmd) = parse_lift_commanded(ev)? {
                commanded.insert(cmd.command_id, (cmd.operator, cmd.scope));
            }
        } else if ev.event_type == EventType::OperatorAccepted {
            let command_id = brokkr_core::accepted_command(ev)?;
            if let Some((operator, scope)) = commanded.get(command_id) {
                accepted.push(parse_lift_accepted(ev, command_id, operator, scope)?);
            }
        }
    }
    Ok(accepted)
}

/// Re-derive and idempotently persist any missing `provider_lifts` grant rows
/// for accepted `lift` commands committed to `events` (and any newly appended
/// suffix loaded via `Journal::load_after`) after the active wait's terminal
/// event (covers crash or `ProjectionLag` between event-log commit and
/// `grant_lifts`, including live waits on decoupled `fs:` stores; decision 0148).
pub(in crate::engine) fn sync_port_lifts(
    journal: &DynJournal,
    run_id: &str,
    events: &[EventEnvelope],
    effect_id: &str,
    waits: &[ProviderWait],
    now: OffsetDateTime,
) -> Result<(), EngineError> {
    let reloaded;
    let live_events: &[EventEnvelope] = if let Some(last) = events.last() {
        let suffix = journal.load_after(run_id, last.seq, &last.event_hash)?;
        if suffix.is_empty() {
            events
        } else {
            let mut combined = Vec::with_capacity(events.len() + suffix.len());
            combined.extend_from_slice(events);
            combined.extend(suffix);
            reloaded = combined;
            &reloaded
        }
    } else {
        events
    };
    let Some(waiting_seq) = brokkr_core::fold::fold(live_events)?.waiting else {
        return Ok(());
    };
    let accepted = accepted_lifts_after(live_events, waiting_seq)?;
    if accepted.is_empty() {
        return Ok(());
    }
    let ports = CooldownPorts::new(journal.coordination());
    for lift in accepted {
        if ports.is_lift_handled(run_id, &lift.command_id)? {
            continue;
        }
        let planned = plan_port_grants_for(
            &ports,
            run_id,
            live_events,
            waiting_seq,
            effect_id,
            waits,
            PortGrantBasis::Accepted(&lift),
        );
        let planned = planned?;
        persist_grants(
            &ports,
            run_id,
            &lift.command_id,
            &lift.operator,
            &lift.reason,
            &planned,
            now,
        )?;
    }
    Ok(())
}

/// Acceptance and crash recovery both record a receipt for a covered command.
pub(super) fn persist_grants(
    lifts: &dyn ProviderLifts,
    run_id: &str,
    command_id: &str,
    operator: &str,
    reason: &str,
    planned: &[OwnedGrant],
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    if planned.is_empty() {
        return lifts.mark_lift_handled(run_id, command_id);
    }
    let grants: Vec<_> = planned
        .iter()
        .map(|grant| grant.as_new_for(run_id, command_id, operator, reason))
        .collect();
    lifts.grant_lifts(&grants, now).map(drop)
}

fn port_already_covered(
    cooldowns: &dyn CooldownStore,
    existing: &EffectLifts,
    rounds: u64,
    wait: &ProviderWait,
) -> Result<bool, StoreError> {
    if existing
        .unconsumed
        .iter()
        .any(|grant| grant_matches(rounds, wait, grant))
    {
        return Ok(true);
    }
    let latest = existing
        .answered
        .iter()
        .filter(|answer| grant_matches(rounds, wait, &answer.grant))
        .map(|answer| answer.answered_at)
        .max();
    match latest {
        None => Ok(false),
        Some(answered_at) => {
            let aggregate = crate::engine::journal::port_cooldown_aggregate(
                cooldowns,
                &wait.provider,
                &wait.route,
                OffsetDateTime::now_utc(),
            );
            let aggregate: Option<CooldownAggregate> = aggregate?;
            Ok(!answer_recooled(aggregate.as_ref(), answered_at))
        }
    }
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
