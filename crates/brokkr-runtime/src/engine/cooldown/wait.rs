//! The engine's wait (decision 0103 slice 4c1, the aggregate and the probe's
//! extension in slice 4d2b): the maximum judged before anything sleeps, the
//! aggregate taken as the wait's end in bounded slices that honour an
//! operator `stop`, the probe of each cooled route, and a rate-limited
//! probe's next round waited and probed again before the retry.

use brokkr_core::fold::{fold, Cursor, Run, RunState};
use brokkr_core::park::{Park, ParkCause, ProviderLimitRefusal};
use brokkr_core::{EventEnvelope, ProbeAnswer, ProviderWait};
use brokkr_store::{CooldownRound, RoundAppend};
use time::{Duration as TimeDuration, OffsetDateTime};

use super::held::{bound, judged_episode, Bound, SiteMax};
use super::lift::{HeldOutcome, LiftWater, ProbeGate, SliceWatch};
use super::probe::{NextRound, Probe};
use super::{
    episode_by_site, maximum_reason, park_of, sites, CooldownError, Engine, EngineError, HeldDrive,
    MaximumFacts, Waited, SLICE,
};
pub(crate) use charge::Carried;
use charge::{beyond_the_record, whole};
pub(super) use charge::{Charge, Round, Span, WaitBudget};

mod charge;
mod fenced;
pub(crate) use fenced::FencedCharges;
pub(super) use fenced::WaitEnds;

impl Engine {
    /// Wait the recorded remainder in bounded slices, honouring an operator
    /// `stop`, then probe the cooled route. The wait's end is the latest of
    /// each recorded wait's own `until` and the store's aggregate for its
    /// provider and route (decision 0103 ruling 2(a)); after the probes
    /// answer, the aggregate is re-read before the retry, so a row recorded
    /// while the probe ran holds the route again. The maximum is judged from
    /// the record before anything sleeps. A stop already journaled is seen
    /// before the first slice and again immediately before every probe.
    pub(in crate::engine) fn take_cooldown(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
        effect_id: &str,
        seat: &str,
        waits: &[ProviderWait],
    ) -> Result<Waited, EngineError> {
        for wait in waits {
            if let Some(reason) = self.resume_park_reason(events, effect_id, wait) {
                return Ok(Waited::Parked(reason));
            }
        }
        let waited = self.hold_the_aggregate(events, state, effect_id, seat, waits)?;
        if matches!(waited, Waited::Proceed(_) | Waited::Parked(_)) {
            self.advance_fence_over_lifts()?;
        }
        Ok(waited)
    }

    /// The wait's rounds: each round waits the record's own end and the
    /// store's aggregate, probes every cooled site, then re-reads the
    /// aggregate before deciding to retry. A rate-limited refusal's next row
    /// extends the wait and the loop; the episode maximum bounds it, the
    /// remainders waited on another run's rows included (decision 0103
    /// ruling 2(a), choice 3).
    fn hold_the_aggregate(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
        effect_id: &str,
        seat: &str,
        waits: &[ProviderWait],
    ) -> Result<Waited, EngineError> {
        // What an earlier turn's wait on these same waits charged, carried
        // past a start a hold refused (fix round 0106b1r15, M1).
        let carried = self.cooldown.charged.take();
        let charge = carried
            .filter(|carried| carried.waits == waits)
            .map_or_else(Charge::default, |carried| carried.charge);
        // The latest own or probe-round end the episode counts. A written
        // round is counted once by `episode`, never again as a remainder.
        let counted = waits.iter().map(|w| w.until).max().expect("a wait to take");
        let mut round = Round::new(waits, charge, counted);
        loop {
            match self.step(&mut round, events, state, effect_id, seat)? {
                Step::Proceed => {
                    let waits = waits.to_vec();
                    let charge = round.charge;
                    self.cooldown.charged = Some(Carried { waits, charge });
                    return Ok(Waited::Proceed(round.answers));
                }
                Step::Again => continue,
                Step::Stopped => return Ok(Waited::Stopped),
                Step::Parked(reason) => return Ok(Waited::Parked(reason)),
                // A probe's held round is written: the engine does not sleep
                // it, and this drive ends with the run `running` (decision
                // 0106 ruling 2).
                Step::HeldRound => {
                    self.cooldown.held = HeldDrive::Ended;
                    return Ok(Waited::Held);
                }
            }
        }
    }

