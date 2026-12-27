//! The result row is the only answer. Tool calls are folded as telemetry.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

pub(super) use super::rows::ToolObjectError;
use super::{
    boxed::ToolSurface,
    launch::Pin,
    rows::{
        Kind, ModelMention, ResultRow, Row, StreamCall, ToolArgs, ToolBody, ToolCallRow,
        ToolSubtype, Usage,
    },
    session,
    wire::{self, req, FieldSchema, Object, Schema},
};
use crate::adapters::{
    escapes::{plain_evidence, without_ansi},
    insert_positive, insert_subset_positive,
    step::{Emitted, Step},
    stream_turn::Line,
};
use crate::secret::{self, BoundSecret};
use crate::RefusalClass;

pub(super) struct Fold {
    pin: Pin,
    surface: ToolSurface,
    line_no: usize,
    last: Last,
    results: usize,
    malformed: Option<Error>,
    model_mismatch: Option<session::Error>,
    session: Option<String>,
    session_mismatch: Option<session::Error>,
    provider_status: Option<(i64, String)>,
    error_message: Option<String>,
    blank_error: bool,
    saw_error: bool,
    calls: BTreeMap<String, StreamCall>,
    worked: bool,
}

#[derive(Default)]
enum Last {
    #[default]
    Empty,
    Incomplete(String),
    Result(Box<ResultRow>),
}

