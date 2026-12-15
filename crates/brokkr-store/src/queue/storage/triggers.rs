//! The queue's canonical triggers (#1362): every trigger the queue
//! migrations install, by name and full SQL body, so an open can ask
//! whether a journal still carries each one and whether it carries any
//! other. Moved whole out of `storage.rs` to keep that file under its
//! ceiling once version 8's batch joined the set (#1035).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use rusqlite::Connection;

use super::super::realm::{MIGRATION_QUEUE_V9, MIGRATION_QUEUE_V9_COLUMN};
use super::{
    MIGRATION_QUEUE_V1, MIGRATION_QUEUE_V2, MIGRATION_QUEUE_V3, MIGRATION_QUEUE_V4,
    MIGRATION_QUEUE_V5, MIGRATION_QUEUE_V6, MIGRATION_QUEUE_V7_HOLDS, MIGRATION_QUEUE_V8,
};
use crate::StoreError;

/// Canonical SQLite trigger definitions (`name -> sqlite_master.sql`) installed
/// by `MIGRATION_QUEUE_V1..V9`, derived once from the migration DDL itself so
/// [`queue_intact`](super::queue_intact) and [`has_foreign_queue_triggers`] verify each trigger's
/// full SQL body rather than its name alone.
static EXPECTED_QUEUE_TRIGGERS: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let conn = Connection::open_in_memory().expect("in-memory sqlite for canonical queue triggers");
    for batch in [
        MIGRATION_QUEUE_V1,
        MIGRATION_QUEUE_V2,
        MIGRATION_QUEUE_V3,
        MIGRATION_QUEUE_V4,
        MIGRATION_QUEUE_V5,
        MIGRATION_QUEUE_V6,
        MIGRATION_QUEUE_V7_HOLDS,
        MIGRATION_QUEUE_V8,
        MIGRATION_QUEUE_V9_COLUMN,
        MIGRATION_QUEUE_V9,
    ] {
        conn.execute_batch(batch)
            .expect("canonical queue migration batch");
    }
    read_triggers(&conn)
        .expect("read canonical queue triggers")
        .into_iter()
        .map(|(name, sql)| (name, sql.expect("canonical trigger carries sql")))
        .collect()
});

fn read_triggers(conn: &Connection) -> Result<Vec<(String, Option<String>)>, StoreError> {
    Ok(conn
        .prepare("SELECT name, sql FROM sqlite_master WHERE type = 'trigger'")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

pub(super) fn queue_triggers_intact(conn: &Connection) -> Result<bool, StoreError> {
    let present: BTreeMap<String, Option<String>> = read_triggers(conn)?.into_iter().collect();
    Ok(EXPECTED_QUEUE_TRIGGERS.iter().all(|(name, expected_sql)| {
        present.get(name).and_then(|sql| sql.as_deref()) == Some(expected_sql.as_str())
    }))
}

/// Whether `conn` carries any SQLite trigger outside [`EXPECTED_QUEUE_TRIGGERS`]
/// or any recognized trigger whose `sqlite_master.sql` definition differs from
/// the canonical queue DDL.
pub(crate) fn has_foreign_queue_triggers(conn: &Connection) -> Result<bool, StoreError> {
    let triggers = read_triggers(conn)?;
    Ok(triggers.iter().any(|(name, sql)| {
        EXPECTED_QUEUE_TRIGGERS
            .get(name)
            .is_none_or(|expected| sql.as_deref() != Some(expected.as_str()))
    }))
}
