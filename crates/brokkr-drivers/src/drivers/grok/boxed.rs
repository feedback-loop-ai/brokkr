//! Grok Build level 3 boxed hands: the two-tool gateway surface (`search_tool`
//! and `use_tool`), per-run `--agent` MCP carriage, and fail-closed session
//! verification of `events.jsonl` and `tool_definitions.json` (decision 0184).

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path},
};

use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use super::{
    tools::{AdmittedTool, ToolKind, WireForm, FUNCTION_ERROR_OUTCOME, TOOL_ERROR_OUTCOME},
    wire::{self, opt, req, FieldSchema, Object, Schema},
};
use crate::hands::{SERVER_NAME, TOOL_NAME};

pub(super) const SEARCH_TOOL: &str = "search_tool";
pub(super) const USE_TOOL: &str = "use_tool";
pub(super) const GATEWAY_TOOLS: &str = "search_tool,use_tool";
pub(super) const AGENT_FILE: &str = "engine-agent.md";
pub(super) const EVENTS_FILE: &str = "events.jsonl";
pub(super) const TOOL_DEFS_FILE: &str = "tool_definitions.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ToolSurface {
    Native,
    Boxed {
        server: &'static str,
        tool: &'static str,
    },
}

impl ToolSurface {
    pub(super) const fn boxed_default() -> Self {
        Self::Boxed {
            server: SERVER_NAME,
            tool: TOOL_NAME,
        }
    }

    pub(super) fn qualified_tool(server: &str, tool: &str) -> String {
        format!("{server}__{tool}")
    }
}

pub(super) fn allow_rule(server: &str) -> String {
    format!("MCPTool({server}__*)")
}

pub(super) fn agent_markdown(server: &str, command: &str, args: &[String]) -> String {
    let command = serde_json::to_string(command).expect("agent command serializes");
    let args = serde_json::to_string(args).expect("agent args serialize");
    [
        "---",
        "name: brokkr-engine",
        "description: Brokkr boxed hands agent with the engine MCP server.",
        "mcpServers:",
        &format!("  - name: {server}"),
        &format!("    command: {command}"),
        &format!("    args: {args}"),
        "    env: []",
        "---",
        "",
        "Use the engine workspace MCP server through `search_tool` and `use_tool`.",
        "",
    ]
    .join("\n")
}

const NULLABLE_UINT: Schema = Schema::OneOf(&[&Schema::Uint, &Schema::Null]);
const TOOL_INPUT_VALUE: Schema = Schema::OneOf(&[&Schema::Str, &Schema::Uint]);
const TOOL_INPUT_SCHEMA: Schema = Schema::Map(&TOOL_INPUT_VALUE);

pub(super) const SEARCH_TOOL_ARGS: &[FieldSchema] =
    &[req!("query", &Schema::Str), opt!("limit", &NULLABLE_UINT)];
pub(super) const USE_TOOL_ARGS: &[FieldSchema] = &[
    req!("tool_name", &Schema::Str),
    req!("tool_input", &TOOL_INPUT_SCHEMA),
];

const SEARCH_TOOL_SUCCESS_SCHEMA: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("result_count", &Schema::Uint),
    req!("content", &Schema::Str),
]);
const SEARCH_TOOL_SUCCESS_OUTCOME: Schema =
    Schema::Object(&[req!("success", &SEARCH_TOOL_SUCCESS_SCHEMA)]);
const SEARCH_TOOL_RESULT_SCHEMA: Schema =
    Schema::OneOf(&[&SEARCH_TOOL_SUCCESS_OUTCOME, &TOOL_ERROR_OUTCOME]);

const MCP_OUTPUT_SCHEMA: Schema = Schema::Object(&[req!("OkayOutput", &Schema::Str)]);
const MCP_SUCCESS_SCHEMA: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("tool_name", &Schema::Str),
    req!("server_name", &Schema::Str),
    req!("output", &MCP_OUTPUT_SCHEMA),
]);
const MCP_SUCCESS_OUTCOME: Schema = Schema::Object(&[req!("success", &MCP_SUCCESS_SCHEMA)]);
const USE_TOOL_RESULT_SCHEMA: Schema =
    Schema::OneOf(&[&MCP_SUCCESS_OUTCOME, &FUNCTION_ERROR_OUTCOME]);

pub(super) const BOXED_TOOLS: &[AdmittedTool] = &[
    AdmittedTool {
        name: SEARCH_TOOL,
        kind: ToolKind::SearchTool,
        hook_args: SEARCH_TOOL_ARGS,
        stream_args: SEARCH_TOOL_ARGS,
        wire: WireForm::Function,
        result: SEARCH_TOOL_RESULT_SCHEMA,
    },
    AdmittedTool {
        name: USE_TOOL,
        kind: ToolKind::UseTool,
        hook_args: USE_TOOL_ARGS,
        stream_args: USE_TOOL_ARGS,
        wire: WireForm::Function,
        result: USE_TOOL_RESULT_SCHEMA,
    },
];

