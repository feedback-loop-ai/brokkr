//! PostgreSQL implementation of [`brokkr_store::ports::CoordinationStore`],
//! `FOR UPDATE SKIP LOCKED` queue claims, dispatcher holder generations,
//! reconciliation, and idempotent cooldown catch-up (decision 0128 rulings 3 & 5,
//! `#1455` Slice 2B).

mod cooldowns;
mod latches;
mod merges;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::num::NonZeroU32;

use brokkr_store::ports::{lease_text, now_rfc3339, parse_clock};
use brokkr_store::{
    dispatch_order, realm_of_payload, Disposal, EntryId, EntryState, Generation, Latch, NewEntry,
    QueueEntry, QueueRefusal, StartRefusal, StoreError, Wait, WaitOn,
};

#[cfg(test)]
pub(crate) use self::cooldowns::apply_derived_tx;
pub(crate) use self::cooldowns::{
    active_cooldowns, append_clear_fenced, apply_cooldowns, apply_cooldowns_counted,
    apply_prepared_rows_tx, cooldown_held_rounds, cooldown_rounds, cooldowns_at,
    prepare_derived_rows, prepared_subject_cooldowns, sync_verified_cooldowns,
    sync_verified_cooldowns_tx,
};
pub(crate) use self::latches::{queue_latch, queue_latch_in_tx, queue_repin};
pub(crate) use self::merges::{queue_merge, queue_merge_exists, select_queue_sql};
use crate::error::PgError;
use crate::schema::{decode_pg_text, encode_pg_text};
use crate::wire::{PgClient, PgRow};

const CHECK_WAIT_EXISTS_SQL: &str = "SELECT 1 FROM brokkr_queue_entries WHERE id = $1::bigint";
const INSERT_QUEUE_ENTRY_SQL: &str =
    "INSERT INTO brokkr_queue_entries (payload, priority, status, added_at, realm)
     VALUES ($1, $2::bigint, 'pending', $3, $4)
     RETURNING id";
const INSERT_QUEUE_WAIT_SQL: &str = "INSERT INTO brokkr_queue_waits (entry_id, awaits, condition)
     VALUES ($1::bigint, $2::bigint, $3)";
const REPEATABLE_READ_ONLY_BEGIN: &str =
    "BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY";
macro_rules! queue_entries_with_provenance {
    ($merged:expr, $tail:expr) => {
        concat!(
            "SELECT e.id, e.status, e.priority, e.payload, e.added_at, e.run_id,
            (SELECT MAX(r.seq) FROM brokkr_queue_repins r WHERE r.entry_id = e.id),
            l.seq, l.finding, e.realm, ",
            $merged,
            "
     FROM brokkr_queue_entries e
     LEFT JOIN LATERAL (
         SELECT seq, finding FROM brokkr_queue_latches
         WHERE entry_id = e.id AND released_at IS NULL
         ORDER BY seq DESC LIMIT 1
     ) l ON TRUE ",
            $tail
        )
    };
}
macro_rules! list_queue_tail {
    () => {
        "WHERE e.status <> 'dropped'
     ORDER BY CASE WHEN e.status IN ('pending', 'held', 'launching') OR COALESCE(run_id, '') = '' THEN 0 ELSE 1 END,
              e.priority DESC, e.id ASC"
    };
}
const LIST_QUEUE_SQL: &str =
    queue_entries_with_provenance!(queue_merge_exists!(), list_queue_tail!());
const LIST_QUEUE_WITHOUT_MERGES_SQL: &str = queue_entries_with_provenance!("0", list_queue_tail!());
const LIST_ALL_WAITS_SQL: &str =
    "SELECT entry_id, awaits, condition FROM brokkr_queue_waits ORDER BY entry_id ASC, awaits ASC";
const SELECT_QUEUE_ENTRY_SQL: &str =
    queue_entries_with_provenance!(queue_merge_exists!(), "WHERE e.id = $1::bigint");
const SELECT_QUEUE_ENTRY_WITHOUT_MERGES_SQL: &str =
    queue_entries_with_provenance!("0", "WHERE e.id = $1::bigint");
