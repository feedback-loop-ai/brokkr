//! The judged multi-worker claim over PostgreSQL (decision 0131 ruling
//! 4, amended by decision 0152 ruling 4). Each worker can hold its own
//! launching entry. The claim transaction serializes turn selection
//! and claims only an entry the caller's judge admits.
//!
//! The claim transaction takes the turn lock before reading the queue.
//! It reads cool-downs and an entry-id upper bound, then keyset-pages
//! through each realm's candidates within that bound. The savepoint
//! releases each deferred candidate's row lock before the next offer.
//! A candidate locked by another writer is skipped.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};

use brokkr_store::ports::{
    lease_text, screen, validate_claim_request, After, Awaited, ClaimCheck, ClaimOutcome,
    ClaimRequest, Judge, Pending, Screened,
};
use brokkr_store::{
    turn_order, Attribution, Cooldown, EntryId, QueueRefusal, RealmTurn, Seen, StoreError, Turns,
    Wait,
};

use crate::config::PgConfig;
use crate::coordination::{
    claim_marks, cooldowns_at, decode_entry_state, decoded_opt_col, parse_wait_on,
    queue_latch_in_tx, queue_merge_exists,
};
use crate::error::PgError;
use crate::locks::{advisory_key, lock_advisory_xact};
use crate::schema::{current_schema, decode_pg_text, encode_pg_text};
use crate::wire::{PgClient, ROLLBACK_CANDIDATE_SQL};

/// Ports proved to share the live server and session context of coordination.
#[derive(Clone, Copy, Default)]
pub(crate) struct ColocatedPorts {
    pub(crate) event_log: bool,
    pub(crate) projections: bool,
}

/// The coordination connection, and the thread whose claim holds it. A
/// claim runs its judge with the connection locked, and the lock is not
/// reentrant: a call the judge makes back on that thread is refused as
/// [`QueueRefusal::Reentered`], never left waiting for its own claim
/// (decision 0130 ruling 1). Every other thread waits for the connection.
pub(crate) struct CoordinationClient {
    client: Arc<Mutex<PgClient>>,
    claimant: Mutex<Option<ThreadId>>,
    config: PgConfig,
    colocated: ColocatedPorts,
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
    pub(crate) fn new(
        client: Arc<Mutex<PgClient>>,
        config: PgConfig,
        colocated: ColocatedPorts,
    ) -> Self {
        Self {
            client,
            claimant: Mutex::new(None),
            config,
            colocated,
        }
    }

    pub(crate) fn config(&self) -> &PgConfig {
        &self.config
    }

    pub(crate) fn colocated(&self) -> ColocatedPorts {
        self.colocated
    }

    pub(crate) fn client_ptr(&self) -> *const Mutex<PgClient> {
        Arc::as_ptr(&self.client)
    }

    fn check_claimant(&self) -> Result<(), StoreError> {
        if *claimant(&self.claimant) == Some(thread::current().id()) {
            return Err(QueueRefusal::Reentered.into());
        }
        Ok(())
    }

    pub(crate) fn read<T>(
        &self,
        begin: Option<&str>,
        read: impl FnOnce(&mut PgClient) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.check_claimant()?;
        crate::fence::read_client(&self.client, begin, read)
    }

    pub(crate) fn check_unfenced(&self) -> Result<(), StoreError> {
        crate::fence::check_unfenced(&self.client)
    }

    /// The connection, once no other thread holds it.
    pub(crate) fn lock(&self) -> Result<MutexGuard<'_, PgClient>, StoreError> {
        self.check_claimant()?;
        crate::fence::lock_unfenced(&self.client)
    }

    /// [`claim_next`] over the connection, held for this thread's claim.
    pub(crate) fn claim_next(
        &self,
        ask: &ClaimRequest<'_>,
        judge: Judge<'_>,
        check: ClaimCheck<'_>,
    ) -> Result<ClaimOutcome, StoreError> {
        let mut client = self.lock()?;
        *claimant(&self.claimant) = Some(thread::current().id());
        let _claiming = Claiming(&self.claimant);
        claim_next(&mut client, ask, judge, check)
    }
}

/// The next pending entry of realm `$3` after the keyset `($1, $2)`
/// (priority, id), or its first when both are null: locked for this
/// transaction, rows another transaction holds skipped.
pub(crate) const NEXT_PENDING_SQL: &str = "SELECT id, payload, priority, added_at,
            (SELECT MAX(r.seq) FROM brokkr_queue_repins r WHERE r.entry_id = brokkr_queue_entries.id)
     FROM brokkr_queue_entries
     WHERE status = 'pending'
       AND realm IS NOT DISTINCT FROM $3 AND id <= $4::bigint
       AND NOT EXISTS (SELECT 1 FROM brokkr_queue_latches l WHERE l.entry_id = brokkr_queue_entries.id AND l.released_at IS NULL)
       AND ($1::bigint IS NULL OR priority < $1::bigint
            OR (priority = $1::bigint AND id > $2::bigint))
     ORDER BY priority DESC, id ASC
     FOR UPDATE SKIP LOCKED
     LIMIT 1";
