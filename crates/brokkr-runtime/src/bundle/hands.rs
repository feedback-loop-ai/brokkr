//! Compile a site’s hands and pin its optional egress policy (decisions 0043 and 0146).

use std::collections::BTreeMap;

use brokkr_protocol::hands_data::{HandsSpec, SpecRefusal};
use serde_json::Value;

use super::{site_facts, CompileError, HandsState, SiteFacts};

fn spec_error(site: &str, source: SpecRefusal) -> CompileError {
    match source {
        SpecRefusal::EgressWithNetwork
        | SpecRefusal::EgressShape
        | SpecRefusal::EgressPolicy { .. } => CompileError::Egress {
            site: site.to_string(),
            source,
        },
        other @ (SpecRefusal::UnknownKind { .. }
        | SpecRefusal::NotKindOrObject { .. }
        | SpecRefusal::Boundary
        | SpecRefusal::UnknownKey { .. }
        | SpecRefusal::Kind
        | SpecRefusal::MaxCpus { .. }
        | SpecRefusal::Network { .. }
        | SpecRefusal::BindsNotArray
        | SpecRefusal::Bind(_)) => {
            CompileError::Invalid(format!("seat '{site}' hands: {other} (decision 0043)"))
        }
    }
}

pub(super) fn pin_manifest(
    hands: &BTreeMap<String, HandsSpec>,
    manifest: &mut Value,
) -> Result<(), CompileError> {
    let mut pins = BTreeMap::new();
    for (site, spec) in hands {
        if let Some(policy) = &spec.egress {
            let digest = policy
                .canonical_digest()
                .map_err(|error| CompileError::Egress {
                    site: site.clone(),
                    source: SpecRefusal::EgressPolicy {
                        reason: error.to_string(),
                    },
                })?;
            pins.insert(site, digest);
        }
    }
    if !pins.is_empty() {
        manifest[brokkr_core::egress::MANIFEST_FIELD] =
            serde_json::to_value(pins).expect("egress pins serialize");
    }
    Ok(())
}

/// Decision 0043: record one site's hands — the agent's when the site
/// names an agent, the site's own `hands` value when it is inline. A
/// site with hands and secret bindings is refused under every boundary: the
/// `namespace` box clears the environment, and a binding that cannot reach
/// its seat is a binding silently dropped.
pub(super) fn record_hands(
    what: &str,
    raw: &Value,
    from_agent: Option<HandsSpec>,
    secrets: &[String],
    sites: &mut BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    let spec = match (from_agent, raw.get("hands")) {
        (Some(spec), _) => Some(spec),
        (None, Some(declared)) => {
            Some(HandsSpec::parse(declared).map_err(|problem| spec_error(what, problem))?)
        }
        (None, None) => None,
    };
    let state = match spec {
        Some(spec) => {
            if !secrets.is_empty() {
                return Err(CompileError::Invalid(format!(
                    "seat '{what}' declares hands and secret bindings {secrets:?}; under \
                     every boundary a seat with hands receives no binding, as the \
                     `namespace` box clears the environment (decision 0043)"
                )));
            }
            if let Some(policy) = &spec.egress {
                brokkr_hands::egress::validate_credential_bindings(policy).map_err(|source| {
                    CompileError::EgressCredential {
                        site: what.into(),
                        source,
                    }
                })?;
            }
            HandsState::Hands(spec)
        }
        // The declaration was read successfully and establishes no
        // hands: an affirmative fact, distinct from an unregistered or
        // unresolved site (design D10 F1).
        None => HandsState::NoHands,
    };
    site_facts(sites, what).hands = state;
    Ok(())
}
