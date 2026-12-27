//! The additive table of kept page rows (decision 0089, [`crate::kept_runs`]).

use super::{ColumnSpec, PgColType, TableSpec};

pub(crate) const KEPT_RUNS: &str = "brokkr_kept_runs";

pub(super) const KEPT_RUNS_TABLE: TableSpec = TableSpec {
    name: KEPT_RUNS,
    columns: &[
        col!("run_id", Text, false, "PRIMARY KEY"),
        col!("format", BigInt, false, ""),
        col!("folded_seq", BigInt, false, ""),
        col!("folded_hash", Text, false, ""),
        col!("row_json", Text, false, ""),
        col!("kept_json", Text, false, ""),
    ],
    checks: &[],
    table_constraints: &[],
    indexes: &[],
};
