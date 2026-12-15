//! SQLite-judged schema and constraint verification for `provider_cooldowns`,
//! `provider_lifts`, and `provider_lift_probes` (decision 0106 slice 0106c1,
//! #1035; operator ruling of 2026-11-28).
//!
//! Before any reader relies on rows from these tables, it confirms that
//! `sqlite_schema` holds the exact canonical objects (table, indexes including
//! SQLite autoindexes, and triggers) with their canonical SQL text for the
//! queue's stored version. Canonical objects and pre-built SQL queries are
//! materialized once per process inside [`CANONICAL`] from an in-memory
//! connection running the store's own migrations, costing no migration and no
//! SQL formatting per read.
//!
//! Constraint enforcement is chosen per table:
//! - `provider_lifts` and `provider_lift_probes` are small and every row
//!   affects clearing or grant consumption, so SQLite's whole-table
//!   `PRAGMA quick_check(<table>)` (CHECK, NOT NULL, affinity, B-tree) and
//!   `PRAGMA foreign_key_check(<table>)` run directly; when `quick_check`
//!   refuses, one `LIMIT 1` lookup pinpoints the offending row's `seq`.
//! - `provider_cooldowns` holds all historical expired rows (100,000+ rows in
//!   long-lived journals), so its NOT NULL, DDL CHECK expressions, and foreign
//!   key lookups (`runs`, `events`) are evaluated by SQLite inside the
//!   candidate `SELECT` on the rows the read relies on, in the same statement
//!   and snapshot.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Row};
use time::OffsetDateTime;

mod backend;
mod checks;
use backend::{lift_duty, BackendKind, LiftDuty};
pub(in crate::queue) use backend::{Backend, BoundBackend};
use checks::{
    COOLDOWN_CHECKS_V4, COOLDOWN_CHECKS_V7, COOLDOWN_NOT_NULLS, LIFT_CHECKS, LIFT_NOT_NULLS,
    PROBE_CHECKS, PROBE_NOT_NULLS,
};

use super::cooldown::{Cooldown, ROWS};
use super::lift::{
    apply_cutoffs, decode_probe_cutoffs, LIFT_PROBE_TABLE, LIFT_TABLE, MIGRATION_QUEUE_V8,
};
use super::refusal::{
    ForeignKeyParent, NotNullColumn, QueueRefusal, QueueSchemaDrift, SchemaCheck, SchemaDriftKind,
    SchemaObjectKind, TableConstraint, TableConstraintViolation,
};
use super::storage::{add_cool_down_kinds, Stored, COOLDOWN_TABLE, MIGRATION_QUEUE_V4};
use crate::schema::MIGRATION_V1;
use crate::StoreError;

/// One row of `sqlite_schema` belonging to a judged table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SchemaObject {
    pub(super) kind: SchemaObjectKind,
    pub(super) name: String,
    pub(super) sql: Option<String>,
}

struct CanonicalSchemas {
    cooldowns_v4: Vec<SchemaObject>,
    cooldowns_v7: Vec<SchemaObject>,
    lifts_v8: Vec<SchemaObject>,
    probes_v8: Vec<SchemaObject>,
    cooldown_v4_sql: String,
    cooldown_v4_constraints: Vec<TableConstraint>,
    cooldown_v7_sql: String,
    cooldown_v7_constraints: Vec<TableConstraint>,
    cooldown_coord_v4_sql: String,
    cooldown_coord_v4_constraints: Vec<TableConstraint>,
    cooldown_coord_v7_sql: String,
    cooldown_coord_v7_constraints: Vec<TableConstraint>,
    cooldown_max_seq_v7_sql: String,
    cooldown_coord_max_seq_v7_sql: String,
    probes_v8_sql: String,
    probes_coord_v8_sql: String,
    pinpoint_lifts_sql: String,
    lifts_constraints: Vec<TableConstraint>,
    pinpoint_probes_sql: String,
    probes_constraints: Vec<TableConstraint>,
}

static CANONICAL: OnceLock<CanonicalSchemas> = OnceLock::new();

