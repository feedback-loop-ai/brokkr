//! Bounded SQLite event-log head, start, and checkpoint probes, their additive
//! partial indexes, and the bounded multi-run carried projection cache for
//! [`super::SqlitePorts`] (`#1515`, decision 0071 rulings 4–5).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use brokkr_core::envelope::{ChainError, EventEnvelope, EventType};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::{damage, summary, StoreError};

use super::sqlite_schema::normalize_sql;
use super::{
    checked_seq, first_started_of, record_marked_checkpoint, verify_decoded_head, FirstStarted,
    StoredHeadRow,
};

pub(super) const MAX_CACHED_RUNS: usize = 64;

const STARTED_INDEX_NAME: &str = "event_index_started";
const CHECKPOINT_INDEX_NAME: &str = "event_index_checkpoint_attempt";

fn started_predicate() -> String {
    format!("{} = 'run/started'", summary::text_at("envelope", "$.type"))
}

fn checkpoint_predicate() -> String {
    format!(
        "{} = 'effect/checkpointed'",
        summary::text_at("envelope", "$.type")
    )
}

fn checkpoint_attempt_expr() -> String {
    format!(
        "COALESCE({}, '')",
        summary::text_at("envelope", "$.payload.attempt_id")
    )
}

fn started_index_ddl() -> String {
    format!(
        "CREATE INDEX IF NOT EXISTS {STARTED_INDEX_NAME}
         ON events (run_id, seq)
         WHERE {}",
        started_predicate()
    )
}

fn checkpoint_index_ddl() -> String {
    format!(
        "CREATE INDEX IF NOT EXISTS {CHECKPOINT_INDEX_NAME}
         ON events (run_id, {}, seq)
         WHERE {}",
        checkpoint_attempt_expr(),
        checkpoint_predicate()
    )
}

pub(super) const SELECT_HEAD_STATS_SQL: &str =
    "SELECT COUNT(*), MIN(seq) FROM events WHERE run_id = ?1";

pub(super) static SELECT_FIRST_STARTED_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT seq, envelope FROM events
         WHERE run_id = ?1 AND {}
         ORDER BY seq ASC LIMIT 1",
        started_predicate()
    )
});

pub(super) static SELECT_CHECKPOINT_PAYLOAD_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT CASE WHEN json_type(envelope, '$.payload') = 'object'
                     THEN json_extract(envelope, '$.payload')
                END
         FROM events
         WHERE run_id = ?1
           AND {}
           AND {} = ?2",
        checkpoint_predicate(),
        checkpoint_attempt_expr()
    )
});

fn started_index_parts() -> [String; 2] {
    [
        "ON events (run_id, seq)".to_string(),
        format!("WHERE {}", started_predicate()),
    ]
}

fn checkpoint_index_parts() -> [String; 2] {
    [
        format!("ON events (run_id, {}, seq)", checkpoint_attempt_expr()),
        format!("WHERE {}", checkpoint_predicate()),
    ]
}

fn index_matches(conn: &Connection, name: &str, required: &[String]) -> Result<bool, StoreError> {
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()?;
    Ok(sql.as_deref().is_some_and(|actual| {
        let norm = normalize_sql(actual);
        let expected = normalize_sql(&required.join(" "));
        norm.ends_with(&expected)
    }))
}

/// Pure `sqlite_master` read checking whether the partial `run/started` and
/// checkpoint-attempt indexes carry this build's exact key order and predicates.
pub(crate) fn intact(conn: &Connection) -> Result<bool, StoreError> {
    let started_parts = started_index_parts();
    let cp_parts = checkpoint_index_parts();
    Ok(index_matches(conn, STARTED_INDEX_NAME, &started_parts)?
        && index_matches(conn, CHECKPOINT_INDEX_NAME, &cp_parts)?)
}

