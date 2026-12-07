//! Compare a provider binary's observed version token against the distinct
//! `measured_on.version` values declared by its adapter's MCP shapes (#1240).

use std::collections::BTreeSet;

use brokkr_protocol::adapter_data::{compare_harness_version, VersionCompatibility};
use brokkr_runtime::agents::{Adapter, McpSupport};

use crate::doctor::safe;

/// Effect of the measured-version comparison on one answered provider row.
pub(super) enum VersionRow {
    /// Nothing was compared (adapter declares no shapes) or the observed token
    /// matches the record's measured versions: leave the row unchanged byte for
    /// byte.
    Unchanged,
    /// Worst comparison across measured shapes is compatible (with no matching
    /// measured version), cannot be compared, or the binary's answer yielded
    /// no version token: warn and append the reason.
    Warn(String),
    /// At least one measured shape has a different major version: emit a
    /// `MISSING` row (unhealthy) and append the reason.
    Missing(String),
}

/// Compare `token` (read once from the probe's raw stdout bytes by
/// `parse_observed_version`) against every distinct `measured_on.version` of
/// `adapter`'s declared MCP shapes.
pub(super) fn check_measured_versions(adapter: &Adapter, token: Option<&str>) -> VersionRow {
    let measured = measured_versions(adapter);
    if measured.is_empty() {
        return VersionRow::Unchanged;
    }
    let Some(token) = token else {
        return VersionRow::Warn("no version could be read from the binary's answer".to_string());
    };
    assess_versions(token, &measured)
}

/// Whether `adapter` declares at least one measured MCP shape whose version
/// doctor compares.
pub(super) fn has_measured_versions(adapter: &Adapter) -> bool {
    !measured_versions(adapter).is_empty()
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

/// Whether `version` is a comparable `major.minor.patch` version number under
/// the single protocol rule.
fn is_version_number(version: &str) -> bool {
    compare_harness_version("0.0.0", version) != VersionCompatibility::CannotCompare
}

/// Classify `token` against the non-empty set `measured`, taking the worst
/// [`VersionCompatibility`]. When that worst outcome is compatible (same major)
/// and `token` equals at least one measured version, the answer lowers to
/// [`VersionCompatibility::Same`]. A different major or an incomparable entry
/// anywhere in `measured` is never lowered.
fn assess_versions(token: &str, measured: &BTreeSet<&str>) -> VersionRow {
    let mut worst = VersionCompatibility::Same;
    let mut any_same = false;
    let mut compared = Vec::with_capacity(measured.len());
    for &version in measured {
        let outcome = compare_harness_version(token, version);
        if outcome == VersionCompatibility::Same {
            any_same = true;
        }
        if outcome > worst {
            worst = outcome;
        }
        compared.push((version, outcome));
    }
    if worst == VersionCompatibility::Compatible && any_same {
        return VersionRow::Unchanged;
    }
    let worst_entries: Vec<&str> = compared
        .into_iter()
        .filter(|&(_, outcome)| outcome == worst)
        .map(|(version, _)| version)
        .collect();
    format_verdict(worst, &safe(token), &worst_entries)
}

/// Format the row clause for `worst` naming the observed `token` and the
/// relevant measured versions in stable order. Measured versions that are not
/// version numbers are never printed.
fn format_verdict(worst: VersionCompatibility, token: &str, entries: &[&str]) -> VersionRow {
    match worst {
        VersionCompatibility::Same => VersionRow::Unchanged,
        VersionCompatibility::Compatible => {
            let named: Vec<String> = entries.iter().map(|v| safe(v)).collect();
            VersionRow::Warn(format!(
                "observed {token} differs from measured {} (same major, compatible)",
                named.join(", ")
            ))
        }
        VersionCompatibility::CannotCompare => {
            let mut named = Vec::new();
            let mut non_version = 0usize;
            for &entry in entries {
                if is_version_number(entry) {
                    named.push(safe(entry));
                } else {
                    non_version += 1;
                }
            }
            VersionRow::Warn(format_cannot_compare(token, &named, non_version))
        }
        VersionCompatibility::Incompatible => {
            let named: Vec<String> = entries.iter().map(|v| safe(v)).collect();
            VersionRow::Missing(format!(
                "observed {token} differs from measured {} (different major version is not compatible)",
                named.join(", ")
            ))
        }
    }
}

/// Format a cannot-be-compared clause without printing any measured entry that
/// is not a version number.
fn format_cannot_compare(token: &str, named: &[String], non_version: usize) -> String {
    if named.is_empty() {
        return match non_version {
            1 => format!(
                "observed '{token}' cannot be compared: the record's measured version is not a version number"
            ),
            count => format!(
                "observed '{token}' cannot be compared: {count} measured versions in the record are not version numbers"
            ),
        };
    }
    let quoted = named
        .iter()
        .map(|version| format!("'{version}'"))
        .collect::<Vec<_>>()
        .join(", ");
    match non_version {
        0 => format!("observed '{token}' cannot be compared with measured {quoted}"),
        1 => format!(
            "observed '{token}' cannot be compared with measured {quoted} and 1 measured version that is not a version number"
        ),
        count => format!(
            "observed '{token}' cannot be compared with measured {quoted} and {count} measured versions that are not version numbers"
        ),
    }
}
