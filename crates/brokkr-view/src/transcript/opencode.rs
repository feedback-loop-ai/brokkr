//! Project a kept OpenCode export. The CLI acquires the bounded snapshot.

use serde::{de::IgnoredAny, Deserialize};
use serde_json::Value;

use super::{Admitted, Block, Projection, Role, TurnCollector, Unavailable};

#[derive(Deserialize)]
struct Export {
    info: SessionInfo,
    messages: Vec<Record<WireMessage>>,
}

#[derive(Deserialize)]
struct SessionInfo {
    id: String,
}

/// A damaged message or part leaves the rest of the export readable.
#[derive(Deserialize)]
#[serde(untagged)]
enum Record<T> {
    Known(T),
    Unknown(IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WireMessage {
    Current(CurrentMessage),
    Legacy(Box<Message>),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum CurrentMessage {
    User { text: String },
    Assistant(Box<CurrentAssistant>),
    Idle,
    ModelSwitched,
}

#[derive(Deserialize)]
struct CurrentAssistant {
    model: CurrentModel,
    tokens: Option<Tokens>,
    cost: Option<f64>,
    finish: Option<String>,
    error: Option<CurrentError>,
    content: Vec<Record<Part>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CurrentError {
    Structured {
        #[serde(rename = "type")]
        kind: String,
        message: String,
    },
    Unknown(IgnoredAny),
}

enum AssistantError {
    Current(CurrentError),
    Legacy(Value),
}

impl<'de> Deserialize<'de> for AssistantError {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self::Legacy)
    }
}

impl AssistantError {
    fn project(self, blocks: &mut Vec<Block>) {
        match self {
            Self::Current(CurrentError::Structured { kind, message }) => {
                blocks.push(Block::text(format!("Error: {kind}: {message}")));
            }
            Self::Current(CurrentError::Unknown(_)) => {
                blocks.push(Block::omitted("unknown OpenCode error"));
            }
            Self::Legacy(error) => {
                blocks.push(Block::text(format!("Error: {error}")));
            }
        }
    }
}

#[derive(Deserialize)]
struct CurrentModel {
    #[serde(flatten)]
    provider: ProviderModel,
    id: Option<String>,
}

impl WireMessage {
    fn project(self, projection: &mut Projection, collector: &mut TurnCollector) {
        let message = match self {
            Self::Legacy(message) => *message,
            Self::Current(CurrentMessage::Idle | CurrentMessage::ModelSwitched) => return,
            Self::Current(CurrentMessage::User { text }) => Message {
                info: Some(MessageInfo::User { model: None }),
                parts: vec![Record::Known(Part::Text { text })],
            },
            Self::Current(CurrentMessage::Assistant(assistant)) => Message {
                info: Some(MessageInfo::Assistant {
                    model: Model {
                        provider: assistant.model.provider,
                        model: assistant.model.id,
                    },
                    tokens: assistant.tokens.map(Tokens::with_total),
                    cost: assistant.cost,
                    finish: assistant.finish,
                    error: assistant.error.map(AssistantError::Current),
                }),
                parts: assistant.content,
            },
        };
        message.project(projection, collector);
    }
}

#[derive(Deserialize)]
struct Message {
    info: Option<MessageInfo>,
    #[serde(default)]
    parts: Vec<Record<Part>>,
}

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
enum MessageInfo {
    User {
        model: Option<Model>,
    },
    Assistant {
        #[serde(flatten)]
        model: Model,
        tokens: Option<Tokens>,
        cost: Option<f64>,
        finish: Option<String>,
        error: Option<AssistantError>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
struct Model {
    #[serde(flatten)]
    provider: ProviderModel,
    #[serde(rename = "modelID")]
    model: Option<String>,
}

#[derive(Deserialize)]
struct ProviderModel {
    #[serde(rename = "providerID")]
    id: Option<String>,
    variant: Option<String>,
}

impl Model {
    fn display(&self) -> Option<String> {
        let variant = self.provider.variant.as_deref().unwrap_or("default");
        let (provider, model) = self.provider.id.as_deref().zip(self.model.as_deref())?;
        Some(format!("Model: {provider}/{model} ({variant})"))
    }
}

#[derive(Deserialize)]
struct Tokens {
    total: Option<f64>,
    input: Option<f64>,
    output: Option<f64>,
    reasoning: Option<f64>,
    cache: Option<Cache>,
}

#[derive(Deserialize)]
struct Cache {
    read: Option<f64>,
    write: Option<f64>,
}

impl Tokens {
    fn components(&self) -> [Option<f64>; 5] {
        let cache = self.cache.as_ref();
        [
            self.input,
            self.output,
            self.reasoning,
            cache.and_then(|cache| cache.read),
            cache.and_then(|cache| cache.write),
        ]
    }

    fn with_total(mut self) -> Self {
        self.total = self.components().into_iter().sum::<Option<f64>>();
        self
    }

    fn display(&self) -> (bool, Option<String>) {
        let [input, output, reasoning, cache_read, cache_write] = self.components();
        let counts = [
            ("total", self.total),
            ("input", input),
            ("output", output),
            ("reasoning", reasoning),
            ("cache read", cache_read),
            ("cache write", cache_write),
        ];
        let lines: Vec<_> = counts
            .into_iter()
            .filter_map(|(name, count)| count.map(|count| format!("{count} {name}")))
            .collect();
        let complete = lines.len() == counts.len();
        let text = (!lines.is_empty()).then(|| format!("Tokens: {}", lines.join(", ")));
        (complete, text)
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Part {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    Tool {
        #[serde(alias = "name")]
        tool: Option<String>,
        state: Option<Tool>,
    },
    StepStart,
    StepFinish,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
struct Tool {
    status: Option<ToolStatus>,
    input: Option<Value>,
    output: Option<String>,
    error: Option<ToolError>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ToolError {
    Legacy(String),
    Current { message: String },
}

impl ToolError {
    fn message(self) -> String {
        match self {
            Self::Legacy(message) | Self::Current { message } => message,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ToolStatus {
    Completed,
    Error,
    Running,
    Pending,
    #[serde(other)]
    Unknown,
}

impl Tool {
    fn project(self, name: &str, blocks: &mut Vec<Block>) {
        use ToolStatus::{Completed, Error, Pending, Running, Unknown};
        let (status, result) = match self.status {
            Some(Completed) => ("completed", self.output),
            Some(Error) => ("error", self.error.map(ToolError::message)),
            Some(Running) => ("running", None),
            Some(Pending) => ("pending", None),
            Some(Unknown) => {
                blocks.push(Block::omitted("unknown OpenCode tool status"));
                return;
            }
            None => ("tool status unavailable", None),
        };
        let unfinished = if result.is_none() { ", unfinished" } else { "" };
        let mut text = format!("{name} ({status}{unfinished})");
        if let Some(input) = self.input {
            text.push_str(&format!("\nInput: {input}"));
        }
        blocks.push(Block::tool(text));
        if let Some(result) = result {
            blocks.push(Block::tool_result(result));
        }
    }
}

impl MessageInfo {
    fn project(self, blocks: &mut Vec<Block>) -> Role {
        match self {
            Self::User { model } => {
                if let Some(display) = model.and_then(|model| model.display()) {
                    blocks.push(Block::text(display));
                }
                Role::User
            }
            Self::Assistant {
                model,
                tokens,
                cost,
                finish,
                error,
            } => {
                let model = model.display();
                let (tokens_complete, tokens) =
                    tokens.map_or((false, None), |tokens| tokens.display());
                let complete = model.is_some() && tokens_complete && cost.is_some();
                let finish = finish
                    .as_deref()
                    .filter(|_| complete)
                    .unwrap_or("unfinished");
                let lines = model
                    .into_iter()
                    .chain(tokens)
                    .chain(cost.map(|cost| format!("Cost: {cost}")))
                    .chain([format!("Finish: {finish}")]);
                blocks.push(Block::text(lines.collect::<Vec<_>>().join("\n")));
                if let Some(error) = error {
                    error.project(blocks);
                }
                Role::Assistant
            }
            Self::Unknown => {
                blocks.push(Block::omitted("unknown OpenCode message"));
                Role::InvalidRecorded
            }
        }
    }
}

impl Message {
    fn project(self, projection: &mut Projection, collector: &mut TurnCollector) {
        use Record::{Known, Unknown};
        let mut blocks = Vec::new();
        let role = self
            .info
            .unwrap_or(MessageInfo::Unknown)
            .project(&mut blocks);
        for part in self.parts {
            match part {
                Known(Part::Text { text }) => blocks.push(Block::text(text)),
                Known(Part::Reasoning { text }) => blocks.push(Block::reasoning(text)),
                Known(Part::Tool { tool, state }) => {
                    let name = tool.as_deref().unwrap_or("OpenCode tool");
                    match state {
                        Some(state) => state.project(name, &mut blocks),
                        None => blocks.push(Block::tool(format!("{name} (unfinished)"))),
                    }
                }
                Known(Part::StepStart | Part::StepFinish) => {}
                Known(Part::Unknown) | Unknown(_) => {
                    projection.unrecognized_records += 1;
                    blocks.push(Block::omitted("unknown OpenCode part"));
                }
            }
        }
        collector.admit(role, String::new(), blocks);
    }
}

pub(super) fn project(admitted: &Admitted<'_>, locator: Option<&str>, projection: &mut Projection) {
    let Ok(export) = serde_json::from_str::<Export>(admitted.text) else {
        projection.unavailable = Some(Unavailable::UnsupportedFormat);
        return;
    };
    if locator.is_some_and(|locator| export.info.id != locator) {
        projection.unavailable = Some(Unavailable::InvalidReference);
        return;
    }
    let mut collector = TurnCollector::new(admitted.overflow);
    for message in export.messages {
        match message {
            Record::Known(message) => message.project(projection, &mut collector),
            Record::Unknown(_) => projection.unrecognized_records += 1,
        }
    }
    collector.finish(projection);
}

#[cfg(test)]
mod tests;
