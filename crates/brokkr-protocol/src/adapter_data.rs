//! The pure data about the built-in adapters and their transcripts that the
//! lower layers and the engine read (decision 0132 ruling 8): the adapter
//! kinds, the route each serves on and the serving shapes; the hands notice
//! and the access carrier; the strict-MCP cause and the harness
//! authentication declaration; the route-credential delivery rule and the
//! server set sealed serving inputs declare; the tool-call observation and
//! the transcript kinds. Nothing here launches a harness or reads its output.
//! `brokkr-drivers`' `adapters` does that, reads these, and re-exports the
//! names its callers use, as the crate root does the transcript kinds.

mod capability_calls;
mod cold_command;
mod kind;
mod mcp;
mod notice;
mod route;
mod route_credential;
mod serving_shape;
pub(crate) mod transcript_kind;

pub use capability_calls::{Format, Observation, Tool, OBSERVATION_KEY};
pub use cold_command::ColdCommand;
pub use kind::AdapterKind;
pub use mcp::{harness_auth, HarnessAuthError, StrictCause};
pub use notice::{tool_identifier, HandsNotice, ACCESS, TOOL_IDENTIFIER_LIMIT};
pub(crate) use route::route_form;
pub use route::{dsh_route, split_route};
pub use route_credential::{
    route_credential_delivery, sealed_servers, NotDeliveredReason, RouteCredentialDelivery,
    ROUTE_CREDENTIAL,
};
pub use serving_shape::ServingShape;
pub use transcript_kind::{driver_kind, driver_kinds, Kind as TranscriptKind};

/// The one execution standing at which Antigravity CLI's conversation
/// rejoin was measured (decision 0075 level 2, #1227 slice 3): unboxed,
/// with no hands. Owned here in pure data so both `brokkr-runtime` and
/// `brokkr-drivers` read one source.
pub const AGY_REJOIN_STANDING: (&str, &str) = (brokkr_core::realms::NOT_APPLICABLE, "none");

/// Claude's session selectors that stand alone, taking no value. The Claude
/// launch refuses them beside the ones that take one, and the capability
/// grammar reads a switch among them as a selector too (rebuild unit 13,
/// review F4).
pub const CLAUDE_SELECTORS_BARE: [&str; 8] = [
    "-c",
    "--continue",
    "--fork-session",
    "--bg",
    "--background",
    "--cloud",
    "-w",
    "--worktree",
];
