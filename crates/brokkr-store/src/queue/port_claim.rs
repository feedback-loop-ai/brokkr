//! The storage port's judged claim over SQLite queue storage (decision 0130
//! ruling 3), shared by [`crate::ports::SqlitePorts`] and
//! [`crate::ports::SqliteCoordinationStore`].
//!
//! It is the existing claim's rules (decision 0095), read through the port:
//! one `Immediate` transaction fenced by the journal's latest holder, one
//! entry launching at a time, the cool-down rows read inside it, and the
//! caller's judge offered each queued entry no latch holds. The claim
//! journals a `claim` command by the worker and writes the `queue_claims`
//! row [`PORT_DIGEST`] marks. The port dispatcher holds that claim's lease
//! (`worker`, `generation`), starts the entry with `queue_entry` stamped in
//! its manifest, and links or reclaims/holds it through the fenced port claim
//! helpers; if a dispatcher crashes mid-flight, the next dispatcher's
//! reconciliation (decision 0095 ruling 3) adopts any run carrying the entry
//! and claim generation or returns an unstarted entry to its place by an
//! uncounted `reclaim`.

use std::num::NonZeroU32;

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use super::claim::{Disposal, StartRefusal, Step};
use super::fair::claim_order;
use super::holder::latest;
use super::judged::{Backend, BoundBackend};
use super::{
    cooldown, launching_unlinked, leave_order, ordered_in_tx, queue_stored, record, record_at,
    set_standing, standing, Attribution, EntryId, EntryState, Generation, QueueRefusal, Standing,
};
use crate::ports::{
    lease_text, screen, validate_claim_request, Awaited, ClaimCheck, ClaimOutcome, ClaimRequest,
    Claimed, Judge, Pending, SqliteCoordinationStore,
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
    check: ClaimCheck<'_>,
) -> Result<ClaimOutcome, StoreError> {
    claim_next_bound(
        BoundBackend::journal(conn, Backend::JOURNAL),
        ask,
        judge,
        check,
    )
}

/// Claim the first queued entry `judge` admits on a split coordination store.
pub(crate) fn claim_next_at_coordination(
    store: &SqliteCoordinationStore,
    ask: &ClaimRequest<'_>,
    judge: Judge<'_>,
    check: ClaimCheck<'_>,
) -> Result<ClaimOutcome, StoreError> {
    claim_next_bound(BoundBackend::coordination(store), ask, judge, check)
}

/// Claim the first queued entry `judge` admits, as `ask` says.
fn claim_next_bound(
    target: BoundBackend<'_>,
    ask: &ClaimRequest<'_>,
    judge: Judge<'_>,
    check: ClaimCheck<'_>,
) -> Result<ClaimOutcome, StoreError> {
    let at = validate_claim_request(ask)?;
    let tx = Transaction::new_unchecked(target.conn(), TransactionBehavior::Immediate)?;
    let stored = queue_stored(&tx)?;
    latest(&tx, ask.generation)?;
    if let Some(other) = launching_unlinked(&tx)? {
        return Err(QueueRefusal::InFlight(other).into());
    }
    let stored = stored.expect("queue schema stored");
    let cooling = cooldown::in_force_bound(target, at.unix_timestamp(), stored)?;
    let mut queued = queued_in_order(&tx)?.into_iter();
    let screened = screen(|_| Ok(queued.next()), &cooling, judge)?;
    let by = Attribution {
        operator: ask.worker,
        reason: "realm drift latched during port admission",
    };
    // `screen` latches only entries `queued_in_order` read queued, unlatched
    // and at their standing pin inside this same IMMEDIATE transaction, so
    // no latch refusal can arise here and any error fails the claim closed.
    // `claim_next_never_rejudges_an_entry_latched_before_the_claim` binds
    // that read.
    check(screened.judged)?;
    for &(entry_id, seen, ref finding) in &screened.latched {
        super::beside::latch_in_tx(&tx, entry_id, finding, seen, by)?;
    }
    let outcome = screened.into_outcome(|pending| mark(&tx, ask, pending))?;
    tx.commit()?;
    Ok(outcome)
}

