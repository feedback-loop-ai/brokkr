//! The sandbox (decision 0132): the bubblewrap box behind the one boxed
//! `workspace` tool ([`hands`]), the sealed secret bindings ([`secret`]),
//! the capability broker's records ([`broker`]) and a session's tree
//! ([`tree`]). `brokkr-protocol` holds the wire, the process transport, the
//! capability grammar and the pure data of the hands the two read; this
//! crate reads it and it never reads this crate. `brokkr-drivers` reads
//! both.

pub mod broker;
pub mod egress;
pub mod hands;
pub mod protected;
pub mod secret;
pub mod tree;
pub mod turn;

// What the hands read of the crate below, named once at this root, so a
// module spells `crate::process` as it did inside `brokkr-protocol`.
use brokkr_protocol::{base64, bounded_line, hands_data, object, process};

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

// The one quiet probe of the boundary, shared with the CLI's suite.
#[cfg(all(test, target_os = "linux"))]
#[path = "../../../tests/support/namespace.rs"]
mod namespace;

// The one bounded fixture for a reaped pid (#430).
#[cfg(test)]
#[path = "../../../tests/support/reaped.rs"]
mod reaped;

// Shared Git fixtures: a signed repository, the poisoned commondir fixture
// and the partial-clone lazy-fetch fixture, each loaded once per crate.
#[cfg(test)]
#[path = "../../../tests/support/git_lazy_fetch_fixture.rs"]
mod git_lazy_fetch_fixture;
#[cfg(test)]
#[path = "../../../tests/support/git_signed_fixture.rs"]
mod git_signed_fixture;
