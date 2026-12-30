//! Stateless wire-value predicates, envelope validation, scope extraction,
//! and typed fact parsers for Muse call and task rows.

use std::path::Path;

use serde_json::{Map, Value};

use super::super::fault::Check;
use super::super::gate;
use super::super::wire::JsonSource;
use super::super::Error;
use super::schema::{self, Field, OutcomeSite, Shape};
use super::story::{agree, Fact, Outcome, TaskTerminal};
use super::Problem;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ReadWindow {
    pub(super) start: i64,
    pub(super) lines: usize,
}

impl ReadWindow {
    pub(super) fn matches_request(self, offset: Option<i64>, limit: Option<i64>) -> bool {
        let expected_start = offset.unwrap_or(1);
        let max_lines = limit.unwrap_or(500);
        expected_start >= 1
            && self.start == expected_start
            && (1..=2000).contains(&max_lines)
            && self.lines <= max_lines as usize
    }
}

pub(super) struct ReportedFile<'a> {
    pub(super) tool: &'static str,
    pub(super) path: &'a str,
    pub(super) bytes: Option<usize>,
    pub(super) read_window: Option<ReadWindow>,
}

pub(super) fn reported_file(text: &str) -> Option<ReportedFile<'_>> {
    if let Some(written) = text.strip_prefix("wrote ") {
        let (count, path) = written.split_once(" bytes to ")?;
        let bytes: usize = count.parse().ok()?;
        if path.is_empty() || bytes.to_string() != count {
            return None;
        }
        return Some(ReportedFile {
            tool: "write_file",
            path,
            bytes: Some(bytes),
            read_window: None,
        });
    }
    let (path, window) = read_file_window(text)?;
    Some(ReportedFile {
        tool: "read_file",
        path,
        bytes: None,
        read_window: Some(window),
    })
}

fn read_file_window(text: &str) -> Option<(&str, ReadWindow)> {
    let (header, body) = text.split_once('\n')?;
    let path = header
        .strip_prefix("Read text file `")?
        .strip_suffix("`.")?;
    if path.is_empty() {
        return None;
    }
    let mut start = 0;
    let mut expected: Option<i64> = None;
    let mut lines = 0usize;
    for line in body.split('\n') {
        let num = line_number(line)?;
        match expected {
            None => {
                start = num;
                expected = Some(num);
            }
            Some(prev) => {
                let next = prev.checked_add(1)?;
                if num != next {
                    return None;
                }
                expected = Some(next);
            }
        }
        lines += 1;
    }
    Some((path, ReadWindow { start, lines }))
}

fn line_number(line: &str) -> Option<i64> {
    let (num, _) = line.split_once('|')?;
    num.parse::<i64>()
        .ok()
        .filter(|&n| n > 0 && n.to_string() == num)
}

/// The one artifact kind recorded with a `patch_summary`, in every recording.
const PATCH_KIND: &str = "tool_patch";

/// Hold a stored output to itself: `path` ends in the file `uri` names, `id`
/// opens with `kind`, and a patch counts its lines.
pub(super) fn check_artifact(output: &Map<String, Value>, source: JsonSource) -> Result<(), Error> {
    let text = |key: &'static str| {
        output
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| source.fault(Check::Type).within(key))
    };
    let relative = artifact_relative(text("uri")?).ok_or(source.error())?;
    let path = text("path")?;
    if !Path::new(path).ends_with(Path::new("tool-outputs").join(relative)) {
        return Err(source.call_error(path, Problem::ArtifactPath));
    }
    let kind = text("kind")?;
    let named = text("id")?.strip_prefix(kind);
    if !named.is_some_and(|rest| rest.starts_with('-')) {
        return Err(source.error().within("id"));
    }
    if kind == PATCH_KIND && !output.contains_key("patch_summary") {
        return Err(source.fault(Check::Missing).within("patch_summary"));
    }
    Ok(())
}

