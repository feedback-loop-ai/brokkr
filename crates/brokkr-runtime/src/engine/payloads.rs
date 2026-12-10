//! Typed event-payload writers for `brokkr-runtime` (`#345`, the writer half;
//! decision 0071 ruling 3).
//!
//! Every journaled event payload written by the engine and its operator verbs
//! is constructed through a typed `Serialize` struct here rather than an ad-hoc
//! `serde_json::json!({ ... })` literal, so field names and nullability stay
//! pinned to the frozen v1 contracts and `brokkr-core`'s typed fold readers.

use brokkr_core::policy::RuleSeverity;
use serde::Serialize;
use serde_json::{Map, Value};

/// Serialize a typed event payload struct into its canonical [`Value`] form.
pub(crate) fn into_value<T: Serialize>(payload: &T) -> Value {
    serde_json::to_value(payload).expect("typed event payload serializes to JSON")
}

/// Payload of `phase/entered` (frozen v1 + optional `case` and
/// `contracts/phase-entered-head.v1.schema.json` `head`).
#[derive(Serialize)]
pub(crate) struct PhaseEnteredPayload<'a> {
    pub(crate) phase: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) case: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) head: Option<String>,
}

/// Payload of `run/completed`.
#[derive(Serialize)]
pub(crate) struct RunCompletedPayload {}

/// Payload of `run/stopped`.
#[derive(Serialize)]
pub(crate) struct RunStoppedPayload<'a> {
    pub(crate) reason: &'a str,
}

/// Payload of `effect/requested`.
#[derive(Serialize)]
pub(crate) struct EffectRequestedPayload<'a> {
    pub(crate) effect_id: &'a str,
    pub(crate) phase: &'a str,
    pub(crate) seat: &'a str,
    pub(crate) idempotency_key: String,
    pub(crate) input_digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gate_read: Option<brokkr_core::gate_read::GateReadRecord>,
}

/// Payload of `effect/started` (base envelope fields; execution-site metadata,
/// carried context, and probe answers attach on top where applicable).
#[derive(Serialize)]
pub(crate) struct EffectStartedPayload<'a> {
    pub(crate) effect_id: &'a str,
    pub(crate) attempt_id: &'a str,
    pub(crate) driver: &'a str,
}

/// Payload of `effect/checkpointed`.
#[derive(Serialize)]
pub(crate) struct EffectCheckpointedPayload<'a> {
    pub(crate) effect_id: &'a str,
    pub(crate) attempt_id: &'a str,
    pub(crate) checkpoint: &'a Value,
}

/// Engine-authored marker body for a finished panel member checkpoint.
#[derive(Serialize)]
pub(crate) struct MemberFinishedMarker<'a> {
    pub(crate) member: super::carry::record::Tag,
    pub(crate) outcome: &'a str,
    pub(crate) model: &'a str,
    pub(crate) session_ref: &'a Option<String>,
    pub(crate) inner_checkpoints: usize,
}

/// Engine-authored marker body for a finished sequence step checkpoint.
#[derive(Serialize)]
pub(crate) struct StepFinishedMarker<'a> {
    pub(crate) step_name: &'a str,
    pub(crate) member: &'a str,
    pub(crate) model: &'a str,
    pub(crate) result: &'a Value,
}

/// Payload of `effect/succeeded` (single, panel, and sequence-ending variants).
#[derive(Serialize)]
pub(crate) struct EffectSucceededPayload<'a> {
    pub(crate) effect_id: &'a str,
    pub(crate) attempt_id: &'a str,
    pub(crate) result: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) step: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) why: Option<&'a str>,
}

/// Payload of `effect/failed`.
#[derive(Serialize)]
pub(crate) struct EffectFailedPayload<'a> {
    pub(crate) effect_id: &'a str,
    pub(crate) attempt_id: &'a str,
    pub(crate) error: &'a str,
}

/// Payload of `effect/indeterminate` (without `unproven`; attempts with
/// unproven broker/stderr state use [`super::Indeterminate`]).
#[derive(Serialize)]
pub(crate) struct EffectIndeterminatePayload<'a> {
    pub(crate) effect_id: &'a str,
    pub(crate) attempt_id: Option<&'a str>,
    pub(crate) reason: &'a str,
}

