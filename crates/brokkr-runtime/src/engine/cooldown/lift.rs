//! Provider cool-down lift consumption and per-site current-round derivation
//! (decision 0106 ruling 3, slice 0106c3a).

use std::collections::BTreeMap;

use brokkr_core::envelope::EventType;
use brokkr_core::park::Park;
use brokkr_core::{EventEnvelope, ProbeAnswer, ProviderWait};
use brokkr_store::{AnsweredLift, CooldownAggregate, LiftGrant, StoreError};

use crate::engine::EngineStore;
use thiserror::Error;
use time::OffsetDateTime;

use super::held::HeldEnd;
use super::wait::WaitEnds;
use super::{episode_by_site, park_of, CooldownError, Engine, EngineError, Episode};

/// Why a waiting engine could not read its effect's lift grants: the store
/// refused, in its own words, and the run parks rather than probing or
/// skipping a grant blindly.
#[derive(Debug, Error)]
#[error("the cool-down lifts for run {run} effect {effect} cannot be read: {source}")]
struct LiftsUnreadable {
    run: String,
    effect: String,
    #[source]
    source: StoreError,
}

/// The unconsumed lift grants matching each cooled site's current round for an
/// effect, keyed by the site tag (`""` for an inline seat).
#[derive(Debug, Default)]
pub(super) struct ActiveLifts {
    by_site: BTreeMap<String, LiftGrant>,
}

impl ActiveLifts {
    #[cfg(test)]
    pub(super) fn empty() -> Self {
        Self::default()
    }

    pub(super) fn contains(&self, wait: &ProviderWait) -> bool {
        self.by_site.contains_key(site_key(wait))
    }

    pub(super) fn for_wait(&self, wait: &ProviderWait) -> Option<&LiftGrant> {
        self.by_site.get(site_key(wait))
    }

    pub(super) fn has_new_over(&self, known: &Self) -> bool {
        self.by_site
            .keys()
            .any(|site| !known.by_site.contains_key(site))
    }

    /// Whether an active grant matches `end`'s own site, provider and route
    /// (fix round 0106c3ar1: a grant for an ordinary site sharing a held
    /// site's route does not take the held wait).
    pub(super) fn covers_held(&self, end: &HeldEnd) -> bool {
        self.by_site.get(&end.site).is_some_and(|grant| {
            (grant.provider.as_str(), grant.route.as_str())
                == (end.provider.as_str(), end.route.as_str())
        })
    }
}

/// Active (unconsumed) and answered lift grants for an effect's current
/// rounds, derived from one store snapshot.
#[derive(Debug, Default)]
pub(super) struct SiteLifts {
    pub(super) active: ActiveLifts,
    pub(super) answered: Vec<ProbeAnswer>,
}

/// Sites whose current round has already answered: either in this drive's
/// carried `answers` or through an answered lifted probe recorded in the store.
pub(super) struct AnsweredSites<'a> {
    answers: &'a [ProbeAnswer],
    lifts: &'a [ProbeAnswer],
}

impl<'a> AnsweredSites<'a> {
    #[cfg(test)]
    pub(super) fn empty() -> Self {
        Self {
            answers: &[],
            lifts: &[],
        }
    }

    pub(super) fn new(answers: &'a [ProbeAnswer], lifts: &'a [ProbeAnswer]) -> Self {
        Self { answers, lifts }
    }

    pub(super) fn contains_site(&self, site: &str) -> bool {
        let has = |list: &[ProbeAnswer]| {
            list.iter()
                .any(|ans| ans.site.as_deref().unwrap_or("") == site)
        };
        has(self.lifts) || has(self.answers)
    }

    pub(super) fn contains(&self, wait: &ProviderWait) -> bool {
        self.contains_site(site_key(wait))
    }
}

/// What a deferred probe round leaves the wait loop: sleep again (an ordinary
/// sibling waits, or a lifted site deferred on a peer hold or fenced route),
/// or end the drive quietly on an unlifted held site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HeldOutcome {
    WaitAgain,
    EndDrive,
}

/// Sampled watermark of `provider_lifts` across wait slices (fix round
/// 0106c3ar1, L1): `Known(seq)` when the unjudged sample succeeded, or
/// `Unknown` when it failed so every slice forces the judged read rather than
/// treating two failures as unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LiftWater {
    Known(i64),
    Unknown,
}

impl LiftWater {
    pub(super) fn sample(store: &EngineStore) -> Self {
        match store.lift_high_water() {
            Some(seq) => Self::Known(seq),
            None => Self::Unknown,
        }
    }

