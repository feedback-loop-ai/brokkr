//! Settlement of a drive turn that lost the journal lock.

use super::{effect_replay, DriveEnd, Engine, EngineError, Park};
use brokkr_core::envelope::EventType;
use brokkr_core::park::ParkCause;
use brokkr_store::StoreError;
use serde_json::Value;

/// Classification of how a contended drive turn should settle an in-flight
/// attempt or park the run (`#288`, decision 0135).
enum ContentionStep {
    LandHeld {
        held: HeldOutcome,
        effect_id: String,
        attempt_id: String,
        seat: String,
    },
    SettleIndeterminate {
        attempt_id: String,
        payload: Value,
    },
    ReadyToPark,
    Unparkable,
}

impl ContentionStep {
    /// Decide the recovery step for a contended drive turn given the latest
    /// folded `state`, any `held` terminal outcome, and the formatted `reason`.
    fn decide(
        state: &brokkr_core::fold::RunState,
        held: Option<HeldOutcome>,
        reason: &str,
    ) -> Self {
        match &state.run {
            brokkr_core::fold::Run::Running(brokkr_core::fold::Cursor::EffectInFlight {
                effect_id,
                attempt_id,
                seat,
                ..
            }) => match held.filter(|h| h.attempt_id.as_ref() == Some(attempt_id)) {
                Some(held) => Self::LandHeld {
                    held,
                    effect_id: effect_id.clone(),
                    attempt_id: attempt_id.clone(),
                    seat: seat.clone(),
                },
                None => Self::SettleIndeterminate {
                    attempt_id: attempt_id.clone(),
                    payload: super::payloads::effect_indeterminate(effect_id, attempt_id, reason),
                },
            },
            brokkr_core::fold::Run::Running(
                brokkr_core::fold::Cursor::Park { .. }
                | brokkr_core::fold::Cursor::ExecuteEffect { .. },
            ) => Self::ReadyToPark,
            _ => Self::Unparkable,
        }
    }
}

/// Evidence held by one contended turn, spent against the latest fold.
pub(super) struct Contention {
    error: EngineError,
    reason: String,
    held: Option<HeldOutcome>,
    kept_stderr: Option<(String, String)>,
}

impl Contention {
    /// An engine that meets contention on the shared journal ends
    /// lawfully or not at all — it never dies of it.
    ///
    /// [`StoreError::Contended`] is the store saying it waited its whole
    /// patience for a peer's write lock and wrote nothing. That is an
    /// accident of timing, not a verdict: the same call made later is
    /// the same call. Every other error — including the fenced-append
    /// refusals, which are verdicts — leaves here exactly as it arrived.
    ///
    /// Where the fold admits a park, the contention is SAID, in the
    /// journal, in the run's own words: `run/parked` naming the lock it
    /// lost. `brokkr_core::fold` admits `run/parked` at exactly two
    /// cursors, so where it does not, this returns the typed contention
    /// instead of forging an event the fold would refuse — an engine
    /// that ends on contention must leave a journal that still folds.
    /// Either way the run is intact and `brokkr resume` picks it up:
    /// nothing was written, so nothing was lost.
    ///
    /// An attempt still open here has stopped — its seat has ended, and
    /// its settlement could not land within
    /// [`super::checkpoints::SETTLING_PATIENCES`] (#394). When the engine holds
    /// the attempt's terminal event, that real outcome is tried again,
    /// with the same patiences; once it lands the lock has let go, and
    /// `None` says the drive goes on. Otherwise the attempt is settled
    /// now, `effect/indeterminate` naming the lock and given the same
    /// patiences, so the park that follows is lawful and the next resume
    /// finds the attempt settled. A lock that outlasts this too leaves
    /// nothing writable: the contention is handed back with the attempt
    /// open, and the next resume settles it as restarted. A stop riding
    /// the attempt keeps its own ending, and the contention is handed
    /// back.
    pub(super) fn recover(
        engine: &mut Engine,
        error: EngineError,
    ) -> Result<Option<DriveEnd>, EngineError> {
        let kept_stderr = engine.attempt.stderr.take_contended();
        let Some(store_error) = error.contention() else {
            return Err(error);
        };
        let reason = format!("journal contention: {store_error}");
        let recovery = Self {
            error,
            reason,
            held: engine.attempt.held_outcome.take(),
            kept_stderr,
        };
        recovery.settle(engine)
    }

