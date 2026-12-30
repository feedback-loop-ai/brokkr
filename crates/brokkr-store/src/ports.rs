//! Synchronous storage ports and the backend-agnostic [`Journal`] facade
//! (decision 0128, rulings 1–4).
//!
//! `brokkr-store` separates three persistence concerns behind narrow
//! synchronous traits — [`EventLog`], [`ProjectionStore`], and
//! [`CoordinationStore`] — with no async runtime dependency. Each trait
//! marks a persistence seam whose operations must stay mutually consistent
//! across a storage backend boundary (decision 0071 ruling 2): a co-located
//! SQLite adapter over [`crate::Store`] today (Slice 1, via [`SqlitePorts`]),
//! local split files and trigger-free disposable indexes in Slice 2, and a
//! PostgreSQL service backend in Slice 3.
//!
//! Domain invariants (run-id and manifest admission, hash-chain continuity,
//! optimistic `expected_head` fencing, post-terminal refusal, seat-record
//! schema validation, and canonical NDJSON export/import) live once in
//! [`Journal`].

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{verify_chain_after, ChainError, EventEnvelope, EventType};
use brokkr_core::fold::{lawful_after_terminal, terminal_event};
use brokkr_core::page::Kept;
use brokkr_core::{provider_waits, Held};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use time::format_description::well_known::Rfc3339;
pub use time::OffsetDateTime;

use crate::{
    import, queue, seat_record, Attribution, Cooldown, CooldownRound, Cooling, Disposal,
    EffectLifts, EntryId, Generation, HeldProbe, ImportError, LiftGrant, LiftId, NewEntry,
    NewLiftGrant, ProbeHold, QueueEntry, RoundAppend, SeatRecordVersion, Seen, StartRefusal,
    StoreError, VerifyError,
};

// Both local logs publish either form of transfer through one atomic
// import, with a receipt only for single-run adoption.
macro_rules! delegate_local_imports {
    () => {
        fn import_run_stream(
            &self,
            run_id: &str,
            manifest: &Value,
            envelopes: &[EventEnvelope],
        ) -> Result<(), StoreError> {
            self.import_stream(run_id, manifest, envelopes, None)
        }

        fn adopt_run_stream(
            &self,
            run_id: &str,
            manifest: &crate::ports::AdoptionManifest,
            envelopes: &[EventEnvelope],
            arrival: &crate::Arrival,
        ) -> Result<(), StoreError> {
            super::validate_adoption_manifest(run_id, manifest, envelopes)?;
            self.import_stream(run_id, &manifest.0, envelopes, Some(arrival))
        }
    };
}

mod append_ops;
mod by_ref;
mod claim_next;
mod dispatch;
pub use dispatch::*;
mod fs_log;
#[cfg(unix)]
mod fs_openat;
mod fs_paths;
#[cfg(unix)]
pub(crate) use fs_openat::{ELOOP, O_NOFOLLOW, O_NONBLOCK};
mod journal;
mod keeping;
pub use keeping::{catch_up_runs, folded_run, KeptAsk, KeptRow, ListedRun};
mod lock;
pub use lock::{EntryPin, LivenessProbe, PortLock, PortLockOutcome, SessionPorts};
mod open_sqlite;
use open_sqlite::{open_standalone_store, read_only_store};
mod owned_sqlite;
mod pending_cooldown;
mod projection_ops;
mod sqlite;
mod sqlite_coord_ops;
mod sqlite_coordination;
pub(crate) mod sqlite_probes;
mod sqlite_projection;
mod sqlite_schema;
pub mod subscription;

#[doc(hidden)]
pub use append_ops::{
    append_under_fence, first_started_in, first_started_of, record_marked_checkpoint,
    validate_append_batch_bounded, verify_decoded_head, verify_stored_head, BoundedAppendChecks,
    FirstStarted, StoredHeadRow,
};
pub use claim_next::{
    screen, validate_claim_request, After, Awaited, ClaimCandidate, ClaimCheck, ClaimOutcome,
    ClaimRequest, Claimed, Judge, Judgement, Pending, Screened,
};
pub use fs_log::FsEventLog;
#[cfg(test)]
pub(crate) use fs_paths::{lexically_normalize, sync_dir_result};
pub use fs_paths::{
    normalize_storage_path, reject_symlink, reject_symlink_path, sqlite_sidecar_path, sync_dir,
};
pub use journal::{DynJournal, Journal, NewEvent};
pub use owned_sqlite::OwnedSqlitePorts;
#[doc(hidden)]
pub use projection_ops::{
    envelope_seq_bounds, evaluate_projection_parity, missing_manifest_feature, rebuild_run_header,
    reconcile_projection_batch, sort_verified_runs, validate_projection_apply, ProjectionBatchOps,
    ProjectionParity, ProjectionPlan, ProjectionSnapshot, StoredProjectionEvent,
    StoredProjectionRun, VerifiedRun,
};
pub use sqlite::SqlitePorts;
pub use sqlite_coordination::SqliteCoordinationStore;
pub use sqlite_projection::SqliteProjectionStore;