impl<'a> EffectIndeterminatePayload<'a> {
    pub(crate) fn new(effect_id: &'a str, attempt_id: &'a str, reason: &'a str) -> Self {
        Self {
            effect_id,
            attempt_id: Some(attempt_id),
            reason,
        }
    }
}

/// Payload of `transition/decided` (frozen v1 keeps explicit `null` for
/// `rule_id`, `next`, `severity`, and `problem` when absent, and requires
/// `inputs` to be a JSON object).
#[derive(Serialize)]
pub(crate) struct TransitionDecidedPayload<'a> {
    pub(crate) from: &'a str,
    pub(crate) result: &'a str,
    pub(crate) rule_id: Option<&'a str>,
    pub(crate) next: Option<&'a str>,
    pub(crate) severity: Option<RuleSeverity>,
    pub(crate) inputs: &'a Map<String, Value>,
    pub(crate) problem: Option<String>,
}

/// Build the `inputs` object for a `transition/decided` schema-validation
/// refusal (`{"raw_result": raw_result}`).
pub(crate) fn schema_invalid_inputs(raw_result: Value) -> Map<String, Value> {
    let mut inputs = Map::with_capacity(1);
    inputs.insert("raw_result".to_string(), raw_result);
    inputs
}

/// Payload of `operator/commanded`.
#[derive(Serialize)]
pub(crate) struct OperatorCommandedPayload<'a, A: Serialize> {
    pub(crate) command_id: &'a str,
    pub(crate) command: &'a str,
    pub(crate) operator: &'a str,
    pub(crate) args: A,
}

/// Payload of `operator/accepted` and `operator/rejected`.
#[derive(Serialize)]
pub(crate) struct OperatorDispositionPayload<'a> {
    pub(crate) command_id: &'a str,
    pub(crate) operator: &'a str,
    pub(crate) reason: &'a str,
}

/// Empty `args: {}` for parameterless operator commands.
#[derive(Serialize)]
pub(crate) struct EmptyArgs {}

/// `args` carrying only a `reason` (e.g. `operator/commanded` for `release`).
#[derive(Serialize)]
pub(crate) struct ReasonArgs<'a> {
    pub(crate) reason: &'a str,
}

/// `args` for `operator/commanded` with `command: "repair"`.
#[derive(Serialize)]
pub(crate) struct RepairArgs<'a> {
    pub(crate) first_seq: u64,
    pub(crate) last_seq: u64,
    pub(crate) terminal_seq: u64,
    pub(crate) event_types: Vec<&'a str>,
    pub(crate) reason: &'a str,
}

/// `by` citation inside `operator/commanded` for `supersede`.
#[derive(Serialize)]
pub(crate) struct SupersedeBy<'a> {
    pub(crate) realm: Option<&'a str>,
    pub(crate) run_id: &'a str,
    pub(crate) seq: u64,
}

/// `args` for `operator/commanded` with `command: "supersede"`.
#[derive(Serialize)]
pub(crate) struct SupersedeArgs<'a> {
    pub(crate) findings: &'a [u64],
    pub(crate) by: SupersedeBy<'a>,
    pub(crate) reason: &'a str,
}

/// One entry in `effect/started` `boundaries` naming a site's recorded
/// boundary and whether it runs as a gate.
#[derive(Serialize)]
pub(crate) struct SiteBoundaryEntry<'a> {
    pub(crate) member: Option<&'a str>,
    pub(crate) boundary: &'a str,
    pub(crate) gate: bool,
}

/// One entry in `effect/started` `provenance` naming the candidate hired for
/// a site (decision 0035 ruling 5 keeps `effort: null` when effortless).
#[derive(Serialize)]
pub(crate) struct SiteProvenanceEntry<'a> {
    pub(crate) member: Option<&'a str>,
    pub(crate) agent: &'a str,
    pub(crate) model: &'a str,
    pub(crate) effort: Option<&'a str>,
    pub(crate) provider: &'a str,
    pub(crate) chain_index: usize,
}

pub(crate) fn run_completed() -> Value {
    into_value(&RunCompletedPayload {})
}

