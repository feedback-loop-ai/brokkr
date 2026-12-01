//! Additional routes discovered by the retry fence have their own wait
//! bounds. They contribute no rows or probes to the effect's episode.

use std::collections::{BTreeMap, BTreeSet};

use brokkr_core::park::{Park, ParkCause, ProviderLimitRefusal};
use brokkr_core::ProviderWait;
use brokkr_store::{CooldownAggregate, RowEnd};
use time::{Duration as TimeDuration, OffsetDateTime};

use super::super::held::{bound, Bound};
use super::super::lift::{ActiveLifts, AnsweredSites};
use super::super::{park_of, CooldownError, Engine, SLICE};
use super::{whole, Charge};

type Route<'a> = (&'a str, &'a str);

#[derive(Debug)]
pub(in crate::engine::cooldown) struct WaitEnds {
    pub(super) recorded: OffsetDateTime,
    fenced: Vec<((String, String), RouteEnd)>,
    lifted_ready: BTreeSet<Option<String>>,
    lifted_held: bool,
}

impl WaitEnds {
    /// Whether `site` is clear to probe at `now`: fenced routes are empty, and
    /// either the full wait passed or `site` itself has an active lift with no
    /// standing probe hold on its route (fix round 0106c3ar1, L2).
    pub(in crate::engine::cooldown) fn site_clear_at(
        &self,
        site: &Option<String>,
        now: OffsetDateTime,
    ) -> bool {
        self.fenced.is_empty() && (self.recorded <= now || self.lifted_ready.contains(site))
    }

    /// Whether the wait loop can stop sleeping and probe at least one site at
    /// `now`: either every site passed or at least one lifted site is ready.
    pub(in crate::engine::cooldown) fn any_ready_at(&self, now: OffsetDateTime) -> bool {
        self.fenced.is_empty() && (self.recorded <= now || !self.lifted_ready.is_empty())
    }

    /// The target instant to sleep to: `now` if a site is already ready to
    /// probe, at most one slice if a lifted site is waiting on a standing
    /// probe hold, or `end` otherwise.
    pub(in crate::engine::cooldown) fn wake_at(
        &self,
        end: OffsetDateTime,
        now: OffsetDateTime,
    ) -> OffsetDateTime {
        if self.any_ready_at(now) {
            return now;
        }
        if self.lifted_held {
            return end.min(now.saturating_add(slice()));
        }
        end
    }

    fn mark_lifted(
        &mut self,
        waits: &[ProviderWait],
        lifted: &ActiveLifts,
        answered: &AnsweredSites<'_>,
        held_routes: &BTreeSet<Route<'_>>,
    ) {
        for wait in waits {
            if answered.contains(wait) || !lifted.contains(wait) {
                continue;
            }
            if held_routes.contains(&(wait.provider.as_str(), wait.route.as_str())) {
                self.lifted_held = true;
            } else {
                self.lifted_ready.insert(wait.site.clone());
            }
        }
    }
}

/// The wait target and the row that gave it. A standing probe's next poll
/// is computed from the clock, while its stored deadline and words stay
/// together for the park.
#[derive(Debug)]
struct RouteEnd {
    target: OffsetDateTime,
    row: RowEnd,
}

impl RouteEnd {
    fn ordinary(row: RowEnd) -> Self {
        Self {
            target: row.until,
            row,
        }
    }

    fn held(
        (provider, route): Route<'_>,
        probe: RowEnd,
        now: OffsetDateTime,
    ) -> Result<Self, CooldownError> {
        let target = now
            .checked_add(slice())
            .ok_or_else(|| CooldownError::HeldPastTheClock {
                provider: provider.to_string(),
                route: route.to_string(),
            })?;
        Ok(Self { target, row: probe })
    }

    fn of(
        key: Route<'_>,
        aggregate: CooldownAggregate,
        now: OffsetDateTime,
    ) -> Result<Self, CooldownError> {
        match aggregate {
            CooldownAggregate::Ordinary(row) => Ok(Self::ordinary(row)),
            CooldownAggregate::Held { probe, ordinary } => {
                let held = Self::held(key, probe, now)?;
                Ok(ordinary
                    .filter(|row| row.until >= held.target)
                    .map_or(held, Self::ordinary))
            }
        }
    }

    fn for_route(
        key: Route<'_>,
        aggregate: CooldownAggregate,
        now: OffsetDateTime,
        route_lifted: bool,
    ) -> Result<Option<Self>, CooldownError> {
        if !route_lifted {
            return Self::of(key, aggregate, now).map(Some);
        }
        match aggregate {
            CooldownAggregate::Ordinary(_) => Ok(None),
            CooldownAggregate::Held { probe, .. } => Self::held(key, probe, now).map(Some),
        }
    }
}

fn slice() -> TimeDuration {
    TimeDuration::seconds(SLICE.as_secs() as i64)
}

/// Observed time per additional route, retained until the retry is admitted.
/// A route absent from a sample stops accruing time at that sample.
#[derive(Default)]
pub(crate) struct FencedCharges(BTreeMap<(String, String), Charge>);

impl FencedCharges {
    pub(super) fn sample(&mut self, now: OffsetDateTime) {
        for charge in self.0.values_mut() {
            *charge = charge.to_uncovered(now);
            charge.last = None;
        }
    }
}

