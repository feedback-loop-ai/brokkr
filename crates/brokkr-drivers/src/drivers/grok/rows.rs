//! Decode the recorded level 1 `stream-json` envelopes against their complete
//! schemas before they can affect the turn.

use super::{
    gate::{READ_TOOL, SHELL_TOOL},
    wire::{self, opt, req, FieldSchema, Object, Schema},
};

/// Recorded argument tables per admitted tool (F1, F2): hook input keys from
/// the seat recordings' `.gate.txt` and stream argument keys from their `.ndjson`.
/// `offset` and `limit` page a read on both sides (decision 0172 addendum).
pub(super) const SHELL_ARGS: &[FieldSchema] = &[
    req!("command", &Schema::Str),
    req!("description", &Schema::Str),
];
pub(super) const READ_HOOK_ARGS: &[FieldSchema] = &[
    req!("target_file", &Schema::Str),
    opt!("offset", &Schema::Uint),
    opt!("limit", &Schema::Uint),
];
pub(super) const READ_STREAM_ARGS: &[FieldSchema] = &[
    req!("path", &Schema::Str),
    opt!("offset", &Schema::Uint),
    opt!("limit", &Schema::Uint),
];
pub(super) const WRITE_ARGS: &[FieldSchema] = &[
    req!("file_path", &Schema::Str),
    req!("content", &Schema::Str),
];
pub(super) const SEARCH_REPLACE_ARGS: &[FieldSchema] = &[
    req!("file_path", &Schema::Str),
    req!("old_string", &Schema::Str),
    req!("new_string", &Schema::Str),
];
const NULLABLE_STR: Schema = Schema::OneOf(&[&Schema::Str, &Schema::Null]);
/// The live row carries `pattern` and `path`; the rest are the recorded
/// `tool_definitions.json` parameters (decision 0172 ruling 9).
pub(super) const GREP_ARGS: &[FieldSchema] = &[
    req!("pattern", &Schema::Str),
    opt!("path", &NULLABLE_STR),
    opt!("glob", &NULLABLE_STR),
    opt!("type", &NULLABLE_STR),
    opt!("-A", &Schema::Uint),
    opt!("-B", &Schema::Uint),
    opt!("-C", &Schema::Uint),
    opt!("-i", &Schema::Bool),
    opt!("head_limit", &Schema::Uint),
    opt!("multiline", &Schema::Bool),
];
pub(super) const LIST_DIR_ARGS: &[FieldSchema] = &[req!("target_directory", &Schema::Str)];
const TODO_WRITE_ITEM_SCHEMA: Schema = Schema::Object(&[
    req!("id", &Schema::Str),
    opt!("content", &NULLABLE_STR),
    opt!("status", &NULLABLE_STR),
]);
const TODO_WRITE_ITEMS_SCHEMA: Schema = Schema::Array(&TODO_WRITE_ITEM_SCHEMA);
pub(super) const TODO_WRITE_ARGS: &[FieldSchema] = &[
    req!("todos", &TODO_WRITE_ITEMS_SCHEMA),
    opt!("merge", &Schema::Bool),
];

const TEXT_CONTENT: Schema =
    Schema::Object(&[req!("type", &Schema::Str), req!("text", &Schema::Str)]);
const TEXT_CONTENT_TAGGED: Schema = Schema::Tagged {
    tag: "type",
    variants: &[("text", &TEXT_CONTENT)],
};
const TEXT_CONTENT_ARRAY: Schema = Schema::Array(&TEXT_CONTENT_TAGGED);

macro_rules! subtyped_row {
    ($($field:expr),* $(,)?) => {
        Schema::Object(&[
            req!("type", &Schema::Str),
            req!("subtype", &Schema::Str),
            req!("session_id", &Schema::Str),
            $($field,)*
        ])
    };
}

macro_rules! thinking_schema {
    ($($extra:expr),* $(,)?) => {
        subtyped_row!(req!("timestamp_ms", &Schema::Uint), $($extra,)*)
    };
}

const STREAM_MESSAGE_SCHEMA: Schema = Schema::Object(&[
    req!("role", &Schema::Str),
    req!("content", &TEXT_CONTENT_ARRAY),
]);

