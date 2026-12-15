//! Event-log fencing-epoch tokens shared by route fences (`#1463` Slice 1)
//! and subject fences (`#1463` Slice 2).
//!
//! Every route-lock acquisition (shared fence, split fence, cooldown writer,
//! and wait append) bumps the route's epoch row in `brokkr_fence_epochs` via
//! one helper (`bump_one_subject_tx`), taking an exclusive row lock in sorted
//! subject order. Every wait append also records `cooldown_until` atomically in
//! the event log's own schema — whether colocated or not — and the first
//! prepare that creates a missing epoch row seeds `cooldown_until` from any
//! pre-epoch active waits in `brokkr_events`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use brokkr_core::envelope::EventEnvelope;
use brokkr_store::ports::{extract_cooldowns, CooldownBatch, LockProofLost};
use brokkr_store::{QueueRefusal, StoreError, UnwrittenHold};

use crate::config::PgConfig;
use crate::error::PgError;
use crate::fence::{
    mark_split_event_committed, try_with_active_tx, ExpectedRouteEpoch, FenceCall, FenceDispatch,
    PgHandleIdentity, PoisonPolicy,
};
use crate::schema::encode_pg_text;
use crate::wire::{PgClient, PgRow};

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

const SELECT_WAIT_EVENTS_SQL: &str = "SELECT run_id, seq, envelope_json FROM brokkr_events
     WHERE event_type IN ('effect/failed', 'effect/indeterminate')";

const UPDATE_FENCE_EPOCH_COOLDOWN_SQL: &str = "UPDATE brokkr_fence_epochs
     SET cooldown_until = GREATEST(cooldown_until, $2::bigint)
     WHERE subject = $1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FenceEpochState {
    pub(crate) epoch: i64,
    /// `None` when the stored column carries the `0` sentinel (no cooldown).
    pub(crate) cooldown_until: Option<i64>,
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

fn decode_epoch_state(row: &PgRow) -> Result<FenceEpochState, StoreError> {
    let epoch = row.get_i64(0).map_err(PgError::into_store_error)?;
    let raw_until = row.get_i64(1).map_err(PgError::into_store_error)?;
    Ok(FenceEpochState {
        epoch,
        cooldown_until: (raw_until > 0).then_some(raw_until),
    })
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
    decode_epoch_state(row)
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

fn seed_pre_epoch_cooldowns_tx(
    tx: &mut PgClient,
    newly_created: &BTreeSet<String>,
    states: &mut BTreeMap<String, FenceEpochState>,
) -> Result<(), StoreError> {
    let res = tx
        .query(SELECT_WAIT_EVENTS_SQL, &[])
        .map_err(PgError::into_store_error)?;
    let mut seeded: BTreeMap<String, i64> = BTreeMap::new();
    for row in &res.rows {
        let run_id = row.get_str(0).map_err(PgError::into_store_error)?;
        let seq = row.get_i64(1).map_err(PgError::into_store_error)?;
        let raw = row.get_str(2).map_err(PgError::into_store_error)?;
        let env = crate::event_log::decode_envelope(run_id, seq, raw)?;
        let derived = extract_cooldowns(std::slice::from_ref(&env))?;
        let prepared = crate::coordination::prepare_derived_rows(&env.run_id, &derived)?;
        for (subject, until) in crate::coordination::prepared_subject_cooldowns(&prepared) {
            if until > 0 && newly_created.contains(&subject) {
                seeded
                    .entry(subject)
                    .and_modify(|cur| *cur = (*cur).max(until))
                    .or_insert(until);
            }
        }
    }
    for (subject, until) in seeded {
        let until_str = until.to_string();
        tx.query(
            UPDATE_FENCE_EPOCH_COOLDOWN_SQL,
            &[Some(subject.as_str()), Some(until_str.as_str())],
        )
        .map_err(PgError::into_store_error)?;
        states
            .get_mut(&subject)
            .expect("newly_created subject present in states")
            .cooldown_until = Some(until);
    }
    Ok(())
}

/// Bump every subject in `subjects` (sorted order) inside one transaction on
/// the event-log connection, seeding `cooldown_until` from any pre-epoch waits
/// in `brokkr_events` when a subject had no epoch row yet (`epoch == 1`).
pub(crate) fn bump_and_seed_fence_epochs(
    client: &mut PgClient,
    subjects: &BTreeSet<String>,
) -> Result<BTreeMap<String, FenceEpochState>, StoreError> {
    if subjects.is_empty() {
        return Ok(BTreeMap::new());
    }
    client.in_transaction(
        |tx| {
            let mut states = bump_fence_epochs_tx(tx, subjects)?;
            let newly_created: BTreeSet<String> = states
                .iter()
                .filter_map(|(subject, st)| (st.epoch == 1).then_some(subject.clone()))
                .collect();
            if !newly_created.is_empty() {
                seed_pre_epoch_cooldowns_tx(tx, &newly_created, &mut states)?;
            }
            Ok(states)
        },
        PgError::into_store_error,
    )
}

/// Bump every subject in `subjects` (sorted order) inside one transaction on
/// the event-log connection, returning the new epoch for each subject.
pub(crate) fn bump_fence_epochs(
    client: &mut PgClient,
    subjects: &BTreeSet<String>,
) -> Result<BTreeMap<String, i64>, StoreError> {
    if subjects.is_empty() {
        return Ok(BTreeMap::new());
    }
    let states = client.in_transaction(
        |tx| bump_fence_epochs_tx(tx, subjects),
        PgError::into_store_error,
    )?;
    Ok(states.into_iter().map(|(k, v)| (k, v.epoch)).collect())
}

/// Construct a `StartHeld` refusal for `(run_id, provider, route)`.
pub(crate) fn start_held(run_id: &str, provider: &str, route: &str) -> StoreError {
    QueueRefusal::StartHeld(Box::new(UnwrittenHold {
        run_id: run_id.to_string(),
        provider: provider.to_string(),
        route: route.to_string(),
    }))
    .into()
}

/// Refuse with `StartHeld` if any route's event-log `cooldown_until` is still
/// active at `clear_at`. A missing or zero sentinel (`None`) is never a hold.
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
            .and_then(|st| st.cooldown_until)
            .is_some_and(|until| until > clear_at)
        {
            return Err(start_held(run_id, provider, route));
        }
    }
    Ok(())
}

