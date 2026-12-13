//! PostgreSQL DDL, schema compatibility verification, JSONB NUL filtering,
//! and lossless PostgreSQL `TEXT` NUL escaping.

mod encoding;
mod realms;
pub(crate) use encoding::{decode_pg_text, encode_pg_text, jsonb_param};
#[cfg(test)]
pub(crate) use realms::UNFILLED_SQL;

use std::collections::BTreeMap;

use brokkr_core::envelope::EventType;
use brokkr_core::fold::TERMINAL_EVENTS;
use brokkr_store::ports::SEAT_CANDIDATE_KINDS;

use crate::wire::PgClient;
use crate::PgError;

/// Version 5 adds each queue entry's realm and claim mark (decision 0152).
pub(crate) const CURRENT_SCHEMA_VERSION: i64 = 5;
/// v0.17.0's schema, before version 4's additive columns.
const SCHEMA_VERSION_V3: i64 = 3;
/// The schema before decision 0152's per-realm queues.
const SCHEMA_VERSION_V4: i64 = 4;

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

struct ExtraIndexSpec {
    name: &'static str,
    create_sql: String,
    required_tokens: Vec<String>,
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

fn event_log_extra_indexes() -> Vec<ExtraIndexSpec> {
    let seq = "(run_id, seq)";
    vec![
        event_candidate_index("brokkr_events_terminal_idx", terminal_event_names()),
        event_candidate_index(
            "brokkr_events_seat_candidates_idx",
            event_names(SEAT_CANDIDATE_KINDS),
        ),
        event_log_index(
            "brokkr_events_started_idx",
            seq,
            FIRST_STARTED_PREDICATE,
            ["envelope is null", "'run/started'", "event_type"],
        ),
        event_log_index(
            "brokkr_events_checkpoint_attempt_idx",
            &format!("(run_id, ({CHECKPOINT_ATTEMPT_KEY_EXPR}), seq)"),
            CHECKPOINT_PREDICATE,
            [
                "md5(",
                "'effect/checkpointed'",
                "'attempt_id'",
                "envelope is not null",
                "event_type",
            ],
        ),
        event_log_index(
            "brokkr_events_nul_envelope_idx",
            seq,
            "envelope IS NULL",
            ["envelope is null"],
        ),
    ]
}

/// Candidate `run/started` predicate over `brokkr_events` (including
/// `envelope IS NULL` for `\u0000`-bearing rows and both `envelope->>'type'`
/// and `event_type`), shared by `brokkr_events_started_idx` and
/// `event_log::load_first_started` (decision 0071 ruling 5). Callers always
/// parse canonical `envelope_json` to decide event type and payload.
pub(crate) const FIRST_STARTED_PREDICATE: &str =
    "envelope IS NULL OR (envelope->>'type') = 'run/started' OR event_type = 'run/started'";

/// Candidate non-NUL `effect/checkpointed` predicate over `brokkr_events`,
/// shared by `brokkr_events_checkpoint_attempt_idx` and
/// `event_log::load_marked_members` (decision 0071 ruling 5). NUL-bearing rows
/// (`envelope IS NULL`) are indexed separately by
/// `brokkr_events_nul_envelope_idx`, and callers always parse canonical
/// `envelope_json` before recording any checkpoint mark.
pub(crate) const CHECKPOINT_PREDICATE: &str =
    "envelope IS NOT NULL AND ((envelope->>'type') = 'effect/checkpointed' OR event_type = 'effect/checkpointed')";

/// Fixed-width (32-byte MD5) checkpoint `attempt_id` expression over JSONB
/// `brokkr_events.envelope`: avoids PostgreSQL's 2704-byte B-tree tuple
/// ceiling for 16 KiB+ `attempt_id` values without calling `json ->>` on
/// `\u0000`-bearing `envelope_json` (which raises SQLSTATE `22P05`). Shared by
/// `brokkr_events_checkpoint_attempt_idx` and `event_log::load_marked_members`
/// (decision 0071 ruling 5).
pub(crate) const CHECKPOINT_ATTEMPT_KEY_EXPR: &str = "md5(COALESCE(
    CASE WHEN jsonb_typeof(envelope->'payload'->'attempt_id') = 'string'
         THEN envelope->'payload'->>'attempt_id'
    END,
    ''
))";

/// Candidate terminal-event predicate over `brokkr_events` (including
/// `envelope IS NULL` for `\u0000`-bearing rows so PostgreSQL never runs
/// `json ->>` on `\u0000` payloads). Shared by `brokkr_events_terminal_idx`
/// and `event_log::load_terminal_status` (decision 0071 ruling 5). Callers
/// always parse canonical `envelope_json` to confirm terminal status.
pub(crate) fn terminal_predicate() -> String {
    event_candidate_predicate(&terminal_event_names())
}

/// Seat-record candidates, including NUL-bearing rows and either stored
/// representation of the event type. Validation reads the canonical envelope.
pub(crate) fn seat_candidate_predicate() -> String {
    event_candidate_predicate(&event_names(SEAT_CANDIDATE_KINDS))
}

