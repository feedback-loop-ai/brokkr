//! The opencode NDJSON projection. Extra fields of known records stay at the edge.

use serde::Deserialize;
use serde_json::{Map, Value};

use super::{plain, Pin, TurnError};
use crate::adapters::{insert_positive, insert_subset_positive, probe::admitted_tool_name};

#[derive(Deserialize)]
pub(super) struct Row {
    #[serde(rename = "sessionID")]
    pub(super) session: String,
    #[serde(flatten)]
    pub(super) event: Event,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Event {
    StepStart,
    Text {
        part: Text,
    },
    Reasoning,
    ToolUse {
        part: Tool,
    },
    StepFinish {
        part: Finish,
    },
    Error {
        error: ProviderError,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
pub(super) struct Text {
    pub(super) text: String,
}

#[derive(Deserialize)]
pub(super) struct Tool {
    #[serde(deserialize_with = "seat_record_tool")]
    pub(super) tool: String,
    pub(super) state: ToolState,
}

/// An opencode tool name is a seat-record `tool` value: it must match
/// the schema's `^[A-Za-z0-9][A-Za-z0-9._:/-]*$` grammar and 80-byte
/// bound (`minLength: 1`), whichever status the row carries, so the
/// typed edge refuses a row the checkpoint would reject (decision 0071
/// ruling 3).
fn seat_record_tool<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let tool = String::deserialize(deserializer)?;
    if admitted_tool_name(&tool) {
        Ok(tool)
    } else {
        Err(serde::de::Error::custom("invalid opencode tool name"))
    }
}

#[derive(Deserialize)]
pub(super) struct ToolState {
    pub(super) status: ToolStatus,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum ToolStatus {
    Completed,
    Error,
}

#[derive(Copy, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum FinishReason {
    Stop,
    ToolCalls,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
pub(super) struct Finish {
    pub(super) reason: FinishReason,
    #[serde(rename = "messageID")]
    pub(super) message: Option<String>,
    tokens: Tokens,
    cost: f64,
}

#[derive(Default, Deserialize)]
struct Tokens {
    input: f64,
    output: f64,
    reasoning: f64,
    cache: Cache,
}

#[derive(Default, Deserialize)]
struct Cache {
    read: f64,
    write: f64,
}

#[derive(Default)]
pub(super) struct Usage {
    tokens: Tokens,
    cost: f64,
}

impl Usage {
    pub(super) fn add(&mut self, step: &Finish) {
        self.tokens.input += step.tokens.input;
        self.tokens.output += step.tokens.output;
        self.tokens.reasoning += step.tokens.reasoning;
        self.tokens.cache.read += step.tokens.cache.read;
        self.tokens.cache.write += step.tokens.cache.write;
        self.cost += step.cost;
    }

    pub(super) fn record(&self, report_cost: bool) -> Map<String, Value> {
        let tokens = &self.tokens;
        // The journal represents token counts as integers. Round only the
        // final sums, never the individual usage samples.
        let input = (tokens.input + tokens.cache.read).round() as u64;
        let output = (tokens.output + tokens.reasoning).round() as u64;
        // Decision 0035 ruling 4 keeps cache writes on their own axis.
        let mut record = Map::new();
        insert_positive(&mut record, "input_tokens", input);
        insert_positive(&mut record, "output_tokens", output);
        insert_subset_positive(
            &mut record,
            "reasoning_output_tokens",
            tokens.reasoning.round() as u64,
            output,
        );
        insert_subset_positive(
            &mut record,
            "cache_read_tokens",
            tokens.cache.read.round() as u64,
            input,
        );
        insert_positive(
            &mut record,
            "cache_write_tokens",
            tokens.cache.write.round() as u64,
        );
        // seat-record v9 requires total_cost_usd > 0 when present, so a zero
        // or non-positive report stays absent.
        if report_cost && self.cost.is_finite() && self.cost > 0.0 {
            record.insert("total_cost_usd".into(), Value::from(self.cost));
        }
        record
    }
}

const ULTRA_LIMITING_TEXT: &str = "Google is limiting requests right now";
const ULTRA_UNAVAILABLE_PLAN_TEXT: &str = "isn't available on the";

#[derive(Deserialize)]
#[serde(untagged)]
enum ProviderMessage {
    Text(String),
    Other(serde::de::IgnoredAny),
}

impl ProviderMessage {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Other(_) => None,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct ProviderError {
    #[serde(rename = "type")]
    name: String,
    // Messages and response bodies can echo parts of credentials, so the text
    // is inspected only for fixed Ultra quota signatures and never echoed out.
    // A provider may also shape a non-text message as an object; those rows
    // still classify from type and status instead of becoming unreadable.
    #[serde(default)]
    message: Option<ProviderMessage>,
    status: Option<u16>,
}

impl ProviderError {
    pub(super) fn refusal(self, pin: &Pin) -> TurnError {
        // Google AI Ultra's plan-limit refusal can arrive inside
        // provider.no-route with the measured plan-limit message, so the
        // quota signature is checked before the sign-in/no-route branch.
        let message = self.message.as_ref().and_then(ProviderMessage::text);
        if pin.is_ultra() && (self.status == Some(429) || is_ultra_quota(message)) {
            return TurnError::UltraQuota {
                status: self.status,
            };
        }
        if self.name == "provider.no-route" {
            return match pin.key() {
                Some(key) => TurnError::Unavailable {
                    model: pin.model.clone(),
                    key: key.to_owned(),
                },
                None => TurnError::UltraUnavailable {
                    model: pin.model.clone(),
                },
            };
        }
        let name = if plain(&self.name) {
            self.name
        } else {
            "unnamed error".into()
        };
        TurnError::Provider {
            name,
            status: self.status,
        }
    }
}

fn is_ultra_quota(message: Option<&str>) -> bool {
    message.is_some_and(|text| {
        text.contains(ULTRA_LIMITING_TEXT) || text.contains(ULTRA_UNAVAILABLE_PLAN_TEXT)
    })
}
