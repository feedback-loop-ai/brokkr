//! Fold stdout through the last terminal row, keeping tool observations and
//! step counts aligned with the post-turn export and session-log audit.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use super::calls::{schema, Evidence};
use super::fault::Check;
use super::wire::{
    Command, Correlation, EditFacts, Envelope, Event, Facet, JsonSource, PreWorkState, Record,
    Status, ToolFailure, ToolResult, Totals,
};
use super::Error;
use crate::adapters::escapes::without_ansi;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct RanTool {
    pub(super) tool_name: Option<String>,
    pub(super) command: Option<String>,
    pub(super) path: Option<String>,
    pub(super) text: String,
}

#[derive(Debug, Default)]
pub(super) struct Fold {
    pub(super) session: Option<Uuid>,
    configured: bool,
    pub(super) terminal: Option<Terminal>,
    pub(super) usage: Option<Totals>,
    pub(super) stream_responses: Vec<String>,
    pub(super) worked: bool,
    pre_work: PreWorkState,
    provider: Option<u16>,
    denial: Option<String>,
    pub(super) blocked: BTreeMap<String, String>,
    pub(super) ran: BTreeMap<String, RanTool>,
    pub(super) evidence: Evidence,
}

#[derive(Debug)]
pub(super) enum Terminal {
    Completed(String),
    Failed(String),
    Unknown(String),
}

impl Fold {
    pub(super) fn read(&mut self, row: &[u8], pin: &str) -> Result<(), Error> {
        let raw = super::wire::parse_verified(row, pin, JsonSource::Stream)?;
        self.observe_row(&raw)
            .map_err(|error| error.in_row(schema::known_tag(&raw)))
    }

    fn observe_row(&mut self, raw: &Value) -> Result<(), Error> {
        let (wire, pre_work) = Record::deserialize(raw)
            .ok()
            .and_then(|record| record.stream(&mut self.pre_work))
            .ok_or_else(|| undecodable(raw))?;
        self.observe_session(&wire)?;
        self.worked |= !pre_work;
        self.observe_event(wire.event)?;
        self.evidence.record(raw, JsonSource::Stream)
    }

    fn observe_event(&mut self, event: Event) -> Result<(), Error> {
        match event {
            Event::Configured => self.configured = true,
            Event::Completed { text, terminal } => {
                if terminal != "completed" {
                    return Err(Error::RunOutcome {
                        source_name: JsonSource::Stream.name(),
                        reported: terminal,
                    });
                }
                self.terminal = Some(Terminal::Completed(text));
            }
            Event::Failed { reason, terminal } => {
                if terminal != "failed" {
                    return Err(Error::RunOutcome {
                        source_name: JsonSource::Stream.name(),
                        reported: terminal,
                    });
                }
                self.terminal = Some(Terminal::Failed(reason));
            }
            Event::UnknownTerminal(tag) => self.terminal = Some(Terminal::Unknown(tag)),
            Event::Usage(usage) => {
                self.usage = Some(usage);
            }
            Event::Status(event) => self.observe_status(event)?,
            Event::Tool(tool) => self.tool(tool)?,
            Event::Durable(_) | Event::SessionEnd | Event::Other => {}
        }
        Ok(())
    }

    fn observe_session(&mut self, wire: &Envelope) -> Result<(), Error> {
        if wire.schema_version != 1 || self.session.is_some_and(|id| id != wire.session) {
            return Err(Error::Session);
        }
        self.session = Some(wire.session);
        Ok(())
    }

    fn observe_status(&mut self, event: Status) -> Result<(), Error> {
        let succeeded = event.details.phase.as_deref() == Some("stream_succeeded");
        let mut response: Option<String> = None;
        for facet in event.details.facets {
            match facet {
                Facet::ExternalAttempt {
                    http_status: Some(code @ (400 | 404)),
                } => {
                    self.provider = self.provider.or(Some(code));
                }
                Facet::Producer { detail } if succeeded => {
                    let id = detail
                        .and_then(|item| item.response_id)
                        .filter(|id| !id.is_empty())
                        .ok_or_else(|| response_fault(Check::Missing))?;
                    if response.as_deref().is_some_and(|prev| prev != id) {
                        return Err(response_fault(Check::Repeated));
                    }
                    response = Some(id);
                }
                Facet::ExternalAttempt { .. } | Facet::Producer { .. } | Facet::Other => {}
            }
        }
        if succeeded {
            let id = response.ok_or_else(|| response_fault(Check::Missing))?;
            if self.stream_responses.iter().any(|seen| seen == &id) {
                return Err(response_fault(Check::Repeated));
            }
            self.stream_responses.push(id);
        }
        Ok(())
    }

    fn tool(&mut self, tool: ToolResult) -> Result<(), Error> {
        let text = without_ansi(&tool.text);
        if (text.starts_with("tool denied:") && text.contains("headless run"))
            || ToolFailure::read(&text) == Some(ToolFailure::Environment)
        {
            self.denial = Some(text);
        } else if self.ran.contains_key(&tool.call_id) || self.blocked.contains_key(&tool.call_id) {
            return Err(Error::ShellResult);
        } else if text.starts_with("tool blocked by hook:") {
            self.blocked.insert(tool.call_id, text);
        } else {
            let ran = parse_ran_tool(tool.correlation_facts, tool.edit_facts, text)?;
            self.ran.insert(tool.call_id, ran);
        }
        Ok(())
    }