fn canonical() -> &'static CanonicalSchemas {
    CANONICAL.get_or_init(build_canonical)
}

fn build_canonical() -> CanonicalSchemas {
    let conn = Connection::open_in_memory().expect("in-memory sqlite opens for canonical schema");
    conn.execute_batch(MIGRATION_V1)
        .expect("v1 migration applies in memory");
    conn.execute_batch(MIGRATION_QUEUE_V4)
        .expect("queue v4 migration applies in memory");
    let cooldowns_v4 =
        read_table_objects(&conn, COOLDOWN_TABLE).expect("canonical v4 schema reads from memory");
    add_cool_down_kinds(&conn).expect("queue v7 cool-down columns apply in memory");
    let cooldowns_v7 =
        read_table_objects(&conn, COOLDOWN_TABLE).expect("canonical v7 schema reads from memory");
    conn.execute_batch(MIGRATION_QUEUE_V8)
        .expect("queue v8 migration applies in memory");
    let lifts_v8 =
        read_table_objects(&conn, LIFT_TABLE).expect("canonical v8 lift schema reads from memory");
    let probes_v8 = read_table_objects(&conn, LIFT_PROBE_TABLE)
        .expect("canonical v8 probe schema reads from memory");
    let (v4_case, cooldown_v4_constraints) = build_cooldown_case(Stored::V4, BackendKind::Journal);
    let (v7_case, cooldown_v7_constraints) = build_cooldown_case(Stored::V7, BackendKind::Journal);
    let (coord_v4_case, cooldown_coord_v4_constraints) =
        build_cooldown_case(Stored::V4, BackendKind::Coordination);
    let (coord_v7_case, cooldown_coord_v7_constraints) =
        build_cooldown_case(Stored::V7, BackendKind::Coordination);
    let (pinpoint_lifts_sql, lifts_constraints) =
        build_pinpoint_sql(LIFT_TABLE, LIFT_NOT_NULLS, LIFT_CHECKS);
    let (pinpoint_probes_sql, probes_constraints) =
        build_pinpoint_sql(LIFT_PROBE_TABLE, PROBE_NOT_NULLS, PROBE_CHECKS);
    CanonicalSchemas {
        cooldowns_v4,
        cooldowns_v7,
        lifts_v8,
        probes_v8,
        cooldown_v4_sql: build_cooldown_candidates_sql(&v4_case),
        cooldown_v4_constraints,
        cooldown_v7_sql: build_cooldown_candidates_sql(&v7_case),
        cooldown_v7_constraints,
        cooldown_coord_v4_sql: build_cooldown_candidates_sql(&coord_v4_case),
        cooldown_coord_v4_constraints,
        cooldown_coord_v7_sql: build_cooldown_candidates_sql(&coord_v7_case),
        cooldown_coord_v7_constraints,
        cooldown_max_seq_v7_sql: build_cooldown_max_seq_sql(&v7_case),
        cooldown_coord_max_seq_v7_sql: build_cooldown_max_seq_sql(&coord_v7_case),
        probes_v8_sql: build_probes_sql(&v7_case),
        probes_coord_v8_sql: build_probes_sql(&coord_v7_case),
        pinpoint_lifts_sql,
        lifts_constraints,
        pinpoint_probes_sql,
        probes_constraints,
    }
}

