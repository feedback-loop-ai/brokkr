//! Effect replay-safety orchestration in the runtime engine (decision 0006's
//! 2026-10-11 addendum, accepted 2026-10-12, #434; decision 0140).
//!
//! This module is the engine's one home for:
//! - reading the run's pinned manifest and effect `idempotency_key` from the
//!   journal;
//! - preserving a parked `deduplicates` effect's `effect_id` and
//!   `idempotency_key` across operator `retry`;
//! - concluding single-driver attempts through `brokkr_core::replay::classify_terminal`,
//!   attaching typed `replay` evidence (`contracts/effect-replay.v1.schema.json`);
//! - checking worktree-only reach for partial side effects in single, panel,
//!   and sequence attempts.

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::fold::RunState;
use brokkr_core::realms::Boundary;
use brokkr_core::replay::{
    classify_terminal, read_replay_declaration, read_worktree_reach, AttemptReplayContext,
    ReachGap, ReplayBasis, ReplayDecision, TerminalInput, WorktreeReach,
};
use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};
use serde_json::{json, Value};
use uuid::Uuid;

use super::dispatch::site_name;
use super::payloads;
use super::refusal_after_start::{self, Entry};
use super::{
    failed_to_start, stamp_boundary, start_failure_fields, DriverRun, Engine, EngineError,
    Indeterminate, Selection, Unproven,
};

/// The run's pinned manifest as recorded on `run/started`.
pub(super) fn pinned_manifest(events: &[EventEnvelope]) -> Option<&Value> {
    events
        .iter()
        .find(|event| event.event_type == EventType::RunStarted)
        .and_then(|event| event.payload.get("manifest"))
}

/// Read a string field from the latest `effect/requested` event for `effect_id`.
pub(super) fn requested_field<'a>(
    events: &'a [EventEnvelope],
    effect_id: &str,
    field: &str,
) -> Option<&'a str> {
    events
        .iter()
        .rev()
        .find(|event| {
            event.event_type == EventType::EffectRequested
                && event.payload.get("effect_id").and_then(Value::as_str) == Some(effect_id)
        })
        .and_then(|event| event.payload.get(field).and_then(Value::as_str))
}

/// The stable `idempotency_key` journaled when `effect_id` was requested.
pub(super) fn requested_idempotency_key(
    events: &[EventEnvelope],
    effect_id: &str,
) -> Option<String> {
    requested_field(events, effect_id, "idempotency_key").map(str::to_string)
}

/// Resolve the site label for `phase` under `strategy` and `seat_body`.
pub(super) fn site_label_for(
    phase: &str,
    strategy: Option<&str>,
    seat_body: Option<&crate::bundle::SeatBody>,
) -> String {
    let case = seat_body
        .and_then(|body| body.selected(strategy))
        .and_then(|(_, case)| case);
    site_name(phase, case)
}

/// Determine the `(effect_id, idempotency_key)` for the next `effect/requested`
/// in `phase`.
///
/// Decision 0006's 2026-10-11 addendum (rulings 4 and 7): an operator `retry`
/// of a parked `deduplicates` effect reuses the parked effect's own
/// `effect_id` and `idempotency_key` so the executor's deduplication still
/// applies. Every other request mints a fresh `effect_id` and `{run_id}:{seq}`.
pub(super) fn next_effect_identity(
    events: &[EventEnvelope],
    run_id: &str,
    state: &RunState,
    phase: &str,
    seat_body: Option<&crate::bundle::SeatBody>,
) -> (String, String) {
    let label = site_label_for(phase, state.strategy_for(phase), seat_body);
    if let Some(reused) = retry_identity(events, phase, &label) {
        return reused;
    }
    let seq = state.seq + 1;
    (Uuid::new_v4().to_string(), format!("{run_id}:{seq}"))
}

