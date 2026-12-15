//! PostgreSQL DDL, schema compatibility verification, JSONB NUL filtering,
//! and lossless PostgreSQL `TEXT` NUL escaping.

mod encoding;
mod realms;
pub(crate) use encoding::{decode_pg_text, encode_pg_text, jsonb_param};
mod event_indexes;
use event_indexes::{event_log_extra_indexes, ExtraIndexSpec, EVENT_TABLE};
pub(crate) use event_indexes::{
    seat_candidate_predicate, terminal_predicate, CHECKPOINT_ATTEMPT_KEY_EXPR,
    CHECKPOINT_PREDICATE, FIRST_STARTED_PREDICATE,
};
#[cfg(test)]
pub(crate) use realms::UNFILLED_SQL;

use std::collections::BTreeMap;

use crate::wire::PgClient;
use crate::PgError;

/// Version 6 adds route fences and binds each coordination store to one event log.
pub(crate) const CURRENT_SCHEMA_VERSION: i64 = 6;
const V5_SCHEMA_VERSION: i64 = 5;
const V4_SCHEMA_VERSION: i64 = 4;
const PREVIOUS_SCHEMA_VERSION: i64 = 3;

/// Fixed 64-bit PostgreSQL transaction advisory lock key (`"brokschm"`)
/// serializing concurrent first-open schema initialization.
const SCHEMA_INIT_LOCK_KEY: i64 = 0x6272_6f6b_7363_686d;
const ACQUIRE_SCHEMA_LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1::bigint)";
const SELECT_TABLE_COLUMNS_SQL: &str = "SELECT column_name, data_type, is_nullable
    FROM information_schema.columns
    WHERE table_schema = current_schema() AND table_name = $1";
const SELECT_TABLE_CHECKS_SQL: &str = "SELECT c.conname, pg_get_constraintdef(c.oid)
    FROM pg_constraint c
    JOIN pg_class t ON t.oid = c.conrelid
    JOIN pg_namespace n ON n.oid = t.relnamespace
    WHERE n.nspname = current_schema()
      AND t.relname = $1
      AND c.contype = 'c'";
const UPSERT_SCHEMA_META_SQL: &str = "INSERT INTO brokkr_pg_schema_meta (component, version)
    VALUES ($1, $2::integer)
    ON CONFLICT (component) DO NOTHING";
const SELECT_SCHEMA_META_SQL: &str =
    "SELECT version FROM brokkr_pg_schema_meta WHERE component = $1";
const BUMP_SCHEMA_META_SQL: &str =
    "UPDATE brokkr_pg_schema_meta SET version = $2::integer WHERE component = $1 AND version = $3::integer";
const SELECT_CURRENT_SCHEMA_SQL: &str = "SELECT current_schema()";
macro_rules! index_lookup_sql {
    ($select:literal) => {
        concat!(
            "SELECT ",
            $select,
            "
    FROM pg_index ix
    JOIN pg_class i ON i.oid = ix.indexrelid
    JOIN pg_class t ON t.oid = ix.indrelid
    JOIN pg_namespace n ON n.oid = i.relnamespace
    WHERE n.nspname = $1
      AND t.relnamespace = n.oid
      AND t.relname = $2
      AND i.relname = $3"
        )
    };
}
const SELECT_LEGACY_INDEX_SQL: &str = index_lookup_sql!("1");
const SELECT_INDEX_DEF_SQL: &str = index_lookup_sql!("pg_get_indexdef(i.oid)");

#[derive(Clone, Copy)]
pub(crate) enum PgColType {
    Text,
    Integer,
    BigInt,
    BigSerial,
    Jsonb,
}