pub(super) const STREAM_USAGE_FIELDS: &[FieldSchema] = &[
    req!("inputTokens", &Schema::Uint),
    req!("outputTokens", &Schema::Uint),
    req!("cacheReadTokens", &Schema::Uint),
    req!("cacheWriteTokens", &Schema::Uint),
    req!("reasoningTokens", &Schema::Uint),
];

const SYSTEM_SCHEMA: Schema = subtyped_row!(
    req!("apiKeySource", &Schema::Str),
    req!("cwd", &Schema::Str),
    req!("model", &Schema::Str),
    req!("permissionMode", &Schema::Str),
);

const USER_SCHEMA: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("session_id", &Schema::Str),
    req!("message", &STREAM_MESSAGE_SCHEMA),
]);

pub(super) const THINKING_DELTA: Schema = thinking_schema!(req!("text", &Schema::Str));
pub(super) const THINKING_COMPLETED: Schema = thinking_schema!();
const THINKING_SCHEMA: Schema = Schema::Tagged {
    tag: "subtype",
    variants: &[
        ("delta", &THINKING_DELTA),
        ("completed", &THINKING_COMPLETED),
    ],
};

const ASSISTANT_SCHEMA: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("session_id", &Schema::Str),
    opt!("timestamp_ms", &Schema::Uint),
    req!("message", &STREAM_MESSAGE_SCHEMA),
]);

pub(super) const TOOL_CALL_ROW_FIELDS: &[FieldSchema] = &[
    req!("type", &Schema::Str),
    req!("subtype", &Schema::Str),
    req!("call_id", &Schema::Str),
    req!("session_id", &Schema::Str),
    req!("timestamp_ms", &Schema::Uint),
];

pub(super) const RESULT_ROW_FIELDS: &[FieldSchema] = &[
    req!("type", &Schema::Str),
    req!("subtype", &Schema::Str),
    req!("session_id", &Schema::Str),
    req!("is_error", &Schema::Bool),
    req!("result", &Schema::Str),
    req!("duration_ms", &Schema::Uint),
    req!("duration_api_ms", &Schema::Uint),
    req!("request_id", &Schema::Str),
];

/// Recorded level 1 error envelope (`ctx-extraction-prompt-refused-403`,
/// `l1-effort-*`, `l1-err-unknown-model-json`): `cwd` is always present.
const ERROR_SCHEMA: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("message", &Schema::Str),
    req!("cwd", &Schema::Str),
]);

const SPAWN_ERROR_SCHEMA: Schema =
    Schema::Object(&[req!("command", &Schema::Str), req!("error", &Schema::Str)]);

/// The outcome of a tool that ran and failed, or that the provider refused:
/// the turn goes on past it, so it is one result shape of every admitted tool.
const TOOL_ERROR_DETAIL: Schema = Schema::Object(&[req!("errorMessage", &Schema::Str)]);
/// A `function` call that was denied or cancelled reports its error as content
/// blocks (`l1-perm-acceptedits.ndjson`, decision 0172 ruling 13).
const TOOL_ERROR_BLOCK: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("content", &TEXT_CONTENT_TAGGED),
]);
const TOOL_ERROR_BLOCKS: Schema = Schema::Array(&Schema::Tagged {
    tag: "type",
    variants: &[("content", &TOOL_ERROR_BLOCK)],
});
const TOOL_ERROR_OUTCOME: Schema = Schema::Object(&[req!(
    "error",
    &Schema::OneOf(&[&TOOL_ERROR_DETAIL, &Schema::Str, &TOOL_ERROR_BLOCKS])
)]);
/// Live 1.0.106 per-tool error payloads (decision 0172 addendum).
const TOOL_EXEC_ERROR: Schema =
    Schema::Object(&[req!("error", &Schema::Str), req!("message", &Schema::Str)]);
const WRITE_ERROR_OUTCOME: Schema = Schema::Object(&[req!(
    "error",
    &Schema::OneOf(&[
        &TOOL_ERROR_DETAIL,
        &Schema::Str,
        &TOOL_ERROR_BLOCKS,
        &TOOL_EXEC_ERROR,
    ])
)]);
const LIST_DIR_NOT_FOUND_ERROR: Schema =
    Schema::Object(&[req!("type", &Schema::Str), req!("NotFound", &Schema::Str)]);
