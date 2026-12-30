//! Bind every task that can run to the negotiated server, an observed
//! foreground response, the startup batch or one accounted reminder.
use std::collections::{BTreeMap, BTreeSet};

use super::{
    msp::{engine_tool, ENGINE},
    require,
    wire::{BatchResult, Usage},
    Artifact, Body, Effect, EffectKind, End, Error, Identity, Model, Reconfigured, ResultKind, Row,
    Totals, Turn,
};

mod schema;
pub(super) use schema::Runtime;
use schema::{
    Attribution, Committed, Event, Failure, Family, Kind, Mode, Origin, Owner, OwnerType, Quantity,
    Toolset,
};

#[derive(PartialEq, Eq)]
enum Action {
    Propose,
    Accept,
    Schedule,
    Intent,
    Start,
    Effect,
    Return(ResultKind),
    Fail,
    Output,
    Complete,
    Reject,
}

#[derive(Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Opening,
    Running,
    Terminal,
    Ended,
}

#[derive(Default)]
pub(super) struct Ledger {
    sequence: u64,
    attempts: usize,
    streaming: BTreeSet<String>,
    succeeded: BTreeSet<String>,
    refs: BTreeMap<String, usize>,
    phase: Phase,
    tools: BTreeSet<String>,
    committed: BTreeSet<String>,
    results: BTreeSet<String>,
    tasks: BTreeMap<String, Vec<Action>>,
    linked: BTreeSet<String>,
    startup: Option<String>,
    models: BTreeSet<String>,
    responses: Vec<Usage>,
    main: Vec<Usage>,
    reminder: Option<Usage>,
    child_linked: bool,
    answer: String,
}

impl Ledger {
    pub(super) fn new(sequence: u64) -> Self {
        Self {
            sequence,
            ..Self::default()
        }
    }

    pub(super) fn record(&mut self, row: Row, turn: &Turn) -> Result<(), Error> {
        require(
            self.phase != Phase::Ended && row.sequence > self.sequence,
            Error::Continuity,
        )?;
        self.sequence = row.sequence;
        match row.body {
            Body::Metadata(_) => Ok(()),
            Body::Catalog { entries } => Self::catalog(entries),
            Body::Reconfigured { record } => self.reconfigured(record),
            Body::Model { record } => self.model_configured(record, turn),
            Body::Effect { record, run_id } => self.effect(record, &run_id, turn),
            Body::Runtime(runtime) => self.runtime(runtime, turn, false),
            Body::Startup(runtime) => self.runtime(runtime, turn, true),
            Body::End { record } => self.end(record, turn),
        }
    }

    fn catalog(entries: Vec<Identity>) -> Result<(), Error> {
        for tool in entries {
            require(
                tool.server_name == ENGINE
                    && tool.canonical_id == format!("mcp__{ENGINE}__{}", tool.raw_tool_name),
                Error::Admission,
            )?;
        }
        Ok(())
    }

    fn reconfigured(&self, record: Reconfigured) -> Result<(), Error> {
        require(
            self.phase == Phase::Opening
                && record.apply_outcome == "completed"
                && [record.previous, record.effective].iter().all(|selection| {
                    selection.provider_id == "meta" && selection.model_id == selection.display_label
                }),
            Error::Continuity,
        )
    }

    fn model_configured(&mut self, record: Model, turn: &Turn) -> Result<(), Error> {
        require(
            self.phase == Phase::Opening
                && record.command_id == turn.id
                && record.provider_id == "meta",
            Error::SessionLog,
        )?;
        self.phase = Phase::Running;
        Ok(())
    }