impl PgColType {
    fn ddl_type(self) -> &'static str {
        match self {
            Self::Text => "TEXT",
            Self::Integer => "INTEGER",
            Self::BigInt => "BIGINT",
            Self::BigSerial => "BIGSERIAL",
            Self::Jsonb => "JSONB",
        }
    }

    pub(crate) fn information_schema_type(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Integer => "integer",
            Self::BigInt | Self::BigSerial => "bigint",
            Self::Jsonb => "jsonb",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ColumnSpec {
    pub(crate) name: &'static str,
    pub(crate) col_type: PgColType,
    pub(crate) nullable: bool,
    pub(crate) extras: &'static str,
}

macro_rules! col {
    ($name:expr, $ty:ident, $nullable:expr, $extras:expr) => {
        ColumnSpec {
            name: $name,
            col_type: PgColType::$ty,
            nullable: $nullable,
            extras: $extras,
        }
    };
}

impl ColumnSpec {
    pub(crate) fn is_nullable_word(self) -> &'static str {
        if self.nullable {
            "YES"
        } else {
            "NO"
        }
    }

    fn ddl_fragment(self) -> String {
        let mut out = format!("{} {}", self.name, self.col_type.ddl_type());
        if !self.nullable {
            out.push_str(" NOT NULL");
        }
        if !self.extras.is_empty() {
            out.push(' ');
            out.push_str(self.extras);
        }
        out
    }
}

#[derive(Clone, Copy)]
struct LegacyIndexSpec {
    table: &'static str,
    index: &'static str,
}

#[derive(Clone, Copy)]
pub(crate) struct CheckSpec {
    pub(crate) name: &'static str,
    pub(crate) expr: &'static str,
}

#[derive(Clone, Copy)]
pub(crate) struct TableSpec {
    pub(crate) name: &'static str,
    pub(crate) columns: &'static [ColumnSpec],
    pub(crate) checks: &'static [CheckSpec],
    pub(crate) table_constraints: &'static [&'static str],
    pub(crate) indexes: &'static [&'static str],
}

impl TableSpec {
    fn create_table_sql(&self) -> String {
        let mut defs: Vec<String> = self.columns.iter().map(|c| c.ddl_fragment()).collect();
        for chk in self.checks {
            defs.push(format!("CONSTRAINT {} CHECK ({})", chk.name, chk.expr));
        }
        for tc in self.table_constraints {
            defs.push((*tc).to_string());
        }
        format!(
            "CREATE TABLE IF NOT EXISTS {} (
    {}
)",
            self.name,
            defs.join(
                ",
    "
            )
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) enum SchemaKind {
    EventLog,
    Projection,
    Coordination,
}

impl SchemaKind {
    pub(crate) const ALL: [Self; 3] = [Self::EventLog, Self::Projection, Self::Coordination];

    fn component(self) -> &'static str {
        match self {
            SchemaKind::EventLog => "event_log",
            SchemaKind::Projection => "projection",
            SchemaKind::Coordination => "coordination",
        }
    }

    pub(crate) fn tables(self) -> &'static [TableSpec] {
        match self {
            SchemaKind::EventLog => EVENT_LOG_TABLES,
            SchemaKind::Projection => PROJECTION_TABLES,
            SchemaKind::Coordination => COORDINATION_TABLES,
        }
    }

    /// Additive tables introduced after v0.17.0 while keeping
    /// `CURRENT_SCHEMA_VERSION` backwards-compatible on strict read-only opens.
    pub(crate) fn additive_tables(self) -> &'static [TableSpec] {
        match self {
            SchemaKind::Coordination => ADDITIVE_COORDINATION_TABLES,
            SchemaKind::EventLog | SchemaKind::Projection => &[],
        }
    }

    fn extra_indexes(self) -> Vec<ExtraIndexSpec> {
        match self {
            SchemaKind::EventLog => event_log_extra_indexes(),
            SchemaKind::Projection | SchemaKind::Coordination => Vec::new(),
        }
    }

    fn legacy_indexes(self) -> &'static [LegacyIndexSpec] {
        match self {
            SchemaKind::Projection => &[LegacyIndexSpec {
                table: "brokkr_projected_runs",
                index: "brokkr_projected_runs_created_idx",
            }],
            SchemaKind::EventLog | SchemaKind::Coordination => &[],
        }
    }

    fn v3_to_v4_alters(self) -> &'static [&'static str] {
        match self {
            SchemaKind::EventLog => {
                &["ALTER TABLE brokkr_runs ADD COLUMN IF NOT EXISTS claim_lease TEXT"]
            }
            SchemaKind::Projection => &[],
            SchemaKind::Coordination => &[
                "ALTER TABLE brokkr_provider_cooldowns ADD COLUMN IF NOT EXISTS held BIGINT",
                "ALTER TABLE brokkr_provider_cooldowns ADD COLUMN IF NOT EXISTS max_seconds BIGINT",
                "ALTER TABLE brokkr_queue_entries ADD COLUMN IF NOT EXISTS spawned_at TEXT",
            ],
        }
    }
}

