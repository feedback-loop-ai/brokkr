//! PostgreSQL schema version metadata (`brokkr_pg_schema_meta`) and
//! idempotent forward migrations across schema versions.

use super::{fence, realms, ColumnSpec, PgColType, SchemaKind, TableSpec};
use crate::wire::PgClient;
use crate::PgError;

/// Version 7 records each run's origin host beside its row (decision 0183).
pub(crate) const CURRENT_SCHEMA_VERSION: i64 = 7;
/// Version 6 adds session and route fences and binds each coordination store to one event log.
const V6_SCHEMA_VERSION: i64 = 6;
const V5_SCHEMA_VERSION: i64 = 5;
const V4_SCHEMA_VERSION: i64 = 4;
const PREVIOUS_SCHEMA_VERSION: i64 = 3;

const UPSERT_SCHEMA_META_SQL: &str = "INSERT INTO brokkr_pg_schema_meta (component, version)
    VALUES ($1, $2::integer)
    ON CONFLICT (component) DO NOTHING";
const SELECT_SCHEMA_META_SQL: &str =
    "SELECT version FROM brokkr_pg_schema_meta WHERE component = $1";
const BUMP_SCHEMA_META_SQL: &str =
    "UPDATE brokkr_pg_schema_meta SET version = $2::integer WHERE component = $1 AND version = $3::integer";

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

fn step_alters(
    tx: &mut PgClient,
    component: &str,
    from: i64,
    to: i64,
    alters: &[&str],
) -> Result<i64, PgError> {
    for sql in alters {
        tx.query(sql, &[])?;
    }
    bump_schema_version(tx, component, from, to)?;
    Ok(to)
}

/// Bring a version 3, 4, 5 or 6 component to [`CURRENT_SCHEMA_VERSION`], each
/// step additive and idempotent; any other version is left for the version
/// check to refuse.
pub(super) fn migrate_older_if_present(tx: &mut PgClient, kind: SchemaKind) -> Result<(), PgError> {
    let component = kind.component();
    let res = tx.query(SELECT_SCHEMA_META_SQL, &[Some(component)])?;
    let Some(mut found) = res.rows.first().map(|row| row.get_i64(0)).transpose()? else {
        return Ok(());
    };
    if found == PREVIOUS_SCHEMA_VERSION {
        let sql = kind.v3_to_v4_alters();
        found = step_alters(tx, component, found, V4_SCHEMA_VERSION, sql)?;
    }
    if found == V4_SCHEMA_VERSION {
        realms::v4_to_v5(tx, kind)?;
        bump_schema_version(tx, component, V4_SCHEMA_VERSION, V5_SCHEMA_VERSION)?;
        found = V5_SCHEMA_VERSION;
    }
    if found == V5_SCHEMA_VERSION {
        let sql = fence::v5_to_v6_alters(kind);
        found = step_alters(tx, component, found, V6_SCHEMA_VERSION, sql)?;
    }
    if found == V6_SCHEMA_VERSION {
        let sql = kind.v6_to_v7_alters();
        step_alters(tx, component, found, CURRENT_SCHEMA_VERSION, sql)?;
    }
    Ok(())
}

pub(super) fn verify_schema_version(tx: &mut PgClient, component: &str) -> Result<(), PgError> {
    let version = CURRENT_SCHEMA_VERSION.to_string();
    let params = [Some(component), Some(version.as_str())];
    tx.query(UPSERT_SCHEMA_META_SQL, &params)?;
    verify_schema_version_read_only(tx, component)
}

pub(super) fn verify_schema_version_read_only(
    tx: &mut PgClient,
    component: &str,
) -> Result<(), PgError> {
    let res = tx.query(SELECT_SCHEMA_META_SQL, &[Some(component)])?;
    let found = res.rows.first().map(|row| row.get_i64(0)).transpose()?;
    if found != Some(CURRENT_SCHEMA_VERSION) {
        return Err(PgError::IncompatibleSchema(format!(
            "component '{component}' schema version {found:?} does not match expected {CURRENT_SCHEMA_VERSION}"
        )));
    }
    Ok(())
}