const SAVE_CANDIDATE_SQL: &str = "SAVEPOINT queue_candidate";
const AWAITED_SQL: &str = concat!(
    "SELECT w.awaits, w.condition, e.status, e.run_id, ",
    queue_merge_exists!(),
    "
     FROM brokkr_queue_waits w
     JOIN brokkr_queue_entries e ON e.id = w.awaits
     WHERE w.entry_id = $1::bigint
     ORDER BY w.awaits ASC"
);
const IN_FLIGHT_SQL: &str = "SELECT id FROM brokkr_queue_entries
     WHERE status = 'launching' AND run_id IS NULL AND claimed_by = $1
     ORDER BY id ASC
     LIMIT 1";
/// Each realm with an entry waiting, its oldest and its newest: the realms a claim
/// walks by turns, as the listing places them (decision 0152 ruling 4).
const WAITING_REALMS_SQL: &str = "SELECT realm, MIN(id), MAX(id) FROM brokkr_queue_entries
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
    check: ClaimCheck<'_>,
) -> Result<ClaimOutcome, StoreError> {
    let at = validate_claim_request(ask)?.unix_timestamp();
    let lease = encode_pg_text(&lease_text(ask.worker, ask.generation)).into_owned();
    client.in_transaction_with_begin(
        "BEGIN TRANSACTION ISOLATION LEVEL READ COMMITTED",
        |tx| claim_in(tx, (ask, &lease, at), judge, check),
        PgError::into_store_error,
    )
}

fn claim_in(
    tx: &mut PgClient,
    (ask, lease, at): (&ClaimRequest<'_>, &str, i64),
    judge: Judge<'_>,
    check: ClaimCheck<'_>,
) -> Result<ClaimOutcome, StoreError> {
    // A waiting claim takes fresh READ COMMITTED snapshots after the
    // preceding claimant commits its turn mark, scoped to this queue's
    // schema so independent `search_path` queues do not serialize.
    let schema = current_schema(tx).map_err(PgError::into_store_error)?;
    lock_advisory_xact(tx, advisory_key("queue-claim-mark", &schema))?;
    refuse_a_second_start(tx, lease)?;
    let cooling = cooldowns_at(tx, at)?;
    let screened = screen_pending(tx, &cooling, judge)?;
    check(screened.judged)?;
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
        let id = pending.id.0.to_string();
        let params = [Some(id.as_str()), Some(lease), Some(ask.now)];
        tx.query(MARK_CLAIMED_SQL, &params)
            .map_err(PgError::into_store_error)?;
        Ok(pending.claimed(ask))
    })
}

fn screen_pending(
    tx: &mut PgClient,
    cooling: &[Cooldown],
    judge: Judge<'_>,
) -> Result<Screened, StoreError> {
    let (order, bound) = realm_turns(tx)?;
    let bound = bound.to_string();
    let mut turns = Turns::for_claim(order);
    tx.query(SAVE_CANDIDATE_SQL, &[])
        .map_err(PgError::into_store_error)?;
    let next = |deferred: After| {
        if deferred.is_some() {
            tx.query(ROLLBACK_CANDIDATE_SQL, &[])
                .map_err(PgError::into_store_error)?;
        }
        turns.next(
            |realm, after| next_pending(tx, realm, after, &bound),
            |pending| (pending.priority, pending.id),
        )
    };
    screen(next, cooling, judge)
}

/// One entry launching per lease (decision 0095 ruling 7). Workers
/// launch independently under their own leases.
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

/// The waiting realms in turn order and the latest visible waiting id.
/// Later arrivals cannot extend this claim's walk.
fn realm_turns(tx: &mut PgClient) -> Result<(Vec<Option<String>>, i64), StoreError> {
    let marks = claim_marks(tx)?;
    let res = tx
        .query(WAITING_REALMS_SQL, &[])
        .map_err(PgError::into_store_error)?;
    let mut turns = Vec::with_capacity(res.rows.len());
    let mut bound = 0;
    for row in &res.rows {
        bound = bound.max(row.get_i64(2).map_err(PgError::into_store_error)?);
        let realm = decoded_opt_col(row, 0)?;
        turns.push(RealmTurn {
            last_claim: marks.get(&realm).copied(),
            realm,
            oldest: EntryId(row.get_i64(1).map_err(PgError::into_store_error)?),
        });
    }
    Ok((turn_order(turns), bound))
}

fn next_pending(
    tx: &mut PgClient,
    realm: Option<&str>,
    after: After,
    bound: &str,
) -> Result<Option<Pending>, StoreError> {
    let keyset = after.map(|(priority, id)| (priority.to_string(), id.0.to_string()));
    let realm = realm.map(encode_pg_text);
    let params = [
        keyset.as_ref().map(|(priority, _)| priority.as_str()),
        keyset.as_ref().map(|(_, id)| id.as_str()),
        realm.as_deref(),
        Some(bound),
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
        let merged = row.get_i64(4).map_err(PgError::into_store_error)? != 0;
        let (state, _) = decode_entry_state(status, run, merged, &mut 0)?;
        waits.push(Awaited {
            wait: Wait { entry, on },
            state,
        });
    }
    Ok(waits)
}