pub(super) fn check_completed_result(
    kind: ToolKind,
    surface: ToolSurface,
    result_object: &Object<'_>,
) -> Result<(), wire::Error> {
    let ToolSurface::Boxed { server, tool } = surface else {
        return Ok(());
    };
    let Some(success) = result_object.read_object("success") else {
        return Ok(());
    };
    let tag: String = success.read_opt("type").unwrap_or_default();
    let valid = if matches!(kind, ToolKind::SearchTool) {
        tag == "SearchTool"
    } else {
        let s: String = success.read_opt("server_name").unwrap_or_default();
        let t: String = success.read_opt("tool_name").unwrap_or_default();
        tag == "MCP" && s == server && t == tool
    };
    valid.then_some(()).ok_or(wire::Error::Value)
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("grok boxed session events could not be verified: {0}")]
    Events(#[source] io::Error),
    #[error("grok boxed MCP server '{server}' failed to start")]
    McpServerFailed { server: String },
    #[error("grok boxed MCP server '{expected}' did not connect cleanly")]
    McpNotConnected { expected: &'static str },
    #[error("grok boxed MCP isolation violated: {detail}")]
    McpIsolation { detail: String },
    #[error("grok boxed tool definitions could not be verified: {0}")]
    ToolDefinitions(#[source] io::Error),
    #[error("grok boxed offered tools [{observed}] must be exactly [search_tool, use_tool]")]
    OfferedTools { observed: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EventsProof {
    pub(super) bytes_len: usize,
    pub(super) sha256: String,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct EventsPrefix<'a> {
    pub(super) bytes_len: usize,
    pub(super) sha256: &'a str,
}

impl EventsPrefix<'_> {
    // Hash exactly the previously verified bytes. Leave the reader at the
    // first new event so an old connection cannot satisfy a later turn.
    fn consume(self, events: &mut BufReader<File>, digest: &mut Sha256) -> io::Result<()> {
        let len = self.bytes_len as u64;
        if io::copy(&mut events.take(len), digest)? != len
            || hex::encode(digest.clone().finalize()) != self.sha256
        {
            return Err(io::Error::other("altered pre-turn events"));
        }
        Ok(())
    }

    pub(super) fn verify_offer(self, session_dir: &Path) -> io::Result<()> {
        let mut events = BufReader::new(canonical_session_file(session_dir, EVENTS_FILE)?);
        self.consume(&mut events, &mut Sha256::new())?;
        if !events.fill_buf()?.is_empty() {
            return Err(io::Error::other("unverified events after the kept turn"));
        }
        Ok(())
    }
}

pub(super) fn verify_session(
    session_dir: &Path,
    expected_server: &'static str,
    expected_tool: &'static str,
    pre: Option<EventsPrefix<'_>>,
) -> Result<EventsProof, Error> {
    let mut events =
        BufReader::new(canonical_session_file(session_dir, EVENTS_FILE).map_err(Error::Events)?);
    let mut digest = Sha256::new();
    if let Some(prefix) = pre {
        prefix
            .consume(&mut events, &mut digest)
            .map_err(Error::Events)?;
    }
    // An empty tail necessarily lacks both required MCP events, as exercised
    // by boxed_rejoin_retracts_on_bad_tail_prefix_or_tools.
    let appended = check_events(&mut events, expected_server, expected_tool, &mut digest)?;
    let mut defs =
        canonical_session_file(session_dir, TOOL_DEFS_FILE).map_err(Error::ToolDefinitions)?;
    check_tool_definitions(&mut defs)?;
    Ok(EventsProof {
        bytes_len: pre.map_or(0, |p| p.bytes_len) + appended,
        sha256: hex::encode(digest.finalize()),
    })
}

pub(super) fn canonical_session_file(session_dir: &Path, name: &str) -> io::Result<File> {
    let dir = fs::canonicalize(session_dir)?;
    let mut parts = Path::new(name).components();
    if !matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) {
        return Err(io::Error::other("ambiguous or redirected session file"));
    }
    let target = dir.join(name);
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&target)
        .map_err(reject_symlink_leaf)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("ambiguous or redirected session file"));
    }
    Ok(file)
}

fn reject_symlink_leaf(error: io::Error) -> io::Error {
    if error.raw_os_error() == Some(libc::ELOOP) {
        io::Error::other("ambiguous or redirected session file")
    } else {
        error
    }
}

