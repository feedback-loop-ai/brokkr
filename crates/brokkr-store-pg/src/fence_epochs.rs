//! Event-log fencing-epoch tokens shared by route fences (`#1463` Slice 1)
//! and subject fences (`#1463` Slice 2).
//!
//! Every route-lock acquisition (shared fence, split fence, cooldown writer,
//! and wait append) bumps the route's epoch row in `brokkr_fence_epochs` via
//! one helper (`bump_one_subject_tx`), taking an exclusive row lock in sorted
//! subject order. Wait appends also record `cooldown_until` atomically in the
//! event log's own schema so non-colocated clear checks never miss a committed
//! wait whose cooldown has not yet been applied.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use brokkr_core::envelope::EventEnvelope;
use brokkr_store::ports::{extract_cooldowns, CooldownBatch};

use brokkr_store::ports::LockProofLost;
use brokkr_store::{QueueRefusal, StoreError, UnwrittenHold};

use crate::config::PgConfig;
use crate::error::PgError;
use crate::fence::{
    mark_split_event_committed, try_with_active_tx, FenceCall, FenceDispatch, PgHandleIdentity,
    PoisonPolicy,
};
use crate::schema::encode_pg_text;
use crate::wire::PgClient;

pub(crate) const BUMP_FENCE_EPOCH_SQL: &str =
    "INSERT INTO brokkr_fence_epochs (subject, epoch, cooldown_until)
     VALUES ($1, 1, 0)
     ON CONFLICT (subject) DO UPDATE SET epoch = brokkr_fence_epochs.epoch + 1
     RETURNING epoch, cooldown_until";

pub(crate) const BUMP_FENCE_EPOCH_COOLDOWN_SQL: &str =
    "INSERT INTO brokkr_fence_epochs (subject, epoch, cooldown_until)
     VALUES ($1, 1, $2::bigint)
     ON CONFLICT (subject) DO UPDATE
       SET epoch = brokkr_fence_epochs.epoch + 1,
           cooldown_until = GREATEST(brokkr_fence_epochs.cooldown_until, EXCLUDED.cooldown_until)
     RETURNING epoch, cooldown_until";

pub(crate) const LOCK_FENCE_EPOCH_SHARE_SQL: &str =
    "SELECT epoch, cooldown_until FROM brokkr_fence_epochs WHERE subject = $1 FOR SHARE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FenceEpochState {
    pub(crate) epoch: i64,
    pub(crate) cooldown_until: i64,
}

/// Injective, NUL-free `brokkr_fence_epochs.subject` key for a route fence.
///
/// Namespaced under `route:` with a byte-length prefix on the encoded provider
/// so route keys never collide with each other or with Slice 2's subject
/// namespaces (e.g. `run:`, `dispatch:`).
pub(crate) fn route_epoch_subject(provider: &str, route: &str) -> String {
    let enc_provider = encode_pg_text(provider);
    let enc_route = encode_pg_text(route);
    format!("route:{}:{enc_provider}:{enc_route}", enc_provider.len())
}

/// Build the sorted set of route epoch subjects for `routes`.
pub(crate) fn route_epoch_subjects(routes: &[(&str, &str)]) -> BTreeSet<String> {
    routes
        .iter()
        .map(|&(provider, route)| route_epoch_subject(provider, route))
        .collect()
}

fn bump_one_subject_tx(
    tx: &mut PgClient,
    subject: &str,
    cooldown_until: Option<i64>,
) -> Result<FenceEpochState, StoreError> {
    let until_str = cooldown_until.map(|v| v.to_string());
    let res = match until_str.as_deref() {
        Some(until) => tx
            .query(BUMP_FENCE_EPOCH_COOLDOWN_SQL, &[Some(subject), Some(until)])
            .map_err(PgError::into_store_error)?,
        None => tx
            .query(BUMP_FENCE_EPOCH_SQL, &[Some(subject)])
            .map_err(PgError::into_store_error)?,
    };
    let Some(row) = res.rows.first() else {
        return Err(
            PgError::Protocol(format!("fence epoch bump for '{subject}' returned no row"))
                .into_store_error(),
        );
    };
    let epoch = row.get_i64(0).map_err(PgError::into_store_error)?;
    let cooldown_until = row.get_i64(1).map_err(PgError::into_store_error)?;
    Ok(FenceEpochState {
        epoch,
        cooldown_until,
    })
}

/// Bump every subject in `subjects` (sorted order) inside an existing
/// transaction `tx`.
pub(crate) fn bump_fence_epochs_tx(
    tx: &mut PgClient,
    subjects: &BTreeSet<String>,
) -> Result<BTreeMap<String, FenceEpochState>, StoreError> {
    let mut states = BTreeMap::new();
    for subject in subjects {
        states.insert(subject.clone(), bump_one_subject_tx(tx, subject, None)?);
    }
    Ok(states)
}