    /// One round's wait, probes and re-read: the aggregate still in force
    /// (again), every cooled site answered and clear (proceed), a stop, or
    /// the park a step gave. The round's answers, charge and counted end
    /// live in [`Round`] so this stays within the parameter and complexity
    /// ceilings (0071 ruling 4).
    fn step(
        &mut self,
        round: &mut Round<'_>,
        events: &[EventEnvelope],
        state: &RunState,
        effect_id: &str,
        seat: &str,
    ) -> Result<Step, EngineError> {
        match self.wait_round(round, events, effect_id)? {
            WaitRound::Stopped => return Ok(Step::Stopped),
            WaitRound::Parked(reason) => return Ok(Step::Parked(reason)),
            WaitRound::Waited => {}
        }
        let answers = match self.round_probes(round, events, state, effect_id, seat)? {
            ProbedRound::Stopped => return Ok(Step::Stopped),
            ProbedRound::Parked(reason) => return Ok(Step::Parked(reason)),
            ProbedRound::HeldRound => return Ok(Step::HeldRound),
            ProbedRound::Again => return Ok(Step::Again),
            ProbedRound::Answered(answers) => answers,
        };
        for answer in answers {
            record_answer(&mut round.answers, answer);
        }
        // Re-read AFTER the probes and BEFORE the retry: another run's row,
        // or one recorded while the probe ran, holds the route again, so
        // the wait and the probes repeat.
        match self.aggregate_in_force(round.waits) {
            Ok(false) => Ok(Step::Proceed),
            Ok(true) => {
                round.answers.clear();
                Ok(Step::Again)
            }
            Err(error) => Ok(Step::Parked(park_of(&error))),
        }
    }

    /// One round of probes and, if a rate-limited refusal extended it, its
    /// written end. Kept apart from the wait loop so neither function grows
    /// past a ceiling (0071 ruling 4). A foreign row recorded while an
    /// earlier member was probed holds the whole round again without being
    /// counted as this episode's, so the time it holds is charged by the
    /// next wait's samples.
    fn round_probes(
        &mut self,
        round: &mut Round<'_>,
        events: &[EventEnvelope],
        state: &RunState,
        effect_id: &str,
        seat: &str,
    ) -> Result<ProbedRound, EngineError> {
        let waits = round.waits;
        match self.probe_each(events, state, effect_id, seat, waits, &round.answers)? {
            ProbeRound::Stopped => Ok(ProbedRound::Stopped),
            ProbeRound::Parked(reason) => Ok(ProbedRound::Parked(reason)),
            ProbeRound::Held(outcome, answers) => {
                round.answers = answers;
                Ok(ProbedRound::from(outcome))
            }
            ProbeRound::Extended(extension) => {
                round.answers.clear();
                // The probe ran after the wait's last sample and before the
                // new row began. Charge that gap before moving the counted end.
                round.charge = round.charge.to_uncovered(self.now());
                let unrecorded = whole(round.charge.unrecorded);
                match self.hold_extension(waits, &round.maxima, &extension, unrecorded)? {
                    Extension::Stopped => Ok(ProbedRound::Stopped),
                    Extension::Parked(reason) => Ok(ProbedRound::Parked(reason)),
                    Extension::HeldRound => Ok(ProbedRound::HeldRound),
                    Extension::Written(until) => {
                        // The written round is this episode's, so its end is
                        // the counted baseline and never a remainder again.
                        round.counted = round.counted.max(until);
                        Ok(ProbedRound::Again)
                    }
                }
            }
            ProbeRound::Answered(answers) => Ok(ProbedRound::Answered(answers)),
        }
    }