const SELECT_ENTRY_POSITION_SQL: &str =
    "SELECT COUNT(*) + 1 FROM brokkr_queue_entries
     WHERE (status IN ('pending', 'held', 'launching') OR (status = 'claimed' AND COALESCE(run_id, '') = ''))
       AND realm IS NOT DISTINCT FROM $3
       AND (priority > $1::bigint OR (priority = $1::bigint AND id < $2::bigint))";
/// Each realm's latest claim mark (decision 0152 ruling 4).
const REALM_CLAIM_MARKS_SQL: &str = "SELECT realm, MAX(claim_mark) FROM brokkr_queue_entries
     WHERE claim_mark IS NOT NULL GROUP BY realm";
const SELECT_ENTRY_WAITS_SQL: &str =
    "SELECT awaits, condition FROM brokkr_queue_waits WHERE entry_id = $1::bigint ORDER BY awaits ASC";
const SELECT_ENTRY_STATUS_FOR_UPDATE_SQL: &str =
    "SELECT status, run_id FROM brokkr_queue_entries WHERE id = $1::bigint FOR UPDATE";
const SELECT_RUN_LINK_SQL: &str = "SELECT id FROM brokkr_queue_entries WHERE run_id = $1 LIMIT 1";
const LINK_QUEUE_ENTRY_SQL: &str = "UPDATE brokkr_queue_entries
     SET status = 'claimed', run_id = $1
     WHERE id = $2::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $3";
const RECLAIM_QUEUE_ENTRY_SQL: &str = "UPDATE brokkr_queue_entries
     SET status = 'pending', claimed_by = NULL, claimed_at = NULL
     WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2";
const HOLD_QUEUE_ENTRY_SQL: &str = "UPDATE brokkr_queue_entries
     SET status = 'held', claimed_by = NULL, claimed_at = NULL
     WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2";
const CHECK_LEASE_STANDS_SQL: &str =
    "SELECT 1 FROM brokkr_queue_entries WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2";
const RECONCILE_LINK_SQL: &str =
    "UPDATE brokkr_queue_entries SET status = 'claimed', run_id = $1, claimed_by = $3 WHERE id = $2::bigint AND status = 'launching' AND run_id IS NULL";
const RECONCILE_RECLAIM_SQL: &str =
    "UPDATE brokkr_queue_entries SET status = 'pending', claimed_by = NULL, claimed_at = NULL WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL";
const INSERT_DISPATCH_HOLDER_SQL: &str =
    "INSERT INTO brokkr_dispatch_holders (pid, started_at) VALUES ($1::integer, $2) RETURNING generation";
const SELECT_DISPATCH_HOLDER_SQL: &str =
    "SELECT generation, pid, started_at FROM brokkr_dispatch_holders ORDER BY generation DESC LIMIT 1";
const SELECT_MAX_DISPATCH_GEN_SQL: &str = "SELECT MAX(generation) FROM brokkr_dispatch_holders";
const COUNT_REFUSALS_SQL: &str =
    "SELECT COUNT(*) FROM brokkr_queue_refusals WHERE entry_id = $1::bigint";
const INSERT_REFUSAL_SQL: &str =
    "INSERT INTO brokkr_queue_refusals (entry_id, refusal, recorded_at) VALUES ($1::bigint, $2, $3)";
const SELECT_ENTRY_CLAIMED_BY_SQL: &str =
    "SELECT claimed_by FROM brokkr_queue_entries WHERE id = $1::bigint";

const ADOPT_QUEUE_CLAIM_SQL: &str =
    "UPDATE brokkr_queue_entries SET claimed_by = $3 WHERE id = $1::bigint AND status = 'claimed' AND run_id IS NOT NULL AND spawned_at IS NULL AND claimed_by = $2";
const ADOPT_QUEUE_CLAIM_PINNED_SQL: &str =
    "UPDATE brokkr_queue_entries SET claimed_by = $3 WHERE id = $1::bigint AND status = 'claimed' AND run_id IS NOT NULL AND spawned_at IS NULL AND claimed_by = $2 AND status = $4 AND run_id IS NOT DISTINCT FROM $5";
