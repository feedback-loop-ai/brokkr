//! The deterministic heart of the engine. No I/O, no clock reads, no
//! randomness, no process execution (decision 0003, constitutional
//! boundary 1). Given the same journal and pinned bundle, fold and
//! evaluate always return the same state and ruling.

#![forbid(unsafe_code)]

pub mod agents_md;
pub mod approval;
pub mod canonical;
pub mod chain;
pub mod crew;
pub mod decision;
pub mod dispatch;
pub mod egress;
pub mod ending;
pub mod entry;
pub mod envelope;
pub mod event_index;
pub mod findings;
pub mod fold;
pub mod gate_moved_head;
pub mod gate_read;
pub mod keep_refs;
pub mod page;
pub mod park;
mod payload;
pub mod policy;
pub mod realms;
pub mod replay;
pub mod residual;
pub mod seat;
pub mod shape;
pub mod stamp;
pub mod summary;
pub mod work_order;
pub mod worktree;

pub use envelope::{EventEnvelope, EventType};
pub use fold::{fold, Cursor, FoldError, RunState, Status};
pub use keep_refs::cited_shas;
pub use park::{CauseRead, FailureClass, ParkCause, ParkCauseError, ProviderLimitRefusal};
pub use payload::{
    accepted_command, operator_command, provider_refusal, provider_waits, succeeded_effect, Held,
    ProbeAnswer, ProviderRefusal, ProviderRefusalError, ProviderWait, ProviderWaitError,
    RefusalCause,
};
pub use policy::{Machine, Outcome, PolicyError};

// The workspace's shared test support names this crate as every other
// crate's tests do (#357).
#[cfg(test)]
extern crate self as brokkr_core;
#[cfg(test)]
#[path = "../tests/committed_journals.rs"]
mod committed_journals;
#[cfg(test)]
#[path = "../../../tests/support/contract_lifecycle.rs"]
mod contract_lifecycle;
#[cfg(test)]
#[path = "../../../tests/support/envelope.rs"]
mod envelope_builder;
#[cfg(test)]
#[path = "../../../tests/support/recipe_authoring.rs"]
mod recipe_authoring;
#[cfg(test)]
#[path = "../../../tests/support/run_state.rs"]
mod run_state;

#[cfg(test)]
#[path = "../../../tests/support/entry_records.rs"]
mod entry_records;
