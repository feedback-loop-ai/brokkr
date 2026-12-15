//! Event-log and coordination fencing-epoch schema shared by route fences
//! (`#1463` Slice 1) and subject fences (`#1463` Slice 2), plus the read-only
//! already-current schema fast path for least-privilege roles.

use crate::wire::PgClient;
use crate::PgError;

use super::{
    current_schema, verify_no_stale_worktree_branch_index, verify_schema_version_read_only,
    verify_table_checks, verify_table_columns, CheckSpec, ColumnSpec, ExtraIndexSpec, PgColType,
    SchemaKind, TableSpec, EVENT_TABLE, SCHEMA_META_TABLE, SELECT_INDEX_DEF_SQL,
    SELECT_LEGACY_INDEX_SQL,
};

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

/// Return `Ok(true)` when `kind`'s schema is already initialized at
/// `CURRENT_SCHEMA_VERSION` with all required tables, constraints, and indexes
/// present (and no legacy indexes remaining), using read-only metadata queries
/// only so least-privilege DML roles can connect without `CREATE` or ownership.
pub(super) fn schema_already_current(
    client: &mut PgClient,
    kind: SchemaKind,
) -> Result<bool, PgError> {
    let check = client.in_transaction(
        |tx| {
            verify_table_columns(tx, &SCHEMA_META_TABLE)?;
            verify_schema_version_read_only(tx, kind.component())?;
            for table in kind.tables().iter().chain(kind.additive_tables()) {
                verify_table_columns(tx, table)?;
                verify_table_checks(tx, table)?;
                verify_no_stale_worktree_branch_index(tx, table)?;
            }
            let extra = kind.extra_indexes();
            let legacy = kind.legacy_indexes();
            if !extra.is_empty() || !legacy.is_empty() {
                let schema = current_schema(tx)?;
                for spec in &extra {
                    let params = [Some(schema.as_str()), Some(EVENT_TABLE), Some(spec.name)];
                    let res = tx.query(SELECT_INDEX_DEF_SQL, &params)?;
                    let Some(row) = res.rows.first() else {
                        return Err(PgError::IncompatibleSchema(format!(
                            "missing required index '{}'",
                            spec.name
                        )));
                    };
                    let def = row.get_str(0)?.to_ascii_lowercase();
                    if !extra_index_def_valid(spec, &def) {
                        return Err(PgError::IncompatibleSchema(format!(
                            "index '{}' needs recreation",
                            spec.name
                        )));
                    }
                }
                for leg in legacy {
                    let params = [Some(schema.as_str()), Some(leg.table), Some(leg.index)];
                    if !tx.query(SELECT_LEGACY_INDEX_SQL, &params)?.rows.is_empty() {
                        return Err(PgError::IncompatibleSchema(format!(
                            "legacy index '{}' still present",
                            leg.index
                        )));
                    }
                }
            }
            Ok(())
        },
        |err| err,
    );
    match check {
        Ok(()) => Ok(true),
        Err(PgError::IncompatibleSchema(_)) => Ok(false),
        Err(err) => Err(err),
    }
}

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
