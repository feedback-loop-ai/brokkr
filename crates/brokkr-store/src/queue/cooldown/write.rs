//! Shared INSERT and idempotent conflict-verification helpers for
//! `provider_cooldowns` (decision 0071 ruling 5; decision 0128 ruling 3).

use std::collections::BTreeSet;

use brokkr_core::Held;
use rusqlite::{params, Connection, OptionalExtension, Row};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use super::super::storage::cool_downs_writable;
use super::{until_second, Cooling};
use crate::ports::{checked_seq, CooldownApply};
use crate::StoreError;

/// One `provider_cooldowns` row as the table's one writer spells it:
/// shared by an attempt's rows and a probe's later round, so the INSERT
/// lives once (decision 0071 ruling 5).
pub(super) struct StoredRow<'a> {
    pub(super) run_id: &'a str,
    pub(super) event_seq: u64,
    pub(super) site: &'a str,
    pub(super) provider: &'a str,
    pub(super) route: &'a str,
    pub(super) until: i64,
    pub(super) reason: &'a str,
    pub(super) retry_after_seconds: Option<u64>,
    pub(super) rounds: u64,
    pub(super) recorded: i64,
    pub(super) held: Option<Held>,
}

impl<'a> StoredRow<'a> {
    pub(super) fn from_new(
        run_id: &'a str,
        event_seq: u64,
        row: &'a Cooling,
        until: i64,
        recorded: i64,
    ) -> Self {
        Self {
            run_id,
            event_seq,
            site: &row.site,
            provider: &row.provider,
            route: &row.route,
            until,
            reason: &row.reason,
            retry_after_seconds: row.retry_after_seconds,
            rounds: row.rounds,
            recorded,
            held: row.held,
        }
    }
}

const INSERT_COOLDOWN_SQL: &str = "INSERT INTO provider_cooldowns
            (run_id, event_seq, site, provider, route, until_at, reason,
             retry_after_seconds, rounds, recorded_at, held, max_seconds)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)";

const SELECT_COOLDOWN_CONFLICT_SQL: &str =
    "SELECT provider, route, until_at, reason, retry_after_seconds, recorded_at, held, max_seconds
     FROM provider_cooldowns
     WHERE run_id = ?1 AND event_seq = ?2 AND site = ?3 AND rounds = ?4";

type ConflictFields = (
    String,
    String,
    i64,
    String,
    Option<i64>,
    i64,
    Option<i64>,
    Option<i64>,
);

fn checked_cooldown_i64(field: &'static str, value: u64) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| StoreError::CooldownFieldOutOfRange { field, value })
}

struct CheckedIds {
    event_seq: i64,
    retry_after_seconds: Option<i64>,
    rounds: i64,
    held_flag: Option<i64>,
    max_seconds: Option<i64>,
}

fn check_row_bounds(row: &StoredRow<'_>) -> Result<CheckedIds, StoreError> {
    let event_seq = checked_seq(row.event_seq)?;
    let retry_after_seconds = row
        .retry_after_seconds
        .map(|retry| checked_cooldown_i64("retry_after_seconds", retry))
        .transpose()?;
    let rounds = checked_cooldown_i64("rounds", row.rounds)?;
    let held_flag = row.held.map(|_| 1i64);
    let max_seconds = row
        .held
        .map(|held| checked_cooldown_i64("max_seconds", held.max_seconds))
        .transpose()?;
    Ok(CheckedIds {
        event_seq,
        retry_after_seconds,
        rounds,
        held_flag,
        max_seconds,
    })
}

fn read_conflict_fields(r: &Row<'_>) -> rusqlite::Result<ConflictFields> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
    ))
}

fn verify_conflict_fields(
    row: &StoredRow<'_>,
    checked: &CheckedIds,
    existing: &ConflictFields,
) -> Result<(), StoreError> {
    let matches = (
        existing.0.as_str(),
        existing.1.as_str(),
        existing.2,
        existing.3.as_str(),
        existing.4,
        existing.5,
        existing.6,
        existing.7,
    ) == (
        row.provider,
        row.route,
        row.until,
        row.reason,
        checked.retry_after_seconds,
        row.recorded,
        checked.held_flag,
        checked.max_seconds,
    );
    if !matches {
        return Err(StoreError::DivergentEventLog {
            run_id: row.run_id.to_string(),
        });
    }
    Ok(())
}

pub(super) fn insert_row_idempotent(
    conn: &Connection,
    row: &StoredRow<'_>,
) -> Result<usize, StoreError> {
    let checked = check_row_bounds(row)?;
    let sql =
        format!("{INSERT_COOLDOWN_SQL} ON CONFLICT (run_id, event_seq, site, rounds) DO NOTHING");
    let args = params![
        row.run_id,
        checked.event_seq,
        row.site,
        row.provider,
        row.route,
        row.until,
        row.reason,
        checked.retry_after_seconds,
        checked.rounds,
        row.recorded,
        checked.held_flag,
        checked.max_seconds,
    ];
    Ok(conn.execute(&sql, args)?)
}

pub(super) fn verify_existing_cooldown(
    conn: &Connection,
    row: &StoredRow<'_>,
    require_present: bool,
) -> Result<(), StoreError> {
    let checked = check_row_bounds(row)?;
    let args = params![row.run_id, checked.event_seq, row.site, checked.rounds];
    let existing = if require_present {
        Some(conn.query_row(SELECT_COOLDOWN_CONFLICT_SQL, args, read_conflict_fields)?)
    } else {
        conn.query_row(SELECT_COOLDOWN_CONFLICT_SQL, args, read_conflict_fields)
            .optional()?
    };
    if let Some(existing) = existing {
        verify_conflict_fields(row, &checked, &existing)?;
    }
    Ok(())
}

/// Idempotently write `rows` as the cool-downs of `(run_id, event_seq)` at
/// `recorded_at`, returning newly inserted total/held counts and active held
/// counts (decision 0128 ruling 3; decision 0106 ruling 2). Already-expired
/// rows (`until <= recorded`) are skipped, and duplicate
/// `(run_id, event_seq, site, rounds)` rows are verified without error.
pub(crate) fn insert_idempotent_counted(
    tx: &Connection,
    run_id: &str,
    event_seq: u64,
    recorded_at: &str,
    rows: &[Cooling],
) -> Result<CooldownApply, StoreError> {
    if rows.is_empty() || !cool_downs_writable(tx)? {
        return Ok(CooldownApply::default());
    }
    let recorded = OffsetDateTime::parse(recorded_at, &Rfc3339)
        .map_err(|_| StoreError::Clock {
            now: recorded_at.to_string(),
        })?
        .unix_timestamp();
    let mut out = CooldownApply::default();
    let mut seen_in_batch = BTreeSet::new();
    for row in rows {
        let until = until_second(row.until_at);
        let stored = StoredRow::from_new(run_id, event_seq, row, until, recorded);
        if !seen_in_batch.insert((row.site.as_str(), row.rounds)) {
            return Err(StoreError::DivergentEventLog {
                run_id: run_id.to_string(),
            });
        }
        if until <= recorded {
            verify_existing_cooldown(tx, &stored, false)?;
            continue;
        }
        let changed = insert_row_idempotent(tx, &stored)? as u64;
        if changed == 0 {
            verify_existing_cooldown(tx, &stored, true)?;
        }
        out.inserted += changed;
        if row.held.is_some() {
            out.active_held += 1;
            out.newly_inserted_held += changed;
        }
    }
    Ok(out)
}