/// Event types that can carry seat records or settled panel-member results.
/// Storage backends use these to select prior events when a late
/// `run/started` establishes their seat-record contract version.
pub const SEAT_CANDIDATE_KINDS: [EventType; 4] = [
    EventType::EffectCheckpointed,
    EventType::EffectSucceeded,
    EventType::EffectFailed,
    EventType::EffectIndeterminate,
];

/// Why a run manifest was refused at the storage port boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ManifestRefusal {
    #[error("manifest must be a JSON object")]
    NotAnObject,
    #[error("manifest field 'engine' must be a JSON string")]
    EngineNotString,
    #[error("manifest field 'feature' must be a JSON string")]
    FeatureNotString,
    #[error("manifest field 'bundle_name' must be a JSON string")]
    BundleNameNotString,
    #[error("adoption manifest must match the verified run/started event")]
    Unattested,
}

pub(crate) fn format_canonical_ndjson(events: &[EventEnvelope]) -> Result<String, StoreError> {
    let mut out = String::new();
    for event in events {
        out.push_str(&serde_json::to_string(&serde_json::to_value(event)?)?);
        out.push('\n');
    }
    Ok(out)
}

/// Validate every seat record in `events` and format the verified stream as
/// canonical NDJSON.
#[doc(hidden)]
pub fn export_canonical_ndjson(events: &[EventEnvelope]) -> Result<String, StoreError> {
    crate::seat_record::validate_events(events)?;
    format_canonical_ndjson(events)
}

/// Validate that `manifest` is a JSON object and, if `"engine"`, `"feature"`,
/// or `"bundle_name"` is present, that each is a JSON string (refusing
/// non-string `"engine"` rather than silently treating it as absent/V1, and
/// refusing non-string `"feature"` or `"bundle_name"` rather than projecting an
/// empty metadata value).
/// Validate that `run_id` is recordable (1..=RUN_ID_MAX bytes, no control
/// characters) before any storage port records it.
#[doc(hidden)]
pub fn validate_run_id(run_id: &str) -> Result<(), StoreError> {
    import::recordable(run_id)
}

#[doc(hidden)]
pub fn validate_manifest(run_id: &str, manifest: &Value) -> Result<(), StoreError> {
    check_manifest(manifest).map_err(|reason| StoreError::InvalidManifest {
        run_id: run_id.to_string(),
        reason,
    })
}

fn check_manifest(manifest: &Value) -> Result<(), ManifestRefusal> {
    let object = manifest.as_object().ok_or(ManifestRefusal::NotAnObject)?;
    for (field, reason) in [
        ("engine", ManifestRefusal::EngineNotString),
        ("feature", ManifestRefusal::FeatureNotString),
        ("bundle_name", ManifestRefusal::BundleNameNotString),
    ] {
        if object.get(field).is_some_and(|value| !value.is_string()) {
            return Err(reason);
        }
    }
    Ok(())
}