const MARK_QUEUE_SPAWNED_SQL: &str =
    "UPDATE brokkr_queue_entries SET spawned_at = COALESCE(spawned_at, $2) WHERE id = $1::bigint AND status = 'claimed' AND run_id IS NOT NULL AND claimed_by = $3";
const MARK_QUEUE_SPAWNED_PINNED_SQL: &str =
    "UPDATE brokkr_queue_entries SET spawned_at = COALESCE(spawned_at, $2) WHERE id = $1::bigint AND status = 'claimed' AND run_id IS NOT NULL AND claimed_by = $3 AND status = $4 AND run_id IS NOT DISTINCT FROM $5";
const SELECT_ENTRY_SPAWNED_SQL: &str =
    "SELECT spawned_at FROM brokkr_queue_entries WHERE id = $1::bigint";

pub(crate) fn enqueue(
    client: &mut PgClient,
    entry: &NewEntry<'_>,
    now: &str,
) -> Result<EntryId, StoreError> {
    let _ = parse_clock(now)?;
    validate_wait_list(entry.waits)?;
    client.in_transaction(
        |tx| {
            for wait in entry.waits {
                let awaited = wait.entry.0.to_string();
                let res = tx
                    .query(CHECK_WAIT_EXISTS_SQL, &[Some(&awaited)])
                    .map_err(PgError::into_store_error)?;
                if res.rows.is_empty() {
                    return Err(QueueRefusal::UnknownWait(wait.entry).into());
                }
            }
            let payload = encode_pg_text(entry.payload);
            let priority = entry.priority.to_string();
            let realm = realm_of_payload(entry.payload)?;
            let realm = realm.as_deref().map(encode_pg_text);
            let params = [
                Some(payload.as_ref()),
                Some(&priority),
                Some(now),
                realm.as_deref(),
            ];
            let res = tx
                .query(INSERT_QUEUE_ENTRY_SQL, &params)
                .map_err(PgError::into_store_error)?;
            let id = res
                .rows
                .first()
                .ok_or_else(|| {
                    PgError::Protocol("INSERT RETURNING id returned no row".into())
                        .into_store_error()
                })?
                .get_i64(0)
                .map_err(PgError::into_store_error)?;
            let id_str = id.to_string();
            for wait in entry.waits {
                let awaits = wait.entry.0.to_string();
                tx.query(
                    INSERT_QUEUE_WAIT_SQL,
                    &[Some(&id_str), Some(&awaits), Some(wait.on.word())],
                )
                .map_err(PgError::into_store_error)?;
            }
            Ok(EntryId(id))
        },
        PgError::into_store_error,
    )
}

pub(crate) fn list_queue(client: &mut PgClient) -> Result<Vec<QueueEntry>, StoreError> {
    client.in_transaction_with_begin(
        REPEATABLE_READ_ONLY_BEGIN,
        |tx| {
            let sql = select_queue_sql(tx, LIST_QUEUE_SQL, LIST_QUEUE_WITHOUT_MERGES_SQL)?;
            let entries_res = tx.query(sql, &[]).map_err(PgError::into_store_error)?;
            let waits_res = tx
                .query(LIST_ALL_WAITS_SQL, &[])
                .map_err(PgError::into_store_error)?;
            let mut waits_by_entry: BTreeMap<i64, Vec<Wait>> = BTreeMap::new();
            for row in &waits_res.rows {
                let entry_id = row.get_i64(0).map_err(PgError::into_store_error)?;
                let awaits = EntryId(row.get_i64(1).map_err(PgError::into_store_error)?);
                let cond = parse_wait_on(row.get_str(2).map_err(PgError::into_store_error)?)?;
                waits_by_entry.entry(entry_id).or_default().push(Wait {
                    entry: awaits,
                    on: cond,
                });
            }
            let mut out = Vec::with_capacity(entries_res.rows.len());
            let mut places = BTreeMap::new();
            for row in &entries_res.rows {
                out.push(decode_queue_row(row, &mut waits_by_entry, &mut places)?);
            }
            Ok(dispatch_order(out, &claim_marks(tx)?))
        },
        PgError::into_store_error,
    )
}