fn build_cooldown_case(stored: Stored, kind: BackendKind) -> (String, Vec<TableConstraint>) {
    let mut clauses = Vec::new();
    let mut constraints = Vec::new();
    for &col in COOLDOWN_NOT_NULLS {
        let idx = constraints.len();
        constraints.push(TableConstraint::NotNull(col));
        clauses.push(format!("WHEN {col} IS NULL THEN {idx}"));
    }
    for &(check, expr) in COOLDOWN_CHECKS_V4 {
        let idx = constraints.len();
        constraints.push(TableConstraint::Check(check));
        clauses.push(format!("WHEN NOT ({expr}) THEN {idx}"));
    }
    if holds_v7(stored) {
        for &(check, expr) in COOLDOWN_CHECKS_V7 {
            let idx = constraints.len();
            constraints.push(TableConstraint::Check(check));
            clauses.push(format!("WHEN NOT ({expr}) THEN {idx}"));
        }
    }
    match kind {
        BackendKind::Journal => {
            let runs_idx = constraints.len();
            constraints.push(TableConstraint::ForeignKey(ForeignKeyParent::Runs));
            clauses.push(format!(
                "WHEN NOT EXISTS (SELECT 1 FROM runs AS _r WHERE _r.run_id = provider_cooldowns.run_id) \
                 THEN {runs_idx}"
            ));
            let events_idx = constraints.len();
            constraints.push(TableConstraint::ForeignKey(ForeignKeyParent::Events));
            clauses.push(format!(
                "WHEN NOT EXISTS (SELECT 1 FROM events AS _e \
                 WHERE _e.run_id = provider_cooldowns.run_id AND _e.seq = provider_cooldowns.event_seq) \
                 THEN {events_idx}"
            ));
        }
        BackendKind::Coordination => {}
    }
    (
        format!("CASE {} ELSE NULL END", clauses.join(" ")),
        constraints,
    )
}

fn build_cooldown_candidates_sql(case_expr: &str) -> String {
    format!(
        "SELECT {ROWS}, {case_expr} \
         FROM provider_cooldowns \
         WHERE typeof(until_at) <> 'integer' OR until_at > ?1 \
         ORDER BY seq"
    )
}

fn build_cooldown_max_seq_sql(case_expr: &str) -> String {
    format!(
        "SELECT {ROWS}, {case_expr} \
         FROM provider_cooldowns \
         ORDER BY seq DESC \
         LIMIT 1"
    )
}

fn build_probes_sql(case_expr: &str) -> String {
    let bound_cols = ROWS
        .split(',')
        .map(|col| format!("b.{}", col.trim()))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "WITH bound AS MATERIALIZED (\
             SELECT {ROWS}, {case_expr} AS violation \
             FROM provider_cooldowns \
             ORDER BY seq DESC \
             LIMIT 1\
         ) \
         SELECT p.seq, p.kind, p.probe, p.lift, p.run_id, p.effect_id, p.site, p.rounds, \
                p.provider, p.route, p.cleared_through_seq, p.started_at, p.start_seq, \
                p.answered_at, {bound_cols}, b.violation \
         FROM provider_lift_probes AS p \
         LEFT JOIN bound AS b ON 1 = 1 \
         ORDER BY p.seq"
    )
}

fn build_pinpoint_sql(
    table: &'static str,
    not_nulls: &[NotNullColumn],
    checks: &[(SchemaCheck, &str)],
) -> (String, Vec<TableConstraint>) {
    let mut preds = Vec::with_capacity(not_nulls.len() + checks.len());
    let mut clauses = Vec::with_capacity(not_nulls.len() + checks.len());
    let mut constraints = Vec::with_capacity(not_nulls.len() + checks.len());
    for &col in not_nulls {
        let idx = constraints.len();
        constraints.push(TableConstraint::NotNull(col));
        preds.push(format!("{col} IS NULL"));
        clauses.push(format!("WHEN {col} IS NULL THEN {idx}"));
    }
    for &(check, expr) in checks {
        let idx = constraints.len();
        constraints.push(TableConstraint::Check(check));
        preds.push(format!("NOT ({expr})"));
        clauses.push(format!("WHEN NOT ({expr}) THEN {idx}"));
    }
    let sql = format!(
        "SELECT seq, CASE {} ELSE NULL END FROM {table} WHERE {} ORDER BY seq LIMIT 1",
        clauses.join(" "),
        preds.join(" OR ")
    );
    (sql, constraints)
}

/// Whether `stored` holds version 7's `provider_cooldowns` (`max_seconds`,
/// `held`) columns and `probe_holds` table.
pub(super) fn holds_v7(stored: Stored) -> bool {
    match stored {
        Stored::V7 | Stored::V8 | Stored::V9 => true,
        Stored::V1 | Stored::V2 | Stored::V3 | Stored::V4 | Stored::V5 | Stored::V6 => false,
    }
}