    pub(super) fn unchanged(self, previous: Self) -> bool {
        matches!((self, previous), (Self::Known(now), Self::Known(prev)) if now == prev)
    }
}

/// The state [`Engine::wait_in_slices`] carries across slices to wake on a new
/// lift grant for this effect without re-running the judged reader on every
/// unchanged slice.
pub(super) struct SliceWatch<'a> {
    pub(super) events: &'a [EventEnvelope],
    pub(super) effect_id: &'a str,
    pub(super) waits: &'a [ProviderWait],
    pub(super) known: &'a ActiveLifts,
    pub(super) seen_lifts: LiftWater,
    pub(super) seen_high: Option<i64>,
}

/// What one probe's pre-dispatch gate found: clear to probe (with any active
/// grants), still held by a standing probe hold or unlifted/fenced route, or a
/// store refusal to park with.
pub(super) enum ProbeGate {
    Clear(ActiveLifts),
    Held,
    Parked(Park),
}

/// The wait-round snapshot read together at one clock instant.
pub(super) struct WaitSnapshot {
    pub(super) now: OffsetDateTime,
    pub(super) seen_lifts: LiftWater,
    pub(super) seen_high: Option<i64>,
    pub(super) lifted: ActiveLifts,
    pub(super) answered_lifts: Vec<ProbeAnswer>,
    pub(super) ends: WaitEnds,
    cooled_routes: Vec<RouteCooldown>,
}

impl WaitSnapshot {
    /// Drop any carried answer whose route is back in force (a row or hold
    /// recorded after that site answered), so the site re-probes once the new
    /// aggregate passes.
    pub(super) fn evict_recooled(&self, answers: &mut Vec<ProbeAnswer>) {
        answers.retain(|answer| !recooled_on(&self.cooled_routes, answer));
    }
}

type RouteCooldown = ((String, String), CooldownAggregate);

/// A standing hold still holds. An ordinary end must reach past this
/// answer even if the store sample was taken on an earlier clock.
pub(in crate::engine) fn answer_recooled(
    aggregate: Option<&CooldownAggregate>,
    answered_at: OffsetDateTime,
) -> bool {
    match aggregate {
        Some(CooldownAggregate::Ordinary(row)) => row.until > answered_at,
        Some(CooldownAggregate::Held { .. }) => true,
        None => false,
    }
}

fn recooled_on(cooled: &[RouteCooldown], answer: &ProbeAnswer) -> bool {
    cooled
        .iter()
        .filter(|((provider, route), _)| (provider, route) == (&answer.provider, &answer.route))
        .any(|(_, aggregate)| answer_recooled(Some(aggregate), answer.answered_at))
}

/// A new lift for a re-cooled site can wake it despite its old answer.
/// Without a new lift the old answer still keeps the site's original
/// reset out of the wait end while the new aggregate holds it.
fn gate_answers(
    carried: &[ProbeAnswer],
    lifts: &SiteLifts,
    cooled: &[RouteCooldown],
) -> Vec<ProbeAnswer> {
    carried
        .iter()
        .chain(&lifts.answered)
        .filter(|answer| {
            !lifts
                .active
                .by_site
                .contains_key(answer.site.as_deref().unwrap_or(""))
                || !recooled_on(cooled, answer)
        })
        .cloned()
        .collect()
}

fn box_park(error: CooldownError) -> Box<Park> {
    Box::new(park_of(&error))
}

pub(in crate::engine) fn site_key(wait: &ProviderWait) -> &str {
    wait.site.as_deref().unwrap_or("")
}

fn round_of(episode: &Episode, wait: &ProviderWait) -> u64 {
    episode
        .rounds
        .get(&wait.site)
        .copied()
        .unwrap_or(0)
        .max(wait.rounds)
}

pub(in crate::engine) fn grant_matches(
    rounds: u64,
    wait: &ProviderWait,
    grant: &LiftGrant,
) -> bool {
    (
        site_key(wait),
        rounds,
        wait.provider.as_str(),
        wait.route.as_str(),
    ) == (
        grant.site.as_str(),
        grant.rounds,
        grant.provider.as_str(),
        grant.route.as_str(),
    )
}

fn filter_active(episode: &Episode, waits: &[ProviderWait], grants: Vec<LiftGrant>) -> ActiveLifts {
    let mut by_site = BTreeMap::new();
    for grant in grants {
        if waits
            .iter()
            .any(|wait| grant_matches(round_of(episode, wait), wait, &grant))
        {
            by_site.entry(grant.site.clone()).or_insert(grant);
        }
    }
    ActiveLifts { by_site }
}