pub(crate) const SCHEMA_META_TABLE: TableSpec = TableSpec {
    name: "brokkr_pg_schema_meta",
    columns: &[
        col!("component", Text, false, "PRIMARY KEY"),
        col!("version", Integer, false, ""),
    ],
    checks: &[],
    table_constraints: &[],
    indexes: &[],
};

pub(crate) const QUEUE_AUDIT_COLUMNS: [ColumnSpec; 5] = [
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
];

const QUEUE_REPIN_COLUMNS: [ColumnSpec; 6] = [
    QUEUE_AUDIT_COLUMNS[0],
    QUEUE_AUDIT_COLUMNS[1],
    col!("payload", Text, false, ""),
    QUEUE_AUDIT_COLUMNS[2],
    QUEUE_AUDIT_COLUMNS[3],
    QUEUE_AUDIT_COLUMNS[4],
];

pub(crate) const fn queue_audit_table(
    name: &'static str,
    columns: &'static [ColumnSpec],
    indexes: &'static [&'static str],
) -> TableSpec {
    TableSpec {
        name,
        columns,
        checks: &[],
        table_constraints: &[],
        indexes,
    }
}

mod merges;
use merges::verify_queue_merges_columns;
pub(crate) use merges::{queue_merges_table_exists, QUEUE_MERGES_TABLE};

mod fence;
mod worktrees;
use worktrees::{verify_no_stale_worktree_branch_index, WORKTREES_TABLE};
pub(crate) use worktrees::{
    WORKTREES_BRANCH_CONSTRAINT, WORKTREES_PATH_CONSTRAINT, WORKTREES_PKEY_CONSTRAINT,
};

const EVENT_LOG_TABLES: &[TableSpec] = &[
    TableSpec {
        name: "brokkr_runs",
        columns: &[
            col!("run_id", Text, false, "PRIMARY KEY"),
            col!("manifest", Jsonb, true, ""),
            col!("manifest_json", Text, false, ""),
            col!("feature", Text, false, "DEFAULT ''"),
            col!("created_at", Text, false, "DEFAULT ''"),
            col!("list_order", BigSerial, false, ""),
            col!("claim_lease", Text, true, ""),
        ],
        checks: &[],
        table_constraints: &[],
        indexes: &[],
    },
    TableSpec {
        name: EVENT_TABLE,
        columns: &[
            col!("run_id", Text, false, "REFERENCES brokkr_runs(run_id)"),
            col!("seq", BigInt, false, "CHECK (seq >= 1)"),
            col!("event_type", Text, false, ""),
            col!("event_hash", Text, false, ""),
            col!("prev_hash", Text, false, ""),
            col!("recorded_at", Text, false, ""),
            col!("envelope", Jsonb, true, ""),
            col!("envelope_json", Text, false, ""),
        ],
        checks: &[],
        table_constraints: &["PRIMARY KEY (run_id, seq)"],
        indexes: &[],
    },
    fence::FENCE_EPOCHS_TABLE,
    fence::EVENT_LOG_BINDINGS_TABLE,
];

const PROJECTION_TABLES: &[TableSpec] = &[
    TableSpec {
        name: "brokkr_projected_runs",
        columns: &[
            col!("run_id", Text, false, "PRIMARY KEY"),
            col!("feature", Text, false, ""),
            col!("bundle_name", Text, false, "DEFAULT ''"),
            col!("created_at", Text, false, ""),
            col!("head_seq", BigInt, false, ""),
            col!("head_hash", Text, false, ""),
        ],
        checks: &[],
        table_constraints: &[],
        indexes: &[],
    },
    TableSpec {
        name: "brokkr_projected_events",
        columns: &[
            col!("run_id", Text, false, ""),
            col!("seq", BigInt, false, ""),
            col!("event_id", Text, false, ""),
            col!("event_type", Text, false, ""),
            col!("attempt_id", Text, true, ""),
            col!("member", Text, true, ""),
            col!("event_hash", Text, false, ""),
            col!("recorded_at", Text, false, ""),
            col!("payload", Jsonb, true, ""),
            col!("payload_json", Text, false, ""),
        ],
        checks: &[],
        table_constraints: &["PRIMARY KEY (run_id, seq)"],
        indexes: &[],
    },
];