fn lock_and_read_epoch_tx(
    tx: &mut PgClient,
    subject: &str,
) -> Result<Option<FenceEpochState>, StoreError> {
    let res = tx
        .query(LOCK_FENCE_EPOCH_SHARE_SQL, &[Some(subject)])
        .map_err(PgError::into_store_error)?;
    res.rows.first().map(decode_epoch_state).transpose()
}

/// Lock every subject in `expected` (`FOR SHARE`, sorted order) inside an open
/// split event-log transaction and refuse with [`LockProofLost`] if any row is
/// missing or its epoch no longer matches.
pub(crate) fn require_fence_epochs_tx(
    tx: &mut PgClient,
    expected: &BTreeMap<String, i64>,
) -> Result<(), StoreError> {
    for (subject, &expected_epoch) in expected {
        let Some(state) = lock_and_read_epoch_tx(tx, subject)? else {
            return Err(LockProofLost.into());
        };
        if state.epoch != expected_epoch {
            return Err(LockProofLost.into());
        }
    }
    Ok(())
}

/// Lock every fenced route subject (`FOR SHARE`, sorted order) inside a shared
/// fencing transaction and refuse if a peer committed an active wait after
/// fence preparation (`StartHeld`) or bumped the epoch (`LockProofLost`).
pub(crate) fn require_shared_fence_epochs_clear_tx(
    tx: &mut PgClient,
    run_id: &str,
    clear_at: i64,
    expected: &BTreeMap<String, ExpectedRouteEpoch>,
) -> Result<(), StoreError> {
    for (subject, exp) in expected {
        let Some(state) = lock_and_read_epoch_tx(tx, subject)? else {
            return Err(LockProofLost.into());
        };
        if state.cooldown_until.is_some_and(|until| until > clear_at) {
            return Err(start_held(run_id, &exp.provider, &exp.route));
        }
        if state.epoch != exp.epoch {
            return Err(LockProofLost.into());
        }
    }
    Ok(())
}

