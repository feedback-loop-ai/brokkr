//! Compile-time parsing, validation, and manifest pinning for opt-in
//! digest-bound operator approval gates (proposed decision 0147, #1608).
//!
//! When `approvals` is absent from `bundle.json`, nothing is pinned in the
//! manifest so non-adopting bundles keep their digest byte for byte.

use std::collections::BTreeMap;

use brokkr_core::approval::{check_nonblank, ApprovalGateRule, MAX_PHASE_BYTES};
use brokkr_core::canonical::sha256_hex;
use brokkr_core::policy::Machine;
use serde_json::{json, Value};
use thiserror::Error;

use super::CompileError;

/// Typed compile-time refusal for an invalid `approvals` declaration.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApprovalCompileError {
    #[error("'approvals' must be a non-empty JSON object mapping phase names to gate rules")]
    NotNonEmptyObject,
    #[error("approvals gate names unknown phase '{phase}'")]
    UnknownPhase { phase: String },
    #[error("approvals gate cannot target terminal phase '{phase}'")]
    TerminalPhase { phase: String },
    #[error("approvals gate for phase '{phase}' is invalid: {detail}")]
    InvalidRule { phase: String, detail: String },
    #[error("approvals gate phase name '{phase}' exceeds the {max_bytes}-byte limit")]
    PhaseNameTooLong { phase: String, max_bytes: usize },
}

/// Apply the same phase-name rules at compile time as at approval consumption.
pub(super) fn check_phase_name(phase: &str) -> Result<(), CompileError> {
    check_nonblank("phase", phase, MAX_PHASE_BYTES).map_err(|error| {
        let phase = phase.to_string();
        let refusal = if phase.len() > MAX_PHASE_BYTES {
            ApprovalCompileError::PhaseNameTooLong {
                phase,
                max_bytes: MAX_PHASE_BYTES,
            }
        } else {
            ApprovalCompileError::InvalidRule {
                phase,
                detail: error.to_string(),
            }
        };
        refusal.into()
    })
}

/// Parse and validate the optional top-level `approvals` map from a resolved
/// bundle document against `machine`.
pub(super) fn parse_gates(
    config: &Value,
    machine: &Machine,
) -> Result<BTreeMap<String, ApprovalGateRule>, CompileError> {
    let Some(raw) = config.get("approvals") else {
        return Ok(BTreeMap::new());
    };
    let Some(map) = raw.as_object() else {
        return Err(ApprovalCompileError::NotNonEmptyObject.into());
    };
    if map.is_empty() {
        return Err(ApprovalCompileError::NotNonEmptyObject.into());
    }
    let mut gates = BTreeMap::new();
    for (phase, value) in map {
        if !machine.phases.iter().any(|known| known == phase) {
            return Err(ApprovalCompileError::UnknownPhase {
                phase: phase.clone(),
            }
            .into());
        }
        if machine.terminal.iter().any(|term| term == phase) {
            return Err(ApprovalCompileError::TerminalPhase {
                phase: phase.clone(),
            }
            .into());
        }
        check_phase_name(phase)?;
        let rule: ApprovalGateRule = serde_json::from_value(value.clone()).map_err(|err| {
            ApprovalCompileError::InvalidRule {
                phase: phase.clone(),
                detail: err.to_string(),
            }
        })?;
        rule.validate()
            .map_err(|err| ApprovalCompileError::InvalidRule {
                phase: phase.clone(),
                detail: err.to_string(),
            })?;
        gates.insert(phase.clone(), rule);
    }
    Ok(gates)
}

/// Pin `manifest["approvals"]` when a bundle opts into approval gates.
/// Non-adopting bundles (`gates.is_empty()`) leave `manifest` untouched so
/// their digest stays byte-identical.
pub(super) fn pin_manifest(
    gates: &BTreeMap<String, ApprovalGateRule>,
    table: &Value,
    manifest: &mut Value,
) {
    if gates.is_empty() {
        return;
    }
    let policy_digest = sha256_hex(table);
    manifest["approvals"] = json!({
        "policy_digest": policy_digest,
        "gates": gates,
    });
}