/// The candidate cool-down `SELECT` and constraint table for `(stored, backend)`,
/// evaluating `provider_cooldowns`'s NOT NULL, DDL CHECK, and — on the monolith
/// journal backend only — foreign key constraints on every returned row in the
/// same statement and snapshot.
fn cooldown_candidates_plan(
    stored: Stored,
    kind: BackendKind,
) -> (&'static str, &'static [TableConstraint]) {
    let schemas = canonical();
    match (kind, holds_v7(stored)) {
        (BackendKind::Journal, true) => {
            (&schemas.cooldown_v7_sql, &schemas.cooldown_v7_constraints)
        }
        (BackendKind::Journal, false) => {
            (&schemas.cooldown_v4_sql, &schemas.cooldown_v4_constraints)
        }
        (BackendKind::Coordination, true) => (
            &schemas.cooldown_coord_v7_sql,
            &schemas.cooldown_coord_v7_constraints,
        ),
        (BackendKind::Coordination, false) => (
            &schemas.cooldown_coord_v4_sql,
            &schemas.cooldown_coord_v4_constraints,
        ),
    }
}

#[cfg(test)]
pub(super) fn cooldown_candidates_sql(stored: Stored) -> &'static str {
    cooldown_candidates_plan(stored, BackendKind::Journal).0
}

/// The single `SELECT` that reads `provider_lift_probes` in `seq` order along
/// with the highest-`seq` `provider_cooldowns` row judged by the canonical v7
/// `CASE` in the same statement and snapshot (fix round 0106c1r6, A1).
#[cfg(test)]
pub(crate) fn probes_sql() -> &'static str {
    &canonical().probes_v8_sql
}