pub(crate) fn run_stopped(reason: &str) -> Value {
    into_value(&RunStoppedPayload { reason })
}

pub(crate) fn effect_started(effect_id: &str, attempt_id: &str, driver: &str) -> Value {
    into_value(&EffectStartedPayload {
        effect_id,
        attempt_id,
        driver,
    })
}

pub(crate) fn effect_checkpointed(effect_id: &str, attempt_id: &str, checkpoint: &Value) -> Value {
    into_value(&EffectCheckpointedPayload {
        effect_id,
        attempt_id,
        checkpoint,
    })
}

pub(crate) fn effect_succeeded(effect_id: &str, attempt_id: &str, result: &Value) -> Value {
    into_value(&EffectSucceededPayload {
        effect_id,
        attempt_id,
        result,
        step: None,
        why: None,
    })
}

pub(crate) fn effect_succeeded_step(
    effect_id: &str,
    attempt_id: &str,
    result: &Value,
    step: &str,
    why: Option<&str>,
) -> Value {
    into_value(&EffectSucceededPayload {
        effect_id,
        attempt_id,
        result,
        step: Some(step),
        why,
    })
}

pub(crate) fn effect_failed(effect_id: &str, attempt_id: &str, error: &str) -> Value {
    into_value(&EffectFailedPayload {
        effect_id,
        attempt_id,
        error,
    })
}

pub(crate) fn effect_indeterminate(effect_id: &str, attempt_id: &str, reason: &str) -> Value {
    into_value(&EffectIndeterminatePayload::new(
        effect_id, attempt_id, reason,
    ))
}

pub(crate) fn effect_indeterminate_opt(
    effect_id: &str,
    attempt_id: Option<&str>,
    reason: &str,
) -> Value {
    into_value(&EffectIndeterminatePayload {
        effect_id,
        attempt_id,
        reason,
    })
}

#[cfg(test)]
mod tests {
    use brokkr_core::canonical::ZERO_HASH;
    use brokkr_core::envelope::{EventEnvelope, EventType, EVENT_SCHEMA_VERSION};
    use brokkr_core::fold::{fold, Status};
    use serde_json::{json, Map};

    use super::*;
    use crate::engine::carry::record::Tag;

    fn seal(seq: u64, prev: &str, event_type: EventType, payload: Value) -> EventEnvelope {
        EventEnvelope {
            run_id: "typed-writer-run".to_string(),
            seq,
            event_id: format!("ev-{seq}"),
            event_schema_version: EVENT_SCHEMA_VERSION,
            event_type,
            payload,
            causation_id: (seq > 1).then(|| format!("ev-{}", seq - 1)),
            correlation_id: "typed-writer-run".to_string(),
            attempt_id: None,
            recorded_at: format!("2026-12-01T00:00:{seq:02}Z"),
            previous_hash: prev.to_string(),
            event_hash: String::new(),
        }
        .sealed()
    }