pub(super) fn check_ignored(member: &str, value: &Value, source: JsonSource) -> Result<(), Error> {
    if mentions_call(member, value) || has_call(value) {
        return Err(source.call_error(member, Problem::UnknownMember));
    }
    Ok(())
}

pub(super) fn check_string_list(value: &Value, source: JsonSource) -> Result<(), Error> {
    let items = value.as_array().ok_or(source.error())?;
    if items.iter().all(Value::is_string) {
        Ok(())
    } else {
        Err(source.error())
    }
}

pub(super) fn check_empty_list(value: &Value, source: JsonSource) -> Result<(), Error> {
    if value.as_array().is_some_and(Vec::is_empty) {
        Ok(())
    } else {
        Err(source.error())
    }
}

pub(super) fn check_todos(value: &Value, source: JsonSource) -> Result<(), Error> {
    gate::todo_count(value).map(|_| ()).ok_or(source.error())
}

pub(super) fn check_intake(command: &Value, source: JsonSource) -> Result<(), Error> {
    let start = command.get("background_tasks").is_some();
    let metadata = command.get("session_metadata").is_some();
    let submit = command.get("acceptance_identity").is_some();
    let prompt = command.get("prompt").is_some();
    match (command["kind"].as_str(), start, metadata, submit, prompt) {
        (Some("session_start"), true, true, false, false)
        | (Some("turn_submit"), false, false, true, true) => Ok(()),
        _ => Err(source.error()),
    }
}

pub(super) fn check_word(value: &Value, word: &str, source: JsonSource) -> Result<(), Error> {
    (value == word).then_some(()).ok_or(source.error())
}

pub(super) fn is_non_tool_task_kind(kind: &str) -> bool {
    kind.starts_with("model.") || kind == "mcp.startup" || kind.starts_with("reminder.agent.")
}

pub(super) fn is_non_tool_idempotency(key: &str) -> bool {
    key.starts_with("model:")
        || key.starts_with("mcp.startup:")
        || key.starts_with("reminder_child:")
}

pub(super) fn is_non_tool_operation(operation: &str) -> bool {
    matches!(
        operation,
        "model.meta.response"
            | "model.unknown.response"
            | "mcp.startup.batch"
            | "reminder.child_run"
    )
}

pub(super) fn requires_call(tag: &str, event: &Value) -> bool {
    match tag {
        "tool.result"
        | "tool_batch.effect.started"
        | "tool_batch.effect.terminal"
        | "task.lifecycle.tool_output_ref" => true,
        "runtime.session" if event["kind"] == "tool_output_ref" => true,
        "runtime.session" | "task.lifecycle.side_effect_intent" => event["operation"]
            .as_str()
            .is_some_and(|operation| operation.starts_with("tool:")),
        _ => false,
    }
}

pub(super) fn wrapper(tag: &str, payload: &Value) -> Option<(&'static Shape, &'static str)> {
    match tag {
        "runtime.session" => match payload.get("kind").and_then(Value::as_str) {
            Some("run") => Some((&schema::DURABLE_RUN, "event")),
            Some("task") => Some((&schema::DURABLE_TASK, "event")),
            Some("security_mode") => Some((&schema::DURABLE_EVENT, "event")),
            Some("agent_tree_initialized") => Some((&schema::DURABLE_RECORD, "record")),
            _ => None,
        },
        "runtime.session.task" => Some((&schema::SESSION_TASK, "event")),
        "tool_batch.effect.started" | "tool_batch.effect.terminal" => {
            Some((&schema::EFFECT, "record"))
        }
        tag if tag.starts_with("task.lifecycle.") => Some((&schema::TASK, "event")),
        _ => None,
    }
}

pub(super) fn event_body<'a>(tag: &str, payload: &'a Value) -> &'a Value {
    match wrapper(tag, payload) {
        Some((_, key)) => &payload[key],
        None => payload,
    }
}

