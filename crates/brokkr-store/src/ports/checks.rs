//! Lock-proof refusal types and transaction-check enums for storage ports.

use std::collections::BTreeSet;

use crate::StoreError;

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

/// Owning store instance identity carried by storage ports whose route fencing
/// requires all three journal components to belong to one store instance
/// (decision 0156, 2026-12-15 ruling).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortStoreIdentity {
    /// Port imposes no single-store pairing requirement (filesystem, SQLite,
    /// HTTP, or test doubles).
    Any,
    /// Port is owned by one store instance identified by its runtime UUID
    /// (such as a `PgStore` or components split via `PgStore::into_dyn_journal`).
    Owned(uuid::Uuid),
    /// Standalone PostgreSQL handle opened outside a `PgStore`, refused when
    /// composed into a [`super::Journal`] or used in a fenced append.
    Standalone,
}

/// Verify that an [`super::EventLog`], [`super::ProjectionStore`], and [`super::CoordinationStore`]
/// form a supported topology (decision 0156, 2026-12-15 ruling).
pub fn check_port_topology(
    event_log: PortStoreIdentity,
    projections: PortStoreIdentity,
    coordination: PortStoreIdentity,
) -> Result<(), StoreError> {
    match (event_log, projections, coordination) {
        (PortStoreIdentity::Any, PortStoreIdentity::Any, PortStoreIdentity::Any) => Ok(()),
        (PortStoreIdentity::Owned(a), PortStoreIdentity::Owned(b), PortStoreIdentity::Owned(c))
            if a == b && b == c =>
        {
            Ok(())
        }
        _ => Err(crate::TopologyRefusal::MixedStoreHandles.into()),
    }
}
