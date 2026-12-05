//! The refusal a rate-limited attempt's terminal event records (decision
//! 0103 slice 4c1): the wait it writes, the record the failed event keeps,
//! and the park a refusal that cannot wait ends with. The resume reads the
//! same record through these functions, so its text cannot drift from the
//! terminal's.

use brokkr_core::park::{Park, ParkCause};
use brokkr_core::{provider_refusal, EventEnvelope, ProviderRefusal, ProviderWait, RefusalCause};
use brokkr_protocol::{PreSessionRefusal, RefusalClass};
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use super::held::{bound, Bound};
use super::sites;
use super::{episode, note_error, terminal, CooldownError, Engine, EngineError, Terminal};
use crate::admission::Bounds;

/// The park reason a recorded refusal gives (decision 0103 slice 4c1, this
/// fix round): one function the terminal path, the cap and the resume all
/// call, so the record's text cannot drift apart from the live one. Every
/// fact it names is one the failed event carries, so a resume that never saw
/// the first park says exactly what that park said; `episode_error` is the
/// live store's words when the reader itself failed, which a resume had no
/// record of until it re-read.
pub(super) fn refusal_text(
    refused: &ProviderRefusal,
    episode: Option<u64>,
    episode_error: Option<&str>,
) -> String {
    let body = refusal_body(refused, episode, episode_error);
    match refused.site.as_deref() {
        Some(site) => format!("member {site}: {body}"),
        None => body,
    }
}

/// [`refusal_text`]'s facts, without the member the record may name.
fn refusal_body(
    refused: &ProviderRefusal,
    episode: Option<u64>,
    episode_error: Option<&str>,
) -> String {
    let route = refused.route.as_deref().unwrap_or("an unresolved route");
    let retry = refused
        .retry_after_seconds
        .map_or_else(String::new, |retry| {
            format!(" (provider retry-after {retry}s)")
        });
    match refused.cause {
        RefusalCause::RouteUnresolved => format!(
            "provider {} refused before the first turn with a rate limit, but its route could \
             not be resolved; no cool-down is recorded because a provider-wide hold would hold \
             unrelated routes{retry}: {}",
            refused.provider, refused.words
        ),
        RefusalCause::HostUnreadable => format!(
            "refusing to retry {}/{route} without a cool-down: the host configuration could not \
             be read or is not a valid host file{retry}: {}",
            refused.provider, refused.words
        ),
        RefusalCause::EpisodeUnreadable => {
            // The error's own text is the detail: `EarlierWaitUnreadable`
            // already opens with "an earlier wait does not read", so adding
            // that opening again would say it twice (INFO, this fix round).
            let detail = episode_error.map_or_else(
                || "an earlier wait does not read".to_string(),
                str::to_string,
            );
            format!(
                "refusing to retry {}/{route}: {detail}{retry}: {}",
                refused.provider, refused.words
            )
        }
        RefusalCause::PastMaximum => {
            let (seconds, max) = recorded_length(refused);
            match episode {
                Some(episode) => format!(
                    "cool-down for {}/{route} would wait {seconds}{retry} and the episode \
                     {episode}s is past the declared {max} maximum: {}",
                    refused.provider, refused.words
                ),
                None => format!(
                    "cool-down for {}/{route} would wait {seconds}{retry}, past the declared \
                     {max} maximum: {}",
                    refused.provider, refused.words
                ),
            }
        }
        RefusalCause::NoEnd => {
            let (seconds, max) = recorded_length(refused);
            let given = refused.retry_after_seconds.map_or_else(
                || seconds.clone(),
                |retry| format!("retry-after {retry}s ({seconds})"),
            );
            // The numbers as they are: the end the wire cannot spell, the
            // length computed, and the maximum declared. Only a length the
            // record itself shows past that maximum says it was passed.
            let maximum = match recorded_past(refused) {
                true => format!(", past the declared {max} maximum"),
                false => format!(", and the declared {max} maximum"),
            };
            format!(
                "cool-down for {}/{route}: {given} has no representable end; the computed wait \
                 is {seconds}{maximum}: {}",
                refused.provider, refused.words
            )
        }
    }
}