    pub(super) fn expected_steps(&self) -> Result<(usize, &Totals), Error> {
        let usage = self.usage.as_ref().ok_or(Error::Export)?;
        let model_calls = usage
            .models
            .iter()
            .fold(0_u64, |sum, entry| sum.saturating_add(entry.calls));
        if usage.completed_calls == 0
            || usage.completed_calls != self.stream_responses.len() as u64
            || model_calls != usage.completed_calls
        {
            return Err(Error::Export);
        }
        let steps = usize::try_from(usage.completed_calls).map_err(|_| Error::Export)?;
        Ok((steps, usage))
    }

    pub(super) fn answer(&self, code: i32, stderr: &[u8]) -> Result<&str, Error> {
        if let Some(denial) = &self.denial {
            return Err(Error::ToolDenied(denial.clone()));
        }
        let first = first_line(stderr);
        let reason = match &self.terminal {
            Some(Terminal::Failed(reason)) => reason.as_str(),
            _ => &first,
        };
        if let Some(status) = self.provider {
            return Err(Error::Provider {
                status,
                reason: reason.into(),
            });
        }
        if code != 0 {
            let reason = if code == 1 || code == 2 { reason } else { "" };
            return Err(exit_error(code, reason));
        }
        if self.evidence.hidden_call {
            return Err(Error::Hidden);
        }
        let answer = self.terminal_answer()?;
        match self.evidence.failure_outside_tools() {
            Some(reason) => Err(Error::Failed(reason.into())),
            None => Ok(answer),
        }
    }

    fn terminal_answer(&self) -> Result<&str, Error> {
        match &self.terminal {
            Some(Terminal::Completed(text)) if self.configured && !text.trim().is_empty() => {
                Ok(text)
            }
            Some(Terminal::Completed(_)) if self.configured => Err(Error::EmptyAnswer),
            Some(Terminal::Completed(_)) => Err(Error::MissingInit),
            Some(Terminal::Failed(reason)) => Err(Error::Failed(reason.clone())),
            Some(Terminal::Unknown(tag)) => Err(Error::UnknownTerminal(tag.clone())),
            None => Err(Error::MissingTerminal),
        }
    }
}

/// The refusal of a row the typed projection cannot read. Its decoder's own
/// error can quote the row, so the member at fault is the one the schema finds.
fn undecodable(raw: &Value) -> Error {
    match Evidence::default().record(raw, JsonSource::Stream) {
        Err(error @ Error::Row(_)) => error,
        _ => Error::row(Check::Decode),
    }
}

/// The refusal of a finished model step without its one response ID.
fn response_fault(check: Check) -> Error {
    Error::row(check).within("payload.event.details.facets.detail.response_id")
}

fn parse_ran_tool(
    correlation: Option<Correlation>,
    edit: Option<EditFacts>,
    text: String,
) -> Result<RanTool, Error> {
    let tool_name = correlation.and_then(|facts| facts.tool_name);
    let (edit_tool, path) = match edit {
        Some(facts) => (facts.tool_name, facts.path),
        None => (None, None),
    };
    if edit_tool.is_some() && edit_tool != tool_name {
        return Err(Error::ShellResult);
    }
    let command = if ToolFailure::read(&text).is_some() {
        // A failed call reports its reason in place of its result.
        None
    } else if tool_name.as_deref().is_some_and(super::gate::is_shell_tool) {
        Some(
            serde_json::from_str::<Command>(&text)
                .map_err(|_| Error::ShellResult)?
                .command,
        )
    } else {
        serde_json::from_str::<Command>(&text)
            .ok()
            .map(|ran| ran.command)
    };
    Ok(RanTool {
        tool_name,
        command,
        path,
        text,
    })
}

fn first_line(stderr: &[u8]) -> String {
    without_ansi(&String::from_utf8_lossy(stderr))
        .lines()
        .next()
        .unwrap_or_default()
        .into()
}

fn exit_error(code: i32, reason: &str) -> Error {
    if [
        "missing meta credentials",
        "malformed auth file",
        "missing meta credential in",
    ]
    .iter()
    .any(|prefix| reason.starts_with(prefix))
    {
        Error::Credential
    } else {
        Error::Exit {
            code,
            reason: reason.into(),
        }
    }
}

impl Totals {
    pub(super) fn record(&self) -> Map<String, Value> {
        let mut counts = [0_u64; 4];
        let keys = [
            "input_tokens",
            "cache_read_tokens",
            "output_tokens",
            "reasoning_output_tokens",
        ];
        for usage in &self.models {
            let values = [
                usage.input_tokens,
                usage.cached_tokens,
                usage.output_tokens,
                usage.reasoning_tokens,
            ];
            for (total, value) in counts.iter_mut().zip(values) {
                *total = total.saturating_add(value);
            }
        }
        keys.into_iter()
            .zip(counts)
            .filter(|&(_, count)| count > 0)
            .map(|(name, count)| (name.into(), Value::from(count)))
            .collect()
    }
}
