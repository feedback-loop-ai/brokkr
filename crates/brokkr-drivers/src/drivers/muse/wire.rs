//! Typed projections of Muse's open stdout envelopes and durable records,
//! paired with one strict JSON sweep over every model claim and duplicate key.

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

use super::fault::Check;
use super::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JsonSource {
    Stream,
    SessionLog,
    Export,
    Decision,
}

impl JsonSource {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Stream => "stdout",
            Self::SessionLog => "session log",
            Self::Export => "export",
            Self::Decision => "decision log",
        }
    }

    pub(super) fn call_error(self, subject: &str, problem: super::calls::Problem) -> Error {
        Error::CallEvidence {
            source_name: self.name(),
            subject: subject.into(),
            problem,
        }
    }

    /// The refusal of a value this source was never measured to hold.
    pub(super) fn error(self) -> Error {
        self.fault(Check::Value)
    }

    /// The refusal of this source for failing `check`, which only a stdout row
    /// reports.
    pub(super) fn fault(self, check: Check) -> Error {
        match self {
            Self::Stream => Error::row(check),
            Self::SessionLog => Error::SessionLog,
            Self::Export => Error::Export,
            Self::Decision => Error::DecisionLog,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawNode {
    Map(RawMap),
    Seq(Vec<RawNode>),
    Leaf(Value),
}

struct RawMap {
    entries: Vec<(String, RawNode)>,
    duplicate: Option<String>,
}

struct RawMapVisitor;

impl<'de> serde::de::Visitor<'de> for RawMapVisitor {
    type Value = RawMap;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(
        self,
        mut access: A,
    ) -> Result<Self::Value, A::Error> {
        let mut entries = Vec::new();
        let mut seen = BTreeSet::new();
        let mut duplicate = None;
        while let Some((key, value)) = access.next_entry::<String, RawNode>()? {
            if !seen.insert(key.clone()) {
                duplicate = Some(key.clone());
            }
            entries.push((key, value));
        }
        Ok(RawMap { entries, duplicate })
    }
}

impl<'de> Deserialize<'de> for RawMap {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(RawMapVisitor)
    }
}

impl RawMap {
    fn into_value(self) -> Result<Value, Error> {
        if let Some(key) = self.duplicate {
            return Err(Error::DuplicateKey(key));
        }
        let mut map = serde_json::Map::with_capacity(self.entries.len());
        for (key, value) in self.entries {
            map.insert(key, value.into_value()?);
        }
        Ok(Value::Object(map))
    }
}

impl RawNode {
    fn into_value(self) -> Result<Value, Error> {
        match self {
            Self::Map(map) => map.into_value(),
            Self::Seq(items) => items
                .into_iter()
                .map(Self::into_value)
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            Self::Leaf(value) => Ok(value),
        }
    }
}

struct ModelClaims<'a> {
    pin: &'a str,
    exempt: &'a dyn Fn(&Value) -> bool,
    served: bool,
    wrong_label: Option<String>,
}

impl ModelClaims<'_> {
    fn inspect_value(&mut self, value: &Value) -> Result<(), Error> {
        match value {
            Value::Object(map) => {
                for (key, entry) in map {
                    if !(self.exempt)(entry) {
                        self.inspect_member(key, entry)?;
                    }
                }
                Ok(())
            }
            Value::Array(items) => items.iter().try_for_each(|item| self.inspect_value(item)),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => Ok(()),
        }
    }

    fn inspect_member(&mut self, key: &str, value: &Value) -> Result<(), Error> {
        match key {
            "model" | "model_id" => match value {
                Value::String(served) => {
                    super::same_model(self.pin, served)?;
                    self.served = true;
                    Ok(())
                }
                Value::Object(_) => self.inspect_value(value),
                _ => Err(Error::UncheckedModel(key.into())),
            },
            "display_label" => {
                let Value::String(label) = value else {
                    return Err(Error::UncheckedModel(key.into()));
                };
                if label != self.pin {
                    self.wrong_label.get_or_insert_with(|| label.clone());
                }
                Ok(())
            }
            _ => self.inspect_value(value),
        }
    }
}

