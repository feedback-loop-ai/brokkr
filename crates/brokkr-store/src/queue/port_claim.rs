//! The storage port's judged claim over SQLite queue storage (decision 0130
//! ruling 3), shared by [`crate::ports::SqlitePorts`] and
//! [`crate::ports::SqliteCoordinationStore`].
//!
//! It is the existing claim's rules (decision 0095), read through the port:
//! one `Immediate` transaction fenced by the journal's latest holder, one
//! entry launching at a time, the cool-down rows read inside it, and the
//! caller's judge offered each queued entry no latch holds. The claim
//! journals a `claim` command by the worker and writes the `queue_claims`
//! row [`PORT_DIGEST`] marks. No dispatcher holds that claim's token, so a
//! dispatcher never starts the entry: until it settles, a claim of any
//! entry is refused as in flight, and the next dispatcher's reconciliation
//! (decision 0095 ruling 3) finds it launching with no run and returns it to
//! its place by an uncounted `reclaim`.

use rusqlite::{params, Connection, Transaction, TransactionBehavior};

use super::claim::Step;
use super::holder::latest;
use super::judged::{Backend, BoundBackend};
use super::{
    cooldown, launching_unlinked, list_in_tx, queue_stored, record_at, set_standing, standing,
    Attribution, EntryState, QueueRefusal, Standing,
};
use crate::ports::{
    screen, validate_claim_request, Awaited, ClaimOutcome, ClaimRequest, Claimed, Judge, Pending,
    SqliteCoordinationStore,
};
use crate::StoreError;

/// The digest a port claim records: no manifest digest reads as it, so
/// were the entry ever started under [`crate::claim_stands`] it would be
/// refused as a moved bundle, never admitted by a pass that did not admit
/// it.
const PORT_DIGEST: &str = "port-claim";

/// Claim the first queued entry `judge` admits on a monolith journal.
pub(crate) fn claim_next_at_journal(
    conn: &Connection,
    ask: &ClaimRequest<'_>,
    judge: Judge<'_>,
) -> Result<ClaimOutcome, StoreError> {
    claim_next_bound(BoundBackend::journal(conn, Backend::JOURNAL), ask, judge)
}

/// Claim the first queued entry `judge` admits on a split coordination store.
pub(crate) fn claim_next_at_coordination(
    store: &SqliteCoordinationStore,
    ask: &ClaimRequest<'_>,
    judge: Judge<'_>,
) -> Result<ClaimOutcome, StoreError> {
    claim_next_bound(BoundBackend::coordination(store), ask, judge)
}

/// Claim the first queued entry `judge` admits, as `ask` says.
fn claim_next_bound(
    target: BoundBackend<'_>,
    ask: &ClaimRequest<'_>,
    judge: Judge<'_>,
) -> Result<ClaimOutcome, StoreError> {
    let at = validate_claim_request(ask)?;
    let tx = Transaction::new_unchecked(target.conn(), TransactionBehavior::Immediate)?;
    let stored = queue_stored(&tx)?;
    latest(&tx, ask.generation)?;
    if let Some(other) = launching_unlinked(&tx)? {
        return Err(QueueRefusal::InFlight(other).into());
    }
    let cooling = match stored {
        Some(stored) => cooldown::in_force_bound(target, at.unix_timestamp(), stored)?,
        None => Vec::new(),
    };
    let mut queued = queued_in_order(&tx)?.into_iter();
    let outcome = screen(|_| Ok(queued.next()), &cooling, judge)?
        .into_outcome(|pending| mark(&tx, ask, pending))?;
    tx.commit()?;
    Ok(outcome)
}

/// Each entry that waits unheld and unlatched, in dispatch order, with
/// what its awaited entries have come to.
fn queued_in_order(tx: &Transaction<'_>) -> Result<Vec<Pending>, StoreError> {
    let entries = list_in_tx(tx, &mut || {})?;
    let mut queued = Vec::new();
    for entry in entries {
        if entry.state != EntryState::Queued || entry.latch.is_some() {
            continue;
        }
        let waits = entry
            .waits
            .iter()
            .map(|&wait| {
                let state = standing(tx, wait.entry)?;
                Ok(Awaited { wait, state })
            })
            .collect::<Result<_, StoreError>>()?;
        queued.push(Pending {
            id: entry.id,
            priority: entry.priority,
            payload: entry.payload,
            added_at: entry.added_at,
            waits,
        });
    }
    Ok(queued)
}

/// Journal the claim of `pending` by the worker, record its lease and
/// leave it launching.
fn mark(
    tx: &Transaction<'_>,
    ask: &ClaimRequest<'_>,
    pending: Pending,
) -> Result<Claimed, StoreError> {
    let by = Attribution {
        operator: ask.worker,
        reason: "claimed through the storage port",
    };
    let seq = record_at(tx, pending.id, Step::Claim.word(), None, by, ask.now)?;
    tx.execute(
        "INSERT INTO queue_claims (seq, entry_id, generation, digest) VALUES (?1, ?2, ?3, ?4)",
        params![seq, pending.id.0, ask.generation.0, PORT_DIGEST],
    )?;
    set_standing(tx, pending.id, Standing::Launching)?;
    Ok(pending.claimed(ask))
}
