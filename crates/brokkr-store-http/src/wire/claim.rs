//! The judged claim's wire forms (decision 0156 ruling 4): the candidate
//! snapshot a client judges, its judgement, the claim's outcome, and a
//! failed start's disposal.

use brokkr_store::ports::{Awaited, ClaimCandidate, ClaimOutcome, Claimed, EntryPin, Judgement};
use brokkr_store::{Cooldown, Disposal, EntryId, Generation, Seen, StartRefusal};
use serde::{Deserialize, Serialize};

use super::{
    cooldowns_from, cooldowns_of, waits_from, waits_of, Text, WireCooldown, WireEntryState,
    WireSeen, WireWait,
};

/// One wait of a candidate and its awaited entry's standing, on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireAwaited {
    wait: WireWait,
    state: WireEntryState,
}

/// What a judge read of one pending entry, as the server offered it: the
/// snapshot a client judges and the server compares, whole, with what it
/// offers inside the claim's own transaction before it honours the
/// judgement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireCandidate {
    id: i64,
    priority: i64,
    payload: String,
    added_at: String,
    waits: Vec<WireAwaited>,
    cooling: Vec<WireCooldown>,
    seen: WireSeen,
}

impl From<&ClaimCandidate<'_>> for WireCandidate {
    fn from(candidate: &ClaimCandidate<'_>) -> Self {
        Self {
            id: candidate.id.0,
            priority: candidate.priority,
            payload: candidate.payload.to_string(),
            added_at: candidate.added_at.to_string(),
            waits: candidate
                .waits
                .iter()
                .map(|awaited| WireAwaited {
                    wait: Text(awaited.wait),
                    state: WireEntryState::from(&awaited.state),
                })
                .collect(),
            cooling: cooldowns_of(candidate.cooling),
            seen: candidate.seen.into(),
        }
    }
}

/// A candidate snapshot read back into owned store types, so a client
/// can lend its judge a [`ClaimCandidate`] over it.
pub(crate) struct OwnedCandidate {
    id: EntryId,
    priority: i64,
    payload: String,
    added_at: String,
    waits: Vec<Awaited>,
    cooling: Vec<Cooldown>,
    seen: Seen,
}

impl From<WireCandidate> for OwnedCandidate {
    fn from(wire: WireCandidate) -> Self {
        Self {
            id: EntryId(wire.id),
            priority: wire.priority,
            payload: wire.payload,
            added_at: wire.added_at,
            waits: wire
                .waits
                .into_iter()
                .map(|awaited| Awaited {
                    wait: awaited.wait.0,
                    state: awaited.state.into(),
                })
                .collect(),
            cooling: cooldowns_from(wire.cooling),
            seen: wire.seen.into(),
        }
    }
}

impl OwnedCandidate {
    /// The candidate as a judge reads it.
    pub(crate) fn candidate(&self) -> ClaimCandidate<'_> {
        ClaimCandidate {
            id: self.id,
            priority: self.priority,
            payload: &self.payload,
            added_at: &self.added_at,
            waits: &self.waits,
            cooling: &self.cooling,
            seen: self.seen,
        }
    }
}

/// [`Judgement`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireJudgement {
    Admit,
    Defer,
    Latch(String),
}

impl From<Judgement> for WireJudgement {
    fn from(judgement: Judgement) -> Self {
        match judgement {
            Judgement::Admit => Self::Admit,
            Judgement::Defer => Self::Defer,
            Judgement::Latch(finding) => Self::Latch(finding),
        }
    }
}

impl From<WireJudgement> for Judgement {
    fn from(judgement: WireJudgement) -> Self {
        match judgement {
            WireJudgement::Admit => Self::Admit,
            WireJudgement::Defer => Self::Defer,
            WireJudgement::Latch(finding) => Self::Latch(finding),
        }
    }
}

/// [`Claimed`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireClaimed {
    id: i64,
    priority: i64,
    payload: String,
    added_at: String,
    waits: Vec<WireWait>,
    worker: String,
    generation: i64,
    claimed_at: String,
}