    /// A probe's rate-limit refusal, once the probe has returned: a stop
    /// journaled while the probe ran ends the run before the append, so no
    /// row is written for that probe; otherwise the round is judged and
    /// appended. Lifted out of the round loop so the loop stays small
    /// (0071 ruling 4).
    ///
    /// The probe's lease still stands here: the renewed round, held or
    /// ordinary, is committed BEFORE the release, so no pass or claim
    /// between the refusal and the release finds the route unheld (fix
    /// round 0106b1r3, R2). A round the store did not take leaves the lease
    /// standing, unreleased, and the run parks: it fails closed, as an
    /// attempt whose release cannot be sealed does. Every other end releases
    /// it as the probe's settlement always has.
    ///
    /// A refusal reaches here only once its probe's tree is settled, so an
    /// end that hands its hold to no round, a stop or a park before the
    /// renewal (a computed or accumulated maximum, an end the journal
    /// cannot spell), ends the hold here (fix round 0106b1r12, S5). A round
    /// handed the hold ends it in its own transaction, or, unwritten, leaves
    /// it standing.
    fn hold_extension(
        &mut self,
        waits: &[ProviderWait],
        maxima: &[Option<SiteMax>],
        round: &NextRound,
        unrecorded: u64,
    ) -> Result<Extension, EngineError> {
        let lease = self.attempt.held.take();
        let ended = match self.moved_from_the_effect()? {
            true => Extension::Stopped,
            false => match self.record_extension(waits, maxima, round, unrecorded) {
                Ok(Written { held: true, .. }) => Extension::HeldRound,
                Ok(Written { until, held: false }) => Extension::Written(until),
                Err(error) if unwritten(&error) => return Ok(Extension::Parked(park_of(&error))),
                Err(error) => Extension::Parked(park_of(&error)),
            },
        };
        self.attempt.held = lease;
        let unended = self.end_own_hold(&round.provider, &round.route);
        let ended = unended.map_or(ended, Extension::Parked);
        self.settle_probe(ended)
    }

    /// One round's wait: a stop, the park reason the maximum gives, or the
    /// wait taken. The episode's own stored rows seed the counted baseline,
    /// so a written round's remainder is never counted twice; `charge` is
    /// the time observed waiting on rows and holds this episode does not
    /// own, kept whole to the fraction. Each wait is judged at the one clock
    /// sample its end was read at, with the time observed since the last
    /// charged sample charged first, after the sleep that took it, never
    /// the slice it planned: a sleep that overran its slice, a probe hold's
    /// contention and a start a hold refused are all charged, and a hold
    /// that never ends parks at the maximum within one slice (fix rounds
    /// 0106b1r14 and 0106b1r15, M1).
    pub(super) fn wait_round(
        &mut self,
        round: &mut Round<'_>,
        events: &[EventEnvelope],
        effect_id: &str,
    ) -> Result<WaitRound, EngineError> {
        let waits = round.waits;
        if self.moved_from_the_effect()? {
            return Ok(WaitRound::Stopped);
        }
        let mut snap = match self.round_snapshot(events, effect_id, round) {
            Ok(snap) => snap,
            Err(park) => return Ok(WaitRound::Parked(*park)),
        };
        loop {
            // The maximum is judged before every wait this round takes,
            // including a re-wait to an end another run moved during the
            // slices.
            let span = Span {
                end: snap.ends.recorded,
                counted: round.counted,
                now: snap.now,
            };
            let (end, budget) =
                match self.judge_wait(events, effect_id, waits, span, &snap.ends, round.charge) {
                    Ok(judged) => judged,
                    Err(park) => return Ok(WaitRound::Parked(*park)),
                };
            round.charge = budget.charged;
            round.maxima = budget.maxima;
            let mut watch = SliceWatch {
                events,
                effect_id,
                waits,
                known: &snap.lifted,
                seen_lifts: snap.seen_lifts,
                seen_high: snap.seen_high,
            };
            let wake = snap.ends.wake_at(end, snap.now);
            if self.wait_in_slices(&mut watch, wake)? == Slept::Stopped {
                return Ok(WaitRound::Stopped);
            }
            // Re-read the aggregate and active grants after sleeping: a new
            // grant clears its lifted site's own `until` and ordinary rows,
            // while a standing probe hold or a row on an unlifted or fenced
            // route holds it.
            snap = match self.round_snapshot(events, effect_id, round) {
                Ok(snap) => snap,
                Err(park) => return Ok(WaitRound::Parked(*park)),
            };
            if snap.ends.any_ready_at(snap.now) {
                break;
            }
        }
        let now = snap.now;
        // The sample that found the end passed charges the last wait's
        // time, which the round's judge then counts; it judges nothing.
        self.cooldown.fenced_charge.sample(now);
        let span = (round.counted, now);
        Ok(self.finish_wait(events, effect_id, waits, span, &mut round.charge))
    }