fn terminal_event_names() -> Vec<String> {
    event_names(TERMINAL_EVENTS.map(|(event, _)| event))
}

fn event_names<const N: usize>(events: [EventType; N]) -> Vec<String> {
    events.map(|event| format!("'{}'", event.as_str())).into()
}

fn event_candidate_predicate(names: &[String]) -> String {
    let list = names.join(", ");
    format!("envelope IS NULL OR (envelope->>'type') IN ({list}) OR event_type IN ({list})")
}

fn event_candidate_index(name: &'static str, mut names: Vec<String>) -> ExtraIndexSpec {
    let predicate = event_candidate_predicate(&names);
    names.extend(["envelope is null".into(), "event_type".into()]);
    event_log_index(name, "(run_id, seq)", &predicate, names)
}

fn event_log_index(
    name: &'static str,
    keys: &str,
    predicate: &str,
    tokens: impl IntoIterator<Item = impl Into<String>>,
) -> ExtraIndexSpec {
    ExtraIndexSpec {
        name,
        create_sql: format!(
            "CREATE INDEX IF NOT EXISTS {name} ON {EVENT_TABLE} {keys} WHERE {predicate}"
        ),
        required_tokens: tokens.into_iter().map(Into::into).collect(),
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

const EVENT_TABLE: &str = "brokkr_events";

mod worktrees;
use worktrees::{verify_no_stale_worktree_branch_index, ADDITIVE_COORDINATION_TABLES};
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
    TableSpec {
        name: "brokkr_queue_repins",
        columns: &[
            col!("seq", BigSerial, false, "PRIMARY KEY"),
            col!(
                "entry_id",
                BigInt,
                false,
                "REFERENCES brokkr_queue_entries(id)"
            ),
            col!("payload", Text, false, ""),
            col!("operator", Text, false, ""),
            col!("reason", Text, false, ""),
            col!("recorded_at", Text, false, ""),
        ],
        checks: &[],
        table_constraints: &[],
        indexes: &[],
    },
];

pub(crate) fn init_schema(client: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    client.in_transaction(|tx| init_schema_tx(tx, kind), |err| err)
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
pub(crate) fn verify_schema_read_only(
    client: &mut PgClient,
    kind: SchemaKind,
) -> Result<(), PgError> {
    client.in_transaction(
        |tx| {
            verify_table_columns(tx, &SCHEMA_META_TABLE)?;
            for table in kind.tables() {
                verify_table_columns(tx, table)?;
                verify_table_checks(tx, table)?;
            }
            for table in kind.additive_tables() {
                if table_exists(tx, table.name)? {
                    verify_table_columns(tx, table)?;
                    verify_table_checks(tx, table)?;
                    verify_no_stale_worktree_branch_index(tx, table)?;
                }
            }
            verify_schema_version_read_only(tx, kind.component())
        },
        |err| err,
    )
}

pub(crate) fn table_exists(tx: &mut PgClient, table: &str) -> Result<bool, PgError> {
    let res = tx.query(SELECT_TABLE_COLUMNS_SQL, &[Some(table)])?;
    Ok(!res.rows.is_empty())
}

fn verify_table_columns(tx: &mut PgClient, table: &TableSpec) -> Result<(), PgError> {
    let res = tx.query(SELECT_TABLE_COLUMNS_SQL, &[Some(table.name)])?;
    let mut present = BTreeMap::new();
    for row in &res.rows {
        present.insert(row.get_str(0)?, (row.get_str(1)?, row.get_str(2)?));
    }
    for col in table.columns {
        let Some(&(actual_type, actual_nullable)) = present.get(col.name) else {
            return Err(PgError::IncompatibleSchema(format!(
                "table '{}' missing required column '{}'",
                table.name, col.name
            )));
        };
        let want_type = col.col_type.information_schema_type();
        let want_nullable = col.is_nullable_word();
        if actual_type != want_type || actual_nullable != want_nullable {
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
            let valid = spec
                .required_tokens
                .iter()
                .all(|tok| def.contains(tok.as_str()))
                && !def.contains("envelope_json")
                && index_key_order_holds(spec.name, &def);
            if valid {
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

/// Bring a version 3 or 4 component to [`CURRENT_SCHEMA_VERSION`], each
/// step additive and idempotent; any other version is left for the version
/// check to refuse.
fn migrate_older_if_present(tx: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    let component = kind.component();
    let res = tx.query(SELECT_SCHEMA_META_SQL, &[Some(component)])?;
    let Some(found) = res.rows.first().map(|row| row.get_i64(0)).transpose()? else {
        return Ok(());
    };
    if found != SCHEMA_VERSION_V3 && found != SCHEMA_VERSION_V4 {
        return Ok(());
    }
    if found == SCHEMA_VERSION_V3 {
        for sql in kind.v3_to_v4_alters() {
            tx.query(sql, &[])?;
        }
    }
    realms::v4_to_v5(tx, kind)?;
    let target = CURRENT_SCHEMA_VERSION.to_string();
    let prev = found.to_string();
    let params = [Some(component), Some(target.as_str()), Some(prev.as_str())];
    tx.query(BUMP_SCHEMA_META_SQL, &params)?;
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