    fn effect(&mut self, record: Effect, run_id: &str, turn: &Turn) -> Result<(), Error> {
        let tool = turn.tools.get(&record.call_id).ok_or(Error::SessionLog)?;
        require(
            !tool.unknown() && tool.task == record.task_id && run_id == turn.id,
            Error::SessionLog,
        )?;
        let action = match record.kind {
            EffectKind::Started => {
                require(
                    record.tool_name.as_ref() == Some(&tool.call.tool),
                    Error::SessionLog,
                )?;
                Action::Effect
            }
            EffectKind::Terminal { outcome } => {
                self.refs
                    .insert(record.task_id.clone(), outcome.output_ref_count);
                Action::Return(outcome.result()?)
            }
        };
        self.action(record.task_id, action);
        Ok(())
    }

    fn end(&mut self, record: End, turn: &Turn) -> Result<(), Error> {
        require(
            self.phase == Phase::Terminal
                && record.exit_reason == "clean"
                && record.session_id == turn.session.to_string(),
            Error::SessionLog,
        )?;
        self.phase = Phase::Ended;
        Ok(())
    }

    fn runtime(&mut self, runtime: Runtime, turn: &Turn, startup: bool) -> Result<(), Error> {
        if runtime.kind == Some(Kind::SessionStartIntakeV4) {
            return require(
                !startup && runtime.event.is_none() && self.phase == Phase::Opening,
                Error::SessionLog,
            );
        }
        require(self.phase != Phase::Terminal, Error::SessionLog)?;
        if !startup {
            require(
                self.phase == Phase::Running && runtime.run_id.as_ref() == Some(&turn.id),
                Error::SessionLog,
            )?;
        }
        let event = runtime.event.ok_or(Error::SessionLog)?;
        if startup || runtime.kind == Some(Kind::Task) {
            let id = runtime.task_id.ok_or(Error::SessionLog)?;
            // The proposal establishes the sole startup id before task
            // checks the source of every row, including the proposal.
            if let Event::Proposed { task_kind, .. } = &event {
                self.propose(&id, task_kind, turn, startup)?;
            }
            return self.task(id, event, turn, startup);
        }
        require(runtime.kind == Some(Kind::Run), Error::SessionLog)?;
        self.run(event, turn)
    }

    fn run(&mut self, event: Event, turn: &Turn) -> Result<(), Error> {
        match event {
            Event::Started { task_id: None } | Event::Detail => Ok(()),
            Event::TaskStreamLinked {
                task_id,
                execution_mode,
                display,
            } => self.link_task_stream(task_id, execution_mode, display.is_some(), turn),
            Event::ModelRequestConfigured { toolset, .. } => self.configure_tools(toolset),
            Event::ModelCompleted { usage } => {
                self.responses.push(usage);
                Ok(())
            }
            Event::AssistantMessageCommitted { text } => {
                self.answer = text;
                Ok(())
            }
            Event::AssistantToolCallsCommitted { tool_calls } => self.commit(tool_calls, turn),
            Event::ToolResultBatchCommitted { results } => self.results(results, turn),
            Event::GoalUsageAttribution { record } => self.attribute(record, turn),
            Event::MemoryReminderChildSessionLinked {
                task_id,
                child_session_id,
                reminder_agent_id,
                parent_session_id,
                parent_run_id,
            } => self.link_reminder_child(
                (&task_id, &child_session_id, &reminder_agent_id),
                (&parent_session_id, &parent_run_id),
                turn,
            ),
            Event::Terminal { terminal } => self.run_terminal(&terminal),
            Event::Proposed { .. }
            | Event::Accepted { .. }
            | Event::Scheduled { .. }
            | Event::SideEffectIntent { .. }
            | Event::Started { task_id: Some(_) }
            | Event::Status { .. }
            | Event::Output { .. }
            | Event::Failed { .. }
            | Event::ToolOutputRef { .. }
            | Event::Completed { .. }
            | Event::Rejected { .. } => Err(Error::SessionLog),
        }
    }

    fn link_task_stream(
        &mut self,
        task_id: String,
        execution_mode: Mode,
        has_display: bool,
        turn: &Turn,
    ) -> Result<(), Error> {
        let reminder = turn.reminder.as_ref().is_some_and(|r| r.task == task_id);
        require(
            matches!(execution_mode, Mode::Background) == reminder
                && has_display == reminder
                && self.linked.insert(task_id),
            Error::Hidden,
        )
    }

