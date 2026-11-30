//! The pure data about the built-in adapters and their transcripts that the
//! lower layers and the engine read (decision 0129 ruling 8): the adapter
//! kinds, the route each serves on and the serving shapes; the hands notice
//! and the access carrier; the strict-MCP cause and the harness
//! authentication declaration; the tool-call observation and the transcript
//! kinds. Nothing here launches a harness or reads its output. `adapters`
//! does that, reads these, and re-exports the public names, as the crate
//! root does the transcript kinds.

mod capability_calls;
mod kind;
mod mcp;
mod notice;
mod route;
mod serving_shape;
pub(crate) mod transcript_kind;

pub use capability_calls::{Format, Observation, Tool, OBSERVATION_KEY};
pub use kind::AdapterKind;
pub use mcp::{harness_auth, HarnessAuthError, StrictCause};
pub(crate) use notice::tool_identifier;
pub use notice::{HandsNotice, ACCESS, TOOL_IDENTIFIER_LIMIT};
pub use route::split_route;
pub(crate) use route::{dsh_route, route_form};
pub(crate) use serving_shape::ServingShape;
pub use transcript_kind::{driver_kind, driver_kinds};

/// Claude's session selectors that stand alone, taking no value. The Claude
/// launch refuses them beside the ones that take one, and the capability
/// grammar reads a switch among them as a selector too (rebuild unit 13,
/// review F4).
pub(crate) const CLAUDE_SELECTORS_BARE: [&str; 8] = [
    "-c",
    "--continue",
    "--fork-session",
    "--bg",
    "--background",
    "--cloud",
    "-w",
    "--worktree",
];
