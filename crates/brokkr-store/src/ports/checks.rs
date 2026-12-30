//! Lock-proof refusal types and transaction-check enums for storage ports.

use std::collections::BTreeSet;

use brokkr_core::envelope::{EventEnvelope, EventType};

use crate::{EntryId, Generation, StoreError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimLease<'a> {
    pub entry: EntryId,
    pub worker: &'a str,
    pub generation: Generation,
}

/// Who starts a run, as the process that drives it states itself to
/// [`super::EventLog::create_run_from`] (decision 0183 ruling 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunStarter<'a> {
    /// The queue claim lease the run is created under, when the queue
    /// handed its starter one.
    pub lease: Option<ClaimLease<'a>>,
    /// The fingerprint of the starter's machine and account, when it can
    /// place itself.
    pub origin: Option<&'a str>,
}

/// Counts returned by [`super::CoordinationStore::apply_cooldowns_counted`] so callers
/// know both newly inserted rows and exact active held rows without guessing
/// from request inputs (decision 0106 ruling 2; decision 0148).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CooldownApply {
    /// Cooldown rows newly inserted by this call.
    pub inserted: u64,
    /// Active held cooldown rows stored for the supplied envelopes (whether
    /// newly inserted by this call or already materialized for the same event).
    pub active_held: u64,
    /// Active held cooldown rows newly inserted by this call (excluding rows
    /// already materialized before this call).
    pub newly_inserted_held: u64,
}

/// Whether `envelopes` contains any terminal effect event that carries a
/// `waits` payload field (fast pre-check avoiding unnecessary hashing or
/// coordination write transactions on ordinary turns).
pub fn has_wait_event(envelopes: &[EventEnvelope]) -> bool {
    envelopes.iter().any(|envelope| {
        matches!(
            envelope.event_type,
            EventType::EffectFailed | EventType::EffectIndeterminate
        ) && envelope.payload.get("waits").is_some()
    })
}

/// A held lock proof that the serving backend can no longer verify.
#[derive(Debug, thiserror::Error)]
#[error("a carried lock proof is lost")]
pub struct LockProofLost;

impl From<LockProofLost> for StoreError {
    fn from(refusal: LockProofLost) -> Self {
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, refusal).into()
    }
}

/// A caller-supplied transaction check callback this port cannot run.
#[derive(Debug, thiserror::Error)]
#[error("a caller-supplied transaction check callback is not supported by this port")]
pub struct CallbackCheckUnsupported;

impl From<CallbackCheckUnsupported> for StoreError {
    fn from(refusal: CallbackCheckUnsupported) -> Self {
        std::io::Error::new(std::io::ErrorKind::Unsupported, refusal).into()
    }
}

/// A rebuild check carried as lost run proofs or supplied by the caller.
pub enum RebuildCheck<'a> {
    /// The run proofs known lost. An empty set permits every run.
    LostRuns(&'a BTreeSet<String>),
    /// A check only a backend that can invoke it in the transaction can use.
    Callback(&'a mut dyn FnMut(&str) -> Result<(), StoreError>),
}

impl RebuildCheck<'_> {
    /// Check a run the rebuild reads or deletes.
    pub fn run(&mut self, run_id: &str) -> Result<(), StoreError> {
        match self {
            Self::LostRuns(runs) if runs.contains(run_id) => Err(LockProofLost.into()),
            Self::LostRuns(_) => Ok(()),
            Self::Callback(check) => check(run_id),
        }
    }
}

/// Check applied when a backend is about to try-lock its cool-down append lock.
pub enum CooldownLockCheck<'a> {
    /// No carried cool-down append proof is lost.
    Available,
    /// A carried cool-down append proof is lost; refuse if the lock is touched.
    Lost,
    /// A check only a backend that can invoke it before locking can use.
    Callback(&'a mut dyn FnMut() -> Result<(), StoreError>),
}

impl CooldownLockCheck<'_> {
    /// Refuse a lost proof or invoke the caller's check.
    pub fn check(&mut self) -> Result<(), StoreError> {
        match self {
            Self::Available => Ok(()),
            Self::Lost => Err(LockProofLost.into()),
            Self::Callback(check) => check(),
        }
    }
}

/// Owning store identity used to check journal composition and route fences
/// (decision 0156, 2026-12-15 ruling).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortStoreIdentity {
    /// Port imposes no single-store pairing requirement (filesystem, SQLite,
    /// or test doubles).
    Any,
    /// Port is owned by one store instance identified by its runtime UUID
    /// (such as a `PgStore` or components split via `PgStore::into_dyn_journal`).
    Owned(uuid::Uuid),
    /// An HTTP client and its clones share one table of route fences.
    Http(uuid::Uuid),
    /// Standalone PostgreSQL handle opened outside a `PgStore`, refused when
    /// composed into a [`super::Journal`] or used in a fenced append.
    Standalone,
}

impl PortStoreIdentity {
    /// HTTP supports separate clients for reads, projections and proxying.
    /// Only a fenced append requires its log and coordinator to share a client.
    /// PostgreSQL requires one owner even at journal or server construction.
    #[doc(hidden)]
    pub fn check_composition(
        event_log: Self,
        projections: Self,
        coordination: Self,
    ) -> Result<(), StoreError> {
        let owner = |id| match id {
            Self::Http(_) => Self::Any,
            Self::Owned(_) | Self::Standalone | Self::Any => id,
        };
        check_port_topology(owner(event_log), owner(projections), owner(coordination))
    }
}

/// Verify that an [`super::EventLog`], [`super::ProjectionStore`], and [`super::CoordinationStore`]
/// form a supported fence topology (decision 0156, 2026-12-15 ruling).
pub fn check_port_topology(
    event_log: PortStoreIdentity,
    projections: PortStoreIdentity,
    coordination: PortStoreIdentity,
) -> Result<(), StoreError> {
    match (event_log, projections, coordination) {
        (PortStoreIdentity::Any, PortStoreIdentity::Any, PortStoreIdentity::Any) => Ok(()),
        (PortStoreIdentity::Owned(a), PortStoreIdentity::Owned(b), PortStoreIdentity::Owned(c))
        | (PortStoreIdentity::Http(a), PortStoreIdentity::Http(b), PortStoreIdentity::Http(c))
            if a == b && b == c =>
        {
            Ok(())
        }
        _ => Err(crate::TopologyRefusal::MixedStoreHandles.into()),
    }
}
