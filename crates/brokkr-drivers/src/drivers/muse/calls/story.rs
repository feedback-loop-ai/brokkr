//! Cross-source agreement model and unified task-to-call binding graph across
//! stdout, the session log, the export and the gate decision log.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::super::gate::ShellInput;
use super::super::wire::{JsonSource, TodoReceipt};
use super::super::Error;
use super::extract::ReadWindow;
use super::Problem;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in super::super) enum Outcome {
    Success,
    Failure,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in super::super) enum TaskTerminal {
    Completed,
    Failed,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Fact {
    Tool(String),
    Command(String),
    Path(String),
    ReportedPath(String),
    WrittenBytes(usize),
    ReadWindow(ReadWindow),
    Todos(TodoReceipt),
    Workdir(String),
    Artifact(String),
    Outcome(Outcome),
    TaskTerminal(TaskTerminal),
    ExitCode(i64),
    RanRow,
}

#[derive(Default)]
pub(in super::super) struct Story<'a> {
    calls: BTreeMap<&'a str, Call<'a>>,
    task_to_call: BTreeMap<&'a str, &'a str>,
    call_to_task: BTreeMap<&'a str, &'a str>,
    idempotency_to_task: BTreeMap<&'a str, &'a str>,
    non_tool_tasks: BTreeSet<&'a str>,
    workspace: Option<&'a Path>,
}

#[derive(Default)]
struct Call<'a> {
    tool: Option<&'a str>,
    command: Option<&'a str>,
    path: Option<&'a str>,
    reported: Option<&'a str>,
    written_bytes: Option<usize>,
    read_window: Option<ReadWindow>,
    todos: Option<TodoReceipt>,
    workdir: Option<&'a str>,
    artifact: Option<&'a str>,
    outcome: Option<Outcome>,
    task_terminal: Option<TaskTerminal>,
    exit_code: Option<i64>,
    ran_row: bool,
    input: Option<ShellInput>,
}

impl<'a> Story<'a> {
    pub(in super::super) fn in_workspace(workspace: Option<&'a str>) -> Self {
        Self {
            workspace: workspace.map(Path::new),
            ..Self::default()
        }
    }

    pub(in super::super) fn commit(
        &mut self,
        id: &'a str,
        tool: &'a str,
        input: Option<ShellInput>,
    ) {
        self.calls.insert(
            id,
            Call {
                tool: Some(tool),
                input,
                ..Call::default()
            },
        );
    }

    pub(super) fn bind_task(
        &mut self,
        task: &'a str,
        call: &'a str,
        source: JsonSource,
    ) -> Result<(), Error> {
        if self.non_tool_tasks.contains(task) {
            return Err(source.call_error(call, Problem::ConflictingFacts));
        }
        if self
            .task_to_call
            .get(task)
            .is_some_and(|existing| *existing != call)
        {
            return Err(source.call_error(task, Problem::ConflictingIds));
        }
        if self
            .call_to_task
            .get(call)
            .is_some_and(|existing| *existing != task)
        {
            return Err(source.call_error(call, Problem::ConflictingIds));
        }
        self.task_to_call.insert(task, call);
        self.call_to_task.insert(call, task);
        Ok(())
    }

    pub(super) fn bind_idempotency(
        &mut self,
        key: &'a str,
        task: &'a str,
        source: JsonSource,
    ) -> Result<(), Error> {
        if self
            .idempotency_to_task
            .get(key)
            .is_some_and(|existing| *existing != task)
        {
            return Err(source.call_error(task, Problem::ConflictingIds));
        }
        self.idempotency_to_task.insert(key, task);
        Ok(())
    }

    pub(super) fn note_non_tool_task(
        &mut self,
        task: &'a str,
        source: JsonSource,
    ) -> Result<(), Error> {
        if let Some(call) = self.task_to_call.get(task) {
            return Err(source.call_error(call, Problem::ConflictingFacts));
        }
        self.non_tool_tasks.insert(task);
        Ok(())
    }

