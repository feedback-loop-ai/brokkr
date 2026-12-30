//! Check the SQL identity of stored events before trusting their envelopes.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{ChainError, EventEnvelope};
use brokkr_store::ports::{checked_seq, verify_chain_checked};
use brokkr_store::StoreError;

use super::decode_envelope;
use crate::error::{PgError, SQLSTATE_UNIQUE_VIOLATION};
use crate::schema::{encode_pg_text, jsonb_param};
use crate::wire::{PgClient, PgRow};

const INSERT_EVENT_SQL: &str = "INSERT INTO brokkr_events
        (run_id, seq, event_type, event_hash, prev_hash, recorded_at, envelope, envelope_json)
     VALUES ($1, $2::bigint, $3, $4, $5, $6, $7::jsonb, $8)";

pub(super) fn decode_candidate(
    run_id: &str,
    row: &PgRow,
    first: bool,
) -> Result<EventEnvelope, StoreError> {
    let seq = row.get_i64(1).map_err(PgError::into_store_error)?;
    if seq < 1 || (first && seq != 1) {
        return Err(StoreError::Chain(ChainError::SeqGap {
            seq: seq.max(0) as u64,
            expected: 1,
        }));
    }
    let event = decode_stored_event(run_id, seq, row, 2)?;
    let previous = if event.seq == 1 {
        ZERO_HASH
    } else {
        row.get_opt_str(4)
            .map_err(PgError::into_store_error)?
            .ok_or(StoreError::Chain(ChainError::BrokenChain {
                seq: event.seq,
                prev_seq: event.seq - 1,
            }))?
    };
    verify_chain_checked(
        run_id,
        (event.seq - 1, previous),
        std::slice::from_ref(&event),
    )?;
    Ok(event)
}

pub(super) fn decode_stream_row(run_id: &str, row: &PgRow) -> Result<EventEnvelope, StoreError> {
    let seq = row.get_i64(0).map_err(PgError::into_store_error)?;
    if seq < 1 {
        return Err(StoreError::RowBeforeChain {
            run_id: run_id.to_string(),
            seq,
        });
    }
    decode_stored_event(run_id, seq, row, 1)
}

fn decode_stored_event(
    run_id: &str,
    sql_seq: i64,
    row: &PgRow,
    hash_column: usize,
) -> Result<EventEnvelope, StoreError> {
    let sql_hash = row
        .get_str(hash_column)
        .map_err(PgError::into_store_error)?;
    let raw = row
        .get_str(hash_column + 1)
        .map_err(PgError::into_store_error)?;
    let envelope = decode_envelope(run_id, sql_seq, raw)?;
    if sql_seq as u64 != envelope.seq {
        return Err(StoreError::Chain(ChainError::SeqGap {
            seq: envelope.seq,
            expected: sql_seq as u64,
        }));
    }
    if sql_hash != envelope.event_hash {
        return Err(StoreError::Chain(ChainError::BadHash { seq: envelope.seq }));
    }
    Ok(envelope)
}

pub(crate) fn decode_rows(run_id: &str, rows: &[PgRow]) -> Result<Vec<EventEnvelope>, StoreError> {
    rows.iter()
        .map(|row| decode_stream_row(run_id, row))
        .collect()
}

pub(super) fn insert_events(
    tx: &mut PgClient,
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    for envelope in envelopes {
        let seq = checked_seq(envelope.seq)?;
        let seq_str = seq.to_string();
        let envelope_json = serde_json::to_string(envelope)?;
        let envelope_value = serde_json::to_value(envelope)?;
        let envelope_jsonb = jsonb_param(&envelope_value, &envelope_json);
        let recorded_enc = encode_pg_text(&envelope.recorded_at);
        tx.query(
            INSERT_EVENT_SQL,
            &[
                Some(run_id),
                Some(seq_str.as_str()),
                Some(envelope.event_type.as_str()),
                Some(envelope.event_hash.as_str()),
                Some(envelope.previous_hash.as_str()),
                Some(recorded_enc.as_ref()),
                envelope_jsonb,
                Some(envelope_json.as_str()),
            ],
        )
        .map_err(|err| {
            if err.sqlstate() == Some(SQLSTATE_UNIQUE_VIOLATION) {
                StoreError::AppendConflict { seq: envelope.seq }
            } else {
                err.into_store_error()
            }
        })?;
        tx.notify_after_commit();
    }
    Ok(())
}
