//! How a probe's hold ends, and its reaper (fix round 0106b1r12). A live
//! engine ends its own probe's hold once the probe's tree is proven over
//! ([`Engine::end_the_hold`], [`Engine::end_own_hold`]), and a renewed
//! round ends it in its own transaction.
//!
//! The reaper (S2): a hold no live
//! engine ended, its engine crashed or its probe's tree left unproven,
//! stands until a settlement proves that tree over. A restarted engine's
//! reaper is the recovery that runs before any probe of the run
//! ([`Engine::recovered_probe`]): it seals a crashed probe's attempt
//! Settled and releases it only where every driver it recorded is sealed
//! Settled, the record writer admission reads. Each attempt the run's own
//! reservation then names settled is proven over, by that recovery, by its
//! own engine or by the operator's attestation, and every hold of the run
//! naming one of them ends here. A hold whose attempt no record proves
//! stands, its route cooled, until a later reaper or an operator's settle
//! record settles it: the trade decision 0106's slice text states. A
//! resumed engine runs the same recovery and reaper once at its first
//! turn, whatever its cursor ([`Engine::reap_at_start`]), so a resume that
//! never reaches a wait still settles what its records prove.

use brokkr_core::park::Park;
use brokkr_core::{EventEnvelope, ProviderWait};
use brokkr_store::ports::ProbeHolds;
use brokkr_store::StoreError;
use time::OffsetDateTime;

use super::Probe;
use crate::engine::broker::Observed;
use crate::engine::Engine;

/// Why the reaper ended no hold: the store refused, in its own words. The
/// holds stand, and the caller parks with these words.
#[derive(Debug, thiserror::Error)]
#[error(
    "the cool-down probe holds of run {run} whose attempts are settled could not be ended: \
     {source}; their routes stay held, and no probe or retry may start"
)]
pub(in crate::engine) struct Unreaped {
    run: String,
    #[source]
    source: StoreError,
}

impl Engine {
    /// End the probe's own hold once its tree is proven ended, and go on
    /// with what the probe left. An answered probe that holds a [`brokkr_store::HeldProbe`]
    /// writes its `'answer'` row and ends its hold in one transaction
    /// (decision 0106 ruling 3, slice 0106c2); every other case, including an
    /// answered probe with no hold, closes whatever hold stands (or none)
    /// through [`brokkr_store::Store::end_probe_hold`] and writes no answer (fix round
    /// 0106c2r1, I1). A hold the store cannot end parks the probe by the
    /// store's words: its route stays held until a settlement ends it.
    pub(in crate::engine::cooldown) fn end_the_hold(
        &mut self,
        wait: &ProviderWait,
        probe: Probe,
    ) -> Probe {
        let now = self.now();
        let held = self.cooldown.hold.take();
        let answered = matches!(probe, Probe::Answered(_));
        let ended = self.store.end_probe(held, answered, now);
        park_unended(&wait.provider, &wait.route, ended).map_or(probe, Probe::Parked)
    }

    /// End the probe's own hold without writing an answer, if it still holds
    /// one, on `provider` and `route`: used by a renewal its wait parks before
    /// take (fix round 0106b1r12, S5). `Some` is the park a hold the store
    /// cannot end gives, its route held until a settlement ends it.
    pub(in crate::engine::cooldown) fn end_own_hold(
        &mut self,
        provider: &str,
        route: &str,
    ) -> Option<Park> {
        let held = self.cooldown.hold.take();
        let now = self.now();
        let ended = self.store.end_probe(held, false, now);
        park_unended(provider, route, ended)
    }

    /// End every probe hold of this run whose attempt the run's own
    /// reservation names settled, as `observed` resolves its coordination
    /// root. A store that cannot end them refuses in its own words.
    pub(in crate::engine) fn reap_probe_holds(
        &mut self,
        observed: &Observed,
    ) -> Result<(), Unreaped> {
        let settled = self.settled_attempts(observed);
        reap_settled(&self.store.probe_holds(), &self.run_id, &settled, || {
            self.now()
        })
    }

    /// The reaper a resumed engine runs at its first turn, whatever its
    /// cursor (the return of fix round 0106b1r12): a resume that parks at
    /// the cap, stops, or runs another effect never reaches the wait's
    /// own recovery, so a crashed probe its records prove, and every hold
    /// whose attempt they name settled, is settled here first. Nothing is
    /// refused here: a crashed probe not proven settled, or a store that
    /// cannot end a hold, leaves every hold standing, fail closed, and the
    /// wait parks on it in its own words when the run reaches one.
    pub(in crate::engine) fn reap_at_start(&mut self, events: &[EventEnvelope]) {
        let observed = crate::engine::broker::observed();
        let recovered = self.recovered_probe("", events, &[], &observed);
        let reaped = self.reap_probe_holds(&observed);
        drop((recovered, reaped));
    }
}

fn reap_settled(
    holds: &dyn ProbeHolds,
    run: &str,
    settled: &[String],
    now: impl FnOnce() -> OffsetDateTime,
) -> Result<(), Unreaped> {
    if settled.is_empty() {
        return Ok(());
    }
    holds
        .settle_probe_holds(run, settled, now())
        .map_err(|source| Unreaped {
            run: run.to_owned(),
            source,
        })
}

/// The park an unended probe hold gives, in the store's words.
fn park_unended(provider: &str, route: &str, ended: Result<(), StoreError>) -> Option<Park> {
    ended.err().map(|error| {
        Park::ruled(format!(
            "the cool-down probe for {provider}/{route} ended, and its route's hold could not \
             be ended: {error}"
        ))
    })
}

#[cfg(test)]
mod tests;