/// The record's computed length and declared maximum, the one extraction
/// both the no-end comparison and the text read. Only a cause that reached
/// the maximum carries them, and the reader requires both on that cause, so
/// the expects are the record's invariant, as `waiter`'s RFC 3339 expect is
/// the wire's.
fn recorded_numbers(refused: &ProviderRefusal) -> (u64, u64) {
    let seconds = refused
        .seconds
        .expect("a computed refusal records its seconds");
    let max = refused
        .max_seconds
        .expect("a computed refusal records its maximum");
    (seconds, max)
}

/// Whether the record's own computed length is past its declared maximum,
/// as the numbers it carries show it: the no-end arm's one comparison.
fn recorded_past(refused: &ProviderRefusal) -> bool {
    let (seconds, max) = recorded_numbers(refused);
    seconds > max
}

/// A computed length and the declared maximum as the refusal's text spells
/// them, both read by [`recorded_numbers`].
fn recorded_length(refused: &ProviderRefusal) -> (String, String) {
    let (seconds, max) = recorded_numbers(refused);
    (format!("{seconds}s"), format!("{max}s"))
}

/// The refused record a typed rate-limit refusal parks on: the facts the
/// failed event keeps, whatever the park that follows says.
pub(super) fn refusal_record(
    cause: RefusalCause,
    site: Option<&str>,
    refusal: &PreSessionRefusal,
    route: Option<&str>,
    seconds: Option<u64>,
    max: Option<u64>,
) -> ProviderRefusal {
    ProviderRefusal {
        cause,
        site: site.map(str::to_string),
        provider: refusal.provider().to_string(),
        route: route.map(str::to_string),
        words: refusal.words().to_string(),
        retry_after_seconds: refusal.retry_after_seconds(),
        seconds,
        max_seconds: max,
    }
}

/// Write the refusal on the failed payload the terminal event will journal.
pub(super) fn record_refusal(payload: &mut Value, refused: &ProviderRefusal) {
    payload["refused"] = serde_json::to_value(refused).expect("a refusal record serializes");
}

/// The end the journal can spell: RFC 3339 carries a four-digit year, and a
/// `time` build with large dates holds years past it. An end the wire cannot
/// carry is no wait at all, the same as one `checked_add` could not form
/// (step 4's no-`until` case), so the reader's one format decides it.
pub(super) fn representable_end(until: OffsetDateTime) -> Option<OffsetDateTime> {
    until.format(&Rfc3339).ok().map(|_| until)
}

/// A sealed wait, as the terminal event's JSON spells it.
#[derive(serde::Serialize)]
struct WaitRecord<'a> {
    provider: &'a str,
    route: &'a str,
    words: &'a str,
    seconds: u64,
    until: String,
    rounds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    site: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retry_after_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    held: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_seconds: Option<u64>,
}

pub(super) fn waiter(wait: &ProviderWait, until: OffsetDateTime) -> Value {
    // `provider-wait/v2` (decision 0106 ruling 2): a held wait names itself
    // and the declared maximum its provider-stated end exceeded.
    crate::engine::payloads::into_value(&WaitRecord {
        provider: &wait.provider,
        route: &wait.route,
        words: &wait.words,
        seconds: wait.seconds,
        until: until
            .format(&Rfc3339)
            .expect("an RFC 3339 time formats as RFC 3339"),
        rounds: wait.rounds,
        site: wait.site.as_deref(),
        retry_after_seconds: wait.retry_after_seconds,
        held: wait.held.map(|_| true),
        max_seconds: wait.held.map(|held| held.max_seconds),
    })
}

