//! The `/v1` wire forms of the store's port types (decision 0156 ruling 2).
//!
//! `brokkr-store`'s port types carry no serde, so this module mirrors each
//! one the HTTP contract moves, field for field, with a conversion each
//! way. Every form is closed (`deny_unknown_fields`), every conversion is
//! total, and everything a form cannot hold is refused by serde at the
//! edge: an instant travels as whole Unix nanoseconds and a wait as its
//! `ENTRY:CONDITION` text, so a value that does not convert back never
//! decodes (decision 0071 ruling 3).

use std::fmt::Display;
use std::str::FromStr;

use brokkr_core::Held;
use brokkr_store::ports::CooldownApply;
use brokkr_store::{
    AnsweredLift, Cooldown, EffectLifts, EntryId, EntryState, Latch, LiftGrant, LiftId, QueueEntry,
    RoundAppend, Seen, Wait,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::OffsetDateTime;

mod claim;
mod error;
pub(crate) use claim::{
    OwnedCandidate, WireCandidate, WireClaimOutcome, WireDisposal, WireEntryPin, WireJudgement,
    WireStartRefusal,
};
pub(crate) use error::{PortRefusal, WireError};

/// An instant as whole Unix nanoseconds, the one exact form of an
/// [`OffsetDateTime`] on the wire (`#[serde(with = "instant")]`).
pub(crate) mod instant {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};
    use time::OffsetDateTime;

    pub(crate) fn serialize<S: Serializer>(at: &OffsetDateTime, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_i128(at.unix_timestamp_nanos())
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<OffsetDateTime, D::Error> {
        let nanos = i128::deserialize(d)?;
        OffsetDateTime::from_unix_timestamp_nanos(nanos).map_err(D::Error::custom)
    }
}

/// A value that travels as its own `Display` text and is read back by its
/// `FromStr`, refusing at decode any text that does not parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Text<T>(pub(crate) T);

impl<T: Display> Serialize for Text<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&self.0)
    }
}

impl<'de, T: FromStr> Deserialize<'de> for Text<T>
where
    T::Err: Display,
{
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        text.parse()
            .map(Text)
            .map_err(<D::Error as serde::de::Error>::custom)
    }
}

pub(crate) type WireWait = Text<Wait>;

pub(crate) fn waits_of(waits: &[Wait]) -> Vec<WireWait> {
    waits.iter().copied().map(Text).collect()
}

pub(crate) fn waits_from(waits: Vec<WireWait>) -> Vec<Wait> {
    waits.into_iter().map(|wait| wait.0).collect()
}

/// [`EntryState`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireEntryState {
    Queued,
    Held,
    Launching,
    Claimed { run: String, merged: bool },
    Dropped,
}

impl From<&EntryState> for WireEntryState {
    fn from(state: &EntryState) -> Self {
        match state {
            EntryState::Queued => Self::Queued,
            EntryState::Held => Self::Held,
            EntryState::Launching => Self::Launching,
            EntryState::Claimed { run, merged } => Self::Claimed {
                run: run.clone(),
                merged: *merged,
            },
            EntryState::Dropped => Self::Dropped,
        }
    }
}

impl From<WireEntryState> for EntryState {
    fn from(state: WireEntryState) -> Self {
        match state {
            WireEntryState::Queued => Self::Queued,
            WireEntryState::Held => Self::Held,
            WireEntryState::Launching => Self::Launching,
            WireEntryState::Claimed { run, merged } => Self::Claimed { run, merged },
            WireEntryState::Dropped => Self::Dropped,
        }
    }
}

/// [`Seen`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireSeen {
    pin: Option<i64>,
    latch: Option<i64>,
}

impl From<Seen> for WireSeen {
    fn from(seen: Seen) -> Self {
        Self {
            pin: seen.pin(),
            latch: seen.latch(),
        }
    }
}

impl From<WireSeen> for Seen {
    fn from(seen: WireSeen) -> Self {
        Seen::new(seen.pin, seen.latch)
    }
}

