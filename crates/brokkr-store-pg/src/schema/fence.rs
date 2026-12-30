//! Event-log and coordination fencing-epoch and event-log binding schemas
//! shared by route fences (`#1463` Slice 1) and subject fences (`#1463` Slice 2).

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
        col!("cooldown_until", BigInt, true, ""),
        col!("seeded", Integer, false, "DEFAULT 0"),
    ],
    checks: &[
        CheckSpec {
            name: "brokkr_fence_epoch_nonneg_chk",
            expr: "epoch >= 0",
        },
        CheckSpec {
            name: "brokkr_fence_seeded_bool_chk",
            expr: "seeded = 0 OR seeded = 1",
        },
    ],
    table_constraints: &[],
    indexes: &[],
};

/// Tokens written by the first `PgStore` that links an event log to a
/// coordination store (decision 0156, 2026-12-15 second ruling).
pub(super) const EVENT_LOG_BINDINGS_TABLE: TableSpec = TableSpec {
    name: "brokkr_event_log_bindings",
    columns: &[col!("token", Text, false, "PRIMARY KEY")],
    checks: &[],
    table_constraints: &[],
    indexes: &[],
};

/// Singleton identity of the single event log a coordination store serves
/// (decision 0156, 2026-12-15 second ruling).
pub(super) const COORDINATION_BINDING_TABLE: TableSpec = TableSpec {
    name: "brokkr_coordination_binding",
    columns: &[
        col!("singleton", Integer, false, "PRIMARY KEY"),
        col!("token", Text, false, ""),
        col!("event_database", Text, false, ""),
        col!("event_schema", Text, false, ""),
        col!("same_live_server", Integer, false, ""),
    ],
    checks: &[
        CheckSpec {
            name: "brokkr_coord_binding_singleton_chk",
            expr: "singleton = 1",
        },
        CheckSpec {
            name: "brokkr_coord_binding_server_chk",
            expr: "same_live_server = 0 OR same_live_server = 1",
        },
    ],
    table_constraints: &[],
    indexes: &[],
};

const V5_TO_V6_FENCE_ALTERS: &[&str] = &[
    "ALTER TABLE brokkr_fence_epochs DROP CONSTRAINT IF EXISTS brokkr_fence_cooldown_until_nonneg_chk",
    "ALTER TABLE brokkr_fence_epochs ALTER COLUMN cooldown_until DROP NOT NULL",
    "ALTER TABLE brokkr_fence_epochs ALTER COLUMN cooldown_until DROP DEFAULT",
    "UPDATE brokkr_fence_epochs SET cooldown_until = NULL WHERE cooldown_until = 0",
    "ALTER TABLE brokkr_fence_epochs ADD COLUMN IF NOT EXISTS seeded INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE brokkr_fence_epochs DROP CONSTRAINT IF EXISTS brokkr_fence_seeded_bool_chk",
    "ALTER TABLE brokkr_fence_epochs ADD CONSTRAINT brokkr_fence_seeded_bool_chk CHECK (seeded = 0 OR seeded = 1)",
];

pub(super) fn v5_to_v6_alters(kind: SchemaKind) -> &'static [&'static str] {
    match kind {
        SchemaKind::EventLog | SchemaKind::Coordination => V5_TO_V6_FENCE_ALTERS,
        SchemaKind::Projection => &[],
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

fn index_name_from_ddl(ddl: &str) -> Option<&str> {
    ddl.trim_start()
        .strip_prefix("CREATE INDEX IF NOT EXISTS ")?
        .split_whitespace()
        .next()
}

fn table_indexes(kind: SchemaKind) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    for table in kind.tables().iter().chain(kind.additive_tables()) {
        for ddl in table.indexes {
            if let Some(name) = index_name_from_ddl(ddl) {
                out.push((table.name, name));
            }
        }
    }
    out
}

fn verify_required_indexes_read_only(tx: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    let ordinary = table_indexes(kind);
    let extra = kind.extra_indexes();
    let legacy = kind.legacy_indexes();
    let schema = current_schema(tx)?;
    if matches!(kind, SchemaKind::EventLog) && super::stale_claim_lease_index(tx, &schema)? {
        return Err(PgError::IncompatibleSchema(format!(
            "index '{}' needs recreation",
            super::CLAIM_LEASE_INDEX
        )));
    }
    for (table, name) in &ordinary {
        let params = [Some(schema.as_str()), Some(*table), Some(*name)];
        if tx.query(SELECT_INDEX_DEF_SQL, &params)?.rows.is_empty() {
            return Err(PgError::IncompatibleSchema(format!(
                "missing required index '{name}'"
            )));
        }
    }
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
/// DML role without `CREATE`): passes only when the current schema AND all required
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