/// The facts a refusal's park needs beyond the typed refusal: the episode
/// the text names, the error a resume saw, and the computed end a
/// `past-maximum` cause carries.
#[derive(Default)]
struct ParkMoment {
    episode: Option<u64>,
    episode_error: Option<String>,
    until: Option<time::OffsetDateTime>,
}

impl Engine {
    /// The last terminal event's one wait, or why a present record does not
    /// read. A single seat carries exactly one; more refuses by name in
    /// [`Engine::recorded_waits`].
    #[cfg(test)]
    pub(super) fn recorded_wait(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
    ) -> Result<Option<ProviderWait>, CooldownError> {
        Ok(self
            .recorded_waits(events, effect_id)?
            .and_then(|mut waits| waits.pop()))
    }

    /// The refusal the effect's last terminal event carries, or why a
    /// present record does not read. Absent is the old journal's no-refusal;
    /// a present one is never read as absent (decision 0103 slice 4c1, this
    /// fix round).
    pub(in crate::engine) fn recorded_refusal(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
    ) -> Result<Option<ProviderRefusal>, CooldownError> {
        let Some(event) = terminal(events, effect_id) else {
            return Ok(None);
        };
        provider_refusal(event).map_err(CooldownError::RefusedUnreadable)
    }

    /// The reason a crash-before-the-park resume gives: the same function
    /// the terminal path used, over the episode the journal still holds. A
    /// store that still cannot read parks with its own words, so the resume
    /// does not fall back to the record's generic text (finding 2).
    pub(in crate::engine) fn refused_park_reason(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        refused: &ProviderRefusal,
    ) -> String {
        match episode(&self.store, &self.run_id, events, effect_id) {
            Ok((_, seconds)) => refusal_text(refused, Some(seconds), None),
            Err(error) => refusal_text(refused, None, Some(&error.to_string())),
        }
    }

    /// The failed payload, with the wait a typed rate-limit refusal records
    /// or the park that ends the run before any retry. A non-rate-limit
    /// refusal, and one with no declared cool-down, keeps today's 0006
    /// path; the absent declaration is named in the error so the cap's own
    /// park carries it (the recommended option (a)).
    pub(in crate::engine) fn rate_limit_terminal(
        &mut self,
        effect_id: &str,
        mut payload: Value,
        refusal: Option<&PreSessionRefusal>,
    ) -> Result<Terminal, EngineError> {
        let Some(refusal) = refusal.filter(|refusal| refusal.class() == RefusalClass::RateLimit)
        else {
            return Ok(Terminal::Plain(payload));
        };
        let events = self.store.load(&self.run_id)?;
        let (provider, route) = (refusal.provider(), refusal.route());
        let Some(route) = route else {
            let refused = refusal_record(
                RefusalCause::RouteUnresolved,
                None,
                refusal,
                None,
                None,
                None,
            );
            record_refusal(&mut payload, &refused);
            return Ok(self.refusal_terminal(
                &events,
                effect_id,
                payload,
                refused,
                ParkMoment::default(),
            ));
        };
        let bounds = match self.cooldown_bounds(provider, route) {
            Ok(Some(bounds)) => bounds,
            Ok(None) => {
                let note = format!(
                    "no cool-down is declared for {provider}/{route} in {}",
                    self.host_spelling()
                );
                note_error(&mut payload, &note);
                return Ok(Terminal::Plain(payload));
            }
            Err(_) => {
                let refused = refusal_record(
                    RefusalCause::HostUnreadable,
                    None,
                    refusal,
                    Some(route),
                    None,
                    None,
                );
                record_refusal(&mut payload, &refused);
                return Ok(self.refusal_terminal(
                    &events,
                    effect_id,
                    payload,
                    refused,
                    ParkMoment::default(),
                ));
            }
        };
        Ok(self.recorded_terminal(&events, effect_id, payload, route, refusal, bounds))
    }

