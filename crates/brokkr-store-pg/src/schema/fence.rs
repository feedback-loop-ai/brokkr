//! Event-log and coordination fencing-epoch schema shared by route fences
//! (`#1463` Slice 1) and subject fences (`#1463` Slice 2).

use crate::wire::PgClient;
use crate::PgError;

use super::{
    current_schema, verify_schema_read_only_tx, CheckSpec, ColumnSpec, ExtraIndexSpec, PgColType,
    SchemaKind, TableSpec, EVENT_TABLE, SELECT_INDEX_DEF_SQL, SELECT_LEGACY_INDEX_SQL,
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

fn verify_required_indexes_read_only(tx: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    let extra = kind.extra_indexes();
    let legacy = kind.legacy_indexes();
    if extra.is_empty() && legacy.is_empty() {
        return Ok(());
    }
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
    Ok(())
}

/// Fallback used when `init_schema` receives SQLSTATE `42501` (least-privilege
/// DML role without `CREATE`): passes only when the v5 schema AND all required
/// indexes are already present (and no legacy indexes remain). Refuses with a
/// typed [`PgError::IncompatibleSchema`] naming any missing or invalid index,
/// and preserves the original `42501` error when the schema is uninitialized.
pub(super) fn verify_writer_schema_fallback(
    client: &mut PgClient,
    kind: SchemaKind,
    perm_err: PgError,
) -> Result<(), PgError> {
    let checked = client.in_transaction(
        |tx| {
            if verify_schema_read_only_tx(tx, kind).is_err() {
                return Ok(false);
            }
            verify_required_indexes_read_only(tx, kind)?;
            Ok(true)
        },
        |err| err,
    )?;
    if checked {
        Ok(())
    } else {
        Err(perm_err)
    }
}
