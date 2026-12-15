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
