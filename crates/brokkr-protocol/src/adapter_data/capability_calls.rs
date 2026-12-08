//! One harness tool call as typed data (decision 0065 slice two, CC1 and
//! CC2): its whole tool identity and the harness's own call id.
//!
//! This module is the one home of the observation type and its wire
//! encoding (design D9). The adapters read calls into it from harness
//! events, and the engine's private wire edge decodes the same type, from
//! the same encoding, under [`OBSERVATION_KEY`]. Every engine consumer is
//! installed (U4b, U4e and U4f), so each row a call lowers to carries its
//! observation beside the `tool` the row has always shown (U4f2). The
//! engine takes the observation off before any append and alone writes
//! the call's public attribution; the store never sees it.

use serde::{Deserialize, Serialize};

/// The private checkpoint key an observation rides under from the driver
/// to the engine, which consumes it before any append. The store never
/// admits it.
pub const OBSERVATION_KEY: &str = "observation";

/// The telemetry format that reported a call. Lanetally's wrapper speaks
/// Claude's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Agy,
    Claude,
    Codex,
    Dsh,
}

/// What a call's telemetry says it called, encoded with its variant under
/// `kind`.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Tool {
    /// A tool the harness named, whole: Claude's and dsh's `name`, or the
    /// item type of any Codex item that is not an MCP call. An empty name
    /// is kept as reported; what it identifies is the consumer's question.
    Named { name: String },
    /// An MCP call, by the server and tool its telemetry names.
    Mcp { server: String, tool: String },
    /// An MCP call whose telemetry does not identify its server and tool
    /// (CC2's typed limitation). `reported` is the harness's own text for
    /// it, from which no server or tool is guessed.
    McpUnidentified { reported: String },
    /// The event names no tool at all.
    Missing,
}

/// One tool call, as its harness measured it. Only the adapters read one
/// from a harness event; any other crate decodes one from its encoding.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub format: Format,
    /// The harness's own id for the call: agy's `<conversation_id>:<step_index>`,
    /// Claude's `toolu_*`, Codex's `item_N`, dsh's `callId`. `None` (encoded
    /// `null`) when the event carries none.
    pub call: Option<String>,
    pub tool: Tool,
}