/// Sweep an already duplicate-checked JSON value for every model claim and display label.
/// Returns whether this value contains a served-model claim.
pub(super) fn verify_value_models(value: &Value, pin: &str) -> Result<bool, Error> {
    verify_except(value, pin, &|_| false)
}

/// Exempt only the exact values whose distinct policy was checked at this edge.
pub(super) fn verify_except(
    value: &Value,
    pin: &str,
    exempt: &dyn Fn(&Value) -> bool,
) -> Result<bool, Error> {
    let mut claims = ModelClaims {
        pin,
        exempt,
        served: false,
        wrong_label: None,
    };
    claims.inspect_value(value)?;
    // The live-04 catalog turns and seat-hook-gate-updated record
    // the mapped model ID itself as the display label.
    if let Some(served) = claims.wrong_label {
        return Err(Error::Label {
            expected: pin.into(),
            served,
        });
    }
    Ok(claims.served)
}

/// Parse one JSON object, refusing duplicate keys at any depth.
pub(super) fn checked_json(bytes: &[u8], source: JsonSource) -> Result<Value, Error> {
    let root: RawMap = serde_json::from_slice(bytes).map_err(|_| source.fault(Check::Json))?;
    root.into_value()
}

/// Parse one JSON object, refusing duplicate keys and verifying every model claim for `pin`.
pub(super) fn parse_verified(bytes: &[u8], pin: &str, source: JsonSource) -> Result<Value, Error> {
    let value = checked_json(bytes, source)?;
    verify_value_models(&value, pin)?;
    Ok(value)
}

#[derive(Debug)]
pub(super) struct Envelope {
    pub(super) schema_version: u32,
    pub(super) session: uuid::Uuid,
    pub(super) event: Event,
}

/// A normal envelope and a retained frame have disjoint identifying fields
/// in both the raw log and the export's envelope member.
#[derive(Debug, Deserialize)]
pub(super) struct OmittedRecord {
    pub(super) durability: String,
    pub(super) omission_class: String,
    pub(super) record_type: String,
}

impl OmittedRecord {
    pub(super) fn is_live_only_tool_gap(&self, marker: &str) -> bool {
        marker == "omitted_live_only"
            && self.durability == "ephemeral"
            && self.omission_class == "task_tool_delta_v1"
            && self.record_type == "status"
    }
}

#[derive(Deserialize)]
pub(super) struct Record {
    schema_version: Option<u32>,
    stream: Option<Stream>,
    payload_type: Option<String>,
    payload: Option<Value>,
    children: Option<Vec<ChildRow>>,
    retained_marker: Option<String>,
    omitted_record: Option<OmittedRecord>,
}

#[derive(Deserialize)]
struct ChildRow {
    record_json: String,
}

#[derive(Deserialize)]
struct Stream {
    #[serde(deserialize_with = "uuid")]
    id: uuid::Uuid,
}

/// Subtype qualifier for stdout stream rows that Muse emits before any model
/// answer (taken from the pre-work refusal recordings `cap-provider-error-400`,
/// `err-unknown-model`, and `live-05-spark-1.2-max`, plus every recorded turn
/// up to its first model answer). Every stdout row not matching [`PRE_WORK_ROWS`]
/// marks the turn as having begun work (`worked = true`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PreWorkSubtype {
    Any,
    RunStarted,
    InitialTaskLink,
    ModelProposal,
    ModelTask,
    ModelSideEffectIntent,
    ModelStarted,
    StatusPhase(&'static str),
    ZeroUsage,
}

#[derive(Debug, Default)]
pub(super) struct PreWorkState {
    run_started: bool,
    initial_task: Option<String>,
    model_task: Option<String>,
}

impl PreWorkState {
    fn start_run(&mut self) -> bool {
        if self.run_started {
            return false;
        }
        self.run_started = true;
        true
    }

    fn link_initial(&mut self, payload: &Value) -> bool {
        if !self.run_started || self.initial_task.is_some() {
            return false;
        }
        let Some(task_id) = payload["task_id"].as_str().filter(|id| !id.is_empty()) else {
            return false;
        };
        self.initial_task = Some(task_id.into());
        true
    }

