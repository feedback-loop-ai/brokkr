//! Evidence of the actual provider model, scoped to the turn's single session.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

use serde_json::value::RawValue;

use super::{
    boxed::{self, ToolSurface},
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
    #[error(transparent)]
    Boxed(#[from] boxed::Error),
}

fn check_history_calls(
    raw_calls: &str,
    calls: &BTreeMap<String, StreamCall>,
    surface: ToolSurface,
) -> Result<(), Error> {
    let items: Vec<&RawValue> = serde_json::from_str(raw_calls)
        .map_err(wire::Error::from)
        .map_err(io::Error::other)?;
    for item in items {
        check_history_call(item.get(), calls, surface)?;
    }
    Ok(())
}

fn check_history_call(
    raw: &str,
    calls: &BTreeMap<String, StreamCall>,
    surface: ToolSurface,
) -> Result<(), Error> {
    let call = Object::read(raw).map_err(io::Error::other)?;
    call.check(HISTORY_CALL_ENVELOPE)
        .map_err(io::Error::other)?;
    let id: String = call.read_opt("id").unwrap_or_default();
    let name: String = call.read_opt("name").unwrap_or_default();
    let tool = rows::admitted_tool_for(surface, &name)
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
    surface: ToolSurface,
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
            check_history_calls(raw_calls, calls, surface)?;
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

#[cfg(test)]
pub(super) fn verify(
    home: &Path,
    id: &str,
    expected: &'static str,
    calls: &BTreeMap<String, StreamCall>,
) -> Result<(), Error> {
    verify_for(home, id, expected, calls, ToolSurface::Native)
}

pub(super) fn verify_for(
    home: &Path,
    id: &str,
    expected: &'static str,
    calls: &BTreeMap<String, StreamCall>,
    surface: ToolSurface,
) -> Result<(), Error> {
    let id = uuid::Uuid::try_parse(id).map_err(|_| Error::Session)?;
    let session_dir = find_session_dir(&home.canonicalize()?, &id.hyphenated().to_string())?;
    if let ToolSurface::Boxed { server, tool } = surface {
        boxed::verify_session(&session_dir, server, tool)?;
    }
    let mut history = BufReader::new(boxed::canonical_session_file(
        &session_dir,
        "chat_history.jsonl",
    )?);
    check_history_for(&mut history, expected, calls, surface)
}

fn find_session_dir(home: &Path, id: &str) -> io::Result<PathBuf> {
    let sessions = home.join(".grok/sessions");
    let mut found = None;
    for workspace in fs::read_dir(sessions)? {
        let workspace = workspace?;
        if !workspace.file_type()?.is_dir() {
            continue;
        }
        let dir = workspace.path().join(id);
        match fs::canonicalize(&dir) {
            Ok(path) if path == dir && path.is_dir() && found.is_none() => found = Some(path),
            Ok(_) => {
                return Err(io::Error::other(
                    "ambiguous or redirected session directory",
                ))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    found.ok_or(io::Error::new(
        io::ErrorKind::NotFound,
        "session history is missing",
    ))
}

#[cfg(test)]
pub(super) fn check_history(
    mut history: impl BufRead,
    expected: &'static str,
    calls: &BTreeMap<String, StreamCall>,
) -> Result<(), Error> {
    check_history_for(&mut history, expected, calls, ToolSurface::Native)
}

pub(super) fn check_history_for(
    history: &mut dyn BufRead,
    expected: &'static str,
    calls: &BTreeMap<String, StreamCall>,
    surface: ToolSurface,
) -> Result<(), Error> {
    let mut assistant = false;
    for line in history.lines() {
        let line = line?;
        if let Some(model_id) = history_model(&line, calls, surface)? {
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
