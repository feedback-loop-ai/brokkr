//! PostgreSQL provider cooldown persistence, conflict verification, route
//! advisory fencing, and queries (`#1455` Slice 2B).

use brokkr_store::ports::ClearAppend;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::Held;
use brokkr_store::ports::OffsetDateTime;
use brokkr_store::ports::{
    checked_seq, cooldown_time_of, cooldown_until_second, extract_cooldowns, parse_clock,
    validate_cooldown_envelopes, validate_run_id, CooldownApply, CooldownBatch, VerifiedRun,
};
use brokkr_store::{Cooldown, Cooling, QueueRefusal, StoreError, UnwrittenHold};

use crate::error::PgError;
use crate::schema::encode_pg_text;
use crate::wire::{PgClient, PgRow};

use super::decoded_text_col;

const SELECT_ACTIVE_COOLDOWNS_SQL: &str =
    "SELECT seq, site, provider, route, until_at, reason, retry_after_seconds, rounds, recorded_at
     FROM brokkr_provider_cooldowns
     WHERE until_at > $1::bigint
     ORDER BY seq ASC";
const INSERT_COOLDOWN_IDEMPOTENT_SQL: &str =
    "INSERT INTO brokkr_provider_cooldowns
        (run_id, event_seq, site, provider, route, until_at, reason, retry_after_seconds, rounds, recorded_at, held, max_seconds)
     VALUES ($1, $2::bigint, $3, $4, $5, $6::bigint, $7, $8::bigint, $9::bigint, $10::bigint, $11::bigint, $12::bigint)
     ON CONFLICT (run_id, event_seq, site, rounds) DO NOTHING";
const SELECT_COOLDOWN_CONFLICT_SQL: &str =
    "SELECT provider, route, until_at, reason, retry_after_seconds, recorded_at, held, max_seconds
     FROM brokkr_provider_cooldowns
     WHERE run_id = $1 AND event_seq = $2::bigint AND site = $3 AND rounds = $4::bigint";

struct CooldownRow<'a> {
    run_id: &'a str,
    seq_str: String,
    rounds_str: String,
    row: &'a Cooling,
    until: i64,
    retry_i64: Option<i64>,
    recorded: i64,
    held_flag: Option<i64>,
    max_seconds: Option<i64>,
}

const SELECT_COOLDOWN_ROUNDS_SQL: &str =
    "SELECT seq, site, provider, route, until_at, reason, retry_after_seconds, rounds, recorded_at
     FROM brokkr_provider_cooldowns
     WHERE run_id = $1 AND event_seq = $2::bigint AND site = $3
     ORDER BY rounds ASC";
const SELECT_HELD_ROUNDS_SQL: &str = "SELECT seq, rounds, max_seconds
     FROM brokkr_provider_cooldowns
     WHERE run_id = $1 AND event_seq = $2::bigint AND site = $3 AND held IS NOT NULL
     ORDER BY rounds ASC";

/// Active provider cool-downs in force at RFC 3339 timestamp `now`.
pub(crate) fn active_cooldowns(
    client: &mut PgClient,
    now: &str,
) -> Result<Vec<Cooldown>, StoreError> {
    cooldowns_at(client, parse_clock(now)?.unix_timestamp())
}

fn decode_cooldown_rows(rows: &[crate::wire::PgRow]) -> Result<Vec<Cooldown>, StoreError> {
    rows.iter().map(decode_cooldown_row).collect()
}

/// The provider cool-downs still in force at Unix second `at`, read on
/// `client` — inside its transaction when it has one.
pub(crate) fn cooldowns_at(client: &mut PgClient, at: i64) -> Result<Vec<Cooldown>, StoreError> {
    let parsed = at.to_string();
    let res = client
        .query(SELECT_ACTIVE_COOLDOWNS_SQL, &[Some(&parsed)])
        .map_err(PgError::into_store_error)?;
    decode_cooldown_rows(&res.rows)
}

