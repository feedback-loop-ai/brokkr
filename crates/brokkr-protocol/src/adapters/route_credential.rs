//! Driver-side attempt secret resolution, including optional route-credential
//! delivery for dsh hands launches (decision 0012 proposed 2026-11-30
//! addendum, #1461 item 5, R3–R5).
//!
//! Lives in its own private submodule beside `adapters.rs` so `run_seat_with`
//! shrinks rather than grows past its complexity baseline (decision 0071
//! ruling 4) and the dsh-hands-only delivery rule (R4) has one home.

use std::path::Path;

use serde_json::Value;
use thiserror::Error;

use super::{mcp, AdapterKind};
use crate::native_controls::{SealedBoundary, SealedServers, SealedServing};
use crate::secret::{self, BoundSecret};

/// Why a `dsh` candidate's launch does not receive its adapter-declared route
/// credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotDeliveredReason {
    /// The site has no Brokkr hands (dsh's own tools are live).
    NoHands,
    /// The site declares hands, but its boundary builds no Brokkr box
    /// (`harness` or `open`), so the engine seals no boxed hands into the
    /// launch.
    UnboxedBoundary(SealedBoundary),
    /// The launch is not proven to carry engine-sealed boxed hands (for
    /// example, unsealed driver inputs or a boundary not built or proven on
    /// this host).
    UnsealedLaunch,
}

/// Whether a candidate's launch receives its adapter-declared route credential
/// from the run's kept store (decision 0012 proposed 2026-11-30 addendum,
/// decision 0040 ruling 4 proposed addendum, #1461 item 5).
///
/// Decided by one shared rule ([`route_credential_delivery`]), called by both
/// the driver at spawn and `brokkr doctor` from the compiled bundle and its
/// boundary (decision 0071 ruling 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteCredentialDelivery {
    /// A `dsh` launch carrying Brokkr's sealed boxed hands: the driver
    /// resolves and injects the credential into the harness environment.
    Delivered,
    /// The candidate's harness is not `dsh` (only `dsh` hands launches
    /// participate in route-credential delivery).
    NotDsh,
    /// The adapter declares a credential for this `dsh` route, but this launch
    /// will not receive it (or delivery is not proven).
    DeclaredNotDelivered(NotDeliveredReason),
}

/// The one rule deciding whether a launch receives its adapter-declared route
/// credential: `Delivered` if and only if `kind == Some(AdapterKind::Dsh)` and
/// `sealed`, the serving inputs the engine seals beside the launch, declare
/// the server set of the box's hands. That answer is `mcp::sealed_servers`,
/// the one the engine's seal and `mcp::dsh_hands` read. `None` is a launch not
/// proven engine-sealed: a driver run by hand, sealed inputs that cannot be
/// read, or a site under a boundary no engine builds.
///
/// Called by both the driver at spawn (reading `mcp::Edge::sealed`) and
/// `brokkr doctor` (from the compiled site's hands and the bundle's boundary).
pub fn route_credential_delivery(
    kind: Option<AdapterKind>,
    sealed: Option<&SealedServing>,
) -> RouteCredentialDelivery {
    if kind != Some(AdapterKind::Dsh) {
        return RouteCredentialDelivery::NotDsh;
    }
    let Some(sealed) = sealed else {
        return RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch);
    };
    if mcp::sealed_servers(sealed) == SealedServers::Hands {
        return RouteCredentialDelivery::Delivered;
    }
    RouteCredentialDelivery::DeclaredNotDelivered(withheld(sealed))
}

/// Why inputs that declare no server set of the box's hands deliver nothing,
/// in the words an operator acts on. Hands under a boundary that boxes never
/// reach here, since `mcp::sealed_servers` declares them, so a boundary
/// named here builds no box
/// (`driver_delivery_follows_the_sealed_servers_over_every_input`).
fn withheld(sealed: &SealedServing) -> NotDeliveredReason {
    match (&sealed.spec, sealed.dialect.stands) {
        (None, _) => NotDeliveredReason::NoHands,
        (Some(_), Some(boundary)) => NotDeliveredReason::UnboxedBoundary(boundary),
        (Some(_), None) => NotDeliveredReason::UnsealedLaunch,
    }
}

/// The driver-input key carrying a candidate's adapter-declared route
/// credential variable name (R2).
pub const ROUTE_CREDENTIAL: &str = "route_credential";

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