pub(super) fn check_tool_definitions(reader: &mut dyn Read) -> Result<(), Error> {
    let mut raw = String::new();
    reader
        .read_to_string(&mut raw)
        .map_err(Error::ToolDefinitions)?;
    let items: Vec<&RawValue> = serde_json::from_str(&raw)
        .map_err(io::Error::other)
        .map_err(Error::ToolDefinitions)?;
    let mut names = Vec::with_capacity(items.len());
    for item in items {
        let obj = Object::read(item.get())
            .map_err(io::Error::other)
            .map_err(Error::ToolDefinitions)?;
        let kind: String = obj
            .field("type")
            .map_err(io::Error::other)
            .map_err(Error::ToolDefinitions)?;
        if kind != "function" {
            return Err(Error::ToolDefinitions(io::Error::other(
                "tool definition type must be function",
            )));
        }
        let function = obj.read_object("function").ok_or_else(|| {
            Error::ToolDefinitions(io::Error::other("tool definition missing function object"))
        })?;
        let name: String = function
            .field("name")
            .map_err(io::Error::other)
            .map_err(Error::ToolDefinitions)?;
        names.push(name);
    }
    names.sort();
    if names != [SEARCH_TOOL, USE_TOOL] {
        return Err(Error::OfferedTools {
            observed: names.join(", "),
        });
    }
    Ok(())
}

struct McpEventState {
    connected: bool,
    init_ok: bool,
}

pub(super) fn check_events(
    events: &mut dyn BufRead,
    expected_server: &'static str,
    expected_tool: &'static str,
    digest: &mut Sha256,
) -> Result<usize, Error> {
    let mut state = McpEventState {
        connected: false,
        init_ok: false,
    };
    let mut bytes = 0;
    let mut line = String::new();
    loop {
        line.clear();
        let count = events.read_line(&mut line).map_err(Error::Events)?;
        if count == 0 {
            break;
        }
        bytes += count;
        digest.update(line.as_bytes());
        check_event_line(&line, expected_server, expected_tool, &mut state)?;
    }
    if !state.connected || !state.init_ok {
        return Err(Error::McpNotConnected {
            expected: expected_server,
        });
    }
    Ok(bytes)
}

fn check_event_line(
    line: &str,
    expected_server: &'static str,
    expected_tool: &'static str,
    state: &mut McpEventState,
) -> Result<(), Error> {
    let obj = Object::read(line)
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    let kind: String = obj
        .field("type")
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    match kind.as_str() {
        "mcp_server_failed" => {
            let server = obj
                .read_opt("server_name")
                .unwrap_or_else(|| "unknown".into());
            Err(Error::McpServerFailed { server })
        }
        "mcp_config_resolved" => check_resolved_servers(&obj, expected_server),
        "mcp_server_connected" => {
            check_connected_server(&obj, expected_server, expected_tool)?;
            state.connected = true;
            Ok(())
        }
        "mcp_init_completed" => {
            check_init_completed(&obj, expected_server)?;
            state.init_ok = true;
            Ok(())
        }
        _ => Ok(()),
    }
}

fn check_resolved_servers(obj: &Object<'_>, expected_server: &str) -> Result<(), Error> {
    let raw = obj
        .get("servers")
        .ok_or_else(|| Error::Events(io::Error::other("missing servers")))?;
    let servers: Vec<&RawValue> = serde_json::from_str(raw)
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    let [entry] = servers.as_slice() else {
        return Err(Error::McpIsolation {
            detail: format!("resolved {} servers, expected 1", servers.len()),
        });
    };
    let entry = Object::read(entry.get())
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    let name: String = entry
        .field("name")
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    if name != expected_server {
        return Err(Error::McpIsolation {
            detail: format!("resolved unexpected server '{name}'"),
        });
    }
    Ok(())
}

fn check_connected_server(
    obj: &Object<'_>,
    expected_server: &str,
    expected_tool: &str,
) -> Result<(), Error> {
    let name: String = obj
        .field("server_name")
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    if name != expected_server {
        return Err(Error::McpIsolation {
            detail: format!("unexpected connected server '{name}'"),
        });
    }
    let tools: Vec<String> = obj
        .field("tools")
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    if tools != [expected_tool] {
        return Err(Error::McpIsolation {
            detail: format!("server '{name}' offered unexpected tools"),
        });
    }
    Ok(())
}

fn check_init_completed(obj: &Object<'_>, expected_server: &str) -> Result<(), Error> {
    let failed: u64 = obj
        .field("failed")
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    let total: u64 = obj
        .field("total_servers")
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    let succeeded: u64 = obj
        .field("succeeded")
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    let auth_required: u64 = obj
        .field("auth_required")
        .map_err(io::Error::other)
        .map_err(Error::Events)?;
    if failed > 0 {
        let server = obj
            .read_opt::<Vec<String>>("failed_servers")
            .and_then(|list| list.into_iter().next())
            .unwrap_or_else(|| expected_server.into());
        return Err(Error::McpServerFailed { server });
    }
    if total != 1 || succeeded != 1 || auth_required != 0 {
        return Err(Error::McpIsolation {
            detail: format!(
                "mcp_init_completed reported total={total}, succeeded={succeeded}, auth_required={auth_required}"
            ),
        });
    }
    Ok(())
}