    /// Judge recorded waits and additional retry routes independently. When
    /// only an additional route holds the retry, suspend the recorded wait's
    /// charge until the next sample.
    fn judge_wait(
        &mut self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
        span: Span,
        ends: &WaitEnds,
        charge: Charge,
    ) -> Result<(OffsetDateTime, WaitBudget), Box<Park>> {
        let end = self.fenced_wait_end(ends, span.now)?;
        let mut budget = self
            .extension_park_reason(events, effect_id, waits, span, charge)
            .map_err(|error| Box::new(park_of(&error)))?;
        if end > span.now && ends.recorded <= span.now {
            budget.charged.last = None;
        }
        Ok((end, budget))
    }

    /// Does any cooled site still stand in an aggregate at `now`, a row or
    /// a standing probe hold: the re-read after the probes and before the
    /// retry, and a store refusal parks by its own words.
    fn aggregate_in_force(&self, waits: &[ProviderWait]) -> Result<bool, CooldownError> {
        Ok(!self.cool_down_aggregates(waits, self.now())?.is_empty())
    }

    /// One round's probes in declared order: every answer, the first
    /// extension's next round (later members wait for it), a stop, a hold
    /// another run's row put on a later member's route, or the park reason a
    /// probe end gives. The aggregate is re-read before every probe, not only
    /// at the wait's end: a row recorded while an earlier member's probe ran
    /// holds the later member inside the same round (this round's finding 3,
    /// 0103 ruling 2(a)).
    fn probe_each(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
        effect_id: &str,
        seat: &str,
        waits: &[ProviderWait],
        carried: &[ProbeAnswer],
    ) -> Result<ProbeRound, EngineError> {
        let mut answers = carried.to_vec();
        let mut lifted_answers = carried.to_vec();
        let mut pending = false;
        for wait in waits {
            if self.moved_from_the_effect()? {
                return Ok(ProbeRound::Stopped);
            }
            if answers.iter().any(|ans| ans.site == wait.site) {
                continue;
            }
            match self.probe_one_site(events, state, (effect_id, seat, wait), (waits, &answers))? {
                SiteProbe::Answered { answer, lifted } => {
                    if lifted {
                        lifted_answers.push(answer.clone());
                    }
                    answers.push(answer);
                }
                SiteProbe::Deferred => pending = true,
                SiteProbe::Contended => {
                    return Ok(ProbeRound::Held(HeldOutcome::WaitAgain, lifted_answers));
                }
                SiteProbe::Done(outcome) => return Ok(outcome),
            }
        }
        if pending {
            let outcome = self.remaining_held_outcome(events, effect_id, waits, &lifted_answers);
            return Ok(ProbeRound::Held(outcome, lifted_answers));
        }
        Ok(ProbeRound::Answered(answers))
    }

    fn probe_one_site(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
        (effect_id, seat, wait): (&str, &str, &ProviderWait),
        (waits, answers): (&[ProviderWait], &[ProbeAnswer]),
    ) -> Result<SiteProbe, EngineError> {
        let lifted = match self.probe_gate(events, effect_id, waits, answers, wait) {
            ProbeGate::Clear(lifted) => lifted,
            ProbeGate::Held => return Ok(SiteProbe::Deferred),
            ProbeGate::Parked(park) => return Ok(SiteProbe::Done(ProbeRound::Parked(park))),
        };
        let grant = lifted.for_wait(wait);
        match self.probe_wait(events, state, effect_id, seat, wait, grant)? {
            Probe::Answered(answer) => Ok(SiteProbe::Answered {
                answer: self.settle_probe(answer)?,
                lifted: grant.is_some(),
            }),
            Probe::Extended(round) => Ok(SiteProbe::Done(ProbeRound::Extended(round))),
            Probe::Parked(reason) => Ok(SiteProbe::Done(ProbeRound::Parked(
                self.settle_probe(reason)?,
            ))),
            Probe::Held => Ok(self.settle_probe(SiteProbe::Contended)?),
        }
    }

