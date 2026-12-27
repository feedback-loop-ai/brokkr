//! The one-call executable hook, its tool allow-table and its literal shell grants.

use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::value::RawValue;

use crate::adapter_data::AdapterKind;

const GATE: &str = "--gate";
pub(super) const GRANTS_FLAG: &str = "--brokkr-shell-grants";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolClass {
    Shell,
    File,
    /// The session's own todo plan: the call opens no file and runs no program.
    Plan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ArgType {
    String,
    Integer,
    Boolean,
    Todos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ArgSpec {
    pub(super) name: &'static str,
    pub(super) kind: ArgType,
    pub(super) nullable: bool,
}

impl ArgSpec {
    pub(super) fn matches(self, value: &serde_json::Value) -> bool {
        if value.is_null() {
            return self.nullable;
        }
        match self.kind {
            ArgType::String => value.is_string(),
            ArgType::Integer => value.as_i64().is_some(),
            ArgType::Boolean => value.is_boolean(),
            ArgType::Todos => todo_count(value).is_some(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Todo {
    #[serde(rename = "text")]
    _text: String,
    #[serde(rename = "status")]
    _status: TodoStatus,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum TodoStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

/// The length of a todo list whose every item has the recorded shape.
pub(super) fn todo_count(value: &serde_json::Value) -> Option<usize> {
    let items = value.as_array()?;
    items
        .iter()
        .all(|item| item.is_object() && Todo::deserialize(item).is_ok())
        .then_some(items.len())
}

macro_rules! arg {
    ($name:expr, $kind:expr, $nullable:expr) => {
        ArgSpec {
            name: $name,
            kind: $kind,
            nullable: $nullable,
        }
    };
}

/// Recorded argument names, JSON types, and optional nullability per admitted
/// tool from Muse's tool schema (`requests-shared/tools.json`), shared by both
/// the gate and E1's audit.
pub(super) const BASH_ARGUMENTS: &[ArgSpec] = &[
    arg!("command", ArgType::String, false),
    arg!("description", ArgType::String, false),
    arg!("login", ArgType::Boolean, true),
    arg!("max_output_tokens", ArgType::Integer, true),
    arg!("sandbox_permissions", ArgType::String, true),
    arg!("shell", ArgType::String, true),
    arg!("timeout_ms", ArgType::Integer, true),
    arg!("tty", ArgType::Boolean, true),
    arg!("workdir", ArgType::String, true),
    arg!("yield_time_ms", ArgType::Integer, true),
];
pub(super) const READ_FILE_ARGUMENTS: &[ArgSpec] = &[
    arg!("limit", ArgType::Integer, true),
    arg!("offset", ArgType::Integer, true),
    arg!("path", ArgType::String, false),
];
pub(super) const WRITE_FILE_ARGUMENTS: &[ArgSpec] = &[
    arg!("content", ArgType::String, false),
    arg!("path", ArgType::String, false),
];
pub(super) const WRITE_TODOS_ARGUMENTS: &[ArgSpec] = &[arg!("todos", ArgType::Todos, false)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ToolSpec {
    pub(super) name: &'static str,
    pub(super) class: ToolClass,
    pub(super) arguments: &'static [ArgSpec],
}

impl ToolSpec {
    pub(super) fn argument(&self, name: &str) -> Option<ArgSpec> {
        self.arguments
            .iter()
            .copied()
            .find(|spec| spec.name == name)
    }
}

/// The one shared table of native Muse tools measured running in a level-one
/// untrusted seat (`bash`, `muse.bash`, `read_file`, `write_file`, and the
/// live-reported `write_todos`) and their recorded arguments. Any other tool
/// name (`muse.read_file`, `muse.write_file`, `muse.write_todos`, `search`,
/// `edit_file`, `monitor`, `workflow`, `bash_input`, `cron_*`, etc.) is denied
/// by the gate and refused by the post-turn audit if it ran; any other tool or
/// spelling is admitted only after it is measured.
pub(super) const ADMITTED_TOOLS: [ToolSpec; 5] = [
    ToolSpec {
        name: "bash",
        class: ToolClass::Shell,
        arguments: BASH_ARGUMENTS,
    },
    ToolSpec {
        name: "muse.bash",
        class: ToolClass::Shell,
        arguments: BASH_ARGUMENTS,
    },
    ToolSpec {
        name: "read_file",
        class: ToolClass::File,
        arguments: READ_FILE_ARGUMENTS,
    },
    ToolSpec {
        name: "write_file",
        class: ToolClass::File,
        arguments: WRITE_FILE_ARGUMENTS,
    },
    ToolSpec {
        name: "write_todos",
        class: ToolClass::Plan,
        arguments: WRITE_TODOS_ARGUMENTS,
    },
];

pub(super) fn tool_spec(name: &str) -> Option<&'static ToolSpec> {
    ADMITTED_TOOLS.iter().find(|spec| spec.name == name)
}

pub(super) fn classify_tool(name: &str) -> Option<ToolClass> {
    tool_spec(name).map(|spec| spec.class)
}

pub(super) fn tool_arguments(name: &str) -> Option<&'static [ArgSpec]> {
    tool_spec(name).map(|spec| spec.arguments)
}

pub(super) fn is_shell_tool(name: &str) -> bool {
    classify_tool(name) == Some(ToolClass::Shell)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hook {
    #[serde(rename = "cwd")]
    _cwd: String,
    hook_event_name: EventName,
    #[serde(rename = "model")]
    _model: String,
    #[serde(rename = "model_provider")]
    _model_provider: String,
    #[serde(rename = "permission_mode")]
    _permission_mode: String,
    session_id: String,
    tool_input: Box<RawValue>,
    tool_name: String,
    tool_use_id: String,
    #[serde(rename = "transcript_path")]
    _transcript_path: Option<()>,
    #[serde(rename = "turn_id")]
    _turn_id: String,
}

#[derive(Debug, Deserialize)]
enum EventName {
    PreToolUse,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum CommandField {
    #[default]
    Absent,
    Text(String),
    Invalid,
}

impl CommandField {
    pub(super) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text.as_str()),
            Self::Absent | Self::Invalid => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawCommand {
    Text(String),
    Other(serde::de::IgnoredAny),
}

fn present_command<'de, D: serde::Deserializer<'de>>(input: D) -> Result<CommandField, D::Error> {
    Ok(match RawCommand::deserialize(input)? {
        RawCommand::Text(text) => CommandField::Text(text),
        RawCommand::Other(_) => CommandField::Invalid,
    })
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawInt {
    Int(i64),
    Other(serde::de::IgnoredAny),
}

fn optional_int<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<i64>, D::Error> {
    Ok(match RawInt::deserialize(input)? {
        RawInt::Int(value) => Some(value),
        RawInt::Other(_) => None,
    })
}

fn optional_todos<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<usize>, D::Error> {
    serde_json::Value::deserialize(input).map(|value| todo_count(&value))
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(super) struct ShellInput {
    #[serde(default, deserialize_with = "present_command")]
    pub(super) command: CommandField,
    #[serde(default)]
    pub(super) path: Option<String>,
    #[serde(default)]
    pub(super) content: Option<String>,
    #[serde(default)]
    pub(super) workdir: Option<String>,
    #[serde(default, deserialize_with = "optional_int")]
    pub(super) offset: Option<i64>,
    #[serde(default, deserialize_with = "optional_int")]
    pub(super) limit: Option<i64>,
    /// How many todos the call lists.
    #[serde(default, deserialize_with = "optional_todos")]
    pub(super) todos: Option<usize>,
    #[serde(default)]
    login: Option<bool>,
    #[serde(default)]
    tty: Option<bool>,
    shell: Option<String>,
}

impl ShellInput {
    /// A login shell can execute startup files. A PTY admits later input
    /// through bash_input. Alternate shells have their own startup files.
    pub(super) fn plain(&self) -> bool {
        !self.login.unwrap_or(false)
            && !self.tty.unwrap_or(false)
            && self.shell.as_deref().is_none_or(|shell| shell == "bash")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Decision {
    Allow,
    Deny,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub(super) session: String,
    pub(super) call: String,
    pub(super) tool: String,
    pub(super) command: Option<String>,
    #[serde(default)]
    pub(super) path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) workdir: Option<String>,
    pub(super) decision: Decision,
}

#[derive(Serialize)]
struct Reply<'a> {
    #[serde(rename = "hookSpecificOutput")]
    hook_specific_output: ReplyBody<'a>,
}

#[derive(Serialize)]
struct ReplyBody<'a> {
    #[serde(rename = "hookEventName")]
    hook_event_name: &'static str,
    #[serde(rename = "permissionDecision")]
    permission_decision: Decision,
    #[serde(rename = "permissionDecisionReason")]
    permission_decision_reason: &'a str,
    #[serde(rename = "updatedInput", skip_serializing_if = "Option::is_none")]
    updated_input: Option<&'a RawValue>,
}

#[derive(Debug)]
pub(super) struct Grant(String);

impl Grant {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let prefix = text.strip_suffix(" *").unwrap_or(text);
        let valid = !prefix.is_empty()
            && prefix.split(' ').all(|word| {
                !word.is_empty()
                    && word
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            });
        valid.then(|| Self(prefix.into()))
    }

    fn covers(&self, command: &str) -> bool {
        let mut words = command.split_ascii_whitespace();
        self.0.split(' ').all(|word| words.next() == Some(word))
    }
}

/// A plain command consists of literal words and separating spaces or tabs.
/// Shell syntax and word expansion have no place in this vocabulary.
pub(super) fn allowed(command: &str, grants: &[Grant]) -> bool {
    command
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b" \t._/:=+,%@-".contains(&byte))
        && grants.iter().any(|grant| grant.covers(command))
}

pub(crate) fn dispatch(kind: AdapterKind, extra: &[String]) -> Option<io::Result<()>> {
    dispatch_io(
        kind,
        extra,
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
    )
}

fn dispatch_io(
    kind: AdapterKind,
    extra: &[String],
    input: &mut dyn Read,
    output: &mut dyn Write,
) -> Option<io::Result<()>> {
    if kind != AdapterKind::Muse {
        return None;
    }
    let rest = extra.split_first().filter(|(flag, _)| *flag == GATE)?.1;
    Some(match rest {
        [log, grants @ ..] => run(Path::new(log), grants, input, output),
        [] => write_reply(
            output,
            Decision::Deny,
            "brokkr gate: missing decision log",
            None,
        ),
    })
}

pub(super) fn run(
    log: &Path,
    grants: &[String],
    input: &mut dyn Read,
    output: &mut dyn Write,
) -> io::Result<()> {
    let Some(grants) = grants
        .iter()
        .map(|grant| Grant::parse(grant))
        .collect::<Option<Vec<_>>>()
    else {
        return write_reply(
            output,
            Decision::Deny,
            "brokkr gate: invalid grant configuration",
            None,
        );
    };
    let mut raw = Vec::new();
    let hook = input
        .read_to_end(&mut raw)
        .ok()
        .and_then(|_| super::wire::checked_json(&raw, super::wire::JsonSource::Decision).ok())
        .filter(|value| super::calls::validate_hook_input(value).is_ok())
        .and_then(|_| serde_json::from_slice::<Hook>(&raw).ok());
    let Some(hook) = hook else {
        return write_reply(
            output,
            Decision::Deny,
            "brokkr gate: unreadable hook event",
            None,
        );
    };
    let EventName::PreToolUse = hook.hook_event_name;
    let (decision, reason, command, path, workdir) = match parse_tool_input(hook.tool_input.get()) {
        Some((args, parsed)) => {
            let (decision, reason) = decide(&hook.tool_name, &args, &parsed, &grants);
            (
                decision,
                reason,
                parsed.command.as_str().map(str::to_owned),
                parsed.path,
                parsed.workdir,
            )
        }
        None => (
            Decision::Deny,
            "brokkr gate: unreadable tool input".into(),
            None,
            None,
            None,
        ),
    };
    let entry = Entry {
        session: hook.session_id,
        call: hook.tool_use_id,
        tool: hook.tool_name,
        command,
        path,
        workdir,
        decision,
    };
    if append_entry(log, &entry).is_err() {
        return write_reply(
            output,
            Decision::Deny,
            "brokkr gate: could not record decision",
            None,
        );
    }
    let updated = (decision == Decision::Allow).then_some(hook.tool_input.as_ref());
    write_reply(output, decision, &reason, updated)
}

fn append_entry(log: &Path, entry: &Entry) -> io::Result<()> {
    let mut line = serde_json::to_vec(entry)?;
    line.push(b'\n');
    std::fs::OpenOptions::new()
        .append(true)
        .open(log)?
        .write_all(&line)
}

fn write_reply(
    output: &mut dyn Write,
    decision: Decision,
    reason: &str,
    updated_input: Option<&RawValue>,
) -> io::Result<()> {
    serde_json::to_writer(
        &mut *output,
        &Reply {
            hook_specific_output: ReplyBody {
                hook_event_name: "PreToolUse",
                permission_decision: decision,
                permission_decision_reason: reason,
                updated_input,
            },
        },
    )?;
    output.write_all(b"\n")
}

fn parse_tool_input(raw: &str) -> Option<(serde_json::Map<String, serde_json::Value>, ShellInput)> {
    let value =
        super::wire::checked_json(raw.as_bytes(), super::wire::JsonSource::Decision).ok()?;
    let args = value.as_object()?.clone();
    let parsed = serde_json::from_value(value).ok()?;
    Some((args, parsed))
}

fn decide(
    tool_name: &str,
    args: &serde_json::Map<String, serde_json::Value>,
    input: &ShellInput,
    grants: &[Grant],
) -> (Decision, String) {
    let Some(spec) = tool_spec(tool_name) else {
        return (
            Decision::Deny,
            format!("brokkr gate: tool '{tool_name}' is not admitted to this seat"),
        );
    };
    if !matches!(input.command, CommandField::Absent) {
        let permitted = matches!(
            &input.command,
            CommandField::Text(command) if input.plain() && allowed(command, grants)
        );
        if !permitted {
            return (
                Decision::Deny,
                "brokkr gate: expected one granted program with plain arguments".into(),
            );
        }
    }
    for (key, value) in args {
        let Some(arg) = spec.argument(key) else {
            return (
                Decision::Deny,
                format!("brokkr gate: argument '{key}' is not admitted for tool '{tool_name}'"),
            );
        };
        if !arg.matches(value) {
            return (
                Decision::Deny,
                format!(
                    "brokkr gate: argument '{key}' has an unrecorded type for tool '{tool_name}'"
                ),
            );
        }
    }
    for arg in spec.arguments {
        if !arg.nullable && !args.contains_key(arg.name) {
            return (
                Decision::Deny,
                format!(
                    "brokkr gate: missing required argument '{}' for tool '{tool_name}'",
                    arg.name
                ),
            );
        }
    }
    match spec.class {
        ToolClass::File => (Decision::Allow, "brokkr gate: admitted file tool".into()),
        ToolClass::Plan => (Decision::Allow, "brokkr gate: admitted plan tool".into()),
        ToolClass::Shell => (Decision::Allow, "brokkr gate: granted command".into()),
    }
}

pub(super) fn settings(brokkr: &str, log: &str, grants: &[Grant]) -> serde_json::Value {
    let command = [brokkr, "driver", "muse", GATE, log]
        .into_iter()
        .chain(grants.iter().map(|grant| grant.0.as_str()))
        .map(crate::adapters::escapes::shell_word)
        .collect::<Vec<_>>()
        .join(" ");
    json!({
        "schema_version": 1,
        "hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": command}]}]}
    })
}

#[cfg(test)]
mod tests;