/// Validate an embedded `manifest` inside a `RunStarted` payload, if present.
pub(crate) fn validate_started_manifest(
    run_id: &str,
    event_type: EventType,
    payload: &Value,
) -> Result<(), StoreError> {
    if event_type == EventType::RunStarted {
        if let Some(manifest) = payload.get("manifest") {
            validate_manifest(run_id, manifest)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_started_manifests(
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    for envelope in envelopes {
        validate_started_manifest(run_id, envelope.event_type, &envelope.payload)?;
    }
    Ok(())
}

#[doc(hidden)]
pub fn checked_seq(seq: u64) -> Result<i64, StoreError> {
    i64::try_from(seq).map_err(|_| {
        StoreError::Chain(ChainError::SeqOverflow {
            after: i64::MAX as u64,
        })
    })
}

#[doc(hidden)]
pub fn verify_chain_checked(
    run_id: &str,
    expected_head: (u64, &str),
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    for envelope in envelopes {
        let _ = checked_seq(envelope.seq)?;
    }
    verify_chain_after(run_id, expected_head.0, expected_head.1, envelopes)?;
    Ok(())
}

/// An open run manifest whose storage fields have passed manifest admission.
/// Preserve extension fields verbatim for comparison with the sealed start.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "Value")]
pub struct AdoptionManifest(Value);

impl TryFrom<Value> for AdoptionManifest {
    type Error = ManifestRefusal;

    fn try_from(value: Value) -> Result<Self, Self::Error> {
        check_manifest(&value)?;
        Ok(Self(value))
    }
}

fn attest_feature(events: &[EventEnvelope]) -> Result<(), ImportError> {
    started_feature_of(events)
        .filter(|feature| !feature.trim().is_empty())
        .map(|_| ())
        .ok_or(ImportError::Unattested { field: "feature" })
}

/// Only adoption claims that the supplied manifest is attested by
/// the stream. Receipt-free transfers can carry a separate manifest.
#[doc(hidden)]
pub fn validate_adoption_manifest(
    run_id: &str,
    manifest: &AdoptionManifest,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    let attested = envelopes
        .first()
        .filter(|event| event.event_type == EventType::RunStarted)
        .and_then(|event| event.payload.get("manifest"));
    if attested != Some(&manifest.0) {
        return Err(StoreError::InvalidManifest {
            run_id: run_id.to_owned(),
            reason: ManifestRefusal::Unattested,
        });
    }
    attest_feature(envelopes).map_err(|err| StoreError::Import(Box::new(err)))
}

#[doc(hidden)]
pub fn validate_import_stream(
    run_id: &str,
    manifest: &Value,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    import::admit_run_id(run_id).map_err(|err| StoreError::Import(Box::new(err)))?;
    validate_manifest(run_id, manifest)?;
    verify_chain_checked(run_id, (0, ZERO_HASH), envelopes)?;
    let incoming: Vec<EventType> = envelopes.iter().map(|e| e.event_type).collect();
    refuse_after_terminal(run_id, &[], &incoming)?;
    validate_started_manifests(run_id, envelopes)?;
    validate_seat_records(manifest, &[], envelopes)?;
    brokkr_core::fold(envelopes)
        .map_err(|err| StoreError::Import(Box::new(ImportError::Verify(VerifyError::Fold(err)))))?;
    Ok(())
}

#[doc(hidden)]
pub fn validate_append_batch(
    run_id: &str,
    manifest: &Value,
    existing: &[EventEnvelope],
    expected_head: (u64, &str),
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    let (head_seq, found_hash) = existing
        .last()
        .map_or((0, ZERO_HASH), |last| (last.seq, last.event_hash.as_str()));
    if head_seq != expected_head.0 || found_hash != expected_head.1 {
        return Err(StoreError::HeadMoved {
            expected_seq: expected_head.0,
            found_seq: head_seq,
        });
    }
    verify_chain_checked(run_id, expected_head, envelopes)?;
    let incoming: Vec<EventType> = envelopes.iter().map(|e| e.event_type).collect();
    refuse_after_terminal(run_id, existing, &incoming)?;
    validate_started_manifests(run_id, envelopes)?;
    validate_seat_records(manifest, existing, envelopes)?;
    Ok(())
}

#[doc(hidden)]
/// Current UTC wall-clock formatted as RFC 3339 for port coordination timestamps.
pub fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .expect("UTC formats as RFC 3339")
}

pub fn parse_clock(now: &str) -> Result<OffsetDateTime, StoreError> {
    OffsetDateTime::parse(now, &Rfc3339).map_err(|_| StoreError::Clock {
        now: now.to_string(),
    })
}

pub(crate) fn divergent(run_id: &str) -> StoreError {
    StoreError::DivergentEventLog {
        run_id: run_id.to_string(),
    }
}

#[doc(hidden)]
pub fn manifest_meta(manifest: &Value) -> (&str, &str) {
    let feature = manifest
        .get("feature")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let bundle_name = manifest
        .get("bundle_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    (feature, bundle_name)
}

/// Optional run-level listing metadata (`feature`, `created_at`, and optional
/// listing order) carried beside — never inside — a run's immutable
/// `manifest.json` so migrated and unstarted runs preserve `Store::list_runs()`
/// parity across projection rebuilds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunMetadata {
    pub feature: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_order: Option<u64>,
}

/// Read and verify every run from `log`, refusing duplicate `run_id`s with
/// [`StoreError::DivergentEventLog`], invalid manifests with
/// [`StoreError::InvalidManifest`], and broken chains with [`StoreError::Chain`].
#[doc(hidden)]
pub fn read_verified_log(log: &dyn EventLog) -> Result<Vec<VerifiedRun>, StoreError> {
    read_verified_log_checked(log, &mut RebuildCheck::LostRuns(&BTreeSet::new()))
}

/// Like [`read_verified_log`], invoking `check` for each listed `run_id`
/// before reading its manifest and stream.
#[doc(hidden)]
pub fn read_verified_log_checked(
    log: &dyn EventLog,
    check: &mut RebuildCheck<'_>,
) -> Result<Vec<VerifiedRun>, StoreError> {
    let run_ids = log.list_run_ids()?;
    let mut seen = BTreeSet::new();
    let mut verified = Vec::with_capacity(run_ids.len());
    for run_id in run_ids {
        if !seen.insert(run_id.clone()) {
            return Err(divergent(&run_id));
        }
        check.run(&run_id)?;
        let manifest = log.manifest(&run_id)?;
        validate_manifest(&run_id, &manifest)?;
        let metadata = log.run_metadata(&run_id)?;
        let events = log.read_stream(&run_id, 1)?;
        verify_chain_checked(&run_id, (0, ZERO_HASH), &events)?;
        validate_started_manifests(&run_id, &events)?;
        verified.push(VerifiedRun {
            run_id,
            manifest,
            metadata,
            events,
        });
    }
    Ok(verified)
}

pub(crate) fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !s.is_empty())
}

