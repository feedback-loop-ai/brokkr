//! Bounded system-library correction validation shared between Stage 1
//! (`validate_inputs`) and Stage 3 (`check_baseline_anchor`) of the startup
//! candidate check (issue #267, decision 0046 slice II).
//!
//! A recorded system-library correction may replace one of the two committed
//! macOS system-library targets only with a canonical path inside the bounded
//! macOS system-library namespaces, disjoint from withdrawn fa7 targets,
//! `/System/Volumes/Data`, host-toolchain sources, path-valued denial-control
//! targets, and the cell root.

use brokkr_hands::hands::HOST_TOOLCHAIN_BINDS;

use super::ledger::{
    anchor_operation, anchor_target, input_refusal, is_under, overlaps,
    path_denial_control_targets, spelling_set, validate_canonical, Baseline, BaselineKind,
    CheckRefusal, HandsElement, LedgerClass, LedgerEntry, FA7_HISTORICAL_TARGETS,
};

/// Committed macOS system-library targets admitted without a correction.
pub(crate) const COMMITTED_SYSTEM_LIBRARY_TARGETS: [&str; 2] =
    ["/System/Library", "/System/Volumes/Preboot/Cryptexes/OS"];

/// Bounded macOS system-library namespaces that a recorded correction may
/// target. Any path outside these roots (for example `/Users`, `/Applications`,
/// `/opt/...`, `/Volumes/...`, `/private/...`, `/System` itself, or
/// `/System/Volumes/Data/...`) is refused.
const BOUNDED_SYSTEM_LIBRARY_ROOTS: [&str; 3] = [
    "/System/Library",
    "/System/Cryptexes/OS",
    "/System/Volumes/Preboot/Cryptexes/OS",
];

pub(crate) fn is_committed_system_library_target(target: &str) -> bool {
    COMMITTED_SYSTEM_LIBRARY_TARGETS.contains(&target)
}

pub(crate) fn is_bounded_system_library_target(target: &str) -> bool {
    BOUNDED_SYSTEM_LIBRARY_ROOTS
        .iter()
        .any(|root| target == *root || is_under(target, root))
}

fn equals_or_contains(target: &str, historical: &str) -> bool {
    target == historical || is_under(historical, target)
}

fn overlaps_toolchain_source(spelling: &str) -> Option<(&'static str, String)> {
    for source in HOST_TOOLCHAIN_BINDS {
        for tool_spelling in spelling_set(source) {
            if overlaps(spelling, &tool_spelling) {
                return Some((source, tool_spelling));
            }
        }
    }
    None
}

fn check_correction_disjointness(unit_label: &str, target: &str) -> Option<CheckRefusal> {
    let denials = path_denial_control_targets();
    for spelling in spelling_set(target) {
        if overlaps(&spelling, "/System/Volumes/Data") {
            return Some(CheckRefusal::SystemLibrary {
                unit: unit_label.to_string(),
                detail: "has a correction that overlaps `/System/Volumes/Data`".to_string(),
            });
        }
        if let Some(denial) = denials.iter().find(|denial| overlaps(&spelling, denial)) {
            return Some(CheckRefusal::SystemLibrary {
                unit: unit_label.to_string(),
                detail: format!(
                    "has a correction that overlaps the denial-control target {denial:?} \
                     at spelling {spelling:?}"
                ),
            });
        }
        if let Some((source, tool_spelling)) = overlaps_toolchain_source(&spelling) {
            return Some(CheckRefusal::SystemLibrary {
                unit: unit_label.to_string(),
                detail: format!(
                    "has a correction that overlaps the host-toolchain source {source:?} \
                     at spelling {tool_spelling:?}"
                ),
            });
        }
    }
    None
}

/// Validate that a recorded system-library correction's resolved target is
/// canonical, stays off withdrawn fa7 targets, remains disjoint from denial
/// controls, `/System/Volumes/Data`, and host-toolchain sources, and stays
/// within the bounded macOS system-library roots.
pub(crate) fn validate_correction_target_bounds(
    unit_label: &str,
    target: &str,
    refusals: &mut Vec<CheckRefusal>,
) {
    if validate_canonical("system-library correction", target).is_err() {
        refusals.push(CheckRefusal::SystemLibrary {
            unit: unit_label.to_string(),
            detail: format!("has a non-canonical correction target {target:?}"),
        });
        return;
    }
    if let Some(historical) = FA7_HISTORICAL_TARGETS
        .iter()
        .find(|historical| equals_or_contains(target, historical))
    {
        refusals.push(CheckRefusal::SystemLibrary {
            unit: unit_label.to_string(),
            detail: format!(
                "has a correction that equals or contains a withdrawn or narrowed fa7 \
                 target {historical:?}"
            ),
        });
        return;
    }
    if let Some(refusal) = check_correction_disjointness(unit_label, target) {
        refusals.push(refusal);
        return;
    }
    if !is_bounded_system_library_target(target) {
        refusals.push(CheckRefusal::SystemLibrary {
            unit: unit_label.to_string(),
            detail: format!(
                "has a correction target {target:?} outside the bounded system-library roots"
            ),
        });
    }
}

