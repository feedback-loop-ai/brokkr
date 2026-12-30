//! PostgreSQL provider cooldown persistence, conflict verification, route
//! advisory fencing, and queries (`#1455` Slice 2B).

use brokkr_store::ports::ClearAppend;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::Arc;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::Held;
use brokkr_store::ports::OffsetDateTime;
use brokkr_store::ports::{
    checked_seq, cooldown_time_of, cooldown_until_second, extract_cooldowns, parse_clock,
    validate_cooldown_envelopes, validate_run_id, CooldownApply, CooldownBatch, VerifiedRun,
};
use brokkr_store::{Cooldown, Cooling, StoreError, TopologyRefusal};

use crate::error::PgError;
use crate::fence::{
    has_active_fence_on_thread, ActiveFenceTxGuard, ExpectedRouteEpoch, OwnedEventLogLink,
    PgHandleIdentity, PING_FENCE_SQL,
};
use crate::fence_epochs::{
    bump_and_seed_fence_epochs, check_epoch_states_clear, route_epoch_subject, route_epoch_subjects,
};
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

pub(crate) struct CooldownRow<'a> {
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
    event_link: Option<&OwnedEventLogLink>,
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<u64, StoreError> {
    apply_cooldowns_counted(client, event_link, run_id, envelopes).map(|a| a.inserted)
}