/// Place a fault found in a row's event body on the path from its envelope.
pub(super) fn in_body(error: Error, tag: &str, payload: &Value) -> Error {
    let error = match wrapper(tag, payload) {
        Some((_, key)) => error.within(key),
        None => error,
    };
    error.within("payload")
}

pub(super) fn row_keys<'a>(tag: &str, payload: &'a Value, event: &'a Value) -> (&'a str, &'a str) {
    let payload_kind = payload.get("kind").and_then(Value::as_str).unwrap_or("");
    let event_kind = if wrapper(tag, payload).is_some() {
        event.get("kind").and_then(Value::as_str).unwrap_or("")
    } else {
        ""
    };
    (payload_kind, event_kind)
}

pub(super) fn field(shape: &Shape, member: &str) -> Option<Field> {
    shape.member(member).map(|spec| spec.role)
}

pub(super) fn reject_wrapped_calls(value: &Value, envelope: &str) -> Result<(), Error> {
    let source = JsonSource::Export;
    let object = value.as_object().ok_or(source.error())?;
    for (key, value) in object.iter().filter(|(key, _)| key.as_str() != envelope) {
        if mentions_call(key, value) || has_call(value) {
            return Err(source.call_error(key, Problem::OutsideEnvelope));
        }
    }
    Ok(())
}

pub(super) fn check_required(
    shape: &Shape,
    object: &Map<String, Value>,
    source: JsonSource,
) -> Result<(), Error> {
    for member in shape.members {
        if member.required && !object.contains_key(member.key) {
            return Err(source.fault(Check::Missing).within(member.key));
        }
    }
    Ok(())
}

pub(super) fn check_wrapper<'a>(
    value: &'a Value,
    shape: &Shape,
    body: &str,
    source: JsonSource,
) -> Result<Option<&'a str>, Error> {
    let object = value.as_object().ok_or(source.error())?;
    check_required(shape, object, source)?;
    let mut task_id = None;
    for (member, val) in object {
        if !body.is_empty() && member == body {
            // Every wrapper shape declares its body member (pinned by
            // round9_c1_wrapper_body_and_call_id_invariants_hold).
            let spec = shape.member(member).ok_or(source.error())?;
            if !spec.types.matches(val) {
                return Err(source.fault(Check::Type).within(spec.key));
            }
            continue;
        }
        check_wrapper_member(member, val, shape, &mut task_id, source)?;
    }
    Ok(task_id)
}

pub(super) fn check_member(
    shape: &Shape,
    member: &str,
    val: &Value,
    source: JsonSource,
) -> Result<&'static schema::Member, Error> {
    let spec = shape
        .member(member)
        .ok_or_else(|| source.call_error(member, Problem::UnknownMember))?;
    if let Field::Ignored(reason) = spec.role {
        let _ = reason;
        check_ignored(member, val, source)?;
    }
    if !spec.types.matches(val) {
        return Err(source.fault(Check::Type).within(spec.key));
    }
    Ok(spec)
}

fn check_wrapper_member<'a>(
    member: &str,
    val: &'a Value,
    shape: &Shape,
    task_id: &mut Option<&'a str>,
    source: JsonSource,
) -> Result<(), Error> {
    let spec = check_member(shape, member, val, source)?;
    let seen = wrapped_task(val, spec.role, source).map_err(|error| error.within(spec.key))?;
    if let Some(seen) = seen {
        agree_id(task_id, seen, source)?;
    }
    Ok(())
}

/// The task a wrapper member names, once its own members are checked.
fn wrapped_task(val: &Value, role: Field, source: JsonSource) -> Result<Option<&str>, Error> {
    match role {
        Field::TaskId => nonempty_str(val, source).map(Some),
        Field::Object(child) => check_wrapper(val, child, "", source),
        Field::List(child) => {
            for item in val.as_array().ok_or(source.error())? {
                check_wrapper(item, child, "", source)?;
            }
            Ok(None)
        }
        Field::EmptyList => check_empty_list(val, source).map(|()| None),
        _ => Ok(None),
    }
}

