//! Additive coordination schema for queue merge witnesses (decision 0068 ruling 1, `#1695`).

use std::collections::BTreeMap;

use super::{check_table_columns, ColumnSpec, ObservedColumn, PgColType, TableSpec};
use crate::{wire::PgClient, PgError};

pub(crate) const QUEUE_MERGES_TABLE: &str = "brokkr_queue_merges";

const SELECT_QUEUE_MERGES_EXISTS_SQL: &str = "SELECT has_any_column_privilege(c.oid, 'SELECT')::int
    FROM pg_catalog.pg_class c
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
    WHERE n.nspname = current_schema() AND c.relname = $1 AND c.relkind IN ('r', 'p')";

const SELECT_QUEUE_MERGES_COLUMNS_SQL: &str = "SELECT a.attname,
    ic.data_type,
    ic.is_nullable,
    has_column_privilege(c.oid, a.attnum, 'SELECT')::int
    FROM pg_catalog.pg_attribute a
    JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
    LEFT JOIN information_schema.columns ic
      ON ic.table_schema = n.nspname
     AND ic.table_name = c.relname
     AND ic.column_name = a.attname
    WHERE n.nspname = current_schema()
      AND c.relname = $1
      AND c.relkind IN ('r', 'p')
      AND a.attnum > 0
      AND NOT a.attisdropped";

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

/// Verify `brokkr_queue_merges` columns and `SELECT` privileges on fresh
/// read-only opens in a single statement: `pg_catalog.pg_attribute`
/// establishes column existence and `SELECT` readability, while `LEFT JOIN
/// information_schema.columns` keeps type and nullability resolution identical
/// to `verify_table_columns` (including domain-typed columns) without widening
/// `SELECT` checks onto other tables or writable initialization.
pub(super) fn verify_queue_merges_columns(
    tx: &mut PgClient,
    table: &TableSpec,
) -> Result<(), PgError> {
    let res = tx.query(SELECT_QUEUE_MERGES_COLUMNS_SQL, &[Some(table.name)])?;
    let mut observed = BTreeMap::new();
    for row in &res.rows {
        let col = if row.get_i64(3)? == 0 {
            ObservedColumn::Unreadable
        } else {
            ObservedColumn::Readable {
                data_type: row.get_str(1)?,
                is_nullable: row.get_str(2)?,
            }
        };
        observed.insert(row.get_str(0)?, col);
    }
    check_table_columns(table, &observed)
}