const LIST_DIR_ERROR_OUTCOME: Schema = Schema::Object(&[req!(
    "error",
    &Schema::OneOf(&[
        &TOOL_ERROR_DETAIL,
        &Schema::Str,
        &TOOL_ERROR_BLOCKS,
        &LIST_DIR_NOT_FOUND_ERROR,
    ])
)]);
const SEARCH_REPLACE_NO_MATCHES_DETAIL: Schema = Schema::Object(&[
    req!("message", &Schema::Str),
    req!("file_path", &Schema::Str),
]);
const SEARCH_REPLACE_INVALID_INPUT_ERROR: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("InvalidInput", &Schema::Str),
]);
const SEARCH_REPLACE_NO_MATCHES_ERROR: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("NoMatchesFound", &SEARCH_REPLACE_NO_MATCHES_DETAIL),
]);
const SEARCH_REPLACE_ERROR_OUTCOME: Schema = Schema::Object(&[req!(
    "error",
    &Schema::OneOf(&[
        &TOOL_ERROR_DETAIL,
        &Schema::Str,
        &TOOL_ERROR_BLOCKS,
        &SEARCH_REPLACE_INVALID_INPUT_ERROR,
        &SEARCH_REPLACE_NO_MATCHES_ERROR,
    ])
)]);

/// `stdout` is absent when the command printed nothing (live 1.0.106).
const SHELL_SUCCESS_SCHEMA: Schema = Schema::Object(&[
    req!("command", &Schema::Str),
    opt!("stdout", &Schema::Str),
    opt!("stderr", &Schema::Str),
    opt!("exitCode", &Schema::Uint),
    req!("outputTruncated", &Schema::Bool),
    req!("outputTotalBytes", &Schema::Str),
]);
const SHELL_SUCCESS_OUTCOME: Schema = Schema::Object(&[
    req!("isBackground", &Schema::Bool),
    req!("success", &SHELL_SUCCESS_SCHEMA),
]);
const SHELL_SPAWN_ERROR_OUTCOME: Schema =
    Schema::Object(&[req!("spawnError", &SPAWN_ERROR_SCHEMA)]);
const SHELL_RESULT_SCHEMA: Schema = Schema::OneOf(&[
    &SHELL_SUCCESS_OUTCOME,
    &SHELL_SPAWN_ERROR_OUTCOME,
    &TOOL_ERROR_OUTCOME,
]);

const READ_SUCCESS_SCHEMA: Schema = Schema::Object(&[
    req!("content", &Schema::Str),
    req!("path", &Schema::Str),
    req!("totalLines", &Schema::Uint),
]);
const READ_SUCCESS_OUTCOME: Schema = Schema::Object(&[req!("success", &READ_SUCCESS_SCHEMA)]);
const READ_RESULT_SCHEMA: Schema = Schema::OneOf(&[&READ_SUCCESS_OUTCOME, &TOOL_ERROR_OUTCOME]);

const EDIT_DETAIL_SCHEMA: Schema = Schema::Object(&[
    req!("old_string", &Schema::Str),
    req!("old_line", &Schema::Uint),
    req!("new_string", &Schema::Str),
    req!("new_line", &Schema::Uint),
    req!("context_before", &Schema::Str),
    req!("context_after", &Schema::Str),
    req!("line_prefix", &Schema::Str),
]);
const EDIT_DETAILS_ARRAY: Schema = Schema::Array(&EDIT_DETAIL_SCHEMA);
const EDITS_CONTAINER_SCHEMA: Schema = Schema::Object(&[req!("details", &EDIT_DETAILS_ARRAY)]);
const EDITS_APPLIED_SCHEMA: Schema = Schema::Object(&[
    req!("old_string", &Schema::Str),
    req!("new_string", &Schema::Str),
    req!("tool_output_for_prompt", &Schema::Str),
    req!("tool_output_for_prompt_concise", &Schema::Str),
    req!("absolute_path", &Schema::Str),
    req!("edits", &EDITS_CONTAINER_SCHEMA),
]);
const EDITS_APPLIED_SUCCESS: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("EditsApplied", &EDITS_APPLIED_SCHEMA),
]);