pub(crate) fn cooldown_held_rounds(
    client: &mut PgClient,
    run_id: &str,
    event_seq: u64,
    site: &str,
) -> Result<BTreeMap<u64, Held>, StoreError> {
    let seq_str = checked_seq(event_seq)?.to_string();
    let site_enc = encode_pg_text(site);
    let res = client
        .query(
            SELECT_HELD_ROUNDS_SQL,
            &[
                Some(run_id),
                Some(seq_str.as_str()),
                Some(site_enc.as_ref()),
            ],
        )
        .map_err(PgError::into_store_error)?;
    let mut out = BTreeMap::new();
    for row in &res.rows {
        let seq = row.get_i64(0).map_err(PgError::into_store_error)?;
        let rounds_raw = row.get_i64(1).map_err(PgError::into_store_error)?;
        let max_raw = row.get_i64(2).map_err(PgError::into_store_error)?;
        let rounds = checked_pos_u64("rounds", rounds_raw, seq)?;
        let max_seconds = checked_pos_u64("max_seconds", max_raw, seq)?;
        out.insert(rounds, Held { max_seconds });
    }
    Ok(out)
}

pub(crate) fn apply_cooldowns(
    client: &mut PgClient,
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<u64, StoreError> {
    apply_cooldowns_counted(client, run_id, envelopes).map(|a| a.inserted)
}

pub(crate) fn apply_cooldowns_counted(
    client: &mut PgClient,
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<CooldownApply, StoreError> {
    validate_run_id(run_id)?;
    validate_cooldown_envelopes(run_id, envelopes)?;
    let derived = extract_cooldowns(envelopes)?;
    client.in_transaction(
        |tx| apply_derived_tx(tx, run_id, &derived),
        PgError::into_store_error,
    )
}

pub(crate) fn sync_verified_cooldowns(
    client: &mut PgClient,
    verified: &[VerifiedRun],
) -> Result<u64, StoreError> {
    client.in_transaction(
        |tx| sync_verified_cooldowns_tx(tx, verified),
        PgError::into_store_error,
    )
}

pub(crate) fn sync_verified_cooldowns_tx(
    tx: &mut PgClient,
    verified: &[VerifiedRun],
) -> Result<u64, StoreError> {
    let mut inserted = 0u64;
    for run in verified {
        let derived = extract_cooldowns(&run.events)?;
        inserted += apply_derived_tx(tx, &run.run_id, &derived)?.inserted;
    }
    Ok(inserted)
}

pub(crate) fn apply_derived_tx(
    tx: &mut PgClient,
    run_id: &str,
    derived: &[CooldownBatch<'_>],
) -> Result<CooldownApply, StoreError> {
    let mut routes: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (_, _, rows) in derived {
        for row in rows {
            routes.insert((row.provider.as_str(), row.route.as_str()));
        }
    }
    for (provider, route) in routes {
        if !route_locked_by_fence(tx.target(), crate::locks::route_key(provider, route)) {
            crate::locks::lock_route_xact(tx, provider, route)?;
        }
    }
    let mut total = CooldownApply::default();
    for (event_seq, recorded_at, rows) in derived {
        // `provider_waits` refuses empty `waits` arrays (tested by
        // `coord_tests::coordination_idempotent_cooldowns_and_conflict_refusals`),
        // so `rows` is always non-empty here.
        let recorded = parse_clock(recorded_at)?.unix_timestamp();
        let mut seen = BTreeSet::new();
        for row in rows {
            if !seen.insert((row.site.as_str(), row.rounds)) {
                return Err(StoreError::DivergentEventLog {
                    run_id: run_id.to_string(),
                });
            }
            let one = upsert_cooldown_row(tx, run_id, *event_seq, recorded, row)?;
            total.inserted += one.inserted;
            total.active_held += one.active_held;
            total.newly_inserted_held += one.newly_inserted_held;
        }
    }
    Ok(total)
}

fn upsert_cooldown_row(
    tx: &mut PgClient,
    run_id: &str,
    event_seq: u64,
    recorded: i64,
    row: &Cooling,
) -> Result<CooldownApply, StoreError> {
    let checked = CooldownRow {
        run_id,
        seq_str: checked_seq(event_seq)?.to_string(),
        rounds_str: checked_cooldown_i64("rounds", row.rounds)?.to_string(),
        row,
        until: cooldown_until_second(row.until_at),
        retry_i64: row
            .retry_after_seconds
            .map(|v| checked_cooldown_i64("retry_after_seconds", v))
            .transpose()?,
        recorded,
        held_flag: row.held.map(|_| 1i64),
        max_seconds: row
            .held
            .map(|h| checked_cooldown_i64("max_seconds", h.max_seconds))
            .transpose()?,
    };
    if checked.until <= checked.recorded {
        verify_existing_cooldown(tx, &checked, false)?;
        return Ok(CooldownApply::default());
    }
    let until_str = checked.until.to_string();
    let retry_str = checked.retry_i64.map(|v| v.to_string());
    let recorded_str = checked.recorded.to_string();
    let held_str = checked.held_flag.map(|v| v.to_string());
    let max_sec_str = checked.max_seconds.map(|v| v.to_string());
    let site = encode_pg_text(&checked.row.site);
    let provider = encode_pg_text(&checked.row.provider);
    let route = encode_pg_text(&checked.row.route);
    let reason = encode_pg_text(&checked.row.reason);
    let res = tx
        .query(
            INSERT_COOLDOWN_IDEMPOTENT_SQL,
            &[
                Some(checked.run_id),
                Some(&checked.seq_str),
                Some(site.as_ref()),
                Some(provider.as_ref()),
                Some(route.as_ref()),
                Some(&until_str),
                Some(reason.as_ref()),
                retry_str.as_deref(),
                Some(&checked.rounds_str),
                Some(&recorded_str),
                held_str.as_deref(),
                max_sec_str.as_deref(),
            ],
        )
        .map_err(PgError::into_store_error)?;
    let inserted = u64::from(res.rows_affected > 0);
    if inserted == 0 {
        verify_existing_cooldown(tx, &checked, true)?;
    }
    let active_held = u64::from(checked.row.held.is_some());
    let newly_inserted_held = if checked.row.held.is_some() {
        inserted
    } else {
        0
    };
    Ok(CooldownApply {
        inserted,
        active_held,
        newly_inserted_held,
    })
}

fn verify_existing_cooldown(
    tx: &mut PgClient,
    checked: &CooldownRow<'_>,
    require_present: bool,
) -> Result<(), StoreError> {
    let site = encode_pg_text(&checked.row.site);
    let res = tx
        .query(
            SELECT_COOLDOWN_CONFLICT_SQL,
            &[
                Some(checked.run_id),
                Some(&checked.seq_str),
                Some(site.as_ref()),
                Some(&checked.rounds_str),
            ],
        )
        .map_err(PgError::into_store_error)?;
    let Some(existing) = res.rows.first() else {
        if require_present {
            return Err(StoreError::DivergentEventLog {
                run_id: checked.run_id.to_string(),
            });
        }
        return Ok(());
    };
    let stored = (
        existing.get_str(0).map_err(PgError::into_store_error)?,
        existing.get_str(1).map_err(PgError::into_store_error)?,
        existing.get_i64(2).map_err(PgError::into_store_error)?,
        existing.get_str(3).map_err(PgError::into_store_error)?,
        existing.get_opt_i64(4).map_err(PgError::into_store_error)?,
        existing.get_i64(5).map_err(PgError::into_store_error)?,
        existing.get_opt_i64(6).map_err(PgError::into_store_error)?,
        existing.get_opt_i64(7).map_err(PgError::into_store_error)?,
    );
    let exp_provider = encode_pg_text(&checked.row.provider);
    let exp_route = encode_pg_text(&checked.row.route);
    let exp_reason = encode_pg_text(&checked.row.reason);
    let expected = (
        exp_provider.as_ref(),
        exp_route.as_ref(),
        checked.until,
        exp_reason.as_ref(),
        checked.retry_i64,
        checked.recorded,
        checked.held_flag,
        checked.max_seconds,
    );
    if stored != expected {
        return Err(StoreError::DivergentEventLog {
            run_id: checked.run_id.to_string(),
        });
    }
    Ok(())
}

fn checked_cooldown_i64(field: &'static str, value: u64) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| StoreError::CooldownFieldOutOfRange { field, value })
}

fn checked_pos_u64(field: &'static str, raw: i64, seq: i64) -> Result<u64, StoreError> {
    u64::try_from(raw).ok().filter(|&v| v >= 1).ok_or_else(|| {
        StoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid cooldown {field} {raw} at seq {seq}"),
        ))
    })
}

fn decode_cooldown_row(row: &PgRow) -> Result<Cooldown, StoreError> {
    let seq = row.get_i64(0).map_err(PgError::into_store_error)?;
    let until_raw = row.get_i64(4).map_err(PgError::into_store_error)?;
    let retry_raw = row.get_opt_i64(6).map_err(PgError::into_store_error)?;
    let rounds_raw = row.get_i64(7).map_err(PgError::into_store_error)?;
    let recorded_raw = row.get_i64(8).map_err(PgError::into_store_error)?;
    Ok(Cooldown {
        site: decoded_text_col(row, 1)?,
        provider: decoded_text_col(row, 2)?,
        route: decoded_text_col(row, 3)?,
        until_at: cooldown_time_of(until_raw, seq)?,
        reason: decoded_text_col(row, 5)?,
        retry_after_seconds: retry_raw
            .map(|r| checked_pos_u64("retry_after_seconds", r, seq))
            .transpose()?,
        rounds: checked_pos_u64("rounds", rounds_raw, seq)?,
        recorded_at: cooldown_time_of(recorded_raw, seq)?,
        probe: false,
    })
}

pub(crate) fn cooldown_rounds(
    client: &mut PgClient,
    run_id: &str,
    event_seq: u64,
    site: &str,
) -> Result<Vec<Cooldown>, StoreError> {
    let seq_str = checked_seq(event_seq)?.to_string();
    let site_enc = encode_pg_text(site);
    let res = client
        .query(
            SELECT_COOLDOWN_ROUNDS_SQL,
            &[
                Some(run_id),
                Some(seq_str.as_str()),
                Some(site_enc.as_ref()),
            ],
        )
        .map_err(PgError::into_store_error)?;
    decode_cooldown_rows(&res.rows)
}

struct ActiveRouteFence {
    target: String,
    keys: BTreeSet<i64>,
}

thread_local! {
    static ACTIVE_ROUTE_FENCES: RefCell<Vec<ActiveRouteFence>> = const { RefCell::new(Vec::new()) };
}

struct ActiveRouteFenceGuard;

impl Drop for ActiveRouteFenceGuard {
    fn drop(&mut self) {
        ACTIVE_ROUTE_FENCES.with(|fences| {
            fences.borrow_mut().pop();
        });
    }
}

fn route_locked_by_fence(target: &str, key: i64) -> bool {
    ACTIVE_ROUTE_FENCES.with(|fences| {
        fences
            .borrow()
            .iter()
            .any(|fence| fence.target == target && fence.keys.contains(&key))
    })
}

pub(crate) fn append_clear_fenced(
    client: &mut PgClient,
    run_id: &str,
    routes: &[(&str, &str)],
    now: OffsetDateTime,
    append: ClearAppend<'_>,
) -> Result<EventEnvelope, StoreError> {
    let sorted: BTreeSet<(&str, &str)> = routes.iter().copied().collect();
    let at = now.unix_timestamp();
    client.in_transaction(
        |tx| {
            let mut locked_keys = BTreeSet::new();
            for &(provider, route) in &sorted {
                crate::locks::lock_route_xact(tx, provider, route)?;
                locked_keys.insert(crate::locks::route_key(provider, route));
            }
            let active = cooldowns_at(tx, at)?;
            if let Some((provider, route)) = routes
                .iter()
                .copied()
                .find(|(p, r)| active.iter().any(|c| c.provider == *p && c.route == *r))
            {
                return Err(QueueRefusal::StartHeld(Box::new(UnwrittenHold {
                    run_id: run_id.to_string(),
                    provider: provider.to_string(),
                    route: route.to_string(),
                }))
                .into());
            }
            let target = tx.target().to_string();
            ACTIVE_ROUTE_FENCES.with(|fences| {
                fences.borrow_mut().push(ActiveRouteFence {
                    target,
                    keys: locked_keys,
                });
            });
            let _guard = ActiveRouteFenceGuard;
            append()
        },
        PgError::into_store_error,
    )
}