impl Last {
    fn label(&self) -> String {
        match self {
            Self::Empty => "no row".into(),
            Self::Incomplete(label) => label.clone(),
            Self::Result(row) => label_of("result", &row.subtype),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum MalformedDetail {
    #[error("could not be decoded")]
    Decode,
    #[error("has unexpected key '{key}'")]
    UnexpectedKey { key: String },
    #[error("has unexpected key '{key}' (observed {observed}, expected '{expected}')")]
    UnexpectedModelKey {
        key: String,
        observed: String,
        expected: &'static str,
    },
}

impl MalformedDetail {
    fn from_wire(error: wire::Error, expected: &'static str) -> Self {
        match error {
            wire::Error::Key { key, value } if key == "model" => Self::UnexpectedModelKey {
                key,
                observed: value,
                expected,
            },
            wire::Error::Key { key, .. } => Self::UnexpectedKey { key },
            _ => Self::Decode,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("grok turn did not finish with a successful result (last row: {0})")]
    Unfinished(String),
    #[error("grok turn emitted more than one result row")]
    MultipleResults,
    #[error("grok stream line {line} is not a typed JSON row")]
    UnreadableRow { line: usize },
    #[error("grok stream line {line} has unrecorded row type '{kind}'")]
    UnknownRow { line: usize, kind: String },
    #[error("grok stream line {line} of type '{kind}' {detail}")]
    MalformedRow {
        line: usize,
        kind: String,
        detail: MalformedDetail,
    },
    #[error("grok stream line {line} tool_call has unexpected tool keys: {keys}")]
    InvalidToolObject { line: usize, keys: ToolObjectError },
    #[error("grok launch refused (exit {code}, last row: {last}): {first_line}")]
    LaunchRefusal {
        code: i32,
        last: String,
        first_line: String,
    },
    #[error("grok launch exited {code} (last row: {last}): {first_line}")]
    Exit {
        code: i32,
        last: String,
        first_line: String,
    },
    #[error("grok provider refusal (last row: {last}): {first_line}")]
    Provider {
        last: String,
        first_line: String,
        status: Option<i64>,
    },
    #[error("grok turn executed unadmitted tool '{0}'")]
    UnadmittedTool(String),
    #[error("grok turn emitted an error row before finishing")]
    Reported,
    #[error("grok turn stdout could not be read to completion")]
    Unreadable,
    #[error("grok reported an unknown session: {0}")]
    UnknownSession(String),
    #[error(transparent)]
    Session(#[from] session::Error),
}

impl Error {
    pub(super) fn status(&self) -> Option<i64> {
        match self {
            Self::Provider { status, .. } => *status,
            _ => None,
        }
    }

    pub(super) fn class(&self) -> RefusalClass {
        match self {
            Self::Provider {
                status: Some(429), ..
            } => RefusalClass::RateLimit,
            _ => RefusalClass::Other,
        }
    }

    pub(super) fn is_pre_session(&self) -> bool {
        matches!(self, Self::Provider { .. } | Self::LaunchRefusal { .. })
    }

    pub(super) fn should_retract(&self) -> bool {
        matches!(self, Self::UnknownSession(_) | Self::Session(_))
    }
}

impl Fold {
    #[cfg(test)]
    pub(super) fn new(pin: Pin) -> Self {
        Self::new_for(pin, ToolSurface::Native)
    }

    pub(super) fn new_for(pin: Pin, surface: ToolSurface) -> Self {
        Self {
            pin,
            surface,
            line_no: 0,
            last: Last::Empty,
            results: 0,
            malformed: None,
            model_mismatch: None,
            session: None,
            session_mismatch: None,
            provider_status: None,
            error_message: None,
            blank_error: false,
            saw_error: false,
            calls: BTreeMap::new(),
            worked: false,
        }
    }

    pub(super) fn worked(&self) -> bool {
        self.worked
    }

    pub(super) fn take_malformed(&mut self) -> Option<Error> {
        self.malformed.take()
    }

    pub(super) fn read(&mut self, line: &[u8], emit: &mut dyn FnMut(&Emitted)) -> Line {
        self.line_no += 1;
        let Ok(raw) = std::str::from_utf8(line) else {
            return self.fail_decode(Error::UnreadableRow { line: self.line_no });
        };
        let Ok(object) = Object::read(raw) else {
            return self.fail_decode(Error::UnreadableRow { line: self.line_no });
        };
        let Ok(label) = object.field::<String>("type") else {
            return self.fail_decode(Error::UnreadableRow { line: self.line_no });
        };
        let Some(kind) = Kind::from_wire(&label) else {
            return self.fail_decode(Error::UnknownRow {
                line: self.line_no,
                kind: label,
            });
        };
        self.worked |= kind.worked();
        match kind.decode_for(raw, &object, self.surface) {
            Ok((row, model, session)) => {
                if let Some(mention) = model {
                    self.check_model_mention(mention);
                }
                self.check_session(session);
                self.observe(row, emit)
            }
            Err(error) => self.fail_decode(Error::MalformedRow {
                line: self.line_no,
                kind: label,
                detail: MalformedDetail::from_wire(error, self.pin.served),
            }),
        }
    }

    fn fail_decode(&mut self, error: Error) -> Line {
        self.malformed.get_or_insert(error);
        Line::Unsettled
    }

    fn check_model_mention(&mut self, mention: ModelMention) {
        match mention {
            ModelMention::RequestEcho(observed) => {
                if observed != self.pin.request && observed != self.pin.served {
                    self.model_mismatch.get_or_insert(session::Error::Model {
                        observed,
                        expected: self.pin.served,
                    });
                }
            }
            ModelMention::Served(observed) => {
                if let Err(error) = session::check_model(&observed, self.pin.served) {
                    self.model_mismatch.get_or_insert(error);
                }
            }
        }
    }

    fn check_session(&mut self, observed: Option<String>) {
        let Some(observed) = observed else {
            return;
        };
        match &self.session {
            Some(first) if first != &observed => {
                self.session_mismatch
                    .get_or_insert(session::Error::SessionMismatch {
                        first: first.clone(),
                        observed,
                    });
            }
            Some(_) => {}
            None => self.session = Some(observed),
        }
    }

    fn record_provider_status(&mut self, raw: &str) {
        if self.provider_status.is_none() {
            self.provider_status = parse_internal_error_envelope(raw);
        }
    }

    fn observe_result(&mut self, row: ResultRow) {
        self.results += 1;
        self.worked |= row_had_output(&row);
        self.last = Last::Result(Box::new(row));
    }

    fn observe_tool(&mut self, row: ToolCallRow, emit: &mut dyn FnMut(&Emitted)) -> Line {
        let (name, args) = match row.body {
            Ok(ToolBody::Admitted { name, args }) => (name, args),
            Ok(ToolBody::Unadmitted(name)) => {
                return self.fail_decode(Error::UnadmittedTool(name));
            }
            Err(keys) => {
                return self.fail_decode(Error::InvalidToolObject {
                    line: self.line_no,
                    keys,
                });
            }
        };
        if let (ToolSurface::Boxed { server, tool }, ToolArgs::UseTool { tool_name, .. }) =
            (self.surface, &args)
        {
            if *tool_name != ToolSurface::qualified_tool(server, tool) {
                return self.fail_decode(Error::UnadmittedTool(tool_name.clone()));
            }
        }
        let call = StreamCall {
            name: name.clone(),
            args,
        };
        match self.calls.get(&row.call_id) {
            Some(existing) if existing != &call => {
                return self.fail_decode(Error::MalformedRow {
                    line: self.line_no,
                    kind: "tool_call".into(),
                    detail: MalformedDetail::Decode,
                });
            }
            Some(_) => {}
            None => {
                self.calls.insert(row.call_id.clone(), call);
            }
        }
        let step = match row.subtype {
            ToolSubtype::Started => Step::ItemStarted,
            ToolSubtype::Completed => Step::ItemCompleted,
        };
        // One invocation is one judged turn: a tool checkpoint names that
        // positive turn so v9's tool->turn dependency admits it, and carries
        // only seat-record checkpoint fields (decision 0175).
        emit(&Emitted::new(step, json!({"turn": 1, "tool": name})));
        Line::Read
    }

    fn observe(&mut self, row: Row, emit: &mut dyn FnMut(&Emitted)) -> Line {
        match row {
            Row::Result(row) => self.observe_result(*row),
            Row::System(subtype) => {
                self.last = Last::Incomplete(label_of("system", &subtype));
            }
            Row::User => self.last = Last::Incomplete("user".into()),
            Row::Thinking(subtype) => {
                self.last = Last::Incomplete(label_of("thinking", &subtype));
            }
            Row::Assistant => self.last = Last::Incomplete("assistant".into()),
            Row::Error(text) => {
                self.last = Last::Incomplete("error".into());
                self.saw_error = true;
                self.record_provider_status(&text);
                if text.trim().is_empty() {
                    self.blank_error = true;
                } else {
                    self.error_message.get_or_insert(text);
                }
            }
            Row::ToolCall(row) => {
                self.last = Last::Incomplete(label_of("tool_call", row.subtype.as_str()));
                return self.observe_tool(row, emit);
            }
        }
        Line::Read
    }

    pub(super) fn observed_result(&self) -> bool {
        matches!(self.last, Last::Result(_))
    }

    pub(super) fn finish(
        self,
        code: i32,
        stderr: &[u8],
        bindings: &[BoundSecret],
    ) -> Result<Finished, Error> {
        if let Some(error) = self.malformed {
            return Err(error);
        }
        if code != 0 {
            return Err(self.exit(code, stderr, bindings));
        }
        if let Some(error) = self.provider_refusal_for(self.last.label(), stderr, bindings) {
            return Err(error);
        }
        let row = match self.last {
            Last::Result(row) if row_succeeded(&row) => row,
            last => return Err(Error::Unfinished(last.label())),
        };
        if self.saw_error {
            return Err(Error::Reported);
        }
        if let Some(mismatch) = self.model_mismatch {
            return Err(mismatch.into());
        }
        if let Some(mismatch) = self.session_mismatch {
            return Err(mismatch.into());
        }
        if self.results > 1 {
            return Err(Error::MultipleResults);
        }
        Ok(Finished {
            answer: row.result,
            session: self.session.unwrap_or_default(),
            usage: row.usage,
            calls: self.calls,
            surface: self.surface,
        })
    }

    fn provider_refusal_for(
        &self,
        last: String,
        stderr: &[u8],
        bindings: &[BoundSecret],
    ) -> Option<Error> {
        if let Some((status, summary)) = &self.provider_status {
            return Some(Error::Provider {
                last,
                first_line: plain_evidence(summary.as_bytes(), bindings),
                status: Some(*status),
            });
        }
        if self.saw_error && (self.error_message.is_none() || self.blank_error) {
            return None;
        }
        if let Some((status, summary)) = stderr_provider_status_and_summary(stderr) {
            return Some(Error::Provider {
                last,
                first_line: plain_evidence(summary.as_bytes(), bindings),
                status: Some(status),
            });
        }
        if let Some(raw) = self.error_message.as_deref() {
            let clean = plain_evidence(raw.as_bytes(), bindings);
            return Some(Error::Provider {
                last,
                first_line: secret::mask_projected(clean.trim(), bindings),
                status: None,
            });
        }
        None
    }

    fn exit(&self, code: i32, stderr: &[u8], bindings: &[BoundSecret]) -> Error {
        if let Some(summary) =
            unknown_session_summary(self.error_message.as_deref(), stderr, bindings)
        {
            return Error::UnknownSession(summary);
        }
        if let Some(summary) =
            session_conflict_summary(self.error_message.as_deref(), stderr, bindings)
        {
            return Error::Exit {
                code,
                last: self.last.label(),
                first_line: summary,
            };
        }
        if let Some(error) = self.provider_refusal_for(self.last.label(), stderr, bindings) {
            return error;
        }
        if self.saw_error {
            return Error::Reported;
        }
        let launch_refusal = std::str::from_utf8(stderr)
            .ok()
            .is_some_and(|raw| first_non_empty_line(raw).is_some_and(is_launch_refusal_line));
        let masked = plain_evidence(stderr, bindings);
        let first_line = first_non_empty_line(&masked)
            .unwrap_or("no stderr")
            .to_string();
        if launch_refusal {
            return Error::LaunchRefusal {
                code,
                last: self.last.label(),
                first_line,
            };
        }
        Error::Exit {
            code,
            last: self.last.label(),
            first_line,
        }
    }
}

fn summary_from_error_or_stderr(
    error_message: Option<&str>,
    stderr: &[u8],
    bindings: &[BoundSecret],
    matches: impl Fn(&str) -> bool,
    pick_line: impl Fn(&str) -> Option<&str>,
    fallback: &str,
) -> Option<String> {
    if let Some(raw) = error_message.filter(|raw| matches(raw)) {
        let clean = plain_evidence(raw.as_bytes(), bindings);
        return Some(secret::mask_projected(clean.trim(), bindings));
    }
    let text = std::str::from_utf8(stderr).ok()?;
    if !matches(text) {
        return None;
    }
    let masked = plain_evidence(stderr, bindings);
    Some(pick_line(&masked).unwrap_or(fallback).to_string())
}

fn unknown_session_summary(
    error_message: Option<&str>,
    stderr: &[u8],
    bindings: &[BoundSecret],
) -> Option<String> {
    summary_from_error_or_stderr(
        error_message,
        stderr,
        bindings,
        |text| {
            text.contains("No saved copy of session ")
                || text.contains("not found locally, restoring conversation from remote")
        },
        |masked| {
            masked
                .lines()
                .find(|line| line.contains("No saved copy of session "))
                .or_else(|| first_non_empty_line(masked))
        },
        "unknown session",
    )
}

fn session_conflict_summary(
    error_message: Option<&str>,
    stderr: &[u8],
    bindings: &[BoundSecret],
) -> Option<String> {
    summary_from_error_or_stderr(
        error_message,
        stderr,
        bindings,
        |text| {
            (text.contains("Session ID ") && text.contains(" is already in use."))
                || text.contains("Invalid session ID.")
        },
        first_non_empty_line,
        "session id conflict",
    )
}

fn is_launch_refusal_line(line: &str) -> bool {
    if let Some(rest) = line.strip_prefix("error: ") {
        return rest.starts_with("unexpected argument ") || rest.starts_with("invalid value ");
    }
    if let Some(rest) = line.strip_prefix("Error: ") {
        return rest.starts_with("Not signed in.") || is_unknown_model_refusal(rest);
    }
    false
}

fn is_unknown_model_refusal(rest: &str) -> bool {
    rest.strip_prefix("Couldn't set model '")
        .and_then(|after| after.split_once('\''))
        .is_some_and(|(_, tail)| tail.starts_with(": Invalid params: \"unknown model id\""))
}

fn row_succeeded(row: &ResultRow) -> bool {
    row.subtype == "success" && !row.is_error
}

pub(super) const INTERNAL_ERROR_FIELDS: &[FieldSchema] = &[
    req!("http_status", &Schema::Uint),
    req!("message", &Schema::Str),
];
const INTERNAL_ERROR_PREFIX: &str = "Internal error: ";
const INTERNAL_ERROR_OPEN_LINE: &str = "Internal error: {";

fn row_had_output(row: &ResultRow) -> bool {
    row.subtype == "success" || !row.result.is_empty() || row.usage.output_tokens > 0
}

fn parse_internal_error_envelope(raw: &str) -> Option<(i64, String)> {
    let json = raw.strip_prefix(INTERNAL_ERROR_PREFIX)?;
    if !json.starts_with('{') {
        return None;
    }

    let object = Object::read(json).ok()?;
    object.check(INTERNAL_ERROR_FIELDS).ok()?;
    let status: i64 = object.read_opt("http_status").unwrap_or_default();
    let message: String = object.read_opt("message").unwrap_or_default();
    if !(400..=599).contains(&status) || message.trim().is_empty() {
        return None;
    }
    Some((status, message))
}

fn first_non_empty_tail(text: &str) -> Option<&str> {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if !line.trim().is_empty() {
            return Some(&text[offset..]);
        }
        offset += line.len();
    }
    None
}

fn first_non_empty_line(text: &str) -> Option<&str> {
    text.lines().find(|line| !line.trim().is_empty())
}

fn stderr_provider_status_and_summary(raw: &[u8]) -> Option<(i64, String)> {
    let text = std::str::from_utf8(raw).ok()?;
    let tail = first_non_empty_tail(text)?;
    let body = tail.strip_prefix("Error: ")?;
    if body.lines().next() != Some(INTERNAL_ERROR_OPEN_LINE) {
        return None;
    }
    parse_internal_error_envelope(body)
}

fn label_of(kind: &str, subtype: &str) -> String {
    format!("{kind}/{subtype}")
}

pub(super) struct Finished {
    pub(super) answer: String,
    pub(super) session: String,
    usage: Usage,
    pub(super) calls: BTreeMap<String, StreamCall>,
    surface: ToolSurface,
}

impl Finished {
    #[cfg(test)]
    pub(super) fn verify(&self, home: &std::path::Path, pin: Pin) -> Result<(), Error> {
        Ok(session::verify_unretained(
            home,
            &self.session,
            pin.served,
            &self.calls,
            self.surface,
        )?)
    }

    pub(super) fn verify_turn(
        &self,
        home: &std::path::Path,
        pin: Pin,
        expected_session: Option<&str>,
        pre: Option<session::PreTurn<'_>>,
    ) -> Result<Option<session::HistoryProof>, Error> {
        let Some(expected) = expected_session else {
            session::verify_unretained(home, &self.session, pin.served, &self.calls, self.surface)?;
            return Ok(None);
        };
        if self.session != expected {
            return Err(session::Error::SessionMismatch {
                first: expected.into(),
                observed: self.session.clone(),
            }
            .into());
        }
        Ok(Some(session::verify_turn(
            home,
            &self.session,
            pin.served,
            &self.calls,
            self.surface,
            pre,
        )?))
    }

    pub(super) fn telemetry(&self, model: &str) -> Map<String, Value> {
        let input = self
            .usage
            .input_tokens
            .saturating_add(self.usage.cache_read_tokens);
        let output = self.usage.output_tokens;
        let mut meta = Map::from_iter([
            ("model".into(), Value::from(model)),
            (
                "transcript".into(),
                crate::transcript::Transcript::none().value(),
            ),
        ]);
        for (key, count) in [
            ("input_tokens", input),
            ("output_tokens", output),
            ("cache_read_tokens", self.usage.cache_read_tokens),
            ("cache_write_tokens", self.usage.cache_write_tokens),
        ] {
            insert_positive(&mut meta, key, count);
        }
        insert_subset_positive(
            &mut meta,
            "reasoning_output_tokens",
            self.usage.reasoning_tokens,
            output,
        );
        meta
    }

    pub(super) fn emit(self, bindings: &[BoundSecret], emit: &mut dyn FnMut(&Emitted)) -> Value {
        emit(&Emitted::new(Step::TurnCompleted, json!({"turn": 1})));
        Value::from(secret::mask_projected(
            &without_ansi(&self.answer),
            bindings,
        ))
    }
}