const EDITS_SUCCESS_OUTCOME: Schema = Schema::Object(&[req!("success", &EDITS_APPLIED_SUCCESS)]);
const WRITE_RESULT_SCHEMA: Schema = Schema::OneOf(&[&EDITS_SUCCESS_OUTCOME, &WRITE_ERROR_OUTCOME]);
const SEARCH_REPLACE_RESULT_SCHEMA: Schema =
    Schema::OneOf(&[&EDITS_SUCCESS_OUTCOME, &SEARCH_REPLACE_ERROR_OUTCOME]);

const BYTES: Schema = Schema::Array(&Schema::Uint);
/// The one live row matched nothing, so it shows no `file_matches` entry.
const GREP_SUCCESS_SCHEMA: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("stdout", &BYTES),
    req!("stderr", &BYTES),
    req!("exit_code", &Schema::Uint),
    req!("match_count", &Schema::Uint),
    req!("file_matches", &Schema::Array(&Schema::Uncaptured)),
]);
const GREP_SUCCESS_OUTCOME: Schema = Schema::Object(&[req!("success", &GREP_SUCCESS_SCHEMA)]);
const GREP_RESULT_SCHEMA: Schema = Schema::OneOf(&[&GREP_SUCCESS_OUTCOME, &TOOL_ERROR_OUTCOME]);

const LIST_DIR_CONTENT_SCHEMA: Schema = Schema::Object(&[
    req!("content", &Schema::Str),
    req!("absolute_root_path", &Schema::Str),
]);
const LIST_DIR_SUCCESS_SCHEMA: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("Content", &LIST_DIR_CONTENT_SCHEMA),
]);
const LIST_DIR_SUCCESS_OUTCOME: Schema =
    Schema::Object(&[req!("success", &LIST_DIR_SUCCESS_SCHEMA)]);
const LIST_DIR_RESULT_SCHEMA: Schema =
    Schema::OneOf(&[&LIST_DIR_SUCCESS_OUTCOME, &LIST_DIR_ERROR_OUTCOME]);

const TODO_UPDATED_ITEM_SCHEMA: Schema = Schema::Object(&[
    req!("content", &Schema::Str),
    opt!("priority", &Schema::Str),
    req!("status", &Schema::Str),
]);
const TODO_STATE_SCHEMA: Schema =
    Schema::Object(&[req!("todos", &Schema::Map(&TODO_UPDATED_ITEM_SCHEMA))]);
const TODO_UPDATED_SCHEMA: Schema = Schema::Object(&[
    req!("summary_for_prompt", &Schema::Str),
    req!("todos", &Schema::Array(&TODO_UPDATED_ITEM_SCHEMA)),
    req!("state", &TODO_STATE_SCHEMA),
]);
const TODO_SUCCESS_SCHEMA: Schema = Schema::Object(&[
    req!("type", &Schema::Str),
    req!("TodosUpdated", &TODO_UPDATED_SCHEMA),
]);
const TODO_SUCCESS_OUTCOME: Schema = Schema::Object(&[req!("success", &TODO_SUCCESS_SCHEMA)]);
const TODO_RESULT_SCHEMA: Schema = Schema::OneOf(&[&TODO_SUCCESS_OUTCOME, &TOOL_ERROR_OUTCOME]);

const UNADMITTED_STARTED_FIELDS: &[FieldSchema] =
    &[req!("name", &Schema::Str), req!("arguments", &Schema::Str)];

