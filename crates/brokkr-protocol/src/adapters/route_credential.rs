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
use crate::native_controls::SealedBoundary;
use crate::secret::{self, BoundSecret};

/// What is known about whether a launch carries Brokkr's engine-sealed hands
/// and under which boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchHands {
    /// Engine-sealed hands state and the boundary the site stands under.
    Sealed {
        has_hands: bool,
        boundary: Option<SealedBoundary>,
    },
    /// Not proven engine-sealed (for example, a hand-invoked driver without
    /// sealed inputs, unreadable sealed inputs, or a host boundary that cannot
    /// be proven ahead of time).
    Unsealed,
}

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
/// the driver at spawn and `brokkr doctor` from the compiled bundle and
/// resolved boundary (decision 0071 ruling 7).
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
/// `hands` carries Brokkr's sealed hands under a boundary that boxes
/// (`SealedBoundary::boxes`).
///
/// Called by both the driver at spawn (reading `mcp::Edge::sealed`) and
/// `brokkr doctor` (reading the site's compiled hands state and the boundary
/// resolved for this host).
pub fn route_credential_delivery(
    kind: Option<AdapterKind>,
    hands: LaunchHands,
) -> RouteCredentialDelivery {
    if kind != Some(AdapterKind::Dsh) {
        return RouteCredentialDelivery::NotDsh;
    }
    match hands {
        LaunchHands::Unsealed => {
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch)
        }
        LaunchHands::Sealed {
            has_hands: false, ..
        } => RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::NoHands),
        LaunchHands::Sealed {
            has_hands: true,
            boundary: None,
        } => RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch),
        LaunchHands::Sealed {
            has_hands: true,
            boundary: Some(boundary),
        } if !boundary.boxes() => RouteCredentialDelivery::DeclaredNotDelivered(
            NotDeliveredReason::UnboxedBoundary(boundary),
        ),
        LaunchHands::Sealed {
            has_hands: true,
            boundary: Some(_),
        } => RouteCredentialDelivery::Delivered,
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
/// on any non-string or invalid secret name.
fn parse_route_credential(input: &Value) -> Result<Option<&str>, RouteCredentialRefusal> {
    let Some(raw) = input.get(ROUTE_CREDENTIAL) else {
        return Ok(None);
    };
    let name = raw.as_str().ok_or(RouteCredentialRefusal::NotString)?;
    if !secret::valid_name(name) {
        return Err(RouteCredentialRefusal::InvalidName);
    }
    Ok(Some(name))
}

/// R4: the launch's route-credential delivery decision from the driver input,
/// reading the same sealed serving edge (`mcp::Edge::sealed`) that
/// `mcp::dsh_hands` reads and delegating to [`route_credential_delivery`]
/// (decision 0071 rulings 5 and 7).
fn launch_delivery(kind: AdapterKind, input: &Value) -> RouteCredentialDelivery {
    let edge = mcp::Edge::new(input);
    let hands = match edge.sealed() {
        Some(Ok(sealed)) => LaunchHands::Sealed {
            has_hands: sealed.spec.is_some(),
            boundary: sealed.dialect.stands,
        },
        Some(Err(_)) | None => LaunchHands::Unsealed,
    };
    route_credential_delivery(Some(kind), hands)
}

#[cfg(test)]
mod tests;
