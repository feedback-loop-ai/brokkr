//! Additive coordination schema for queue merge witnesses (decision 0068 ruling 1, `#1695`).

use super::{ColumnSpec, PgColType, TableSpec};

pub(crate) const QUEUE_MERGES_TABLE: &str = "brokkr_queue_merges";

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
