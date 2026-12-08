//! Wire types for Antigravity CLI's stdout stream (`#1200`, `#1227`).
//!
//! Wherever the agy driver reads a JSON object into a typed struct from bytes
//! it did not write itself, [`crate::object`] requires a JSON map at every
//! depth of the struct so an array in the place of an object is never read by
//! position. Likewise, every name enum the fold reads ([`Event`], [`StepType`],
//! [`StepState`], [`Status`]) is read strictly from a JSON string via
//! [`read_name`], never a one-key object or another JSON type.

use std::fmt;

use serde::de::{DeserializeOwned, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::SIGNED_OUT;
use crate::object;

fn read_row<T: DeserializeOwned>(text: &str) -> Option<T> {
    object::json(text, |reader| object::one(reader)).ok()
}

/// Deserializes a name strictly from a JSON string, rejecting serde's derived
/// externally-tagged one-key object form (such as `{"init": null}`) (`#1227`).
fn read_name<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    struct NameVisitor;

    impl Visitor<'_> for NameVisitor {
        type Value = String;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a JSON string")
        }

        fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
            Ok(value.to_owned())
        }
    }

    deserializer.deserialize_string(NameVisitor)
}

/// The rows of a turn: the one list of the events the fold knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::adapters::agy) enum Event {
    Init,
    StepUpdate,
    Result,
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match read_name(deserializer)?.as_str() {
            "init" => Ok(Event::Init),
            "step_update" => Ok(Event::StepUpdate),
            "result" => Ok(Event::Result),
            _ => Err(serde::de::Error::custom("unknown event")),
        }
    }
}

impl Event {
    /// The row, as the driver's words name it.
    pub(super) fn row(self) -> &'static str {
        match self {
            Event::Init => "an init row",
            Event::StepUpdate => "a step_update row",
            Event::Result => "a result row",
        }
    }

    /// The row `text` holds as this event's, typed straight from the text,
    /// or none where it does not type: a key the fold reads written twice,
    /// at any depth, is no row, and an array in the place of an object is no
    /// object, at any depth (K1). On a cold turn `step_update.usage` is not
    /// read; on a rejoin it is the sole source of the turn's use and is typed.
    pub(super) fn typed(self, text: &str, rejoined: bool) -> Option<Row> {
        match self {
            Event::Init => Self::typed_init(text).map(Row::Init),
            Event::StepUpdate if !rejoined => {
                read_row::<StepRow<Option<IgnoredAny>>>(text).map(|row| {
                    let s = row.step_update;
                    Row::Step(step_of(
                        s.step_type,
                        s.state,
                        s.conversation_id,
                        s.step_index,
                        s.tool_name,
                        Usage::default(),
                    ))
                })
            }
            Event::StepUpdate => read_row::<StepRow<RejoinUsage>>(text).map(|row| {
                let s = row.step_update;
                Row::Step(step_of(
                    s.step_type,
                    s.state,
                    s.conversation_id,
                    s.step_index,
                    s.tool_name,
                    s.usage.0,
                ))
            }),
            Event::Result => read_row::<ResultRow>(text).map(|row| Row::Result(row.result)),
        }
    }

    /// The `init` row `text` holds, typed through the same map-only reader
    /// [`Self::typed`] uses (K1).
    pub(super) fn typed_init(text: &str) -> Option<Init> {
        read_row::<InitRow>(text).map(|row| row.init)
    }
}

/// A line's top-level `event` value: one the fold knows, or any other.
#[derive(Deserialize)]
#[serde(untagged)]
enum Named {
    Known(Event),
    Other(IgnoredAny),
}

/// The `event`s a line's object names at its top level, read from its
/// text: the first the fold knows, and how many `event` keys it holds.
pub(super) struct Tags {
    pub(super) known: Option<Event>,
    pub(super) named: usize,
}

impl<'de> Deserialize<'de> for Tags {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Tags, D::Error> {
        deserializer.deserialize_map(TagsVisitor)
    }
}

struct TagsVisitor;