pub(crate) fn started_feature(payload: &Value) -> Option<&str> {
    non_empty_str(payload.get("feature"))
        .or_else(|| non_empty_str(payload.pointer("/manifest/feature")))
}

#[doc(hidden)]
pub fn started_feature_of(events: &[EventEnvelope]) -> Option<&str> {
    events
        .first()
        .filter(|event| event.seq == 1 && event.event_type == EventType::RunStarted)
        .and_then(|event| started_feature(&event.payload))
}

/// Validate every incoming envelope's seat record (`checkpoint` / `result`)
/// and marked `settled_members` against both the persisted `manifest` engine
/// version and `RunStarted`'s `/manifest/engine` version. When the two
/// versions differ, validates against the older version first and then the
/// newer version so the append fence enforces the strict intersection of both
/// contracts (preserving older-contract additive refusals while ensuring
/// non-monotonic newer rules such as v9 strict-integer count decoding cannot
/// fail open at append).
pub(crate) fn validate_seat_records(
    manifest: &Value,
    existing: &[EventEnvelope],
    incoming: &[EventEnvelope],
) -> Result<(), StoreError> {
    let manifest_version =
        SeatRecordVersion::of_manifest(manifest.get("engine").and_then(Value::as_str));
    let started_version = seat_record::version_of_events(&[existing, incoming]);
    if !existing.is_empty()
        && !existing
            .iter()
            .any(|e| e.event_type == EventType::RunStarted)
        && incoming
            .iter()
            .any(|e| e.event_type == EventType::RunStarted)
    {
        seat_record::validate_incoming(&[], existing, started_version)?;
    }
    for version in manifest_version.intersection(started_version) {
        seat_record::validate_incoming(existing, incoming, version)?;
    }
    Ok(())
}

/// Refuse any non-annotation event in `incoming` once `existing` or an earlier
/// event in `incoming` has reached a terminal event.
pub(crate) fn refuse_after_terminal(
    run_id: &str,
    existing: &[EventEnvelope],
    incoming: &[EventType],
) -> Result<(), StoreError> {
    let mut terminal = existing
        .iter()
        .rev()
        .find_map(|event| terminal_event(event.event_type));
    for &event_type in incoming {
        if let Some(status) = terminal {
            if !lawful_after_terminal(event_type) {
                return Err(StoreError::AfterTerminal {
                    run_id: run_id.to_string(),
                    status,
                    event_type,
                });
            }
        } else {
            terminal = terminal_event(event_type);
        }
    }
    Ok(())
}

/// Validate a batch of envelopes before deriving provider cooldowns: each must
/// belong to `run_id`, have `seq >= 1` within `i64`, carry a valid hash, and
/// never repeat a `seq` with a different hash.
#[doc(hidden)]
pub fn validate_cooldown_envelopes(
    run_id: &str,
    envelopes: &[EventEnvelope],
) -> Result<(), StoreError> {
    let mut seen: BTreeMap<u64, &str> = BTreeMap::new();
    for envelope in envelopes {
        if envelope.run_id != run_id {
            return Err(StoreError::Chain(ChainError::ForeignRun {
                seq: envelope.seq,
            }));
        }
        if envelope.seq < 1 {
            return Err(StoreError::RowBeforeChain {
                run_id: run_id.to_string(),
                seq: 0,
            });
        }
        let _ = checked_seq(envelope.seq)?;
        if envelope.event_hash != envelope.compute_hash() {
            return Err(StoreError::Chain(ChainError::BadHash { seq: envelope.seq }));
        }
        if let Some(prev_hash) = seen.insert(envelope.seq, envelope.event_hash.as_str()) {
            if prev_hash != envelope.event_hash {
                return Err(divergent(run_id));
            }
        }
    }
    Ok(())
}

/// Extract provider cooldown batches `(event_seq, recorded_at, rows)` from
/// terminal effect events, failing closed on malformed `waits` payloads.
/// Derived provider cooldown batch for one terminal event: `(event_seq, recorded_at, rows)`.
#[doc(hidden)]
pub type CooldownBatch<'a> = (u64, &'a str, Vec<Cooling>);

#[doc(hidden)]
pub fn extract_cooldowns(
    envelopes: &[EventEnvelope],
) -> Result<Vec<CooldownBatch<'_>>, StoreError> {
    let mut batches = Vec::new();
    for envelope in envelopes {
        if !matches!(
            envelope.event_type,
            EventType::EffectFailed | EventType::EffectIndeterminate
        ) {
            continue;
        }
        if let Some(waits) = provider_waits(envelope)? {
            let rows: Vec<Cooling> = waits.iter().map(Cooling::from).collect();
            batches.push((envelope.seq, envelope.recorded_at.as_str(), rows));
        }
    }
    Ok(batches)
}

/// Round a provider cooldown end instant up to whole Unix seconds, bounded to
/// the latest RFC 3339 instant.
#[doc(hidden)]
pub fn cooldown_until_second(at: OffsetDateTime) -> i64 {
    queue::cooldown_until_second(at)
}

