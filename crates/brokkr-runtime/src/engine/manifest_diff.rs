//! Comparing a run's pinned bundle manifest against the currently compiled
//! bundle manifest so resume/retry refusals name the exact drift (files,
//! crew binding, boundary, or capability authority).

use brokkr_core::egress::MANIFEST_FIELD;
use serde_json::{Map, Value};

/// Describe the first identity difference between a pinned manifest and the
/// currently compiled manifest.
pub(super) fn manifest_diff(pinned: &Value, current: &Value) -> String {
    let empty = Map::new();
    let pinned_files = pinned
        .get("files")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let current_files = current
        .get("files")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut diffs = Vec::new();
    for (path, digest) in pinned_files {
        match current_files.get(path) {
            None => diffs.push(format!("missing: {path}")),
            Some(d) if d != digest => diffs.push(format!("changed: {path}")),
            _ => {}
        }
    }
    for path in current_files.keys() {
        if !pinned_files.contains_key(path) {
            diffs.push(format!("added: {path}"));
        }
    }
    if pinned.get(MANIFEST_FIELD) != current.get(MANIFEST_FIELD) {
        return "hands.egress differs from the policy digest pinned at run start".to_string();
    }
    if diffs.is_empty() {
        if let Some(diff) = crate::bundle::crew::manifest_diff(pinned, current) {
            return diff;
        }
    }
    if let Some(diff) = crate::bundle::chain::manifest_diff(pinned, current) {
        return diff;
    }
    if !diffs.is_empty() {
        return diffs.join(", ");
    }
    // The boundary is part of the identity (decision 0046 ruling 1): a
    // run resumes only under the word it was started with, and the
    // refusal says which word moved rather than blaming a version.
    if pinned.get("boundary") != current.get("boundary") {
        return format!(
            "boundary differs: the run pinned {} and the bundle compiled under {}",
            pinned
                .get("boundary")
                .map_or("no boundary".to_string(), Value::to_string),
            current
                .get("boundary")
                .map_or("no boundary".to_string(), Value::to_string)
        );
    }
    // So is capability authority (decision 0065 ruling 8): a run resumes
    // only under the grants, definitions, dialects and native declarations
    // it was started with, and the refusal names capabilities and says
    // which record moved. A run pinned before the ruling carries no such
    // section, and is never rewritten to resume under authority it was not
    // started with.
    if pinned.get("capabilities") != current.get("capabilities") {
        let Some(was) = pinned.get("capabilities") else {
            return "capabilities differ: the run was pinned before decision 0065 and records no \
                    capability authority, which every bundle compiled now carries; a historical \
                    run is never rewritten to resume under authority it was not started with"
                .to_string();
        };
        let moved: Vec<&str> = ["realm", "grants", "definitions", "dialects", "sites"]
            .into_iter()
            .filter(|record| was.get(record) != current.pointer(&format!("/capabilities/{record}")))
            .collect();
        return format!(
            "capabilities differ: the run's pinned {} no longer match what the bundle compiles \
             to here — a grant, an abstract definition, a tool dialect or an adapter's native \
             declaration was added, removed or edited since the run started",
            moved.join(", ")
        );
    }
    "non-file manifest fields differ (engine or contract version)".to_string()
}
