//! Candidate ids from one SQLite snapshot, with no manifest or event reads.
use rusqlite::{params, Connection};

use crate::StoreError;

pub(super) fn query_strings(conn: &Connection, sql: &str) -> Result<Vec<String>, StoreError> {
    Ok(conn
        .prepare(sql)?
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?)
}

pub(super) fn run_ids_after(
    conn: &Connection,
    after: &str,
    limit: u32,
) -> Result<(Vec<String>, u64), StoreError> {
    let sql = "SELECT run_id, (SELECT count(*) FROM runs WHERE run_id > ?1)
               FROM runs WHERE run_id > ?1 ORDER BY run_id LIMIT ?2";
    let mut query = conn.prepare(sql)?;
    let mut rows = query.query(params![after, limit])?;
    let mut ids = Vec::new();
    let mut count = 0u64;
    while let Some(row) = rows.next()? {
        ids.push(row.get(0)?);
        count = row.get(1)?;
    }
    let remaining = count - ids.len() as u64;
    Ok((ids, remaining))
}
