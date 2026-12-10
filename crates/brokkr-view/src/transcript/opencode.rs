//! Project a kept OpenCode export. The CLI acquires the bounded snapshot.

use serde::Deserialize;
use serde_json::Value;

use super::{Admitted, Block, Projection, Role, TurnCollector, Unavailable};

#[derive(Deserialize)]
struct Export {
    messages: Vec<Message>,
}

#[derive(Deserialize)]
struct Message {
    info: MessageInfo,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
enum MessageInfo {
    User {
        model: Model,
    },
    Assistant {
        #[serde(flatten)]
        model: Model,
        tokens: Tokens,
        cost: f64,
        finish: Option<String>,
        error: Option<Value>,
    },
}

#[derive(Deserialize)]
struct Model {
    #[serde(rename = "providerID")]
    provider: String,
    #[serde(rename = "modelID")]
    model: String,
    variant: Option<String>,
}

impl Model {
    fn display(&self) -> String {
        let variant = self.variant.as_deref().unwrap_or("default");
        format!("Model: {}/{} ({variant})", self.provider, self.model)
    }
}

#[derive(Deserialize)]
struct Tokens {
    total: f64,
    input: f64,
    output: f64,
    reasoning: f64,
    cache: Cache,
}

#[derive(Deserialize)]
struct Cache {
    read: f64,
    write: f64,
}

impl Tokens {
    fn display(&self) -> String {
        format!(
            "Tokens: {} total, {} input, {} output, {} reasoning, {} cache read, {} cache write",
            self.total, self.input, self.output, self.reasoning, self.cache.read, self.cache.write
        )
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
        tool: String,
        state: Tool,
    },
    StepStart,
    StepFinish,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum Tool {
    Completed {
        input: Value,
        output: String,
    },
    Error {
        input: Value,
        error: String,
    },
    Running {
        input: Value,
    },
    Pending {
        input: Value,
    },
    #[serde(other)]
    Unknown,
}

impl Tool {
    fn project(self, name: &str, blocks: &mut Vec<Block>) {
        match self {
            Self::Completed { input, output } => {
                blocks.push(Block::tool(format!("{name} (completed)\nInput: {input}")));
                blocks.push(Block::tool_result(output));
            }
            Self::Error { input, error } => {
                blocks.push(Block::tool(format!("{name} (error)\nInput: {input}")));
                blocks.push(Block::tool_result(error));
            }
            Self::Running { input } => blocks.push(Block::tool(format!(
                "{name} (running, unfinished)\nInput: {input}"
            ))),
            Self::Pending { input } => blocks.push(Block::tool(format!(
                "{name} (pending, unfinished)\nInput: {input}"
            ))),
            Self::Unknown => blocks.push(Block::omitted("unknown OpenCode tool status")),
        }
    }
}

impl MessageInfo {
    fn project(self, blocks: &mut Vec<Block>) -> Role {
        match self {
            Self::User { model } => {
                blocks.push(Block::text(model.display()));
                Role::User
            }
            Self::Assistant {
                model,
                tokens,
                cost,
                finish,
                error,
            } => {
                let finish = finish.as_deref().unwrap_or("unfinished");
                blocks.push(Block::text(format!(
                    "{}\n{}\nCost: {cost}\nFinish: {finish}",
                    model.display(),
                    tokens.display()
                )));
                if let Some(error) = error {
                    blocks.push(Block::text(format!("Error: {error}")));
                }
                Role::Assistant
            }
        }
    }
}

pub(super) fn project(admitted: &Admitted<'_>, projection: &mut Projection) {
    let Ok(export) = serde_json::from_str::<Export>(admitted.text) else {
        projection.unavailable = Some(Unavailable::UnsupportedFormat);
        return;
    };
    let mut collector = TurnCollector::new(admitted.overflow);
    for message in export.messages {
        let mut blocks = Vec::new();
        let role = message.info.project(&mut blocks);
        for part in message.parts {
            match part {
                Part::Text { text } => blocks.push(Block::text(text)),
                Part::Reasoning { text } => blocks.push(Block::reasoning(text)),
                Part::Tool { tool, state } => state.project(&tool, &mut blocks),
                Part::StepStart | Part::StepFinish => {}
                Part::Unknown => {
                    projection.unrecognized_records += 1;
                    blocks.push(Block::omitted("unknown OpenCode part"));
                }
            }
        }
        collector.admit(role, String::new(), blocks);
    }
    collector.finish(projection);
}

#[cfg(test)]
mod tests;
