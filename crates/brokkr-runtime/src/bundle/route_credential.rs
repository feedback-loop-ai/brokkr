//! Inline site route-credential recording (decision 0012 proposed 2026-11-30
//! addendum, #1461 item 5, R1–R2). Kept in its own private submodule beside
//! `bundle.rs` (which is at its frozen line ceiling).

use std::collections::BTreeMap;

use brokkr_core::realms::Boundary;
use brokkr_protocol::adapters::{
    route_credential_delivery, AdapterKind, LaunchHands, RouteCredentialDelivery,
};
use brokkr_protocol::native_controls::SealedBoundary;

use crate::agents::{route_credential, Adapters};
use crate::engine::{built_boundary, BuiltBoundary};

use super::{
    built_in_model_driver, inline_route_pin, model_policy, site_facts, Bundle, HandsState,
    ModelPin, Seat, SiteFacts,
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

/// One site candidate's route-credential posture in a compiled bundle, for
/// `brokkr doctor` (decision 0040 ruling 4 proposed 2026-11-30 addendum,
/// #1461 item 5, R7). Names only — never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteCredentialSite {
    pub site: String,
    pub candidate: Option<String>,
    pub route: String,
    pub variable: String,
    pub delivery: RouteCredentialDelivery,
}

/// Convert a site's compiled hands state and resolved host boundary into the
/// shared [`LaunchHands`] input for [`route_credential_delivery`]. An unknown
/// boundary (`None`) or an unbuilt boundary (`seatbelt`/`container`) cannot
/// prove a sealed boxed launch and yields [`LaunchHands::Unsealed`].
fn site_launch_hands(has_hands: bool, boundary: Option<Boundary>) -> LaunchHands {
    if !has_hands {
        return LaunchHands::Sealed {
            has_hands: false,
            boundary: None,
        };
    }
    let sealed = boundary.and_then(|boundary| match built_boundary(boundary) {
        Ok(BuiltBoundary::Namespace) => Some(SealedBoundary::Namespace),
        Ok(BuiltBoundary::Harness) => Some(SealedBoundary::Harness),
        Ok(BuiltBoundary::Open) => Some(SealedBoundary::Open),
        Err(_) => None,
    });
    match sealed {
        Some(boundary) => LaunchHands::Sealed {
            has_hands: true,
            boundary: Some(boundary),
        },
        None => LaunchHands::Unsealed,
    }
}

impl Bundle {
    /// Every compiled site candidate carrying an adapter-declared route
    /// credential, with its delivery answer under `boundary` (`None` when the
    /// boundary cannot be known ahead of time), in deterministic site and
    /// candidate order, for `brokkr doctor` (decision 0040 ruling 4 proposed
    /// addendum, #1461 item 5, R7).
    pub fn route_credential_sites(&self, boundary: Option<Boundary>) -> Vec<RouteCredentialSite> {
        let mut out = Vec::new();
        for (site, facts) in &self.sites {
            let hands = site_launch_hands(matches!(facts.hands, HandsState::Hands(_)), boundary);
            for candidate in &facts.chain {
                if let Some(cred) = &candidate.route_credential {
                    let kind = cred.dsh.then_some(AdapterKind::Dsh);
                    out.push(RouteCredentialSite {
                        site: site.clone(),
                        candidate: Some(format!("{} ({})", candidate.agent, candidate.model)),
                        route: cred.route.clone(),
                        variable: cred.variable.clone(),
                        delivery: route_credential_delivery(kind, hands),
                    });
                }
            }
            if let Some(cred) = &facts.inline_route_credential {
                let kind = cred.dsh.then_some(AdapterKind::Dsh);
                out.push(RouteCredentialSite {
                    site: site.clone(),
                    candidate: None,
                    route: cred.route.clone(),
                    variable: cred.variable.clone(),
                    delivery: route_credential_delivery(kind, hands),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
