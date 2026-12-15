//! Event-log and coordination fencing-epoch schema shared by route fences
//! (`#1463` Slice 1) and subject fences (`#1463` Slice 2).

use super::{CheckSpec, ColumnSpec, ExtraIndexSpec, PgColType, TableSpec};

const FENCE_EPOCHS_TABLE_NAME: &str = "brokkr_fence_epochs";

pub(super) const FENCE_EPOCHS_TABLE: TableSpec = TableSpec {
    name: FENCE_EPOCHS_TABLE_NAME,
    columns: &[
        col!("subject", Text, false, "PRIMARY KEY"),
        col!("epoch", BigInt, false, "DEFAULT 0"),
        col!("cooldown_until", BigInt, false, "DEFAULT 0"),
    ],
    checks: &[
        CheckSpec {
            name: "brokkr_fence_epoch_nonneg_chk",
            expr: "epoch >= 0",
        },
        CheckSpec {
            name: "brokkr_fence_cooldown_until_nonneg_chk",
            expr: "cooldown_until >= 0",
        },
    ],
    table_constraints: &[],
    indexes: &[],
};

fn index_key_order_holds(name: &str, def: &str) -> bool {
    let key_part = def.split(" where ").next().unwrap_or(def);
    let ordered: &[&str] = if name == "brokkr_events_checkpoint_attempt_idx" {
        &["run_id", "md5(", "seq"]
    } else {
        &["run_id", "seq"]
    };
    let mut cursor = 0usize;
    for tok in ordered {
        let Some(rel) = key_part[cursor..].find(tok) else {
            return false;
        };
        cursor += rel + tok.len();
    }
    true
}

pub(super) fn extra_index_def_valid(spec: &ExtraIndexSpec, def: &str) -> bool {
    spec.required_tokens
        .iter()
        .all(|tok| def.contains(tok.as_str()))
        && !def.contains("envelope_json")
        && index_key_order_holds(spec.name, def)
}
