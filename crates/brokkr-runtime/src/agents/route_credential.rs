//! A candidate's or inline site's declared route credential (decision 0012
//! proposed 2026-11-30 addendum, #1461 item 5, R1): resolved strictly through
//! `served_route` (never `resolve_route`), reading only the adapter's
//! `credentials` map with no default-key fallback. Names only — never a value.

use brokkr_protocol::adapters::AdapterKind;

use super::Adapter;

/// The served route, environment variable name, and typed harness kind
/// declared by an adapter's `credentials` map for one candidate or inline site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouteCredential {
    pub(crate) route: String,
    pub(crate) variable: String,
    pub(crate) kind: Option<AdapterKind>,
}

/// The route credential declared by `adapter`'s `credentials` map for
/// `concrete_model`'s served route, or `None` when the adapter declares no
/// row for that route (R1: no default-key fallback).
pub(crate) fn for_adapter(adapter: &Adapter, concrete_model: &str) -> Option<RouteCredential> {
    let harness = crate::capabilities::harness_of(&adapter.driver);
    let route = crate::capabilities::manifest::served_route(harness, concrete_model)?;
    let variable = adapter.credentials.get(route)?;
    Some(RouteCredential {
        route: route.to_string(),
        variable: variable.clone(),
        kind: AdapterKind::parse(harness),
    })
}

#[cfg(test)]
impl super::Candidate {
    /// Minimal `Candidate` stub for unit tests (shared so test modules do not
    /// duplicate the full struct literal).
    pub(crate) fn test_stub(
        agent: &str,
        provider: &str,
        model: &str,
        effort: Option<&str>,
        argv: Vec<String>,
    ) -> Self {
        Self {
            agent: agent.into(),
            model: model.into(),
            effort: effort.map(str::to_string),
            provider: provider.into(),
            argv,
            hands_fragment: Vec::new(),
            harness: super::HarnessHands::default(),
            resume: Default::default(),
            lowering: super::Lowering::Unavailable,
            hands_notice: None,
            route_overlay: None,
            route_credential: None,
        }
    }
}
