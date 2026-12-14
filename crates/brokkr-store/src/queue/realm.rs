//! The realm an entry's logical queue is (decision 0152 rulings 1 and 2):
//! its one derivation from the launch the entry was queued with, the
//! column queue storage version 9 keeps it in, and the migration that adds
//! that column and fills it for the entries an older version queued.
//!
//! The store keeps a payload verbatim and reads nothing else of it. The
//! realm is the one exception, and [`realm_of_payload`] is its one home: the
//! insert, the backfill and the PostgreSQL store all read it here, so the
//! column never disagrees with the launch. A launch with no realm selected,
//! unmapped or under a map naming the repository no realm, is `None`, kept
//! as SQL `NULL` and never as a sentinel name that a realm could also hold.

use brokkr_core::realms::is_name;
use rusqlite::{params, Connection};
use serde::Deserialize;

use super::storage::LATEST_PIN_PAYLOAD;
use super::{QueueRefusal, ORDER};
use crate::schema::holds;
use crate::StoreError;

/// The launch as far as its realm: the map it was queued under, which the
/// runtime's `QueuedLaunch` encodes as `map`. Only the selection is read,
/// so every other field of the launch is the runtime's and passes unread.
#[derive(Deserialize)]
struct Queued {
    map: Map,
}

/// The runtime's `MapSource`, as far as its pin's selection.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Map {
    Unmapped,
    Ambient(Pin),
    Named(Pin),
}

/// A held world's selection: the realm its operated repository resolved
/// to when the entry was queued, or none.
#[derive(Deserialize)]
struct Pin {
    realm: Option<String>,
}

/// The realm the launch `payload` selected when it was queued, or `None`
/// for one that selected none. A payload that is not a launch this reader
/// knows selects none, so it waits in the queue of entries with no realm
/// rather than refusing the queue.
pub fn realm_of_payload(payload: &str) -> Result<Option<String>, QueueRefusal> {
    let Ok(queued) = serde_json::from_str::<Queued>(payload) else {
        return Ok(None);
    };
    match queued.map {
        Map::Unmapped => Ok(None),
        Map::Ambient(pin) | Map::Named(pin) => pin.realm.map(validate).transpose(),
    }
}

/// Derive an entry's fixed realm from the launch it was queued with and
/// validate its active re-pinned payload when one stands. Both the version 9
/// backfill and pre-version-9 read-only reads call this one rule so neither
/// accepts an invalid active pin that the other refuses.
pub(super) fn realm_of_entry(
    original: &str,
    repin: Option<&str>,
) -> Result<Option<String>, QueueRefusal> {
    let realm = realm_of_payload(original)?;
    if let Some(active) = repin {
        realm_of_payload(active)?;
    }
    Ok(realm)
}

fn validate(realm: String) -> Result<String, QueueRefusal> {
    if is_name(&realm) {
        Ok(realm)
    } else {
        Err(QueueRefusal::InvalidRealmName(realm))
    }
}

/// The column version 9 adds. SQLite has no `ADD COLUMN IF NOT EXISTS`,
/// so presence is asked first, as version 7's cool-down kinds are.
pub(super) const MIGRATION_QUEUE_V9_COLUMN: &str =
    "ALTER TABLE queue_entries ADD COLUMN realm TEXT";

/// Version 9's guards: the index a realm's order and a claim's turns read,
/// and the trigger that keeps an entry in the realm it was queued in.
pub(super) const MIGRATION_QUEUE_V9: &str = r#"
CREATE INDEX IF NOT EXISTS queue_entries_realm ON queue_entries (realm, priority, position);
CREATE TRIGGER IF NOT EXISTS queue_entries_realm_fixed
    BEFORE UPDATE OF realm ON queue_entries
    BEGIN SELECT RAISE(ABORT, 'a queue entry''s realm is fixed'); END;
"#;

/// Version 9's index, by name, for the intact check.
pub(super) const REALM_INDEX: &str = "queue_entries_realm";

/// Does `queue_entries` declare the realm column?
pub(super) fn realm_present(conn: &Connection) -> Result<bool, StoreError> {
    holds(conn, "queue_entries", ["realm"])
}

/// Add the realm column where it is missing, fill it from each entry's
/// queued launch, and install its guards. The fill runs only in the call
/// that adds the column, before the trigger that fixes the column exists,
/// so a second run finds the column and changes no row.
pub(super) fn add_realms(conn: &Connection) -> Result<(), StoreError> {
    if !realm_present(conn)? {
        conn.execute(MIGRATION_QUEUE_V9_COLUMN, [])?;
        backfill(conn)?;
    }
    conn.execute_batch(MIGRATION_QUEUE_V9)?;
    Ok(())
}

/// Write each entry's realm, as [`realm_of_payload`] reads the launch it
/// was queued with: a re-pin never moves an entry to another realm, and
/// the active pinned payload's realm is validated before the upgrade commits.
fn backfill(conn: &Connection) -> Result<(), StoreError> {
    let rows = conn
        .prepare(&format!(
            "SELECT entry_id, payload, {LATEST_PIN_PAYLOAD} FROM queue_entries ORDER BY entry_id"
        ))?
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut fill = conn.prepare("UPDATE queue_entries SET realm = ?1 WHERE entry_id = ?2")?;
    for (entry, payload, repin) in rows {
        if let Some(realm) = realm_of_entry(&payload, repin.as_deref())? {
            fill.execute(params![realm, entry])?;
        }
    }
    conn.execute(
        &format!("WITH places AS (
             SELECT entry_id, ROW_NUMBER() OVER (PARTITION BY realm, priority ORDER BY {ORDER}) AS place
             FROM queue_entries WHERE position IS NOT NULL
         )
         UPDATE queue_entries SET position = places.place
         FROM places WHERE queue_entries.entry_id = places.entry_id"),
        [],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