/// Additive migration installing or repairing the partial `run/started` and
/// checkpoint-attempt indexes.
pub(crate) fn migrate(conn: &Connection) -> Result<(), StoreError> {
    let started_parts = started_index_parts();
    if !index_matches(conn, STARTED_INDEX_NAME, &started_parts)? {
        let sql = format!(
            "DROP INDEX IF EXISTS {STARTED_INDEX_NAME}; {};",
            started_index_ddl()
        );
        conn.execute_batch(&sql)?;
    }
    let cp_parts = checkpoint_index_parts();
    if !index_matches(conn, CHECKPOINT_INDEX_NAME, &cp_parts)? {
        let sql = format!(
            "DROP INDEX IF EXISTS {CHECKPOINT_INDEX_NAME}; {};",
            checkpoint_index_ddl()
        );
        conn.execute_batch(&sql)?;
    }
    Ok(())
}

/// Bounded per-run LRU cache of carried projection accounts so alternating
/// appends across multiple live runs stay O(1) without unbounded memory growth.
pub(super) struct CarriedCache {
    entries: BTreeMap<String, (u64, summary::Carried)>,
    tick: u64,
    limit: usize,
}

impl CarriedCache {
    pub(super) fn new() -> Self {
        Self::with_limit(MAX_CACHED_RUNS)
    }

    pub(super) fn with_limit(limit: usize) -> Self {
        Self {
            entries: BTreeMap::new(),
            tick: 0,
            limit,
        }
    }

    pub(super) fn get(&self, run_id: &str) -> Option<&summary::Carried> {
        self.entries.get(run_id).map(|(_, carried)| carried)
    }

    pub(super) fn insert(&mut self, run_id: String, carried: summary::Carried) {
        self.tick = self.tick.wrapping_add(1);
        if !self.entries.contains_key(&run_id) && self.entries.len() >= self.limit {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
                .expect("bounded carried cache has limit >= 1");
            self.entries.remove(&oldest);
        }
        self.entries.insert(run_id, (self.tick, carried));
    }

    pub(super) fn remove(&mut self, run_id: &str) {
        self.entries.remove(run_id);
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}

pub(super) fn map_chain_err(
    err: StoreError,
    on_mismatch: &dyn Fn(ChainError) -> StoreError,
) -> StoreError {
    match err {
        StoreError::Chain(chain) => on_mismatch(chain),
        other => other,
    }
}

pub(super) fn read_local_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, String, String)> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
}