fn agree_id<'a>(
    slot: &mut Option<&'a str>,
    seen: &'a str,
    source: JsonSource,
) -> Result<(), Error> {
    if !agree(slot, seen) {
        return Err(source.call_error(seen, Problem::ConflictingIds));
    }
    Ok(())
}

pub(super) fn check_envelopes<'a>(
    row: &'a Value,
    tag: &str,
    payload: &'a Value,
    source: JsonSource,
) -> Result<Option<&'a str>, Error> {
    check_wrapper(row, &schema::ENVELOPE, "payload", source)?;
    if let Some((wrapper_shape, body)) = wrapper(tag, payload) {
        return check_wrapper(payload, wrapper_shape, body, source)
            .map_err(|error| error.within("payload"));
    }
    Ok(None)
}

pub(super) fn collect_scope<'a>(
    object: &'a Map<String, Value>,
    shape: &Shape,
    call_id: &mut Option<&'a str>,
    task_id: &mut Option<&'a str>,
    idempotency: &mut Option<&'a str>,
    source: JsonSource,
) -> Result<(), Error> {
    for member in shape.members {
        let Some(value) = object.get(member.key) else {
            continue;
        };
        collect_scope_member(value, member.role, call_id, task_id, idempotency, source)
            .map_err(|error| error.within(member.key))?;
    }
    Ok(())
}

pub(super) fn collect_scope_member<'a>(
    value: &'a Value,
    rule: Field,
    call_id: &mut Option<&'a str>,
    task_id: &mut Option<&'a str>,
    idempotency: &mut Option<&'a str>,
    source: JsonSource,
) -> Result<(), Error> {
    match rule {
        Field::TaskId => agree_id(task_id, nonempty_str(value, source)?, source),
        Field::IdempotencyKey => collect_idempotency(value, call_id, idempotency, source),
        Field::Object(shape) if value.is_object() => {
            let child = value.as_object().ok_or(source.error())?;
            collect_scope(child, shape, call_id, task_id, idempotency, source)
        }
        _ => match call_id_member(value, rule, source)? {
            Some(seen) => agree_id(call_id, seen, source),
            None => Ok(()),
        },
    }
}

fn collect_idempotency<'a>(
    value: &'a Value,
    call_id: &mut Option<&'a str>,
    idempotency: &mut Option<&'a str>,
    source: JsonSource,
) -> Result<(), Error> {
    let key = nonempty_str(value, source)?;
    *idempotency = Some(key);
    if let Some(seen) = key.strip_prefix("tool:") {
        if seen.is_empty() {
            return Err(source.error());
        }
        agree_id(call_id, seen, source)?;
    }
    Ok(())
}

pub(super) fn nonempty_str(value: &Value, source: JsonSource) -> Result<&str, Error> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or(source.error())
}

fn call_id_member(value: &Value, rule: Field, source: JsonSource) -> Result<Option<&str>, Error> {
    match rule {
        Field::Id => nonempty_str(value, source).map(Some),
        Field::ArtifactId => nonempty_str(value, source)
            .and_then(|id| artifact_id(id).ok_or(source.error()))
            .map(Some),
        Field::ArtifactUri => nonempty_str(value, source)
            .and_then(|uri| artifact_call(uri).ok_or(source.error()))
            .map(Some),
        _ => Ok(None),
    }
}

pub(super) fn has_call(value: &Value) -> bool {
    match value {
        Value::Object(object) => object
            .iter()
            .any(|(key, value)| mentions_call(key, value) || has_call(value)),
        Value::Array(values) => values.iter().any(has_call),
        _ => false,
    }
}

pub(super) fn has_task(value: &Value) -> bool {
    match value {
        Value::Object(object) => object.iter().any(|(key, value)| {
            matches!(
                key.as_str(),
                "task_id" | "task_stream" | "idempotency_key" | "effect_id"
            ) || has_task(value)
        }),
        Value::Array(values) => values.iter().any(has_task),
        _ => false,
    }
}