fn filter_answered(
    episode: &Episode,
    waits: &[ProviderWait],
    grants: Vec<AnsweredLift>,
) -> Vec<ProbeAnswer> {
    grants
        .into_iter()
        .filter(|item| {
            waits
                .iter()
                .any(|wait| grant_matches(round_of(episode, wait), wait, &item.grant))
        })
        .map(|item| ProbeAnswer {
            site: (!item.grant.site.is_empty()).then_some(item.grant.site),
            provider: item.grant.provider,
            route: item.grant.route,
            answered_at: item.answered_at,
        })
        .collect()
}

/// Whether `lifts` authorizes any held site in `held_ends`, or refused to read
/// so the wait loop must run and park by name instead of masking the refusal.
pub(super) fn lifts_cover_any(lifts: &Result<SiteLifts, Box<Park>>, held_ends: &[HeldEnd]) -> bool {
    match lifts {
        Ok(lifts) => held_ends.iter().any(|end| lifts.active.covers_held(end)),
        Err(_) => true,
    }
}

/// A cooled site's current round in `effect_id`'s episode: the latest terminal
/// wait's `rounds` or any later probe round recorded for that site, read whole
/// through [`episode_by_site`] without resetting the chain.
pub(in crate::engine) fn current_round(
    store: &EngineStore,
    run_id: &str,
    events: &[EventEnvelope],
    effect_id: &str,
    wait: &ProviderWait,
) -> Result<u64, CooldownError> {
    let episode = episode_by_site(store, run_id, events, effect_id)?;
    Ok(round_of(&episode, wait))
}

pub(in crate::engine) fn current_round_ports(
    journal: &brokkr_store::ports::DynJournal,
    run_id: &str,
    events: &[EventEnvelope],
    effect_id: &str,
    wait: &ProviderWait,
) -> Result<u64, CooldownError> {
    let episode = super::episode_by_site_in(
        super::CooldownSource::Ports(journal),
        run_id,
        events,
        effect_id,
    );
    let episode = episode?;
    Ok(round_of(&episode, wait))
}

pub(in crate::engine) fn current_round_sqlite(
    store: &brokkr_store::Store,
    run_id: &str,
    events: &[EventEnvelope],
    effect_id: &str,
    wait: &ProviderWait,
) -> Result<u64, CooldownError> {
    let episode = super::episode_by_site_in(
        super::CooldownSource::Sqlite(store),
        run_id,
        events,
        effect_id,
    )?;
    Ok(round_of(&episode, wait))
}

impl Engine {
    /// Unconsumed and answered lift grants for `(self.run_id, effect_id)`
    /// whose `(site, rounds, provider, route)` match a cooled site's current
    /// round in `effect_id`'s episode. Grants for older rounds or other routes
    /// authorize nothing; any store or episode refusal returns the park reason.
    pub(super) fn site_lifts(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
    ) -> Result<SiteLifts, Box<Park>> {
        if let Some(journal) = self.store.ports_journal() {
            crate::engine::operator::lift::sync_port_lifts(
                journal,
                &self.run_id,
                events,
                effect_id,
                waits,
                self.now(),
            )
            .map_err(|err| Box::new(Park::ruled(err.to_string())))?;
        }
        let lifts = self
            .store
            .effect_lifts(&self.run_id, effect_id)
            .map_err(|source| {
                Box::new(Park::ruled(
                    LiftsUnreadable {
                        run: self.run_id.clone(),
                        effect: effect_id.to_string(),
                        source,
                    }
                    .to_string(),
                ))
            })?;
        if lifts.unconsumed.is_empty() && lifts.answered.is_empty() {
            return Ok(SiteLifts::default());
        }
        let episode =
            episode_by_site(&self.store, &self.run_id, events, effect_id).map_err(box_park)?;
        Ok(SiteLifts {
            active: filter_active(&episode, waits, lifts.unconsumed),
            answered: filter_answered(&episode, waits, lifts.answered),
        })
    }

    /// Whether a new active lift (or an unreadable lift store, which the wait
    /// loop then parks on) appeared since `watch.known` was sampled.
    pub(super) fn has_new_lift(&self, watch: &SliceWatch<'_>) -> bool {
        match self.site_lifts(watch.events, watch.effect_id, watch.waits) {
            Ok(lifts) => lifts.active.has_new_over(watch.known),
            Err(_) => true,
        }
    }

