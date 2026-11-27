//! Duplicate refusals for version 8's unique partial indexes on
//! `provider_lift_probes` (decision 0106 ruling 3, slice 0106c1): a journal
//! that lost one of those indexes and gained a duplicate row refuses its next
//! writable open by the duplicated key rather than failing on SQLite's own
//! `CREATE UNIQUE INDEX` constraint text.

use rusqlite::{Connection, OptionalExtension};

use super::{LIFT_ANSWER_INDEX, LIFT_CONSUMED_INDEX, LIFT_PROBE_TABLE, LIFT_START_INDEX};
use crate::queue::refusal::{QueueRefusal, StartedProbeKey};
use crate::schema::objects;
use crate::StoreError;

/// Refuse to rebuild any missing version-8 unique partial index on
/// `provider_lift_probes` over rows that already hold a duplicate of its key.
/// An absent table holds no duplicate, and a present index already refuses
/// one, so neither is read.
pub(crate) fn refuse_lift_duplicates(conn: &Connection) -> Result<(), StoreError> {
    if !objects(conn, "table")?
        .iter()
        .any(|name| name == LIFT_PROBE_TABLE)
    {
        return Ok(());
    }
    let indexes = objects(conn, "index")?;
    if !indexes.iter().any(|name| name == LIFT_START_INDEX) {
        refuse_start_duplicate(conn)?;
    }
    if !indexes.iter().any(|name| name == LIFT_CONSUMED_INDEX) {
        refuse_consumed_duplicate(conn)?;
    }
    if !indexes.iter().any(|name| name == LIFT_ANSWER_INDEX) {
        refuse_answer_duplicate(conn)?;
    }
    Ok(())
}

fn refuse_start_duplicate(conn: &Connection) -> Result<(), StoreError> {
    let duplicate: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT probe, site, rounds FROM provider_lift_probes
             WHERE kind = 'start'
             GROUP BY probe, site, rounds HAVING COUNT(*) > 1
             ORDER BY probe, site, rounds LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    match duplicate {
        Some((probe, site, rounds)) => Err(QueueRefusal::LiftProbeStartDuplicate(Box::new(
            StartedProbeKey {
                probe,
                site,
                rounds: rounds as u64,
            },
        ))
        .into()),
        None => Ok(()),
    }
}

fn refuse_consumed_duplicate(conn: &Connection) -> Result<(), StoreError> {
    let duplicate: Option<i64> = conn
        .query_row(
            "SELECT lift FROM provider_lift_probes
             WHERE lift IS NOT NULL
             GROUP BY lift HAVING COUNT(*) > 1
             ORDER BY lift LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    match duplicate {
        Some(lift) => Err(QueueRefusal::LiftProbeConsumedDuplicate { lift }.into()),
        None => Ok(()),
    }
}

fn refuse_answer_duplicate(conn: &Connection) -> Result<(), StoreError> {
    let duplicate: Option<i64> = conn
        .query_row(
            "SELECT start_seq FROM provider_lift_probes
             WHERE kind = 'answer'
             GROUP BY start_seq HAVING COUNT(*) > 1
             ORDER BY start_seq LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    match duplicate {
        Some(start_seq) => Err(QueueRefusal::LiftProbeAnswerDuplicate { start_seq }.into()),
        None => Ok(()),
    }
}