    /// The wait the record supports and the park it may end with, once the
    /// refusal's route and bounds are known. Kept apart from
    /// [`Engine::rate_limit_terminal`] so the reading of the journal and
    /// the park it decides each stay one small function (ruling 4).
    fn recorded_terminal(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        mut payload: Value,
        route: &str,
        refusal: &PreSessionRefusal,
        bounds: Bounds,
    ) -> Terminal {
        let provider = refusal.provider();
        let (prior_rounds, prior_seconds) =
            match episode(&self.store, &self.run_id, events, effect_id) {
                Ok(episode) => episode,
                Err(error) => {
                    let refused = refusal_record(
                        RefusalCause::EpisodeUnreadable,
                        None,
                        refusal,
                        Some(route),
                        None,
                        None,
                    );
                    record_refusal(&mut payload, &refused);
                    return self.refusal_terminal(
                        events,
                        effect_id,
                        payload,
                        refused,
                        ParkMoment {
                            episode_error: Some(error.to_string()),
                            ..ParkMoment::default()
                        },
                    );
                }
            };
        let rounds = prior_rounds.saturating_add(1);
        let retry_after = refusal.retry_after_seconds();
        let seconds = sites::wait_seconds(retry_after, bounds.default_seconds.get(), rounds);
        let max = u64::from(bounds.max_seconds.get());
        // A reset the provider stated, alone past the maximum, is held and
        // not parked, and its length is not counted in the episode the
        // maximum bounds (decision 0106 ruling 2). Every other wait past
        // the maximum still parks: the maximum bounds the engine's own
        // computation, never the provider's word. The probe's next round
        // takes the same decision ([`bound`]).
        // The maximum is judged from the computed length BEFORE any `until`
        // is formed, so no huge retry-after can overflow here (step 4).
        let judged = bound(retry_after, seconds, prior_seconds, max);
        let held = judged.held();
        let past = match judged {
            Bound::Past(through) => Some(through),
            Bound::Held(_) | Bound::Within(_) => None,
        };
        let until = sites::wait_until(self.now(), seconds);
        let wait = until.map(|until| ProviderWait {
            site: None,
            provider: provider.to_string(),
            route: route.to_string(),
            words: refusal.words().to_string(),
            retry_after_seconds: retry_after,
            seconds,
            until,
            rounds,
            held,
        });
        if let Some(wait) = &wait {
            payload["waits"] = Value::Array(vec![waiter(wait, wait.until)]);
        }
        // The refusal that ends in a park is written on the failed event, not
        // only on the `run/parked` after it: a crash between the two appends
        // must not turn the refusal into today's 0006 retry. A wait with no
        // `until` is exactly such a park, so it writes no `waits` entry.
        if past.is_some() || wait.is_none() {
            let (cause, episode) = match wait.is_some() {
                true => (RefusalCause::PastMaximum, past),
                false => (RefusalCause::NoEnd, None),
            };
            let refused =
                refusal_record(cause, None, refusal, Some(route), Some(seconds), Some(max));
            record_refusal(&mut payload, &refused);
            return self.refusal_terminal(
                events,
                effect_id,
                payload,
                refused,
                ParkMoment {
                    episode,
                    until,
                    ..ParkMoment::default()
                },
            );
        }
        Terminal::Plain(payload)
    }

    /// The terminal a refusal that would park writes. At the cap the failed
    /// event alone is journaled, so the cursor's 0006 branch writes the one
    /// park with the record's facts beside it (decision 0103 ruling 7(c));
    /// below the cap the record's own text is the park.
    fn refusal_terminal(
        &self,
        events: &[EventEnvelope],
        effect_id: &str,
        payload: Value,
        refused: ProviderRefusal,
        moment: ParkMoment,
    ) -> Terminal {
        if self.at_attempt_cap(events, effect_id) {
            return Terminal::Plain(payload);
        }
        let reason = refusal_text(&refused, moment.episode, moment.episode_error.as_deref());
        let cause = ParkCause::provider_limit(&refused, moment.until);
        Terminal::Park {
            payload,
            park: Park::new(reason, cause),
        }
    }
}
