//! Host-owned namespace egress, from the sealed store to attempt evidence.

use std::collections::BTreeSet;

use brokkr_core::egress::EgressEvidence;
use brokkr_core::realms::Boundary;
use brokkr_core::EventType;
use brokkr_hands::egress::{EgressProxy, EgressProxyError, ProxyConfig, ProxyListen};
use brokkr_hands::hands::store_place;
use brokkr_hands::secret::{resolve_bindings_typed, StoreError};
use brokkr_protocol::process::SpawnEnv;
use serde::Serialize;
use thiserror::Error;

use super::{Engine, EngineError, SiteSpawn};
use crate::bundle::{Bundle, SeatBody};

#[derive(Debug, Error)]
pub(crate) enum LaunchRefusal {
    #[error("hands.egress requires a sealed namespace exec launch at '{0}'")]
    UnsealedExec(String),
    #[error("hands.egress requires a Linux namespace socket mount")]
    Host,
    #[error("hands.egress credentials require a sealed secrets store")]
    MissingStore,
    #[error("the sealed hands.egress secrets store no longer resolves to its pinned place")]
    MovedStore,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Proxy(#[from] EgressProxyError),
}

pub(super) fn check_boundary(bundle: &Bundle) -> Result<(), EngineError> {
    match bundle.boundary {
        Boundary::Namespace => Ok(()),
        boundary @ (Boundary::Container
        | Boundary::Harness
        | Boundary::Open
        | Boundary::Seatbelt) => {
            if let Some((site, _)) = bundle.hands.iter().find(|(_, spec)| spec.egress.is_some()) {
                return Err(EngineError::EgressBoundary {
                    site: site.clone(),
                    boundary,
                });
            }
            Ok(())
        }
    }
}

pub(crate) fn prepare(
    bundle: &Bundle,
    site: &str,
    spawn: &SiteSpawn,
) -> Result<Option<(EgressProxy, SpawnEnv)>, LaunchRefusal> {
    let Some(spec) = bundle.hands.get(site) else {
        return Ok(None);
    };
    let Some(policy) = &spec.egress else {
        return Ok(None);
    };
    if !cfg!(target_os = "linux") {
        return Err(LaunchRefusal::Host);
    }
    let reach = spawn
        .egress_reach
        .as_deref()
        .ok_or_else(|| LaunchRefusal::UnsealedExec(site.to_string()))?;
    let names = policy
        .rules
        .iter()
        .filter_map(|rule| rule.credential.as_ref())
        .map(|binding| binding.secret_name.clone())
        .collect::<BTreeSet<_>>();
    let secrets = if names.is_empty() {
        Vec::new()
    } else {
        let store = reach.store().ok_or(LaunchRefusal::MissingStore)?;
        let stands = |path| store_place(path).is_ok_and(|place| place == store.place());
        if !stands(store.spelling()) || !stands(store.place()) {
            return Err(LaunchRefusal::MovedStore);
        }
        resolve_bindings_typed(store.place(), &names.into_iter().collect::<Vec<_>>())?
    };
    // Within a composite attempt each compiled site can run once. Give each
    // policy an equal share of the attempt's record budget.
    let mut config = ProxyConfig::default();
    config.max_decision_records /= attempt_site_count(bundle, site);
    let proxy = EgressProxy::start(policy.clone(), secrets, ProxyListen::Unix, config)?;
    let (key, handoff) = proxy.seat_config().namespace_handoff(spec)?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let env = SpawnEnv::ExactlyOs([("PATH".into(), path), (key.into(), handoff.into())].into());
    Ok(Some((proxy, env)))
}

fn attempt_site_count(bundle: &Bundle, site: &str) -> usize {
    let scope = attempt_scope(bundle, site);
    bundle
        .hands
        .iter()
        .filter(|(label, spec)| spec.egress.is_some() && attempt_scope(bundle, label) == scope)
        .count()
}

fn attempt_scope<'a>(bundle: &Bundle, site: &'a str) -> &'a str {
    let Some((seat, inner)) = site.split_once(':') else {
        return site;
    };
    if matches!(
        bundle.seats.get(seat).map(|seat| &seat.body),
        Some(SeatBody::Select { .. })
    ) {
        return inner
            .split_once(':')
            .map_or(site, |(case, _)| &site[..seat.len() + 1 + case.len()]);
    }
    seat
}

#[derive(Serialize)]
struct Payload<'a> {
    effect_id: &'a str,
    attempt_id: &'a str,
    site: &'a str,
    checkpoint: Checkpoint<'a>,
    egress: EgressEvidence,
}

#[derive(Serialize)]
struct Checkpoint<'a> {
    step: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    member: Option<&'a str>,
}

impl Engine {
    pub(super) fn record_egress(
        &mut self,
        [effect_id, attempt_id, site]: [&str; 3],
        member: Option<&str>,
        egress: Option<EgressEvidence>,
    ) -> Result<(), EngineError> {
        if let Some(egress) = egress {
            let payload = super::payloads::into_value(&Payload {
                effect_id,
                attempt_id,
                site,
                checkpoint: Checkpoint {
                    step: "egress-proxy",
                    member,
                },
                egress,
            });
            self.append(
                EventType::EffectCheckpointed,
                payload,
                Some(attempt_id.to_string()),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests;
