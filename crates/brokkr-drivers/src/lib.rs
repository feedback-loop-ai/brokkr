//! The built-in `forge-driver/v1` drivers (decision 0129): the code that
//! serves a harness. `brokkr-protocol` holds the wire, the process
//! transport, the capability grammar and the pure adapter data the engine
//! reads, and, until `brokkr-hands` is cut, the sandbox; this crate reads it
//! and it never reads this crate.

pub mod adapters;
pub mod dsh_sandbox;
pub mod fake;
pub mod oneshot;
pub mod overrides;
pub mod probe;
mod served_home;
mod transcript;

// What the drivers read of the crate below, named once at this root, so a
// module spells `crate::hands` as it did inside `brokkr-protocol` and slice
// three re-points the hands' names to `brokkr-hands` here alone.
use brokkr_protocol::{
    adapter_data, hands, native_controls, object, process, secret, zstd, AttemptOutcome, Body,
    DeclaredTranscriptKind, DriverMessage, InvalidDeclaredRootSessionKind,
    InvalidDeclaredTranscriptKind, Message, PreSessionRefusal, Probe, RefusalClass, ResultStatus,
    REFUSAL_WORDS_LIMIT,
};
#[cfg(test)]
use brokkr_protocol::{driver_kind, EngineMessage};

#[cfg(test)]
mod fixtures_tests;
#[cfg(test)]
mod path_writes_tests;

// The binary's one environment guard (#357).
#[cfg(test)]
#[path = "../../../tests/support/env_guard.rs"]
mod env_guard;

// The one script installer no test descriptor wrote (#255).
#[cfg(test)]
#[path = "../../../tests/support/executable.rs"]
mod executable;