/// [`ClaimOutcome`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireClaimOutcome {
    Empty,
    Deferred { judged: u32 },
    Claimed(WireClaimed),
}

impl From<ClaimOutcome> for WireClaimOutcome {
    fn from(outcome: ClaimOutcome) -> Self {
        match outcome {
            ClaimOutcome::Empty => Self::Empty,
            ClaimOutcome::Deferred { judged } => Self::Deferred { judged },
            ClaimOutcome::Claimed(claimed) => Self::Claimed(WireClaimed {
                id: claimed.id.0,
                priority: claimed.priority,
                payload: claimed.payload,
                added_at: claimed.added_at,
                waits: waits_of(&claimed.waits),
                worker: claimed.worker,
                generation: claimed.generation.0,
                claimed_at: claimed.claimed_at,
            }),
        }
    }
}

impl From<WireClaimOutcome> for ClaimOutcome {
    fn from(outcome: WireClaimOutcome) -> Self {
        match outcome {
            WireClaimOutcome::Empty => Self::Empty,
            WireClaimOutcome::Deferred { judged } => Self::Deferred { judged },
            WireClaimOutcome::Claimed(claimed) => Self::Claimed(Claimed {
                id: EntryId(claimed.id),
                priority: claimed.priority,
                payload: claimed.payload,
                added_at: claimed.added_at,
                waits: waits_from(claimed.waits),
                worker: claimed.worker,
                generation: Generation(claimed.generation),
                claimed_at: claimed.claimed_at,
            }),
        }
    }
}

/// [`StartRefusal`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WireStartRefusal {
    Crossing,
    Compile,
    Unboxable,
}

impl From<StartRefusal> for WireStartRefusal {
    fn from(refusal: StartRefusal) -> Self {
        match refusal {
            StartRefusal::Crossing => Self::Crossing,
            StartRefusal::Compile => Self::Compile,
            StartRefusal::Unboxable => Self::Unboxable,
        }
    }
}

impl From<WireStartRefusal> for StartRefusal {
    fn from(refusal: WireStartRefusal) -> Self {
        match refusal {
            WireStartRefusal::Crossing => Self::Crossing,
            WireStartRefusal::Compile => Self::Compile,
            WireStartRefusal::Unboxable => Self::Unboxable,
        }
    }
}

/// [`Disposal`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireDisposal {
    Reclaimed(u32),
    Held(WireStartRefusal, u32),
}

impl From<Disposal> for WireDisposal {
    fn from(disposal: Disposal) -> Self {
        match disposal {
            Disposal::Reclaimed(count) => Self::Reclaimed(count),
            Disposal::Held(refusal, count) => Self::Held(refusal.into(), count),
        }
    }
}

impl From<WireDisposal> for Disposal {
    fn from(disposal: WireDisposal) -> Self {
        match disposal {
            WireDisposal::Reclaimed(count) => Self::Reclaimed(count),
            WireDisposal::Held(refusal, count) => Self::Held(refusal.into(), count),
        }
    }
}

/// [`EntryPin`] on the wire so a forwarding server carries its resolved entry
/// state to the upstream write (decision 0156 ruling 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireEntryPin {
    Claimed(String),
    NotClaimed,
}

impl From<&EntryPin> for WireEntryPin {
    fn from(pin: &EntryPin) -> Self {
        match pin {
            EntryPin::Claimed(run) => Self::Claimed(run.clone()),
            EntryPin::NotClaimed => Self::NotClaimed,
        }
    }
}

impl From<WireEntryPin> for EntryPin {
    fn from(pin: WireEntryPin) -> Self {
        match pin {
            WireEntryPin::Claimed(run) => Self::Claimed(run),
            WireEntryPin::NotClaimed => Self::NotClaimed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_claim_outcome_decodes_from_wire() {
        assert!(matches!(
            ClaimOutcome::from(WireClaimOutcome::Empty),
            ClaimOutcome::Empty
        ));
    }
}