pub(super) fn mentions_call(key: &str, value: &Value) -> bool {
    match key {
        "call" | "call_id" | "tool_call_id" | "tool_use_id" => true,
        "idempotency_key" => value.as_str().is_some_and(|text| text.starts_with("tool:")),
        "id" => value.as_str().and_then(artifact_id).is_some(),
        "uri" => value.as_str().and_then(artifact_call).is_some(),
        _ => false,
    }
}

/// The call an artifact ID names: `<kind>-<task>-<call>`, whatever its kind.
fn artifact_id(id: &str) -> Option<&str> {
    let (owner, call) = id.rsplit_once('-')?;
    let (kind, _) = owner.split_once('-')?;
    (!kind.is_empty() && call.starts_with("call_")).then_some(call)
}

fn artifact_call(uri: &str) -> Option<&str> {
    let (_, filename) = artifact_relative(uri)?.split_once('/')?;
    let (id, _) = filename.split_once('-')?;
    id.starts_with("call_").then_some(id)
}

fn artifact_relative(uri: &str) -> Option<&str> {
    // Older evidence anonymizes the local authority in its captured stdout.
    uri.strip_prefix("tool-output://local/")
        .or_else(|| uri.strip_prefix("tool-output://<local>/"))
}

pub(super) fn parse_fact(
    value: &Value,
    rule: Field,
    source: JsonSource,
) -> Result<Option<Fact>, Error> {
    match rule {
        Field::Outcome(site) => parse_outcome(value.as_str().ok_or(source.error())?, site, source),
        Field::Fixed(outcome) => Ok(Some(Fact::Outcome(outcome))),
        Field::FixedTask(terminal) => Ok(Some(Fact::TaskTerminal(terminal))),
        Field::ExitCode => Ok(Some(Fact::ExitCode(value.as_i64().ok_or(source.error())?))),
        Field::Tool | Field::Subject => Ok(Some(named_fact(
            value.as_str().ok_or(source.error())?,
            rule,
        ))),
        _ => text_fact(value, rule, source),
    }
}

fn text_fact(value: &Value, rule: Field, source: JsonSource) -> Result<Option<Fact>, Error> {
    match rule {
        Field::Command => Ok(value.as_str().map(|text| Fact::Command(text.into()))),
        Field::Path if !value.is_null() => Ok(Some(Fact::Path(
            value.as_str().ok_or(source.error())?.into(),
        ))),
        Field::Workdir => Ok(Some(Fact::Workdir(
            value.as_str().ok_or(source.error())?.into(),
        ))),
        Field::Artifact => Ok(Some(Fact::Artifact(
            value.as_str().ok_or(source.error())?.into(),
        ))),
        _ => Ok(None),
    }
}

fn named_fact(text: &str, rule: Field) -> Fact {
    let name = match rule {
        Field::Subject => {
            if let Some(path) = text.strip_prefix("workspace:") {
                return Fact::Path(path.into());
            }
            text.strip_prefix("tool:").unwrap_or(text)
        }
        _ => text,
    };
    Fact::Tool(name.into())
}

fn parse_outcome(text: &str, site: OutcomeSite, source: JsonSource) -> Result<Option<Fact>, Error> {
    match (site, text) {
        (OutcomeSite::Correlation, "success") => Ok(Some(Fact::Outcome(Outcome::Success))),
        (OutcomeSite::Correlation, "failure") => Ok(Some(Fact::Outcome(Outcome::Failure))),
        (OutcomeSite::Completed, "completed") | (OutcomeSite::TaskCompletion, "complete") => {
            Ok(Some(Fact::TaskTerminal(TaskTerminal::Completed)))
        }
        (OutcomeSite::TaskCompletion, "terminal") | (OutcomeSite::Effect, "completed") => Ok(None),
        _ => Err(source.error()),
    }
}