const COORDINATION_TABLES: &[TableSpec] = &[
    TableSpec {
        name: "brokkr_queue_entries",
        columns: &[
            col!("id", BigSerial, false, "PRIMARY KEY"),
            col!("payload", Text, false, ""),
            col!("priority", BigInt, false, "DEFAULT 0"),
            col!("status", Text, false, "DEFAULT 'pending'"),
            col!("claimed_by", Text, true, ""),
            col!("claimed_at", Text, true, ""),
            col!("run_id", Text, true, ""),
            col!("added_at", Text, false, ""),
            col!("spawned_at", Text, true, ""),
            col!("realm", Text, true, ""),
            col!("claim_mark", BigInt, true, ""),
        ],
        checks: &[],
        table_constraints: &[],
        indexes: &[
            "CREATE INDEX IF NOT EXISTS brokkr_queue_entries_dispatch_idx
            ON brokkr_queue_entries (status, priority DESC, id ASC)",
            realms::REALM_INDEX,
            realms::CLAIM_MARK_INDEX,
        ],
    },
    TableSpec {
        name: "brokkr_queue_waits",
        columns: &[
            col!(
                "entry_id",
                BigInt,
                false,
                "REFERENCES brokkr_queue_entries(id)"
            ),
            col!(
                "awaits",
                BigInt,
                false,
                "REFERENCES brokkr_queue_entries(id)"
            ),
            col!("condition", Text, false, ""),
        ],
        checks: &[],
        table_constraints: &["PRIMARY KEY (entry_id, awaits)"],
        indexes: &[],
    },
    TableSpec {
        name: "brokkr_provider_cooldowns",
        columns: &[
            col!("seq", BigSerial, false, "PRIMARY KEY"),
            col!("run_id", Text, false, ""),
            col!("event_seq", BigInt, false, ""),
            col!("site", Text, false, ""),
            col!("provider", Text, false, ""),
            col!("route", Text, false, ""),
            col!("until_at", BigInt, false, ""),
            col!("reason", Text, false, ""),
            col!("retry_after_seconds", BigInt, true, ""),
            col!("rounds", BigInt, false, ""),
            col!("recorded_at", BigInt, false, ""),
            col!("held", BigInt, true, ""),
            col!("max_seconds", BigInt, true, ""),
        ],
        checks: &[
            CheckSpec {
                name: "brokkr_cooldown_event_seq_chk",
                expr: "event_seq >= 1",
            },
            CheckSpec {
                name: "brokkr_cooldown_retry_after_chk",
                expr: "retry_after_seconds IS NULL OR retry_after_seconds > 0",
            },
            CheckSpec {
                name: "brokkr_cooldown_rounds_chk",
                expr: "rounds >= 1",
            },
            CheckSpec {
                name: "brokkr_cooldown_window_chk",
                expr: "until_at > recorded_at",
            },
        ],
        table_constraints: &["UNIQUE (run_id, event_seq, site, rounds)"],
        indexes: &[
            "CREATE INDEX IF NOT EXISTS brokkr_provider_cooldowns_until_idx
            ON brokkr_provider_cooldowns (until_at, seq)",
        ],
    },
    TableSpec {
        name: "brokkr_dispatch_holders",
        columns: &[
            col!("generation", BigSerial, false, "PRIMARY KEY"),
            col!("pid", Integer, false, ""),
            col!("started_at", Text, false, ""),
        ],
        checks: &[],
        table_constraints: &[],
        indexes: &[],
    },
    TableSpec {
        name: "brokkr_queue_refusals",
        columns: &[
            col!("seq", BigSerial, false, "PRIMARY KEY"),
            col!(
                "entry_id",
                BigInt,
                false,
                "REFERENCES brokkr_queue_entries(id)"
            ),
            col!("refusal", Text, false, ""),
            col!("recorded_at", Text, false, ""),
        ],
        checks: &[],
        table_constraints: &[],
        indexes: &[],
    },
    TableSpec {
        name: "brokkr_queue_latches",
        columns: &[
            col!("seq", BigSerial, false, "PRIMARY KEY"),
            col!(
                "entry_id",
                BigInt,
                false,
                "REFERENCES brokkr_queue_entries(id)"
            ),
            col!("finding", Text, false, ""),
            col!("operator", Text, false, ""),
            col!("reason", Text, false, ""),
            col!("recorded_at", Text, false, ""),
            col!("released_by", Text, true, ""),
            col!("released_reason", Text, true, ""),
            col!("released_at", Text, true, ""),
        ],
        checks: &[],
        table_constraints: &[],
        indexes: &[],
    },
    queue_audit_table("brokkr_queue_repins", &QUEUE_REPIN_COLUMNS, &[]),
    fence::FENCE_EPOCHS_TABLE,
    fence::COORDINATION_BINDING_TABLE,
];