/// Each realm's latest claim mark, the turn [`dispatch_order`] and the
/// claim's walk read (decision 0152 ruling 4).
pub(crate) fn claim_marks(tx: &mut PgClient) -> Result<BTreeMap<Option<String>, i64>, StoreError> {
    let res = tx
        .query(REALM_CLAIM_MARKS_SQL, &[])
        .map_err(PgError::into_store_error)?;
    let mut marks = BTreeMap::new();
    for row in &res.rows {
        let realm = decoded_opt_col(row, 0)?;
        let mark = row.get_i64(1).map_err(PgError::into_store_error)?;
        marks.insert(realm, mark);
    }
    Ok(marks)
}

/// A nullable queue text column, decoded as [`decode_pg_text`] reads one.
pub(crate) fn decoded_opt_col(row: &PgRow, col: usize) -> Result<Option<String>, StoreError> {
    let raw = row.get_opt_str(col).map_err(PgError::into_store_error)?;
    raw.map(decode_pg_text)
        .transpose()
        .map_err(PgError::into_store_error)
}

pub(crate) fn dispatch_hold(client: &mut PgClient, pid: u32) -> Result<Generation, StoreError> {
    let pid_str = pid.to_string();
    let now = now_rfc3339();
    client.in_guarded_write(|tx| {
        let res = tx
            .query(INSERT_DISPATCH_HOLDER_SQL, &[Some(&pid_str), Some(&now)])
            .map_err(PgError::into_store_error)?;
        let generation = res.rows[0].get_i64(0).map_err(PgError::into_store_error)?;
        Ok(Generation(generation))
    })
}

pub(crate) fn dispatch_holder(
    client: &mut PgClient,
) -> Result<Option<(Generation, u32, String)>, StoreError> {
    let res = client
        .query(SELECT_DISPATCH_HOLDER_SQL, &[])
        .map_err(PgError::into_store_error)?;
    let Some(row) = res.rows.first() else {
        return Ok(None);
    };
    let generation = Generation(row.get_i64(0).map_err(PgError::into_store_error)?);
    let pid = row.get_i64(1).map_err(PgError::into_store_error)? as u32;
    let started_at = row
        .get_str(2)
        .map_err(PgError::into_store_error)?
        .to_string();
    Ok(Some((generation, pid, started_at)))
}

pub(crate) fn queue_entry(client: &mut PgClient, id: EntryId) -> Result<QueueEntry, StoreError> {
    client.in_transaction_with_begin(
        REPEATABLE_READ_ONLY_BEGIN,
        |tx| {
            let id_str = id.0.to_string();
            let sql = select_queue_sql(
                tx,
                SELECT_QUEUE_ENTRY_SQL,
                SELECT_QUEUE_ENTRY_WITHOUT_MERGES_SQL,
            )?;
            let res = tx
                .query(sql, &[Some(id_str.as_str())])
                .map_err(PgError::into_store_error)?;
            let Some(row) = res.rows.first() else {
                return Err(QueueRefusal::UnknownEntry(id).into());
            };
            let priority = row.get_i64(2).map_err(PgError::into_store_error)?;
            let prio_str = priority.to_string();
            let realm = row.get_opt_str(9).map_err(PgError::into_store_error)?;
            let params = [Some(prio_str.as_str()), Some(id_str.as_str()), realm];
            let pos_res = tx
                .query(SELECT_ENTRY_POSITION_SQL, &params)
                .map_err(PgError::into_store_error)?;
            let one_based = pos_res.rows[0]
                .get_i64(0)
                .map_err(PgError::into_store_error)? as u32;
            let waits_res = tx
                .query(SELECT_ENTRY_WAITS_SQL, &[Some(id_str.as_str())])
                .map_err(PgError::into_store_error)?;
            let mut waits = Vec::with_capacity(waits_res.rows.len());
            for wait_row in &waits_res.rows {
                let awaits = EntryId(wait_row.get_i64(0).map_err(PgError::into_store_error)?);
                let raw_cond = wait_row.get_str(1).map_err(PgError::into_store_error)?;
                let on = parse_wait_on(raw_cond)?;
                waits.push(Wait { entry: awaits, on });
            }
            let mut waits_map = BTreeMap::new();
            waits_map.insert(id.0, waits);
            let realm = decoded_opt_col(row, 9)?;
            let mut places = BTreeMap::from([(realm, one_based.saturating_sub(1))]);
            decode_queue_row(row, &mut waits_map, &mut places)
        },
        PgError::into_store_error,
    )
}