impl<'de> Visitor<'de> for TagsVisitor {
    type Value = Tags;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object naming an event")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Tags, A::Error> {
        let mut tags = Tags {
            known: None,
            named: 0,
        };
        while let Some(key) = map.next_key::<String>()? {
            if key != "event" {
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            tags.named += 1;
            if let Named::Known(event) = map.next_value()? {
                tags.known.get_or_insert(event);
            }
        }
        Ok(tags)
    }
}

/// One known row of agy's stream, as far as the fold reads it.
pub(super) enum Row {
    Init(Init),
    Step(Step),
    Result(Ending),
}

/// What the turn's `init` row said of its conversation id (#1227 W5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::adapters::agy) enum Conversation {
    /// No `init` row arrived in this turn.
    None,
    /// Single lowercase-UUID `conversation_id`.
    Named(String),
    /// Absent, non-string, repeated, or non-UUID `conversation_id`.
    Invalid,
}

/// Read `conversation_id` from an `init` line beside the fold (#1227 W5).
/// Absent, non-string, repeated, or non-UUID values yield `Invalid`.
pub(in crate::adapters::agy) fn read_conversation_id(text: &str) -> Conversation {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum RawValue {
        Text(String),
        Other(IgnoredAny),
    }
    struct IdVisitor;
    impl<'de> Visitor<'de> for IdVisitor {
        type Value = Conversation;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("an init JSON object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Conversation, A::Error> {
            let (mut count, mut first) = (0usize, None);
            while let Some(key) = map.next_key::<String>()? {
                if key != "conversation_id" {
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
                count += 1;
                let value = map.next_value::<RawValue>()?;
                if count == 1 {
                    first = Some(value);
                }
            }
            Ok(match (count, first) {
                (1, Some(RawValue::Text(id))) if brokkr_core::seat::is_agy_uuid(&id) => {
                    Conversation::Named(id)
                }
                _ => Conversation::Invalid,
            })
        }
    }
    struct Wrapper(Conversation);
    impl<'de> Deserialize<'de> for Wrapper {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            d.deserialize_map(IdVisitor).map(Wrapper)
        }
    }
    serde_json::from_str::<Wrapper>(text).map_or(Conversation::Invalid, |w| w.0)
}

#[derive(Deserialize)]
struct InitRow {
    #[serde(deserialize_with = "object::one")]
    init: Init,
}

#[derive(Deserialize)]
#[serde(bound(deserialize = "U: Deserialize<'de> + Default"))]
struct StepRow<U> {
    #[serde(deserialize_with = "object::one")]
    step_update: RawStep<U>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawText {
    Text(String),
    Other(IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawIndex {
    Index(u64),
    Other(IgnoredAny),
}

#[derive(Deserialize, Default)]
struct ToolInfo {
    /// Presence of `tool_info.error` only — the error's text and
    /// `tool_info.parameters` are never read into typed state.
    #[serde(default, rename = "error")]
    _error: Option<IgnoredAny>,
}

#[derive(Default)]
struct RejoinUsage(Usage);

impl<'de> Deserialize<'de> for RejoinUsage {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        object::one(deserializer).map(Self)
    }
}

#[derive(Deserialize)]
struct RawStep<U> {
    step_type: StepType,
    state: StepState,
    #[serde(default)]
    conversation_id: Option<RawText>,
    #[serde(default)]
    step_index: Option<RawIndex>,
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default, rename = "tool_info", deserialize_with = "object::one")]
    _tool_info: ToolInfo,
    #[serde(default, bound(deserialize = "U: Deserialize<'de> + Default"))]
    usage: U,
}

fn step_of(
    step_type: StepType,
    state: StepState,
    conversation_id: Option<RawText>,
    step_index: Option<RawIndex>,
    tool_name: Option<String>,
    usage: Usage,
) -> Step {
    let conversation_id = match conversation_id {
        Some(RawText::Text(id)) => Some(id),
        Some(RawText::Other(_)) | None => None,
    };
    let step_index = match step_index {
        Some(RawIndex::Index(index)) => Some(index),
        Some(RawIndex::Other(_)) | None => None,
    };
    Step {
        step_type,
        state,
        conversation_id,
        step_index,
        tool_name,
        usage,
    }
}

