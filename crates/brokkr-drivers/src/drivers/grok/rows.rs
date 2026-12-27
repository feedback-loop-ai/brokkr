//! Decode the recorded `stream-json` envelopes against their complete schemas
//! before they can affect the turn.

pub(super) use super::tools::{
    admitted_tool, admitted_tool_for, AdmittedTool, StreamCall, ToolArgs, WireForm, ADMITTED_TOOLS,
};
use super::{
    boxed::{self, ToolSurface},
    tools::TEXT_CONTENT_ARRAY,
    wire::{self, opt, req, FieldSchema, Object, Schema},
};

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

const UNADMITTED_STARTED_FIELDS: &[FieldSchema] =
    &[req!("name", &Schema::Str), req!("arguments", &Schema::Str)];

pub(super) const FUNCTION_WRAPPER: &str = "function";

pub(super) enum ModelMention {
    RequestEcho(String),
    Served(String),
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

    #[cfg(test)]
    pub(super) fn decode(
        &self,
        raw: &str,
        object: &Object<'_>,
    ) -> Result<(Row, Option<ModelMention>, Option<String>), wire::Error> {
        self.decode_for(raw, object, ToolSurface::Native)
    }

    pub(super) fn decode_for(
        &self,
        raw: &str,
        object: &Object<'_>,
        surface: ToolSurface,
    ) -> Result<(Row, Option<ModelMention>, Option<String>), wire::Error> {
        if let Some(schema) = self.row_schema() {
            schema.check(raw)?;
        }
        let row = match self {
            Self::System => Row::System(object.read_opt("subtype").unwrap_or_default()),
            Self::User => Row::User,
            Self::Thinking => Row::Thinking(object.read_opt("subtype").unwrap_or_default()),
            Self::Assistant => Row::Assistant,
            Self::ToolCall => Row::ToolCall(ToolCallRow::read(object, surface)?),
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
    fn read(object: &Object<'_>, surface: ToolSurface) -> Result<Self, wire::Error> {
        object.check_except(&["tool_call"], TOOL_CALL_ROW_FIELDS)?;
        let subtype =
            ToolSubtype::parse(&object.read_opt::<String>("subtype").unwrap_or_default())?;
        let wrappers = Object::read(object.get("tool_call").ok_or(wire::Error::Missing)?)?;
        let body = read_tool_body(subtype, &wrappers, surface)?;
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

fn admitted_dedicated(surface: ToolSurface, wrapper: &str) -> Option<&'static AdmittedTool> {
    matches!(surface, ToolSurface::Native)
        .then(|| {
            ADMITTED_TOOLS
                .iter()
                .find(|tool| matches!(tool.wire, WireForm::Dedicated(key) if key == wrapper))
        })
        .flatten()
}

fn read_tool_body(
    subtype: ToolSubtype,
    wrappers: &Object<'_>,
    surface: ToolSurface,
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
        return Ok(Ok(ToolBody::read_function(subtype, wrappers, surface)?));
    }
    let Some(tool) = admitted_dedicated(surface, key) else {
        return Ok(Err(ToolObjectError::UnexpectedKeys(
            vec![(*key).to_owned()],
        )));
    };
    Ok(Ok(ToolBody::read_admitted(
        tool, subtype, wrappers, key, surface,
    )?))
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
    fn read_function(
        subtype: ToolSubtype,
        wrappers: &Object<'_>,
        surface: ToolSurface,
    ) -> Result<Self, wire::Error> {
        let raw = wrappers.get(FUNCTION_WRAPPER).unwrap_or_default();
        let object = Object::read(raw)?;
        let name: String = object.field("name")?;
        match admitted_tool_for(surface, &name) {
            Some(tool) if tool.wire == WireForm::Function => {
                Self::check_admitted(tool, subtype, &object, surface)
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
        surface: ToolSurface,
    ) -> Result<Self, wire::Error> {
        let raw = wrappers.get(key).unwrap_or_default();
        let object = Object::read(raw)?;
        Self::check_admitted(tool, subtype, &object, surface)
    }

    fn check_admitted(
        tool: &AdmittedTool,
        subtype: ToolSubtype,
        object: &Object<'_>,
        surface: ToolSurface,
    ) -> Result<Self, wire::Error> {
        object.check_except(tool_body_keys(tool.wire, subtype), &[])?;
        let args = ToolArgs::read_stream(tool, object)?;
        if matches!(subtype, ToolSubtype::Completed) {
            let raw_result = object.get("result").ok_or(wire::Error::Missing)?;
            let result_obj = Object::read(raw_result)?;
            tool.result.check(raw_result)?;
            boxed::check_completed_result(tool.kind, surface, &result_obj)?;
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