/// A standing latch on the wire: its command's seq, which only
/// [`QueueEntry::seen`] exposes, and its finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireLatch {
    seq: i64,
    finding: String,
}

impl From<&Latch> for WireLatch {
    fn from(latch: &Latch) -> Self {
        Self {
            seq: latch.seq(),
            finding: latch.finding.clone(),
        }
    }
}

impl From<WireLatch> for Latch {
    fn from(latch: WireLatch) -> Self {
        Latch::new(latch.seq, latch.finding)
    }
}

/// [`QueueEntry`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireQueueEntry {
    id: i64,
    position: Option<u32>,
    realm: Option<String>,
    state: WireEntryState,
    priority: i64,
    waits: Vec<WireWait>,
    payload: String,
    pin: Option<i64>,
    added_at: String,
    latch: Option<WireLatch>,
}

impl From<&QueueEntry> for WireQueueEntry {
    fn from(entry: &QueueEntry) -> Self {
        let seen = entry.seen();
        Self {
            id: entry.id.0,
            position: entry.position,
            realm: entry.realm.clone(),
            state: WireEntryState::from(&entry.state),
            priority: entry.priority,
            waits: waits_of(&entry.waits),
            payload: entry.payload.clone(),
            pin: seen.pin(),
            added_at: entry.added_at.clone(),
            latch: entry.latch.as_ref().map(WireLatch::from),
        }
    }
}

impl From<WireQueueEntry> for QueueEntry {
    fn from(wire: WireQueueEntry) -> Self {
        let mut entry = QueueEntry::new(
            EntryId(wire.id),
            wire.position,
            wire.state.into(),
            wire.priority,
            waits_from(wire.waits),
            wire.payload,
            wire.added_at,
        )
        .with_realm(wire.realm);
        entry.set_pin(wire.pin);
        entry.latch = wire.latch.map(Into::into);
        entry
    }
}

/// [`Cooldown`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireCooldown {
    site: String,
    provider: String,
    route: String,
    #[serde(with = "instant")]
    until_at: OffsetDateTime,
    reason: String,
    retry_after_seconds: Option<u64>,
    rounds: u64,
    #[serde(with = "instant")]
    recorded_at: OffsetDateTime,
    probe: bool,
}

impl From<&Cooldown> for WireCooldown {
    fn from(row: &Cooldown) -> Self {
        Self {
            site: row.site.clone(),
            provider: row.provider.clone(),
            route: row.route.clone(),
            until_at: row.until_at,
            reason: row.reason.clone(),
            retry_after_seconds: row.retry_after_seconds,
            rounds: row.rounds,
            recorded_at: row.recorded_at,
            probe: row.probe,
        }
    }
}

impl From<WireCooldown> for Cooldown {
    fn from(row: WireCooldown) -> Self {
        Self {
            site: row.site,
            provider: row.provider,
            route: row.route,
            until_at: row.until_at,
            reason: row.reason,
            retry_after_seconds: row.retry_after_seconds,
            rounds: row.rounds,
            recorded_at: row.recorded_at,
            probe: row.probe,
        }
    }
}

pub(crate) fn cooldowns_of(rows: &[Cooldown]) -> Vec<WireCooldown> {
    rows.iter().map(WireCooldown::from).collect()
}

pub(crate) fn cooldowns_from(rows: Vec<WireCooldown>) -> Vec<Cooldown> {
    rows.into_iter().map(Cooldown::from).collect()
}

/// [`Held`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireHeld {
    max_seconds: u64,
}

impl From<Held> for WireHeld {
    fn from(held: Held) -> Self {
        Self {
            max_seconds: held.max_seconds,
        }
    }
}

impl From<WireHeld> for Held {
    fn from(held: WireHeld) -> Self {
        Held {
            max_seconds: held.max_seconds,
        }
    }
}

/// [`CooldownApply`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireCooldownApply {
    inserted: u64,
    active_held: u64,
    newly_inserted_held: u64,
}

