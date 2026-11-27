//! Typed decoder and shared readers for `provider_lifts` rows (decision 0106
//! ruling 3, slice 0106c1).
//!
//! Every column is read as a `rusqlite::types::Value` (never through a typed
//! `get` that could escape as `StoreError::Sqlite`) and checked against its
//! SQLite storage class and the table's `CHECK` constraints before any caller
//! lists, consumes, or validates a grant. One decoder serves
//! `unconsumed_lifts`, `start_probe`'s consumption check, and probe
//! verification.

use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension, Row};
use time::OffsetDateTime;

use super::{LiftGrant, LiftId, ProbeStart};
use crate::queue::refusal::{LiftGrantTarget, QueueRefusal};
use crate::StoreError;

pub(super) const GRANT_COLUMNS: &str = "seq, command_id, run_id, effect_id, site, rounds, probe,
    provider, route, until_at, operator, reason, recorded_at";

/// Read column `idx` of a fixed SELECT projection as an owned SQLite `Value`
/// without introducing an unfailable `?` exit or a typed conversion that could
/// escape as `StoreError::Sqlite`.
pub(crate) fn cell(row: &Row<'_>, idx: usize) -> Value {
    row.get_unwrap(idx)
}

/// A SQLite TEXT cell that is non-empty (matching `CHECK (length(col) > 0)`
/// while refusing BLOBs, integers, reals and NULLs).
pub(crate) fn non_empty_text(raw: Value) -> Option<String> {
    match raw {
        Value::Text(text) if !text.is_empty() => Some(text),
        _ => None,
    }
}

