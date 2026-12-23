//! PostgreSQL per-subject lock fence epochs (`brokkr_lock_fences`, schema v6,
//! decision 0156 ruling 4): each session advisory lock acquisition bumps its
//! subject's epoch, and a peer-guarded write takes `FOR SHARE` on that row
//! inside its committing transaction so a new tenure cannot start before the
//! write commits or rolls back.

use super::{CheckSpec, ColumnSpec, PgColType, TableSpec};

pub(super) const LOCK_FENCES_TABLE: TableSpec = TableSpec {
    name: "brokkr_lock_fences",
    columns: &[
        col!("lock_key", BigInt, false, "PRIMARY KEY"),
        col!("epoch", BigInt, false, ""),
    ],
    checks: &[CheckSpec {
        name: "brokkr_lock_fences_epoch_chk",
        expr: "epoch > 0",
    }],
    table_constraints: &[],
    indexes: &[],
};