const ADDITIVE_COORDINATION_TABLES: &[TableSpec] = &[WORKTREES_TABLE, merges::QUEUE_MERGES_SPEC];

pub(crate) fn init_schema(client: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    match client.in_transaction(|tx| init_schema_tx(tx, kind), |err| err) {
        Ok(()) => Ok(()),
        Err(err) if err.sqlstate() == Some("42501") => {
            fence::verify_writer_schema_fallback(client, kind, err)
        }
        Err(err) => Err(err),
    }
}

pub(crate) fn init_all_schemas_tx(tx: &mut PgClient) -> Result<(), PgError> {
    for kind in SchemaKind::ALL {
        init_schema_tx(tx, kind)?;
    }
    Ok(())
}

pub(crate) fn init_schema_tx(tx: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    let lock_key = SCHEMA_INIT_LOCK_KEY.to_string();
    tx.query(ACQUIRE_SCHEMA_LOCK_SQL, &[Some(lock_key.as_str())])?;
    tx.query(&SCHEMA_META_TABLE.create_table_sql(), &[])?;
    let all_tables = kind.tables().iter().chain(kind.additive_tables());
    for table in all_tables.clone() {
        tx.query(&table.create_table_sql(), &[])?;
    }
    migrate_older_if_present(tx, kind)?;
    for table in all_tables.clone() {
        verify_table_columns(tx, table)?;
        verify_table_checks(tx, table)?;
        verify_no_stale_worktree_branch_index(tx, table)?;
    }
    for table in all_tables {
        for index_sql in table.indexes {
            tx.query(index_sql, &[])?;
        }
    }
    ensure_extra_indexes(tx, &kind.extra_indexes())?;
    drop_legacy_indexes(tx, kind.legacy_indexes())?;
    verify_schema_version(tx, kind.component())
}

/// Verify that `kind`'s PostgreSQL tables, constraints, and schema version
/// already match [`CURRENT_SCHEMA_VERSION`] without executing any DDL,
/// advisory lock, table lock, or write statement.
fn verify_schema_read_only_tx(tx: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    verify_table_columns(tx, &SCHEMA_META_TABLE)?;
    for table in kind.tables() {
        verify_table_columns(tx, table)?;
        verify_table_checks(tx, table)?;
    }
    for table in kind.additive_tables() {
        if additive_table_exists(tx, table.name)? {
            verify_additive_table_columns_read_only(tx, table)?;
            verify_table_checks(tx, table)?;
            verify_no_stale_worktree_branch_index(tx, table)?;
        }
    }
    verify_schema_version_read_only(tx, kind.component())
}

pub(crate) fn verify_schema_read_only(
    client: &mut PgClient,
    kind: SchemaKind,
) -> Result<(), PgError> {
    client.in_transaction(|tx| verify_schema_read_only_tx(tx, kind), |err| err)
}

fn additive_table_exists(tx: &mut PgClient, table: &str) -> Result<bool, PgError> {
    if table == QUEUE_MERGES_TABLE {
        queue_merges_table_exists(tx)
    } else {
        table_exists(tx, table)
    }
}

fn verify_additive_table_columns_read_only(
    tx: &mut PgClient,
    table: &TableSpec,
) -> Result<(), PgError> {
    if table.name == QUEUE_MERGES_TABLE {
        verify_queue_merges_columns(tx, table)
    } else {
        verify_table_columns(tx, table)
    }
}

pub(crate) fn table_exists(tx: &mut PgClient, table: &str) -> Result<bool, PgError> {
    let res = tx.query(SELECT_TABLE_COLUMNS_SQL, &[Some(table)])?;
    Ok(!res.rows.is_empty())
}

