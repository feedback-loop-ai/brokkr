//! Event-log fencing-epoch schema shared by route fences (`#1463` Slice 1)
//! and subject fences (`#1463` Slice 2).

use super::{CheckSpec, ColumnSpec, PgColType, TableSpec};

const FENCE_EPOCHS_TABLE_NAME: &str = "brokkr_fence_epochs";

pub(super) const FENCE_EPOCHS_TABLE: TableSpec = TableSpec {
    name: FENCE_EPOCHS_TABLE_NAME,
    columns: &[
        col!("subject", Text, false, "PRIMARY KEY"),
        col!("epoch", BigInt, false, "DEFAULT 0"),
    ],
    checks: &[CheckSpec {
        name: "brokkr_fence_epoch_nonneg_chk",
        expr: "epoch >= 0",
    }],
    table_constraints: &[],
    indexes: &[],
};