    /// The maximum judged over the episode through `end`, the seconds waited
    /// past the episode already counted included: the waited total, or the
    /// reason to park. The episode's own stored rows seed the baseline, so a
    /// round written before this wait is counted once and a resume over it
    /// does not add its remainder again; time waited on another run's row
    /// or a hold is not a row of this episode and is carried in `charge`.
    /// The wait's `span` is judged at the instant its end was read, never at
    /// a later reading of the clock (fix round 0106b1r14, M1): the time
    /// observed since `charge`'s last sample is charged through that
    /// instant, and the wait it is about to take is judged but never
    /// charged, so only observed time is (fix round 0106b1r15, M1).
    pub(super) fn extension_park_reason(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        waits: &[ProviderWait],
        span: Span,
        charge: Charge,
    ) -> Result<WaitBudget, CooldownError> {
        let Span { end, counted, now } = span;
        let (episode, counted) = self.counted_episode(events, effect_id, waits, counted)?;
        let charged = charge.to(counted, now);
        let elapsed = (charged.unrecorded).saturating_add(beyond_the_record(counted, end, now));
        let waited = whole(elapsed);
        let mut maxima = Vec::with_capacity(waits.len());
        for wait in waits {
            let max = match self.cooldown_bounds(&wait.provider, &wait.route) {
                Ok(Some(bounds)) => u64::from(bounds.max_seconds.get()),
                Ok(None) => {
                    maxima.push(None);
                    continue;
                }
                Err(source) => {
                    return Err(CooldownError::WaitBoundsUnreadable {
                        provider: wait.provider.clone(),
                        route: wait.route.clone(),
                        source: Box::new(source),
                    })
                }
            };
            // A site whose every recorded wait is held counts no seconds,
            // so its maximum judges the new remainder alone and never
            // another site's (fix round 0106b1r4, F2).
            let own = episode.lengths.get(&wait.site).copied();
            maxima.push(Some(SiteMax {
                max,
                ordinary: own.is_some(),
            }));
            let before = judged_episode(own.is_some(), episode.seconds);
            if let Bound::Past(through) = bound(None, waited, before, max) {
                let rounds = episode
                    .rounds
                    .get(&wait.site)
                    .copied()
                    .unwrap_or(0)
                    .max(wait.rounds);
                let pending = ProviderWait {
                    site: wait.site.clone(),
                    provider: wait.provider.clone(),
                    route: wait.route.clone(),
                    words: wait.words.clone(),
                    retry_after_seconds: None,
                    seconds: waited,
                    until: now,
                    rounds,
                    held: None,
                };
                return Err(CooldownError::Maximum(Box::new(MaximumFacts {
                    wait: pending,
                    episode: through,
                    max,
                    passed: None,
                })));
            }
        }
        Ok(WaitBudget { charged, maxima })
    }

    /// Append one probe's next round after judging it against the maximum
    /// with the remainders this wait has already taken: a round past the
    /// maximum writes nothing and parks with the maximum named (choice 3);
    /// a round within it is written at the terminal's own `(run_id,
    /// event_seq)`, and its end is what the caller waits. A round whose
    /// provider-stated reset alone passes its own site's maximum is another
    /// held round (decision 0106 ruling 2 and its amendment of 0103 ruling
    /// 4's probe-refusal loop): its row is written held, and the caller ends
    /// the drive with the run `running`. [`Engine::judge_round`] is the one
    /// judgement, each site against its own route. A rows-bearing store refusal parks
    /// naming the store's words, never silently. The effect's attempts are
    /// untouched.
    pub(super) fn record_extension(
        &mut self,
        waits: &[ProviderWait],
        maxima: &[Option<SiteMax>],
        round: &NextRound,
        waited: u64,
    ) -> Result<Written, CooldownError> {
        let (held, max) = self.judge_round(waits, maxima, round, waited)?;
        // An end the journal cannot spell parks `no-end` with the site's own
        // maximum, held or ordinary, as the terminal's does: a short round
        // from a held end near year 9999 has none either (R3).
        let Some(until) = sites::wait_until(self.now(), round.seconds) else {
            return Err(CooldownError::RoundNoEnd {
                provider: round.provider.clone(),
                route: round.route.clone(),
                seconds: round.seconds,
                max_seconds: max,
            });
        };
        let row = CooldownRound {
            run_id: &self.run_id,
            event_seq: round.event_seq,
            site: round.site.as_deref().unwrap_or(""),
            provider: &round.provider,
            route: &round.route,
            until_at: until,
            reason: &round.words,
            retry_after_seconds: round.retry_after_seconds,
            rounds: round.rounds,
            seconds: round.seconds,
            // The probe's hold ends in the round's own transaction, so the
            // route is never open between them (fix round 0106b1r4, F1).
            ends: self.cooldown.hold.take().map(|held| held.hold()),
        };
        let appended = self.store.append_round(row, held);
        match appended {
            Ok(RoundAppend::Written) => Ok(Written {
                until,
                held: held.is_some(),
            }),
            Ok(RoundAppend::NoTable) => Err(CooldownError::RoundNoTable {
                provider: round.provider.clone(),
                route: round.route.clone(),
                words: round.words.clone(),
            }),
            Err(source) => Err(CooldownError::RoundUnwritable {
                provider: round.provider.clone(),
                route: round.route.clone(),
                source: Box::new(source),
            }),
        }
    }

