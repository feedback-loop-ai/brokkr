//! Typed `ValueRef` decoder, uniqueness re-check, and shared readers for
//! `provider_lifts` rows (decision 0106 ruling 3, slice 0106c1).
//!
//! Single-row NOT NULL, CHECK, and foreign key invariants are judged by SQLite
//! in `queue::judged` before any caller decodes grants. Every column is read
//! strictly by SQLite storage class through `row.get_ref` / `ValueRef` (never
//! `get_unwrap` or a typed `get`), so invalid UTF-8 refuses as `LiftRow { seq }`
//! and out-of-range integer timestamps refuse as `LiftTime { seq }` without
//! panicking. Grant uniqueness (`probe`, and `(command_id, run_id, effect_id,
//! site, rounds)`) is re-checked in Rust across all decoded grants.

use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, Row};

use super::{LiftGrant, LiftId, ProbeStart};
use crate::queue::judged::{read_i64, read_texts, read_times};
use crate::queue::refusal::{LiftGrantTarget, QueueRefusal};
use crate::StoreError;

pub(super) const GRANT_COLUMNS: &str = "seq, command_id, run_id, effect_id, site, rounds, probe,
    provider, route, until_at, operator, reason, recorded_at";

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

/// Decode one `provider_lifts` row strictly by SQLite `ValueRef` storage class
/// and UTF-8 validity, never panicking on malformed TEXT bytes.
fn decode_grant_row(row: &Row<'_>) -> Result<LiftGrant, StoreError> {
    let seq = read_i64(row, 0).expect("provider_lifts.seq is INTEGER PRIMARY KEY");
    let row_err = || StoreError::from(QueueRefusal::LiftRow { seq });
    let time_err = || StoreError::from(QueueRefusal::LiftTime { seq });
    let [command_id, run_id, effect_id, site, probe, provider, route, operator, reason] =
        read_texts(row, [1, 2, 3, 4, 6, 7, 8, 10, 11], row_err)?;
    let [until_at, recorded_at] = read_times(row, [9, 12], time_err)?;
    // SQLite's `lift_rounds_whole` CHECK verified `rounds` is a positive
    // integer before decoding; bound by
    // `queue::judged::tests::v8_ddl_checks_refuse_each_single_row_violation`.
    let rounds = read_i64(row, 5).expect("SQLite verified rounds is a positive integer") as u64;
    Ok(LiftGrant {
        id: LiftId(seq),
        command_id,
        run_id,
        effect_id,
        site,
        rounds,
        probe,
        provider,
        route,
        until_at,
        operator,
        reason,
        recorded_at,
    })
}

/// Cross-row grant uniqueness re-check: every `probe` token and every
/// `(command_id, run_id, effect_id, site, rounds)` key appears at most once
/// across `provider_lifts`.
pub(crate) fn verify_grant_uniqueness(grants: &[LiftGrant]) -> Result<(), StoreError> {
    let mut seen_tokens: HashSet<&str> = HashSet::with_capacity(grants.len());
    let mut seen_keys: HashSet<(&str, &str, &str, &str, u64)> =
        HashSet::with_capacity(grants.len());
    for grant in grants {
        if !seen_tokens.insert(grant.probe.as_str()) {
            return Err(QueueRefusal::LiftTokenDuplicate { seq: grant.id.0 }.into());
        }
        let key = (
            grant.command_id.as_str(),
            grant.run_id.as_str(),
            grant.effect_id.as_str(),
            grant.site.as_str(),
            grant.rounds,
        );
        if !seen_keys.insert(key) {
            return Err(QueueRefusal::LiftGrantDuplicate { seq: grant.id.0 }.into());
        }
    }
    Ok(())
}

/// Read and decode every `provider_lifts` row in `seq` order and verify grant
/// uniqueness across the table.
fn read_all_grants(conn: &Connection) -> Result<Vec<LiftGrant>, StoreError> {
    let sql = format!("SELECT {GRANT_COLUMNS} FROM provider_lifts ORDER BY seq");
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map([], |row| Ok(decode_grant_row(row)))?;
    let mut grants = Vec::new();
    for row in rows {
        grants.push(row??);
    }
    verify_grant_uniqueness(&grants)?;
    Ok(grants)
}

/// Read and decode every `provider_lifts` row once, verify table-wide grant
/// uniqueness once, and index the decoded grants by [`LiftId`] in ascending
/// `seq` order for reuse across lifted starts and `unconsumed_lifts` (fix
/// round 0106c1r6, A2).
pub(super) fn read_grants_by_id(
    conn: &Connection,
) -> Result<BTreeMap<LiftId, LiftGrant>, StoreError> {
    Ok(read_all_grants(conn)?
        .into_iter()
        .map(|grant| (grant.id, grant))
        .collect())
}

/// Verify that `lift` names a decodable `provider_lifts` row authorizing every
/// target field of `start`, and that `provider_lifts` holds no duplicate keys.
pub(super) fn verify_grant_target(
    tx: &Connection,
    lift: LiftId,
    start: &ProbeStart<'_>,
) -> Result<(), StoreError> {
    let grants = read_grants_by_id(tx)?;
    let grant = grants.get(&lift);
    let target = StartTarget {
        run_id: start.run_id,
        effect_id: start.effect_id,
        site: start.site,
        rounds: start.rounds,
        probe: start.probe,
        provider: start.provider,
        route: start.route,
    };
    if !grant.is_some_and(|grant| grant_matches_start(grant, &target)) {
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

/// Filter every decoded `provider_lifts` row for unconsumed grants matching
/// `(run_id, effect_id)` in `seq` order, reusing grants already decoded by
/// `decode_probes` when present so `unconsumed_lifts` decodes grants at most
/// once per read.
pub(super) fn read_unconsumed_lifts(
    conn: &Connection,
    run_id: &str,
    effect_id: &str,
    consumed: &HashSet<LiftId>,
    cached_grants: Option<BTreeMap<LiftId, LiftGrant>>,
) -> Result<Vec<LiftGrant>, StoreError> {
    let grants = match cached_grants {
        Some(grants) => grants,
        None => read_grants_by_id(conn)?,
    };
    Ok(grants
        .into_values()
        .filter(|grant| {
            grant.run_id == run_id && grant.effect_id == effect_id && !consumed.contains(&grant.id)
        })
        .collect())
}