fn queue_lease_args(entry: EntryId, worker: &str, generation: Generation) -> (String, String) {
    (
        entry.0.to_string(),
        encode_pg_text(&lease_text(worker, generation)).into_owned(),
    )
}

pub(crate) enum QueueLink {
    StandingClaim,
    Reconcile,
}

pub(crate) fn queue_link_port(
    client: &mut PgClient,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    run_id: &str,
    link: QueueLink,
) -> Result<(), StoreError> {
    let (id_str, lease) = queue_lease_args(entry, worker, generation);
    match link {
        QueueLink::StandingClaim => {}
        QueueLink::Reconcile => {
            return latest_holder_step(
                client,
                RECONCILE_LINK_SQL,
                &[Some(run_id), Some(id_str.as_str()), Some(lease.as_str())],
                generation,
            );
        }
    }
    client.in_transaction(
        |tx| {
            let stands = tx
                .query(
                    CHECK_LEASE_STANDS_SQL,
                    &[Some(id_str.as_str()), Some(lease.as_ref())],
                )
                .map_err(PgError::into_store_error)?;
            if stands.rows.is_empty() {
                return Err(QueueRefusal::Superseded(generation).into());
            }
            let dup = tx
                .query(SELECT_RUN_LINK_SQL, &[Some(run_id)])
                .map_err(PgError::into_store_error)?;
            if let Some(existing) = dup.rows.first() {
                let existing_id = existing.get_i64(0).map_err(PgError::into_store_error)?;
                return Err(QueueRefusal::RunTaken {
                    run: run_id.to_string(),
                    entry: EntryId(existing_id),
                }
                .into());
            }
            tx.query(
                LINK_QUEUE_ENTRY_SQL,
                &[Some(run_id), Some(id_str.as_str()), Some(lease.as_ref())],
            )
            .map_err(PgError::into_store_error)?;
            Ok(())
        },
        PgError::into_store_error,
    )
}

fn exec_one_or_superseded(
    tx: &mut PgClient,
    sql: &str,
    params: &[Option<&str>],
    generation: Generation,
) -> Result<(), StoreError> {
    let res = tx.query(sql, params).map_err(PgError::into_store_error)?;
    if res.rows_affected != 1 {
        return Err(QueueRefusal::Superseded(generation).into());
    }
    Ok(())
}

fn tx_one_or_superseded(
    client: &mut PgClient,
    sql: &str,
    params: &[Option<&str>],
    generation: Generation,
) -> Result<(), StoreError> {
    client.in_transaction(
        |tx| exec_one_or_superseded(tx, sql, params, generation),
        PgError::into_store_error,
    )
}

pub(crate) fn queue_reclaim_port(
    client: &mut PgClient,
    entry: EntryId,
    worker: &str,
    generation: Generation,
) -> Result<(), StoreError> {
    let (id_str, lease) = queue_lease_args(entry, worker, generation);
    tx_one_or_superseded(
        client,
        RECLAIM_QUEUE_ENTRY_SQL,
        &[Some(id_str.as_str()), Some(lease.as_ref())],
        generation,
    )
}

