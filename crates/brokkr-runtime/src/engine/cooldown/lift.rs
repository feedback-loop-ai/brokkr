//! Provider cool-down lift consumption and per-site current-round derivation
//! (decision 0106 ruling 3, slice 0106c3a).

use std::collections::BTreeMap;

use brokkr_core::park::Park;
use brokkr_core::{EventEnvelope, ProbeAnswer, ProviderWait};
use brokkr_store::{LiftGrant, Store, StoreError};
use thiserror::Error;
use time::OffsetDateTime;

use super::held::HeldEnd;
use super::wait::WaitEnds;
use super::{episode_by_site, park_of, CooldownError, Engine, Episode};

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

    pub(super) fn covers_route(&self, provider: &str, route: &str) -> bool {
        self.by_site
            .values()
            .any(|grant| (grant.provider.as_str(), grant.route.as_str()) == (provider, route))
    }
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
    pub(super) fn sample(store: &Store) -> Self {
        match store.lift_high_water() {
            Ok(seq) => Self::Known(seq),
            Err(_) => Self::Unknown,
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
    pub(super) lifted: ActiveLifts,
    pub(super) ends: WaitEnds,
}

fn box_park(error: CooldownError) -> Box<Park> {
    Box::new(park_of(&error))
}

fn site_key(wait: &ProviderWait) -> &str {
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

fn grant_matches(episode: &Episode, wait: &ProviderWait, grant: &LiftGrant) -> bool {
    (
        site_key(wait),
        round_of(episode, wait),
        wait.provider.as_str(),
        wait.route.as_str(),
    ) == (
        grant.site.as_str(),
        grant.rounds,
        grant.provider.as_str(),
        grant.route.as_str(),
    )
}

/// A cooled site's current round in `effect_id`'s episode: the latest terminal
/// wait's `rounds` or any later probe round recorded for that site, read whole
/// through [`episode_by_site`] without resetting the chain.
pub(in crate::engine) fn current_round(
    store: &Store,
    run_id: &str,
    events: &[EventEnvelope],
    effect_id: &str,
    wait: &ProviderWait,
) -> Result<u64, CooldownError> {
    let episode = episode_by_site(store, run_id, events, effect_id)?;
    Ok(round_of(&episode, wait))
}

impl Engine {
    /// Unconsumed lift grants for `(self.run_id, effect_id)` whose `(site,
    /// rounds)` match a cooled site's current round in `effect_id`'s episode.
    /// Grants for older rounds authorize nothing; any store or episode refusal
    /// returns the park reason to park with.
    pub(super) fn active_lifts(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
    ) -> Result<ActiveLifts, Box<Park>> {
        let grants = self
            .store
            .unconsumed_lifts(&self.run_id, effect_id)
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
        if grants.is_empty() {
            return Ok(ActiveLifts::default());
        }
        let episode =
            episode_by_site(&self.store, &self.run_id, events, effect_id).map_err(box_park)?;
        let mut by_site = BTreeMap::new();
        for grant in grants {
            if waits
                .iter()
                .any(|wait| grant_matches(&episode, wait, &grant))
            {
                by_site.entry(grant.site.clone()).or_insert(grant);
            }
        }
        Ok(ActiveLifts { by_site })
    }

    /// Whether a new active lift (or an unreadable lift store, which the wait
    /// loop then parks on) appeared since `watch.known` was sampled.
    pub(super) fn has_new_lift(&self, watch: &SliceWatch<'_>) -> bool {
        match self.active_lifts(watch.events, watch.effect_id, watch.waits) {
            Ok(lifted) => lifted.has_new_over(watch.known),
            Err(_) => true,
        }
    }

    /// Whether a held wait with active `held_ends` should proceed into the
    /// wait loop rather than refusing `HeldWait`: true when an unconsumed
    /// grant names any held site's current round on its route (fix round
    /// 0106c3ar1, L2), or when the lift read refuses so the wait loop parks by
    /// name instead of masking the refusal.
    pub(super) fn held_wait_lifted(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
        held_ends: &[HeldEnd],
    ) -> bool {
        match self.active_lifts(events, effect_id, waits) {
            Ok(lifted) => held_ends
                .iter()
                .any(|end| lifted.covers_route(&end.provider, &end.route)),
            Err(_) => true,
        }
    }

    /// Whether an unlifted held site still stands after a partial lift probed
    /// its own site: true when at least one active held end remains past `now`,
    /// so the drive ends quietly instead of sleeping an unlifted held wait
    /// in-process.
    pub(super) fn has_remaining_held(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
    ) -> bool {
        !self
            .active_held_ends(events, effect_id, waits, self.now())
            .is_empty()
    }

    /// Read the current time, lift watermark, active grants and wait ends for
    /// one wait-loop sample.
    pub(super) fn wait_snapshot(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
    ) -> Result<WaitSnapshot, Box<Park>> {
        self.wait_snapshot_for(events, effect_id, waits, &[])
    }

    fn wait_snapshot_for(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
        answered: &[ProbeAnswer],
    ) -> Result<WaitSnapshot, Box<Park>> {
        let now = self.now();
        let aggregates = self.cool_down_aggregates(waits, now).map_err(box_park)?;
        let seen_lifts = LiftWater::sample(&self.store);
        let lifted = self.active_lifts(events, effect_id, waits)?;
        let ends =
            Self::wait_ends_from(waits, now, aggregates, &lifted, answered).map_err(box_park)?;
        Ok(WaitSnapshot {
            now,
            seen_lifts,
            lifted,
            ends,
        })
    }

    /// Pre-probe gate for `wait`: read active lifts and check whether `wait`
    /// is clear to probe now (a lifted site skips its own `until` and ordinary
    /// rows on its route while still waiting on a standing probe hold or a
    /// fenced route; an unlifted site keeps its own `until`).
    pub(super) fn probe_gate(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
        answered: &[ProbeAnswer],
        wait: &ProviderWait,
    ) -> ProbeGate {
        match self.wait_snapshot_for(events, effect_id, waits, answered) {
            Ok(snap) if snap.ends.site_clear_at(&wait.site, snap.now) => {
                ProbeGate::Clear(snap.lifted)
            }
            Ok(_) => ProbeGate::Held,
            Err(park) => ProbeGate::Parked(*park),
        }
    }
}
