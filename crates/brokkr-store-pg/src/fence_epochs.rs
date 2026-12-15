//! Event-log fencing-epoch tokens shared by route fences (`#1463` Slice 1)
//! and subject fences (`#1463` Slice 2).
//!
//! When a coordination fence and an event log do not share a proven live
//! PostgreSQL session context (different schema, role, server, or cloned
//! cluster), the event log cannot run inside the fencing transaction. Instead:
//! - Every acquisition of a fence bumps each fenced subject's epoch row in
//!   `brokkr_fence_epochs` (`INSERT ... ON CONFLICT DO UPDATE ... RETURNING`),
//!   taking an exclusive row lock in sorted subject order.
//! - Every fenced event append takes `FOR SHARE` on those rows in sorted
//!   subject order inside its own event-log transaction and refuses with
//!   [`LockProofLost`] if any epoch moved.
//!
//! Therefore once a fence's lock is lost, a new holder's epoch bump either
//! blocks until an in-flight append commits (wholly before the new tenure) or
//! commits first so the stale append sees the bumped epoch and refuses.

use std::collections::{BTreeMap, BTreeSet};

use brokkr_store::ports::LockProofLost;
use brokkr_store::StoreError;

use crate::error::PgError;
use crate::schema::encode_pg_text;
use crate::wire::PgClient;

pub(crate) const BUMP_FENCE_EPOCH_SQL: &str = "INSERT INTO brokkr_fence_epochs (subject, epoch)
     VALUES ($1, 1)
     ON CONFLICT (subject) DO UPDATE SET epoch = brokkr_fence_epochs.epoch + 1
     RETURNING epoch";

pub(crate) const LOCK_FENCE_EPOCH_SHARE_SQL: &str =
    "SELECT epoch FROM brokkr_fence_epochs WHERE subject = $1 FOR SHARE";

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

/// Bump every subject in `subjects` (sorted order) inside one transaction on
/// the event-log connection, returning the new epoch for each subject.
pub(crate) fn bump_fence_epochs(
    client: &mut PgClient,
    subjects: &BTreeSet<String>,
) -> Result<BTreeMap<String, i64>, StoreError> {
    if subjects.is_empty() {
        return Ok(BTreeMap::new());
    }
    client.in_transaction(
        |tx| {
            let mut epochs = BTreeMap::new();
            for subject in subjects {
                let res = tx
                    .query(BUMP_FENCE_EPOCH_SQL, &[Some(subject.as_str())])
                    .map_err(PgError::into_store_error)?;
                let Some(row) = res.rows.first() else {
                    return Err(PgError::Protocol(format!(
                        "fence epoch bump for '{subject}' returned no row"
                    ))
                    .into_store_error());
                };
                let epoch = row.get_i64(0).map_err(PgError::into_store_error)?;
                epochs.insert(subject.clone(), epoch);
            }
            Ok(epochs)
        },
        PgError::into_store_error,
    )
}

/// Lock every subject in `expected` (`FOR SHARE`, sorted order) inside an open
/// event-log transaction and refuse with [`LockProofLost`] if any row is
/// missing or its epoch no longer matches.
pub(crate) fn require_fence_epochs_tx(
    tx: &mut PgClient,
    expected: &BTreeMap<String, i64>,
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
    }
    Ok(())
}