/// Convert a stored Unix second into an `OffsetDateTime`, refusing out-of-range
/// values with [`crate::QueueRefusal::CooldownTime`].
#[doc(hidden)]
pub fn cooldown_time_of(seconds: i64, seq: i64) -> Result<OffsetDateTime, StoreError> {
    queue::cooldown_time_of(seconds, seq)
}

/// Queue claim lease fenced atomically with [`EventLog::create_run_with_events_fenced`]
/// on co-located backends such as PostgreSQL and SQLite (decision 0148).
/// Persistence seam for durable per-run manifests and append-only event
/// streams (decision 0128 ruling 1; decision 0071 ruling 2).
///
/// Implementations persist pre-sealed envelopes atomically under an
/// optimistic `(seq, hash)` head fence and serve streams in sequence order;
/// domain validation and hashing remain in [`Journal`].
pub trait EventLog {
    /// Lend a read-only subscription opener. Opening and waiting take place
    /// outside the serving backend's lock. Older logs offer no live feed.
    fn subscriber(&self) -> Option<subscription::Subscribe> {
        None
    }

    /// Owning store instance identity for topology checks at [`Journal::new`]
    /// and fenced appends.
    fn store_identity(&self) -> PortStoreIdentity {
        PortStoreIdentity::Any
    }

    /// The serving instance's identity for a remote log, used to rebuild
    /// projections inside a transaction on that instance. Local logs have none.
    fn remote_log_id(&self) -> Result<Option<uuid::Uuid>, StoreError> {
        Ok(None)
    }

    /// Persist a new run record with its immutable manifest, refusing a
    /// duplicate `run_id` with [`StoreError::RunExists`] and an invalid
    /// manifest (see [`ManifestRefusal`]) with [`StoreError::InvalidManifest`].
    fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError>;