fn retry_identity(
    events: &[EventEnvelope],
    phase: &str,
    site_label: &str,
) -> Option<(String, String)> {
    if !read_replay_declaration(pinned_manifest(events), site_label).is_deduplicating() {
        return None;
    }
    let mut accepted_cmd_id: Option<&str> = None;
    let mut saw_operator_retry = false;
    for event in events.iter().rev() {
        match event.event_type {
            EventType::OperatorAccepted if !saw_operator_retry => {
                accepted_cmd_id = event.payload.get("command_id").and_then(Value::as_str);
            }
            EventType::OperatorCommanded if !saw_operator_retry => {
                saw_operator_retry = is_accepted_retry(event, accepted_cmd_id);
            }
            EventType::PhaseEntered | EventType::RunStarted | EventType::TransitionDecided
                if !saw_operator_retry =>
            {
                return None;
            }
            EventType::EffectRequested if saw_operator_retry => {
                if let Some(identity) = phase_requested_identity(event, phase) {
                    return Some(identity);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_accepted_retry(event: &EventEnvelope, accepted_cmd_id: Option<&str>) -> bool {
    let Some(accepted) = accepted_cmd_id else {
        return false;
    };
    event.payload.get("command_id").and_then(Value::as_str) == Some(accepted)
        && event.payload.get("command").and_then(Value::as_str) == Some("retry")
}

fn phase_requested_identity(event: &EventEnvelope, phase: &str) -> Option<(String, String)> {
    if event.payload.get("phase").and_then(Value::as_str) != Some(phase) {
        return None;
    }
    let effect_id = event.payload.get("effect_id").and_then(Value::as_str)?;
    let key = event
        .payload
        .get("idempotency_key")
        .and_then(Value::as_str)?;
    Some((effect_id.to_string(), key.to_string()))
}

/// Check whether any panel member that ran past acceptance sits on a site
/// whose pinned reach is not proven confined to its worktree.
pub(super) fn panel_partial_side_effect_gap(
    manifest: Option<&Value>,
    seat_name: &str,
    reports: &[(String, AttemptReport)],
) -> Option<(String, ReachGap)> {
    for (member, report) in reports {
        if failed_to_start(report) {
            continue;
        }
        let site = format!("{seat_name}:{member}");
        if let WorktreeReach::BeyondWorktree(gap) = read_worktree_reach(manifest, &site) {
            return Some((member.clone(), gap));
        }
    }
    None
}

/// Site labels of panel members under `prefix` that ran past acceptance.
pub(super) fn panel_executed_sites(
    prefix: &str,
    reports: &[(String, AttemptReport)],
) -> Vec<String> {
    reports
        .iter()
        .filter(|(_, report)| !failed_to_start(report))
        .map(|(member, _)| format!("{prefix}:{member}"))
        .collect()
}

/// Check whether any executed site in a sequence sits beyond its worktree.
pub(super) fn sequence_partial_side_effect_gap(
    manifest: Option<&Value>,
    executed_sites: &[String],
) -> Option<(String, ReachGap)> {
    for site in executed_sites {
        if let WorktreeReach::BeyondWorktree(gap) = read_worktree_reach(manifest, site) {
            return Some((site.clone(), gap));
        }
    }
    None
}

/// Stamp a typed [`ReplayBasis`] onto an event payload (`effect-replay/v1`).
pub(super) fn attach_replay_basis(payload: &mut Value, basis: &ReplayBasis) {
    payload["replay"] = serde_json::to_value(basis).expect("ReplayBasis serializes");
}

/// Classify the replay basis for a non-deduplicating `Indeterminate` terminal
/// (panel or sequence step): unresolved cleanup stands first (#403 / ruling 5),
/// then transport-limit violation (decision 0079 ruling 3), otherwise an
/// uncertain outcome on a non-deduplicating site (decision 0140 rulings 2 & 4).
pub(super) fn indeterminate_replay_basis(
    unproven: &Unproven,
    transport_limit_exceeded: bool,
) -> ReplayBasis {
    if !matches!(unproven, Unproven::Proven) {
        ReplayBasis::CleanupUnresolved
    } else if transport_limit_exceeded {
        ReplayBasis::TransportLimitExceeded
    } else {
        ReplayBasis::UncertainOutcomeUndeclared
    }
}

/// Extract the byte-exact `idempotency_key` that `conclude_single_succeeded`
/// stamped onto a held `effect/succeeded` payload for `attempt_id`.
pub(super) fn held_echoed_key(payload: &Value, attempt_id: &str) -> Option<String> {
    match ReplayBasis::read(payload) {
        Ok(Some(ReplayBasis::DeduplicatedSucceeded {
            idempotency_key,
            delivering_attempt_id,
            ..
        })) if delivering_attempt_id == attempt_id => Some(idempotency_key),
        _ => None,
    }
}

/// Classify a held terminal result that the seat-record fence refused after
/// lock contention cleared using the same refused-result rules as uncontended
/// appends: composite seats (`executed_sites` non-empty) check pinned reach
/// across every actual executed step/member site, and single seats run through
/// [`classify_terminal`] with [`TerminalInput::Refused`] (preserving bounded
/// `deduplicated_replay` retry with `received.status = "refused"` when a
/// pinned `deduplicates` single `exec` echoed its key with settled cleanup).
pub(super) fn refused_held_outcome(
    events: &[EventEnvelope],
    site: &str,
    executed_sites: &[String],
    [effect_id, attempt_id]: [&str; 2],
    accepted_idempotency_key: Option<&str>,
    reason: String,
) -> (EventType, Value) {
    if !executed_sites.is_empty() {
        return sites_reach_terminal(events, executed_sites, [effect_id, attempt_id], reason);
    }
    let manifest = pinned_manifest(events);
    let idempotency_key = requested_idempotency_key(events, effect_id);
    let ctx = AttemptReplayContext {
        declaration: read_replay_declaration(manifest, site),
        idempotency_key: idempotency_key.as_deref(),
        attempt_id,
        cleanup_settled: true,
        accepted_idempotency_key,
        start_failure: false,
        transport_limit_exceeded: false,
        reach: read_worktree_reach(manifest, site),
    };
    let decision = classify_terminal(&ctx, TerminalInput::Refused { reason });
    decision_terminal(effect_id, attempt_id, Unproven::Proven, decision)
}

/// Gate a restarted brokered `Closed` failure through the worktree-reach check:
/// allows `effect/failed` (`worktree_only_failure`) only when every executed
/// site in `sites` is proven worktree-only; otherwise parks
/// `effect/indeterminate` (`partial_side_effect_beyond_worktree`).
pub(super) fn restarted_failure_terminal(
    events: &[EventEnvelope],
    sites: &[String],
    ids: [&str; 2],
    failure: String,
) -> (EventType, Value) {
    sites_reach_terminal(events, sites, ids, failure)
}

fn sites_reach_terminal(
    events: &[EventEnvelope],
    sites: &[String],
    [effect_id, attempt_id]: [&str; 2],
    failure: String,
) -> (EventType, Value) {
    if let Some((site, gap)) = sequence_partial_side_effect_gap(pinned_manifest(events), sites) {
        let reason = format!(
            "{failure}; site '{site}' reach is not proven to be its worktree ({gap}), \
             so automatic retry is refused to avoid repeating external side effects"
        );
        let mut payload = payloads::effect_indeterminate(effect_id, attempt_id, &reason);
        attach_replay_basis(
            &mut payload,
            &ReplayBasis::PartialSideEffectBeyondWorktree { gap },
        );
        return (EventType::EffectIndeterminate, payload);
    }
    let mut payload = payloads::effect_failed(effect_id, attempt_id, &failure);
    attach_replay_basis(&mut payload, &ReplayBasis::WorktreeOnlyFailure);
    (EventType::EffectFailed, payload)
}

fn decision_terminal(
    effect_id: &str,
    attempt_id: &str,
    unproven: Unproven,
    decision: ReplayDecision,
) -> (EventType, Value) {
    match decision {
        ReplayDecision::RetryableFailed { error, basis } => {
            let mut payload = payloads::effect_failed(effect_id, attempt_id, &error);
            attach_replay_basis(&mut payload, &basis);
            (EventType::EffectFailed, payload)
        }
        ReplayDecision::ParkIndeterminate { reason, basis } => {
            let mut payload = json!(Indeterminate {
                effect_id,
                attempt_id,
                reason,
                unproven,
            });
            attach_replay_basis(&mut payload, &basis);
            (EventType::EffectIndeterminate, payload)
        }
    }
}

/// Identity and journal context for concluding a single-driver attempt.
#[derive(Clone, Copy)]
pub(super) struct SingleTarget<'a> {
    pub(super) events: &'a [EventEnvelope],
    pub(super) site_label: &'a str,
    pub(super) effect_id: &'a str,
    pub(super) attempt_id: &'a str,
    pub(super) boundary: Option<Boundary>,
}

impl Engine {
    /// Conclude a single-driver attempt with its terminal effect event,
    /// applying the ruled replay-safety matrix (decision 0006's 2026-10-11
    /// addendum, rulings 2, 4, and 5; decision 0140).
    pub(super) fn conclude_single_at(
        &mut self,
        target: SingleTarget<'_>,
        run: DriverRun,
        selection: &Selection,
    ) -> Result<(), EngineError> {
        self.attempt.active_sites.clear();
        self.attempt.usage.seat(target.attempt_id, &run);
        let report = match run {
            DriverRun::SpawnFailed(error) => {
                return self.conclude_spawn_failed(target, error, selection);
            }
            DriverRun::Ran(report) => report,
        };
        let manifest = pinned_manifest(target.events);
        let declaration = read_replay_declaration(manifest, target.site_label);
        let reach = read_worktree_reach(manifest, target.site_label);
        let idempotency_key = requested_idempotency_key(target.events, target.effect_id);
        let start_failure = failed_to_start(&report);
        let unproven = Unproven::seat(&report);
        let outcome = report.settled_outcome();
        let cleanup_settled = matches!(report.cleanup, Cleanup::Settled);
        let accepted_key = report.accepted_idempotency_key.clone();
        let transport_limit_exceeded = report.transport_limit_exceeded;
        let refusal_after_start = Entry::from_report(None, &report);
        self.attempt.stderr.active = Some(report.stderr);

        let ctx = AttemptReplayContext {
            declaration,
            idempotency_key: idempotency_key.as_deref(),
            attempt_id: target.attempt_id,
            cleanup_settled,
            accepted_idempotency_key: accepted_key.as_deref(),
            start_failure,
            transport_limit_exceeded,
            reach,
        };
        match outcome {
            AttemptOutcome::Succeeded { result } => self.conclude_single_succeeded(
                target,
                stamp_boundary(result, target.boundary),
                &ctx,
                selection,
            ),
            AttemptOutcome::Failed { error } => {
                let engine_refused_success = report.refused.is_some()
                    && matches!(report.outcome, AttemptOutcome::Succeeded { .. });
                let input = if engine_refused_success {
                    TerminalInput::Refused { reason: error }
                } else {
                    TerminalInput::Failed { error }
                };
                let meta = SingleTerminalMeta {
                    effect_id: target.effect_id,
                    attempt_id: target.attempt_id,
                    selection,
                    refusal: report.refusal.as_deref(),
                    unproven,
                    start_failure,
                    refusal_after_start,
                };
                self.conclude_single_non_succeeded(meta, classify_terminal(&ctx, input))
            }
            AttemptOutcome::Indeterminate { reason } => {
                let meta = SingleTerminalMeta {
                    effect_id: target.effect_id,
                    attempt_id: target.attempt_id,
                    selection,
                    refusal: report.refusal.as_deref(),
                    unproven,
                    start_failure: false,
                    refusal_after_start: None,
                };
                self.conclude_single_non_succeeded(
                    meta,
                    classify_terminal(&ctx, TerminalInput::Indeterminate { reason }),
                )
            }
        }
    }

    fn conclude_spawn_failed(
        &mut self,
        target: SingleTarget<'_>,
        error: String,
        selection: &Selection,
    ) -> Result<(), EngineError> {
        let mut payload = payloads::effect_failed(target.effect_id, target.attempt_id, &error);
        start_failure_fields(&mut payload, selection, vec![None]);
        attach_replay_basis(&mut payload, &ReplayBasis::PreSessionRefusal);
        self.append(
            EventType::EffectFailed,
            payload,
            Some(target.attempt_id.to_string()),
        )
        .map(drop)
    }

    #[cfg(test)]
    pub(super) fn conclude_single(
        &mut self,
        effect_id: &str,
        attempt_id: &str,
        run: DriverRun,
        selection: &Selection,
        boundary: Option<Boundary>,
    ) -> Result<(), EngineError> {
        let events = self.store.load(&self.run_id).unwrap_or_default();
        let site = requested_field(&events, effect_id, "seat")
            .unwrap_or("")
            .to_string();
        self.conclude_single_at(
            SingleTarget {
                events: &events,
                site_label: &site,
                effect_id,
                attempt_id,
                boundary,
            },
            run,
            selection,
        )
    }

    #[cfg(test)]
    pub(super) fn append_succeeded(
        &mut self,
        effect_id: &str,
        attempt_id: &str,
        result: Value,
        failed: impl FnOnce(String) -> Value,
    ) -> Result<(), EngineError> {
        self.append_succeeded_under_fence(
            json!({"effect_id": effect_id, "attempt_id": attempt_id, "result": result}),
            attempt_id,
            |engine, refusal| {
                engine
                    .append(
                        EventType::EffectFailed,
                        failed(refusal.to_string()),
                        Some(attempt_id.to_string()),
                    )
                    .map(|_| ())
            },
        )
    }

    fn conclude_single_succeeded(
        &mut self,
        target: SingleTarget<'_>,
        result: Value,
        ctx: &AttemptReplayContext<'_>,
        selection: &Selection,
    ) -> Result<(), EngineError> {
        let mut payload = payloads::effect_succeeded(target.effect_id, target.attempt_id, &result);
        // Non-adopting runs omit `replay` so golden witnesses remain byte-identical.
        if ctx.declaration.is_deduplicating() {
            if let Some(key) = ctx
                .idempotency_key
                .filter(|k| ctx.accepted_idempotency_key == Some(*k))
            {
                attach_replay_basis(
                    &mut payload,
                    &ReplayBasis::DeduplicatedSucceeded {
                        declaration: ctx.declaration,
                        idempotency_key: key.to_string(),
                        delivering_attempt_id: target.attempt_id.to_string(),
                    },
                );
            }
        }
        self.append_succeeded_under_fence(payload, target.attempt_id, |engine, refusal| {
            let meta = SingleTerminalMeta {
                effect_id: target.effect_id,
                attempt_id: target.attempt_id,
                selection,
                refusal: None,
                unproven: Unproven::Proven,
                start_failure: false,
                refusal_after_start: None,
            };
            engine.conclude_single_non_succeeded(
                meta,
                classify_terminal(
                    ctx,
                    TerminalInput::Refused {
                        reason: refusal.to_string(),
                    },
                ),
            )
        })
    }

    fn conclude_single_non_succeeded(
        &mut self,
        meta: SingleTerminalMeta<'_>,
        decision: ReplayDecision,
    ) -> Result<(), EngineError> {
        let (event_type, mut payload) =
            decision_terminal(meta.effect_id, meta.attempt_id, meta.unproven, decision);
        if event_type == EventType::EffectFailed {
            refusal_after_start::record(&mut payload, meta.refusal_after_start.as_slice());
        }
        if event_type == EventType::EffectFailed && meta.start_failure {
            start_failure_fields(&mut payload, meta.selection, vec![None]);
            self.rate_limit_terminal(meta.effect_id, payload, meta.refusal)?
                .journal(self, meta.attempt_id)
        } else {
            self.append(event_type, payload, Some(meta.attempt_id.to_string()))
                .map(drop)
        }
    }
}

struct SingleTerminalMeta<'a> {
    effect_id: &'a str,
    attempt_id: &'a str,
    selection: &'a Selection,
    refusal: Option<&'a brokkr_protocol::PreSessionRefusal>,
    unproven: Unproven,
    start_failure: bool,
    refusal_after_start: Option<Entry>,
}

#[cfg(test)]
pub(super) mod tests;

#[cfg(test)]
pub(super) fn test_report(outcome: AttemptOutcome, stderr: &str) -> AttemptReport {
    AttemptReport {
        refusal: None,
        outcome,
        refused: None,
        cleanup: Cleanup::Settled,
        session_ref: None,
        checkpoints: vec![json!({"step":"inner"})],
        stderr: stderr.into(),
        accepted: true,
        accepted_idempotency_key: None,
        transport_limit_exceeded: false,
        deadline_killed: false,
        usage: None,
    }
}
