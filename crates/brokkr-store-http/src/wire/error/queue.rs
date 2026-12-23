//! The queue's refusals on the wire: the entry commands' and the judged
//! claim's, each a closed table rebuilt as the same [`QueueRefusal`].

use brokkr_store::{EntryId, Generation, QueueRefusal, StoreError, UnwrittenHold};
use serde::{Deserialize, Serialize};

use super::{WireCoreRefusal, WireError};
use crate::wire::WireLatch;

/// The refusals of a command on one queue entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireEntryRefusal {
    InvalidRealmName(String),
    UnknownEntry(i64),
    UnknownWait(i64),
    DuplicateWait(i64),
    AlreadyHeld(i64),
    NotHeld(i64),
    Held(i64),
    Claimed {
        entry: i64,
        run: String,
    },
    Dropped(i64),
    Unstarted(i64),
    RunTaken {
        run: String,
        entry: i64,
    },
    PinMoved {
        entry: i64,
    },
    LatchMoved {
        entry: i64,
        standing: Option<WireLatch>,
    },
    Unmeasured {
        entry: i64,
    },
}

/// The refusals of a claim, a start's route fence and a cool-down lift.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum WireClaimRefusal {
    Launching(i64),
    InFlight(i64),
    BlankWorker,
    Reentered,
    Superseded(i64),
    Unseen(i64),
    SchemaMismatch { found: u32 },
    StartHeld(WireHold),
    ProbeHoldUnstorable(WireHold),
    ProbeHoldContended(WireHold),
    LiftUnstorable,
    LiftAlreadyConsumed { lift: i64 },
}

/// [`UnwrittenHold`] on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireHold {
    run_id: String,
    provider: String,
    route: String,
}

impl From<UnwrittenHold> for WireHold {
    fn from(hold: UnwrittenHold) -> Self {
        Self {
            run_id: hold.run_id,
            provider: hold.provider,
            route: hold.route,
        }
    }
}

impl From<WireHold> for Box<UnwrittenHold> {
    fn from(hold: WireHold) -> Self {
        Box::new(UnwrittenHold {
            run_id: hold.run_id,
            provider: hold.provider,
            route: hold.route,
        })
    }
}

/// A queue refusal on the wire: an entry command's, a claim's, or its
/// text.
pub(super) fn wire_of(refusal: QueueRefusal) -> WireError {
    let core = match refusal {
        QueueRefusal::ProbeHoldUnsettled(_) => WireCoreRefusal::ProbeHoldUnserved,
        QueueRefusal::InvalidRealmName(name) => {
            WireCoreRefusal::Entry(WireEntryRefusal::InvalidRealmName(name))
        }
        other => entry_of(other)
            .map(WireCoreRefusal::Entry)
            .or_else(|refusal| claim_of(refusal).map(WireCoreRefusal::Claim))
            .unwrap_or_else(|refusal| WireCoreRefusal::Other {
                message: StoreError::Queue(refusal).to_string(),
            }),
    };
    WireError::Core(core)
}

fn entry_of(refusal: QueueRefusal) -> Result<WireEntryRefusal, QueueRefusal> {
    Ok(match refusal {
        QueueRefusal::UnknownEntry(id) => WireEntryRefusal::UnknownEntry(id.0),
        QueueRefusal::UnknownWait(id) => WireEntryRefusal::UnknownWait(id.0),
        QueueRefusal::DuplicateWait(id) => WireEntryRefusal::DuplicateWait(id.0),
        QueueRefusal::AlreadyHeld(id) => WireEntryRefusal::AlreadyHeld(id.0),
        QueueRefusal::NotHeld(id) => WireEntryRefusal::NotHeld(id.0),
        QueueRefusal::Held(id) => WireEntryRefusal::Held(id.0),
        QueueRefusal::Claimed { entry, run } => WireEntryRefusal::Claimed {
            entry: entry.0,
            run,
        },
        QueueRefusal::Dropped(id) => WireEntryRefusal::Dropped(id.0),
        QueueRefusal::Unstarted(id) => WireEntryRefusal::Unstarted(id.0),
        QueueRefusal::RunTaken { run, entry } => WireEntryRefusal::RunTaken {
            run,
            entry: entry.0,
        },
        QueueRefusal::LatchMoved { entry, standing } => WireEntryRefusal::LatchMoved {
            entry: entry.0,
            standing: standing.as_ref().map(Into::into),
        },
        QueueRefusal::PinMoved { entry } => WireEntryRefusal::PinMoved { entry: entry.0 },
        QueueRefusal::Unmeasured { entry } => WireEntryRefusal::Unmeasured { entry: entry.0 },
        other => return Err(other),
    })
}