    fn settle(self, engine: &mut Engine) -> Result<Option<DriveEnd>, EngineError> {
        let Self {
            error,
            reason,
            held,
            kept_stderr,
        } = self;
        let mut state = engine.replay.caught_up(&mut engine.store, &engine.run_id)?;
        match ContentionStep::decide(&state, held, &reason) {
            ContentionStep::LandHeld {
                held,
                effect_id,
                attempt_id,
                seat,
            } => {
                engine.fence.arm_from(&engine.replay.events);
                held.land(
                    engine,
                    &seat,
                    state.strategy_for(&seat),
                    &effect_id,
                    &attempt_id,
                )?;
                return Ok(None);
            }
            ContentionStep::SettleIndeterminate {
                attempt_id,
                payload,
            } => {
                engine.fence.arm_from(&engine.replay.events);
                let stderr = kept_stderr
                    .filter(|(id, _)| id == &attempt_id)
                    .map(|(_, stderr)| stderr);
                engine.with_attempt_stderr(stderr, |engine| {
                    engine.append(EventType::EffectIndeterminate, payload, Some(attempt_id))
                })?;
                state = engine.replay.caught_up(&mut engine.store, &engine.run_id)?;
                if !matches!(
                    ContentionStep::decide(&state, None, &reason),
                    ContentionStep::ReadyToPark
                ) {
                    return Err(error);
                }
            }
            ContentionStep::ReadyToPark => {}
            ContentionStep::Unparkable => return Err(error),
        }
        engine.fence.arm_from(&engine.replay.events);
        let retryable = engine.contention_retryable(&state);
        let cause = ParkCause::infrastructure(retryable, reason.clone());
        engine.park(&Park::new(reason, cause))?;
        let state = engine.replay.caught_up(&mut engine.store, &engine.run_id)?;
        Ok(Some(DriveEnd {
            state,
            gaps: Vec::new(),
        }))
    }
}

/// An attempt's terminal event that a peer's lock kept out of the journal
/// through all [`super::checkpoints::SETTLING_PATIENCES`]. The engine carries it to
/// its lawful end, whose window is spent on this real outcome rather than
/// on an indeterminate naming the lock.
pub(super) struct HeldOutcome {
    pub(super) event_type: EventType,
    pub(super) payload: Value,
    pub(super) attempt_id: Option<String>,
    pub(super) stderr: Option<String>,
    /// Site labels that ran past acceptance in a composite attempt (sequence
    /// steps or panel members); empty for single-driver seats.
    pub(super) executed_sites: Vec<String>,
}

impl HeldOutcome {
    /// Journal the attempt's held outcome through the per-member path a
    /// terminal the lock never held takes (fix round 0109a1r8, M5). A
    /// result the fence still refuses passes through the unified replay
    /// refusal classifier: composite seats check every actual executed site,
    /// and single seats preserve `worktree_only_failure` or pinned
    /// `deduplicated_replay` (`received.status = "refused"`), parking all
    /// others as `effect/indeterminate` with `replay` evidence.
    fn land(
        self,
        engine: &mut Engine,
        seat: &str,
        strategy: Option<&str>,
        effect_id: &str,
        attempt_id: &str,
    ) -> Result<(), EngineError> {
        let held_attempt_id = self.attempt_id.clone();
        let accepted_key = effect_replay::held_echoed_key(&self.payload, attempt_id);
        let executed_sites = self.executed_sites;
        engine
            .with_attempt_stderr(self.stderr, |engine| {
                match engine.append_settled(self.event_type, self.payload, self.attempt_id) {
                    Err(EngineError::Store(StoreError::SeatRecord(refusal))) => {
                        let reason = format!(
                            "the journal refused the result a peer's lock had held back: {refusal}"
                        );
                        let body = engine.bundle.seats.get(seat).map(|seat| &seat.body);
                        let site = effect_replay::site_label_for(seat, strategy, body);
                        let (event_type, settled) = effect_replay::refused_held_outcome(
                            &engine.replay.events,
                            &site,
                            &executed_sites,
                            [effect_id, attempt_id],
                            accepted_key.as_deref(),
                            reason,
                        );
                        engine.append(event_type, settled, held_attempt_id)
                    }
                    landed => landed,
                }
            })
            .map(drop)
    }
}