/// Stage 1 input validation for recorded system-library corrections:
///
/// 1. The cell root may not overlap any spelling of any recorded correction.
/// 2. Every recorded correction itself must satisfy the system-library target
///    and denial-control disjointness bounds before any normalization runs.
pub(crate) fn validate_recorded_corrections_in_inputs(
    cell_root: &str,
    ledger: &[LedgerEntry],
    refusals: &mut Vec<CheckRefusal>,
) {
    for entry in ledger {
        let LedgerClass::Baseline(Baseline {
            correction: Some(correction),
            ..
        }) = &entry.class
        else {
            continue;
        };
        if !correction.resolved.is_empty() {
            for spelling in spelling_set(&correction.resolved) {
                if overlaps(cell_root, &spelling) {
                    refusals.push(input_refusal(
                        "system-library-overlap",
                        "cell root",
                        cell_root,
                        format!(
                            "overlaps the recorded system-library correction {:?} at its \
                             spelling {spelling:?}",
                            correction.resolved
                        ),
                    ));
                }
            }
        }
        validate_correction_target_bounds(&entry.unit.render(), &correction.resolved, refusals);
    }
}

/// Stage 3 baseline anchor check for [`HandsElement::SystemLibrary`].
pub(crate) fn check_system_library_anchor(
    entry: &LedgerEntry,
    baseline: &Baseline,
    refusals: &mut Vec<CheckRefusal>,
) {
    let unit = &entry.unit;
    if unit.operation != "file-read*" {
        refusals.push(anchor_operation(
            "system library",
            unit,
            &unit.operation,
            "the operation is not file-read*",
        ));
        return;
    }
    let Some(filter) = &unit.filter else {
        refusals.push(anchor_target("system library", unit, "", "no target"));
        return;
    };
    if !(filter.is_literal() || filter.is_subpath()) {
        refusals.push(anchor_target(
            "system library",
            unit,
            &filter.target,
            "the target is not a path",
        ));
        return;
    }
    let target = filter.target.as_str();
    if is_committed_system_library_target(target) && baseline.correction.is_none() {
        return;
    }
    let Some(correction) = &baseline.correction else {
        refusals.push(CheckRefusal::SystemLibrary {
            unit: unit.render(),
            detail: format!(
                "targets {target}, which is neither a committed target nor a recorded correction"
            ),
        });
        return;
    };
    if correction.resolved != target {
        refusals.push(CheckRefusal::SystemLibrary {
            unit: unit.render(),
            detail: format!(
                "targets {target}, which does not match its recorded correction {:?}",
                correction.resolved
            ),
        });
        return;
    }
    if !is_committed_system_library_target(&correction.replaces) {
        refusals.push(CheckRefusal::SystemLibrary {
            unit: unit.render(),
            detail: format!(
                "records a correction that replaces {:?}, which is not a committed \
                 system-library target",
                correction.replaces
            ),
        });
        return;
    }
    if correction.replaces.trim().is_empty() || correction.evidence.trim().is_empty() {
        refusals.push(CheckRefusal::SystemLibrary {
            unit: unit.render(),
            detail: "has a correction that lacks the unit it replaces or its evidence".to_string(),
        });
        return;
    }
    if correction.resolved == correction.replaces {
        refusals.push(CheckRefusal::SystemLibrary {
            unit: unit.render(),
            detail: format!(
                "records a no-op correction replacing {:?} with itself",
                correction.replaces
            ),
        });
        return;
    }
    validate_correction_target_bounds(&unit.render(), target, refusals);
}

/// Reject any non-system-library baseline entry carrying a recorded correction.
pub(crate) fn reject_non_system_library_correction(
    entry: &LedgerEntry,
    baseline: &Baseline,
    refusals: &mut Vec<CheckRefusal>,
) {
    if baseline.correction.is_some()
        && !matches!(
            baseline.kind,
            BaselineKind::HandsElement(HandsElement::SystemLibrary)
        )
    {
        refusals.push(CheckRefusal::SystemLibrary {
            unit: entry.unit.render(),
            detail: "carries a system-library correction on a non-system-library baseline entry"
                .to_string(),
        });
    }
}
