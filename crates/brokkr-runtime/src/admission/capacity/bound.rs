//! Lane-to-ceiling binding for admission capacity checks, split from
//! `capacity.rs` to stay within the 800-line file ceiling (decision 0071
//! ruling 4).

use std::collections::BTreeSet;

use super::{Capacity, HostConfig, Lane, Provider, Route, RouteClass, Running};

/// An entry's lane bound to the ceilings the configuration declares for
/// it.
pub(super) struct Bound<'a> {
    lane: &'a Lane,
    provider: &'a Provider,
    route: Option<(&'a String, &'a Route)>,
}

/// Each of the entry's lanes bound to its declarations, or the first a
/// provider or route of which the configuration does not declare.
pub(super) fn bind<'a>(
    config: &'a HostConfig,
    lanes: &'a BTreeSet<Lane>,
) -> Result<Vec<Bound<'a>>, Capacity> {
    lanes
        .iter()
        .map(|lane| {
            let provider = (config.providers.get(&lane.provider))
                .ok_or_else(|| Capacity::ProviderUndeclared(lane.provider.clone()))?;
            let route = (lane.route.as_ref())
                .map(|route| {
                    let declared = provider.routes.get_key_value(route);
                    declared.ok_or_else(|| Capacity::RouteUndeclared {
                        provider: lane.provider.clone(),
                        route: route.clone(),
                    })
                })
                .transpose()?;
            Ok(Bound {
                lane,
                provider,
                route,
            })
        })
        .collect()
}

impl Bound<'_> {
    pub(super) fn class(&self) -> RouteClass {
        self.route
            .map_or(RouteClass::Cloud, |(_, route)| route.class)
    }

    /// The lane's provider, where `provider` asks it, and its route, each
    /// below its ceiling.
    pub(super) fn below(&self, running: &Running, provider: bool) -> Result<(), Capacity> {
        let name = &self.lane.provider;
        let count = running.providers.get(name).copied().unwrap_or_default();
        let ceiling = self.provider.ceiling.get();
        if provider && count >= ceiling as usize {
            return Err(Capacity::ProviderFull {
                provider: name.clone(),
                running: count,
                ceiling,
            });
        }
        let Some((route, declared)) = self.route else {
            return Ok(());
        };
        let key = (name.clone(), route.clone());
        let count = running.routes.get(&key).copied().unwrap_or_default();
        let ceiling = declared.ceiling.get();
        match count >= ceiling as usize {
            true => Err(Capacity::RouteFull {
                provider: name.clone(),
                route: route.clone(),
                class: declared.class,
                running: count,
                ceiling,
            }),
            false => Ok(()),
        }
    }
}
