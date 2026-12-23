//! Evidence of the actual provider model, scoped to the turn's single session.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

use serde_json::value::RawValue;

use super::{
    rows::{self, StreamCall},
    wire::{self, opt, req, FieldSchema, Object, Schema},
};

const TEXT_BLOCK: Schema =
    Schema::Object(&[req!("type", &Schema::Str), req!("text", &Schema::Str)]);
const TEXT_BLOCKS: Schema = Schema::Array(&TEXT_BLOCK);

const HISTORY_CALL_ENVELOPE: &[FieldSchema] = &[
    req!("id", &Schema::Str),
    req!("name", &Schema::Str),
    req!("arguments", &Schema::Str),
];
const HISTORY_CALL_ENVELOPE_SCHEMA: Schema = Schema::Object(HISTORY_CALL_ENVELOPE);
const HISTORY_TOOL_CALLS: Schema = Schema::Array(&HISTORY_CALL_ENVELOPE_SCHEMA);

const ASSISTANT_FIELDS: &[FieldSchema] = &[
    req!("type", &Schema::Str),
    req!("content", &Schema::Str),
    req!("model_id", &Schema::Str),
    req!("model_fingerprint", &Schema::Str),
    req!("reasoning_effort", &Schema::Str),
    opt!("tool_calls", &HISTORY_TOOL_CALLS),
];
const SYSTEM_FIELDS: &[FieldSchema] = &[req!("type", &Schema::Str), req!("content", &Schema::Str)];
const USER_FIELDS: &[FieldSchema] = &[
    req!("type", &Schema::Str),
    req!("content", &TEXT_BLOCKS),
    opt!("prompt_index", &Schema::Uint),
    opt!("synthetic_reason", &Schema::Str),
];
const REASONING_FIELDS: &[FieldSchema] = &[
    req!("type", &Schema::Str),
    req!("encrypted_content", &Schema::Str),
    req!("id", &Schema::Str),
    req!("status", &Schema::Str),
    req!("summary", &TEXT_BLOCKS),
];
const TOOL_RESULT_FIELDS: &[FieldSchema] = &[
    req!("type", &Schema::Str),
    req!("content", &Schema::Str),
    req!("tool_call_id", &Schema::Str),
];

pub(super) const HISTORY_ITEM_KINDS: &[(&str, &[FieldSchema])] = &[
    ("assistant", ASSISTANT_FIELDS),
    ("system", SYSTEM_FIELDS),
    ("user", USER_FIELDS),
    ("reasoning", REASONING_FIELDS),
    ("tool_result", TOOL_RESULT_FIELDS),
];

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("grok result has no valid session id for verifying the served model")]
    Session,
    #[error("grok stream changed session id from '{first}' to '{observed}'")]
    SessionMismatch { first: String, observed: String },
    #[error("grok session history could not be verified: {0}")]
    History(#[from] io::Error),
    #[error("grok session history contains no assistant model")]
    MissingModel,
    #[error("grok served model '{observed}', expected '{expected}'")]
    Model {
        observed: String,
        expected: &'static str,
    },
    #[error("grok session history tool call '{id}' ({tool}) does not match the stream")]
    ToolCallMismatch { id: String, tool: String },
}

fn check_history_calls(raw_calls: &str, calls: &BTreeMap<String, StreamCall>) -> Result<(), Error> {
    let items: Vec<&RawValue> = serde_json::from_str(raw_calls)
        .map_err(wire::Error::from)
        .map_err(io::Error::other)?;
    for item in items {
        check_history_call(item.get(), calls)?;
    }
    Ok(())
}

fn check_history_call(raw: &str, calls: &BTreeMap<String, StreamCall>) -> Result<(), Error> {
    let call = Object::read(raw).map_err(io::Error::other)?;
    call.check(HISTORY_CALL_ENVELOPE)
        .map_err(io::Error::other)?;
    let id: String = call.read_opt("id").unwrap_or_default();
    let name: String = call.read_opt("name").unwrap_or_default();
    let tool = rows::admitted_tool(&name)
        .ok_or(wire::Error::Value)
        .map_err(io::Error::other)?;
    let encoded: String = call.read_opt("arguments").unwrap_or_default();
    let args_obj = Object::read(&encoded).map_err(io::Error::other)?;
    let args = rows::ToolArgs::read_history(tool, &args_obj).map_err(io::Error::other)?;
    match calls.get(&id) {
        Some(stream_call) if stream_call.name == name && stream_call.args == args => Ok(()),
        _ => Err(Error::ToolCallMismatch { id, tool: name }),
    }
}

fn history_model(
    line: &str,
    calls: &BTreeMap<String, StreamCall>,
) -> Result<Option<String>, Error> {
    let item = Object::read(line).map_err(io::Error::other)?;
    let kind: String = item.field("type").map_err(io::Error::other)?;
    let fields = HISTORY_ITEM_KINDS
        .iter()
        .find_map(|(name, fields)| (*name == kind).then_some(*fields))
        .ok_or(wire::Error::Value)
        .map_err(io::Error::other)?;
    if kind == "assistant" {
        item.check_except(&["tool_calls"], fields)
            .map_err(io::Error::other)?;
        if let Some(raw_calls) = item.get("tool_calls") {
            check_history_calls(raw_calls, calls)?;
        }
        return Ok(Some(item.read_opt("model_id").unwrap_or_default()));
    }
    item.check(fields).map_err(io::Error::other)?;
    Ok(None)
}

pub(super) fn check_model(observed: &str, expected: &'static str) -> Result<(), Error> {
    if observed == expected {
        Ok(())
    } else {
        Err(Error::Model {
            observed: observed.into(),
            expected,
        })
    }
}

pub(super) fn verify(
    home: &Path,
    id: &str,
    expected: &'static str,
    calls: &BTreeMap<String, StreamCall>,
) -> Result<(), Error> {
    let id = uuid::Uuid::try_parse(id).map_err(|_| Error::Session)?;
    let path = find_history(&home.canonicalize()?, &id.hyphenated().to_string())?;
    check_history(BufReader::new(File::open(path)?), expected, calls)
}

fn find_history(home: &Path, id: &str) -> io::Result<PathBuf> {
    let sessions = home.join(".grok/sessions");
    let mut found = None;
    for workspace in fs::read_dir(sessions)? {
        let workspace = workspace?;
        if !workspace.file_type()?.is_dir() {
            continue;
        }
        let history = workspace.path().join(id).join("chat_history.jsonl");
        match fs::canonicalize(&history) {
            Ok(path) if path == history && path.is_file() && found.is_none() => found = Some(path),
            Ok(_) => return Err(io::Error::other("ambiguous or redirected session history")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    found.ok_or(io::Error::new(
        io::ErrorKind::NotFound,
        "session history is missing",
    ))
}

pub(super) fn check_history(
    history: impl BufRead,
    expected: &'static str,
    calls: &BTreeMap<String, StreamCall>,
) -> Result<(), Error> {
    let mut assistant = false;
    for line in history.lines() {
        let line = line?;
        if let Some(model_id) = history_model(&line, calls)? {
            check_model(&model_id, expected)?;
            assistant = true;
        }
    }
    if assistant {
        Ok(())
    } else {
        Err(Error::MissingModel)
    }
}