    /// The bounds and episode the resume reads before it sleeps: the reason
    /// to park, or `None` when the wait may proceed. The maximum is judged
    /// from the record before anything sleeps; a bound or episode that does
    /// not read parks by name, never as no declaration (decision 0103
    /// ruling 3).
    fn resume_park_reason(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        wait: &ProviderWait,
    ) -> Option<Park> {
        let refusing = |reason: String, refusal: ProviderLimitRefusal| {
            Park::new(reason, ParkCause::refusal(&wait.provider, refusal))
        };
        let route = || wait.route.clone();
        match self.cooldown_bounds(&wait.provider, &wait.route) {
            Ok(Some(bounds)) => {
                let max = u64::from(bounds.max_seconds.get());
                let episode = match episode_by_site(&self.store, &self.run_id, events, effect_id) {
                    Ok(episode) => episode,
                    Err(error) => {
                        return Some(refusing(
                            format!(
                                "a resume waits for {}/{} without reading its episode: {error}",
                                wait.provider, wait.route
                            ),
                            ProviderLimitRefusal::EpisodeUnreadable { route: route() },
                        ));
                    }
                };
                // The episode's own per-site round and latest length are
                // what a park after a written probe round must name; the
                // terminal wait's first round is stale by then (finding 6).
                let rounds = episode
                    .rounds
                    .get(&wait.site)
                    .copied()
                    .unwrap_or(wait.rounds);
                let own = episode.lengths.get(&wait.site).copied();
                let seconds = own.unwrap_or(wait.seconds);
                // Judged with the same per-site length the park names, not
                // the terminal wait's own: a written probe round may have
                // superseded it (finding 6). A held wait's own length is the
                // provider's word, judged by [`bound`] alone with no other
                // site's seconds, so its maximum decides no other site's; a
                // later round's length, where one was written, is the
                // engine's and is judged with the episode (decision 0106
                // ruling 2; fix round 0106b1r4, F2).
                let length = own.unwrap_or(0);
                let before = judged_episode(own.is_some(), episode.seconds).saturating_sub(length);
                let Bound::Past(through) = bound(None, length, before, max) else {
                    return None;
                };
                let pending = ProviderWait {
                    site: wait.site.clone(),
                    provider: wait.provider.clone(),
                    route: wait.route.clone(),
                    words: wait.words.clone(),
                    retry_after_seconds: wait.retry_after_seconds,
                    seconds,
                    until: wait.until,
                    rounds,
                    held: wait.held,
                };
                Some(refusing(
                    maximum_reason(&pending, through, max, None),
                    ProviderLimitRefusal::PastMaximum {
                        route: route(),
                        until: pending.until,
                        seconds,
                        max_seconds: max,
                    },
                ))
            }
            Ok(None) => None,
            Err(reason) => Some(refusing(
                format!(
                    "a resume waits for {}/{} without reading its bounds: {reason}",
                    wait.provider, wait.route
                ),
                ProviderLimitRefusal::HostUnreadable { route: route() },
            )),
        }
    }

    /// Wait the recorded remainder in bounded slices, honouring an operator
    /// `stop` first and then a new lift grant for this effect.
    pub(super) fn wait_in_slices(
        &mut self,
        watch: &mut SliceWatch<'_>,
        until: OffsetDateTime,
    ) -> Result<Slept, EngineError> {
        // Sample BEFORE the first stop check: an event journaled between
        // the caller's fold and this sample is then still a change, and the
        // check below sees it now rather than the sample swallowing it.
        let mut seen = self.store.high_water(&self.run_id)?;
        if self.moved_from_the_effect()? {
            return Ok(Slept::Stopped);
        }
        if watch.seen_high.is_some_and(|prev| seen != prev) && self.has_new_lift(watch) {
            return Ok(Slept::Lifted);
        }
        loop {
            let remaining = until - self.now();
            if remaining <= TimeDuration::ZERO {
                break;
            }
            (self.cooldown.clock.sleep)(SLICE);
            if let Some(slept) = self.slice_woke(watch, &mut seen)? {
                return Ok(slept);
            }
        }
        match self.moved_from_the_effect()? {
            true => Ok(Slept::Stopped),
            false => Ok(Slept::Ended),
        }
    }

