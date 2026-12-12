//! The opencode NDJSON projection. Extra fields of known records stay at the edge.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{plain, Pin, TurnError};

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
    pub(super) tool: String,
    pub(super) state: ToolState,
}

#[derive(Deserialize)]
pub(super) struct ToolState {
    pub(super) status: ToolStatus,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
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

    pub(super) fn record(&self) -> impl Iterator<Item = (String, Value)> {
        let tokens = &self.tokens;
        // The journal represents token counts as integers. Round only the
        // final sums, never the individual usage samples.
        let input = tokens.input + tokens.cache.read + tokens.cache.write;
        // The 2.x rows omit total. Each bucket contributes once to the
        // zero-usage check for a reported zero cost.
        let total = input + tokens.output + tokens.reasoning;
        let counts = [
            ("input_tokens", input),
            ("output_tokens", tokens.output),
            ("reasoning_output_tokens", tokens.reasoning),
            ("cache_read_tokens", tokens.cache.read),
            ("cache_write_tokens", tokens.cache.write),
        ];
        let cost = (self.cost.is_finite() && (self.cost > 0.0 || total == 0.0))
            .then_some(("total_cost_usd".into(), Value::from(self.cost)));
        counts
            .into_iter()
            .map(|(key, value)| (key.into(), Value::from(value.round() as u64)))
            .chain(cost)
    }
}

#[derive(Deserialize)]
pub(super) struct ProviderError {
    #[serde(rename = "type")]
    name: String,
    // Messages and response bodies can echo parts of credentials.
    #[serde(rename = "message")]
    _message: serde::de::IgnoredAny,
    status: Option<u16>,
}

impl ProviderError {
    pub(super) fn refusal(self, pin: &Pin) -> TurnError {
        if self.name == "provider.no-route" {
            return TurnError::Unavailable {
                model: pin.model.clone(),
                key: pin.key.clone(),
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