    fn confirm_model(&mut self, payload: &Value) -> bool {
        let matches = self.initial_task.is_some()
            && self.model_task.is_none()
            && payload["task_id"].as_str() == self.initial_task.as_deref()
            && payload["event"]["task_kind"].as_str() == Some("model.meta.response");
        if matches {
            self.model_task = self.initial_task.clone();
        }
        matches
    }

    fn is_model_task(&self, payload: &Value) -> bool {
        self.model_task.is_some() && payload["task_id"].as_str() == self.model_task.as_deref()
    }

    fn is_model_intent(&self, payload: &Value) -> bool {
        self.is_model_task(payload)
            && payload["event"]["operation"].as_str() == Some("model.meta.response")
            && payload["event"]["policy_decision"].as_str() == Some("not_applicable")
    }

    fn is_model_started(&self, payload: &Value) -> bool {
        self.is_model_task(payload)
            && payload["event"]["background_target"].is_null()
            && payload["event"]["span_id"].is_null()
    }

    fn is_model_status(&self, payload: &Value, phase: &str) -> bool {
        self.is_model_task(payload) && payload["event"]["details"]["phase"].as_str() == Some(phase)
    }
}

fn is_zero_usage(payload: &Value) -> bool {
    payload["completed_calls"].as_u64() == Some(0)
        && payload["models"].as_array().is_some_and(Vec::is_empty)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct PreWorkRow {
    pub(super) payload_type: &'static str,
    pub(super) subtype: PreWorkSubtype,
}

pub(super) const PRE_WORK_ROWS: &[PreWorkRow] = &[
    PreWorkRow {
        payload_type: "runtime.command.accepted",
        subtype: PreWorkSubtype::Any,
    },
    PreWorkRow {
        payload_type: "session.run.linked",
        subtype: PreWorkSubtype::Any,
    },
    PreWorkRow {
        payload_type: "session.workspace_branch.observed",
        subtype: PreWorkSubtype::Any,
    },
    PreWorkRow {
        payload_type: "run.model.configured",
        subtype: PreWorkSubtype::Any,
    },
    PreWorkRow {
        payload_type: "turn.input.user",
        subtype: PreWorkSubtype::Any,
    },
    PreWorkRow {
        payload_type: "run.lifecycle.started",
        subtype: PreWorkSubtype::RunStarted,
    },
    PreWorkRow {
        payload_type: "task.stream.linked",
        subtype: PreWorkSubtype::InitialTaskLink,
    },
    PreWorkRow {
        payload_type: "task.lifecycle.proposed",
        subtype: PreWorkSubtype::ModelProposal,
    },
    PreWorkRow {
        payload_type: "task.lifecycle.accepted",
        subtype: PreWorkSubtype::ModelTask,
    },
    PreWorkRow {
        payload_type: "task.lifecycle.side_effect_intent",
        subtype: PreWorkSubtype::ModelSideEffectIntent,
    },
    PreWorkRow {
        payload_type: "task.lifecycle.started",
        subtype: PreWorkSubtype::ModelStarted,
    },
    PreWorkRow {
        payload_type: "task.lifecycle.status",
        subtype: PreWorkSubtype::StatusPhase("opening_stream"),
    },
    PreWorkRow {
        payload_type: "task.lifecycle.status",
        subtype: PreWorkSubtype::StatusPhase("stream_failed"),
    },
    PreWorkRow {
        payload_type: "task.lifecycle.failed",
        subtype: PreWorkSubtype::ModelTask,
    },
    PreWorkRow {
        payload_type: "run.usage",
        subtype: PreWorkSubtype::ZeroUsage,
    },
    PreWorkRow {
        payload_type: "run.terminal.failed",
        subtype: PreWorkSubtype::Any,
    },
];

impl PreWorkRow {
    pub(super) fn matches(self, tag: &str, payload: &Value, state: &mut PreWorkState) -> bool {
        if tag != self.payload_type {
            return false;
        }
        match self.subtype {
            PreWorkSubtype::Any => true,
            PreWorkSubtype::RunStarted => state.start_run(),
            PreWorkSubtype::InitialTaskLink => state.link_initial(payload),
            PreWorkSubtype::ModelProposal => state.confirm_model(payload),
            PreWorkSubtype::ModelTask => state.is_model_task(payload),
            PreWorkSubtype::ModelSideEffectIntent => state.is_model_intent(payload),
            PreWorkSubtype::ModelStarted => state.is_model_started(payload),
            PreWorkSubtype::StatusPhase(phase) => state.is_model_status(payload, phase),
            PreWorkSubtype::ZeroUsage => is_zero_usage(payload),
        }
    }
}

pub(super) fn pre_work_match(
    tag: &str,
    payload: &Value,
    state: &mut PreWorkState,
) -> Option<PreWorkRow> {
    PRE_WORK_ROWS
        .iter()
        .copied()
        .find(|row| row.matches(tag, payload, state))
}

impl Record {
    pub(super) fn stream(self, state: &mut PreWorkState) -> Option<(Envelope, bool)> {
        let schema_version = self.schema_version?;
        let session = self.stream?.id;
        let tag = self.payload_type?;
        let payload = self.payload?;
        let pre_work = pre_work_match(&tag, &payload, state).is_some();
        let event = Event::read(tag, &payload).ok()?;
        Some((
            Envelope {
                schema_version,
                session,
                event,
            },
            pre_work,
        ))
    }

    fn durable_envelope(self) -> Option<Envelope> {
        let schema_version = self.schema_version?;
        let session = self.stream?.id;
        let event = Event::durable(self.payload_type?, &self.payload?).ok()?;
        Some(Envelope {
            schema_version,
            session,
            event,
        })
    }

    pub(super) fn envelopes(
        self,
        pin: &str,
        source: JsonSource,
        mut observe: impl FnMut(&Value) -> Result<(), Error>,
    ) -> Result<Vec<Envelope>, Error> {
        if let Some(marker) = self.retained_marker {
            let omitted = self.omitted_record.ok_or(source.error())?;
            if !omitted.is_live_only_tool_gap(&marker) {
                return Err(source.error());
            }
            return Ok(vec![Envelope {
                schema_version: self.schema_version.ok_or(source.error())?,
                session: self.stream.ok_or(source.error())?.id,
                event: Event::Other,
            }]);
        }
        match self.children {
            Some(children) => children
                .into_iter()
                .map(|child| {
                    let raw = parse_verified(child.record_json.as_bytes(), pin, source)?;
                    observe(&raw)?;
                    Self::deserialize(&raw)
                        .ok()
                        .and_then(Record::durable_envelope)
                        .ok_or(source.error())
                })
                .collect(),
            None => self
                .durable_envelope()
                .map(|envelope| vec![envelope])
                .ok_or(source.error()),
        }
    }
}

#[derive(Debug)]
pub(super) enum Event {
    Configured,
    Completed { text: String, terminal: String },
    Failed { reason: String, terminal: String },
    UnknownTerminal(String),
    Usage(Totals),
    Tool(ToolResult),
    Status(Status),
    Durable(Durable),
    SessionEnd,
    Other,
}

#[derive(Deserialize)]
struct Configured {
    model_id: String,
}

#[derive(Deserialize)]
struct Completed {
    terminal: String,
    text: String,
}

#[derive(Deserialize)]
struct Failed {
    terminal: String,
    reason: String,
}

#[derive(Deserialize)]
struct Task<T> {
    event: T,
}

#[derive(Deserialize)]
struct DurableRecord {
    event: Option<Value>,
}

#[derive(Deserialize)]
struct EventTag {
    kind: Option<String>,
}

impl Event {
    fn read(tag: String, payload: &Value) -> Result<Self, serde_json::Error> {
        match tag.as_str() {
            "run.model.configured" => decode::<Configured>(payload).map(|body| {
                let _ = body.model_id;
                Self::Configured
            }),
            "run.terminal.completed" => decode::<Completed>(payload).map(|body| Self::Completed {
                text: body.text,
                terminal: body.terminal,
            }),
            "run.terminal.failed" => decode::<Failed>(payload).map(|body| Self::Failed {
                reason: body.reason,
                terminal: body.terminal,
            }),
            "run.usage" => decode(payload).map(Self::Usage),
            "tool.result" => decode(payload).map(Self::Tool),
            "task.lifecycle.status" => {
                decode::<Task<Status>>(payload).map(|row| Self::Status(row.event))
            }
            _ if tag.starts_with("run.terminal.") => Ok(Self::UnknownTerminal(tag)),
            _ => Ok(Self::Other),
        }
    }

    fn durable(tag: String, payload: &Value) -> serde_json::Result<Self> {
        match tag.as_str() {
            "runtime.session" => {
                let record: DurableRecord = decode(payload)?;
                let Some(raw) = record.event else {
                    return Ok(Self::Other);
                };
                if decode::<EventTag>(&raw)?.kind.is_none() {
                    return Ok(Self::Other);
                }
                decode(&raw).map(Self::Durable)
            }
            "session.end" => Ok(Self::SessionEnd),
            _ => Ok(Self::Other),
        }
    }
}

fn decode<T: DeserializeOwned>(payload: &Value) -> serde_json::Result<T> {
    T::deserialize(payload)
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct Status {
    #[serde(default)]
    pub(super) details: Details,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct Details {
    pub(super) phase: Option<String>,
    #[serde(default)]
    pub(super) facets: Vec<Facet>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Facet {
    ExternalAttempt {
        http_status: Option<u16>,
    },
    Producer {
        detail: Option<ProducerDetail>,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
pub(super) struct ProducerDetail {
    pub(super) response_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct ToolResult {
    pub(super) call_id: String,
    pub(super) text: String,
    pub(super) correlation_facts: Option<Correlation>,
    pub(super) edit_facts: Option<EditFacts>,
}

/// What Muse's `tool failed: <reason>` text reports of one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolFailure {
    /// The execution environment is broken, so no later call can run either.
    Environment,
    /// This call failed. The model reads the reason and the turn goes on.
    Call,
}

impl ToolFailure {
    pub(super) const PREFIX: &str = "tool failed: ";

    pub(super) fn read(text: &str) -> Option<Self> {
        let reason = text.strip_prefix(Self::PREFIX)?;
        if reason.starts_with("environment failure:") {
            return Some(Self::Environment);
        }
        (!reason.trim().is_empty()).then_some(Self::Call)
    }
}

/// What `write_todos` answers for the list it recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TodoReceipt {
    pub(super) items: usize,
    ok: bool,
    revision: u64,
}

impl TodoReceipt {
    pub(super) fn read(result: &Value) -> Option<Self> {
        Self::deserialize(result).ok().filter(|receipt| receipt.ok)
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct Correlation {
    pub(super) tool_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct EditFacts {
    pub(super) tool_name: Option<String>,
    pub(super) path: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct Totals {
    #[serde(default)]
    pub(super) completed_calls: u64,
    pub(super) models: Vec<Usage>,
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
pub(super) struct Usage {
    #[serde(default)]
    pub(super) calls: u64,
    pub(super) input_tokens: u64,
    pub(super) cached_tokens: u64,
    pub(super) output_tokens: u64,
    pub(super) reasoning_tokens: u64,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Durable {
    AssistantToolCallsCommitted {
        tool_calls: Vec<ToolCall>,
    },
    HookRunStarted {
        event: String,
        held_call: Option<HeldCall>,
        run_id: String,
    },
    HookRunTerminal {
        event: String,
        run_id: String,
        status: String,
        exit_code: i32,
        #[serde(default)]
        effects: Vec<String>,
        error: Option<String>,
    },
    Rejected {
        origin: RejectedOrigin,
    },
    ToolResultBatchCommitted {
        results: Vec<BatchResult>,
    },
    Terminal {
        terminal: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
pub(super) struct HeldCall {
    pub(super) tool_call_id: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct RejectedOrigin {
    pub(super) tool_call_id: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct BatchResult {
    pub(super) tool_call_id: String,
    pub(super) text: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct ToolCall {
    pub(super) call_id: String,
    pub(super) name: String,
    pub(super) args: ToolArgs,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub(super) struct ToolArgs(String);

impl ToolArgs {
    pub(super) fn shell(&self) -> Option<super::gate::ShellInput> {
        serde_json::from_str(&self.0).ok()
    }
}

#[derive(Deserialize)]
pub(super) struct Command {
    pub(super) command: String,
}

pub(super) fn uuid<'de, D: serde::Deserializer<'de>>(input: D) -> Result<uuid::Uuid, D::Error> {
    String::deserialize(input)?
        .parse()
        .map_err(serde::de::Error::custom)
}