    #[test]
    fn typed_payloads_match_frozen_v1_wire_shapes() {
        assert_eq!(
            into_value(&PhaseEnteredPayload {
                phase: "implement",
                case: None,
                head: None,
            }),
            json!({"phase": "implement"})
        );
        assert_eq!(
            into_value(&PhaseEnteredPayload {
                phase: "implement",
                case: Some("fast"),
                head: Some("abc123".to_string()),
            }),
            json!({"phase": "implement", "case": "fast", "head": "abc123"})
        );
        assert_eq!(into_value(&RunCompletedPayload {}), json!({}));
        assert_eq!(
            into_value(&RunStoppedPayload { reason: "done" }),
            json!({"reason": "done"})
        );
        assert_eq!(
            into_value(&EffectRequestedPayload {
                effect_id: "e1",
                phase: "plan",
                seat: "plan",
                idempotency_key: "run:2".to_string(),
                input_digest: "deadbeef".to_string(),
                gate_read: None,
            }),
            json!({
                "effect_id": "e1",
                "phase": "plan",
                "seat": "plan",
                "idempotency_key": "run:2",
                "input_digest": "deadbeef",
            })
        );
        assert_eq!(
            into_value(&EffectStartedPayload {
                effect_id: "e1",
                attempt_id: "a1",
                driver: "codex",
            }),
            json!({"effect_id": "e1", "attempt_id": "a1", "driver": "codex"})
        );
        assert_eq!(
            into_value(&EffectSucceededPayload {
                effect_id: "e1",
                attempt_id: "a1",
                result: &json!({"result": "complete"}),
                step: None,
                why: None,
            }),
            json!({"effect_id": "e1", "attempt_id": "a1", "result": {"result": "complete"}})
        );
        assert_eq!(
            into_value(&EffectSucceededPayload {
                effect_id: "e1",
                attempt_id: "a1",
                result: &json!({"result": "blocked"}),
                step: Some("lint"),
                why: Some("hard-word"),
            }),
            json!({
                "effect_id": "e1",
                "attempt_id": "a1",
                "result": {"result": "blocked"},
                "step": "lint",
                "why": "hard-word",
            })
        );
        assert_eq!(
            into_value(&EffectFailedPayload {
                effect_id: "e1",
                attempt_id: "a1",
                error: "boom",
            }),
            json!({"effect_id": "e1", "attempt_id": "a1", "error": "boom"})
        );
        assert_eq!(
            into_value(&EffectIndeterminatePayload::new("e1", "a1", "uncertain")),
            json!({"effect_id": "e1", "attempt_id": "a1", "reason": "uncertain"})
        );
        assert_eq!(
            into_value(&EffectIndeterminatePayload {
                effect_id: "e1",
                attempt_id: None,
                reason: "held",
            }),
            json!({"effect_id": "e1", "attempt_id": null, "reason": "held"})
        );
    }

    #[test]
    fn typed_decision_and_marker_payloads_match_wire_shapes() {
        assert_eq!(
            into_value(&TransitionDecidedPayload {
                from: "verify",
                result: "pass",
                rule_id: Some("VERIFY-PASS"),
                next: Some("done"),
                severity: Some(RuleSeverity::Normal),
                inputs: &Map::new(),
                problem: None,
            }),
            json!({
                "from": "verify",
                "result": "pass",
                "rule_id": "VERIFY-PASS",
                "next": "done",
                "severity": "normal",
                "inputs": {},
                "problem": null,
            })
        );
        let bad_inputs = schema_invalid_inputs(json!({"bad": true}));
        assert_eq!(
            into_value(&TransitionDecidedPayload {
                from: "verify",
                result: "__schema-invalid__",
                rule_id: None,
                next: None,
                severity: None,
                inputs: &bad_inputs,
                problem: Some("bad schema".to_string()),
            }),
            json!({
                "from": "verify",
                "result": "__schema-invalid__",
                "rule_id": null,
                "next": null,
                "severity": null,
                "inputs": {"raw_result": {"bad": true}},
                "problem": "bad schema",
            })
        );
        assert_eq!(
            into_value(&MemberFinishedMarker {
                member: Tag::prefixed("", "reviewer"),
                outcome: "succeeded",
                model: "m1",
                session_ref: &None,
                inner_checkpoints: 2,
            }),
            json!({
                "member": "reviewer",
                "outcome": "succeeded",
                "model": "m1",
                "session_ref": null,
                "inner_checkpoints": 2,
            })
        );
        assert_eq!(
            into_value(&StepFinishedMarker {
                step_name: "check",
                member: "check",
                model: "m1",
                result: &json!({"result": "pass"}),
            }),
            json!({
                "step_name": "check",
                "member": "check",
                "model": "m1",
                "result": {"result": "pass"},
            })
        );
    }

