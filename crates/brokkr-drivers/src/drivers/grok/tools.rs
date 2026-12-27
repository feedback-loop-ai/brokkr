//! Admitted Grok Build native tool schemas and decoded tool arguments.

use super::{
    boxed::{self, ToolSurface},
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
pub(super) const TEXT_CONTENT_TAGGED: Schema = Schema::Tagged {
    tag: "type",
    variants: &[("text", &TEXT_CONTENT)],
};
pub(super) const TEXT_CONTENT_ARRAY: Schema = Schema::Array(&TEXT_CONTENT_TAGGED);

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
pub(super) const TOOL_ERROR_OUTCOME: Schema = Schema::Object(&[req!(
    "error",
    &Schema::OneOf(&[&TOOL_ERROR_DETAIL, &Schema::Str, &TOOL_ERROR_BLOCKS])
)]);
/// Live 1.0.106 per-tool error payloads (decision 0172 addendum).
const TOOL_EXEC_ERROR: Schema =
    Schema::Object(&[req!("error", &Schema::Str), req!("message", &Schema::Str)]);
pub(super) const FUNCTION_ERROR_OUTCOME: Schema = Schema::Object(&[req!(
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
const WRITE_RESULT_SCHEMA: Schema =
    Schema::OneOf(&[&EDITS_SUCCESS_OUTCOME, &FUNCTION_ERROR_OUTCOME]);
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
    SearchTool,
    UseTool,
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
    SearchTool {
        query: String,
        limit: Option<u64>,
    },
    UseTool {
        tool_name: String,
        tool_input: String,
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

    pub(super) fn read_stream(
        tool: &AdmittedTool,
        object: &Object<'_>,
    ) -> Result<Self, wire::Error> {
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
            ToolKind::SearchTool => Self::SearchTool {
                query: object.read_opt("query").unwrap_or_default(),
                limit: object.read_opt("limit"),
            },
            ToolKind::UseTool => Self::UseTool {
                tool_name: object.read_opt("tool_name").unwrap_or_default(),
                tool_input: object
                    .get_raw("tool_input")
                    .map(wire::canonical_json_value)
                    .unwrap_or_default(),
            },
        }
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct StreamCall {
    pub(super) name: String,
    pub(super) args: ToolArgs,
}

pub(super) fn admitted_tool(name: &str) -> Option<&'static AdmittedTool> {
    admitted_tool_for(ToolSurface::Native, name)
}

pub(super) fn admitted_tool_for(surface: ToolSurface, name: &str) -> Option<&'static AdmittedTool> {
    let table = match surface {
        ToolSurface::Native => ADMITTED_TOOLS,
        ToolSurface::Boxed { .. } => boxed::BOXED_TOOLS,
    };
    table.iter().find(|tool| tool.name == name)
}
