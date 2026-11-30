//! Provider cool-down lift consumption and per-site current-round derivation
//! (decision 0106 ruling 3, slice 0106c3a).

use brokkr_core::{EventEnvelope, ProviderWait};
use brokkr_store::Store;

use super::{episode_by_site, CooldownError};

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
    Ok(episode
        .rounds
        .get(&wait.site)
        .copied()
        .unwrap_or(0)
        .max(wait.rounds))
}
