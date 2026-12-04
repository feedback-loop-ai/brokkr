//! Hands-transport completeness check for the engine's MCP set, moved out
//! of `mcp.rs` because its parent stands at the production file ceiling.

use super::super::descriptor::{self, McpCarrier};
use super::super::grammar::{self, Command};

/// The first part of the box's whole transport that the typed hands
/// `hands` do not carry at `provider` (rebuild unit 13-fix-c, R1): strict
/// MCP and the MCP document for Claude and LaneTally, whose include
/// restriction and workspace allowance the composer writes itself; the
/// sandbox class and the server's three bindings for Codex, the class
/// carried by `--sandbox` or by the engine's permission profile bound to
/// `bound` (U9c1; operator ruling 4 of 2026-10-23).
pub(crate) fn untransported(
    provider: &str,
    hands: &Command,
    bound: grammar::Bound<'_>,
) -> Option<&'static str> {
    let named = |name: &str| hands.nodes.iter().any(|node| node.name() == name);
    let profiled = || matches!(grammar::profile(hands, bound), Ok(Some(_)));
    let bound = |part: &str| {
        let key = format!("mcp_servers.{}.{part}", crate::hands_data::SERVER_NAME);
        hands
            .nodes
            .iter()
            .filter(|node| node.name() == "--config")
            .flat_map(|node| &node.values)
            .any(|value| grammar::config_key(value) == key)
    };
    let owed: Vec<(bool, &'static str)> = match descriptor::mcp_carrier(provider) {
        McpCarrier::ClaudeDocument => vec![
            (
                named("--strict-mcp-config"),
                "strict MCP configuration ('--strict-mcp-config')",
            ),
            (named("--mcp-config"), "MCP document ('--mcp-config')"),
        ],
        McpCarrier::CodexConfig => vec![
            (
                named("--sandbox") || profiled(),
                "sandbox class ('--sandbox' or the engine's permission profile)",
            ),
            (
                bound("command"),
                "server command binding ('mcp_servers.brokkr.command')",
            ),
            (
                bound("args"),
                "server arguments binding ('mcp_servers.brokkr.args')",
            ),
            (
                bound("default_tools_approval_mode"),
                "server approval binding ('mcp_servers.brokkr.default_tools_approval_mode')",
            ),
        ],
        McpCarrier::DshOverlay | McpCarrier::OutOfBand => Vec::new(),
    };
    owed.into_iter()
        .find(|(present, _)| !present)
        .map(|(_, what)| what)
}