/// Bump every subject in `subject_until` (sorted order) inside an existing
/// transaction `tx`, advancing `cooldown_until` monotonically when `until > 0`.
pub(crate) fn bump_fence_epochs_with_cooldowns_tx(
    tx: &mut PgClient,
    subject_until: &BTreeMap<String, i64>,
) -> Result<BTreeMap<String, FenceEpochState>, StoreError> {
    let mut states = BTreeMap::new();
    for (subject, &until) in subject_until {
        let param = (until > 0).then_some(until);
        states.insert(subject.clone(), bump_one_subject_tx(tx, subject, param)?);
    }
    Ok(states)
}

/// Bump every subject in `subjects` (sorted order) inside one transaction on
/// the connection, returning each subject's new epoch and stored `cooldown_until`.
pub(crate) fn bump_fence_epochs_with_state(
    client: &mut PgClient,
    subjects: &BTreeSet<String>,
) -> Result<BTreeMap<String, FenceEpochState>, StoreError> {
    if subjects.is_empty() {
        return Ok(BTreeMap::new());
    }
    client.in_transaction(
        |tx| bump_fence_epochs_tx(tx, subjects),
        PgError::into_store_error,
    )
}

/// Bump every subject in `subjects` (sorted order) inside one transaction on
/// the event-log connection, returning the new epoch for each subject.
pub(crate) fn bump_fence_epochs(
    client: &mut PgClient,
    subjects: &BTreeSet<String>,
) -> Result<BTreeMap<String, i64>, StoreError> {
    Ok(bump_fence_epochs_with_state(client, subjects)?
        .into_iter()
        .map(|(k, v)| (k, v.epoch))
        .collect())
}

/// Refuse with `StartHeld` if any route's event-log `cooldown_until` is still
/// active at `clear_at`.
pub(crate) fn check_epoch_states_clear(
    run_id: &str,
    clear_at: i64,
    routes: &[(&str, &str)],
    states: &BTreeMap<String, FenceEpochState>,
) -> Result<(), StoreError> {
    for &(provider, route) in routes {
        let subject = route_epoch_subject(provider, route);
        if states
            .get(&subject)
            .is_some_and(|st| st.cooldown_until > clear_at)
        {
            return Err(QueueRefusal::StartHeld(Box::new(UnwrittenHold {
                run_id: run_id.to_string(),
                provider: provider.to_string(),
                route: route.to_string(),
            }))
            .into());
        }
    }
    Ok(())
}

/// Lock every subject in `expected` (`FOR SHARE`, sorted order) inside an open
/// event-log transaction and refuse with [`LockProofLost`] if any row is
/// missing or its epoch no longer matches.
#[cfg(test)]
pub(crate) fn require_fence_epochs_tx(
    tx: &mut PgClient,
    expected: &BTreeMap<String, i64>,
) -> Result<(), StoreError> {
    require_fence_epochs_clear_tx(tx, expected, None)
}

/// Parameters for checking pending event-log route cooldowns during a split
/// epoch-verification pass.
pub(crate) struct EpochClearCheck<'a> {
    pub(crate) run_id: &'a str,
    pub(crate) clear_at: i64,
    pub(crate) subject_routes: &'a BTreeMap<String, (String, String)>,
}

/// Same as [`require_fence_epochs_tx`], plus optionally verifies that no
/// route's event-log `cooldown_until` exceeds `clear_at`.
pub(crate) fn require_fence_epochs_clear_tx(
    tx: &mut PgClient,
    expected: &BTreeMap<String, i64>,
    clear_check: Option<EpochClearCheck<'_>>,
) -> Result<(), StoreError> {
    for (subject, &expected_epoch) in expected {
        let res = tx
            .query(LOCK_FENCE_EPOCH_SHARE_SQL, &[Some(subject.as_str())])
            .map_err(PgError::into_store_error)?;
        let Some(row) = res.rows.first() else {
            return Err(LockProofLost.into());
        };
        let found = row.get_i64(0).map_err(PgError::into_store_error)?;
        if found != expected_epoch {
            return Err(LockProofLost.into());
        }
        let cooldown_until = row.get_i64(1).map_err(PgError::into_store_error)?;
        if let Some(EpochClearCheck {
            run_id,
            clear_at,
            subject_routes,
        }) = clear_check
        {
            if cooldown_until > clear_at {
                if let Some((provider, route)) = subject_routes.get(subject) {
                    return Err(QueueRefusal::StartHeld(Box::new(UnwrittenHold {
                        run_id: run_id.to_string(),
                        provider: provider.clone(),
                        route: route.clone(),
                    }))
                    .into());
                }
            }
        }
    }
    Ok(())
}

