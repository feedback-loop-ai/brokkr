//! Driver-side attempt secret resolution, including optional route-credential
//! delivery for dsh hands launches (decision 0012 proposed 2026-11-30
//! addendum, #1461 item 5, R3–R5).
//!
//! Lives in its own private submodule beside `adapters.rs` so `run_seat_with`
//! shrinks rather than grows past its complexity baseline (decision 0071
//! ruling 4). The dsh-hands-only delivery rule (R4) it reads has its one home
//! below the drivers, in `adapter_data` (decision 0132 ruling 8).

use std::path::Path;

use serde_json::Value;
use thiserror::Error;

use super::{mcp, AdapterKind};
use crate::adapter_data::{route_credential_delivery, RouteCredentialDelivery, ROUTE_CREDENTIAL};
use crate::secret::{self, BoundSecret};

/// Why a malformed `route_credential` input failed closed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(super) enum RouteCredentialRefusal {
    #[error(
        "malformed seat input: '{ROUTE_CREDENTIAL}' must be a string naming one secret variable"
    )]
    NotString,
    #[error(
        "malformed seat input: '{ROUTE_CREDENTIAL}' is not a valid secret name (must match \
         [A-Z][A-Z0-9_]*)"
    )]
    InvalidName,
    #[error(
        "malformed seat input: '{ROUTE_CREDENTIAL}' names '{0}', a reserved variable no secret \
         may be bound to"
    )]
    Reserved(String),
    #[error(
        "malformed seat input: '{ROUTE_CREDENTIAL}' requires a non-empty 'secrets_file' store path"
    )]
    MissingStore,
}

/// Why resolving an attempt's secret bindings failed closed (decision 0071
/// ruling 8): either malformed `route_credential` input or a secrets-store
/// refusal, converted to operator words only at the driver edge.
#[derive(Debug, Error)]
pub(super) enum AttemptBindingRefusal {
    #[error(transparent)]
    RouteCredential(#[from] RouteCredentialRefusal),
    #[error(transparent)]
    Store(#[from] secret::StoreError),
}

/// Resolve this attempt's secret bindings: first the seat's own declared
/// `secrets` (refusing on any missing name, as before), then — ONLY for a dsh
/// hands launch (R4) — the candidate's `route_credential` from `secrets_file`
/// (optional when the store or variable is absent per R5; deduplicated when
/// already bound by seat `secrets` per R3).
pub(super) fn resolve_attempt_bindings(
    kind: AdapterKind,
    input: &Value,
) -> Result<Vec<BoundSecret>, AttemptBindingRefusal> {
    let mut bindings = resolve_seat_secrets(input)?;
    let Some(name) = parse_route_credential(input)? else {
        return Ok(bindings);
    };
    if launch_delivery(kind, input) != RouteCredentialDelivery::Delivered {
        return Ok(bindings);
    }
    if bindings.iter().any(|bound| bound.name() == name) {
        return Ok(bindings);
    }
    let store = input
        .get("secrets_file")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .ok_or(RouteCredentialRefusal::MissingStore)?;
    if let Some(bound) = secret::resolve_optional_binding(Path::new(store), name)? {
        bindings.push(bound);
    }
    Ok(bindings)
}

/// Resolve the seat's own `secrets` array from `secrets_file` (unchanged
/// decision 0012 behaviour: missing value or unreadable store refuses).
fn resolve_seat_secrets(input: &Value) -> Result<Vec<BoundSecret>, secret::StoreError> {
    let declared: Vec<String> = input
        .get("secrets")
        .and_then(Value::as_array)
        .map(|array| {
            array
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if declared.is_empty() {
        return Ok(Vec::new());
    }
    let store = input
        .get("secrets_file")
        .and_then(Value::as_str)
        .unwrap_or("");
    secret::resolve_bindings_typed(Path::new(store), &declared)
}

/// Decode and validate the optional `route_credential` input key; fails closed
/// on any non-string and on every name [`secret::validate_name`], the one rule
/// a bound name obeys, refuses (#1461).
fn parse_route_credential(input: &Value) -> Result<Option<&str>, RouteCredentialRefusal> {
    let Some(raw) = input.get(ROUTE_CREDENTIAL) else {
        return Ok(None);
    };
    let name = raw.as_str().ok_or(RouteCredentialRefusal::NotString)?;
    secret::validate_name(name).map_err(|_| refused_name(name))?;
    Ok(Some(name))
}

/// Which cause a name the rule refuses has: it is not a name at all, or it is
/// one that is reserved.
fn refused_name(name: &str) -> RouteCredentialRefusal {
    if secret::valid_name(name) {
        RouteCredentialRefusal::Reserved(name.to_string())
    } else {
        RouteCredentialRefusal::InvalidName
    }
}

/// R4: the launch's route-credential delivery decision from the driver input,
/// reading the same sealed serving edge (`mcp::Edge::sealed`) that
/// `mcp::dsh_hands` reads and delegating to [`route_credential_delivery`],
/// which asks `mcp::sealed_servers` of it (decision 0071 rulings 5 and 7).
fn launch_delivery(kind: AdapterKind, input: &Value) -> RouteCredentialDelivery {
    let edge = mcp::Edge::new(input);
    let sealed = edge.sealed().and_then(|sealed| sealed.as_ref().ok());
    route_credential_delivery(Some(kind), sealed)
}

#[cfg(test)]
mod tests;