    pub(super) fn call_for_task(&self, task: &str) -> Option<&'a str> {
        self.task_to_call.get(task).copied()
    }

    pub(super) fn task_for_call(&self, call: &str) -> Option<&'a str> {
        self.call_to_task.get(call).copied()
    }

    pub(super) fn is_non_tool_task(&self, task: &str) -> bool {
        self.non_tool_tasks.contains(task)
    }

    pub(super) fn note(
        &mut self,
        id: &'a str,
        fact: &'a Fact,
        source: JsonSource,
    ) -> Result<(), Error> {
        let call = self.calls.entry(id).or_default();
        if !call.record(fact) || !call.outcome_consistent() || !call.matches_input(self.workspace) {
            return Err(source.call_error(id, Problem::ConflictingFacts));
        }
        Ok(())
    }
}

impl<'a> Call<'a> {
    fn record(&mut self, fact: &'a Fact) -> bool {
        match fact {
            Fact::Tool(text) => agree(&mut self.tool, text.as_str()),
            Fact::Command(text) => agree(&mut self.command, text.as_str()),
            Fact::Path(text) => agree(&mut self.path, text.as_str()),
            Fact::ReportedPath(text) => agree(&mut self.reported, text.as_str()),
            Fact::WrittenBytes(bytes) => agree(&mut self.written_bytes, *bytes),
            Fact::ReadWindow(window) => agree(&mut self.read_window, *window),
            Fact::Todos(receipt) => agree(&mut self.todos, *receipt),
            Fact::Workdir(text) => agree(&mut self.workdir, text.as_str()),
            Fact::Artifact(text) => agree(&mut self.artifact, text.as_str()),
            Fact::Outcome(outcome) => agree(&mut self.outcome, *outcome),
            Fact::TaskTerminal(terminal) => agree(&mut self.task_terminal, *terminal),
            Fact::ExitCode(code) => agree(&mut self.exit_code, *code),
            Fact::RanRow => {
                self.ran_row = true;
                true
            }
        }
    }

    fn outcome_consistent(&self) -> bool {
        let outcome_ok = match self.outcome {
            // Every TaskTerminal producer either marks RanRow or is RESULT_TEXT
            // which requires ExitCode (pinned by round9_c2_task_terminal_invariants_hold).
            Some(Outcome::Blocked) => !self.ran_row && self.exit_code.is_none(),
            Some(Outcome::Success) => self.exit_code.is_none_or(|code| code == 0),
            Some(Outcome::Failure) => self.exit_code != Some(0),
            None => true,
        };
        // Every ExitCode comes from RESULT_TEXT, which also requires Completed;
        // a failed task beside exit 0 already conflicts in agree(task_terminal)
        // (pinned by round9_c2_task_terminal_invariants_hold).
        let task_ok = !matches!(self.task_terminal, Some(TaskTerminal::Failed))
            || self.outcome != Some(Outcome::Success);
        outcome_ok && task_ok
    }

    fn matches_input(&self, workspace: Option<&Path>) -> bool {
        let Some(input) = &self.input else {
            // A denied, malformed input has no typed arguments. Other rows
            // that do name its arguments must still agree with each other.
            return true;
        };
        let command = self
            .command
            .is_none_or(|seen| input.command.as_str() == Some(seen));
        let path = self
            .path
            .is_none_or(|seen| input.path.as_deref() == Some(seen));
        let workdir = self.workdir.is_none_or(|seen| match &input.workdir {
            Some(committed) => committed == seen,
            None => workspace.is_some_and(|root| root == Path::new(seen)),
        });
        let reported = self.reported.is_none_or(|seen| {
            input.path.as_deref().is_some_and(|committed| {
                committed == seen
                    || workspace.is_some_and(|root| root.join(committed) == Path::new(seen))
            })
        });
        let written_bytes = self.written_bytes.is_none_or(|seen| {
            input
                .content
                .as_deref()
                .is_some_and(|body| body.len() == seen)
        });
        let read_window = self
            .read_window
            .is_none_or(|seen| seen.matches_request(input.offset, input.limit));
        let todos = self
            .todos
            .is_none_or(|seen| input.todos == Some(seen.items));
        command && path && workdir && reported && written_bytes && read_window && todos
    }
}

pub(super) fn agree<T: Copy + PartialEq>(slot: &mut Option<T>, value: T) -> bool {
    *slot.get_or_insert(value) == value
}
