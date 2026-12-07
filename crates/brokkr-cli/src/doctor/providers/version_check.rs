//! Compare a provider binary's observed version line against the distinct
//! `measured_on.version` values declared by its adapter's MCP shapes (#1240).

use std::collections::BTreeSet;

use brokkr_protocol::adapter_data::{
    compare_harness_version, parse_observed_version, VersionCompatibility,
};
use brokkr_runtime::agents::{Adapter, McpSupport};

use crate::doctor::safe;

/// Effect of the measured-version comparison on one answered provider row.
pub(super) enum VersionRow {
    /// Nothing was compared (adapter declares no shapes or binary answered
    /// with no version token) or every measured shape equals the observed
    /// token: leave the row unchanged byte for byte.
    Unchanged,
    /// Worst comparison across measured shapes is compatible or cannot be
    /// compared: warn and append the reason.
    Warn(String),
    /// At least one measured shape has a different major version: emit a
    /// `MISSING` row (unhealthy) and append the reason.
    Missing(String),
}

/// Compare `version_line` (as answered by the provider binary) against every
/// distinct `measured_on.version` of `adapter`'s declared MCP shapes.
pub(super) fn check_measured_versions(adapter: &Adapter, version_line: &str) -> VersionRow {
    let measured = measured_versions(adapter);
    if measured.is_empty() {
        return VersionRow::Unchanged;
    }
    let Some(token) = parse_observed_version(version_line.as_bytes()) else {
        return VersionRow::Unchanged;
    };
    assess_versions(&token, &measured)
}

/// Distinct `measured_on.version` values of `adapter`'s declared MCP shapes,
/// in deterministic `BTreeSet` order. Empty for `Legacy`, `Inapplicable`, or
/// declared adapters with no shapes.
fn measured_versions(adapter: &Adapter) -> BTreeSet<&str> {
    match &adapter.mcp {
        McpSupport::Declared { shapes, .. } => shapes
            .values()
            .map(|measurement| measurement.version.as_str())
            .collect(),
        McpSupport::Legacy { .. } | McpSupport::Inapplicable { .. } => BTreeSet::new(),
    }
}

/// Classify `token` against the non-empty set `measured`, taking the worst
/// [`VersionCompatibility`] and collecting each measured version that produced
/// that worst outcome, cleaned through [`safe`] for terminal display.
fn assess_versions(token: &str, measured: &BTreeSet<&str>) -> VersionRow {
    let mut worst = VersionCompatibility::Same;
    let mut compared = Vec::with_capacity(measured.len());
    for &version in measured {
        let outcome = compare_harness_version(token, version);
        if outcome > worst {
            worst = outcome;
        }
        compared.push((version, outcome));
    }
    let named: Vec<String> = compared
        .into_iter()
        .filter(|&(_, outcome)| outcome == worst)
        .map(|(version, _)| safe(version))
        .collect();
    format_verdict(worst, &safe(token), &named)
}

/// Format the row clause for `worst` naming the observed `token` and the
/// `named` measured versions in stable order.
fn format_verdict(worst: VersionCompatibility, token: &str, named: &[String]) -> VersionRow {
    match worst {
        VersionCompatibility::Same => VersionRow::Unchanged,
        VersionCompatibility::Compatible => VersionRow::Warn(format!(
            "observed {token} differs from measured {} (same major, compatible)",
            named.join(", ")
        )),
        VersionCompatibility::CannotCompare => {
            let quoted: Vec<String> = named.iter().map(|version| format!("'{version}'")).collect();
            VersionRow::Warn(format!(
                "observed '{token}' cannot be compared with measured {}",
                quoted.join(", ")
            ))
        }
        VersionCompatibility::Incompatible => VersionRow::Missing(format!(
            "observed {token} differs from measured {} (different major version is not compatible)",
            named.join(", ")
        )),
    }
}