pub(crate) fn claim_lease_stands(
    client: &mut PgClient,
    entry: EntryId,
    worker: &str,
    generation: Generation,
) -> Result<bool, StoreError> {
    let (id_str, lease) = queue_lease_args(entry, worker, generation);
    let res = client
        .query(
            CHECK_LEASE_STANDS_SQL,
            &[Some(id_str.as_str()), Some(lease.as_ref())],
        )
        .map_err(PgError::into_store_error)?;
    Ok(!res.rows.is_empty())
}

fn verify_latest_holder_tx(tx: &mut PgClient, generation: Generation) -> Result<(), StoreError> {
    // Holder registration inserts into this table. Keep the generation
    // stable through the queue update, as SQLite's immediate transaction does.
    tx.query("LOCK TABLE brokkr_dispatch_holders IN SHARE MODE", &[])
        .map_err(PgError::into_store_error)?;
    let res = tx
        .query(SELECT_MAX_DISPATCH_GEN_SQL, &[])
        .map_err(PgError::into_store_error)?;
    let max_gen = res
        .rows
        .first()
        .map(|row| row.get_opt_i64(0))
        .transpose()
        .map_err(PgError::into_store_error)?
        .flatten();
    if max_gen != Some(generation.0) {
        return Err(QueueRefusal::Superseded(generation).into());
    }
    Ok(())
}

fn latest_holder_step(
    client: &mut PgClient,
    sql: &str,
    params: &[Option<&str>],
    generation: Generation,
) -> Result<(), StoreError> {
    client.in_transaction(
        |tx| {
            verify_latest_holder_tx(tx, generation)?;
            exec_one_or_superseded(tx, sql, params, generation)
        },
        PgError::into_store_error,
    )
}

pub(crate) fn queue_reconcile_reclaim(
    client: &mut PgClient,
    entry: EntryId,
    generation: Generation,
) -> Result<(), StoreError> {
    let id_str = entry.0.to_string();
    latest_holder_step(
        client,
        RECONCILE_RECLAIM_SQL,
        &[Some(id_str.as_str())],
        generation,
    )
}

pub(crate) fn queue_fail_port(
    client: &mut PgClient,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    refused: Option<StartRefusal>,
    bound: NonZeroU32,
) -> Result<Disposal, StoreError> {
    let (id_str, lease) = queue_lease_args(entry, worker, generation);
    let now = now_rfc3339();
    client.in_transaction(
        |tx| {
            let Some(refusal) = refused else {
                exec_one_or_superseded(
                    tx,
                    RECLAIM_QUEUE_ENTRY_SQL,
                    &[Some(id_str.as_str()), Some(lease.as_ref())],
                    generation,
                )?;
                return Ok(Disposal::Reclaimed(0));
            };
            let check = tx
                .query(
                    CHECK_LEASE_STANDS_SQL,
                    &[Some(id_str.as_str()), Some(lease.as_ref())],
                )
                .map_err(PgError::into_store_error)?;
            if check.rows.is_empty() {
                return Err(QueueRefusal::Superseded(generation).into());
            }
            tx.query(
                INSERT_REFUSAL_SQL,
                &[Some(id_str.as_str()), Some(refusal.word()), Some(&now)],
            )
            .map_err(PgError::into_store_error)?;
            let count_res = tx
                .query(COUNT_REFUSALS_SQL, &[Some(id_str.as_str())])
                .map_err(PgError::into_store_error)?;
            let total = count_res.rows[0]
                .get_i64(0)
                .map_err(PgError::into_store_error)? as u32;
            let hold = total >= bound.get();
            let sql = if hold {
                HOLD_QUEUE_ENTRY_SQL
            } else {
                RECLAIM_QUEUE_ENTRY_SQL
            };
            tx.query(sql, &[Some(id_str.as_str()), Some(lease.as_ref())])
                .map_err(PgError::into_store_error)?;
            Ok(if hold {
                Disposal::Held(refusal, total)
            } else {
                Disposal::Reclaimed(total)
            })
        },
        PgError::into_store_error,
    )
}