#[cfg(test)]
thread_local! {
    static CHECKPOINT_ROWS_FETCHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CHECKPOINT_VM_STEPS: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_checkpoint_rows_fetched() -> usize {
    CHECKPOINT_ROWS_FETCHED.with(std::cell::Cell::take)
}

#[cfg(test)]
pub(super) fn take_checkpoint_vm_steps() -> i64 {
    CHECKPOINT_VM_STEPS.with(std::cell::Cell::take)
}

#[cfg(test)]
fn note_checkpoint_steps(stmt: &rusqlite::Statement<'_>) {
    CHECKPOINT_VM_STEPS.with(|steps| {
        steps.set(steps.get() + i64::from(stmt.reset_status(rusqlite::StatementStatus::VmStep)));
    });
}

pub(super) fn load_verified_head(
    tx: &Connection,
    run_id: &str,
    on_mismatch: &dyn Fn(ChainError) -> StoreError,
) -> Result<(u64, String), StoreError> {
    let mut stats_stmt = tx.prepare_cached(SELECT_HEAD_STATS_SQL)?;
    let (count, lowest): (i64, Option<i64>) =
        stats_stmt.query_row(params![run_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    if let Some(seq) = lowest.filter(|seq| *seq < 1) {
        return Err(StoreError::RowBeforeChain {
            run_id: run_id.to_string(),
            seq,
        });
    }
    const TAIL_SQL: &str =
        "SELECT seq, event_hash, envelope FROM events WHERE run_id = ?1 ORDER BY seq DESC LIMIT 2";
    let mut stmt = tx.prepare_cached(TAIL_SQL)?;
    let rows = stmt
        .query_map(params![run_id], read_local_event)?
        .collect::<Result<Vec<_>, _>>()?;
    let mut decoded = Vec::with_capacity(rows.len());
    for (sql_seq, sql_hash, raw) in rows {
        let envelope = damage::envelope(run_id, sql_seq, &raw)?;
        decoded.push((sql_seq, sql_hash, envelope));
    }
    verify_decoded_head(run_id, count as u64, &decoded)
        .map_err(|err| map_chain_err(err, on_mismatch))
}

pub(super) fn read_verified_range(
    tx: &Connection,
    run_id: &str,
    first_seq: u64,
    last_seq: u64,
    on_mismatch: &dyn Fn(ChainError) -> StoreError,
) -> Result<Vec<EventEnvelope>, StoreError> {
    let start = checked_seq(first_seq)?;
    let end = checked_seq(last_seq)?;
    const RANGE_SQL: &str = "SELECT seq, event_hash, envelope FROM events
         WHERE run_id = ?1 AND seq >= ?2 AND seq <= ?3
         ORDER BY seq";
    let mut stmt = tx.prepare_cached(RANGE_SQL)?;
    let rows = stmt
        .query_map(params![run_id, start, end], read_local_event)?
        .collect::<Result<Vec<_>, _>>()?;
    let mut events = Vec::with_capacity(rows.len());
    // `try_apply_incremental` only requests `first_seq >= 1` (`WHERE seq >= ?2`),
    // and `load_verified_head` has already verified `MIN(seq) >= 1` (pinned by
    // `sqlite_head_and_append_refuse_missing_interior_row_and_broken_head_link`).
    for (sql_seq, sql_hash, raw) in rows {
        let envelope = damage::envelope(run_id, sql_seq, &raw)?;
        let row = StoredHeadRow {
            sql_seq,
            sql_hash: &sql_hash,
            envelope: &envelope,
        };
        super::append_ops::verify_stored_row(run_id, &row)
            .map_err(|err| map_chain_err(err, on_mismatch))?;
        events.push(envelope);
    }
    Ok(events)
}

pub(super) fn load_first_started(
    tx: &Connection,
    run_id: &str,
) -> Result<FirstStarted, StoreError> {
    // Only invoked when `head_seq > 0` after `load_verified_head` proved
    // `1..=head_seq` is contiguous (`sqlite_head_and_append_refuse_missing_interior_row_and_broken_head_link`).
    const FIRST_SQL: &str = "SELECT envelope FROM events WHERE run_id = ?1 AND seq = 1";
    let raw: String = tx.query_row(FIRST_SQL, params![run_id], |row| row.get(0))?;
    let envelope = damage::envelope(run_id, 1, &raw)?;
    let probe = first_started_of(&envelope);
    if probe != FirstStarted::None {
        return Ok(probe);
    }
    let later: Option<(i64, String)> = tx
        .prepare_cached(SELECT_FIRST_STARTED_SQL.as_str())?
        .query_row(params![run_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((seq, raw)) = later else {
        return Ok(FirstStarted::None);
    };
    let envelope = damage::envelope(run_id, seq, &raw)?;
    Ok(first_started_of(&envelope))
}

pub(super) fn load_marked_members(
    tx: &Connection,
    run_id: &str,
    attempts: &BTreeSet<&str>,
) -> Result<BTreeMap<String, BTreeSet<String>>, StoreError> {
    let mut stmt = tx.prepare_cached(SELECT_CHECKPOINT_PAYLOAD_SQL.as_str())?;
    let mut marked = BTreeMap::new();
    for attempt in attempts {
        let rows = stmt.query_map(params![run_id, *attempt], |row| {
            row.get::<_, Option<String>>(0)
        })?;
        for row in rows {
            #[cfg(test)]
            CHECKPOINT_ROWS_FETCHED.with(|c| c.set(c.get() + 1));
            let Some(raw) = row? else {
                continue;
            };
            let payload: Value = serde_json::from_str(&raw)?;
            record_marked_checkpoint(
                &mut marked,
                EventType::EffectCheckpointed,
                &payload,
                attempts,
            );
        }
        #[cfg(test)]
        note_checkpoint_steps(&stmt);
    }
    Ok(marked)
}