/// Each entry that waits unheld and unlatched, in dispatch order, with
/// what its awaited entries have come to.
fn queued_in_order(tx: &Transaction<'_>) -> Result<Vec<Pending>, StoreError> {
    let entries = ordered_in_tx(tx, &mut || {}, claim_order)?;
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
        let seen = entry.seen();
        queued.push(Pending {
            id: entry.id,
            priority: entry.priority,
            payload: entry.payload,
            added_at: entry.added_at,
            waits,
            seen,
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

fn latest_port_claim(
    tx: &Transaction<'_>,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    allow_successor: bool,
) -> Result<(i64, i64, String), StoreError> {
    let _ = queue_stored(tx)?;
    latest(tx, generation)?;
    let sql = "SELECT c.seq, c.generation, cmd.operator
         FROM queue_entries e
         JOIN queue_claims c ON c.entry_id = e.entry_id
         JOIN queue_commands cmd ON cmd.seq = c.seq
         WHERE e.entry_id = ?1
           AND e.state = 'launching'
           AND e.run_id IS NULL
         ORDER BY c.seq DESC
         LIMIT 1";
    let found: Option<(i64, i64, String)> = tx
        .query_row(sql, params![entry.0], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    let Some((seq, rec_gen, rec_worker)) = found else {
        return Err(QueueRefusal::Superseded(generation).into());
    };
    let matches = if allow_successor {
        rec_gen <= generation.0
    } else {
        lease_text(&rec_worker, Generation(rec_gen)) == lease_text(worker, generation)
    };
    if !matches {
        return Err(QueueRefusal::Superseded(generation).into());
    }
    Ok((seq, rec_gen, rec_worker))
}

/// Check whether `(entry, worker, generation)` still stands as an unlinked
/// `launching` claim under the latest holder generation.
pub(crate) fn claim_lease_stands_conn(
    conn: &Connection,
    entry: EntryId,
    worker: &str,
    generation: Generation,
) -> Result<bool, StoreError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred)?;
    let stands = match latest_port_claim(&tx, entry, worker, generation, false) {
        Ok(_) => true,
        Err(StoreError::Queue(QueueRefusal::Superseded(_))) => false,
        Err(err) => return Err(err),
    };
    tx.commit()?;
    Ok(stands)
}

pub(crate) fn link_port_claim_mode(
    conn: &Connection,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    run_id: &str,
    reason: &str,
    allow_successor: bool,
) -> Result<(), StoreError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let (seq, rec_gen, rec_worker) =
        latest_port_claim(&tx, entry, worker, generation, allow_successor)?;
    let taken: Option<i64> = tx
        .query_row(
            "SELECT entry_id FROM queue_entries WHERE run_id = ?1",
            params![run_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(other) = taken {
        return Err(QueueRefusal::RunTaken {
            run: run_id.to_string(),
            entry: EntryId(other),
        }
        .into());
    }
    tx.execute(
        "UPDATE queue_entries SET run_id = ?1 WHERE entry_id = ?2",
        params![run_id, entry.0],
    )?;
    leave_order(&tx, entry)?;
    let by = Attribution {
        operator: worker,
        reason,
    };
    let link_seq = record(&tx, entry, Step::Link.word(), None, by)?;
    // Without `allow_successor`, `latest_port_claim` has already refused any
    // claim whose lease is not this worker's, so only a successor differs.
    let same_owner = lease_text(&rec_worker, Generation(rec_gen)) == lease_text(worker, generation);
    if same_owner {
        tx.execute(
            "UPDATE queue_claims SET run_id = ?1 WHERE seq = ?2",
            params![run_id, seq],
        )?;
    } else {
        tx.execute(
            "INSERT INTO queue_claims (seq, entry_id, generation, digest, run_id)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![link_seq, entry.0, generation.0, PORT_DIGEST, run_id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn reclaim_port_claim_mode(
    conn: &Connection,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    reason: &str,
    allow_successor: bool,
) -> Result<(), StoreError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let _ = latest_port_claim(&tx, entry, worker, generation, allow_successor)?;
    set_standing(&tx, entry, Standing::Queued)?;
    let by = Attribution {
        operator: worker,
        reason,
    };
    let _ = record(&tx, entry, Step::Reclaim.word(), None, by)?;
    tx.commit()?;
    Ok(())
}

/// Return a port-claimed `launching` entry to `queued` under `(worker, generation)`.
pub(crate) fn reclaim_port_claim(
    conn: &Connection,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    reason: &str,
) -> Result<(), StoreError> {
    reclaim_port_claim_mode(conn, entry, worker, generation, reason, false)
}

/// Uncounted reclaim of a stranded `launching` entry from an older generation
/// during reconciliation (decision 0095 ruling 3).
pub(crate) fn reconcile_reclaim_port_claim(
    conn: &Connection,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    reason: &str,
) -> Result<(), StoreError> {
    reclaim_port_claim_mode(conn, entry, worker, generation, reason, true)
}

/// Count a failed start against a port-claimed `launching` entry: return it to
/// `queued` while under `bound`, or place it `held` once `refused` reaches
/// `bound` so broken entries never spin forever blocking later work.
pub(crate) fn fail_port_claim(
    conn: &Connection,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    refused: Option<StartRefusal>,
    bound: NonZeroU32,
    reason: &str,
) -> Result<Disposal, StoreError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let _ = latest_port_claim(&tx, entry, worker, generation, false)?;
    const PRIOR_REFUSALS_SQL: &str = "SELECT COUNT(*) FROM queue_refusals WHERE entry_id = ?1
        AND seq > COALESCE((SELECT MAX(seq) FROM queue_commands
        WHERE entry_id = ?1 AND command = ?2), 0)";
    let args = params![entry.0, super::QueueCommand::Release.word()];
    let prior: i64 = tx.query_row(PRIOR_REFUSALS_SQL, args, |row| row.get(0))?;
    let by = Attribution {
        operator: worker,
        reason,
    };
    let disposal =
        super::claim::dispose_refusal(&tx, entry, prior as u32, refused, bound, |tx, step| {
            record(tx, entry, step.word(), None, by)
        })?;
    tx.commit()?;
    Ok(disposal)
}

/// Return the latest recorded claim generation for `entry` in `queue_claims`.
pub(crate) fn entry_claim_generation_conn(
    conn: &Connection,
    entry: EntryId,
) -> Result<Option<Generation>, StoreError> {
    let _ = queue_stored(conn)?;
    let found: Option<i64> = conn
        .query_row(
            "SELECT generation FROM queue_claims WHERE entry_id = ?1 ORDER BY seq DESC LIMIT 1",
            params![entry.0],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.map(Generation))
}

/// Return the latest recorded `(lease_text, generation)` for `entry` in
/// `queue_claims` + `queue_commands`.
pub(crate) fn entry_claim_lease_conn(
    conn: &Connection,
    entry: EntryId,
) -> Result<Option<(String, Generation)>, StoreError> {
    let _ = queue_stored(conn)?;
    let found: Option<(String, i64)> = conn
        .query_row(
            "SELECT cmd.operator, c.generation
             FROM queue_claims c
             JOIN queue_commands cmd ON cmd.seq = c.seq
             WHERE c.entry_id = ?1
             ORDER BY c.seq DESC
             LIMIT 1",
            params![entry.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(found.map(|(worker, g)| (lease_text(&worker, Generation(g)), Generation(g))))
}

fn linked_port_claim(
    tx: &Transaction<'_>,
    entry: EntryId,
    generation: Generation,
    pin: Option<&crate::ports::EntryPin>,
) -> Result<(i64, i64, String), StoreError> {
    let _ = queue_stored(tx)?;
    latest(tx, generation)?;
    let found = match pin {
        None => tx
            .query_row(
                "SELECT c.seq, c.generation, cmd.operator
                     FROM queue_entries e
                     JOIN queue_claims c ON c.entry_id = e.entry_id
                     JOIN queue_commands cmd ON cmd.seq = c.seq
                     WHERE e.entry_id = ?1
                       AND e.state = 'launching'
                       AND e.run_id IS NOT NULL
                     ORDER BY c.seq DESC
                     LIMIT 1",
                params![entry.0],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?,
        Some(pin) => {
            let expected_run = match pin {
                crate::ports::EntryPin::Claimed(run) => Some(run.as_str()),
                crate::ports::EntryPin::NotClaimed => None,
            };
            tx.query_row(
                "SELECT c.seq, c.generation, cmd.operator
                     FROM queue_entries e
                     JOIN queue_claims c ON c.entry_id = e.entry_id
                     JOIN queue_commands cmd ON cmd.seq = c.seq
                     WHERE e.entry_id = ?1
                       AND e.state = 'launching'
                       AND e.run_id IS NOT NULL
                       AND e.state = ?2
                       AND e.run_id IS ?3
                     ORDER BY c.seq DESC
                     LIMIT 1",
                params![entry.0, "launching", expected_run],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
        }
    };
    found.ok_or_else(|| QueueRefusal::Superseded(generation).into())
}

pub(crate) enum LinkedStep<'a> {
    Adopt(&'a str),
    Spawn,
}

/// Transfer a linked, unspawned claim or record its driver spawn. Both
/// steps require the latest dispatch holder (decisions 0095 and 0148).
pub(crate) fn advance_linked_port_claim(
    conn: &Connection,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    reason: &str,
    step: LinkedStep<'_>,
    pin: Option<&crate::ports::EntryPin>,
) -> Result<(), StoreError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let (claim_seq, rec_gen, rec_worker) = linked_port_claim(&tx, entry, generation, pin)?;
    let standing = lease_text(&rec_worker, Generation(rec_gen));
    let requested = lease_text(worker, generation);
    if matches!(step, LinkedStep::Spawn) && standing != requested {
        return Err(QueueRefusal::Superseded(generation).into());
    }
    let spawned = spawned_since(&tx, entry, claim_seq)?;
    let by = Attribution {
        operator: worker,
        reason,
    };
    match step {
        LinkedStep::Adopt(expected) => adopt_linked_port_claim(
            &tx,
            entry,
            (generation, rec_gen),
            (&standing, &requested, expected),
            spawned,
            by,
        )?,
        LinkedStep::Spawn => {
            if !spawned {
                record(&tx, entry, Step::Spawn.word(), None, by)?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

fn adopt_linked_port_claim(
    tx: &Transaction<'_>,
    entry: EntryId,
    (generation, rec_gen): (Generation, i64),
    (standing, requested, expected): (&str, &str, &str),
    spawned: bool,
    by: Attribution<'_>,
) -> Result<(), StoreError> {
    if spawned || standing != expected || rec_gen > generation.0 {
        return Err(QueueRefusal::Superseded(generation).into());
    }
    if standing != requested {
        let seq = record(tx, entry, Step::Adopt.word(), None, by)?;
        tx.execute(
            "INSERT INTO queue_claims (seq, entry_id, generation, digest, run_id)
             VALUES (?1, ?2, ?3, ?4, NULL)",
            params![seq, entry.0, generation.0, PORT_DIGEST],
        )?;
    }
    Ok(())
}

/// Return whether `entry`'s latest claim already has a recorded `spawn` row in
/// `queue_commands`.
pub(crate) fn entry_spawned_conn(conn: &Connection, entry: EntryId) -> Result<bool, StoreError> {
    let _ = queue_stored(conn)?;
    let claim_seq: Option<i64> = conn
        .query_row(
            "SELECT seq FROM queue_claims WHERE entry_id = ?1 ORDER BY seq DESC LIMIT 1",
            params![entry.0],
            |row| row.get(0),
        )
        .optional()?;
    let Some(claim_seq) = claim_seq else {
        return Ok(false);
    };
    spawned_since(conn, entry, claim_seq)
}

/// Whether `entry` recorded a `spawn` command after its claim at `claim_seq`.
fn spawned_since(conn: &Connection, entry: EntryId, claim_seq: i64) -> Result<bool, StoreError> {
    let sql =
        "SELECT EXISTS(SELECT 1 FROM queue_commands WHERE entry_id = ?1 AND command = ?2 AND seq > ?3)";
    let args = params![entry.0, Step::Spawn.word(), claim_seq];
    Ok(conn.query_row(sql, args, |r| r.get(0))?)
}