    fn configure_tools(&mut self, toolset: Toolset) -> Result<(), Error> {
        require(
            self.tools.is_empty()
                && !toolset.active_tools.is_empty()
                && toolset.active_tools.iter().all(|tool| engine_tool(tool)),
            Error::Admission,
        )?;
        self.tools.extend(toolset.active_tools);
        Ok(())
    }

    fn link_reminder_child(
        &mut self,
        (task_id, child_session_id, reminder_agent_id): (&str, &str, &str),
        (parent_session_id, parent_run_id): (&str, &str),
        turn: &Turn,
    ) -> Result<(), Error> {
        let child = turn.reminder.as_ref().ok_or(Error::Hidden)?;
        require(
            !self.child_linked
                && (task_id, child_session_id, reminder_agent_id)
                    == (child.task.as_str(), child.child.as_str(), "goal-reminder")
                && (parent_session_id, parent_run_id)
                    == (turn.session.to_string().as_str(), turn.id.as_str()),
            Error::Hidden,
        )?;
        self.child_linked = true;
        Ok(())
    }

    fn run_terminal(&mut self, terminal: &str) -> Result<(), Error> {
        require(terminal == "completed", Error::TurnFailed)?;
        self.phase = Phase::Terminal;
        Ok(())
    }

    fn commit(&mut self, calls: Vec<Committed>, turn: &Turn) -> Result<(), Error> {
        for call in calls {
            let tool = turn.tools.get(&call.call_id).ok_or(Error::SessionLog)?;
            require(
                (&tool.call.tool, &tool.call.args) == (&call.name, &call.args)
                    && (tool.unknown() || self.tools.contains(&call.name))
                    && self.committed.insert(call.call_id),
                Error::SessionLog,
            )?;
        }
        Ok(())
    }

    fn results(&mut self, results: Vec<BatchResult>, turn: &Turn) -> Result<(), Error> {
        for result in results {
            let tool = turn
                .tools
                .get(&result.tool_call_id)
                .ok_or(Error::SessionLog)?;
            require(
                tool.output.as_ref() == Some(&result.text)
                    && self.committed.contains(&result.tool_call_id)
                    && self.results.insert(result.tool_call_id),
                Error::SessionLog,
            )?;
        }
        Ok(())
    }

    fn attribute(&mut self, record: Attribution, turn: &Turn) -> Result<(), Error> {
        let owner = record.owner;
        let q = record.quantity;
        require(owner.run_id == turn.id, Error::Hidden)?;
        if matches!(owner.owner_type, OwnerType::MainRoot) {
            require(
                (owner.owner_id.as_str(), owner.requester_kind.as_str()) == ("main-root", "main"),
                Error::Hidden,
            )?;
        }
        match (&owner.owner_type, record.usage_family) {
            (OwnerType::MainRoot, Family::Tool) => require(
                !q.reported
                    && q.main_llm_steps == 0
                    && q.total_tokens == 0
                    && q.tokens == Usage::default(),
                Error::Hidden,
            ),
            (OwnerType::MainRoot, Family::Provider) => {
                require(q.reported && q.main_llm_steps == 1, Error::Hidden)?;
                self.main.push(q.tokens);
                Ok(())
            }
            (OwnerType::ReminderChild, Family::Provider) => {
                self.attribute_reminder(&owner, q, turn)
            }
            (OwnerType::ReminderChild, Family::Tool) => Err(Error::Hidden),
        }
    }

    fn attribute_reminder(&mut self, owner: &Owner, q: Quantity, turn: &Turn) -> Result<(), Error> {
        let reminder = turn.reminder.as_ref().ok_or(Error::Hidden)?;
        require(
            self.child_linked
                && (
                    &owner.owner_id,
                    owner.requester_kind.as_str(),
                    q.reported,
                    q.main_llm_steps,
                ) == (&reminder.child, "reminder", true, 0)
                && reminder.usage.as_ref() == Some(&q.tokens)
                && self.reminder.replace(q.tokens).is_none(),
            Error::Hidden,
        )
    }

