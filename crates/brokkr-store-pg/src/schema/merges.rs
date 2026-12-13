//! Additive coordination schema for queue merge witnesses (decision 0068 ruling 1, `#1695`).

use super::{ColumnSpec, PgColType, TableSpec};
use crate::{wire::PgClient, PgError};

pub(crate) const QUEUE_MERGES_TABLE: &str = "brokkr_queue_merges";

const SELECT_QUEUE_MERGES_EXISTS_SQL: &str = "SELECT has_any_column_privilege(c.oid, 'SELECT')::int
    FROM pg_catalog.pg_class c
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
    WHERE n.nspname = current_schema() AND c.relname = $1 AND c.relkind IN ('r', 'p')";

pub(super) const QUEUE_MERGES_SPEC: TableSpec = TableSpec {
    name: QUEUE_MERGES_TABLE,
    columns: &[
        col!("seq", BigSerial, false, "PRIMARY KEY"),
        col!(
            "entry_id",
            BigInt,
            false,
            "REFERENCES brokkr_queue_entries(id)"
        ),
        col!("operator", Text, false, ""),
        col!("reason", Text, false, ""),
        col!("recorded_at", Text, false, ""),
    ],
    checks: &[],
    table_constraints: &[],
    indexes: &[
        "CREATE INDEX IF NOT EXISTS brokkr_queue_merges_entry_idx ON brokkr_queue_merges (entry_id)",
    ],
};

/// Check whether `brokkr_queue_merges` exists in `current_schema()` via
/// `pg_catalog`, surfacing SQLSTATE `42501` if it exists but the current role
/// lacks `SELECT` privilege on every column (table-level or column-level).
pub(crate) fn queue_merges_table_exists(tx: &mut PgClient) -> Result<bool, PgError> {
    let res = tx.query(SELECT_QUEUE_MERGES_EXISTS_SQL, &[Some(QUEUE_MERGES_TABLE)])?;
    let Some(row) = res.rows.first() else {
        return Ok(false);
    };
    if row.get_i64(0)? == 0 {
        return Err(PgError::insufficient_privilege(QUEUE_MERGES_TABLE));
    }
    Ok(true)
}
