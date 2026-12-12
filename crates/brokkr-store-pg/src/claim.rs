//! The judged multi-worker claim over PostgreSQL (decision 0130 ruling
//! 4): `SELECT ... FOR UPDATE SKIP LOCKED` hands each concurrent worker
//! a different pending entry, and no entry is claimed that the caller's
//! judge did not admit.
//!
//! One transaction reads the cool-downs in force, then walks the pending
//! entries in dispatch order one locked row at a time, keyset-paged past
//! each entry the judge defers. Dispatch order is decision 0152's: the
//! realms take turns ([`Turns`]), each walking its own pending entries in
//! its own order. A row another worker's claim has locked is
//! skipped, never waited on; the rows this claim locked are released when it
//! commits, so a deferred entry is out of reach of other workers only for
//! the length of this claim.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};

use brokkr_store::ports::{
    lease_text, screen, validate_claim_request, After, Awaited, ClaimOutcome, ClaimRequest, Judge,
    Pending,
};
use brokkr_store::{
    turn_order, Attribution, EntryId, QueueRefusal, RealmTurn, Seen, StoreError, Turns, Wait,
};

use crate::config::PgConfig;
use crate::coordination::{
    claim_marks, cooldowns_at, decode_entry_state, decoded_opt_col, parse_wait_on,
    queue_latch_in_tx,
};
use crate::error::PgError;
use crate::lock_client;
use crate::locks::{advisory_key, lock_advisory_xact};
use crate::schema::{decode_pg_text, encode_pg_text};
use crate::wire::PgClient;

/// The coordination connection, and the thread whose claim holds it. A
/// claim runs its judge with the connection locked, and the lock is not
/// reentrant: a call the judge makes back on that thread is refused as
/// [`QueueRefusal::Reentered`], never left waiting for its own claim
/// (decision 0130 ruling 1). Every other thread waits for the connection.
pub(crate) struct CoordinationClient {
    client: Mutex<PgClient>,
    claimant: Mutex<Option<ThreadId>>,
    config: PgConfig,
}

/// Names this thread as the claimant until it is dropped, a judge's panic
/// included.
struct Claiming<'a>(&'a Mutex<Option<ThreadId>>);

fn claimant(of: &Mutex<Option<ThreadId>>) -> MutexGuard<'_, Option<ThreadId>> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Claiming<'_> {
    fn drop(&mut self) {
        *claimant(self.0) = None;
    }
}

impl CoordinationClient {
    pub(crate) fn new(client: Mutex<PgClient>, config: PgConfig) -> Self {
        Self {
            client,
            claimant: Mutex::new(None),
            config,
        }
    }

    pub(crate) fn config(&self) -> &PgConfig {
        &self.config
    }

    /// The connection, once no other thread holds it.
    pub(crate) fn lock(&self) -> Result<MutexGuard<'_, PgClient>, StoreError> {
        if *claimant(&self.claimant) == Some(thread::current().id()) {
            return Err(QueueRefusal::Reentered.into());
        }
        Ok(lock_client(&self.client))
    }

    /// [`claim_next`] over the connection, held for this thread's claim.
    pub(crate) fn claim_next(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        let mut client = self.lock()?;
        *claimant(&self.claimant) = Some(thread::current().id());
        let _claiming = Claiming(&self.claimant);
        claim_next(&mut client, ask, judge)
    }
}

/// The next pending entry of realm `$3` after the keyset `($1, $2)`
/// (priority, id), or its first when both are null: locked for this
/// transaction, rows another transaction holds skipped.
const NEXT_PENDING_SQL: &str = "SELECT id, payload, priority, added_at,
            (SELECT MAX(r.seq) FROM brokkr_queue_repins r WHERE r.entry_id = brokkr_queue_entries.id)
     FROM brokkr_queue_entries
     WHERE status = 'pending'
       AND realm IS NOT DISTINCT FROM $3
       AND NOT EXISTS (SELECT 1 FROM brokkr_queue_latches l WHERE l.entry_id = brokkr_queue_entries.id AND l.released_at IS NULL)
       AND ($1::bigint IS NULL OR priority < $1::bigint
            OR (priority = $1::bigint AND id > $2::bigint))
     ORDER BY priority DESC, id ASC
     FOR UPDATE SKIP LOCKED
     LIMIT 1";
const AWAITED_SQL: &str = "SELECT w.awaits, w.condition, e.status, e.run_id
     FROM brokkr_queue_waits w
     JOIN brokkr_queue_entries e ON e.id = w.awaits
     WHERE w.entry_id = $1::bigint
     ORDER BY w.awaits ASC";
const IN_FLIGHT_SQL: &str = "SELECT id FROM brokkr_queue_entries
     WHERE status = 'launching' AND run_id IS NULL AND claimed_by = $1
     ORDER BY id ASC
     LIMIT 1";
/// Each realm with an entry waiting, and its oldest: the realms a claim
/// walks by turns, as the listing places them (decision 0152 ruling 4).
const WAITING_REALMS_SQL: &str = "SELECT realm, MIN(id) FROM brokkr_queue_entries
     WHERE status IN ('pending', 'held', 'launching') OR (status = 'claimed' AND COALESCE(run_id, '') = '')
     GROUP BY realm";
/// The claim writes its realm's next turn mark, one past every mark
/// written, which no reclaim or hold clears.
const MARK_CLAIMED_SQL: &str = "UPDATE brokkr_queue_entries
     SET status = 'launching', claimed_by = $2, claimed_at = $3,
         claim_mark = (SELECT COALESCE(MAX(claim_mark), 0) + 1 FROM brokkr_queue_entries)
     WHERE id = $1::bigint";