    fn slice_woke(
        &self,
        watch: &mut SliceWatch<'_>,
        seen: &mut i64,
    ) -> Result<Option<Slept>, EngineError> {
        let high = self.store.high_water(&self.run_id)?;
        let lifts = LiftWater::sample(&self.store);
        if high == *seen && lifts.unchanged(watch.seen_lifts) {
            return Ok(None);
        }
        *seen = high;
        watch.seen_lifts = lifts;
        if self.moved_from_the_effect()? {
            return Ok(Some(Slept::Stopped));
        }
        if self.has_new_lift(watch) {
            return Ok(Some(Slept::Lifted));
        }
        Ok(None)
    }

    /// Has the run left this effect's executable position: an operator
    /// `stop` during the wait lands as `Cursor::Stop`, and nothing may
    /// probe or retry after it.
    fn moved_from_the_effect(&self) -> Result<bool, EngineError> {
        let events = self.store.load(&self.run_id)?;
        let state = fold(&events)?;
        Ok(!matches!(
            state.run,
            Run::Running(Cursor::ExecuteEffect { .. })
        ))
    }
}

/// What ended [`Engine::wait_in_slices`]: a stop (checked first), the wait's
/// end, or a new lift grant read in a slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slept {
    Stopped,
    Ended,
    Lifted,
}

/// What one round's wait left.
pub(super) enum WaitRound {
    Waited,
    Stopped,
    Parked(Park),
}

/// What a probe's rate-limit refusal left: the written round's end, a
/// written held round, a stop that landed while the probe ran, or the park
/// the judge gave.
enum Extension {
    Written(OffsetDateTime),
    HeldRound,
    Stopped,
    Parked(Park),
}

/// A probe's round as [`Engine::record_extension`] wrote it: its end, and
/// whether it is held (decision 0106 ruling 2).
pub(super) struct Written {
    until: OffsetDateTime,
    held: bool,
}

/// What one round of probes left the wait loop: answers to keep, a written
/// extension or a foreign hold that both send the loop back to wait, a
/// written held round that ends the drive, a stop, or a park.
enum ProbedRound {
    Answered(Vec<ProbeAnswer>),
    Again,
    HeldRound,
    Stopped,
    Parked(Park),
}

/// What one step left the round loop.
enum Step {
    Proceed,
    Again,
    HeldRound,
    Stopped,
    Parked(Park),
}

/// What one round of probes left.
enum ProbeRound {
    Answered(Vec<ProbeAnswer>),
    /// A rate-limited refusal's next round, before its row is written.
    Extended(NextRound),
    /// At least one site still waits, carrying answers gathered so far.
    Held(HeldOutcome, Vec<ProbeAnswer>),
    Stopped,
    Parked(Park),
}

/// Did the store not take a probe's judged round: no table this binary may
/// write, or a refused append. The lease then stands (fail closed).
fn unwritten(error: &CooldownError) -> bool {
    matches!(
        error,
        CooldownError::RoundNoTable { .. } | CooldownError::RoundUnwritable { .. }
    )
}

/// Keep one answer per cooled site: a later round's answer replaces the
/// earlier one, so the retry's `effect/started` records the final answers
/// (decision 0103 ruling 4(a)).
pub(super) fn record_answer(answers: &mut Vec<ProbeAnswer>, answer: ProbeAnswer) {
    match answers.iter_mut().find(|seen| seen.site == answer.site) {
        Some(slot) => *slot = answer,
        None => answers.push(answer),
    }
}

enum SiteProbe {
    Answered { answer: ProbeAnswer, lifted: bool },
    Deferred,
    Contended,
    Done(ProbeRound),
}

impl From<HeldOutcome> for ProbedRound {
    fn from(outcome: HeldOutcome) -> Self {
        match outcome {
            HeldOutcome::WaitAgain => Self::Again,
            HeldOutcome::EndDrive => Self::HeldRound,
        }
    }
}
