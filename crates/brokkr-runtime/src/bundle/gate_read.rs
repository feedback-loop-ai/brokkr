//! Compile-time parsing and validation for a gate seat's opt-in `gate_read`
//! policy (decision 0109 ruling 11; decision 0154; #1088 Slice 1).
//!
//! `gate_read` is admitted ONLY on an all-gate seat (`GateAssessment::AllGate`).
//! Per accepted decision 0109 ruling 11, any security-class seat — including
//! any seat/panel/step admitting `security-hold` or a sole `review` gate seat —
//! must always read whole and is refused `mode: "delta"` at compile time.
//! Non-adopting seats omit the key and keep 100% byte-identical compiled
//! manifests and digests.

use brokkr_core::gate_read::GateReadPolicy;
use serde_json::Value;
use thiserror::Error;

use super::gate::GateAssessment;
use super::{CompileError, Invocation, SeatBody, SeatClass, StepBody};
use crate::phase_name;

const SECURITY_HOLD: &str = "security-hold";

/// Typed compile-time refusal for an invalid `gate_read` declaration
/// (decision 0109 ruling 11; decision 0154; decision 0071 ruling 8).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GateReadCompileError {
    #[error(
        "seat '{phase}' declares gate_read, which is only valid on a gate seat (decision 0154)"
    )]
    NotGateSeat { phase: String },
    #[error(
        "seat '{phase}' is security-class ({reason}) and cannot declare gate_read mode 'delta'; \
         security-class seats always read whole (decision 0109 ruling 11)"
    )]
    SecurityClassSeat { phase: String, reason: &'static str },
    #[error("seat '{phase}' has invalid gate_read policy: {detail}")]
    Invalid { phase: String, detail: String },
}

/// Parse and validate an optional `gate_read` declaration on `phase`.
///
/// Refuses non-gate seats (any seat containing a work site), security-class
/// seats declaring `mode: "delta"` (decision 0109 ruling 11), and any malformed
/// `GateReadPolicy`. Returns `Ok(None)` when omitted or when explicitly set to
/// `mode: "full"`.
pub(super) fn parse_seat_gate_read(
    phase: &str,
    raw: &Value,
    gate: &GateAssessment,
    results: &[String],
    body: &SeatBody,
    security: impl Fn(&str) -> bool,
) -> Result<Option<GateReadPolicy>, CompileError> {
    let Some(value) = raw.get("gate_read") else {
        return Ok(None);
    };
    if !matches!(gate, GateAssessment::AllGate) {
        return Err(GateReadCompileError::NotGateSeat {
            phase: phase.to_string(),
        }
        .into());
    }
    let policy: GateReadPolicy =
        serde_json::from_value(value.clone()).map_err(|err| GateReadCompileError::Invalid {
            phase: phase.to_string(),
            detail: err.to_string(),
        })?;
    if !policy.is_delta() {
        return Ok(None);
    }
    if let Some(reason) = security_class_reason(phase, results, body, &security) {
        return Err(GateReadCompileError::SecurityClassSeat {
            phase: phase.to_string(),
            reason,
        }
        .into());
    }
    Ok(Some(policy))
}

fn security_class_reason(
    phase: &str,
    results: &[String],
    body: &SeatBody,
    security: &impl Fn(&str) -> bool,
) -> Option<&'static str> {
    if body_has_security_agent(body, security) {
        return Some("agent declares 'security: true'");
    }
    if admits_security_hold(results) || body_admits_security_hold(body) {
        return Some("seat admits 'security-hold'");
    }
    if is_review_office(phase) && body_has_sole_review_gate(body) {
        return Some("sole review gate seat");
    }
    None
}

fn admits_security_hold(results: &[String]) -> bool {
    results.iter().any(|word| word == SECURITY_HOLD)
}

fn is_review_office(phase: &str) -> bool {
    phase == phase_name::REVIEW
        || phase
            .rsplit_once("__")
            .is_some_and(|(_, office)| office == phase_name::REVIEW)
}

fn invocation_admits_security_hold<C>(invocation: &Invocation<C>) -> bool {
    match invocation {
        Invocation::Single { .. } => false,
        Invocation::Panel { members, .. } => members
            .iter()
            .any(|member| admits_security_hold(&member.law.results)),
    }
}

fn body_admits_security_hold(body: &SeatBody) -> bool {
    match body {
        SeatBody::Invocation(inv) => invocation_admits_security_hold(inv),
        SeatBody::Sequence { steps } => steps.iter().any(|step| {
            admits_security_hold(&step.results)
                || matches!(&step.body, StepBody::Invocation(inv) if invocation_admits_security_hold(inv))
        }),
        SeatBody::Select { cases, default } => {
            cases.values().any(body_admits_security_hold)
                || default
                    .as_deref()
                    .is_some_and(body_admits_security_hold)
        }
    }
}

fn body_has_security_agent(body: &SeatBody, security: &impl Fn(&str) -> bool) -> bool {
    match body {
        SeatBody::Invocation(inv) => invocation_has_security_agent(inv, security),
        SeatBody::Sequence { steps } => steps.iter().any(|step| match &step.body {
            StepBody::Invocation(inv) => invocation_has_security_agent(inv, security),
            StepBody::Dialect { .. } => false,
        }),
        SeatBody::Select { cases, default } => cases
            .values()
            .chain(default.as_deref())
            .any(|body| body_has_security_agent(body, security)),
    }
}

fn invocation_has_security_agent<C>(inv: &Invocation<C>, security: &impl Fn(&str) -> bool) -> bool {
    inv.chains(None).iter().any(|(_, candidates)| {
        candidates
            .iter()
            .any(|candidate| security(&candidate.agent))
    })
}

/// Decision 0109 ruling 11 clause 3: a `review` body whose selected execution
/// has exactly one gate-class site (a single review seat, a 1-member review
/// panel, or a sequence with one gate site at step 0).
fn body_has_sole_review_gate(body: &SeatBody) -> bool {
    match body {
        SeatBody::Invocation(Invocation::Single { class, .. }) => *class == SeatClass::Gate,
        SeatBody::Invocation(Invocation::Panel { members, .. }) => {
            members
                .iter()
                .filter(|m| m.class == SeatClass::Gate)
                .count()
                == 1
        }
        SeatBody::Sequence { steps } => {
            let Some(first) = steps.first() else {
                return false;
            };
            let first_gate_sites = step_gate_sites(first);
            let total_gate_sites: usize = steps.iter().map(step_gate_sites).sum();
            first_gate_sites == 1 && total_gate_sites == 1
        }
        SeatBody::Select { cases, default } => {
            cases.values().any(body_has_sole_review_gate)
                || default.as_deref().is_some_and(body_has_sole_review_gate)
        }
    }
}

fn step_gate_sites(step: &super::SequenceStep) -> usize {
    match &step.body {
        StepBody::Invocation(Invocation::Panel { members, .. }) => members
            .iter()
            .filter(|m| m.class == SeatClass::Gate)
            .count(),
        StepBody::Invocation(Invocation::Single { .. }) | StepBody::Dialect { .. } => {
            usize::from(step.class == SeatClass::Gate)
        }
    }
}

#[cfg(test)]
mod tests;