    fn action(&mut self, id: String, action: Action) {
        self.tasks.entry(id).or_default().push(action);
    }

    fn task(&mut self, id: String, event: Event, turn: &Turn, startup: bool) -> Result<(), Error> {
        require(
            startup == (self.startup.as_ref() == Some(&id)),
            Error::SessionLog,
        )?;
        match simple_task_action(event) {
            SimpleTask::Action(task, action) => self.record_task_action(id, task, action),
            SimpleTask::Other(event) => self.task_event(id, event, turn),
        }
    }

    fn record_task_action(
        &mut self,
        id: String,
        task: String,
        action: Action,
    ) -> Result<(), Error> {
        require(id == task, Error::SessionLog)?;
        self.action(id, action);
        Ok(())
    }

    fn task_event(&mut self, id: String, event: Event, turn: &Turn) -> Result<(), Error> {
        use Action::*;
        match event {
            Event::Scheduled {
                task_id,
                idempotency_key,
            } => self.task_intent((id, task_id), None, &idempotency_key, Schedule, turn),
            Event::SideEffectIntent {
                task_id,
                operation,
                policy_decision,
                idempotency_key,
            } => self.task_intent(
                (id, task_id),
                Some((&operation, &policy_decision)),
                &idempotency_key,
                Intent,
                turn,
            ),
            Event::Status { task_id, details } => self.task_status(&id, &task_id, details),
            Event::ToolOutputRef {
                task_id,
                output_ref,
            } => self.task_artifact(&id, &task_id, output_ref, turn),
            Event::Output {
                task_id,
                chunk,
                final_result,
            } => self.task_output(id, &task_id, chunk, final_result, turn),
            Event::Rejected {
                task_id,
                origin,
                failure_kind,
            } => self.task_rejected(id, task_id, origin, failure_kind, turn),
            Event::Proposed { .. }
            | Event::Accepted { .. }
            | Event::Started { .. }
            | Event::Failed { .. }
            | Event::Completed { .. }
            | Event::Detail
            | Event::TaskStreamLinked { .. }
            | Event::ModelRequestConfigured { .. }
            | Event::ModelCompleted { .. }
            | Event::AssistantMessageCommitted { .. }
            | Event::AssistantToolCallsCommitted { .. }
            | Event::ToolResultBatchCommitted { .. }
            | Event::GoalUsageAttribution { .. }
            | Event::MemoryReminderChildSessionLinked { .. }
            | Event::Terminal { .. } => Err(Error::SessionLog),
        }
    }

    fn task_intent(
        &mut self,
        (id, task): (String, String),
        intent: Option<(&str, &str)>,
        key: &str,
        action: Action,
        turn: &Turn,
    ) -> Result<(), Error> {
        self.intent(&id, intent, key, turn)?;
        self.record_task_action(id, task, action)
    }

    fn task_status(
        &mut self,
        id: &str,
        task: &str,
        details: Option<super::wire::Details>,
    ) -> Result<(), Error> {
        require(id == task && self.tasks.contains_key(id), Error::SessionLog)?;
        self.status(id, details)
    }

    fn task_artifact(
        &mut self,
        id: &str,
        task: &str,
        output_ref: Artifact,
        turn: &Turn,
    ) -> Result<(), Error> {
        require(id == task, Error::SessionLog)?;
        self.artifact(id, output_ref, turn)
    }

    fn task_output(
        &mut self,
        id: String,
        task: &str,
        chunk: String,
        final_result: bool,
        turn: &Turn,
    ) -> Result<(), Error> {
        if !self.output(&id, task, chunk, final_result, turn)? {
            return Ok(());
        }
        self.action(id, Action::Output);
        Ok(())
    }

