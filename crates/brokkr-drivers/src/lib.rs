//! The built-in `forge-driver/v1` drivers (decision 0132): the code that
//! serves a harness. `brokkr-protocol` holds the wire, the process
//! transport, the capability grammar and the pure adapter data the engine
//! reads, and `brokkr-hands` the sandbox; this crate reads both and neither
//! reads this crate.

pub mod adapters;
pub(crate) mod drivers;
pub use adapters::qoder::auth_bindings as qoder_auth_bindings;
pub use drivers::grok::serve_grok_gate;
pub mod dsh_sandbox;
pub mod fake;
pub mod oneshot;
pub mod overrides;
pub mod probe;
pub mod services;
use services::DriverServices;
mod served_home;
mod transcript;

// What the drivers read of the crates below, named once at this root, so a
// module spells `crate::hands` as it did inside `brokkr-protocol`.
use brokkr_hands::{hands, secret};
use brokkr_protocol::{
    adapter_data, native_controls, object, process, zstd, AttemptOutcome, Body,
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