fn claim_of(refusal: QueueRefusal) -> Result<WireClaimRefusal, QueueRefusal> {
    Ok(match refusal {
        QueueRefusal::Launching(id) => WireClaimRefusal::Launching(id.0),
        QueueRefusal::InFlight(id) => WireClaimRefusal::InFlight(id.0),
        QueueRefusal::BlankWorker => WireClaimRefusal::BlankWorker,
        QueueRefusal::Reentered => WireClaimRefusal::Reentered,
        QueueRefusal::Superseded(generation) => WireClaimRefusal::Superseded(generation.0),
        QueueRefusal::Unseen(id) => WireClaimRefusal::Unseen(id.0),
        QueueRefusal::SchemaMismatch { found } => WireClaimRefusal::SchemaMismatch { found },
        QueueRefusal::StartHeld(hold) => WireClaimRefusal::StartHeld((*hold).into()),
        QueueRefusal::ProbeHoldUnstorable(hold) => {
            WireClaimRefusal::ProbeHoldUnstorable((*hold).into())
        }
        QueueRefusal::ProbeHoldContended(hold) => {
            WireClaimRefusal::ProbeHoldContended((*hold).into())
        }
        QueueRefusal::LiftUnstorable => WireClaimRefusal::LiftUnstorable,
        QueueRefusal::LiftAlreadyConsumed { lift } => {
            WireClaimRefusal::LiftAlreadyConsumed { lift }
        }
        other => return Err(other),
    })
}

impl From<WireEntryRefusal> for QueueRefusal {
    fn from(refusal: WireEntryRefusal) -> Self {
        match refusal {
            WireEntryRefusal::InvalidRealmName(name) => Self::InvalidRealmName(name),
            WireEntryRefusal::UnknownEntry(id) => Self::UnknownEntry(EntryId(id)),
            WireEntryRefusal::UnknownWait(id) => Self::UnknownWait(EntryId(id)),
            WireEntryRefusal::DuplicateWait(id) => Self::DuplicateWait(EntryId(id)),
            WireEntryRefusal::AlreadyHeld(id) => Self::AlreadyHeld(EntryId(id)),
            WireEntryRefusal::NotHeld(id) => Self::NotHeld(EntryId(id)),
            WireEntryRefusal::Held(id) => Self::Held(EntryId(id)),
            WireEntryRefusal::Claimed { entry, run } => Self::Claimed {
                entry: EntryId(entry),
                run,
            },
            WireEntryRefusal::Dropped(id) => Self::Dropped(EntryId(id)),
            WireEntryRefusal::Unstarted(id) => Self::Unstarted(EntryId(id)),
            WireEntryRefusal::RunTaken { run, entry } => Self::RunTaken {
                run,
                entry: EntryId(entry),
            },
            WireEntryRefusal::LatchMoved { entry, standing } => Self::LatchMoved {
                entry: EntryId(entry),
                standing: standing.map(Into::into),
            },
            WireEntryRefusal::PinMoved { entry } => Self::PinMoved {
                entry: EntryId(entry),
            },
            WireEntryRefusal::Unmeasured { entry } => Self::Unmeasured {
                entry: EntryId(entry),
            },
        }
    }
}

impl From<WireClaimRefusal> for QueueRefusal {
    fn from(refusal: WireClaimRefusal) -> Self {
        match refusal {
            WireClaimRefusal::Launching(id) => Self::Launching(EntryId(id)),
            WireClaimRefusal::InFlight(id) => Self::InFlight(EntryId(id)),
            WireClaimRefusal::BlankWorker => Self::BlankWorker,
            WireClaimRefusal::Reentered => Self::Reentered,
            WireClaimRefusal::Superseded(generation) => Self::Superseded(Generation(generation)),
            WireClaimRefusal::Unseen(id) => Self::Unseen(EntryId(id)),
            WireClaimRefusal::SchemaMismatch { found } => Self::SchemaMismatch { found },
            WireClaimRefusal::StartHeld(hold) => Self::StartHeld(hold.into()),
            WireClaimRefusal::ProbeHoldUnstorable(hold) => Self::ProbeHoldUnstorable(hold.into()),
            WireClaimRefusal::ProbeHoldContended(hold) => Self::ProbeHoldContended(hold.into()),
            WireClaimRefusal::LiftUnstorable => Self::LiftUnstorable,
            WireClaimRefusal::LiftAlreadyConsumed { lift } => Self::LiftAlreadyConsumed { lift },
        }
    }
}
