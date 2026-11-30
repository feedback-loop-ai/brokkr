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
use crate::secret::{self, BoundSecret};

/// The driver-input key carrying a candidate's adapter-declared route
/// credential variable name (R2).
const ROUTE_CREDENTIAL: &str = "route_credential";

/// Why a malformed `route_credential` input failed closed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
enum RouteCredentialRefusal {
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

/// Resolve this attempt's secret bindings: first the seat's own declared
/// `secrets` (refusing on any missing name, as before), then — ONLY for a dsh
/// hands launch (R4) — the candidate's `route_credential` from `secrets_file`
/// (optional when the store or variable is absent per R5; deduplicated when
/// already bound by seat `secrets` per R3).
pub(super) fn resolve_attempt_bindings(
    kind: AdapterKind,
    input: &Value,
) -> Result<Vec<BoundSecret>, String> {
    let mut bindings = resolve_seat_secrets(input)?;
    let Some(name) = parse_route_credential(input).map_err(|error| error.to_string())? else {
        return Ok(bindings);
    };
    if kind != AdapterKind::Dsh || !is_dsh_hands_launch(input) {
        return Ok(bindings);
    }
    if bindings.iter().any(|bound| bound.name() == name) {
        return Ok(bindings);
    }
    let store = input
        .get("secrets_file")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| RouteCredentialRefusal::MissingStore.to_string())?;
    if let Some(bound) = secret::resolve_optional_binding(Path::new(store), name)? {
        bindings.push(bound);
    }
    Ok(bindings)
}

/// Resolve the seat's own `secrets` array from `secrets_file` (unchanged
/// decision 0012 behaviour: missing value or unreadable store refuses).
fn resolve_seat_secrets(input: &Value) -> Result<Vec<BoundSecret>, String> {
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
    secret::resolve_bindings(Path::new(store), &declared)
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

/// R4: whether this dsh input carries Brokkr's sealed boxed hands (decision
/// 0098), decided through the single `mcp::dsh_hands` seam that
/// `dsh_hands::sandbox` uses (decision 0071 ruling 5).
fn is_dsh_hands_launch(input: &Value) -> bool {
    let workdir = input.get("workdir").and_then(Value::as_str).unwrap_or("");
    matches!(mcp::dsh_hands(input, workdir), Ok(Some(_)))
}

#[cfg(test)]
mod tests;
