//! The shared resume gate every built-in driver checks before rejoining an
//! offered session (proposed decision 0056 ruling 5; decision 0075 addendum of
//! 2026-12-01, rule R6).

use serde_json::{Map, Value};

/// What the engine's private start context says about resuming one named
/// execution shape of this adapter.
pub(crate) enum ResumeGate {
    /// Measured, enabled, and qualified against this installed version.
    Enabled { applies_to: String },
    /// Not enabled, with the bounded v5 token that says why.
    Disabled(&'static str),
}

/// The non-empty assessment object carried in `input`'s private start
/// context, or `None` when absent, non-object, or empty. One home for the
/// "is there an assessment at all" rule shared by [`resume_gate`] and the
/// `agy` pre-version standing check.
pub(crate) fn resume_assessment(input: &Value) -> Option<&Map<String, Value>> {
    input
        .pointer("/resume_context/assessment")
        .and_then(Value::as_object)
        .filter(|map| !map.is_empty())
}

/// One `((boundary, hands), resume_shape)` row in a driver's
/// `*_REJOIN_STANDINGS` table.
pub(crate) type RejoinStanding = ((&'static str, &'static str), &'static str);

/// The listed `((boundary, hands), resume_shape)` pair in `standings`
/// matching the `(boundary, hands)` standing `input` states, or `None` when
/// either marker is absent or the standing is not listed (decision 0075
/// addendum of 2026-12-01, rule R6).
pub(crate) fn lookup_rejoin_standing(
    standings: &[RejoinStanding],
    input: &Value,
) -> Option<RejoinStanding> {
    let standing = (
        input.get("boundary").and_then(Value::as_str)?,
        input.get("hands").and_then(Value::as_str)?,
    );
    standings
        .iter()
        .copied()
        .find(|(listed, _)| *listed == standing)
}

/// Read the selected adapter's assessment out of the private start
/// context and decide whether THIS invocation may rejoin (proposed
/// decision 0056 ruling 5).
///
/// If the `agy` driver rejoins, then an engine that read the seat's command
/// as the `agy` driver would have offered that root.
///
/// Every failure here is fail-closed and named: an absent assessment, an
/// unnamed shape and a non-`supported` status are all
/// `unsupported-resume`, while a shape whose measured class, boundary or
/// hands mode does not cover this work site (judged through
/// [`crate::adapter_data::resume_shape_covers`], the same covering check the
/// engine's offer calls) is `restrictions-unavailable` — the restrictions
/// were measured somewhere else, so they are not measured here.
pub(crate) fn resume_gate(input: &Value, shape: &str) -> ResumeGate {
    let Some(entry) = resume_assessment(input).and_then(|map| map.get(shape)) else {
        return ResumeGate::Disabled("unsupported-resume");
    };
    if entry.get("status").and_then(Value::as_str) != Some("supported") {
        return ResumeGate::Disabled("unsupported-resume");
    }
    // The accounting rule, enforced where it can actually be enforced
    // (proposed decision 0056 ruling 9). A rejoined invocation counts
    // only ITS OWN new turns, tools, targets and usage; whether a
    // provider's resumed stream replays the old ones is a fact about
    // that provider, and the only honest way to hold the rule without
    // that fact is not to rejoin at all. So a shape whose current-work
    // boundary has never been measured cannot be enabled — which is why
    // a `supported` entry names its accounting evidence beside its
    // interface, restriction and root evidence, and why the loader
    // refuses one that does not.
    //
    // Checked again here rather than trusted from the loader, because
    // this is the point of USE: an assessment that reached this input by
    // some other road must not be able to buy a rejoin whose totals
    // nobody can attribute.
    if entry
        .pointer("/evidence/accounting")
        .and_then(Value::as_str)
        .is_none()
    {
        return ResumeGate::Disabled("unsupported-resume");
    }
    let words = |key: &str| -> Vec<&str> {
        entry
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    // The site's own facts, as the engine wrote them into this input:
    // the boundary that stands here (decision 0046 ruling 3) and whether
    // Brokkr built the box (decision 0043). The engine now writes BOTH
    // for every registered site — `not applicable`/`none` for a resolved
    // no-hands site, the boundary word and `boxed`/`none` for a hands
    // site — so a missing or non-string marker is not the engine's
    // statement of `none`: it means this site's confinement is UNKNOWN,
    // and unknown declines (design D10 F1). Absence must never enable.
    let Some(boundary) = input.get("boundary").and_then(Value::as_str) else {
        return ResumeGate::Disabled("restrictions-unavailable");
    };
    let Some(hands) = input.get("hands").and_then(Value::as_str) else {
        return ResumeGate::Disabled("restrictions-unavailable");
    };
    if !crate::adapter_data::resume_shape_covers(
        &words("classes"),
        &words("boundaries"),
        entry.get("hands").and_then(Value::as_str),
        crate::adapter_data::REJOIN_SEAT_CLASS,
        boundary,
        hands,
    ) {
        return ResumeGate::Disabled("restrictions-unavailable");
    }
    match entry
        .pointer("/identity/applies_to")
        .and_then(Value::as_str)
    {
        Some(version) => ResumeGate::Enabled {
            applies_to: version.to_string(),
        },
        // A supported entry without a measured identity cannot load —
        // the adapter loader refuses it — so this arm is reached only by
        // data that never came through that loader.
        None => ResumeGate::Disabled("unverified-harness"),
    }
}

/// Whether the resume gate enables `shape` for the driver input `input`
/// (`resume_gate`), the gate itself and never a copy of it. Its one
/// consumer is the test that holds the engine's offer of a root of a new
/// kind to this gate, row for row, on the input the engine wrote
/// (`engine::kinds_tests`; the controller's ruling R11 of 2026-11-21).
pub fn resume_enabled(input: &Value, shape: &str) -> bool {
    matches!(resume_gate(input, shape), ResumeGate::Enabled { .. })
}

#[cfg(test)]
mod tests;
