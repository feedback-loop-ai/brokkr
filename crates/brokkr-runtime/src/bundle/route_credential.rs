//! Inline site route-credential recording (decision 0012's 2026-11-30
//! addendum, #1461 item 5, R1–R2). Kept in its own private submodule beside
//! `bundle.rs` (which is at its frozen line ceiling).

use std::collections::BTreeMap;

use brokkr_core::realms::Boundary;
use brokkr_protocol::adapter_data::{route_credential_delivery, RouteCredentialDelivery};
use brokkr_protocol::native_controls::{SealedBoundary, SealedDialect, SealedServing};

use crate::agents::{route_credential, Adapters};
use crate::engine::built_boundary;

use super::{
    built_in_model_driver, inline_adapter, inline_route_pin, model_policy, site_facts, Bundle,
    CompileError, HandsState, ModelPin, Seat, SiteFacts,
};

/// Record the adapter-declared route credential on `SiteFacts` for every
/// inline built-in model driver site whose served route has a `credentials`
/// row (R1, R2). Agent-backed candidates carry theirs on `Candidate`.
pub(super) fn record_inline(
    seats: &BTreeMap<String, Seat>,
    adapters: Option<&Adapters>,
    sites: &mut BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    let Some(adapters) = adapters else {
        return Ok(());
    };
    for (phase, seat) in seats {
        for (what, argv) in model_policy::written_sites(phase, &seat.body) {
            if let Some(cred) = inline_credential(&what, argv, adapters)? {
                site_facts(sites, &what).inline_route_credential = Some(cred);
            }
        }
    }
    Ok(())
}

/// The route credential declared for an inline `argv`, if it invokes a
/// built-in model driver with a concrete model pin whose adapter declares a
/// `credentials` row for its served route.
fn inline_credential(
    what: &str,
    argv: &[String],
    adapters: &Adapters,
) -> Result<Option<route_credential::RouteCredential>, CompileError> {
    let Some(kind) = built_in_model_driver(argv) else {
        return Ok(None);
    };
    let Some(adapter) = inline_adapter(what, kind, adapters)? else {
        return Ok(None);
    };
    let ModelPin::Concrete(model) = inline_route_pin(argv, Some(adapter)) else {
        return Ok(None);
    };
    Ok(route_credential::for_adapter(adapter, &model))
}

/// One site candidate's route-credential posture in a compiled bundle, for
/// `brokkr doctor` (decision 0040 ruling 4's 2026-11-30 addendum,
/// #1461 item 5, R7). Names only — never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteCredentialSite {
    pub site: String,
    pub candidate: Option<String>,
    pub route: String,
    pub variable: String,
    pub delivery: RouteCredentialDelivery,
}

/// What [`route_credential_delivery`] reads of the serving inputs the engine
/// seals a site's launch with: the site's hands and, for a site with hands,
/// the boundary it stands under. `None` where hands stand under a boundary no
/// engine builds (`seatbelt`/`container`), so no sealed launch is proven.
fn site_serving(hands: &HandsState, boundary: Boundary) -> Option<SealedServing> {
    let spec = match hands {
        HandsState::Hands(spec) => {
            built_boundary(boundary).ok()?;
            Some(spec.clone())
        }
        HandsState::Unknown | HandsState::NoHands => None,
    };
    let stands = spec
        .as_ref()
        .and_then(|_| SealedBoundary::named(boundary.word()));
    Some(SealedServing {
        dialect: SealedDialect {
            stands,
            ..SealedDialect::default()
        },
        spec,
        ..SealedServing::default()
    })
}

impl Bundle {
    /// Every compiled site candidate carrying an adapter-declared route
    /// credential, with its delivery answer under the boundary this bundle was
    /// compiled under, the one the engine seals each launch from, in
    /// deterministic site and candidate order, for `brokkr doctor` (decision
    /// 0040 ruling 4's addendum, #1461 item 5, R7).
    pub fn route_credential_sites(&self) -> Vec<RouteCredentialSite> {
        let mut out = Vec::new();
        for (site, facts) in &self.sites {
            let serving = site_serving(&facts.hands, self.boundary);
            for candidate in &facts.chain {
                if let Some(cred) = &candidate.route_credential {
                    out.push(RouteCredentialSite {
                        site: site.clone(),
                        candidate: Some(format!("{} ({})", candidate.agent, candidate.model)),
                        route: cred.route.clone(),
                        variable: cred.variable.clone(),
                        delivery: route_credential_delivery(cred.kind, serving.as_ref()),
                    });
                }
            }
            if let Some(cred) = &facts.inline_route_credential {
                out.push(RouteCredentialSite {
                    site: site.clone(),
                    candidate: None,
                    route: cred.route.clone(),
                    variable: cred.variable.clone(),
                    delivery: route_credential_delivery(cred.kind, serving.as_ref()),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