pub(crate) fn probes_sql_bound(target: BoundBackend<'_>) -> &'static str {
    match target.kind() {
        BackendKind::Journal => &canonical().probes_v8_sql,
        BackendKind::Coordination => &canonical().probes_coord_v8_sql,
    }
}

/// Read column `idx` as a UTF-8 `String` strictly by SQLite TEXT storage class,
/// using `row.get_ref` and `ValueRef` (never `get_unwrap` or typed `get`).
pub(crate) fn read_text(row: &Row<'_>, idx: usize) -> Option<String> {
    match row.get_ref(idx) {
        Ok(ValueRef::Text(bytes)) => std::str::from_utf8(bytes).ok().map(str::to_owned),
        _ => None,
    }
}

/// Read column `idx` as an optional UTF-8 `String` (`NULL` -> `Some(None)`,
/// valid UTF-8 `TEXT` -> `Some(Some(text))`, any other storage class or invalid
/// UTF-8 -> `None`).
pub(crate) fn read_opt_text(row: &Row<'_>, idx: usize) -> Option<Option<String>> {
    match row.get_ref(idx) {
        Ok(ValueRef::Null) => Some(None),
        Ok(ValueRef::Text(bytes)) => std::str::from_utf8(bytes).ok().map(|s| Some(s.to_owned())),
        _ => None,
    }
}

/// Read column `idx` as an `i64` strictly by SQLite INTEGER storage class.
pub(crate) fn read_i64(row: &Row<'_>, idx: usize) -> Option<i64> {
    match row.get_ref(idx) {
        Ok(ValueRef::Integer(n)) => Some(n),
        _ => None,
    }
}

/// Read column `idx` as an optional `i64` strictly by SQLite NULL/INTEGER
/// storage class.
pub(crate) fn read_opt_i64(row: &Row<'_>, idx: usize) -> Option<Option<i64>> {
    match row.get_ref(idx) {
        Ok(ValueRef::Null) => Some(None),
        Ok(ValueRef::Integer(n)) => Some(Some(n)),
        _ => None,
    }
}

/// Parse a `sqlite_schema.type` value into [`SchemaObjectKind`], returning
/// `None` for any unknown or non-TEXT value.
fn parse_schema_object_kind(kind: &str) -> Option<SchemaObjectKind> {
    match kind {
        "table" => Some(SchemaObjectKind::Table),
        "index" => Some(SchemaObjectKind::Index),
        "trigger" => Some(SchemaObjectKind::Trigger),
        _ => None,
    }
}

/// Decode one `(type, name, sql)` triple from a `sqlite_schema` row already
/// filtered by `WHERE type IN ('table', 'index', 'trigger')`.
///
/// An error return for an unknown `type` here is unreachable under that SQL
/// predicate; the invariant is held by
/// `queue::judged::tests::schema_object_kind_parses_exhaustively_and_sql_filter_excludes_views`.
fn decode_schema_object(row: &Row<'_>, base: usize) -> SchemaObject {
    let kind = read_text(row, base)
        .as_deref()
        .and_then(parse_schema_object_kind)
        .expect("SQLite filtered sqlite_schema.type IN ('table', 'index', 'trigger')");
    SchemaObject {
        kind,
        name: read_text(row, base + 1).unwrap_or_default(),
        sql: read_opt_text(row, base + 2).flatten(),
    }
}

/// One table's own objects in `sqlite_schema`: the table, then its indexes,
/// then its triggers, each by name. Views never match.
const TABLE_OBJECTS: &str = "SELECT type, name, sql
         FROM sqlite_schema
         WHERE type IN ('table', 'index', 'trigger') AND lower(tbl_name) = ?1
         ORDER BY CASE type WHEN 'table' THEN 0 WHEN 'index' THEN 1 ELSE 2 END, name";

fn read_table_objects(conn: &Connection, table: &str) -> Result<Vec<SchemaObject>, StoreError> {
    let mut stmt = conn.prepare(TABLE_OBJECTS)?;
    let rows = stmt.query_map([table], |row| Ok(decode_schema_object(row, 0)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn read_all_judged_objects(
    target: BoundBackend<'_>,
    stored: Stored,
) -> Result<BTreeMap<String, Vec<SchemaObject>>, StoreError> {
    let sql = match lift_duty(target.kind(), stored) {
        LiftDuty::JudgeAndClear => {
            "SELECT lower(tbl_name), type, name, sql
             FROM sqlite_schema
             WHERE type IN ('table', 'index', 'trigger')
               AND lower(tbl_name) IN ('provider_cooldowns', 'provider_lifts', 'provider_lift_probes')
             ORDER BY CASE type WHEN 'table' THEN 0 WHEN 'index' THEN 1 ELSE 2 END, name"
        }
        LiftDuty::Skip => {
            "SELECT lower(tbl_name), type, name, sql
             FROM sqlite_schema
             WHERE type IN ('table', 'index', 'trigger')
               AND lower(tbl_name) = 'provider_cooldowns'
             ORDER BY CASE type WHEN 'table' THEN 0 WHEN 'index' THEN 1 ELSE 2 END, name"
        }
    };
    let mut stmt = target.conn().prepare(sql)?;
    let rows = stmt.query_map([], |row| {
        Ok((
            read_text(row, 0).unwrap_or_default(),
            decode_schema_object(row, 1),
        ))
    })?;
    let mut by_table: BTreeMap<String, Vec<SchemaObject>> = BTreeMap::new();
    for entry in rows {
        let (tbl, obj) = entry?;
        by_table.entry(tbl).or_default().push(obj);
    }
    Ok(by_table)
}

fn compare_table_schema(
    table: &'static str,
    actual: &[SchemaObject],
    expected: &[SchemaObject],
) -> Result<(), StoreError> {
    for want in expected {
        let found = actual
            .iter()
            .find(|obj| obj.kind == want.kind && obj.name == want.name);
        match found {
            None => {
                return Err(QueueRefusal::TableSchema(Box::new(QueueSchemaDrift {
                    table,
                    kind: want.kind,
                    object: want.name.clone(),
                    drift: SchemaDriftKind::Missing,
                }))
                .into());
            }
            Some(obj) if obj.sql != want.sql => {
                return Err(QueueRefusal::TableSchema(Box::new(QueueSchemaDrift {
                    table,
                    kind: want.kind,
                    object: want.name.clone(),
                    drift: SchemaDriftKind::Changed,
                }))
                .into());
            }
            Some(_) => {}
        }
    }
    for obj in actual {
        if !expected
            .iter()
            .any(|want| want.kind == obj.kind && want.name == obj.name)
        {
            return Err(QueueRefusal::TableSchema(Box::new(QueueSchemaDrift {
                table,
                kind: obj.kind,
                object: obj.name.clone(),
                drift: SchemaDriftKind::Extra,
            }))
            .into());
        }
    }
    Ok(())
}

/// Confirm that `sqlite_schema` holds the exact canonical objects (table,
/// indexes, and triggers, with canonical SQL text) for every judged table
/// owned by `(stored, backend)`.
pub(super) fn judge_schema_bound(
    target: BoundBackend<'_>,
    stored: Stored,
) -> Result<(), StoreError> {
    let schemas = canonical();
    let actual = read_all_judged_objects(target, stored)?;
    let expected_cooldowns = if holds_v7(stored) {
        &schemas.cooldowns_v7
    } else {
        &schemas.cooldowns_v4
    };
    let empty: &[SchemaObject] = &[];
    compare_table_schema(
        COOLDOWN_TABLE,
        actual.get(COOLDOWN_TABLE).map_or(empty, Vec::as_slice),
        expected_cooldowns,
    )?;
    match lift_duty(target.kind(), stored) {
        LiftDuty::JudgeAndClear => {
            compare_table_schema(
                LIFT_TABLE,
                actual.get(LIFT_TABLE).map_or(empty, Vec::as_slice),
                &schemas.lifts_v8,
            )?;
            compare_table_schema(
                LIFT_PROBE_TABLE,
                actual.get(LIFT_PROBE_TABLE).map_or(empty, Vec::as_slice),
                &schemas.probes_v8,
            )?;
        }
        LiftDuty::Skip => {}
    }
    Ok(())
}

fn quick_check_table(
    conn: &Connection,
    table: &'static str,
    pragma_sql: &str,
    pinpoint_sql: &str,
    constraints: &[TableConstraint],
) -> Result<(), StoreError> {
    let message: String = conn.query_row(pragma_sql, [], |row| {
        Ok(read_text(row, 0).unwrap_or_default())
    })?;
    if message == "ok" {
        return Ok(());
    }
    let hit: Option<(Option<i64>, Option<i64>)> = conn
        .query_row(pinpoint_sql, [], |row| {
            Ok((read_i64(row, 0), read_i64(row, 1)))
        })
        .optional()?;
    let (seq, constraint) = match hit {
        Some((Some(seq), Some(idx))) => (Some(seq), constraints[idx as usize].clone()),
        _ => (
            None,
            TableConstraint::Unmapped {
                table,
                seq: None,
                detail: message,
            },
        ),
    };
    Err(
        QueueRefusal::TableConstraint(Box::new(TableConstraintViolation {
            table,
            constraint,
            seq,
        }))
        .into(),
    )
}

fn parse_foreign_key_parent(parent: &str) -> Option<ForeignKeyParent> {
    match parent {
        "runs" => Some(ForeignKeyParent::Runs),
        "events" => Some(ForeignKeyParent::Events),
        "provider_lifts" => Some(ForeignKeyParent::ProviderLifts),
        "provider_lift_probes" => Some(ForeignKeyParent::ProviderLiftProbes),
        _ => None,
    }
}

fn foreign_key_check_table(
    conn: &Connection,
    table: &'static str,
    pragma_sql: &str,
    skip_runs: bool,
) -> Result<(), StoreError> {
    let mut stmt = conn.prepare(pragma_sql)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let seq = read_i64(row, 1);
        let parent = read_text(row, 2).unwrap_or_default();
        if skip_runs && parent == "runs" {
            continue;
        }
        let constraint = parse_foreign_key_parent(&parent).map_or_else(
            || TableConstraint::Unmapped {
                table,
                seq,
                detail: format!("foreign key to {parent}"),
            },
            TableConstraint::ForeignKey,
        );
        return Err(
            QueueRefusal::TableConstraint(Box::new(TableConstraintViolation {
                table,
                constraint,
                seq,
            }))
            .into(),
        );
    }
    Ok(())
}

/// Judge every row of `provider_lifts` and `provider_lift_probes` through
/// SQLite's own `PRAGMA quick_check(<table>)` and
/// `PRAGMA foreign_key_check(<table>)` in the caller's active snapshot.
pub(super) fn judge_lift_constraints(conn: &Connection, skip_runs: bool) -> Result<(), StoreError> {
    let schemas = canonical();
    quick_check_table(
        conn,
        LIFT_TABLE,
        "PRAGMA quick_check(provider_lifts)",
        &schemas.pinpoint_lifts_sql,
        &schemas.lifts_constraints,
    )?;
    foreign_key_check_table(
        conn,
        LIFT_TABLE,
        "PRAGMA foreign_key_check(provider_lifts)",
        skip_runs,
    )?;
    quick_check_table(
        conn,
        LIFT_PROBE_TABLE,
        "PRAGMA quick_check(provider_lift_probes)",
        &schemas.pinpoint_probes_sql,
        &schemas.probes_constraints,
    )?;
    foreign_key_check_table(
        conn,
        LIFT_PROBE_TABLE,
        "PRAGMA foreign_key_check(provider_lift_probes)",
        skip_runs,
    )?;
    Ok(())
}

/// Read column `idx` as an `OffsetDateTime` strictly by SQLite INTEGER storage
/// class (Unix seconds UTC).
pub(crate) fn read_time(row: &Row<'_>, idx: usize) -> Option<OffsetDateTime> {
    read_i64(row, idx).and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
}

/// Read `N` SQLite TEXT columns strictly by storage class and UTF-8 validity.
pub(crate) fn read_texts<const N: usize>(
    row: &Row<'_>,
    cols: [usize; N],
    err: impl Fn() -> StoreError,
) -> Result<[String; N], StoreError> {
    let mut out = Vec::with_capacity(N);
    for idx in cols {
        out.push(read_text(row, idx).ok_or_else(&err)?);
    }
    Ok(out.try_into().expect("pushed N text columns"))
}

/// Read `N` SQLite INTEGER timestamp columns strictly by storage class and
/// `time` range.
pub(crate) fn read_times<const N: usize>(
    row: &Row<'_>,
    cols: [usize; N],
    err: impl Fn() -> StoreError,
) -> Result<[OffsetDateTime; N], StoreError> {
    let mut out = Vec::with_capacity(N);
    for idx in cols {
        out.push(read_time(row, idx).ok_or_else(&err)?);
    }
    Ok(out.try_into().expect("pushed N time columns"))
}

fn decode_cooldown_at(
    row: &Row<'_>,
    base: usize,
    constraints: &[TableConstraint],
) -> Result<(i64, Cooldown), StoreError> {
    let seq = read_i64(row, base).expect("provider_cooldowns.seq is INTEGER PRIMARY KEY");
    if let Some(idx) = read_opt_i64(row, base + 9).flatten() {
        return Err(
            QueueRefusal::TableConstraint(Box::new(TableConstraintViolation {
                table: COOLDOWN_TABLE,
                constraint: constraints[idx as usize].clone(),
                seq: Some(seq),
            }))
            .into(),
        );
    }
    if seq < 1 {
        return Err(QueueRefusal::CooldownRow { seq }.into());
    }
    let row_err = || StoreError::from(QueueRefusal::CooldownRow { seq });
    let time_err = || StoreError::from(QueueRefusal::CooldownTime { seq });
    let [site, provider, route, reason] =
        read_texts(row, [base + 1, base + 2, base + 3, base + 5], row_err)?;
    let [until_at, recorded_at] = read_times(row, [base + 4, base + 8], time_err)?;
    let retry_after_seconds = read_opt_i64(row, base + 6)
        .expect("SQLite verified retry_after_seconds is NULL or positive integer")
        .map(|seconds| seconds as u64);
    let rounds =
        read_i64(row, base + 7).expect("SQLite verified rounds is a positive integer") as u64;
    Ok((
        seq,
        Cooldown {
            site,
            provider,
            route,
            until_at,
            reason,
            retry_after_seconds,
            rounds,
            recorded_at,
            probe: false,
        },
    ))
}

/// Decode the joined `bound` cool-down row starting at column `base` of
/// [`probes_sql`], returning `0` when `provider_cooldowns` is empty and
/// refusing by name if the highest-`seq` row violates any constraint or fails
/// to decode (fix round 0106c1r6, A1).
pub(crate) fn decode_bound_seq_bound(
    target: BoundBackend<'_>,
    row: &Row<'_>,
    base: usize,
) -> Result<i64, StoreError> {
    if matches!(row.get_ref(base), Ok(ValueRef::Null)) {
        return Ok(0);
    }
    let constraints = match target.kind() {
        BackendKind::Journal => &canonical().cooldown_v7_constraints,
        BackendKind::Coordination => &canonical().cooldown_coord_v7_constraints,
    };
    let (seq, _) = decode_cooldown_at(row, base, constraints)?;
    Ok(seq)
}

/// Read `MAX(seq)` from `provider_cooldowns` (`0` when empty), judging the
/// highest-`seq` row with the canonical v7 `CASE` and decoder in the same
/// statement and snapshot (fix round 0106c1r6, A1).
pub(crate) fn judged_max_cooldown_seq_bound(target: BoundBackend<'_>) -> Result<i64, StoreError> {
    let schemas = canonical();
    let (sql, constraints) = match target.kind() {
        BackendKind::Journal => (
            &schemas.cooldown_max_seq_v7_sql,
            &schemas.cooldown_v7_constraints,
        ),
        BackendKind::Coordination => (
            &schemas.cooldown_coord_max_seq_v7_sql,
            &schemas.cooldown_coord_v7_constraints,
        ),
    };
    let mut statement = target.conn().prepare(sql)?;
    let bound = statement
        .query_row([], |row| Ok(decode_cooldown_at(row, 0, constraints)))
        .optional()?;
    match bound {
        None => Ok(0),
        Some(decoded) => Ok(decoded?.0),
    }
}

/// Read every candidate cool-down row at `now`, judging `provider_cooldowns`'s
/// NOT NULL, DDL CHECK and (on the journal backend) foreign key constraints in
/// the same statement and decoding each row with its `seq`.
pub(super) fn read_cooldown_candidates(
    target: BoundBackend<'_>,
    now: i64,
    stored: Stored,
) -> Result<Vec<(i64, Cooldown)>, StoreError> {
    let (sql, constraints) = cooldown_candidates_plan(stored, target.kind());
    let mut statement = target.conn().prepare(sql)?;
    let rows = statement.query_map([now], |row| Ok(decode_cooldown_at(row, 0, constraints)))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row??);
    }
    Ok(out)
}

/// Apply answered-probe clearing to `candidates` for `(stored, backend)`.
///
/// Only the monolith journal at v8 reads `provider_lifts` and
/// `provider_lift_probes`; an older journal holds no lift tables, and the split
/// coordination store (`queue.db`) never reads the lift tables so nothing
/// clears a cool-down in split mode (decision 0106 addendum, 2026-11-29).
pub(super) fn clear_candidates(
    target: BoundBackend<'_>,
    candidates: Vec<(i64, Cooldown)>,
    stored: Stored,
) -> Result<Vec<Cooldown>, StoreError> {
    match lift_duty(target.kind(), stored) {
        LiftDuty::JudgeAndClear => {
            judge_lift_constraints(target.conn(), false)?;
            let cutoffs = decode_probe_cutoffs(target.conn())?;
            Ok(apply_cutoffs(candidates, &cutoffs))
        }
        LiftDuty::Skip => Ok(candidates.into_iter().map(|(_, row)| row).collect()),
    }
}

#[cfg(test)]
pub(super) mod tests;
