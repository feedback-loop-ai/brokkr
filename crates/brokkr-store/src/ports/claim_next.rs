//! The judged claim of [`CoordinationStore::claim_next`] (decision 0130
//! rulings 1 and 2).
//!
//! A claim never admits by itself: the caller hands a `judge`, each pending
//! entry is offered to it in dispatch order with the facts the claim read in
//! its own transaction, and only an entry the judge admits is claimed. A
//! backend owns locking and the writes; this module owns the one loop that
//! walks the queue, so a backend cannot claim an entry the judge did not
//! see (decision 0071 ruling 5).

use time::OffsetDateTime;

use crate::{Cooldown, EntryId, EntryState, Generation, QueueRefusal, Seen, StoreError, Wait};

use super::parse_clock;

/// Which worker claims, under which lease generation, at which instant.
#[derive(Debug, Clone, Copy)]
pub struct ClaimRequest<'a> {
    /// The claimant's identity; never blank.
    pub worker: &'a str,
    /// The lease generation the claimant holds (decision 0095 ruling 2):
    /// a SQLite journal refuses a claim unless it is the journal's latest
    /// holder, and a PostgreSQL claim records it beside the worker.
    pub generation: Generation,
    /// The RFC 3339 instant the claim is taken at, which cool-downs are
    /// read in force at.
    pub now: &'a str,
}

/// One wait of a candidate, with what its awaited entry has come to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Awaited {
    pub wait: Wait,
    pub state: EntryState,
}

/// What a judge reads of one pending entry, inside the claim's own
/// transaction.
#[derive(Debug, Clone, Copy)]
pub struct ClaimCandidate<'a> {
    pub id: EntryId,
    pub priority: i64,
    /// The launch, as the runtime encoded it.
    pub payload: &'a str,
    pub added_at: &'a str,
    pub waits: &'a [Awaited],
    /// Every provider cool-down in force at the claim's instant.
    pub cooling: &'a [Cooldown],
    /// The exact pin/latch revision read for this candidate inside the claim transaction.
    pub seen: Seen,
}

/// A judge's word on one candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judgement {
    /// The entry may start now: claim it.
    Admit,
    /// The entry waits: leave it queued and offer the next.
    Defer,
    /// The entry drifted from its pinned realm map: durably latch it inside the
    /// claim transaction against the exact `Seen` revision read for this
    /// candidate and offer the next pending entry.
    Latch(String),
}

/// An entry as a backend read it pending, before any claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub id: EntryId,
    pub priority: i64,
    pub payload: String,
    pub added_at: String,
    pub waits: Vec<Awaited>,
    pub seen: Seen,
}

/// The entry a claim took, and the lease it took it under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claimed {
    pub id: EntryId,
    pub priority: i64,
    pub payload: String,
    pub added_at: String,
    pub waits: Vec<Wait>,
    pub worker: String,
    pub generation: Generation,
    pub claimed_at: String,
}

/// How a judged claim ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimOutcome {
    /// No pending entry was offered to the judge: the queue holds none, or
    /// every pending entry is locked by another worker's claim.
    Empty,
    /// `judged` pending entries were offered and the judge deferred each.
    Deferred { judged: u32 },
    /// The judge admitted an entry and it is now `launching` under the
    /// worker's lease.
    Claimed(Claimed),
}

/// The judge a claim is handed: a closure seam, never a default.
pub type Judge<'a> = &'a mut dyn FnMut(&ClaimCandidate<'_>) -> Judgement;

/// A claim's final check, after screening and before either a latch or a claim
/// can be written. The argument counts the candidates offered to the judge.
pub type ClaimCheck<'a> = &'a mut dyn FnMut(u32) -> Result<(), StoreError>;

/// The place after which a backend reads the next pending entry: the last
/// offered entry's priority and id, `None` before the first.
pub type After = Option<(i64, EntryId)>;

/// What the walk of the queue found.
#[derive(Debug)]
pub struct Screened {
    pub admitted: Option<Pending>,
    pub judged: u32,
    /// Candidates the judge marked with [`Judgement::Latch`], carrying the exact
    /// [`Seen`] revision observed inside the claim transaction.
    pub latched: Vec<(EntryId, Seen, String)>,
}

/// Refuse a request whose worker is blank or whose instant is no RFC 3339
/// time, before any backend opens a transaction, and read the instant.
pub fn validate_claim_request(ask: &ClaimRequest<'_>) -> Result<OffsetDateTime, StoreError> {
    if ask.worker.trim().is_empty() {
        return Err(QueueRefusal::BlankWorker.into());
    }
    parse_clock(ask.now)
}

impl Pending {
    fn candidate<'a>(&'a self, cooling: &'a [Cooldown]) -> ClaimCandidate<'a> {
        ClaimCandidate {
            id: self.id,
            priority: self.priority,
            payload: &self.payload,
            added_at: &self.added_at,
            waits: &self.waits,
            cooling,
            seen: self.seen,
        }
    }

    /// The entry as claimed by `ask`.
    pub fn claimed(self, ask: &ClaimRequest<'_>) -> Claimed {
        Claimed {
            id: self.id,
            priority: self.priority,
            payload: self.payload,
            added_at: self.added_at,
            waits: self.waits.into_iter().map(|awaited| awaited.wait).collect(),
            worker: ask.worker.to_string(),
            generation: ask.generation,
            claimed_at: ask.now.to_string(),
        }
    }
}

/// Offer each pending entry `next` reads, in dispatch order, to `judge`
/// until one is admitted.
pub fn screen(
    mut next: impl FnMut(After) -> Result<Option<Pending>, StoreError>,
    cooling: &[Cooldown],
    judge: Judge<'_>,
) -> Result<Screened, StoreError> {
    let mut after = None;
    let mut judged = 0u32;
    let mut latched = Vec::new();
    while let Some(pending) = next(after)? {
        judged += 1;
        match judge(&pending.candidate(cooling)) {
            Judgement::Admit => {
                return Ok(Screened {
                    admitted: Some(pending),
                    judged,
                    latched,
                });
            }
            Judgement::Defer => {}
            Judgement::Latch(finding) => {
                latched.push((pending.id, pending.seen, finding));
            }
        }
        after = Some((pending.priority, pending.id));
    }
    Ok(Screened {
        admitted: None,
        judged,
        latched,
    })
}

impl Screened {
    /// The claim's outcome, `mark` writing the admitted entry's claim.
    pub fn into_outcome(
        self,
        mark: impl FnOnce(Pending) -> Result<Claimed, StoreError>,
    ) -> Result<ClaimOutcome, StoreError> {
        match (self.admitted, self.judged) {
            (Some(pending), _) => mark(pending).map(ClaimOutcome::Claimed),
            (None, 0) => Ok(ClaimOutcome::Empty),
            (None, judged) => Ok(ClaimOutcome::Deferred { judged }),
        }
    }
}
