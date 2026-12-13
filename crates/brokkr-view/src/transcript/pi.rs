//! Pi version 3 session trees, displayed as retained entries in append order.

use serde::Deserialize;

use super::{recorded, Admitted, Block, Projection, Role, TurnCollector, Unavailable};

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "type")]
    kind: HeaderKind,
    version: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum HeaderKind {
    Session,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: Option<String>,
    parent_id: Option<String>,
    timestamp: Option<String>,
    #[serde(flatten)]
    kind: EntryKind,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum EntryKind {
    Message {
        message: Message,
    },
    ModelChange,
    ThinkingLevelChange,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "camelCase")]
enum Message {
    User {
        content: Vec<Content>,
    },
    Assistant(Box<Assistant>),
    #[serde(rename_all = "camelCase")]
    ToolResult {
        tool_call_id: String,
        tool_name: String,
        is_error: bool,
        content: Vec<Content>,
    },
    System,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assistant {
    provider: String,
    model: String,
    thinking_level: String,
    usage: Usage,
    stop_reason: String,
    error_message: Option<String>,
    content: Vec<Content>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    #[serde(default)]
    reasoning: u64,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Content {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
    },
    ToolCall {
        id: String,
        name: String,
        #[serde(deserialize_with = "argument_text")]
        arguments: String,
    },
    #[serde(other)]
    Unknown,
}

fn argument_text<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    Ok(serde_json::Value::deserialize(input)?.to_string())
}

pub(super) fn project(admitted: &Admitted<'_>, projection: &mut Projection) {
    let mut lines = admitted.text.split_inclusive('\n');
    let header = lines
        .next()
        .and_then(|line| serde_json::from_str::<Header>(line).ok());
    if !matches!(
        header,
        Some(Header {
            kind: HeaderKind::Session,
            version: 3
        })
    ) {
        projection.unavailable = Some(Unavailable::UnsupportedFormat);
        return;
    }
    let mut collector = TurnCollector::new(admitted.overflow);
    let mut previous = None;
    for line in lines {
        if !line.ends_with('\n') && admitted.overflow {
            break;
        }
        match serde_json::from_str::<Entry>(line) {
            Ok(entry) => project_entry(entry, &mut previous, &mut collector, projection),
            Err(_) => projection.skipped_lines += 1,
        }
    }
    collector.finish(projection);
}

fn project_entry(
    entry: Entry,
    previous: &mut Option<String>,
    collector: &mut TurnCollector,
    projection: &mut Projection,
) {
    let (role, blocks) = match entry.kind {
        EntryKind::Message { message } => message.project(),
        EntryKind::ModelChange | EntryKind::ThinkingLevelChange => (Role::NoTurn, Vec::new()),
        EntryKind::Unknown => unknown(),
    };
    if role == Role::InvalidRecorded {
        projection.unrecognized_records += 1;
    }
    if entry.id.is_some() {
        if entry.parent_id != *previous {
            collector.admit(
                Role::System,
                String::new(),
                vec![Block::omitted("session branch")],
            );
        }
        *previous = entry.id;
    }
    let ts = entry
        .timestamp
        .filter(|ts| recorded::timestamp(ts))
        .unwrap_or_default();
    collector.admit(role, ts, blocks);
}

impl Message {
    fn project(self) -> (Role, Vec<Block>) {
        match self {
            Self::User { content } => (Role::User, content_blocks(content)),
            Self::Assistant(assistant) => (Role::Assistant, assistant.blocks()),
            Self::ToolResult {
                tool_call_id,
                tool_name,
                is_error,
                content,
            } => {
                let status = if is_error { "error" } else { "ok" };
                let mut blocks = vec![Block::tool_result(format!(
                    "{tool_name} ({tool_call_id}): {status}"
                ))];
                blocks.extend(content_blocks(content));
                (Role::Tool, blocks)
            }
            Self::System => (Role::NoTurn, Vec::new()),
            Self::Unknown => unknown(),
        }
    }
}

impl Assistant {
    fn blocks(self) -> Vec<Block> {
        let Usage {
            input,
            output,
            cache_read,
            cache_write,
            reasoning,
        } = self.usage;
        let mut blocks = vec![Block::text(format!(
            "{}/{} · thinking {} · stop {} · tokens in {input}, out {output}, cache read {cache_read}, cache write {cache_write}, reasoning {reasoning}",
            self.provider, self.model, self.thinking_level, self.stop_reason,
        ))];
        blocks.extend(content_blocks(self.content));
        blocks.extend(self.error_message.map(Block::text));
        blocks
    }
}

fn content_blocks(content: Vec<Content>) -> Vec<Block> {
    content
        .into_iter()
        .map(|block| match block {
            Content::Text { text } => Block::text(text),
            Content::Thinking { thinking } => Block::reasoning(thinking),
            Content::ToolCall {
                id,
                name,
                arguments,
            } => Block::tool(format!("{name} ({id}) {arguments}")),
            Content::Unknown => Block::omitted("unknown pi content"),
        })
        .collect()
}

fn unknown() -> (Role, Vec<Block>) {
    (
        Role::InvalidRecorded,
        vec![Block::omitted("unknown pi entry")],
    )
}

#[cfg(test)]
mod tests;