    fn task_rejected(
        &mut self,
        id: String,
        task: String,
        origin: Origin,
        failure_kind: Failure,
        turn: &Turn,
    ) -> Result<(), Error> {
        let tool = turn
            .tools
            .get(&origin.tool_call_id)
            .ok_or(Error::SessionLog)?;
        require(
            (
                &tool.task,
                tool.unknown(),
                failure_kind.kind.as_str(),
                failure_kind.bad_args_kind.as_str(),
            ) == (&id, true, "bad_arguments", "unknown_tool"),
            Error::SessionLog,
        )?;
        self.record_task_action(id, task, Action::Reject)
    }

    fn output(
        &self,
        id: &str,
        task: &str,
        chunk: String,
        final_result: bool,
        turn: &Turn,
    ) -> Result<bool, Error> {
        let tool = turn
            .tools
            .values()
            .find(|t| t.task == id)
            .ok_or(Error::SessionLog)?;
        require(task == id, Error::SessionLog)?;
        if final_result {
            require(
                tool.output.as_ref() == Some(&chunk) && super::valid_result(&chunk, tool.failed()),
                Error::SessionLog,
            )?;
        } else {
            require(
                matches!(
                    self.tasks.get(id).and_then(|actions| actions.last()),
                    Some(Action::Effect | Action::Return(_))
                ),
                Error::SessionLog,
            )?;
        }
        Ok(final_result)
    }

    fn status(&mut self, id: &str, details: Option<super::wire::Details>) -> Result<(), Error> {
        match details.and_then(|d| d.phase).as_deref() {
            Some("opening_stream") => {
                require(
                    self.models.contains(id)
                        && !self.succeeded.contains(id)
                        && self.streaming.insert(id.into()),
                    Error::Hidden,
                )?;
                self.attempts += 1;
            }
            Some(phase @ ("retry_scheduled" | "stream_failed" | "stream_succeeded")) => {
                if phase == "stream_succeeded" {
                    self.succeeded.insert(id.into());
                }
                require(self.streaming.remove(id), Error::Hidden)?;
            }
            _ => (),
        }
        Ok(())
    }

    fn artifact(&mut self, id: &str, artifact: Artifact, turn: &Turn) -> Result<(), Error> {
        let tool = turn
            .tools
            .values()
            .find(|t| t.task == id)
            .ok_or(Error::SessionLog)?;
        let call = &tool.call.call_id;
        let remaining = self.refs.get_mut(id).ok_or(Error::SessionLog)?;
        require(
            artifact.id == format!("{}-{id}-{call}", artifact.kind)
                && artifact
                    .uri
                    .starts_with(&format!("tool-output://local/{id}/{call}-"))
                && matches!(
                    self.tasks[id].last(),
                    Some(Action::Return(_) | Action::Output)
                ),
            Error::SessionLog,
        )?;
        *remaining = remaining.checked_sub(1).ok_or(Error::SessionLog)?;
        Ok(())
    }

    fn propose(&mut self, id: &str, kind: &str, turn: &Turn, startup: bool) -> Result<(), Error> {
        let known = match kind {
            "mcp.startup" => startup && self.startup.replace(id.into()).is_none(),
            "model.meta.response" => self.models.insert(id.into()),
            "reminder.agent.goal-reminder" => turn.reminder.as_ref().is_some_and(|r| r.task == id),
            name => turn
                .tools
                .values()
                .any(|t| t.task == id && name.strip_prefix("tool.") == Some(&t.call.tool)),
        };
        require(known, Error::Hidden)
    }