impl Engine {
    #[cfg(test)]
    pub(in crate::engine::cooldown) fn cool_down_ends(
        &self,
        waits: &[ProviderWait],
        now: OffsetDateTime,
    ) -> Result<WaitEnds, CooldownError> {
        let aggregates = self.cool_down_aggregates(waits, now)?;
        Self::wait_ends_from(
            waits,
            now,
            aggregates,
            &ActiveLifts::empty(),
            &AnsweredSites::empty(),
        )
    }

    pub(in crate::engine::cooldown) fn wait_ends_from(
        waits: &[ProviderWait],
        now: OffsetDateTime,
        aggregates: Vec<(Route<'_>, CooldownAggregate)>,
        lifted: &ActiveLifts,
        answered: &AnsweredSites<'_>,
    ) -> Result<WaitEnds, CooldownError> {
        let recorded = waits
            .iter()
            .filter(|wait| !lifted.contains(wait) && !answered.contains(wait))
            .map(|wait| wait.until)
            .max()
            .unwrap_or(now);
        let mut ends = WaitEnds {
            recorded,
            fenced: Vec::new(),
            lifted_ready: BTreeSet::new(),
            lifted_held: false,
        };
        let mut held_routes = BTreeSet::new();
        for (key @ (provider, route), aggregate) in aggregates {
            if matches!(aggregate, CooldownAggregate::Held { .. }) {
                held_routes.insert(key);
            }
            let mut matching = waits
                .iter()
                .filter(|wait| (wait.provider.as_str(), wait.route.as_str()) == key)
                .peekable();
            if matching.peek().is_some() {
                let route_lifted = matching.all(|wait| lifted.contains(wait));
                if let Some(end) = RouteEnd::for_route(key, aggregate, now, route_lifted)? {
                    ends.recorded = ends.recorded.max(end.target);
                }
            } else {
                let end = RouteEnd::of(key, aggregate, now)?;
                ends.fenced
                    .push(((provider.to_string(), route.to_string()), end));
            }
        }
        ends.mark_lifted(waits, lifted, answered, &held_routes);
        Ok(ends)
    }

    /// Judge each extra route against its own maximum. Poll in slices while
    /// there are extra routes so the end of one never postpones another's
    /// next budget check.
    pub(super) fn fenced_wait_end(
        &mut self,
        ends: &WaitEnds,
        now: OffsetDateTime,
    ) -> Result<OffsetDateTime, Box<Park>> {
        self.cooldown.fenced_charge.sample(now);
        let mut target = ends.recorded;
        for (key, end) in &ends.fenced {
            let charge = self
                .cooldown
                .fenced_charge
                .0
                .entry(key.clone())
                .or_default();
            charge.last = Some(now);
            let seconds = whole(charge.unrecorded.saturating_add(end.target - now));
            self.judge_fenced_route(key, end, seconds)?;
            target = target.max(end.target).min(now.saturating_add(slice()));
        }
        Ok(target)
    }

    fn judge_fenced_route(
        &self,
        (provider, route): &(String, String),
        end: &RouteEnd,
        seconds: u64,
    ) -> Result<(), Box<Park>> {
        let bounds = self.cooldown_bounds(provider, route).map_err(|source| {
            Box::new(park_of(&CooldownError::WaitBoundsUnreadable {
                provider: provider.clone(),
                route: route.clone(),
                source: Box::new(source),
            }))
        })?;
        let max_seconds = bounds.map_or(u64::MAX, |bounds| u64::from(bounds.max_seconds.get()));
        if let Bound::Past(_) = bound(None, seconds, 0, max_seconds) {
            return Err(Box::new(Park::new(
                format!(
                    "cool-down for {provider}/{route} would wait {seconds}s, past the declared \
                     {max_seconds}s maximum: {}",
                    end.row.reason
                ),
                ParkCause::refusal(
                    provider,
                    ProviderLimitRefusal::PastMaximum {
                        route: route.clone(),
                        until: end.row.until,
                        seconds,
                        max_seconds,
                    },
                ),
            )));
        }
        Ok(())
    }

    /// Every aggregate the cooled sites stand at, at `now`, through the
    /// gates' own in-force read: every unexpired row and every standing
    /// probe hold, another run's or an earlier drive's of this run alike.
    /// The routes a refused start of this effect found held are read with
    /// the waits' own, so the wait waits on them too, charged as any other
    /// (fix round 0106b1r15, R1). This drive's own probe never stands while
    /// its wait reads: its answer or settled end ends its hold, its renewed
    /// round's commit ends it, and any other end parks. A store refusal
    /// gives the park reason.
    pub(in crate::engine::cooldown) fn cool_down_aggregates<'w>(
        &'w self,
        waits: &'w [ProviderWait],
        now: OffsetDateTime,
    ) -> Result<Vec<(Route<'w>, CooldownAggregate)>, CooldownError> {
        let waited = (waits.iter()).map(|wait| (wait.provider.as_str(), wait.route.as_str()));
        let fenced = (self.cooldown.fenced.iter()).map(|(p, r)| (p.as_str(), r.as_str()));
        let mut aggregates = Vec::new();
        for (provider, route) in waited.chain(fenced) {
            #[cfg(test)]
            super::super::tests::held_start::before_route(provider, route);
            match self.store.cooldown(provider, route, now) {
                Ok(Some(aggregate)) => aggregates.push(((provider, route), aggregate)),
                Ok(None) => {}
                Err(source) => {
                    return Err(CooldownError::AggregateUnreadable {
                        provider: provider.to_string(),
                        route: route.to_string(),
                        source: Box::new(source),
                    })
                }
            }
        }
        Ok(aggregates)
    }
}