fn claim_next(
    client: &mut PgClient,
    ask: &ClaimRequest<'_>,
    judge: Judge<'_>,
) -> Result<ClaimOutcome, StoreError> {
    let at = validate_claim_request(ask)?.unix_timestamp();
    let lease = encode_pg_text(&lease_text(ask.worker, ask.generation)).into_owned();
    client.in_transaction_with_begin(
        "BEGIN TRANSACTION ISOLATION LEVEL READ COMMITTED",
        |tx| claim_in(tx, (ask, &lease, at), judge),
        PgError::into_store_error,
    )
}

fn claim_in(
    tx: &mut PgClient,
    (ask, lease, at): (&ClaimRequest<'_>, &str, i64),
    judge: Judge<'_>,
) -> Result<ClaimOutcome, StoreError> {
    refuse_a_second_start(tx, lease)?;
    let cooling = cooldowns_at(tx, at)?;
    let mut turns = Turns::for_claim(realm_turns(tx)?);
    let place = |pending: &Pending| (pending.priority, pending.id);
    let next = |_| turns.next(|realm, after| next_pending(tx, realm, after), place);
    let screened = screen(next, &cooling, judge)?;
    let by = Attribution {
        operator: ask.worker,
        reason: "realm drift latched during port admission",
    };
    for &(entry_id, seen, ref finding) in &screened.latched {
        match queue_latch_in_tx(tx, entry_id, finding, seen, by) {
            Ok(()) => {}
            Err(err) if err.is_benign_latch_refusal() => {}
            Err(err) => return Err(err),
        }
    }
    screened.into_outcome(|pending| {
        // Acquire the lock separately so the update takes its snapshot
        // after the preceding writer commits. Only this entry is updated.
        lock_advisory_xact(tx, advisory_key("queue-claim-mark", ""))?;
        let id = pending.id.0.to_string();
        let params = [Some(id.as_str()), Some(lease), Some(ask.now)];
        tx.query(MARK_CLAIMED_SQL, &params)
            .map_err(PgError::into_store_error)?;
        Ok(pending.claimed(ask))
    })
}

/// One entry launching per lease (decision 0095 ruling 7, kept per worker:
/// workers hold distinct leases and claim at once).
fn refuse_a_second_start(tx: &mut PgClient, lease: &str) -> Result<(), StoreError> {
    let res = tx
        .query(IN_FLIGHT_SQL, &[Some(lease)])
        .map_err(PgError::into_store_error)?;
    let Some(row) = res.rows.first() else {
        return Ok(());
    };
    let id = row.get_i64(0).map_err(PgError::into_store_error)?;
    Err(QueueRefusal::InFlight(EntryId(id)).into())
}

/// The realms with an entry waiting, in turn order.
fn realm_turns(tx: &mut PgClient) -> Result<Vec<Option<String>>, StoreError> {
    let marks = claim_marks(tx)?;
    let res = tx
        .query(WAITING_REALMS_SQL, &[])
        .map_err(PgError::into_store_error)?;
    let mut turns = Vec::with_capacity(res.rows.len());
    for row in &res.rows {
        let realm = decoded_opt_col(row, 0)?;
        turns.push(RealmTurn {
            last_claim: marks.get(&realm).copied(),
            realm,
            oldest: EntryId(row.get_i64(1).map_err(PgError::into_store_error)?),
        });
    }
    Ok(turn_order(turns))
}

fn next_pending(
    tx: &mut PgClient,
    realm: Option<&str>,
    after: After,
) -> Result<Option<Pending>, StoreError> {
    let keyset = after.map(|(priority, id)| (priority.to_string(), id.0.to_string()));
    let realm = realm.map(encode_pg_text);
    let params = [
        keyset.as_ref().map(|(priority, _)| priority.as_str()),
        keyset.as_ref().map(|(_, id)| id.as_str()),
        realm.as_deref(),
    ];
    let res = tx
        .query(NEXT_PENDING_SQL, &params)
        .map_err(PgError::into_store_error)?;
    let Some(row) = res.rows.first() else {
        return Ok(None);
    };
    let id = row.get_i64(0).map_err(PgError::into_store_error)?;
    let payload = row.get_str(1).map_err(PgError::into_store_error)?;
    let added_at = row.get_str(3).map_err(PgError::into_store_error)?;
    let pin = row.get_opt_i64(4).map_err(PgError::into_store_error)?;
    Ok(Some(Pending {
        id: EntryId(id),
        priority: row.get_i64(2).map_err(PgError::into_store_error)?,
        payload: decode_pg_text(payload).map_err(PgError::into_store_error)?,
        added_at: added_at.to_string(),
        waits: awaited(tx, id)?,
        seen: Seen::new(pin, None),
    }))
}

/// Each wait of entry `id`, with what its awaited entry has come to.
fn awaited(tx: &mut PgClient, id: i64) -> Result<Vec<Awaited>, StoreError> {
    let id = id.to_string();
    let res = tx
        .query(AWAITED_SQL, &[Some(&id)])
        .map_err(PgError::into_store_error)?;
    let mut waits = Vec::with_capacity(res.rows.len());
    for row in &res.rows {
        let entry = EntryId(row.get_i64(0).map_err(PgError::into_store_error)?);
        let on = parse_wait_on(row.get_str(1).map_err(PgError::into_store_error)?)?;
        let status = row.get_str(2).map_err(PgError::into_store_error)?;
        let run = row.get_opt_str(3).map_err(PgError::into_store_error)?;
        let (state, _) = decode_entry_state(status, run, &mut 0)?;
        waits.push(Awaited {
            wait: Wait { entry, on },
            state,
        });
    }
    Ok(waits)
}
