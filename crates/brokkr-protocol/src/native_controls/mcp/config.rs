//! The MCP config a harness is handed to reach the hands server alone. It
//! lives with the builder it calls, so `hands` imports nothing of
//! `native_controls` (decision 0132 ruling 7, slice one).

use std::path::Path;

use serde_json::Value;

use super::Transport;
use crate::hands_data::{HandsSpec, Sealed};

/// The MCP config a harness is handed to reach the hands server alone: one
/// entry, `brokkr`, running this very binary, as the engine's one MCP
/// builder writes it (decision 0065 slice two, U7a).
pub fn mcp_config(
    brokkr: &Path,
    workdir: &Path,
    artifacts: &Path,
    sealed: &Sealed,
    spec: &HandsSpec,
) -> Value {
    let transport = Transport {
        brokkr,
        workdir,
        artifacts,
        sealed,
        spec,
    };
    transport.document()
}