#[derive(Deserialize)]
struct ResultRow {
    #[serde(deserialize_with = "object::one")]
    result: Ending,
}

#[derive(Deserialize)]
pub(super) struct Init {
    pub(super) model: Option<String>,
}

pub(super) struct Step {
    pub(super) step_type: StepType,
    pub(super) state: StepState,
    pub(super) conversation_id: Option<String>,
    pub(super) step_index: Option<u64>,
    pub(super) tool_name: Option<String>,
    pub(super) usage: Usage,
}

#[derive(PartialEq, Eq)]
pub(super) enum StepType {
    AgentResponse,
    Tool,
    Other,
}

impl<'de> Deserialize<'de> for StepType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match read_name(deserializer)?.as_str() {
            "agent_response" => StepType::AgentResponse,
            "tool" => StepType::Tool,
            _ => StepType::Other,
        })
    }
}

#[derive(PartialEq, Eq)]
pub(super) enum StepState {
    Done,
    Error,
    Other,
}

impl<'de> Deserialize<'de> for StepState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match read_name(deserializer)?.as_str() {
            "DONE" => StepState::Done,
            "ERROR" => StepState::Error,
            _ => StepState::Other,
        })
    }
}

/// A turn's `result`. Its `status` is named; `denied_actions`, where
/// present, is a list, and where absent is no denial, as every recorded
/// success shows.
#[derive(Deserialize)]
pub(super) struct Ending {
    pub(super) status: Status,
    #[serde(default)]
    pub(super) response: String,
    #[serde(default, deserialize_with = "object::one")]
    pub(super) usage: Usage,
    pub(super) num_turns: Option<u64>,
    #[serde(default, deserialize_with = "object::list")]
    pub(super) denied_actions: Vec<Denied>,
    pub(super) error: Option<String>,
}

impl Ending {
    pub(super) fn signed_out(&self) -> bool {
        (self.error.as_deref()).is_some_and(|error| error.contains(SIGNED_OUT))
    }
}

/// A result's status: `SUCCESS`, or any other word, which is named.
pub(super) enum Status {
    Success,
    Other(String),
}

impl<'de> Deserialize<'de> for Status {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let word = read_name(deserializer)?;
        Ok(match word.as_str() {
            "SUCCESS" => Status::Success,
            _ => Status::Other(word),
        })
    }
}

