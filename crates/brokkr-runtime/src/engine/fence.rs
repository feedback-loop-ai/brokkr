//! The engine's fenced append (decision 0029): what the engine decides on
//! a fold lands only on the head that fold was taken from.
//!
//! Every turn the engine folds the journal, decides, and appends. The
//! fold's tip is the fence [`tip_of`] arms, and each event the turn
//! appends moves it to that event, so a turn's events chain onto one
//! another and onto nothing a peer wrote in between. A peer's append —
//! a second engine on a fresh process, `conclude`, an operator's stop
//! between effects — takes the head away: nothing is written, and the
//! turn ends in [`EngineError::JournalMoved`] rather than folding again.
//!
//! An attempt's opening disarms it. From `effect/started` until the next
//! fold, what the engine appends is the open attempt's own record — its
//! checkpoints, its outcome, the markers of its members and steps — which
//! the process holding the attempt writes on the seat's report, not on a
//! fold, and which `fold` reads back after the one peer that may lawfully
//! write mid-attempt: an operator stop riding the attempt to its boundary.
//!
//! The disarmed window is why the store, not the fence, holds the last
//! rule (#440): inside every append's transaction a non-annotation event
//! is refused once the run has reached a terminal event. A driver that was
//! still working when its run was concluded therefore meets
//! [`StoreError::AfterTerminal`] at its next write and ends in
//! [`EngineError::ConcludedBeneath`], writing nothing more and folding no
//! further, instead of leaving an event after `run/stopped`.

use brokkr_core::envelope::EventType;
use brokkr_core::park::ParkCause;
use brokkr_core::EventEnvelope;
use brokkr_store::{QueueRefusal, StoreError};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{checkpoints, contention, cooldown, Engine, EngineError};

#[cfg(test)]
pub(super) mod tests;

/// The one field a settlement reads of the terminal it replaces, parsed
/// once into its type rather than read by key (fix round 0106b1r9, E5).
#[derive(Debug, serde::Deserialize)]
struct Settled {
    effect_id: String,
}

impl Settled {
    /// The effect `terminal` closes; one that names none is the engine's
    /// own broken invariant, for every terminal it builds names its effect.
    fn of(terminal: &Value) -> Result<Settled, EngineError> {
        serde::Deserialize::deserialize(terminal).map_err(|error| {
            EngineError::Invariant("append", format!("a terminal names no effect: {error}"))
        })
    }
}

/// The settlement of an attempt whose terminal the store refused for a wait
/// row it did not write (fix round 0106b1r6, D3): `effect/indeterminate`,
/// naming the refusal, carrying no wait, and marked `wait_unwritten`
/// (`provider-wait/v2`), so a replay that finds no park after it, the
/// park's append refused or the engine stopped between the two, parks with
/// the cause the live path gives (fix round 0106b1r10, H4). One type writes
/// it and reads it back.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct UnwrittenWait {
    effect_id: String,
    attempt_id: Option<String>,
    reason: String,
    wait_unwritten: bool,
}

/// The cause a replay parks with where `event` settles an unwritten wait:
/// the engine's own refusal, its detail the event's reason, as
/// [`cooldown::park_of`] gives it live. `None` for any other settlement.
pub(super) fn unwritten_cause(event: &EventEnvelope) -> Option<ParkCause> {
    let settled = UnwrittenWait::deserialize(&event.payload).ok()?;
    settled
        .wait_unwritten
        .then(|| ParkCause::ruled(None, settled.reason))
}

/// What a fold that read `events` lets the engine append on: the cause
/// its next event names, and the head that event must still find.
pub(super) fn tip_of(events: &[EventEnvelope]) -> (Option<String>, Option<(u64, String)>) {
    let tip = events.last();
    (
        tip.map(|event| event.event_id.clone()),
        tip.map(|event| (event.seq, event.event_hash.clone())),
    )
}

