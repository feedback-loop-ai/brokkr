//! PostgreSQL queue merge records (decision 0068 ruling 1).

use brokkr_store::ports::now_rfc3339;
use brokkr_store::{admit_queue_command, Attribution, EntryId, QueueCommand, StoreError};

use super::{decode_entry_state, query_entry_row, SELECT_ENTRY_STATUS_FOR_UPDATE_SQL};
use crate::error::PgError;
use crate::schema::{encode_pg_text, table_exists, QUEUE_MERGES_TABLE};
use crate::wire::PgClient;

// Both queue views and claims read the witness alongside the entry's state.
macro_rules! queue_merge_exists {
    () => {
        "(EXISTS (SELECT 1 FROM brokkr_queue_merges m WHERE m.entry_id = e.id))::int"
    };
}
pub(crate) use queue_merge_exists;

const INSERT_QUEUE_MERGE_SQL: &str =
    "INSERT INTO brokkr_queue_merges (entry_id, operator, reason, recorded_at) VALUES ($1::bigint, $2, $3, $4)";

pub(crate) fn select_queue_sql(
    tx: &mut PgClient,
    with_merges: &'static str,
    without_merges: &'static str,
) -> Result<&'static str, StoreError> {
    if table_exists(tx, QUEUE_MERGES_TABLE).map_err(PgError::into_store_error)? {
        Ok(with_merges)
    } else {
        Ok(without_merges)
    }
}

pub(crate) fn queue_merge(
    client: &mut PgClient,
    entry: EntryId,
    by: Attribution<'_>,
) -> Result<(), StoreError> {
    client.in_transaction(
        |tx| {
            let row = query_entry_row(tx, SELECT_ENTRY_STATUS_FOR_UPDATE_SQL, entry)?;
            let status = row.get_str(0).map_err(PgError::into_store_error)?;
            let run = row.get_opt_str(1).map_err(PgError::into_store_error)?;
            let (state, _) = decode_entry_state(status, run, false, &mut 0)?;
            admit_queue_command(entry, state, QueueCommand::Merged)?;
            tx.query(
                INSERT_QUEUE_MERGE_SQL,
                &[
                    Some(&entry.0.to_string()),
                    Some(encode_pg_text(by.operator).as_ref()),
                    Some(encode_pg_text(by.reason).as_ref()),
                    Some(&now_rfc3339()),
                ],
            )
            .map_err(PgError::into_store_error)?;
            Ok(())
        },
        PgError::into_store_error,
    )
}