pub(super) enum ObservedColumn<'a> {
    Readable {
        data_type: &'a str,
        is_nullable: &'a str,
    },
    Unreadable,
}

fn verify_table_columns(tx: &mut PgClient, table: &TableSpec) -> Result<(), PgError> {
    let res = tx.query(SELECT_TABLE_COLUMNS_SQL, &[Some(table.name)])?;
    let mut observed = BTreeMap::new();
    for row in &res.rows {
        observed.insert(
            row.get_str(0)?,
            ObservedColumn::Readable {
                data_type: row.get_str(1)?,
                is_nullable: row.get_str(2)?,
            },
        );
    }
    check_table_columns(table, &observed)
}

pub(super) fn check_table_columns(
    table: &TableSpec,
    observed: &BTreeMap<&str, ObservedColumn<'_>>,
) -> Result<(), PgError> {
    for col in table.columns {
        let Some(entry) = observed.get(col.name) else {
            return Err(PgError::IncompatibleSchema(format!(
                "table '{}' missing required column '{}'",
                table.name, col.name
            )));
        };
        let ObservedColumn::Readable {
            data_type: actual_type,
            is_nullable: actual_nullable,
        } = entry
        else {
            return Err(PgError::insufficient_privilege(table.name));
        };
        let want_type = col.col_type.information_schema_type();
        let want_nullable = col.is_nullable_word();
        if *actual_type != want_type || *actual_nullable != want_nullable {
            return Err(PgError::IncompatibleSchema(format!(
                "table '{}' column '{}' has ({actual_type}, nullable={actual_nullable}), expected ({want_type}, nullable={want_nullable})",
                table.name, col.name
            )));
        }
    }
    Ok(())
}

fn verify_table_checks(tx: &mut PgClient, table: &TableSpec) -> Result<(), PgError> {
    if table.checks.is_empty() {
        return Ok(());
    }
    let res = tx.query(SELECT_TABLE_CHECKS_SQL, &[Some(table.name)])?;
    let mut present = BTreeMap::new();
    for row in &res.rows {
        present.insert(row.get_str(0)?, row.get_str(1)?);
    }
    for chk in table.checks {
        let Some(&actual_def) = present.get(chk.name) else {
            return Err(PgError::IncompatibleSchema(format!(
                "table '{}' missing required CHECK constraint '{}'",
                table.name, chk.name
            )));
        };
        let actual_norm = normalize_check_def(actual_def);
        let expected_norm = normalize_check_expr(chk.expr);
        if actual_norm.as_deref() != Some(expected_norm.as_str()) {
            return Err(PgError::IncompatibleSchema(format!(
                "table '{}' CHECK constraint '{}' has definition '{actual_def}', expected 'CHECK ({})'",
                table.name, chk.name, chk.expr
            )));
        }
    }
    Ok(())
}

fn normalize_check_def(def: &str) -> Option<String> {
    let trimmed = def.trim();
    let rest = trimmed
        .get(..5)
        .filter(|prefix| prefix.eq_ignore_ascii_case("check"))
        .map(|_| &trimmed[5..])?;
    Some(normalize_check_expr(rest))
}