pub(super) const FUNCTION_WRAPPER: &str = "function";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WireForm {
    Dedicated(&'static str),
    Function,
}

#[derive(Clone, Copy)]
pub(super) enum ToolKind {
    Shell,
    Read,
    Write,
    SearchReplace,
    Grep,
    ListDir,
    TodoWrite,
}

pub(super) struct AdmittedTool {
    pub(super) name: &'static str,
    pub(super) kind: ToolKind,
    pub(super) hook_args: &'static [FieldSchema],
    pub(super) stream_args: &'static [FieldSchema],
    pub(super) wire: WireForm,
    pub(super) result: Schema,
}

/// Single admitted-tool table read by the PreToolUse gate and session-history
/// verification (`hook_args`, matching the model's raw tool call in
/// `tool_definitions.json` and `.gate.txt`) and by the stream decoder
/// (`stream_args`, matching `.ndjson`): only tools recorded in the exact
/// level 1 seat-shape corpus (`seat-hook-gate`, `seat-hook-missing`,
/// `seat-read-edit`), with the live 1.0.106 additions of decision 0172's
/// addenda: `grep` and `list_dir` read only what `read_file` already can.
pub(super) const ADMITTED_TOOLS: &[AdmittedTool] = &[
    AdmittedTool {
        name: SHELL_TOOL,
        kind: ToolKind::Shell,
        hook_args: SHELL_ARGS,
        stream_args: SHELL_ARGS,
        wire: WireForm::Dedicated("shellToolCall"),
        result: SHELL_RESULT_SCHEMA,
    },
    AdmittedTool {
        name: READ_TOOL,
        kind: ToolKind::Read,
        hook_args: READ_HOOK_ARGS,
        stream_args: READ_STREAM_ARGS,
        wire: WireForm::Dedicated("readToolCall"),
        result: READ_RESULT_SCHEMA,
    },
    AdmittedTool {
        name: "write",
        kind: ToolKind::Write,
        hook_args: WRITE_ARGS,
        stream_args: WRITE_ARGS,
        wire: WireForm::Function,
        result: WRITE_RESULT_SCHEMA,
    },
    AdmittedTool {
        name: "search_replace",
        kind: ToolKind::SearchReplace,
        hook_args: SEARCH_REPLACE_ARGS,
        stream_args: SEARCH_REPLACE_ARGS,
        wire: WireForm::Function,
        result: SEARCH_REPLACE_RESULT_SCHEMA,
    },
    AdmittedTool {
        name: "grep",
        kind: ToolKind::Grep,
        hook_args: GREP_ARGS,
        stream_args: GREP_ARGS,
        wire: WireForm::Function,
        result: GREP_RESULT_SCHEMA,
    },
    AdmittedTool {
        name: "list_dir",
        kind: ToolKind::ListDir,
        hook_args: LIST_DIR_ARGS,
        stream_args: LIST_DIR_ARGS,
        wire: WireForm::Function,
        result: LIST_DIR_RESULT_SCHEMA,
    },
    AdmittedTool {
        name: "todo_write",
        kind: ToolKind::TodoWrite,
        hook_args: TODO_WRITE_ARGS,
        stream_args: TODO_WRITE_ARGS,
        wire: WireForm::Function,
        result: TODO_RESULT_SCHEMA,
    },
];

/// Every recorded `grep` parameter, so the history check compares them all.
#[derive(PartialEq, Eq)]
pub(super) struct GrepArgs {
    pattern: String,
    path: Option<String>,
    glob: Option<String>,
    file_type: Option<String>,
    after: Option<u64>,
    before: Option<u64>,
    context: Option<u64>,
    ignore_case: Option<bool>,
    head_limit: Option<u64>,
    multiline: Option<bool>,
}

impl GrepArgs {
    fn from_checked(object: &Object<'_>) -> Self {
        Self {
            pattern: object.read_opt("pattern").unwrap_or_default(),
            path: object.read_opt("path"),
            glob: object.read_opt("glob"),
            file_type: object.read_opt("type"),
            after: object.read_opt("-A"),
            before: object.read_opt("-B"),
            context: object.read_opt("-C"),
            ignore_case: object.read_opt("-i"),
            head_limit: object.read_opt("head_limit"),
            multiline: object.read_opt("multiline"),
        }
    }
}

#[derive(serde::Deserialize, PartialEq, Eq)]
pub(super) struct TodoItem {
    id: String,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    status: Option<String>,
}

#[derive(PartialEq, Eq)]
pub(super) enum ToolArgs {
    Shell {
        command: String,
        description: String,
    },
    Read {
        path: String,
        offset: Option<u64>,
        limit: Option<u64>,
    },
    Write {
        file_path: String,
        content: String,
    },
    SearchReplace {
        file_path: String,
        old_string: String,
        new_string: String,
    },
    Grep(GrepArgs),
    ListDir {
        target_directory: String,
    },
    TodoWrite {
        todos: Vec<TodoItem>,
        merge: Option<bool>,
    },
}

impl ToolArgs {
    /// Decode history tool-call arguments against the model-raw (`hook_args`)
    /// schema: `chat_history.jsonl` stores the model's raw call arguments
    /// (`target_file` for `read_file`), whereas `stream-json` wraps `read_file`
    /// as `readToolCall.args.path`.
    pub(super) fn read_history(
        tool: &AdmittedTool,
        object: &Object<'_>,
    ) -> Result<Self, wire::Error> {
        object.check(tool.hook_args)?;
        Ok(Self::from_checked(tool.kind, object, "target_file"))
    }

    fn read_stream(tool: &AdmittedTool, object: &Object<'_>) -> Result<Self, wire::Error> {
        let encoded;
        let raw = match tool.wire {
            WireForm::Dedicated(_) => object.get("args").ok_or(wire::Error::Missing)?,
            WireForm::Function => {
                encoded = object.field::<String>("arguments")?;
                &encoded
            }
        };
        let args = Object::read(raw)?;
        args.check(tool.stream_args)?;
        Ok(Self::from_checked(tool.kind, &args, "path"))
    }

    fn from_checked(kind: ToolKind, object: &Object<'_>, read_key: &str) -> Self {
        match kind {
            ToolKind::Shell => Self::Shell {
                command: object.read_opt("command").unwrap_or_default(),
                description: object.read_opt("description").unwrap_or_default(),
            },
            ToolKind::Read => Self::Read {
                path: object.read_opt(read_key).unwrap_or_default(),
                offset: object.read_opt("offset"),
                limit: object.read_opt("limit"),
            },
            ToolKind::Write => Self::Write {
                file_path: object.read_opt("file_path").unwrap_or_default(),
                content: object.read_opt("content").unwrap_or_default(),
            },
            ToolKind::SearchReplace => Self::SearchReplace {
                file_path: object.read_opt("file_path").unwrap_or_default(),
                old_string: object.read_opt("old_string").unwrap_or_default(),
                new_string: object.read_opt("new_string").unwrap_or_default(),
            },
            ToolKind::Grep => Self::Grep(GrepArgs::from_checked(object)),
            ToolKind::ListDir => Self::ListDir {
                target_directory: object.read_opt("target_directory").unwrap_or_default(),
            },
            ToolKind::TodoWrite => Self::TodoWrite {
                todos: object.read_opt("todos").unwrap_or_default(),
                merge: object.read_opt("merge"),
            },
        }
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct StreamCall {
    pub(super) name: String,
    pub(super) args: ToolArgs,
}

pub(super) enum ModelMention {
    RequestEcho(String),
    Served(String),
}

pub(super) fn admitted_tool(name: &str) -> Option<&'static AdmittedTool> {
    ADMITTED_TOOLS.iter().find(|tool| tool.name == name)
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    System,
    User,
    Thinking,
    Assistant,
    ToolCall,
    Result,
    Error,
}

pub(super) const ROW_KINDS: &[(&str, Kind)] = &[
    ("system", Kind::System),
    ("user", Kind::User),
    ("thinking", Kind::Thinking),
    ("assistant", Kind::Assistant),
    ("tool_call", Kind::ToolCall),
    ("result", Kind::Result),
    ("error", Kind::Error),
];

impl Kind {
    pub(super) fn from_wire(kind: &str) -> Option<Self> {
        ROW_KINDS
            .iter()
            .find_map(|(name, value)| (*name == kind).then_some(*value))
    }

    pub(super) fn worked(&self) -> bool {
        matches!(self, Self::Thinking | Self::Assistant | Self::ToolCall)
    }

    pub(super) fn row_schema(&self) -> Option<Schema> {
        Some(match self {
            Self::System => SYSTEM_SCHEMA,
            Self::User => USER_SCHEMA,
            Self::Thinking => THINKING_SCHEMA,
            Self::Assistant => ASSISTANT_SCHEMA,
            Self::Error => ERROR_SCHEMA,
            Self::ToolCall | Self::Result => return None,
        })
    }

    pub(super) fn decode(
        &self,
        raw: &str,
        object: &Object<'_>,
    ) -> Result<(Row, Option<ModelMention>, Option<String>), wire::Error> {
        if let Some(schema) = self.row_schema() {
            schema.check(raw)?;
        }
        let row = match self {
            Self::System => Row::System(object.read_opt("subtype").unwrap_or_default()),
            Self::User => Row::User,
            Self::Thinking => Row::Thinking(object.read_opt("subtype").unwrap_or_default()),
            Self::Assistant => Row::Assistant,
            Self::ToolCall => Row::ToolCall(ToolCallRow::read(object)?),
            Self::Result => Row::Result(Box::new(ResultRow::read(object)?)),
            Self::Error => Row::Error(object.read_opt("message").unwrap_or_default()),
        };
        let model = match &row {
            Row::System(subtype) => object.read_opt("model").map(|value| {
                if subtype == "init" {
                    ModelMention::RequestEcho(value)
                } else {
                    ModelMention::Served(value)
                }
            }),
            _ => None,
        };
        let session = object.read_opt("session_id");
        Ok((row, model, session))
    }
}

pub(super) enum Row {
    System(String),
    User,
    Thinking(String),
    Assistant,
    ToolCall(ToolCallRow),
    Result(Box<ResultRow>),
    Error(String),
}

pub(super) struct ResultRow {
    pub(super) subtype: String,
    pub(super) is_error: bool,
    pub(super) result: String,
    pub(super) usage: Usage,
}

impl ResultRow {
    fn read(object: &Object<'_>) -> Result<Self, wire::Error> {
        object.check_except(&["usage"], RESULT_ROW_FIELDS)?;
        let usage = Usage::read(object.get("usage").ok_or(wire::Error::Missing)?)?;
        Ok(Self {
            subtype: object.read_opt("subtype").unwrap_or_default(),
            is_error: object.read_opt("is_error").unwrap_or(true),
            result: object.read_opt("result").unwrap_or_default(),
            usage,
        })
    }
}

pub(super) struct Usage {
    pub(super) input_tokens: u64,
    pub(super) output_tokens: u64,
    pub(super) cache_read_tokens: u64,
    pub(super) cache_write_tokens: u64,
    pub(super) reasoning_tokens: u64,
}

impl Usage {
    fn read(raw: &str) -> Result<Self, wire::Error> {
        let object = Object::read(raw)?;
        object.check_only_keys(STREAM_USAGE_FIELDS)?;
        Ok(Self {
            input_tokens: object.field("inputTokens")?,
            output_tokens: object.field("outputTokens")?,
            cache_read_tokens: object.field("cacheReadTokens")?,
            cache_write_tokens: object.field("cacheWriteTokens")?,
            reasoning_tokens: object.field("reasoningTokens")?,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum ToolObjectError {
    #[error("none")]
    Empty,
    #[error("{}", .0.join(", "))]
    UnexpectedKeys(Vec<String>),
}

pub(super) struct ToolCallRow {
    pub(super) subtype: ToolSubtype,
    pub(super) call_id: String,
    pub(super) body: Result<ToolBody, ToolObjectError>,
}

impl ToolCallRow {
    fn read(object: &Object<'_>) -> Result<Self, wire::Error> {
        object.check_except(&["tool_call"], TOOL_CALL_ROW_FIELDS)?;
        let subtype =
            ToolSubtype::parse(&object.read_opt::<String>("subtype").unwrap_or_default())?;
        let wrappers = Object::read(object.get("tool_call").ok_or(wire::Error::Missing)?)?;
        let body = read_tool_body(subtype, &wrappers)?;
        Ok(Self {
            subtype,
            call_id: object.read_opt("call_id").unwrap_or_default(),
            body,
        })
    }
}

fn check_tool_timestamps(subtype: ToolSubtype, wrappers: &Object<'_>) -> Result<(), wire::Error> {
    Schema::Str.check(wrappers.get("startedAtMs").ok_or(wire::Error::Missing)?)?;
    match (subtype, wrappers.get_raw("completedAtMs")) {
        (ToolSubtype::Started, Some(raw)) => Err(wire::unexpected_key("completedAtMs", raw)),
        (ToolSubtype::Started, None) => Ok(()),
        (ToolSubtype::Completed, None) => Err(wire::Error::Missing),
        (ToolSubtype::Completed, Some(raw)) => Schema::Str.check(raw.get()),
    }
}

fn admitted_dedicated(wrapper: &str) -> Option<&'static AdmittedTool> {
    ADMITTED_TOOLS
        .iter()
        .find(|tool| matches!(tool.wire, WireForm::Dedicated(key) if key == wrapper))
}

fn read_tool_body(
    subtype: ToolSubtype,
    wrappers: &Object<'_>,
) -> Result<Result<ToolBody, ToolObjectError>, wire::Error> {
    check_tool_timestamps(subtype, wrappers)?;
    if let Some(raw) = wrappers.get_raw("model") {
        return Err(wire::unexpected_key("model", raw));
    }
    let keys: Vec<&str> = wrappers
        .keys()
        .filter(|key| !matches!(*key, "startedAtMs" | "completedAtMs"))
        .collect();
    let [key] = keys.as_slice() else {
        return Ok(Err(if keys.is_empty() {
            ToolObjectError::Empty
        } else {
            ToolObjectError::UnexpectedKeys(keys.iter().map(|key| (*key).to_owned()).collect())
        }));
    };
    if *key == FUNCTION_WRAPPER {
        return Ok(Ok(ToolBody::read_function(subtype, wrappers)?));
    }
    let Some(tool) = admitted_dedicated(key) else {
        return Ok(Err(ToolObjectError::UnexpectedKeys(
            vec![(*key).to_owned()],
        )));
    };
    Ok(Ok(ToolBody::read_admitted(tool, subtype, wrappers, key)?))
}

pub(super) enum ToolBody {
    Admitted { name: String, args: ToolArgs },
    Unadmitted(String),
}

fn check_unadmitted_function(subtype: ToolSubtype, object: &Object<'_>) -> Result<(), wire::Error> {
    match subtype {
        ToolSubtype::Started => object.check(UNADMITTED_STARTED_FIELDS),
        ToolSubtype::Completed => {
            object.check_except(&["result"], UNADMITTED_STARTED_FIELDS)?;
            Object::read(object.get("result").ok_or(wire::Error::Missing)?)?;
            Ok(())
        }
    }
}

pub(super) fn tool_body_keys(wire: WireForm, subtype: ToolSubtype) -> &'static [&'static str] {
    match (wire, subtype) {
        (WireForm::Dedicated(_), ToolSubtype::Started) => &["args"],
        (WireForm::Dedicated(_), ToolSubtype::Completed) => &["args", "result"],
        (WireForm::Function, ToolSubtype::Started) => &["name", "arguments"],
        (WireForm::Function, ToolSubtype::Completed) => &["name", "arguments", "result"],
    }
}

impl ToolBody {
    fn read_function(subtype: ToolSubtype, wrappers: &Object<'_>) -> Result<Self, wire::Error> {
        let raw = wrappers.get(FUNCTION_WRAPPER).unwrap_or_default();
        let object = Object::read(raw)?;
        let name: String = object.field("name")?;
        match admitted_tool(&name) {
            Some(tool) if tool.wire == WireForm::Function => {
                Self::check_admitted(tool, subtype, &object)
            }
            Some(_) => Err(wire::Error::Value),
            None => {
                check_unadmitted_function(subtype, &object)?;
                Ok(Self::Unadmitted(name))
            }
        }
    }

    fn read_admitted(
        tool: &AdmittedTool,
        subtype: ToolSubtype,
        wrappers: &Object<'_>,
        key: &str,
    ) -> Result<Self, wire::Error> {
        let raw = wrappers.get(key).unwrap_or_default();
        let object = Object::read(raw)?;
        Self::check_admitted(tool, subtype, &object)
    }

    fn check_admitted(
        tool: &AdmittedTool,
        subtype: ToolSubtype,
        object: &Object<'_>,
    ) -> Result<Self, wire::Error> {
        object.check_except(tool_body_keys(tool.wire, subtype), &[])?;
        let args = ToolArgs::read_stream(tool, object)?;
        if matches!(subtype, ToolSubtype::Completed) {
            let raw_result = object.get("result").ok_or(wire::Error::Missing)?;
            // `tool.result` is an object-rooted schema, so its one check
            // decodes the object and validates the admitted result tree.
            tool.result.check(raw_result)?;
        }
        Ok(Self::Admitted {
            name: tool.name.to_owned(),
            args,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolSubtype {
    Started,
    Completed,
}

pub(super) const TOOL_SUBTYPES: &[(&str, ToolSubtype)] = &[
    ("started", ToolSubtype::Started),
    ("completed", ToolSubtype::Completed),
];

impl ToolSubtype {
    fn parse(value: &str) -> Result<Self, wire::Error> {
        TOOL_SUBTYPES
            .iter()
            .find_map(|(name, subtype)| (*name == value).then_some(*subtype))
            .ok_or(wire::Error::Value)
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Completed => "completed",
        }
    }
}