    fn intent(
        &self,
        id: &str,
        intent: Option<(&str, &str)>,
        key: &str,
        turn: &Turn,
    ) -> Result<(), Error> {
        let (expected, policy, valid) = if self.startup.as_deref() == Some(id) {
            (
                "mcp.startup.batch".into(),
                "allow:mcp_configuration_admitted",
                key.starts_with("mcp.startup:"),
            )
        } else if self.models.contains(id) {
            (
                "model.meta.response".into(),
                "not_applicable",
                key == format!("model:{}:{id}", turn.id),
            )
        } else if turn.reminder.as_ref().is_some_and(|r| r.task == id) {
            (
                "reminder.child_run".into(),
                "reminder_child:read_only:subagent_tool_auto_approval",
                key == "reminder_child:goal-reminder:1",
            )
        } else {
            let tool = turn
                .tools
                .values()
                .find(|t| t.task == id && !t.unknown())
                .ok_or(Error::SessionLog)?;
            (
                format!("tool:{}", tool.call.tool),
                "allow:policy",
                key == format!("tool:{}", tool.call.call_id),
            )
        };
        require(
            valid && intent.is_none_or(|pair| pair == (expected.as_str(), policy)),
            Error::Hidden,
        )
    }

    fn check(&mut self, id: &str, expected: &[Action]) -> Result<(), Error> {
        require(
            self.linked.remove(id) && self.tasks.remove(id).as_deref() == Some(expected),
            Error::SessionLog,
        )
    }

    fn check_tasks(&mut self, turn: &Turn) -> Result<(), Error> {
        use Action::*;
        let startup = self.startup.take().ok_or(Error::Admission)?;
        self.check(
            &startup,
            &[Propose, Accept, Schedule, Intent, Start, Complete],
        )?;
        let model = [Propose, Accept, Intent, Start, Complete];
        for id in std::mem::take(&mut self.models) {
            self.check(&id, &model)?;
        }
        if let Some(reminder) = &turn.reminder {
            self.check(&reminder.task, &model)?;
        }
        for tool in turn.tools.values() {
            if tool.unknown() {
                self.check(&tool.task, &[Propose, Reject])?;
            } else {
                let (outcome, terminal) = if tool.failed() {
                    (ResultKind::Failed, Fail)
                } else {
                    (ResultKind::Succeeded, Complete)
                };
                self.check(
                    &tool.task,
                    &[
                        Propose,
                        Accept,
                        Schedule,
                        Intent,
                        Start,
                        Effect,
                        Return(outcome),
                        Output,
                        terminal,
                    ],
                )?;
            }
        }
        require(
            self.linked.is_empty() && self.tasks.is_empty(),
            Error::Hidden,
        )
    }

    pub(super) fn finish(mut self, turn: &Turn) -> Result<Totals, Error> {
        require(
            self.refs.values().all(|n| *n == 0)
                && self.phase == Phase::Ended
                && !self.tools.is_empty()
                && self.answer == turn.answer
                && self.results.len() == turn.tools.len(),
            Error::SessionLog,
        )?;
        require(
            self.attempts == turn.attempts
                && self.streaming.is_empty()
                && self.succeeded == self.models
                && self.responses == turn.usage
                && self.main == self.responses
                && self.models.len() == turn.usage.len()
                && self.reminder.is_some() == turn.reminder.is_some(),
            Error::Hidden,
        )?;
        self.check_tasks(turn)?;
        self.main.extend(self.reminder);
        Ok(Totals {
            models: self.main,
            ..Totals::default()
        })
    }
}

enum SimpleTask<'a> {
    Action(String, Action),
    Other(Event<'a>),
}

fn simple_task_action(event: Event<'_>) -> SimpleTask<'_> {
    use Action::*;
    match event {
        Event::Proposed { task_id, .. } => SimpleTask::Action(task_id, Propose),
        Event::Accepted { task_id } => SimpleTask::Action(task_id, Accept),
        Event::Started {
            task_id: Some(task),
        } => SimpleTask::Action(task, Start),
        Event::Failed { task_id } => SimpleTask::Action(task_id, Fail),
        Event::Completed { task_id } => SimpleTask::Action(task_id, Complete),
        other => SimpleTask::Other(other),
    }
}
