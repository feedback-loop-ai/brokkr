//! A name the hands once held and no longer do, kept for the crates.io
//! consumers that call it, until the release that removes it (decision 0129
//! slice one, #348).
//!
//! The hands once held the MCP document builder, so `hands::mcp_config`
//! was a hands function; it is `native_controls::mcp_config` now, and this
//! forwards to it. The forward is the one edge from the hands side into
//! `native_controls`, one way: `brokkr-protocol` reads nothing of the
//! hands (decision 0129 ruling 9), so as `brokkr-hands`' it is an edge to
//! the crate below. `module_layers_tests` allows it by this file and this
//! line alone. Release 0.17.0 removes the function and this file with it.

use std::path::Path;

use serde_json::Value;

use super::{HandsSpec, Sealed};

/// The MCP config a harness is handed to reach this server alone.
#[deprecated(
    since = "0.16.2",
    note = "call `mcp_config` in the `native_controls` module instead; this name is removed in 0.17.0"
)]
pub fn mcp_config(
    brokkr: &Path,
    workdir: &Path,
    artifacts: &Path,
    sealed: &Sealed,
    spec: &HandsSpec,
) -> Value {
    crate::native_controls::mcp_config(brokkr, workdir, artifacts, sealed, spec)
}

#[cfg(test)]
mod tests;