pub(super) fn query_entry_row(
    client: &mut PgClient,
    sql: &str,
    entry: EntryId,
) -> Result<PgRow, StoreError> {
    let id_str = entry.0.to_string();
    let res = client
        .query(sql, &[Some(id_str.as_str())])
        .map_err(PgError::into_store_error)?;
    res.rows
        .into_iter()
        .next()
        .ok_or_else(|| QueueRefusal::UnknownEntry(entry).into())
}

pub(crate) fn queue_entry_claim_lease(
    client: &mut PgClient,
    entry: EntryId,
) -> Result<Option<(String, Generation)>, StoreError> {
    let row = query_entry_row(client, SELECT_ENTRY_CLAIMED_BY_SQL, entry)?;
    let Some(raw) = row.get_opt_str(0).map_err(PgError::into_store_error)? else {
        return Ok(None);
    };
    let decoded = decode_pg_text(raw).map_err(PgError::into_store_error)?;
    let gen_id = decoded
        .split_once(':')
        .and_then(|(prefix, _)| prefix.parse::<i64>().ok());
    Ok(gen_id.map(|g| (decoded, Generation(g))))
}

pub(crate) fn queue_entry_claim_generation(
    client: &mut PgClient,
    entry: EntryId,
) -> Result<Option<Generation>, StoreError> {
    Ok(queue_entry_claim_lease(client, entry)?.map(|(_, g)| g))
}

fn pin_columns(pin: &brokkr_store::ports::EntryPin) -> (&'static str, Option<&str>) {
    match pin {
        brokkr_store::ports::EntryPin::Claimed(run) => ("claimed", Some(run.as_str())),
        brokkr_store::ports::EntryPin::NotClaimed => ("launching", None),
    }
}

pub(crate) fn queue_adopt_port(
    client: &mut PgClient,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    expected_lease: &str,
    pin: Option<&brokkr_store::ports::EntryPin>,
) -> Result<(), StoreError> {
    let expected_gen = expected_lease
        .split_once(':')
        .and_then(|(prefix, _)| prefix.parse::<i64>().ok());
    if expected_gen.is_none_or(|prev| generation.0 < prev) {
        return Err(QueueRefusal::Superseded(generation).into());
    }
    let old_lease = encode_pg_text(expected_lease).into_owned();
    let new_lease = encode_pg_text(&lease_text(worker, generation)).into_owned();
    let id_str = entry.0.to_string();
    match pin {
        None => latest_holder_step(
            client,
            ADOPT_QUEUE_CLAIM_SQL,
            &[
                Some(id_str.as_str()),
                Some(old_lease.as_str()),
                Some(new_lease.as_str()),
            ],
            generation,
        ),
        Some(pin) => {
            let (pin_status, pin_run) = pin_columns(pin);
            latest_holder_step(
                client,
                ADOPT_QUEUE_CLAIM_PINNED_SQL,
                &[
                    Some(id_str.as_str()),
                    Some(old_lease.as_str()),
                    Some(new_lease.as_str()),
                    Some(pin_status),
                    pin_run,
                ],
                generation,
            )
        }
    }
}

pub(crate) fn queue_spawn_port(
    client: &mut PgClient,
    entry: EntryId,
    worker: &str,
    generation: Generation,
    pin: Option<&brokkr_store::ports::EntryPin>,
) -> Result<(), StoreError> {
    let (id_str, lease) = queue_lease_args(entry, worker, generation);
    let now = now_rfc3339();
    match pin {
        None => latest_holder_step(
            client,
            MARK_QUEUE_SPAWNED_SQL,
            &[
                Some(id_str.as_str()),
                Some(now.as_str()),
                Some(lease.as_str()),
            ],
            generation,
        ),
        Some(pin) => {
            let (pin_status, pin_run) = pin_columns(pin);
            latest_holder_step(
                client,
                MARK_QUEUE_SPAWNED_PINNED_SQL,
                &[
                    Some(id_str.as_str()),
                    Some(now.as_str()),
                    Some(lease.as_str()),
                    Some(pin_status),
                    pin_run,
                ],
                generation,
            )
        }
    }
}

