//! Pre-launch harness major-version check (#1240; proposed decision 0149;
//! decision 0071 ruling 5).
//!
//! One check shared by every model harness driver: reads the sealed adapter
//! record's distinct `measured_on.version` values from the serving inputs,
//! asks the installed binary for its version through the per-launch cached
//! bounded probe ([`crate::adapters::spawn::observed_version_in`]), and
//! refuses the launch before any session process spawns when the shared
//! [`assess_harness_versions`] rule answers
//! [`VersionCompatibility::Incompatible`].

use serde_json::Value;

use super::DriverError;
use crate::adapter_data::{assess_harness_versions, VersionCompatibility};
use crate::adapters::{mcp, spawn};
use crate::secret;

/// The executable, working directory and environment for one launch's bounded
/// `--version` probe: the same binary and environment the session will run.
pub(crate) struct VersionProbeTarget<'a> {
    pub(crate) bin: &'a str,
    pub(crate) workdir: &'a str,
    pub(crate) env: Vec<(&'a str, &'a str)>,
}

impl<'a> VersionProbeTarget<'a> {
    /// Target for harnesses that add no driver-staged environment variables
    /// beyond the seat's working directory and bound secrets (`claude`,
    /// `lanetally`, `codex`, `qoder`).
    pub(crate) fn in_workdir(bin: &'a str, workdir: &'a str) -> Self {
        Self {
            bin,
            workdir,
            env: Vec::new(),
        }
    }

    pub(crate) fn observed(&self, bindings: &[secret::BoundSecret]) -> Option<String> {
        let command = [self.bin.to_string(), "--version".to_string()];
        spawn::observed_version_in(&command, self.workdir, &self.env, bindings)
    }
}

/// Check the installed harness version against the distinct measured versions
/// sealed in `input`'s serving plan (#1240).
///
/// - A probe start (`probe == true`, as `brokkr system probe harness` uses) is
///   never refused so re-measuring a new major version stays possible.
/// - A launch whose sealed plan carries no measured versions (or has no sealed
///   serving inputs) spawns no probe and proceeds unchanged.
/// - When [`assess_harness_versions`] answers
///   [`VersionCompatibility::Incompatible`], the launch is refused before any
///   session spawns, naming the harness, the installed version and the
///   incompatible measured versions, masked through `bindings`.
/// - Every other answer (`Same`, `Compatible`, `CannotCompare`, or an
///   unreadable `--version` answer) lets the launch proceed unchanged.
pub(crate) fn check_launch_version(
    harness: &'static str,
    target: Option<&VersionProbeTarget<'_>>,
    input: &Value,
    probe: bool,
    bindings: &[secret::BoundSecret],
) -> Result<(), DriverError> {
    if probe {
        // Probe starts (`EngineMessage::Start { probe: Some(_), .. }`, as
        // `brokkr probe harness` uses) are never refused by this check so
        // re-measuring a new major version stays possible.
        return Ok(());
    }
    let Some(target) = target else {
        return Ok(());
    };
    let edge = mcp::Edge::new(input);
    let Some(sealed) = edge.sealed().and_then(|res| res.as_ref().ok()) else {
        return Ok(());
    };
    let measured = &sealed.isolation.measured_versions;
    if measured.is_empty() {
        return Ok(());
    }
    let Some(observed) = target.observed(bindings) else {
        return Ok(());
    };
    let (verdict, incompatible) =
        assess_harness_versions(&observed, measured.iter().map(String::as_str));
    if verdict == VersionCompatibility::Incompatible {
        return Err(DriverError::IncompatibleHarnessVersion {
            harness,
            observed: secret::mask_projected(&observed, bindings),
            measured: secret::mask_projected(&incompatible.join(", "), bindings),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
