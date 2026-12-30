//! The MSP projection that must agree with the durable turn.
use std::collections::BTreeMap;

use super::Visit;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{require, same_model, wire, Error, Uuid, Version};
use wire::Usage;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Notice {
    #[serde(rename = "jsonrpc")]
    _version: Version,
    #[serde(rename = "emittedAtMs")]
    _timestamp: Option<u64>,
    method: Method,
    params: Params,
}

#[derive(Deserialize)]
enum Method {
    #[serde(rename = "session/statusChanged")]
    Status,
    #[serde(rename = "turn/started")]
    Started,
    #[serde(rename = "turn/modelAttemptStarted")]
    Attempt,
    #[serde(rename = "turn/toolBatchSubmitted")]
    Batch,
    #[serde(rename = "session/tokenUsage")]
    Tokens,
    #[serde(rename = "turn/foregroundCompleted")]
    Foreground,
    #[serde(rename = "item/started")]
    Begin,
    #[serde(rename = "item/updated")]
    Update,
    #[serde(rename = "item/delta")]
    Delta,
    #[serde(rename = "item/completed")]
    End,
    #[serde(rename = "turn/completed")]
    Completed,
    #[serde(rename = "turn/failed", alias = "turn/cancelled")]
    Failed,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Params {
    session_id: Option<String>,
    turn_id: Option<String>,
    terminal: Option<String>,
    error: Option<serde::de::IgnoredAny>,
    item: Option<Item>,
    calls: Option<Vec<Call>>,
    blocking_agents: Option<Vec<String>>,
    model_id: Option<String>,
    usage: Option<Tokens>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Tokens {
    cached_tokens: u64,
    input_tokens: u64,
    output_tokens: u64,
    reasoning_tokens: u64,
}

impl From<Tokens> for Usage {
    fn from(t: Tokens) -> Self {
        Self {
            calls: 0,
            cached_tokens: t.cached_tokens,
            input_tokens: t.input_tokens,
            output_tokens: t.output_tokens,
            reasoning_tokens: t.reasoning_tokens,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    item_id: String,
    turn_id: String,
    status: Status,
    #[serde(flatten)]
    body: Body,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Status {
    InProgress,
    Completed,
    Rejected,
    Failed,
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Body {
    UserMessage {
        command_id: String,
        text: String,
    },
    Reasoning,
    AgentMessage {
        text: String,
        message_phase: String,
    },
    ToolCall {
        #[serde(flatten)]
        call: Call,
        visible_output: Option<String>,
        failure_kind: Option<String>,
    },
    ReminderChild {
        task_id: String,
        reminder_agent_id: String,
        child_session_id: String,
        usage: Option<Tokens>,
    },
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(in super::super) struct Call {
    pub(in super::super) call_id: String,
    pub(in super::super) tool: String,
    pub(in super::super) args: String,
}

// A revision replaces the digest in the slot allocated at first appearance.
#[derive(Default)]
struct Items {
    positions: BTreeMap<String, usize>,
    digests: Vec<[u8; 32]>,
}

impl Items {
    fn record(&mut self, item: &Item) -> Result<bool, Error> {
        let digest = Sha256::digest(serde_json::to_vec(item).map_err(|_| Error::Msp)?).into();
        if let Some(&slot) = self.positions.get(&item.item_id) {
            self.digests[slot] = digest;
            return Ok(false);
        }
        self.positions
            .insert(item.item_id.clone(), self.digests.len());
        self.digests.push(digest);
        Ok(true)
    }

    // Chaining visits keeps the receipt bounded for long-running sessions.
    fn extend(&self, previous: &str) -> String {
        let mut hash = Sha256::new();
        hash.update(previous);
        for digest in &self.digests {
            hash.update(digest);
        }
        hex::encode(hash.finalize())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct History {
    mode: String,
    items: Vec<Item>,
    snapshot: Option<serde::de::IgnoredAny>,
}

impl History {
    pub(super) fn verify(&self, visit: &Visit, turns: u64) -> Result<(), Error> {
        require(
            self.mode == "inline" && self.snapshot.is_none(),
            Error::Continuity,
        )?;
        let mut digest = String::new();
        let mut count = 0;
        let mut last = None;
        for group in self.items.chunk_by(|a, b| a.turn_id == b.turn_id) {
            let mut items = Items::default();
            for item in group {
                require(items.record(item)?, Error::Continuity)?;
            }
            digest = items.extend(&digest);
            last = Some(&group[0].turn_id);
            count += 1;
        }
        require(
            count == turns && last == Some(&visit.turn_id) && digest == visit.history,
            Error::Continuity,
        )
    }
}

pub(in super::super) struct Tool {
    pub(in super::super) call: Call,
    pub(in super::super) task: String,
    terminal: Option<Status>,
    pub(in super::super) output: Option<String>,
}

impl Tool {
    pub(in super::super) fn unknown(&self) -> bool {
        !super::engine_tool(&self.call.tool)
    }

    pub(in super::super) fn failed(&self) -> bool {
        matches!(self.terminal, Some(Status::Failed | Status::Rejected))
    }

    fn observe(
        &mut self,
        task: String,
        status: Status,
        output: Option<String>,
        unknown: bool,
        end: bool,
    ) -> Result<(), Error> {
        if self.task.is_empty() {
            self.task = task;
        } else {
            require(self.task == task, Error::Msp)?;
        }
        require(
            !self.unknown() || (status == Status::Rejected && unknown),
            Error::UnauditedTool(self.call.tool.clone()),
        )?;
        if end {
            require(
                status != Status::InProgress && self.terminal.replace(status).is_none(),
                Error::Msp,
            )?;
        } else {
            require(
                match self.terminal {
                    None => status == Status::InProgress,
                    Some(previous) => previous == status && self.failed(),
                },
                Error::Msp,
            )?;
        }
        if let Some(text) = output {
            require(
                self.output.as_ref().is_none_or(|old| old == &text),
                Error::Msp,
            )?;
            self.output = Some(text);
        }
        Ok(())
    }
}

pub(in super::super) struct Reminder {
    pub(in super::super) task: String,
    pub(in super::super) child: String,
    pub(in super::super) usage: Option<Usage>,
}

#[derive(Default)]
pub(in super::super) struct Turn {
    pub(in super::super) session: Uuid,
    pub(in super::super) id: String,
    pub(in super::super) answer: String,
    pub(in super::super) usage: Vec<Usage>,
    pub(in super::super) tools: BTreeMap<String, Tool>,
    pub(in super::super) reminder: Option<Reminder>,
    blocking: bool,
    pub(in super::super) attempts: usize,
    items: Items,
}

impl Turn {
    pub(in super::super) fn visit(&self, prior: Option<&Visit>) -> Visit {
        Visit::new(
            self.id.clone(),
            self.items.extend(prior.map_or("", |v| &v.history)),
        )
    }

    pub(in super::super) fn read(
        mut line: impl FnMut() -> Result<Vec<u8>, Error>,
        session: Uuid,
        id: String,
        pin: &str,
    ) -> Result<Self, Error> {
        let mut turn = Self {
            session,
            id,
            ..Self::default()
        };
        loop {
            let frame = wire::parse_verified(&line()?, pin, wire::JsonSource::Stream)?;
            let notice = Notice::deserialize(&frame).map_err(|_| Error::Msp)?;
            if turn.observe(notice, pin)? {
                break;
            }
        }
        require(!turn.answer.trim().is_empty(), Error::EmptyAnswer)?;
        require(
            !turn.usage.is_empty() && turn.attempts >= turn.usage.len(),
            Error::Hidden,
        )?;
        require(
            turn.tools
                .values()
                .all(|tool| tool.terminal.is_some() && tool.output.is_some()),
            Error::Msp,
        )?;
        require(
            turn.blocking == turn.reminder.is_some()
                && turn.reminder.as_ref().is_none_or(|r| r.usage.is_some()),
            Error::Hidden,
        )?;
        Ok(turn)
    }

    fn observe(&mut self, notice: Notice, pin: &str) -> Result<bool, Error> {
        let p = notice.params;
        self.check_notice(&p, pin)?;
        match notice.method {
            Method::Status | Method::Started | Method::Delta => Ok(false),
            Method::Attempt => {
                self.attempts += 1;
                Ok(false)
            }
            Method::Tokens => self.tokens(p),
            Method::Batch => self.batch(p.calls),
            Method::Begin | Method::Update | Method::End => {
                self.observe_item(p.item, notice.method)
            }
            Method::Foreground => self.foreground(p.blocking_agents),
            Method::Completed => self.terminal(p),
            Method::Failed => Err(Error::TurnFailed),
        }
    }

    fn check_notice(&self, p: &Params, pin: &str) -> Result<(), Error> {
        require(
            p.session_id.as_deref() == Some(self.session.to_string().as_str())
                && p.turn_id.as_ref().is_none_or(|id| *id == self.id),
            Error::Session,
        )?;
        if let Some(model) = &p.model_id {
            same_model(pin, model)?;
        }
        Ok(())
    }

    fn tokens(&mut self, p: Params) -> Result<bool, Error> {
        require(p.model_id.is_some(), Error::Msp)?;
        self.usage.push(p.usage.ok_or(Error::Msp)?.into());
        Ok(false)
    }

    fn observe_item(&mut self, item: Option<Item>, method: Method) -> Result<bool, Error> {
        self.item(item.ok_or(Error::Msp)?, method)?;
        Ok(false)
    }

    fn foreground(&mut self, agents: Option<Vec<String>>) -> Result<bool, Error> {
        let agents = agents.unwrap_or_default();
        require(
            agents.is_empty() || agents == ["goal-reminder"],
            Error::Hidden,
        )?;
        self.blocking = !agents.is_empty();
        Ok(false)
    }

    fn terminal(&self, p: Params) -> Result<bool, Error> {
        require(p.turn_id.as_ref() == Some(&self.id), Error::Session)?;
        require(
            p.error.is_none() && p.terminal.as_deref() == Some("completed"),
            Error::TurnFailed,
        )?;
        Ok(true)
    }

    fn batch(&mut self, calls: Option<Vec<Call>>) -> Result<bool, Error> {
        for call in calls.ok_or(Error::Msp)? {
            let id = call.call_id.clone();
            let tool = Tool {
                call,
                task: String::new(),
                terminal: None,
                output: None,
            };
            require(
                !id.is_empty() && self.tools.insert(id, tool).is_none(),
                Error::Msp,
            )?;
        }
        Ok(false)
    }

    fn item(&mut self, item: Item, method: Method) -> Result<(), Error> {
        require(item.turn_id == self.id, Error::Session)?;
        let end = matches!(method, Method::End);
        self.items.record(&item)?;
        match item.body {
            Body::UserMessage { .. } | Body::Reasoning => (),
            Body::AgentMessage {
                text,
                message_phase,
            } => {
                if end && message_phase == "finalAnswer" {
                    require(item.status == Status::Completed, Error::Msp)?;
                    self.answer = text;
                }
            }
            Body::ToolCall {
                call,
                visible_output,
                failure_kind,
            } => {
                let tool = self
                    .tools
                    .get_mut(&call.call_id)
                    .filter(|tool| tool.call == call)
                    .ok_or(Error::Msp)?;
                let unknown = failure_kind.as_deref() == Some("bad_arguments");
                tool.observe(item.item_id, item.status, visible_output, unknown, end)?;
            }
            Body::ReminderChild {
                task_id,
                reminder_agent_id,
                child_session_id,
                usage,
            } => {
                require(reminder_agent_id == "goal-reminder", Error::Hidden)?;
                self.child(task_id, child_session_id, usage, item.status, method)?;
            }
        }
        Ok(())
    }

    fn child(
        &mut self,
        task: String,
        child: String,
        usage: Option<Tokens>,
        status: Status,
        method: Method,
    ) -> Result<(), Error> {
        if matches!(method, Method::Begin) {
            require(
                status == Status::InProgress && self.reminder.is_none() && usage.is_none(),
                Error::Hidden,
            )?;
            self.reminder = Some(Reminder {
                task,
                child,
                usage: None,
            });
            return Ok(());
        }
        let seen = self.reminder.as_mut().ok_or(Error::Hidden)?;
        require(
            (&seen.task, &seen.child) == (&task, &child) && seen.usage.is_none(),
            Error::Hidden,
        )?;
        if matches!(method, Method::End) {
            require(status == Status::Completed, Error::Hidden)?;
            seen.usage = Some(usage.ok_or(Error::Hidden)?.into());
        } else {
            require(
                status == Status::InProgress && usage.is_none(),
                Error::Hidden,
            )?;
        }
        Ok(())
    }
}