pub(crate) fn queue_entry_spawned(
    client: &mut PgClient,
    entry: EntryId,
) -> Result<bool, StoreError> {
    let row = query_entry_row(client, SELECT_ENTRY_SPAWNED_SQL, entry)?;
    Ok(row
        .get_opt_str(0)
        .map_err(PgError::into_store_error)?
        .is_some())
}

fn validate_wait_list(waits: &[Wait]) -> Result<(), StoreError> {
    let mut seen = BTreeSet::new();
    for &wait in waits {
        if !WaitOn::ALL.contains(&wait.on) {
            return Err(QueueRefusal::NotACondition(wait).into());
        }
        if !seen.insert(wait.entry) {
            return Err(QueueRefusal::DuplicateWait(wait.entry).into());
        }
    }
    Ok(())
}

pub(crate) fn parse_wait_on(word: &str) -> Result<WaitOn, StoreError> {
    WaitOn::ALL
        .into_iter()
        .find(|known| known.word() == word)
        .ok_or_else(|| {
            StoreError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown queue wait condition '{word}'"),
            ))
        })
}

/// One entry row, its place counted in its own realm's queue by `places`.
fn decode_queue_row(
    row: &PgRow,
    waits_by_entry: &mut BTreeMap<i64, Vec<Wait>>,
    places: &mut BTreeMap<Option<String>, u32>,
) -> Result<QueueEntry, StoreError> {
    let id = row.get_i64(0).map_err(PgError::into_store_error)?;
    let status = row.get_str(1).map_err(PgError::into_store_error)?;
    let priority = row.get_i64(2).map_err(PgError::into_store_error)?;
    let payload = decode_pg_text(row.get_str(3).map_err(PgError::into_store_error)?)
        .map_err(PgError::into_store_error)?;
    let added_at = row
        .get_str(4)
        .map_err(PgError::into_store_error)?
        .to_string();
    let run_id = row.get_opt_str(5).map_err(PgError::into_store_error)?;
    let pin = row.get_opt_i64(6).map_err(PgError::into_store_error)?;
    let latch_seq = row.get_opt_i64(7).map_err(PgError::into_store_error)?;
    let latch_finding = decoded_opt_col(row, 8)?;
    let realm = decoded_opt_col(row, 9)?;
    let merged = row.get_i64(10).map_err(PgError::into_store_error)? != 0;
    let pos = places.entry(realm.clone()).or_insert(0);
    let (state, position) = decode_entry_state(status, run_id, merged, pos)?;
    let waits = waits_by_entry.remove(&id).unwrap_or_default();
    let mut entry = QueueEntry::new(
        EntryId(id),
        position,
        state,
        priority,
        waits,
        payload,
        added_at,
    );
    entry.set_pin(pin);
    entry.latch = latch_seq
        .zip(latch_finding)
        .map(|(seq, finding)| Latch::new(seq, finding));
    Ok(entry.with_realm(realm))
}

pub(super) fn decoded_text_col(row: &PgRow, col: usize) -> Result<String, StoreError> {
    let raw = row.get_str(col).map_err(PgError::into_store_error)?;
    decode_pg_text(raw).map_err(PgError::into_store_error)
}

pub(crate) fn decode_entry_state(
    status: &str,
    run_id: Option<&str>,
    merged: bool,
    pos: &mut u32,
) -> Result<(EntryState, Option<u32>), StoreError> {
    match status {
        "pending" => {
            *pos += 1;
            Ok((EntryState::Queued, Some(*pos)))
        }
        "held" => {
            *pos += 1;
            Ok((EntryState::Held, Some(*pos)))
        }
        "dropped" => Ok((EntryState::Dropped, None)),
        "launching" => {
            *pos += 1;
            Ok((EntryState::Launching, Some(*pos)))
        }
        "claimed" => match run_id.filter(|r| !r.is_empty()) {
            Some(run) => Ok((
                EntryState::Claimed {
                    run: run.to_string(),
                    merged,
                },
                None,
            )),
            None => {
                *pos += 1;
                Ok((EntryState::Launching, Some(*pos)))
            }
        },
        other => Err(StoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unknown queue entry status '{other}'"),
        ))),
    }
}
