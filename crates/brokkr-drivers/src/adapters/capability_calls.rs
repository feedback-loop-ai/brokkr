//! One harness tool call, read at the edge (decision 0065 slice two, CC1
//! and CC2): its whole tool identity and the harness's own call id, typed
//! once from the event before anything is clamped for display.
//!
//! The observation type and its wire encoding are pure data the engine
//! decodes too, so they live below the drivers (decision 0132 ruling 8) and
//! keep their public names here. This module reads calls into them from the
//! harness events and lowers each onto its row.

use serde_json::Value;

use super::row::Row;
pub use crate::adapter_data::{Format, Observation, Tool, OBSERVATION_KEY};

/// The longest tool name a legacy row shows, in characters.
const SHOWN_CHARS: usize = 80;

/// How Claude and dsh name an MCP tool, as U0 measured both:
/// `mcp__<server>__<tool>`.
pub(super) const MCP_PREFIX: &str = "mcp__";
pub(super) const MCP_SEPARATOR: &str = "__";

/// Codex's item type for an MCP call. It is a category, never a tool name:
/// the server and tool ride beside it on the item.
const CODEX_MCP_ITEM: &str = "mcp_tool_call";

/// One `tool_use` block of a Claude `assistant` message.
pub(super) fn read_claude(block: &Row<'_>) -> Observation {
    Observation {
        format: Format::Claude,
        call: block.text("/id"),
        tool: block.tool("/name"),
    }
}

/// One Codex `item.started` or `item.completed` event. The pair shares
/// its item id; counting it once is not this reading's to decide.
pub(super) fn read_codex(event: &Row<'_>) -> Observation {
    let tool = if codex_item_is(event, CODEX_MCP_ITEM) {
        match (event.text("/item/server"), event.text("/item/tool")) {
            (Some(server), Some(tool)) if !server.is_empty() && !tool.is_empty() => {
                Tool::Mcp { server, tool }
            }
            _ => Tool::McpUnidentified {
                reported: event.text(CODEX_ITEM_TYPE).unwrap_or_default(),
            },
        }
    } else {
        match event.text(CODEX_ITEM_TYPE) {
            Some(name) => Tool::Named { name },
            None => Tool::Missing,
        }
    };
    Observation {
        format: Format::Codex,
        call: event.text("/item/id"),
        tool,
    }
}

/// `row` carrying `call`, shown as Codex's item type.
pub(super) fn onto_codex_row(call: Observation, event: &Row<'_>, row: Value) -> Value {
    let shown = event
        .text(CODEX_ITEM_TYPE)
        .unwrap_or_else(|| "unknown".into());
    with_tool(call, row, Some(shown.chars().take(SHOWN_CHARS).collect()))
}

/// One agy `step_update` tool call: its whole tool name and its measured
/// `(conversation_id, step_index)` pair, or `None` when either side is absent
/// or not of the measured shape (CC1).
pub(super) fn read_agy(
    conversation_id: Option<&str>,
    step_index: Option<u64>,
    tool_name: &str,
) -> Observation {
    let call = conversation_id
        .filter(|id| brokkr_core::seat::is_agy_uuid(id))
        .zip(step_index)
        .map(|(id, index)| format!("{id}:{index}"));
    Observation {
        format: Format::Agy,
        call,
        tool: Tool::Named {
            name: tool_name.to_string(),
        },
    }
}

/// One dsh transcript `tool/call` event.
pub(super) fn read_dsh(event: &Row<'_>) -> Observation {
    Observation {
        format: Format::Dsh,
        call: event.text("/data/callId"),
        tool: event.tool("/data/name"),
    }
}

/// The tool display for Claude and dsh, clamped separately from the
/// full observation sent to the engine.
pub(super) fn shown_tool(call: &Observation) -> Option<String> {
    let shown = match &call.tool {
        Tool::Named { name } if name.is_empty() => return None,
        Tool::Missing => return None,
        Tool::Named { name } => name.clone(),
        Tool::McpUnidentified { reported } => reported.clone(),
        Tool::Mcp { server, tool } => format!("{MCP_PREFIX}{server}{MCP_SEPARATOR}{tool}"),
    };
    Some(shown.chars().take(SHOWN_CHARS).collect())
}

/// `row`, the object this call's event lowers to, carrying the call:
/// the `tool` [`shown_tool`] shows, where it shows one, and the
/// observation itself under [`OBSERVATION_KEY`], whole and unclamped,
/// for the engine to consume before any append (U4f2).
pub(super) fn onto_row(call: Observation, row: Value) -> Value {
    let shown = shown_tool(&call);
    with_tool(call, row, shown)
}

fn with_tool(call: Observation, mut row: Value, shown: Option<String>) -> Value {
    if let Some(tool) = shown {
        row["tool"] = Value::String(tool);
    }
    row[OBSERVATION_KEY] = serde_json::to_value(call).expect("an observation encodes");
    row
}

const CODEX_ITEM_TYPE: &str = "/item/type";

/// Compare the Codex item category before masking its displayed spelling.
pub(crate) fn codex_item_is(event: &Row<'_>, kind: &str) -> bool {
    event.is(CODEX_ITEM_TYPE, kind)
}

#[cfg(test)]
mod tests;