    /// Decide whether a deferred probe round waits again or ends the drive
    /// quietly: end quietly only when at least one unanswered held site
    /// remains past `now` and no remaining held site still holds an active
    /// unconsumed lift (so a peer hold or fenced route deferring a lifted site
    /// returns to the sliced wait). A lift-store read error also returns
    /// [`HeldOutcome::WaitAgain`] so the next wait snapshot parks by name.
    pub(super) fn remaining_held_outcome(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
        answers: &[ProbeAnswer],
    ) -> HeldOutcome {
        let lifts = self.site_lifts(events, effect_id, waits);
        let answered_lifts = lifts.as_ref().map_or(&[][..], |lifts| &lifts.answered);
        let answered = AnsweredSites::new(answers, answered_lifts);
        let held_ends = self.active_held_ends(events, effect_id, waits, self.now(), &answered);
        if held_ends.is_empty() || lifts_cover_any(&lifts, &held_ends) {
            HeldOutcome::WaitAgain
        } else {
            HeldOutcome::EndDrive
        }
    }

    /// Read the current time, lift watermark, active/answered grants and wait
    /// ends for one wait-loop or probe-gate sample.
    pub(super) fn wait_snapshot(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
        answers: &[ProbeAnswer],
    ) -> Result<WaitSnapshot, Box<Park>> {
        let now = self.now();
        let aggregates = self.cool_down_aggregates(waits, now).map_err(box_park)?;
        let cooled_routes: Vec<_> = aggregates
            .iter()
            .map(|((p, r), aggregate)| (((*p).to_string(), (*r).to_string()), aggregate.clone()))
            .collect();
        let seen_lifts = LiftWater::sample(&self.store);
        let seen_high = self.store.high_water(&self.run_id).ok();
        let lifts = self.site_lifts(events, effect_id, waits)?;
        let standing = gate_answers(answers, &lifts, &cooled_routes);
        let answered = AnsweredSites::new(&standing, &[]);
        let ends = Self::wait_ends_from(waits, now, aggregates, &lifts.active, &answered)
            .map_err(box_park)?;
        Ok(WaitSnapshot {
            now,
            seen_lifts,
            seen_high,
            lifted: lifts.active,
            answered_lifts: lifts.answered,
            ends,
            cooled_routes,
        })
    }

    /// Pre-probe gate for `wait`: read active/answered lifts and check whether
    /// `wait` is clear to probe now (a lifted site skips its own `until` and
    /// ordinary rows on its route while still waiting on a standing probe hold
    /// or a fenced route; an unlifted site keeps its own `until`).
    pub(super) fn probe_gate(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
        answered: &[ProbeAnswer],
        wait: &ProviderWait,
    ) -> ProbeGate {
        match self.wait_snapshot(events, effect_id, waits, answered) {
            Ok(snap) if snap.ends.site_clear_at(&wait.site, snap.now) => {
                ProbeGate::Clear(snap.lifted)
            }
            Ok(_) => ProbeGate::Held,
            Err(park) => ProbeGate::Parked(*park),
        }
    }

    /// Advance the engine's armed fence past per-run `lift` operator events
    /// that lawfully landed while this driver waited in `take_cooldown`
    /// (decision 0106 ruling 3, slice 0106c3b). Any non-lift event leaves the
    /// fence untouched so decision 0029's `JournalMoved` still fires.
    pub(super) fn advance_fence_over_lifts(&mut self) -> Result<(), EngineError> {
        let Some((fenced_seq, _)) = self.fence.head else {
            return Ok(());
        };
        let events = self.store.load(&self.run_id)?;
        let tail: Vec<&EventEnvelope> = events.iter().filter(|e| e.seq > fenced_seq).collect();
        if tail.is_empty() {
            return Ok(());
        }
        if tail.iter().all(|event| is_lift_event(&events, event)) {
            self.store
                .carry(brokkr_core::summary::Account::whole(&self.run_id, &events));
            self.fence.arm_from(&events);
        }
        Ok(())
    }
}

fn is_lift_event(events: &[EventEnvelope], event: &EventEnvelope) -> bool {
    use EventType::*;

    match event.event_type {
        OperatorCommanded => commanded_lift(event),
        OperatorAccepted | OperatorRejected => {
            crate::engine::operator::command_for(events, event).is_some_and(commanded_lift)
        }
        RunStarted | PhaseEntered | EffectRequested | EffectStarted | EffectCheckpointed
        | EffectSucceeded | EffectFailed | EffectIndeterminate | TransitionDecided | RunParked
        | RunCompleted | RunStopped => false,
    }
}

fn commanded_lift(event: &EventEnvelope) -> bool {
    brokkr_core::operator_command(event)
        .ok()
        .and_then(|(_, word)| brokkr_core::fold::OperatorCommand::parse(word))
        == Some(brokkr_core::fold::OperatorCommand::Lift)
}