impl From<CooldownApply> for WireCooldownApply {
    fn from(apply: CooldownApply) -> Self {
        Self {
            inserted: apply.inserted,
            active_held: apply.active_held,
            newly_inserted_held: apply.newly_inserted_held,
        }
    }
}

impl From<WireCooldownApply> for CooldownApply {
    fn from(apply: WireCooldownApply) -> Self {
        Self {
            inserted: apply.inserted,
            active_held: apply.active_held,
            newly_inserted_held: apply.newly_inserted_held,
        }
    }
}

/// [`RoundAppend`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WireRoundAppend {
    Written,
    NoTable,
}

impl From<RoundAppend> for WireRoundAppend {
    fn from(append: RoundAppend) -> Self {
        match append {
            RoundAppend::Written => Self::Written,
            RoundAppend::NoTable => Self::NoTable,
        }
    }
}

impl From<WireRoundAppend> for RoundAppend {
    fn from(append: WireRoundAppend) -> Self {
        match append {
            WireRoundAppend::Written => Self::Written,
            WireRoundAppend::NoTable => Self::NoTable,
        }
    }
}

/// [`LiftGrant`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireLiftGrant {
    id: i64,
    command_id: String,
    run_id: String,
    effect_id: String,
    site: String,
    rounds: u64,
    probe: String,
    provider: String,
    route: String,
    #[serde(with = "instant")]
    until_at: OffsetDateTime,
    operator: String,
    reason: String,
    #[serde(with = "instant")]
    recorded_at: OffsetDateTime,
}

impl From<&LiftGrant> for WireLiftGrant {
    fn from(grant: &LiftGrant) -> Self {
        Self {
            id: grant.id.0,
            command_id: grant.command_id.clone(),
            run_id: grant.run_id.clone(),
            effect_id: grant.effect_id.clone(),
            site: grant.site.clone(),
            rounds: grant.rounds,
            probe: grant.probe.clone(),
            provider: grant.provider.clone(),
            route: grant.route.clone(),
            until_at: grant.until_at,
            operator: grant.operator.clone(),
            reason: grant.reason.clone(),
            recorded_at: grant.recorded_at,
        }
    }
}

impl From<WireLiftGrant> for LiftGrant {
    fn from(grant: WireLiftGrant) -> Self {
        Self {
            id: LiftId(grant.id),
            command_id: grant.command_id,
            run_id: grant.run_id,
            effect_id: grant.effect_id,
            site: grant.site,
            rounds: grant.rounds,
            probe: grant.probe,
            provider: grant.provider,
            route: grant.route,
            until_at: grant.until_at,
            operator: grant.operator,
            reason: grant.reason,
            recorded_at: grant.recorded_at,
        }
    }
}

/// [`AnsweredLift`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireAnsweredLift {
    grant: WireLiftGrant,
    #[serde(with = "instant")]
    answered_at: OffsetDateTime,
}

/// [`EffectLifts`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireEffectLifts {
    unconsumed: Vec<WireLiftGrant>,
    answered: Vec<WireAnsweredLift>,
}

impl From<&EffectLifts> for WireEffectLifts {
    fn from(lifts: &EffectLifts) -> Self {
        Self {
            unconsumed: lifts.unconsumed.iter().map(WireLiftGrant::from).collect(),
            answered: lifts
                .answered
                .iter()
                .map(|answered| WireAnsweredLift {
                    grant: WireLiftGrant::from(&answered.grant),
                    answered_at: answered.answered_at,
                })
                .collect(),
        }
    }
}

impl From<WireEffectLifts> for EffectLifts {
    fn from(lifts: WireEffectLifts) -> Self {
        Self {
            unconsumed: lifts.unconsumed.into_iter().map(LiftGrant::from).collect(),
            answered: lifts
                .answered
                .into_iter()
                .map(|answered| AnsweredLift {
                    grant: answered.grant.into(),
                    answered_at: answered.answered_at,
                })
                .collect(),
        }
    }
}