fn normalize_check_expr(expr: &str) -> String {
    expr.replace(['(', ')'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn ensure_extra_indexes(
    tx: &mut PgClient,
    extra_indexes: &[ExtraIndexSpec],
) -> Result<(), PgError> {
    if extra_indexes.is_empty() {
        return Ok(());
    }
    let schema = current_schema(tx)?;
    let quoted_schema = quote_pg_ident(&schema);
    for spec in extra_indexes {
        let params = [Some(schema.as_str()), Some(EVENT_TABLE), Some(spec.name)];
        if let Some(row) = tx.query(SELECT_INDEX_DEF_SQL, &params)?.rows.first() {
            let def = row.get_str(0)?.to_ascii_lowercase();
            if fence::extra_index_def_valid(spec, &def) {
                continue;
            }
            let drop_sql = format!(
                "DROP INDEX IF EXISTS {quoted_schema}.{}",
                quote_pg_ident(spec.name)
            );
            tx.query(&drop_sql, &[])?;
        }
        tx.query(&spec.create_sql, &[])?;
    }
    Ok(())
}

fn drop_legacy_indexes(
    tx: &mut PgClient,
    legacy_indexes: &[LegacyIndexSpec],
) -> Result<(), PgError> {
    if legacy_indexes.is_empty() {
        return Ok(());
    }
    let schema = current_schema(tx)?;
    let quoted_schema = quote_pg_ident(&schema);
    for legacy in legacy_indexes {
        let lock_sql = format!(
            "LOCK TABLE {quoted_schema}.{} IN ACCESS EXCLUSIVE MODE",
            quote_pg_ident(legacy.table)
        );
        tx.query(&lock_sql, &[])?;
        let params = [
            Some(schema.as_str()),
            Some(legacy.table),
            Some(legacy.index),
        ];
        let found = tx.query(SELECT_LEGACY_INDEX_SQL, &params)?;
        if !found.rows.is_empty() {
            let sql = format!(
                "DROP INDEX IF EXISTS {quoted_schema}.{}",
                quote_pg_ident(legacy.index)
            );
            tx.query(&sql, &[])?;
        }
    }
    Ok(())
}

pub(crate) fn current_schema(tx: &mut PgClient) -> Result<String, PgError> {
    let res = tx.query(SELECT_CURRENT_SCHEMA_SQL, &[])?;
    let schema = res
        .rows
        .first()
        .map(|row| row.get_opt_str(0))
        .transpose()?
        .flatten()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            PgError::IncompatibleSchema("no current PostgreSQL schema selected".into())
        })?;
    Ok(schema.to_string())
}

fn quote_pg_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

fn bump_schema_version(
    tx: &mut PgClient,
    component: &str,
    from: i64,
    to: i64,
) -> Result<(), PgError> {
    let target = to.to_string();
    let prev = from.to_string();
    let params = [Some(component), Some(target.as_str()), Some(prev.as_str())];
    tx.query(BUMP_SCHEMA_META_SQL, &params)?;
    Ok(())
}

/// Bring a version 3, 4 or 5 component to [`CURRENT_SCHEMA_VERSION`], each
/// step additive and idempotent; any other version is left for the version
/// check to refuse.
fn migrate_older_if_present(tx: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    let component = kind.component();
    let res = tx.query(SELECT_SCHEMA_META_SQL, &[Some(component)])?;
    let Some(mut found) = res.rows.first().map(|row| row.get_i64(0)).transpose()? else {
        return Ok(());
    };
    if found == PREVIOUS_SCHEMA_VERSION {
        for sql in kind.v3_to_v4_alters() {
            tx.query(sql, &[])?;
        }
        bump_schema_version(tx, component, PREVIOUS_SCHEMA_VERSION, V4_SCHEMA_VERSION)?;
        found = V4_SCHEMA_VERSION;
    }
    if found == V4_SCHEMA_VERSION {
        realms::v4_to_v5(tx, kind)?;
        bump_schema_version(tx, component, V4_SCHEMA_VERSION, V5_SCHEMA_VERSION)?;
        found = V5_SCHEMA_VERSION;
    }
    if found == V5_SCHEMA_VERSION {
        for sql in fence::v5_to_v6_alters(kind) {
            tx.query(sql, &[])?;
        }
        bump_schema_version(tx, component, V5_SCHEMA_VERSION, CURRENT_SCHEMA_VERSION)?;
    }
    Ok(())
}

fn verify_schema_version(tx: &mut PgClient, component: &str) -> Result<(), PgError> {
    let version = CURRENT_SCHEMA_VERSION.to_string();
    let params = [Some(component), Some(version.as_str())];
    tx.query(UPSERT_SCHEMA_META_SQL, &params)?;
    verify_schema_version_read_only(tx, component)
}

fn verify_schema_version_read_only(tx: &mut PgClient, component: &str) -> Result<(), PgError> {
    let res = tx.query(SELECT_SCHEMA_META_SQL, &[Some(component)])?;
    let found = res.rows.first().map(|row| row.get_i64(0)).transpose()?;
    if found != Some(CURRENT_SCHEMA_VERSION) {
        return Err(PgError::IncompatibleSchema(format!(
            "component '{component}' schema version {found:?} does not match expected {CURRENT_SCHEMA_VERSION}"
        )));
    }
    Ok(())
}
