//! Compare a provider binary's observed version token against the distinct
//! `measured_on.version` values declared by its adapter's MCP shapes (#1240).

use brokkr_protocol::adapter_data::{
    assess_harness_versions, compare_harness_version, compare_version_floor, VersionCompatibility,
    VersionFloor,
};
use brokkr_runtime::agents::Adapter;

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
    let measured = adapter.mcp.measured_versions();
    if measured.is_empty() {
        return VersionRow::Unchanged;
    }
    let Some(token) = token else {
        return VersionRow::Warn("no version could be read from the binary's answer".to_string());
    };
    let (worst, entries) = assess_harness_versions(token, measured);
    format_verdict(worst, &safe(token), &entries)
}

/// Whether a blank-first-line `--version` answer should downgrade to
/// [`super::Probed::Silent`] before rendering a provider row (proposed
/// decision 0181).
///
/// Adapters with measured MCP shapes keep blank answers so doctor surfaces the
/// `#1240` warning whether a token appears on a later line or not. Adapters
/// without measured shapes keep their pre-#1240 `Probed::Silent` classification
/// whenever they declare no model CLI floors or the blank answer carries no
/// readable version token, so floor-only adapters never emit a version-less
/// `ok` row while still checking tokens printed after a blank line.
pub(super) fn downgrade_blank_answer(adapter: &Adapter, has_token: bool) -> bool {
    adapter.mcp.measured_versions().is_empty()
        && (adapter.model_min_cli_versions.is_empty() || !has_token)
}

/// Return one warning per model alias whose declared `min_cli_version` cannot
/// be satisfied by the installed CLI version token (#1715; proposed decision
/// 0181).
///
/// Matches [`VersionFloor`] exhaustively (decision 0071 ruling 2) and also
/// warns when no version token could be read from the binary's answer. Always
/// a warning, never a refusal: leaves doctor healthy, in line with #1240's
/// rule for same-major versions the record did not measure.
pub(super) fn model_cli_floor_warnings(adapter: &Adapter, token: Option<&str>) -> Vec<String> {
    let mut warnings = Vec::new();
    for (alias, id) in &adapter.models {
        let Some(floor) = adapter.model_min_cli_versions.get(alias) else {
            continue;
        };
        let reason = match token {
            None => "no version could be read from the binary's answer".to_string(),
            Some(token) => match compare_version_floor(token, floor) {
                VersionFloor::Meets => continue,
                VersionFloor::Older => format!("installed {}", safe(token)),
                VersionFloor::CannotCompare => {
                    format!("observed '{}' cannot be compared", safe(token))
                }
            },
        };
        warnings.push(format!(
            "{alias} ({}) needs CLI {} or later ({reason})",
            safe(id),
            safe(floor),
        ));
    }
    warnings
}

/// Whether `version` is a comparable `major.minor.patch` version number under
/// the single protocol rule.
fn is_version_number(version: &str) -> bool {
    compare_harness_version("0.0.0", version) != VersionCompatibility::CannotCompare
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