    /// Atomically create `run_id` with `manifest` and persist its initial
    /// pre-sealed `envelopes` (typically `run/started`) in one unit of work so
    /// a crash cannot leave a zero-event run blocking retry with
    /// [`StoreError::RunExists`].
    fn create_run_with_events(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError>;

    /// Atomically create `run_id` with `manifest` and `envelopes` while
    /// enforcing `lease` inside the same database transaction on co-located
    /// backends (PostgreSQL `SELECT ... FOR UPDATE`, SQLite). Decoupled
    /// event logs rely on [`Journal::start_run_fenced`] checking
    /// [`CoordinationStore::claim_lease_stands`] before delegating here.
    fn create_run_with_events_fenced(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        _lease: ClaimLease<'_>,
    ) -> Result<(), StoreError> {
        self.create_run_with_events(run_id, manifest, envelopes)
    }

    /// Atomically create `run_id` as [`EventLog::create_run_with_events`]
    /// does, or under `starter`'s lease as
    /// [`EventLog::create_run_with_events_fenced`] does, recording
    /// `starter`'s origin beside the chain in the same unit of work: the
    /// fingerprint of the machine and account the run is driven from, as the
    /// driving process states it (decision 0183 ruling 1).
    ///
    /// A port never names an origin of its own: the process that holds the
    /// backend may be a server on another machine, so every other way a run
    /// comes to exist here records none. A backend that keeps no origin
    /// creates the run and drops it, and its [`EventLog::run_origin_host`]
    /// answers `None`.
    fn create_run_from(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
        starter: RunStarter<'_>,
    ) -> Result<(), StoreError> {
        match starter.lease {
            Some(lease) => self.create_run_with_events_fenced(run_id, manifest, envelopes, lease),
            None => self.create_run_with_events(run_id, manifest, envelopes),
        }
    }

    /// The origin [`EventLog::create_run_from`] recorded for `run_id`, or
    /// `None` when the run was imported, created with no origin stated,
    /// created before the backend kept one, or held by a backend that keeps
    /// none. A `None` is never equal to anything, so such a run is offered
    /// no session (decision 0030 ruling 4).
    fn run_origin_host(&self, _run_id: &str) -> Result<Option<String>, StoreError> {
        Ok(None)
    }

    /// Atomically append pre-sealed `envelopes` to `run_id` only while the
    /// stored head matches `expected_head`, refusing a moved head with
    /// [`StoreError::HeadMoved`], a duplicate or non-contiguous sequence number
    /// in a batch with [`brokkr_core::envelope::ChainError::SeqGap`], a foreign
    /// `run_id` with [`brokkr_core::envelope::ChainError::ForeignRun`],
    /// non-annotation events after a terminal event with
    /// [`StoreError::AfterTerminal`], an invalid embedded `RunStarted`
    /// manifest with [`StoreError::InvalidManifest`], and malformed seat
    /// records or settled members with [`StoreError::SeatRecord`].
    fn append_envelopes(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError>;

    /// Atomically persist an imported run record and its verified pre-sealed
    /// `envelopes` in one transaction or unit of work, refusing an unadoptable
    /// `run_id` or an unfoldable non-empty stream with [`StoreError::Import`],
    /// non-annotation events after a terminal event with
    /// [`StoreError::AfterTerminal`], an invalid top-level or embedded
    /// `RunStarted` manifest with [`StoreError::InvalidManifest`], and
    /// malformed seat records or settled members with
    /// [`StoreError::SeatRecord`], leaving zero partial state on refusal, and
    /// leaving local origin unset so imported runs are never mistaken for runs
    /// started on this host (decision 0030 ruling 4).
    fn import_run_stream(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError>;

    /// Import the stream and persist its arrival in the same commit.
    /// The first RunStarted must attest this manifest and a nonblank feature.
    /// Logs without receipt storage must refuse before publishing a run.
    fn adopt_run_stream(
        &self,
        _run_id: &str,
        _manifest: &crate::ports::AdoptionManifest,
        _envelopes: &[EventEnvelope],
        _arrival: &crate::Arrival,
    ) -> Result<(), StoreError> {
        Err(StoreError::Io(std::io::ErrorKind::Unsupported.into()))
    }

    /// The arrival recorded at adoption, absent for native runs.
    fn arrival(&self, run_id: &str) -> Result<Option<crate::Arrival>, StoreError> {
        self.head(run_id)?;
        Ok(None)
    }

    /// Return the current `(seq, event_hash)` head of `run_id`, or
    /// `(0, ZERO_HASH)` when the run holds no events yet.
    fn head(&self, run_id: &str) -> Result<(u64, String), StoreError>;

    /// Read all stored envelopes of `run_id` with `seq >= from_seq`, in
    /// ascending sequence order. When `from_seq <= 1`, reads the run's full
    /// stored stream and refuses rows before sequence 1.
    fn read_stream(&self, run_id: &str, from_seq: u64) -> Result<Vec<EventEnvelope>, StoreError>;

    /// Read a peer stream during cooldown sync. On an abandoned filesystem
    /// append, the incomplete final record may be ignored before the target
    /// sequence. Backends with atomic event transactions use the strict read.
    fn read_pending_cooldown_stream(
        &self,
        run_id: &str,
        _abandoned_target: Option<u64>,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        self.read_stream(run_id, 1)
    }

    /// Read the immutable manifest recorded when `run_id` was created.
    fn manifest(&self, run_id: &str) -> Result<Value, StoreError>;

    /// Read optional run-level listing metadata (`feature`, `created_at`,
    /// `list_order`) stored beside `manifest.json` when available.
    fn run_metadata(&self, _run_id: &str) -> Result<Option<RunMetadata>, StoreError> {
        Ok(None)
    }

    /// Return the local queue claim lease recorded when `run_id` was created
    /// via [`EventLog::create_run_with_events_fenced`], or `None` for direct
    /// and imported runs (decision 0148).
    fn run_claim_lease(&self, _run_id: &str) -> Result<Option<String>, StoreError> {
        Ok(None)
    }

    /// Up to `limit` candidate ids strictly after `after` in byte order,
    /// and the number still beyond this batch. Start with the empty key.
    /// Persistent logs bound the read at the storage boundary.
    fn run_ids_after(
        &self,
        after: &str,
        limit: NonZeroU32,
    ) -> Result<(Vec<String>, u64), StoreError> {
        let limit = limit.get();
        let mut ids = self.list_run_ids()?;
        ids.retain(|id| id.as_str() > after);
        ids.sort_unstable();
        let remaining = ids.len().saturating_sub(limit as usize);
        ids.truncate(limit as usize);
        Ok((ids, remaining as u64))
    }

    /// List every run id held by this event log.
    fn list_run_ids(&self) -> Result<Vec<String>, StoreError>;

    /// List started, nonterminal candidates in run-list order. Admission
    /// verifies and folds each candidate to determine whether it is running.
    /// A nonempty stream must open with a verified run start.
    fn list_active_run_ids(&self) -> Result<Vec<String>, StoreError> {
        dispatch::scan_active_runs(self)
    }

    /// List all runs carrying this local lease in run-list order. A worker
    /// can claim several entries in one generation (decision 0148).
    fn find_run_by_claim_lease(&self, lease: &str) -> Result<Vec<String>, StoreError> {
        dispatch::scan_claim_lease(self, lease)
    }

    /// Prepare route fencing on this event log immediately after the
    /// coordination store acquires the route fence and before the holder acts.
    /// Backends that fence split topologies via event-log epoch tokens bump
    /// those epochs here and verify the coordination fence is still live.
    fn prepare_route_fence(
        &self,
        _run_id: &str,
        _routes: &[(&str, &str)],
    ) -> Result<(), StoreError> {
        Ok(())
    }

    /// Whether appends for `run_id` on this thread currently execute inside an
    /// uncommitted shared fencing transaction (so a subsequent callback failure
    /// rolls the event write back rather than leaving it durable).
    fn in_shared_fence_tx(&self, _run_id: &str) -> bool {
        false
    }

    /// Poison the active shared fencing transaction for `run_id` on this thread
    /// so `COMMIT` refuses even if the callback catches a rolled-back error.
    fn poison_shared_fence(&self, _run_id: &str) {}
}

/// Persistence seam for rebuildable read-model projections derived from an
/// [`EventLog`] (decision 0128 ruling 1; decision 0071 ruling 2).
///
/// Every row managed behind this trait is disposable and can be
/// reconstructed from an [`EventLog`] via [`ProjectionStore::rebuild_from`].
pub trait ProjectionStore {
    /// Owning store instance identity for topology checks at [`Journal::new`]
    /// and fenced appends.
    fn store_identity(&self) -> PortStoreIdentity {
        PortStoreIdentity::Any
    }
    /// Project committed `envelopes` for `run_id` into read models.
    ///
    /// `manifest` supplies the run's persisted/attested manifest when known so
    /// decoupled projections have the manifest's metadata fallback (such as
    /// `"feature"`) even when `RunStarted` omits it. Co-located adapters such
    /// as [`SqlitePorts`] require `run_id` to exist in their local event log
    /// and verify that `manifest` (when supplied) and `envelopes` match the
    /// local verified stream; decoupled projection stores require a verified
    /// prefix starting at sequence 1. Implementations must remain monotonic and
    /// never regress a run whose projection is already at or past the batch's
    /// highest sequence number.
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError>;

    /// List known runs as `(run_id, feature, created_at)` triples.
    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError>;

    /// The runs `ask` names, each with what is kept of it where that stands
    /// at the run's head (decision 0089): what a listing reads instead of
    /// the runs' events. `None` from a store that keeps no rows.
    fn kept_runs(&self, _ask: &KeptAsk) -> Result<Option<Vec<ListedRun>>, StoreError> {
        Ok(None)
    }

    /// `run_id` folded at its head by the store itself, and kept, where the
    /// store folds its own log; `None` where the caller reads the events.
    fn catch_up_run(&self, _run_id: &str) -> Result<Option<Kept>, StoreError> {
        Ok(None)
    }

    /// Whether [`ProjectionStore::keep_run`] keeps anything, so a writer
    /// folds rows only for a store that does.
    fn keeps_runs(&self) -> bool {
        false
    }

    /// Keep `kept` for its run, never over one folded further. A store that
    /// keeps no rows keeps nothing.
    fn keep_run(&self, _kept: &Kept) -> Result<(), StoreError> {
        Ok(())
    }

    /// Rebuild projections from `log`, returning the total number of events
    /// projected across all runs.
    fn rebuild_from(&self, log: &dyn EventLog) -> Result<u64, StoreError>;

    /// Rebuild with a check inside the write transaction for every run the
    /// rebuild reads or deletes, before deleting or writing anything.
    /// Adapters implementing only the original port can rebuild with no lost
    /// proofs. A check they cannot perform refuses before any writes.
    fn rebuild_from_checked(
        &self,
        log: &dyn EventLog,
        check: RebuildCheck<'_>,
    ) -> Result<u64, StoreError> {
        match check {
            RebuildCheck::LostRuns(runs) if runs.is_empty() => self.rebuild_from(log),
            RebuildCheck::LostRuns(_) => Err(LockProofLost.into()),
            RebuildCheck::Callback(_) => Err(CallbackCheckUnsupported.into()),
        }
    }
}

mod checks;
pub use checks::{
    check_port_topology, has_wait_event, CallbackCheckUnsupported, ClaimLease, CooldownApply,
    CooldownLockCheck, LockProofLost, PortStoreIdentity, RebuildCheck, RunStarter,
};

/// Callback invoked inside [`CoordinationStore::append_clear_fenced`] once all
/// named routes are verified clear of active cooldowns and probe holds.
pub type ClearAppend<'a> = &'a mut dyn FnMut() -> Result<EventEnvelope, StoreError>;

/// Callback invoked inside [`CoordinationStore::append_clear_fenced`] to load
/// the verified event stream of a peer run whose pending-cooldown marker stands
/// in the coordination store.
/// The optional sequence is the target of an abandoned writer's append.
pub type PendingEvents<'a> =
    &'a mut dyn FnMut(&str, Option<u64>) -> Result<Vec<EventEnvelope>, StoreError>;

mod capabilities;
use capabilities::{cooldown_capabilities, legacy_methods, queue_capabilities};
pub use capabilities::{
    CooldownPorts, CooldownStore, CoordinationLocks, ProbeHolds, ProviderLifts, QueueClaims,
    QueuePorts, QueueRead, QueueWrite,
};

/// Persistence seam for mutable operational coordination state — the
/// dispatcher queue and active provider cooldowns (decision 0128 rulings 1
/// and 3; decision 0071 ruling 2).
/// Use [QueuePorts] or [CooldownPorts] to lend narrower capabilities from this backend.
pub trait CoordinationStore {
    /// Owning store instance identity for topology checks at [`Journal::new`]
    /// and fenced appends.
    fn store_identity(&self) -> PortStoreIdentity {
        PortStoreIdentity::Any
    }

    queue_capabilities!(legacy_methods);
    cooldown_capabilities!(legacy_methods);

    /// Atomically re-sync any pending peer cooldown markers via `load_pending`,
    /// verify that none of `routes` is cooling at `now`, and invoke `append`
    /// while holding the route cooldown fence.
    fn append_clear_fenced(
        &self,
        run_id: &str,
        routes: &[(&str, &str)],
        now: OffsetDateTime,
        load_pending: PendingEvents<'_>,
        append: ClearAppend<'_>,
    ) -> Result<EventEnvelope, StoreError>;

    /// Like [`Self::append_clear_fenced`], invoking `check_lock` right before
    /// the backend try-locks its cool-down append lock. Backends that never
    /// try-lock a cool-down append lock (such as PostgreSQL) do not invoke
    /// `check_lock`. The default checks before calling the original port.
    fn append_clear_fenced_checked(
        &self,
        run_id: &str,
        routes: &[(&str, &str)],
        now: OffsetDateTime,
        load_pending: PendingEvents<'_>,
        mut check_lock: CooldownLockCheck<'_>,
        append: ClearAppend<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        check_lock.check()?;
        self.append_clear_fenced(run_id, routes, now, load_pending, append)
    }

    /// Execute a route-fenced append against this backend's event log.
    /// A forwarding adapter may run the callback before contacting its
    /// upstream lock holder. Refuse a lost proof before that can happen.
    /// The default checks before entering the fence. Backends using only
    /// route locks can enter without touching the cooldown append proof.
    fn append_fenced_checked(
        &self,
        log: &dyn EventLog,
        fence: (&str, &[(&str, &str)], OffsetDateTime),
        load_pending: PendingEvents<'_>,
        lock_check: CooldownLockCheck<'_>,
        append: ClearAppend<'_>,
    ) -> Result<EventEnvelope, StoreError> {
        append_under_fence(self, log, fence, load_pending, lock_check, append)
    }

    /// Record a legacy-compatible marker on a split store. Co-located stores
    /// persist cooldowns in the event transaction and need no marker.
    fn mark_cooldown_pending(&self, _run_id: &str, _target_seq: u64) -> Result<(), StoreError> {
        Ok(())
    }

    /// Record a writer-tagged pending-cooldown marker (`v2:<target_seq>:<writer_id>`)
    /// for `(run_id, writer_id)` so concurrent writers never clear each other's
    /// live markers on refused appends.
    fn mark_cooldown_pending_writer(
        &self,
        run_id: &str,
        target_seq: u64,
        _writer_id: &str,
    ) -> Result<(), StoreError> {
        self.mark_cooldown_pending(run_id, target_seq)
    }

    /// Clear ONLY the pending-cooldown marker owned by `(run_id, writer_id)`.
    fn clear_cooldown_pending_writer(
        &self,
        _run_id: &str,
        _writer_id: &str,
    ) -> Result<(), StoreError> {
        Ok(())
    }

    /// Reserve a connection before calling `lock_cooldown_append` over HTTP.
    /// Only a backend that always returns `Ok(None)` may opt out.
    #[doc(hidden)]
    fn may_hold_cooldown_append_lock(&self) -> bool {
        true
    }

    /// Acquire a shared per-store coordination lock while appending a
    /// wait-bearing event on a split store so peers distinguish live writers
    /// from crashed writers without wedging unrelated routes.
    fn lock_cooldown_append(&self) -> Result<Option<PortLock>, StoreError> {
        Ok(None)
    }

    /// Preflight lock liveness and session routing for a scoped cooldown sync
    /// without mutating state. Local stores accept by default; remote backends
    /// forward the check upstream.
    fn preflight_sync_cooldowns(&self, _runs: &[String]) -> Result<(), StoreError> {
        Ok(())
    }

    /// Like [`Self::sync_pending_cooldowns_for`], invoking `check_lock` right
    /// before the backend try-locks its cool-down append lock. Backends that
    /// never try-lock a cool-down append lock do not invoke `check_lock`.
    /// The default checks before calling the original port.
    fn sync_pending_cooldowns_checked(
        &self,
        runs: Option<&[String]>,
        load_pending: PendingEvents<'_>,
        mut check_lock: CooldownLockCheck<'_>,
    ) -> Result<u64, StoreError> {
        check_lock.check()?;
        self.sync_pending_cooldowns_for(runs, load_pending)
    }

    /// Conditionally clear `run_id`'s pending-cooldown marker only if its
    /// recorded target sequence is at or below `through_seq`.
    fn clear_cooldown_pending(&self, run_id: &str, through_seq: u64) -> Result<(), StoreError>;

    /// List `(run_id, target_seq)` pairs whose pending-cooldown markers have
    /// not yet been cleared.
    fn pending_cooldown_runs(&self) -> Result<Vec<(String, u64)>, StoreError>;
}

#[cfg(test)]
mod tests;