impl Engine {
    /// Append one event, onto the fenced head while one is armed. An
    /// attempt's settlement — its terminal event, and the checkpoints the
    /// engine journals with it once the seat has stopped — is given
    /// [`checkpoints::SETTLING_PATIENCES`] against a peer's lock, so the
    /// attempt's real outcome lands when the lock lets go in time; every
    /// other event gets one patience (#394). A terminal event the lock
    /// outlasts is held for the lawful end.
    ///
    /// A terminal event's cool-downs are derived from that event's own
    /// `waits` HERE, the one place that appends it, and the store writes
    /// them with it in one transaction (decision 0103 ruling 2(a), slice
    /// 4d1). The held outcome's payload is the same record, so its landing
    /// derives the same rows.
    pub(super) fn append_raw(
        &mut self,
        event_type: EventType,
        payload: Value,
        attempt_id: Option<String>,
    ) -> Result<EventEnvelope, EngineError> {
        self.append_clear_of(event_type, payload, attempt_id, &[])
    }

    /// Journal an attempt's `effect/started`, admitted over `launched`,
    /// every route a retry launches (fix round 0106b1r15, R1): `true` once
    /// it is journaled, and the launch follows it. `false` where one of
    /// them stands as the start would be journaled: nothing was written,
    /// the observation spans armed for it are abandoned and its covering
    /// cleared, and the turn ends with the run
    /// at its effect, whose next turn's wait reads those routes with its
    /// own, so it waits rather than probing again at once (fix round
    /// 0106b1r14, R1). No other read decides a retry's start: the wait's
    /// re-read only sends it here.
    pub(super) fn start_admitted(
        &mut self,
        started: Value,
        attempt_id: &str,
        launched: &[(String, String)],
    ) -> Result<bool, EngineError> {
        #[cfg(test)]
        tests::before_start();
        let routes: Vec<(&str, &str)> = (launched.iter())
            .map(|(provider, route)| (provider.as_str(), route.as_str()))
            .collect();
        let attempt = Some(attempt_id.to_string());
        match self.append_clear_of(EventType::EffectStarted, started, attempt, &routes) {
            Ok(_) => {
                #[cfg(test)]
                tests::after_start();
                self.cooldown.fenced.clear();
                self.cooldown.fenced_charge = Default::default();
                Ok(true)
            }
            Err(EngineError::Store(StoreError::Queue(QueueRefusal::StartHeld(_)))) => {
                // No start is journaled, so no terminal follows it: the
                // spans armed for it are spent (decision 0106 ruling 2).
                self.attempt.spans.abandon();
                self.attempt.covering = None;
                self.cooldown.fenced = launched.to_vec();
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// [`Engine::append_raw`], admitted only where none of `routes` stands:
    /// a retry's `effect/started` over the routes its waits cooled, judged
    /// with them all in the transaction that journals it
    /// ([`brokkr_store::Store::append_clear`]), so its launch follows one
    /// decision serialized with every probe hold's write (fix round
    /// 0106b1r14, R1). With no route, it is the plain append.
    pub(super) fn append_clear_of(
        &mut self,
        event_type: EventType,
        payload: Value,
        attempt_id: Option<String>,
        routes: &[(&str, &str)],
    ) -> Result<EventEnvelope, EngineError> {
        // An ending of the attempt concluding carries its usage (decision
        // 0112 ruling 3), so a held outcome holds it too.
        let payload = self
            .attempt
            .usage
            .stamp(event_type, attempt_id.as_deref(), payload);
        let now = (!routes.is_empty()).then(|| self.now());
        let terminal = matches!(
            event_type,
            EventType::EffectSucceeded | EventType::EffectFailed | EventType::EffectIndeterminate
        );
        let patiences = if terminal || event_type == EventType::EffectCheckpointed {
            checkpoints::SETTLING_PATIENCES
        } else {
            1
        };
        let cooling = cooldown::cooldown_rows(event_type, &payload);
        let fence = self.fence.head.clone();
        #[cfg(test)]
        tests::peer_between(event_type);
        let ask = super::journal::FencedAppendAsk {
            run_id: &self.run_id,
            expected_head: fence.as_ref().map(|(seq, hash)| (*seq, hash.as_str())),
            event_type,
            payload: &payload,
            causation_id: self.fence.current_cause.as_deref(),
            attempt_id: attempt_id.as_deref(),
            clear_at: now,
            routes,
            cooling: &cooling,
        };
        let landed = match Self::append_fenced_with_retry(&mut self.store, &ask, patiences) {
            Ok(landed) => landed,
            Err(err) => {
                return self.resolve_append_error(err, event_type, payload, attempt_id, terminal);
            }
        };
        let envelope = landed.envelope;
        if terminal {
            self.attempt
                .landed(event_type, envelope.attempt_id.as_deref(), &mut self.stderr);
        }
        self.fence.advance(&envelope, event_type);
        // On decoupled ports, apply route cooldowns in a separate idempotent
        // step AFTER the event committed so contention on `apply_cooldowns`
        // retries ONLY cooldown persistence and never duplicates a terminal event.
        let port_applied = if !cooling.is_empty() {
            self.apply_port_cooldowns(&envelope, patiences)?
        } else {
            None
        };
        // A held wait this drive journaled ends the drive at its next turn
        // (decision 0106 ruling 2): a later drive meeting it before its end
        // is a resume, and refuses. Only an active held row in the store marks
        // it, never the rows asked for: one whose end passed before the event's
        // stamp is not written (fix round 0106b1r10, H4). On decoupled ports,
        // distinguish rows newly inserted by this call (`Written`) from rows
        // already materialized for this terminal (`AlreadyMaterialized`).
        if terminal {
            match port_applied {
                Some(applied) if applied.newly_inserted_held > 0 => {
                    self.cooldown.held = cooldown::HeldDrive::Written;
                }
                Some(applied) if applied.active_held > 0 => {
                    self.cooldown.held = cooldown::HeldDrive::AlreadyMaterialized;
                }
                Some(_) => {}
                None if landed.held_rows > 0 => {
                    self.cooldown.held = cooldown::HeldDrive::Written;
                }
                None => {}
            }
        }
        Ok(envelope)
    }

    pub(super) fn append_fenced_with_retry(
        store: &mut super::EngineStore,
        ask: &super::journal::FencedAppendAsk<'_>,
        patiences: u32,
    ) -> Result<brokkr_store::Landed, StoreError> {
        let mut appended = checkpoints::within_patiences(patiences, || store.append_fenced(ask));
        if matches!(appended, Err(StoreError::FencedAppendRolledBack { .. })) {
            // The fencing transaction rolled back both event and projection:
            // nothing landed. Keep `active_sites`, `stderr`, and `fence.head`
            // intact and retry once before surfacing any remaining error.
            appended = checkpoints::within_patiences(patiences, || store.append_fenced(ask));
        }
        match appended {
            Ok(landed) => Ok(landed),
            Err(StoreError::FencedAppendLanded { envelope, .. }) => Ok(brokkr_store::Landed {
                envelope: *envelope,
                held_rows: 0,
            }),
            Err(err) => Err(err),
        }
    }

    fn apply_port_cooldowns(
        &self,
        envelope: &EventEnvelope,
        patiences: u32,
    ) -> Result<Option<brokkr_store::ports::CooldownApply>, EngineError> {
        let Some(journal) = self.store.ports_journal() else {
            return Ok(None);
        };
        let applied = checkpoints::within_patiences(patiences, || {
            journal.apply_cooldowns_counted(&self.run_id, std::slice::from_ref(envelope))
        });
        let applied = applied?;
        let cleared = checkpoints::within_patiences(patiences, || {
            journal
                .coordination()
                .clear_cooldown_pending(&self.run_id, envelope.seq)
        });
        cleared?;
        Ok(Some(applied))
    }

    fn resolve_append_error(
        &mut self,
        err: StoreError,
        event_type: EventType,
        payload: Value,
        attempt_id: Option<String>,
        terminal: bool,
    ) -> Result<EventEnvelope, EngineError> {
        match err {
            lag @ StoreError::ProjectionLag { .. } => {
                // On split backends the event already committed to the event log
                // (and any route cooldowns were applied in `append_fenced`); only
                // the disposable projection lagged. Disarm the fence and surface
                // the lag without retrying or holding an already-landed terminal.
                if terminal {
                    self.attempt
                        .landed(event_type, attempt_id.as_deref(), &mut self.stderr);
                }
                self.fence.head = None;
                Err(lag.into())
            }
            contended if terminal && contended.is_contention() => {
                self.attempt.held_outcome = Some(contention::HeldOutcome {
                    event_type,
                    payload,
                    attempt_id,
                    stderr: self.attempt.stderr.active.take(),
                    executed_sites: std::mem::take(&mut self.attempt.active_sites),
                });
                Err(contended.into())
            }
            contended if contended.is_contention() => {
                self.attempt.stderr.keep_contended(attempt_id);
                Err(contended.into())
            }
            // The run was concluded beneath this driver: its report cannot
            // be journaled, and the conclusion already closed the attempt
            // indeterminate. End here, without retrying or folding again.
            error @ StoreError::AfterTerminal { .. } => {
                Err(EngineError::concluded_beneath(error, attempt_id.as_deref()))
            }
            // A held or cooling row the store did not write rolled the
            // terminal back with it (fix round 0106b1r6, D3): no wait is
            // journaled that the store does not hold. Only a terminal carries
            // rows, so only a terminal meets this.
            StoreError::Queue(refusal @ QueueRefusal::CooldownRowUnwritten(_)) => {
                let effect = Settled::of(&payload)?;
                self.unwritten_wait(&effect.effect_id, attempt_id, refusal)
            }
            error => Err(self.journal_append_error(error)),
        }
    }

    fn journal_append_error(&self, error: StoreError) -> EngineError {
        match error {
            StoreError::HeadMoved {
                expected_seq,
                found_seq,
            } => EngineError::JournalMoved {
                run_id: self.run_id.clone(),
                expected_seq,
                found_seq,
            },
            error => error.into(),
        }
    }

    /// Atomically append a batch of events of `event_type` in one fenced
    /// transaction (decision 0029, decision 0147). On head movement
    /// or any refusal, zero events land and the fence is left unchanged.
    pub(super) fn append_fenced_batch(
        &mut self,
        event_type: EventType,
        payloads: &[Value],
    ) -> Result<Vec<EventEnvelope>, EngineError> {
        let fence = self.fence.head.clone();
        if let Some(hook) = self.approvals.seams.before_consume.take() {
            hook();
        }
        let appended = checkpoints::within_patiences(1, || {
            let expected = fence.as_ref().map(|(seq, hash)| (*seq, hash.as_str()));
            self.store.append_envelopes_if_head(
                &self.run_id,
                expected,
                (event_type, payloads),
                self.fence.current_cause.clone(),
            )
        });
        // Invariant: `append_fenced_batch` only writes `OperatorCommanded`
        // (lawful after terminal per
        // `fold::tests::lawful_after_terminal_is_the_relations_terminal_column`),
        // so `StoreError::AfterTerminal` is unreachable here and any concurrent
        // stop surfaces as `StoreError::HeadMoved`.
        let landed = appended.map_err(|error| {
            if error.is_contention() {
                self.attempt.stderr.keep_contended(None);
            }
            self.journal_append_error(error)
        })?;
        // Invariant: `enforce_approval_gate` only calls this with
        // `consume_quorum`'s output. See `approver_and_gate_rule_validation`
        // and `distinct_approver_quorum_deduplicates_and_consumes_exact_required_count`.
        let last = landed.last().expect("fenced batch is non-empty");
        self.fence.current_cause = Some(last.event_id.clone());
        self.fence.head = fence.map(|_| (last.seq, last.event_hash.clone()));
        Ok(landed)
    }

    /// Settle the attempt whose terminal the store refused for a wait row
    /// it did not write: `effect/indeterminate`, naming the refusal and
    /// carrying no wait, so it never runs on as if the wait were held (fix
    /// round 0106b1r6, D3). The run then parks through the one
    /// [`cooldown::park_of`], as a probe round the table did not write
    /// parks: ruled, the engine's own refusal (fix round 0106b1r9, E4).
    fn unwritten_wait(
        &mut self,
        effect_id: &str,
        attempt_id: Option<String>,
        refusal: QueueRefusal,
    ) -> Result<EventEnvelope, EngineError> {
        let error = cooldown::CooldownError::WaitUnwritten(Box::new(refusal));
        let settled = UnwrittenWait {
            effect_id: effect_id.to_string(),
            attempt_id: attempt_id.clone(),
            reason: error.to_string(),
            wait_unwritten: true,
        };
        let envelope =
            self.append_raw(EventType::EffectIndeterminate, json!(settled), attempt_id)?;
        self.park(&cooldown::park_of(&error))?;
        Ok(envelope)
    }
}