fn append_envelopes_with_cooldowns_tx(
    tx: &mut PgClient,
    run_id: &str,
    expected_head: (u64, &str),
    envelopes: &[EventEnvelope],
    derived: Result<&[CooldownBatch<'_>], &StoreError>,
    routes: &BTreeSet<(&str, &str)>,
    colocated_coordination: bool,
) -> Result<(), StoreError> {
    let derived = match derived {
        Ok(b) => b,
        Err(_) => return Err(extract_cooldowns(envelopes).unwrap_err()),
    };
    let prepared = crate::coordination::prepare_derived_rows(run_id, derived)?;
    let subject_until = crate::coordination::prepared_subject_cooldowns(&prepared);
    if colocated_coordination && !routes.is_empty() {
        for &(provider, route) in routes {
            crate::locks::lock_route_xact(tx, provider, route)?;
        }
    }
    crate::event_log::append_envelopes_tx(tx, run_id, expected_head, envelopes)?;
    if !subject_until.is_empty() {
        if colocated_coordination {
            let subjects: BTreeSet<String> = subject_until.keys().cloned().collect();
            bump_fence_epochs_tx(tx, &subjects)?;
        } else {
            bump_fence_epochs_with_cooldowns_tx(tx, &subject_until)?;
        }
    }
    if colocated_coordination && !prepared.is_empty() {
        let _ = crate::coordination::apply_prepared_rows_tx(tx, &prepared)?;
    }
    Ok(())
}

/// Dispatch an event-log append across shared fence, split fence (with epoch
/// and pending-cooldown verification), or unfenced (non-inverting when
/// colocated waits lock routes) transactions, decoding waits once.
pub(crate) fn append_fenced_envelopes(
    client: &Mutex<PgClient>,
    config: &PgConfig,
    identity: &PgHandleIdentity,
    run_id: &str,
    expected_head: (u64, &str),
    envelopes: &[EventEnvelope],
    colocated_coordination: bool,
) -> Result<(), StoreError> {
    let derived = extract_cooldowns(envelopes);
    let mut routes: BTreeSet<(&str, &str)> = BTreeSet::new();
    if let Ok(batches) = &derived {
        for (_, _, rows) in batches {
            for row in rows {
                routes.insert((row.provider.as_str(), row.route.as_str()));
            }
        }
    }
    let call = FenceCall {
        client,
        identity,
        run_id,
        routes: &routes,
        poison: PoisonPolicy::OnAnyErr,
    };
    let derived_ref = derived.as_deref();
    match try_with_active_tx(&call, |tx| {
        append_envelopes_with_cooldowns_tx(
            tx,
            run_id,
            expected_head,
            envelopes,
            derived_ref,
            &routes,
            colocated_coordination,
        )
    }) {
        FenceDispatch::Handled(res) => res,
        FenceDispatch::Split(check) => {
            crate::lock_client(client).in_transaction(
                |tx| {
                    require_fence_epochs_clear_tx(
                        tx,
                        &check.expected_epochs,
                        Some(EpochClearCheck {
                            run_id,
                            clear_at: check.clear_at,
                            subject_routes: &check.subject_routes,
                        }),
                    )?;
                    append_envelopes_with_cooldowns_tx(
                        tx,
                        run_id,
                        expected_head,
                        envelopes,
                        derived_ref,
                        &routes,
                        colocated_coordination && !check.same_advisory_ns,
                    )
                },
                PgError::into_store_error,
            )?;
            mark_split_event_committed(run_id);
            Ok(())
        }
        FenceDispatch::NoFence => {
            if colocated_coordination && !routes.is_empty() {
                if let Ok(batches) = derived_ref {
                    let prepared = crate::coordination::prepare_derived_rows(run_id, batches)?;
                    let routes_vec: Vec<(&str, &str)> = routes.iter().copied().collect();
                    let subjects = route_epoch_subjects(&routes_vec);
                    return crate::locks::run_with_non_inverting_routes(
                        client,
                        config,
                        &routes,
                        |tx| {
                            bump_fence_epochs_tx(tx, &subjects)?;
                            crate::event_log::append_envelopes_tx(
                                tx,
                                run_id,
                                expected_head,
                                envelopes,
                            )?;
                            let _ = crate::coordination::apply_prepared_rows_tx(tx, &prepared)?;
                            Ok(())
                        },
                    );
                }
            }
            crate::lock_client(client).in_transaction(
                |tx| {
                    append_envelopes_with_cooldowns_tx(
                        tx,
                        run_id,
                        expected_head,
                        envelopes,
                        derived_ref,
                        &routes,
                        colocated_coordination,
                    )
                },
                PgError::into_store_error,
            )
        }
    }
}
