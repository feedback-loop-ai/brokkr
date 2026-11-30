//! What the engine writes into a boxed seat's driver input beside its hands:
//! the provider's tool-discovery notice and the access the office declares.

use serde_json::{json, Value};

/// The driver-input key the engine marks a boxed site's hands access under,
/// `read-only` or `writes`, beside its `hands` marker: a spawn-time fact of
/// the site, written by the engine alone from the office's declaration
/// (#896 round 2).
pub const ACCESS: &str = "seat_access";

/// The longest tool identifier a hands notice may carry, in ASCII bytes.
pub const TOOL_IDENTIFIER_LIMIT: usize = 128;

/// A provider's hands-discovery declaration (decision 0069): the
/// two tool identifiers a boxed seat needs when its harness may defer MCP
/// tools behind a search tool — the workspace tool, and the tool that
/// loads it. Exactly two names and nothing else: no prose, no template,
/// no switch, so no other adapter value can reach a prompt through it.
/// The adapter owns the names, the engine decides which seat hears them,
/// and the driver's `render_prompt` owns the words around them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandsNotice {
    workspace_tool: String,
    discovery_tool: String,
}

impl HandsNotice {
    /// The only two members, in the order a refusal names them.
    pub const MEMBERS: [&'static str; 2] = ["workspace_tool", "discovery_tool"];

    /// Read a declaration, refusing every other shape with the rule it
    /// broke. The caller supplies the provider and field context.
    pub fn parse(value: &Value) -> Result<HandsNotice, String> {
        let Some(object) = value.as_object() else {
            return Err(
                "must be an object with exactly 'workspace_tool' and 'discovery_tool'".into(),
            );
        };
        if let Some(key) = object
            .keys()
            .find(|key| !HandsNotice::MEMBERS.contains(&key.as_str()))
        {
            return Err(format!(
                "has unknown member '{key}'; only 'workspace_tool' and 'discovery_tool' are allowed"
            ));
        }
        let member = |name: &str| -> Result<String, String> {
            match object.get(name) {
                None => Err(format!("is missing '{name}'")),
                Some(Value::String(text)) => {
                    tool_identifier(text).map_err(|rule| format!("'{name}' {rule}"))?;
                    Ok(text.clone())
                }
                Some(_) => Err(format!("'{name}' must be a string")),
            }
        };
        Ok(HandsNotice {
            workspace_tool: member("workspace_tool")?,
            discovery_tool: member("discovery_tool")?,
        })
    }

    pub fn workspace_tool(&self) -> &str {
        &self.workspace_tool
    }

    pub fn discovery_tool(&self) -> &str {
        &self.discovery_tool
    }

    /// The private carrier the engine writes into a driver's input.
    pub fn to_value(&self) -> Value {
        json!({
            "workspace_tool": self.workspace_tool,
            "discovery_tool": self.discovery_tool,
        })
    }
}

/// A tool identifier: 1 to [`TOOL_IDENTIFIER_LIMIT`] ASCII bytes matching
/// `^[A-Za-z_][A-Za-z0-9_]*$`. A byte check, not a pattern engine.
pub(crate) fn tool_identifier(text: &str) -> Result<(), String> {
    if text.is_empty() || text.len() > TOOL_IDENTIFIER_LIMIT {
        return Err(format!(
            "must be 1 to {TOOL_IDENTIFIER_LIMIT} ASCII bytes; it is {} bytes",
            text.len()
        ));
    }
    let bytes = text.as_bytes();
    let head = bytes[0].is_ascii_alphabetic() || bytes[0] == b'_';
    let tail = bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
    if !(head && tail) {
        return Err("must match ^[A-Za-z_][A-Za-z0-9_]*$".into());
    }
    Ok(())
}