/// A SQLite TEXT cell that may be empty (such as `site`, which is `''` for a
/// single seat), refusing BLOBs, integers, reals and NULLs.
pub(crate) fn any_text(raw: Value) -> Option<String> {
    match raw {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

/// A SQLite INTEGER cell at least `1`.
pub(super) fn positive_i64(raw: Value) -> Option<i64> {
    match raw {
        Value::Integer(n) if n >= 1 => Some(n),
        _ => None,
    }
}

/// A SQLite INTEGER cell at least `1`, decoded as `u64` without casting
/// negative integers.
pub(crate) fn positive_u64(raw: Value) -> Option<u64> {
    positive_i64(raw).map(|n| n as u64)
}

/// A SQLite INTEGER Unix timestamp (UTC seconds) in `time`'s representable
/// range.
pub(crate) fn integer_time(raw: Value) -> Option<OffsetDateTime> {
    match raw {
        Value::Integer(seconds) => OffsetDateTime::from_unix_timestamp(seconds).ok(),
        _ => None,
    }
}

fn lift_time(raw: Value, seq: i64) -> Result<OffsetDateTime, StoreError> {
    integer_time(raw).ok_or_else(|| QueueRefusal::LiftTime { seq }.into())
}

fn lift_named(raw: Value, seq: i64) -> Result<String, StoreError> {
    non_empty_text(raw).ok_or_else(|| QueueRefusal::LiftRow { seq }.into())
}

fn lift_text(raw: Value, seq: i64) -> Result<String, StoreError> {
    any_text(raw).ok_or_else(|| QueueRefusal::LiftRow { seq }.into())
}

fn lift_rounds(raw: Value, seq: i64) -> Result<u64, StoreError> {
    positive_u64(raw).ok_or_else(|| QueueRefusal::LiftRow { seq }.into())
}

/// The seven target fields a lift grant authorizes on a probe start.
pub(super) struct StartTarget<'a> {
    pub(super) run_id: &'a str,
    pub(super) effect_id: &'a str,
    pub(super) site: &'a str,
    pub(super) rounds: u64,
    pub(super) probe: &'a str,
    pub(super) provider: &'a str,
    pub(super) route: &'a str,
}

/// Whether `grant` authorizes every target field of `target`.
pub(super) fn grant_matches_start(grant: &LiftGrant, target: &StartTarget<'_>) -> bool {
    (
        grant.run_id.as_str(),
        grant.effect_id.as_str(),
        grant.site.as_str(),
        grant.rounds,
        grant.probe.as_str(),
        grant.provider.as_str(),
        grant.route.as_str(),
    ) == (
        target.run_id,
        target.effect_id,
        target.site,
        target.rounds,
        target.probe,
        target.provider,
        target.route,
    )
}

struct RawGrant {
    seq: i64,
    command_id: Value,
    run_id: Value,
    effect_id: Value,
    site: Value,
    rounds: Value,
    probe: Value,
    provider: Value,
    route: Value,
    until_at: Value,
    operator: Value,
    reason: Value,
    recorded_at: Value,
}

impl RawGrant {
    fn read(row: &Row<'_>) -> rusqlite::Result<RawGrant> {
        Ok(RawGrant {
            seq: row.get(0)?,
            command_id: cell(row, 1),
            run_id: cell(row, 2),
            effect_id: cell(row, 3),
            site: cell(row, 4),
            rounds: cell(row, 5),
            probe: cell(row, 6),
            provider: cell(row, 7),
            route: cell(row, 8),
            until_at: cell(row, 9),
            operator: cell(row, 10),
            reason: cell(row, 11),
            recorded_at: cell(row, 12),
        })
    }

    fn typed(self) -> Result<LiftGrant, StoreError> {
        let seq = self.seq;
        Ok(LiftGrant {
            id: LiftId(seq),
            command_id: lift_named(self.command_id, seq)?,
            run_id: lift_named(self.run_id, seq)?,
            effect_id: lift_named(self.effect_id, seq)?,
            site: lift_text(self.site, seq)?,
            rounds: lift_rounds(self.rounds, seq)?,
            probe: lift_named(self.probe, seq)?,
            provider: lift_named(self.provider, seq)?,
            route: lift_named(self.route, seq)?,
            until_at: lift_time(self.until_at, seq)?,
            operator: lift_named(self.operator, seq)?,
            reason: lift_named(self.reason, seq)?,
            recorded_at: lift_time(self.recorded_at, seq)?,
        })
    }
}

/// Read and decode one `provider_lifts` row by its `seq`, or `None` if no row
/// carries that `seq`.
pub(super) fn read_grant_by_id(
    conn: &Connection,
    lift: LiftId,
) -> Result<Option<LiftGrant>, StoreError> {
    let sql = format!("SELECT {GRANT_COLUMNS} FROM provider_lifts WHERE seq = ?1");
    let raw = conn.query_row(&sql, [lift.0], RawGrant::read).optional()?;
    raw.map(RawGrant::typed).transpose()
}

/// Verify that `lift` names a decodable `provider_lifts` row authorizing every
/// target field of `start`.
pub(super) fn verify_grant_target(
    tx: &Connection,
    lift: LiftId,
    start: &ProbeStart<'_>,
) -> Result<(), StoreError> {
    let grant = read_grant_by_id(tx, lift)?;
    let target = StartTarget {
        run_id: start.run_id,
        effect_id: start.effect_id,
        site: start.site,
        rounds: start.rounds,
        probe: start.probe,
        provider: start.provider,
        route: start.route,
    };
    if !grant
        .as_ref()
        .is_some_and(|grant| grant_matches_start(grant, &target))
    {
        return Err(QueueRefusal::LiftGrantMismatch(Box::new(LiftGrantTarget {
            lift: lift.0,
            run_id: start.run_id.to_string(),
            effect_id: start.effect_id.to_string(),
            site: start.site.to_string(),
            rounds: start.rounds,
        }))
        .into());
    }
    Ok(())
}

/// Read and decode every unconsumed lift grant for `(run_id, effect_id)` in
/// `seq` order.
pub(super) fn read_unconsumed_lifts(
    conn: &Connection,
    run_id: &str,
    effect_id: &str,
) -> Result<Vec<LiftGrant>, StoreError> {
    let sql = format!(
        "SELECT {GRANT_COLUMNS}
         FROM provider_lifts
         WHERE run_id = ?1
           AND effect_id = ?2
           AND NOT EXISTS (
               SELECT 1 FROM provider_lift_probes AS p
               WHERE p.lift = provider_lifts.seq
           )
         ORDER BY seq"
    );
    let mut statement = conn.prepare(&sql)?;
    let raw = statement.query_map(params![run_id, effect_id], RawGrant::read)?;
    let rows = raw.collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(RawGrant::typed).collect()
}