    #[test]
    fn typed_operator_and_site_payloads_match_wire_shapes() {
        assert_eq!(
            into_value(&OperatorCommandedPayload {
                command_id: "cmd-1",
                command: "repair",
                operator: "op",
                args: RepairArgs {
                    first_seq: 4,
                    last_seq: 5,
                    terminal_seq: 3,
                    event_types: vec!["phase/entered"],
                    reason: "late",
                },
            }),
            json!({
                "command_id": "cmd-1",
                "command": "repair",
                "operator": "op",
                "args": {
                    "first_seq": 4,
                    "last_seq": 5,
                    "terminal_seq": 3,
                    "event_types": ["phase/entered"],
                    "reason": "late",
                },
            })
        );
        assert_eq!(
            into_value(&OperatorCommandedPayload {
                command_id: "cmd-2",
                command: "supersede",
                operator: "op",
                args: SupersedeArgs {
                    findings: &[7, 9],
                    by: SupersedeBy {
                        realm: None,
                        run_id: "run-2",
                        seq: 11,
                    },
                    reason: "closed",
                },
            }),
            json!({
                "command_id": "cmd-2",
                "command": "supersede",
                "operator": "op",
                "args": {
                    "findings": [7, 9],
                    "by": {"realm": null, "run_id": "run-2", "seq": 11},
                    "reason": "closed",
                },
            })
        );
        assert_eq!(
            into_value(&OperatorDispositionPayload {
                command_id: "cmd-1",
                operator: "op",
                reason: "ok",
            }),
            json!({"command_id": "cmd-1", "operator": "op", "reason": "ok"})
        );
        assert_eq!(
            into_value(&SiteBoundaryEntry {
                member: Some("reviewer"),
                boundary: "boxed",
                gate: true,
            }),
            json!({"member": "reviewer", "boundary": "boxed", "gate": true})
        );
        assert_eq!(
            into_value(&SiteProvenanceEntry {
                member: None,
                agent: "impl",
                model: "gpt",
                effort: None,
                provider: "openai",
                chain_index: 0,
            }),
            json!({
                "member": null,
                "agent": "impl",
                "model": "gpt",
                "effort": null,
                "provider": "openai",
                "chain_index": 0,
            })
        );
    }

    #[test]
    fn typed_payload_stream_folds_cleanly_through_core_readers() {
        let mut events = Vec::new();
        let mut push = |kind, payload| {
            let seq = events.len() as u64 + 1;
            let prev = events
                .last()
                .map_or(ZERO_HASH, |e: &EventEnvelope| e.event_hash.as_str())
                .to_string();
            events.push(seal(seq, &prev, kind, payload));
        };
        push(EventType::RunStarted, json!({"feature": "typed-writer"}));
        push(
            EventType::PhaseEntered,
            into_value(&PhaseEnteredPayload {
                phase: "implement",
                case: None,
                head: None,
            }),
        );
        push(
            EventType::EffectRequested,
            into_value(&EffectRequestedPayload {
                effect_id: "eff-1",
                phase: "implement",
                seat: "implement",
                idempotency_key: "typed-writer-run:3".to_string(),
                input_digest: "00".to_string(),
                gate_read: None,
            }),
        );
        push(
            EventType::EffectStarted,
            into_value(&EffectStartedPayload {
                effect_id: "eff-1",
                attempt_id: "att-1",
                driver: "codex",
            }),
        );
        push(
            EventType::EffectCheckpointed,
            into_value(&EffectCheckpointedPayload {
                effect_id: "eff-1",
                attempt_id: "att-1",
                checkpoint: &json!({"turn": 1}),
            }),
        );
        push(
            EventType::EffectSucceeded,
            into_value(&EffectSucceededPayload {
                effect_id: "eff-1",
                attempt_id: "att-1",
                result: &json!({"result": "complete"}),
                step: None,
                why: None,
            }),
        );
        push(
            EventType::TransitionDecided,
            into_value(&TransitionDecidedPayload {
                from: "implement",
                result: "complete",
                rule_id: Some("IMPL-DONE"),
                next: Some("done"),
                severity: Some(RuleSeverity::Normal),
                inputs: &Map::new(),
                problem: None,
            }),
        );
        push(
            EventType::PhaseEntered,
            into_value(&PhaseEnteredPayload {
                phase: "done",
                case: None,
                head: None,
            }),
        );
        push(EventType::RunCompleted, into_value(&RunCompletedPayload {}));

        let state = fold(&events).expect("typed writer stream folds cleanly");
        assert_eq!(state.run.status(), Status::Completed);
        assert_eq!(state.feature.as_deref(), Some("typed-writer"));
        assert_eq!(state.phase.as_deref(), Some("done"));
    }
}
