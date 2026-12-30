//! Evidence of the actual provider model, scoped to the turn's single session.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, BufRead, BufReader, Cursor, Read},
    path::{Path, PathBuf},
};

use brokkr_core::seat::{GROK_TRANSCRIPT_FILE, TRANSCRIPT_SOURCE_CAP};
use rustix::fs::{openat, Mode, OFlags, CWD};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use super::{
    boxed::{self, ToolSurface},
    rows::{self, StreamCall},
    wire::{self, opt, req, FieldSchema, Object, Schema},
};
use crate::drivers::durable_home::open_dir;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HistoryProof {
    pub(super) events: Option<boxed::EventsProof>,
    pub(super) bytes_len: usize,
    pub(super) sha256: String,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PreTurn<'a> {
    pub(super) events: Option<boxed::EventsPrefix<'a>>,
    pub(super) bytes_len: usize,
    pub(super) sha256: &'a str,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("grok result has no valid session id for verifying the served model")]
    Session,
    #[error("grok stream changed session id from '{first}' to '{observed}'")]
    SessionMismatch { first: String, observed: String },
    #[error("grok session history could not be verified: {0}")]
    History(#[from] io::Error),
    #[error("grok session history is missing")]
    HistoryMissing,
    #[error("grok session history is ambiguous or redirected")]
    HistoryAmbiguous,
    #[error("grok session history exceeds the bound")]
    HistoryTooLarge,
    #[error("grok session history line is missing a trailing newline")]
    HistoryUnterminated,
    #[error("grok boxed warm rejoin requires a nonempty pre-turn events prefix")]
    MissingEventsPrefix,
    #[error("grok warm rejoin did not append to session history")]
    HistoryUnchanged,
    #[error("grok warm rejoin altered pre-turn session history")]
    HistoryModified,
    #[error("grok session history contains no assistant model")]
    MissingModel,
    #[error("grok served model '{observed}', expected '{expected}'")]
    Model {
        observed: String,
        expected: &'static str,
    },
    #[error("grok session history tool call '{id}' ({tool}) does not match the stream")]
    ToolCallMismatch { id: String, tool: String },
    #[error("grok stream tool call '{id}' ({tool}) is missing from session history")]
    MissingToolCall { id: String, tool: String },
    #[error(transparent)]
    Boxed(#[from] boxed::Error),
}

fn check_history_calls(
    raw_calls: &str,
    calls: &BTreeMap<String, StreamCall>,
    surface: ToolSurface,
    seen: &mut BTreeSet<String>,
) -> Result<(), Error> {
    let items: Vec<&RawValue> = serde_json::from_str(raw_calls)
        .map_err(wire::Error::from)
        .map_err(io::Error::other)?;
    for item in items {
        check_history_call(item.get(), calls, surface, seen)?;
    }
    Ok(())
}

fn check_history_call(
    raw: &str,
    calls: &BTreeMap<String, StreamCall>,
    surface: ToolSurface,
    seen: &mut BTreeSet<String>,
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
        Some(stream_call) if stream_call.name == name && stream_call.args == args => {
            seen.insert(id);
            Ok(())
        }
        _ => Err(Error::ToolCallMismatch { id, tool: name }),
    }
}

fn history_model(
    line: &str,
    calls: &BTreeMap<String, StreamCall>,
    surface: ToolSurface,
    seen: &mut BTreeSet<String>,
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
            check_history_calls(raw_calls, calls, surface, seen)?;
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

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
pub(super) fn verify(
    home: &Path,
    id: &str,
    expected: &'static str,
    calls: &BTreeMap<String, StreamCall>,
) -> Result<(), Error> {
    verify_unretained(home, id, expected, calls, ToolSurface::Native)
}

pub(super) fn verify_unretained(
    home: &Path,
    id: &str,
    expected: &'static str,
    calls: &BTreeMap<String, StreamCall>,
    surface: ToolSurface,
) -> Result<(), Error> {
    let id = uuid::Uuid::try_parse(id).map_err(|_| Error::Session)?;
    let (session_path, session_dir) = open_session_dir(home, &id.hyphenated().to_string())?;
    if let ToolSurface::Boxed { server, tool } = surface {
        boxed::verify_session(&session_path, server, tool, None)?;
    }
    let file = open_history_in(&session_dir)?;
    check_history_for(&mut BufReader::new(file), expected, calls, surface)
}

pub(super) fn verify_turn(
    home: &Path,
    id: &str,
    expected: &'static str,
    calls: &BTreeMap<String, StreamCall>,
    surface: ToolSurface,
    pre: Option<PreTurn<'_>>,
) -> Result<HistoryProof, Error> {
    let id = uuid::Uuid::try_parse(id).map_err(|_| Error::Session)?;
    let (path, bytes) = read_history_bytes(home, &id.hyphenated().to_string())?;
    let events = match surface {
        ToolSurface::Native => None,
        ToolSurface::Boxed { server, tool } => {
            let prefix = pre
                .map(|turn| {
                    turn.events
                        .filter(|prefix| prefix.bytes_len > 0)
                        .ok_or(Error::MissingEventsPrefix)
                })
                .transpose()?;
            Some(boxed::verify_session(&path, server, tool, prefix)?)
        }
    };
    let suffix = match pre {
        Some(pre) => {
            if bytes.len() <= pre.bytes_len {
                return Err(Error::HistoryUnchanged);
            }
            if !bytes[..pre.bytes_len].ends_with(b"\n")
                || sha256_hex(&bytes[..pre.bytes_len]) != pre.sha256
            {
                return Err(Error::HistoryModified);
            }
            &bytes[pre.bytes_len..]
        }
        None => &bytes,
    };
    check_history_for(&mut Cursor::new(suffix), expected, calls, surface)?;
    Ok(HistoryProof {
        events,
        bytes_len: bytes.len(),
        sha256: sha256_hex(&bytes),
    })
}

fn open_workspace_session(
    sessions: &File,
    entry: fs::DirEntry,
    id: &str,
) -> Result<Option<(PathBuf, File)>, Error> {
    if !entry.file_type()?.is_dir() {
        return Ok(None);
    }
    let ws = open_dir(sessions, entry.file_name())?;
    match open_dir(&ws, id) {
        Ok(dir) => Ok(Some((entry.path().join(id), dir))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn open_session_dir(home: &Path, id: &str) -> Result<(PathBuf, File), Error> {
    let canonical = home.canonicalize()?;
    let root = open_dir(CWD, &canonical)?;
    let grok = open_dir(&root, ".grok")?;
    let sessions = open_dir(&grok, "sessions")?;
    let mut found: Option<(PathBuf, File)> = None;
    for entry in fs::read_dir(canonical.join(".grok/sessions"))? {
        if let Some(pair) = open_workspace_session(&sessions, entry?, id)? {
            if found.replace(pair).is_some() {
                return Err(Error::HistoryAmbiguous);
            }
        }
    }
    found.ok_or(Error::HistoryMissing)
}

fn open_history_in(session_dir: &File) -> Result<File, Error> {
    let fd = match openat(
        session_dir,
        GROK_TRANSCRIPT_FILE,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Err(Error::HistoryMissing),
        Err(rustix::io::Errno::LOOP) => return Err(Error::HistoryAmbiguous),
        Err(error) => return Err(io::Error::from(error).into()),
    };
    let file = File::from(fd);
    if !file.metadata()?.is_file() {
        return Err(Error::HistoryAmbiguous);
    }
    Ok(file)
}

pub(super) fn read_history_bytes(home: &Path, id: &str) -> Result<(PathBuf, Vec<u8>), Error> {
    let (path, session_dir) = open_session_dir(home, id)?;
    let file = open_history_in(&session_dir)?;
    let mut bytes = Vec::new();
    file.take(TRANSCRIPT_SOURCE_CAP + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > TRANSCRIPT_SOURCE_CAP {
        return Err(Error::HistoryTooLarge);
    }
    Ok((path, bytes))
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
    let mut seen = BTreeSet::new();
    let mut line = String::new();
    loop {
        line.clear();
        if history.read_line(&mut line)? == 0 {
            break;
        }
        if !line.ends_with('\n') {
            return Err(Error::HistoryUnterminated);
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if let Some(model_id) = history_model(trimmed, calls, surface, &mut seen)? {
            check_model(&model_id, expected)?;
            assistant = true;
        }
    }
    if !assistant {
        return Err(Error::MissingModel);
    }
    for (id, call) in calls {
        if !seen.contains(id.as_str()) {
            return Err(Error::MissingToolCall {
                id: id.clone(),
                tool: call.name.clone(),
            });
        }
    }
    Ok(())
}
