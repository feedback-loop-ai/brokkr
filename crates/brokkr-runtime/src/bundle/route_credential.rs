//! Inline site route-credential recording (decision 0012 proposed 2026-11-30
//! addendum, #1461 item 5, R1–R2). Kept in its own private submodule beside
//! `bundle.rs` (which is at its frozen line ceiling).

use std::collections::BTreeMap;

use crate::agents::{route_credential, Adapters};

use super::{
    built_in_model_driver, inline_route_pin, model_policy, site_facts, ModelPin, Seat, SiteFacts,
};

/// Record the adapter-declared route credential on `SiteFacts` for every
/// inline built-in model driver site whose served route has a `credentials`
/// row (R1, R2). Agent-backed candidates carry theirs on `Candidate`.
pub(super) fn record_inline(
    seats: &BTreeMap<String, Seat>,
    adapters: Option<&Adapters>,
    sites: &mut BTreeMap<String, SiteFacts>,
) {
    let Some(adapters) = adapters else {
        return;
    };
    for (phase, seat) in seats {
        for (what, argv) in model_policy::written_sites(phase, &seat.body) {
            if let Some(cred) = inline_credential(argv, adapters) {
                site_facts(sites, &what).inline_route_credential = Some(cred);
            }
        }
    }
}

/// The route credential declared for an inline `argv`, if it invokes a
/// built-in model driver with a concrete model pin whose adapter declares a
/// `credentials` row for its served route.
fn inline_credential(
    argv: &[String],
    adapters: &Adapters,
) -> Option<route_credential::RouteCredential> {
    let kind = built_in_model_driver(argv)?;
    let adapter = adapters.adapter(kind)?;
    let ModelPin::Concrete(model) = inline_route_pin(argv, Some(adapter)) else {
        return None;
    };
    route_credential::for_adapter(adapter, &model)
}

#[cfg(test)]
mod tests;