fn append_envelopes_with_cooldowns_tx(
    tx: &mut PgClient,
    run_id: &str,
    expected_head: (u64, &str),
    envelopes: &[EventEnvelope],
    derived: &[CooldownBatch<'_>],
    routes: &BTreeSet<(&str, &str)>,
    colocated_coordination: bool,
) -> Result<(), StoreError> {
    let prepared = crate::coordination::prepare_derived_rows(run_id, derived)?;
    let subject_until = crate::coordination::prepared_subject_cooldowns(&prepared);
    if colocated_coordination && !routes.is_empty() {
        for &(provider, route) in routes {
            crate::locks::lock_route_xact(tx, provider, route)?;
        }
    }
    crate::event_log::append_envelopes_tx(tx, run_id, expected_head, envelopes)?;
    if !subject_until.is_empty() {
        bump_fence_epochs_with_cooldowns_tx(tx, &subject_until)?;
    }
    if colocated_coordination && !prepared.is_empty() {
        let _ = crate::coordination::apply_prepared_rows_tx(tx, &prepared)?;
    }
    Ok(())
}

/// Parameters for [`append_fenced_envelopes`].
pub(crate) struct AppendEnvelopesReq<'a> {
    pub(crate) client: &'a Mutex<PgClient>,
    pub(crate) config: &'a PgConfig,
    pub(crate) identity: &'a PgHandleIdentity,
    pub(crate) run_id: &'a str,
    pub(crate) expected_head: (u64, &'a str),
    pub(crate) envelopes: &'a [EventEnvelope],
    pub(crate) colocated_coordination: bool,
}

/// Dispatch an event-log append across shared fence, split fence (with epoch
/// verification), or unfenced (non-inverting when colocated waits lock routes)
/// transactions, decoding waits once.
pub(crate) fn append_fenced_envelopes(req: AppendEnvelopesReq<'_>) -> Result<(), StoreError> {
    let derived = extract_cooldowns(req.envelopes)?;
    let mut routes: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (_, _, rows) in &derived {
        for row in rows {
            routes.insert((row.provider.as_str(), row.route.as_str()));
        }
    }
    let call = FenceCall {
        identity: req.identity,
        run_id: req.run_id,
        routes: &routes,
        poison: PoisonPolicy::OnAnyErr,
    };
    match try_with_active_tx(&call, |tx| {
        append_envelopes_with_cooldowns_tx(
            tx,
            req.run_id,
            req.expected_head,
            req.envelopes,
            &derived,
            &routes,
            req.colocated_coordination,
        )
    }) {
        FenceDispatch::Handled(res) => res,
        FenceDispatch::Split(check) => {
            crate::lock_client(req.client).in_transaction(
                |tx| {
                    require_fence_epochs_tx(tx, &check.expected_epochs)?;
                    append_envelopes_with_cooldowns_tx(
                        tx,
                        req.run_id,
                        req.expected_head,
                        req.envelopes,
                        &derived,
                        &routes,
                        false,
                    )
                },
                PgError::into_store_error,
            )?;
            mark_split_event_committed(req.run_id);
            Ok(())
        }
        FenceDispatch::NoFence => {
            if req.colocated_coordination && !routes.is_empty() {
                let prepared = crate::coordination::prepare_derived_rows(req.run_id, &derived)?;
                let subject_until = crate::coordination::prepared_subject_cooldowns(&prepared);
                return crate::locks::run_with_non_inverting_routes(
                    req.client,
                    req.config,
                    &routes,
                    |tx| {
                        bump_fence_epochs_with_cooldowns_tx(tx, &subject_until)?;
                        crate::event_log::append_envelopes_tx(
                            tx,
                            req.run_id,
                            req.expected_head,
                            req.envelopes,
                        )?;
                        let _ = crate::coordination::apply_prepared_rows_tx(tx, &prepared)?;
                        Ok(())
                    },
                );
            }
            crate::lock_client(req.client).in_transaction(
                |tx| {
                    append_envelopes_with_cooldowns_tx(
                        tx,
                        req.run_id,
                        req.expected_head,
                        req.envelopes,
                        &derived,
                        &routes,
                        req.colocated_coordination,
                    )
                },
                PgError::into_store_error,
            )
        }
    }
}
