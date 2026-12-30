//! Read every recorded Muse wire object through the closed member table.
//! Production enforces required keys and JSON types on every row and wrapper;
//! call, task and hook evidence flows out as typed facts into one story graph.

mod extract;
pub(super) mod schema;
mod story;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use super::fault::Check;
use super::gate;
use super::wire::{self, JsonSource, TodoReceipt, ToolFailure};
use super::Error;
use extract::{
    check_artifact, check_empty_list, check_envelopes, check_intake, check_member, check_required,
    check_string_list, check_todos, check_word, check_wrapper, collect_scope, event_body, field,
    has_call, has_task, in_body, is_non_tool_idempotency, is_non_tool_operation,
    is_non_tool_task_kind, mentions_call, nonempty_str, parse_fact, reject_wrapped_calls,
    reported_file, requires_call, row_keys,
};
use schema::{Field, OutcomeSite, Shape};
pub(super) use story::Story;
use story::{Fact, Outcome, TaskTerminal};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum Problem {
    #[error("unclassified row kind")]
    UnknownRow,
    #[error("unclassified member")]
    UnknownMember,
    #[error("missing call ID")]
    MissingId,
    #[error("conflicting call IDs")]
    ConflictingIds,
    #[error("conflicting call evidence")]
    ConflictingFacts,
    #[error("no stdout result and matching committed call")]
    Uncommitted,
    #[error("task row is not bound to any call")]
    UnboundTask,
    #[error("tool result has no matching task output")]
    UnmatchedResult,
    #[error("call outside an export envelope")]
    OutsideEnvelope,
    #[error("tool output path disagrees with local URI")]
    ArtifactPath,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target<'a> {
    Call(&'a str),
    Task(&'a str),
}

#[derive(Clone, Copy)]
struct Scope<'a> {
    target: Option<Target<'a>>,
    call_id: Option<&'a str>,
    task_id: Option<&'a str>,
    tool_name: Option<&'a str>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Evidence {
    facts: BTreeMap<String, BTreeSet<Fact>>,
    task_facts: BTreeMap<String, BTreeSet<Fact>>,
    task_bindings: BTreeMap<String, String>,
    idempotency_bindings: BTreeMap<String, String>,
    task_requires_call: BTreeSet<String>,
    non_tool_tasks: BTreeSet<String>,
    mcp_startups: BTreeSet<String>,
    failed_tasks: BTreeMap<String, String>,
    unadmitted_args: BTreeMap<String, BTreeSet<String>>,
    /// Each call's result text, or `None` where the call was denied.
    results: BTreeMap<String, Option<String>>,
    outputs: BTreeMap<String, String>,
    pub(super) hidden_call: bool,
    pub(super) workspace: Option<String>,
}

pub(super) fn validate_hook_input(value: &Value) -> Result<(), Error> {
    check_wrapper(
        value,
        &schema::HOOK_INPUT,
        "tool_input",
        JsonSource::Decision,
    )
    .map(|_| ())
}

pub(super) fn verify_all<'a>(
    sources: &[(JsonSource, &'a Evidence)],
    call_exists: &dyn Fn(&str) -> bool,
    is_blocked: &dyn Fn(&str) -> bool,
    story: &mut Story<'a>,
) -> Result<(), Error> {
    for &(source, evidence) in sources {
        if evidence.hidden_call {
            return Err(Error::Hidden);
        }
        if let Some(reason) = evidence.failure_outside_tools() {
            return Err(Error::Failed(reason.into()));
        }
        evidence.merge_source(source, call_exists, is_blocked, story)?;
    }
    for &(source, evidence) in sources {
        evidence.resolve_tasks(source, story)?;
        evidence.match_results(source, story)?;
    }
    Ok(())
}

impl Evidence {
    pub(super) fn record(&mut self, row: &Value, source: JsonSource) -> Result<(), Error> {
        if row.get("payload_type").is_none() {
            return check_non_envelope(row, source);
        }
        self.observe_workspace(row);
        let tag = row["payload_type"]
            .as_str()
            .ok_or_else(|| source.fault(Check::Type).within("payload_type"))?;
        let payload = &row["payload"];
        let event = event_body(tag, payload);
        let (payload_kind, event_kind) = row_keys(tag, payload, event);
        let Some(spec) = schema::row(source, tag, payload_kind, event_kind) else {
            return check_unknown_row(row, tag, source);
        };
        let wrapper_task = check_envelopes(row, tag, payload, source)?;
        let read = if spec.ignored_reason.is_some() {
            self.record_ignored(row, tag, event, spec.shape, source)
        } else {
            self.record_audited(tag, event_kind, event, spec.shape, wrapper_task, source)
        };
        read.map_err(|error| in_body(error, tag, payload))
    }

    fn record_ignored(
        &mut self,
        row: &Value,
        tag: &str,
        event: &Value,
        shape: &Shape,
        source: JsonSource,
    ) -> Result<(), Error> {
        if has_call(row) || has_task(row) {
            return Err(source.call_error(tag, Problem::UnknownRow));
        }
        if tag == "runtime.command_intake.received" {
            check_intake(&event["record"]["command"], source)?;
        }
        self.read(event, shape, None, source)?;
        Ok(())
    }

    fn record_audited(
        &mut self,
        tag: &str,
        event_kind: &str,
        event: &Value,
        shape: &Shape,
        wrapper_task: Option<&str>,
        source: JsonSource,
    ) -> Result<(), Error> {
        // Only a withheld MCP startup has a durable status without model facets.
        if tag == "runtime.session.task" && event_kind == "status" {
            let task = wrapper_task.ok_or(source.error())?;
            if !self.mcp_startups.contains(task) {
                return Err(source.error());
            }
        }
        if requires_call(tag, event) && !has_call(event) {
            return Err(source.call_error(tag, Problem::MissingId));
        }
        let target = self.read(event, shape, wrapper_task.map(Target::Task), source)?;
        if let Some(target) = target.filter(|_| schema::is_ran_row(tag, event_kind)) {
            self.note_fact(target, Fact::RanRow);
        }
        Ok(())
    }

    fn observe_workspace(&mut self, row: &Value) {
        if row["payload_type"] == "session.workspace_branch.observed" {
            if let Some(root) = row["payload"]["record"]["workspace_root"].as_str() {
                self.workspace = Some(root.into());
            }
        }
    }

    pub(super) fn decision(&mut self, bytes: &[u8], pin: &str) -> Result<(), Error> {
        let source = JsonSource::Decision;
        let value = wire::parse_verified(bytes, pin, source)?;
        self.read(&value, &schema::DECISION, None, source)?;
        Ok(())
    }

    pub(super) fn export_header(raw: &Value) -> Result<(), Error> {
        reject_wrapped_calls(raw, "events")?;
        check_wrapper(raw, &schema::EXPORT_DOC, "events", JsonSource::Export)?;
        Ok(())
    }

    pub(super) fn exported(event: &Value) -> Result<(), Error> {
        let source = JsonSource::Export;
        match event.get("kind").and_then(Value::as_str) {
            Some("record") => {
                reject_wrapped_calls(event, "envelope")?;
                check_wrapper(event, &schema::EXPORT_RECORD, "envelope", source)?;
            }
            Some("retained_frame") => {
                reject_wrapped_calls(event, "envelope")?;
                check_wrapper(event, &schema::EXPORT_RETAINED, "envelope", source)?;
            }
            Some("gap") => {
                reject_wrapped_calls(event, "")?;
                check_wrapper(event, &schema::EXPORT_GAP, "", source)?;
            }
            _ => return Err(source.error()),
        }
        Ok(())
    }

    /// The reason of a failed task that is no tool call's. The model reads a
    /// failed call and goes on; a failed model step is the turn's own failure,
    /// whatever terminal row follows it.
    pub(super) fn failure_outside_tools(&self) -> Option<&str> {
        self.failed_tasks
            .iter()
            .find(|(task, _)| {
                !self.task_requires_call.contains(*task) && !self.task_bindings.contains_key(*task)
            })
            .map(|(_, reason)| reason.as_str())
    }

    fn bind_task(&mut self, task: &str, call: &str, source: JsonSource) -> Result<(), Error> {
        if let Some(existing) = self.task_bindings.get(task) {
            if existing != call {
                return Err(source.call_error(task, Problem::ConflictingIds));
            }
            return Ok(());
        }
        self.task_bindings.insert(task.into(), call.into());
        Ok(())
    }

    fn bind_idempotency(&mut self, key: &str, task: &str, source: JsonSource) -> Result<(), Error> {
        if let Some(existing) = self.idempotency_bindings.get(key) {
            if existing != task {
                return Err(source.call_error(task, Problem::ConflictingIds));
            }
            return Ok(());
        }
        self.idempotency_bindings.insert(key.into(), task.into());
        Ok(())
    }

    fn note_fact(&mut self, target: Target<'_>, fact: Fact) {
        match target {
            Target::Call(id) => {
                self.facts.entry(id.into()).or_default().insert(fact);
            }
            Target::Task(id) => {
                self.task_facts.entry(id.into()).or_default().insert(fact);
            }
        }
    }

    fn read<'a>(
        &mut self,
        value: &'a Value,
        shape: &Shape,
        inherited: Option<Target<'a>>,
        source: JsonSource,
    ) -> Result<Option<Target<'a>>, Error> {
        let object = value.as_object().ok_or(source.error())?;
        check_required(shape, object, source)?;
        let scoped = self.resolve_scope(object, shape, inherited, source)?;
        let (call_id, task_id) = match scoped {
            Some(Target::Call(id)) => {
                self.facts.entry(id.into()).or_default();
                (Some(id), None)
            }
            Some(Target::Task(id)) => (None, Some(id)),
            None => (None, None),
        };
        if matches!(field(shape, "id"), Some(Field::ArtifactId)) {
            check_artifact(object, source)?;
        }
        if matches!(
            field(shape, "kind"),
            Some(Field::Outcome(OutcomeSite::TaskCompletion))
        ) && object.get("kind").and_then(Value::as_str) == Some("terminal")
            && !object.get("terminal").is_some_and(Value::is_object)
        {
            return Err(source.fault(Check::Missing).within("terminal"));
        }
        let scope = Scope {
            target: scoped,
            call_id,
            task_id,
            tool_name: object.get("name").and_then(Value::as_str),
        };
        for (member, val) in object {
            let spec = check_member(shape, member, val, source)?;
            self.member(val, spec.role, scope, source)
                .map_err(|error| error.within(spec.key))?;
        }
        Ok(scoped)
    }

    fn resolve_scope<'a>(
        &mut self,
        object: &'a Map<String, Value>,
        shape: &Shape,
        inherited: Option<Target<'a>>,
        source: JsonSource,
    ) -> Result<Option<Target<'a>>, Error> {
        let (mut call_id, mut task_id) = match inherited {
            Some(Target::Call(id)) => (Some(id), None),
            Some(Target::Task(id)) => (None, Some(id)),
            None => (None, None),
        };
        let mut idempotency = None;
        collect_scope(
            object,
            shape,
            &mut call_id,
            &mut task_id,
            &mut idempotency,
            source,
        )?;
        if let (Some(key), Some(task)) = (idempotency, task_id) {
            self.bind_idempotency(key, task, source)?;
        }
        if let (Some(call), Some(task)) = (call_id, task_id) {
            self.bind_task(task, call, source)?;
            return Ok(Some(Target::Call(call)));
        }
        Ok(call_id
            .map(Target::Call)
            .or_else(|| task_id.map(Target::Task)))
    }

    fn member(
        &mut self,
        value: &Value,
        rule: Field,
        scope: Scope<'_>,
        source: JsonSource,
    ) -> Result<(), Error> {
        match rule {
            Field::Ignored(_) => Ok(()),
            Field::Object(shape) if value.is_object() => {
                self.read(value, shape, scope.target, source).map(|_| ())
            }
            Field::Object(_) => Ok(()),
            Field::Settled(shape) => self.settled(value, shape, scope.target, source),
            Field::List(shape) => self.list_items(value, shape, scope.target, source),
            Field::ObjectOrList(obj_shape, list_shape) => {
                if value.is_object() {
                    self.read(value, obj_shape, scope.target, source)
                        .map(|_| ())
                } else {
                    self.list_items(value, list_shape, scope.target, source)
                }
            }
            Field::StringList => check_string_list(value, source),
            Field::EmptyList => check_empty_list(value, source),
            Field::Args => self.arguments(value, scope, source),
            Field::ResultText => self.result(value, scope.call_id, source),
            Field::OutputChunk => self.output_chunk(value, scope.task_id, source),
            _ => self.task_or_fact(value, rule, scope, source),
        }
    }

    /// No capture shows how a failed call's effect settles. Its body is read as
    /// that failure alone, which every other source must then agree with, and it
    /// may name no call or task.
    fn settled(
        &mut self,
        value: &Value,
        shape: &Shape,
        target: Option<Target<'_>>,
        source: JsonSource,
    ) -> Result<(), Error> {
        if value["kind"] != "failed" {
            return self.read(value, shape, target, source).map(|_| ());
        }
        if has_call(value) || has_task(value) {
            return Err(source.call_error("failed", Problem::UnknownMember));
        }
        let target = target.ok_or(source.error())?;
        self.note_fact(target, Fact::TaskTerminal(TaskTerminal::Failed));
        Ok(())
    }

    fn list_items(
        &mut self,
        value: &Value,
        shape: &Shape,
        target: Option<Target<'_>>,
        source: JsonSource,
    ) -> Result<(), Error> {
        for item in value.as_array().ok_or(source.error())? {
            self.read(item, shape, target, source)?;
        }
        Ok(())
    }

    fn task_or_fact(
        &mut self,
        value: &Value,
        rule: Field,
        scope: Scope<'_>,
        source: JsonSource,
    ) -> Result<(), Error> {
        match rule {
            Field::TaskKind => self.task_kind(value, scope.task_id, source),
            Field::IdempotencyKey => self.idempotency_key(value, scope.task_id, source),
            Field::Operation => self.operation(value, scope, source),
            Field::PolicyDecision => self.policy_decision(value, source),
            Field::Phase => self.mark_phase(value, scope.task_id, source),
            Field::Todos => check_todos(value, source),
            Field::Word(word) => check_word(value, word, source),
            Field::FailureReason => self.task_failed(value, scope.task_id, source),
            _ => self.fact(value, rule, scope.target, source),
        }
    }

    fn arguments(
        &mut self,
        value: &Value,
        scope: Scope<'_>,
        source: JsonSource,
    ) -> Result<(), Error> {
        let encoded = value.as_str().ok_or(source.error())?;
        let parsed = wire::checked_json(encoded.as_bytes(), source)?;
        let object = parsed.as_object().ok_or(source.error())?;
        // Every shape carrying Field::Args requires Field::Id (pinned by
        // round9_c1_wrapper_body_and_call_id_invariants_hold).
        let call_id = scope.call_id.ok_or(source.error())?;
        let admitted = scope.tool_name.and_then(gate::tool_arguments);
        for (key, val) in object {
            if mentions_call(key, val) || has_call(val) {
                return Err(source.call_error(key, Problem::UnknownMember));
            }
            let ok = admitted.is_some_and(|specs| {
                specs
                    .iter()
                    .find(|spec| spec.name == key)
                    .is_some_and(|spec| spec.matches(val))
            });
            if !ok {
                self.unadmitted_args
                    .entry(call_id.into())
                    .or_default()
                    .insert(key.clone());
            }
            self.record_argument_fact(Target::Call(call_id), key, val);
        }
        if let Some(specs) = admitted {
            for spec in specs {
                if !spec.nullable && !object.contains_key(spec.name) {
                    self.unadmitted_args
                        .entry(call_id.into())
                        .or_default()
                        .insert(spec.name.into());
                }
            }
        }
        Ok(())
    }

    fn record_argument_fact(&mut self, target: Target<'_>, key: &str, val: &Value) {
        let Some(text) = val.as_str() else {
            return;
        };
        match key {
            "command" => self.note_fact(target, Fact::Command(text.into())),
            "path" => self.note_fact(target, Fact::Path(text.into())),
            "workdir" => self.note_fact(target, Fact::Workdir(text.into())),
            _ => {}
        }
    }

    fn result(
        &mut self,
        value: &Value,
        call_id: Option<&str>,
        source: JsonSource,
    ) -> Result<(), Error> {
        // Every shape carrying Field::ResultText requires Field::Id (pinned by
        // round9_c1_wrapper_body_and_call_id_invariants_hold).
        let id = call_id.ok_or(source.error())?;
        if self.results.contains_key(id) {
            return Err(source.fault(Check::Repeated));
        }
        let text = decoded_text(value, source)?;
        self.results.insert(id.into(), None);
        if text.starts_with("tool blocked by hook:") {
            // Recorded on tool.result and tool_result_batch_committed only
            // (seat-hook-gate-updated.stdout:35, .session.jsonl:78).
            self.note_fact(Target::Call(id), Fact::Outcome(Outcome::Blocked));
            return Ok(());
        }
        if source == JsonSource::Stream
            && text.starts_with("tool denied:")
            && text.contains("headless run")
        {
            // Recorded on tool.result only (cap-bash-disable-sandbox.ndjson:18).
            self.note_fact(Target::Call(id), Fact::Outcome(Outcome::Failure));
            return Ok(());
        }
        self.parse_tool_output(&text, Target::Call(id), source)?;
        self.results.insert(id.into(), Some(text));
        Ok(())
    }

    fn output_chunk(
        &mut self,
        value: &Value,
        task_id: Option<&str>,
        source: JsonSource,
    ) -> Result<(), Error> {
        // Every shape carrying OutputChunk/TaskKind/IdempotencyKey/Phase requires
        // TaskId and has no Field::Id (pinned by round9_c1_wrapper_body_and_call_id_invariants_hold).
        let tid = task_id.ok_or(source.error())?;
        self.task_requires_call.insert(tid.into());
        let text = decoded_text(value, source)?;
        self.parse_tool_output(&text, Target::Task(tid), source)?;
        if self.outputs.insert(tid.into(), text).is_some() {
            return Err(source.fault(Check::Repeated));
        }
        Ok(())
    }

    fn parse_tool_output(
        &mut self,
        text: &str,
        target: Target<'_>,
        source: JsonSource,
    ) -> Result<(), Error> {
        if let Some(failure) = ToolFailure::read(text) {
            // Recorded on task.lifecycle.output and tool.result, paired with
            // task.lifecycle.failed: an environment failure for bash
            // (cap-bash-default.ndjson:21, :23), any other reason for
            // write_file (cap-perm-readonly.ndjson:27, :49).
            if failure == ToolFailure::Environment {
                self.note_fact(target, Fact::Tool("bash".into()));
            }
            self.note_fact(target, Fact::Outcome(Outcome::Failure));
            self.note_fact(target, Fact::TaskTerminal(TaskTerminal::Failed));
        } else if let Some(file) = reported_file(text) {
            // Recorded for write_file (seat-hook-gate-updated.stdout:92, :94)
            // and read_file (cap-perm-nosandbox-never.ndjson:45, :52).
            self.note_fact(target, Fact::Tool(file.tool.into()));
            self.note_fact(target, Fact::ReportedPath(file.path.into()));
            if let Some(bytes) = file.bytes {
                self.note_fact(target, Fact::WrittenBytes(bytes));
            }
            if let Some(window) = file.read_window {
                self.note_fact(target, Fact::ReadWindow(window));
            }
            self.note_fact(target, Fact::Outcome(Outcome::Success));
        } else {
            // Recorded bash tool outputs and results carry the RESULT_TEXT JSON
            // object (seat-hook-gate-updated.stdout:21, :23, .session.jsonl:52, :55).
            let parsed = wire::checked_json(text.as_bytes(), source)?;
            let Some(receipt) = TodoReceipt::read(&parsed) else {
                return self
                    .read(&parsed, &schema::RESULT_TEXT, Some(target), source)
                    .map(|_| ());
            };
            // Reported for write_todos on both rows (decision 0173 ruling 11).
            self.note_fact(target, Fact::Todos(receipt));
            self.note_fact(target, Fact::Outcome(Outcome::Success));
        }
        Ok(())
    }

    fn task_failed(
        &mut self,
        value: &Value,
        task_id: Option<&str>,
        source: JsonSource,
    ) -> Result<(), Error> {
        let task = task_id.ok_or(source.error())?;
        let reason = value.as_str().ok_or(source.error())?;
        self.failed_tasks.insert(task.into(), reason.into());
        Ok(())
    }

    fn mark_non_tool(&mut self, task_id: Option<&str>, source: JsonSource) -> Result<(), Error> {
        self.non_tool_tasks
            .insert(task_id.ok_or(source.error())?.into());
        Ok(())
    }

    fn task_kind(
        &mut self,
        value: &Value,
        task_id: Option<&str>,
        source: JsonSource,
    ) -> Result<(), Error> {
        let text = value.as_str().ok_or(source.error())?;
        if let Some(tool) = text.strip_prefix("tool.") {
            let tid = task_id.ok_or(source.error())?;
            self.task_requires_call.insert(tid.into());
            self.note_fact(Target::Task(tid), Fact::Tool(tool.into()));
            return Ok(());
        }
        if !is_non_tool_task_kind(text) {
            return Err(source.error());
        }
        if text == "mcp.startup" {
            self.mcp_startups
                .insert(task_id.ok_or(source.error())?.into());
        }
        self.hidden_call |= text.starts_with("reminder.agent.");
        self.mark_non_tool(task_id, source)
    }

    fn idempotency_key(
        &mut self,
        value: &Value,
        task_id: Option<&str>,
        source: JsonSource,
    ) -> Result<(), Error> {
        let text = nonempty_str(value, source)?;
        if text.starts_with("tool:") {
            return Ok(());
        }
        is_non_tool_idempotency(text)
            .then_some(())
            .ok_or(source.error())?;
        self.hidden_call |= text.starts_with("reminder_child:");
        self.mark_non_tool(task_id, source)
    }

    fn operation(
        &mut self,
        value: &Value,
        scope: Scope<'_>,
        source: JsonSource,
    ) -> Result<(), Error> {
        let text = nonempty_str(value, source)?;
        if let Some(tool) = text.strip_prefix("tool:") {
            let target = scope.target.ok_or(source.error())?;
            self.note_fact(target, Fact::Tool(tool.into()));
            return Ok(());
        }
        is_non_tool_operation(text)
            .then_some(())
            .ok_or(source.error())?;
        self.hidden_call |= text == "reminder.child_run";
        self.mark_non_tool(scope.task_id, source)
    }

    fn policy_decision(&mut self, value: &Value, source: JsonSource) -> Result<(), Error> {
        match value.as_str().ok_or(source.error())? {
            "allow:policy" | "not_applicable" | "allow:mcp_configuration_admitted" => Ok(()),
            "allow:llm_judge" | "reminder_child:read_only:subagent_tool_auto_approval" => {
                self.hidden_call = true;
                Ok(())
            }
            _ => Err(source.error()),
        }
    }

    fn mark_phase(
        &mut self,
        value: &Value,
        task_id: Option<&str>,
        source: JsonSource,
    ) -> Result<(), Error> {
        let valid = value.as_str().is_some_and(|text| {
            matches!(
                text,
                "opening_stream" | "stream_succeeded" | "stream_failed"
            )
        });
        if !valid {
            return Err(source.error());
        }
        self.mark_non_tool(task_id, source)
    }

    fn fact(
        &mut self,
        value: &Value,
        rule: Field,
        target: Option<Target<'_>>,
        source: JsonSource,
    ) -> Result<(), Error> {
        let Some(fact) = parse_fact(value, rule, source)? else {
            return Ok(());
        };
        let target = target.ok_or(source.error())?;
        self.note_fact(target, fact);
        Ok(())
    }

    fn merge_source<'a>(
        &'a self,
        source: JsonSource,
        call_exists: &dyn Fn(&str) -> bool,
        is_blocked: &dyn Fn(&str) -> bool,
        story: &mut Story<'a>,
    ) -> Result<(), Error> {
        for (id, keys) in &self.unadmitted_args {
            if !is_blocked(id) {
                let first = keys.iter().next().map_or("", String::as_str);
                return Err(source.call_error(first, Problem::UnknownMember));
            }
        }
        for (id, facts) in &self.facts {
            if !call_exists(id) {
                return Err(source.call_error(id, Problem::Uncommitted));
            }
            for fact in facts {
                story.note(id, fact, source)?;
            }
        }
        self.merge_graph(source, story)
    }

    fn merge_graph<'a>(&'a self, source: JsonSource, story: &mut Story<'a>) -> Result<(), Error> {
        for task in &self.non_tool_tasks {
            story.note_non_tool_task(task, source)?;
        }
        for (task, call) in &self.task_bindings {
            story.bind_task(task, call, source)?;
        }
        for (key, task) in &self.idempotency_bindings {
            story.bind_idempotency(key, task, source)?;
        }
        Ok(())
    }

    fn resolve_tasks<'a>(&'a self, source: JsonSource, story: &mut Story<'a>) -> Result<(), Error> {
        let tasks: BTreeSet<&str> = self
            .task_facts
            .keys()
            .chain(self.task_requires_call.iter())
            .chain(self.task_bindings.keys())
            .map(String::as_str)
            .collect();
        for task in tasks {
            let Some(call_id) = story.call_for_task(task) else {
                if self.task_requires_call.contains(task) || !story.is_non_tool_task(task) {
                    return Err(source.call_error(task, Problem::UnboundTask));
                }
                continue;
            };
            for fact in self.task_facts.get(task).into_iter().flatten() {
                story.note(call_id, fact, source)?;
            }
        }
        Ok(())
    }

    /// Hold every result of a call that ran to the output of that call's own
    /// task, whatever order the tasks ended in.
    fn match_results(&self, source: JsonSource, story: &Story<'_>) -> Result<(), Error> {
        for (call, result) in &self.results {
            let Some(text) = result else { continue };
            let output = story
                .task_for_call(call)
                .and_then(|task| self.outputs.get(task))
                .ok_or_else(|| source.call_error(call, Problem::UnmatchedResult))?;
            if output != text {
                return Err(source.call_error(call, Problem::ConflictingFacts));
            }
        }
        Ok(())
    }
}

fn check_non_envelope(row: &Value, source: JsonSource) -> Result<(), Error> {
    if row.get("retained_frame").is_some() {
        check_wrapper(row, &schema::RETAINED_FRAME, "", source)?;
    } else if row.get("retained_marker").is_some() {
        check_wrapper(row, &schema::SESSION_GAP, "", source)?;
    } else {
        return Err(source.fault(Check::Missing).within("payload_type"));
    }
    Ok(())
}

fn check_unknown_row(row: &Value, tag: &str, source: JsonSource) -> Result<(), Error> {
    check_wrapper(row, &schema::ENVELOPE, "payload", source)?;
    if schema::has_tag(source, tag) || has_call(row) || has_task(row) {
        return Err(source.call_error(tag, Problem::UnknownRow));
    }
    Ok(())
}

fn decoded_text(value: &Value, source: JsonSource) -> Result<String, Error> {
    let text = value.as_str().ok_or(source.error())?;
    Ok(crate::adapters::escapes::without_ansi(text))
}
