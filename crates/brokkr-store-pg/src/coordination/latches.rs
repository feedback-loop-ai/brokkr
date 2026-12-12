//! PostgreSQL queue realm-drift latch and repin persistence (`#1455` Slice 2B,
//! decision 0068, decision 0148).

use brokkr_store::ports::now_rfc3339;
use brokkr_store::{realm_of_payload, Attribution, EntryId, Latch, QueueRefusal, Seen, StoreError};

use crate::error::PgError;
use crate::schema::encode_pg_text;
use crate::wire::{PgClient, PgRow};

use super::{decoded_text_col, query_entry_row};

const SELECT_ENTRY_LATCH_SQL: &str =
    "SELECT seq, finding FROM brokkr_queue_latches WHERE entry_id = $1::bigint AND released_at IS NULL ORDER BY seq DESC LIMIT 1";
const SELECT_ENTRY_PIN_SQL: &str =
    "SELECT MAX(seq) FROM brokkr_queue_repins WHERE entry_id = $1::bigint";
const SELECT_ENTRY_STATUS_FOR_UPDATE_SQL: &str =
    "SELECT status, run_id FROM brokkr_queue_entries WHERE id = $1::bigint FOR UPDATE";
const INSERT_QUEUE_LATCH_SQL: &str =
    "INSERT INTO brokkr_queue_latches (entry_id, finding, operator, reason, recorded_at) VALUES ($1::bigint, $2, $3, $4, $5)";
const UPDATE_QUEUE_REPIN_SQL: &str =
    "UPDATE brokkr_queue_entries SET payload = $2 WHERE id = $1::bigint";
const INSERT_QUEUE_REPIN_SQL: &str =
    "INSERT INTO brokkr_queue_repins (entry_id, payload, operator, reason, recorded_at) VALUES ($1::bigint, $2, $3, $4, $5)";
const RELEASE_QUEUE_LATCHES_SQL: &str =
    "UPDATE brokkr_queue_latches SET released_by = $2, released_reason = $3, released_at = $4 WHERE entry_id = $1::bigint AND released_at IS NULL";

fn decode_latch_row(lrow: &PgRow) -> Result<(i64, Latch), StoreError> {
    let seq = lrow.get_i64(0).map_err(PgError::into_store_error)?;
    let finding = decoded_text_col(lrow, 1)?;
    Ok((seq, Latch::new(seq, finding)))
}

fn lock_waiting_entry_row(tx: &mut PgClient, entry: EntryId) -> Result<(), StoreError> {
    let row = query_entry_row(tx, SELECT_ENTRY_STATUS_FOR_UPDATE_SQL, entry)?;
    let status = row.get_str(0).map_err(PgError::into_store_error)?;
    let run_id = row.get_opt_str(1).map_err(PgError::into_store_error)?;
    match status {
        "pending" | "held" => Ok(()),
        "launching" => Err(QueueRefusal::Launching(entry).into()),
        "claimed" => Err(QueueRefusal::Claimed {
            entry,
            run: run_id.unwrap_or_default().to_string(),
        }
        .into()),
        _ => Err(QueueRefusal::Dropped(entry).into()),
    }
}

fn lock_waiting_entry_and_verify_seen(
    tx: &mut PgClient,
    entry: EntryId,
    id_str: &str,
    seen: Seen,
    for_repin: bool,
) -> Result<(), StoreError> {
    lock_waiting_entry_row(tx, entry)?;
    let cur = tx
        .query(SELECT_ENTRY_LATCH_SQL, &[Some(id_str)])
        .map_err(PgError::into_store_error)?;
    let parsed = cur.rows.first().map(decode_latch_row).transpose()?;
    let (standing_seq, standing) = match parsed {
        Some((seq, latch)) => (Some(seq), Some(latch)),
        None => (None, None),
    };
    let pin_res = tx
        .query(SELECT_ENTRY_PIN_SQL, &[Some(id_str)])
        .map_err(PgError::into_store_error)?;
    let standing_pin = pin_res
        .rows
        .first()
        .map(|r| r.get_opt_i64(0))
        .transpose()
        .map_err(PgError::into_store_error)?
        .flatten();
    if standing_seq != seen.latch() {
        let refusal = if for_repin {
            QueueRefusal::LatchMoved { entry, standing }
        } else {
            QueueRefusal::Unmeasured { entry }
        };
        return Err(refusal.into());
    }
    if standing_pin != seen.pin() {
        let refusal = if for_repin {
            QueueRefusal::PinMoved { entry }
        } else {
            QueueRefusal::Unmeasured { entry }
        };
        return Err(refusal.into());
    }
    Ok(())
}

pub(crate) fn queue_latch_in_tx(
    tx: &mut PgClient,
    entry: EntryId,
    finding: &str,
    seen: Seen,
    by: Attribution<'_>,
) -> Result<(), StoreError> {
    let id_str = entry.0.to_string();
    let enc_finding = encode_pg_text(finding);
    let enc_op = encode_pg_text(by.operator);
    let enc_reason = encode_pg_text(by.reason);
    let now = now_rfc3339();
    lock_waiting_entry_and_verify_seen(tx, entry, &id_str, seen, false)?;
    tx.query(
        INSERT_QUEUE_LATCH_SQL,
        &[
            Some(id_str.as_str()),
            Some(enc_finding.as_ref()),
            Some(enc_op.as_ref()),
            Some(enc_reason.as_ref()),
            Some(&now),
        ],
    )
    .map_err(PgError::into_store_error)?;
    Ok(())
}

pub(crate) fn queue_latch(
    client: &mut PgClient,
    entry: EntryId,
    finding: &str,
    seen: Seen,
    by: Attribution<'_>,
) -> Result<(), StoreError> {
    client.in_transaction(
        |tx| queue_latch_in_tx(tx, entry, finding, seen, by),
        PgError::into_store_error,
    )
}

pub(crate) fn queue_repin(
    client: &mut PgClient,
    entry: EntryId,
    payload: &str,
    seen: Seen,
    by: Attribution<'_>,
) -> Result<(), StoreError> {
    let id_str = entry.0.to_string();
    let enc_payload = encode_pg_text(payload);
    let enc_op = encode_pg_text(by.operator);
    let enc_reason = encode_pg_text(by.reason);
    let now = now_rfc3339();
    client.in_transaction(
        |tx| {
            lock_waiting_entry_and_verify_seen(tx, entry, &id_str, seen, true)?;
            realm_of_payload(payload)?;
            tx.query(
                UPDATE_QUEUE_REPIN_SQL,
                &[Some(id_str.as_str()), Some(enc_payload.as_ref())],
            )
            .map_err(PgError::into_store_error)?;
            tx.query(
                INSERT_QUEUE_REPIN_SQL,
                &[
                    Some(id_str.as_str()),
                    Some(enc_payload.as_ref()),
                    Some(enc_op.as_ref()),
                    Some(enc_reason.as_ref()),
                    Some(&now),
                ],
            )
            .map_err(PgError::into_store_error)?;
            tx.query(
                RELEASE_QUEUE_LATCHES_SQL,
                &[
                    Some(id_str.as_str()),
                    Some(enc_op.as_ref()),
                    Some(enc_reason.as_ref()),
                    Some(&now),
                ],
            )
            .map_err(PgError::into_store_error)?;
            Ok(())
        },
        PgError::into_store_error,
    )
}