pub(crate) fn apply_cooldowns_counted(
    client: &mut PgClient,
    event_link: Option<&OwnedEventLogLink>,
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<CooldownApply, StoreError> {
    validate_run_id(run_id)?;
    validate_cooldown_envelopes(run_id, envelopes)?;
    let derived = extract_cooldowns(envelopes)?;
    client.in_transaction(
        |tx| apply_derived_tx(tx, event_link, run_id, &derived),
        PgError::into_store_error,
    )
}

pub(crate) fn sync_verified_cooldowns(
    client: &mut PgClient,
    event_link: Option<&OwnedEventLogLink>,
    verified: &[VerifiedRun],
) -> Result<u64, StoreError> {
    client.in_transaction(
        |tx| sync_verified_cooldowns_tx(tx, event_link, verified),
        PgError::into_store_error,
    )
}

pub(crate) fn sync_verified_cooldowns_tx(
    tx: &mut PgClient,
    event_link: Option<&OwnedEventLogLink>,
    verified: &[VerifiedRun],
) -> Result<u64, StoreError> {
    let mut inserted = 0u64;
    for run in verified {
        let derived = extract_cooldowns(&run.events)?;
        inserted += apply_derived_tx(tx, event_link, &run.run_id, &derived)?.inserted;
    }
    Ok(inserted)
}

pub(crate) fn lock_derived_routes_tx(
    tx: &mut PgClient,
    derived: &[CooldownBatch<'_>],
) -> Result<BTreeSet<String>, StoreError> {
    let mut routes: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (_, _, rows) in derived {
        for row in rows {
            routes.insert((row.provider.as_str(), row.route.as_str()));
        }
    }
    for &(provider, route) in &routes {
        // The fence may have lost its connection and released the key.
        // Test actual contention before checking for a self-wait.
        if !has_active_fence_on_thread() || !crate::locks::try_lock_route_xact(tx, provider, route)?
        {
            crate::locks::lock_route_xact(tx, provider, route)?;
        }
    }
    let routes_vec: Vec<(&str, &str)> = routes.into_iter().collect();
    let subjects = crate::fence_epochs::route_epoch_subjects(&routes_vec);
    crate::fence_epochs::bump_fence_epochs_tx(tx, &subjects)?;
    Ok(subjects)
}

/// Collect the maximum valid `cooldown_until` (`None` when all waits on the
/// route had `until <= recorded`) per route epoch subject across `prepared`.
pub(crate) fn prepared_subject_cooldowns(
    prepared: &[CooldownRow<'_>],
) -> BTreeMap<String, Option<i64>> {
    let mut map: BTreeMap<String, Option<i64>> = BTreeMap::new();
    for checked in prepared {
        let subject =
            crate::fence_epochs::route_epoch_subject(&checked.row.provider, &checked.row.route);
        let until = (checked.until > checked.recorded).then_some(checked.until);
        map.entry(subject)
            .and_modify(|cur| {
                if let Some(u) = until {
                    *cur = Some(cur.map_or(u, |prev| prev.max(u)));
                }
            })
            .or_insert(until);
    }
    map
}

pub(crate) fn apply_derived_tx(
    tx: &mut PgClient,
    event_link: Option<&OwnedEventLogLink>,
    run_id: &str,
    derived: &[CooldownBatch<'_>],
) -> Result<CooldownApply, StoreError> {
    let prepared = prepare_derived_rows(run_id, derived)?;
    let subjects = lock_derived_routes_tx(tx, derived)?;
    if let Some(link) = event_link {
        if !link.same_epoch_table && !subjects.is_empty() {
            crate::fence_epochs::bump_fence_epochs(
                &mut crate::lock_client(&link.client),
                &subjects,
            )?;
        }
    }
    apply_prepared_rows_tx(tx, &prepared)
}

pub(crate) fn prepare_derived_rows<'a>(
    run_id: &'a str,
    derived: &'a [CooldownBatch<'a>],
) -> Result<Vec<CooldownRow<'a>>, StoreError> {
    let mut prepared = Vec::new();
    for (event_seq, recorded_at, rows) in derived {
        // `provider_waits` refuses empty `waits` arrays (tested by
        // `coord_tests::coordination_idempotent_cooldowns_and_conflict_refusals`),
        // so `rows` is always non-empty here.
        let recorded = parse_clock(recorded_at)?.unix_timestamp();
        let seq_str = checked_seq(*event_seq)?.to_string();
        let mut seen = BTreeSet::new();
        for row in rows {
            if !seen.insert((row.site.as_str(), row.rounds)) {
                return Err(StoreError::DivergentEventLog {
                    run_id: run_id.to_string(),
                });
            }
            prepared.push(CooldownRow {
                run_id,
                seq_str: seq_str.clone(),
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
            });
        }
    }
    Ok(prepared)
}

pub(crate) fn apply_prepared_rows_tx(
    tx: &mut PgClient,
    rows: &[CooldownRow<'_>],
) -> Result<CooldownApply, StoreError> {
    let mut total = CooldownApply::default();
    for checked in rows {
        let one = upsert_cooldown_row(tx, checked)?;
        total.inserted += one.inserted;
        total.active_held += one.active_held;
        total.newly_inserted_held += one.newly_inserted_held;
    }
    Ok(total)
}

fn upsert_cooldown_row(
    tx: &mut PgClient,
    checked: &CooldownRow<'_>,
) -> Result<CooldownApply, StoreError> {
    if checked.until <= checked.recorded {
        verify_existing_cooldown(tx, checked, false)?;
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
        verify_existing_cooldown(tx, checked, true)?;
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

pub(crate) fn append_clear_fenced(
    coord: &crate::CoordinationClient,
    identity: &Arc<PgHandleIdentity>,
    event_link: Option<&OwnedEventLogLink>,
    run_id: &str,
    routes: &[(&str, &str)],
    now: OffsetDateTime,
    append: ClearAppend<'_>,
) -> Result<EventEnvelope, StoreError> {
    if has_active_fence_on_thread() {
        return Err(TopologyRefusal::NestedRouteFence.into());
    }
    let Some(link) = event_link else {
        return Err(TopologyRefusal::MixedStoreHandles.into());
    };
    let mut client = coord.lock()?;
    let sorted: BTreeSet<(&str, &str)> = routes.iter().copied().collect();
    let at = now.unix_timestamp();
    let mut deferred = None;
    let mut split_committed = None;
    let res = client.in_transaction(
        |tx| {
            for &(provider, route) in &sorted {
                crate::locks::lock_route_xact(tx, provider, route)?;
            }
            let active = cooldowns_at(tx, at)?;
            if let Some((provider, route)) = routes
                .iter()
                .copied()
                .find(|(p, r)| active.iter().any(|c| c.provider == *p && c.route == *r))
            {
                return Err(brokkr_store::QueueRefusal::start_held(run_id, provider, route).into());
            }
            let routes_vec: Vec<(&str, &str)> = sorted.iter().copied().collect();
            let subjects = route_epoch_subjects(&routes_vec);
            let states =
                bump_and_seed_fence_epochs(&mut crate::lock_client(&link.client), &subjects)?;
            check_epoch_states_clear(run_id, at, routes, &states)?;
            tx.query(PING_FENCE_SQL, &[])
                .map_err(PgError::into_store_error)?;
            let expected_epochs: BTreeMap<String, ExpectedRouteEpoch> = sorted
                .iter()
                .map(|&(p, r)| {
                    let subj = route_epoch_subject(p, r);
                    let ep = states[&subj].epoch;
                    (
                        subj,
                        ExpectedRouteEpoch {
                            epoch: ep,
                            provider: p.to_string(),
                            route: r.to_string(),
                        },
                    )
                })
                .collect();
            let guard = ActiveFenceTxGuard::enter(
                run_id,
                link.store_id,
                (&sorted, at),
                coord.colocated(),
                (Arc::clone(identity), coord.client_ptr()),
                expected_epochs,
                tx,
            );
            guard.finish_outcome(append(), &mut deferred, &mut split_committed)
        },
        PgError::into_store_error,
    );
    match res {
        Ok(envelope) => {
            if let Some(batch) = deferred {
                crate::projection::apply_deferred_projections(batch)?;
            }
            Ok(envelope)
        }
        Err(err) => {
            let Some(envelope) = split_committed else {
                return Err(err);
            };
            if lag_identifies(&err, &envelope) {
                return Err(err);
            }
            Err(StoreError::FencedAppendLanded {
                envelope,
                source: Box::new(err),
            })
        }
    }
}

fn lag_identifies(error: &StoreError, tip: &EventEnvelope) -> bool {
    matches!(error, StoreError::ProjectionLag { run_id, committed_head: Some(head), .. }
        if *run_id == tip.run_id && head.0 == tip.seq && head.1 == tip.event_hash)
}