impl Status {
    /// The status as agy wrote it.
    pub(super) fn word(&self) -> &str {
        match self {
            Status::Success => "SUCCESS",
            Status::Other(word) => word,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Usage {
    pub(super) input_tokens: u64,
    pub(super) output_tokens: u64,
    pub(super) thinking_tokens: u64,
    pub(super) cache_read_tokens: u64,
}

impl Usage {
    pub(super) fn add(&mut self, other: &Usage) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.thinking_tokens = self.thinking_tokens.saturating_add(other.thinking_tokens);
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(other.cache_read_tokens);
    }
}

#[derive(Deserialize)]
pub(super) struct Denied {
    pub(super) action: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outer_row_arrays_with_object_payloads_are_rejected() {
        let usage =
            r#"{"input_tokens":1,"output_tokens":2,"thinking_tokens":3,"cache_read_tokens":4}"#;
        let init_row_arr = r#"[{"model":"gemini-3-flash"}]"#;
        assert!(
            Event::typed_init(init_row_arr).is_none(),
            "init-row-arr (typed_init)"
        );

        let cold_step_row_arr = r#"[{"step_type":"agent_response","state":"DONE"}]"#;
        let step_row_arr =
            format!(r#"[{{"step_type":"agent_response","state":"DONE","usage":{usage}}}]"#);
        let result_row_arr = format!(
            r#"[{{"status":"SUCCESS","response":"OK","usage":{usage},"num_turns":1,"denied_actions":[{{"action":"run_command"}}],"error":null}}]"#
        );

        let cases: [(&str, Event, bool, &str); 5] = [
            ("init-row-arr", Event::Init, false, init_row_arr),
            (
                "cold-step-row-arr",
                Event::StepUpdate,
                false,
                cold_step_row_arr,
            ),
            ("step-row-arr", Event::StepUpdate, true, &step_row_arr),
            ("result-row-arr-cold", Event::Result, false, &result_row_arr),
            (
                "result-row-arr-rejoin",
                Event::Result,
                true,
                &result_row_arr,
            ),
        ];
        for (label, event, rejoined, text) in cases {
            assert!(event.typed(text, rejoined).is_none(), "{label}");
        }
    }

    #[test]
    fn tool_step_wire_enforces_k1_and_treats_unmeasured_call_id_sides_as_none() {
        let cid = "748dd25c-0bb4-4139-8382-5ca1f2c1991c";
        let rejected = [
            (
                "tool-info-array",
                format!(
                    r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"DONE","conversation_id":"{cid}","step_index":2,"tool_name":"search_web","tool_info":["bad"]}}}}"#
                ),
            ),
            (
                "tool-info-null",
                format!(
                    r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"DONE","conversation_id":"{cid}","step_index":2,"tool_name":"search_web","tool_info":null}}}}"#
                ),
            ),
            (
                "tool-info-dup",
                r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"search_web","tool_info":{},"tool_info":{}}}"#.to_string(),
            ),
            (
                "tool-info-error-dup",
                r#"{"event":"step_update","step_update":{"step_type":"tool","state":"ERROR","tool_name":"search_web","tool_info":{"error":{},"error":{}}}}"#.to_string(),
            ),
            (
                "tool-name-dup",
                r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"a","tool_name":"b"}}"#.to_string(),
            ),
            (
                "tool-name-non-str",
                r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":123}}"#.to_string(),
            ),
            (
                "cid-dup",
                format!(
                    r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"DONE","conversation_id":"{cid}","conversation_id":"{cid}","step_index":2,"tool_name":"search_web"}}}}"#
                ),
            ),
            (
                "step-index-dup",
                format!(
                    r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"DONE","conversation_id":"{cid}","step_index":2,"step_index":3,"tool_name":"search_web"}}}}"#
                ),
            ),
        ];
        for rejoined in [false, true] {
            for (label, text) in &rejected {
                assert!(
                    Event::StepUpdate.typed(text, rejoined).is_none(),
                    "{label} rejoined={rejoined}"
                );
            }
        }

        let unmeasured = [
            (
                "cid-int",
                r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","conversation_id":123,"step_index":2,"tool_name":"search_web"}}"#,
                None,
                Some(2),
            ),
            (
                "idx-neg",
                r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","conversation_id":"748dd25c-0bb4-4139-8382-5ca1f2c1991c","step_index":-1,"tool_name":"search_web"}}"#,
                Some(cid),
                None,
            ),
            (
                "idx-str",
                r#"{"event":"step_update","step_update":{"step_type":"tool","state":"ERROR","conversation_id":"748dd25c-0bb4-4139-8382-5ca1f2c1991c","step_index":"2","tool_name":"search_web","tool_info":{"error":{"message":"denied"},"parameters":{"query":"secret"}}}}"#,
                Some(cid),
                None,
            ),
            (
                "both-absent",
                r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"search_web","tool_info":{"error":null}}}"#,
                None,
                None,
            ),
        ];
        for rejoined in [false, true] {
            for (label, text, want_cid, want_idx) in unmeasured {
                let Some(Row::Step(step)) = Event::StepUpdate.typed(text, rejoined) else {
                    panic!("{label} rejoined={rejoined}: expected Step");
                };
                assert_eq!(step.conversation_id.as_deref(), want_cid, "{label}");
                assert_eq!(step.step_index, want_idx, "{label}");
            }
        }
    }
}
