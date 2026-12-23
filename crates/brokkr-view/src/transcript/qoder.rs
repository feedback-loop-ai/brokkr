//! Qoder CLI's kept `<UUID>.jsonl` session transcript.
//!
//! Each line is one JSON object in the Claude-Code-shaped transcript Qoder
//! writes under `<config-dir>/projects/<cwd-slug>/<UUID>.jsonl`. The reader
//! is fail-closed: a line that is not a JSON object of the measured shape,
//! or a recorded `session_id` that differs from the locator's UUID, refuses
//! the whole transcript rather than guessing.

use serde::Deserialize;

use super::{recorded, Admitted, Block, Projection, Role, TurnCollector, Unavailable};

#[derive(Deserialize)]
struct Row {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    message: Option<Message>,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default, rename = "sessionId")]
    session_id_camel: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    content: Option<Content>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Blocks(Vec<BlockWire>),
}

#[derive(Deserialize)]
struct ToolInput {
    #[serde(default, deserialize_with = "deserialize_present_string")]
    file_path: Option<String>,
}

/// Distinguish omitted `file_path` (`None` via `#[serde(default)]`) from an
/// explicit `null` or non-string value (refused).
fn deserialize_present_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
struct BlockWire {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    thinking: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    input: Option<ToolInput>,
    #[serde(default)]
    content: Option<Box<Content>>,
    #[serde(default)]
    is_error: Option<bool>,
}

impl BlockWire {
    fn project(self) -> Option<Block> {
        match self.kind.as_str() {
            "text" => self.text.filter(|text| !text.is_empty()).map(Block::text),
            "thinking" | "redacted_thinking" => self
                .thinking
                .filter(|text| !text.is_empty())
                .map(Block::reasoning),
            "tool_use" => Some(Block::tool(tool_text(
                self.name.as_deref().unwrap_or("?"),
                self.input.as_ref(),
            ))),
            "tool_result" => Some(Block::tool_result(result_text(self.content, self.is_error))),
            "image" | "document" | "tool_use_summary" => None,
            _ => Some(Block::omitted("unknown qoder content")),
        }
    }
}

fn tool_text(name: &str, input: Option<&ToolInput>) -> String {
    let target = input
        .and_then(|input| input.file_path.as_deref())
        .filter(|path| !path.is_empty());
    match target {
        Some(path) => format!("{name} · {path}"),
        None => name.to_string(),
    }
}

fn result_text(content: Option<Box<Content>>, is_error: Option<bool>) -> String {
    let status = if is_error == Some(true) {
        "error"
    } else {
        "ok"
    };
    let body = match content.map(|content| *content) {
        Some(Content::Text(text)) => text,
        Some(Content::Blocks(blocks)) => blocks
            .into_iter()
            .filter_map(|block| block.text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
    };
    match body.is_empty() {
        true => format!("tool result ({status})"),
        false => format!("tool result ({status}): {body}"),
    }
}

fn role_of(kind: &str, message: Option<&Message>) -> Role {
    match message
        .and_then(|message| message.role.as_deref())
        .unwrap_or(kind)
    {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        "developer" => Role::Developer,
        "system" => Role::System,
        _ => Role::InvalidRecorded,
    }
}

fn project_row(row: Row, collector: &mut TurnCollector, projection: &mut Projection) {
    let Row {
        kind,
        message,
        timestamp,
        session_id: _,
        session_id_camel: _,
    } = row;
    let role = match kind.as_str() {
        "user" | "assistant" => role_of(&kind, message.as_ref()),
        "system"
        | "result"
        | "summary"
        | "progress"
        | "file-history-snapshot"
        | "queue-operation" => Role::NoTurn,
        _ => Role::InvalidRecorded,
    };
    let mut blocks = Vec::new();
    match kind.as_str() {
        "system"
        | "result"
        | "summary"
        | "progress"
        | "file-history-snapshot"
        | "queue-operation" => {}
        "user" | "assistant" => match message.and_then(|message| message.content) {
            Some(Content::Text(text)) if !text.is_empty() => blocks.push(Block::text(text)),
            Some(Content::Text(_)) | None => {}
            Some(Content::Blocks(wire)) => {
                for block in wire {
                    if let Some(block) = block.project() {
                        blocks.push(block);
                    }
                }
            }
        },
        _ => {
            projection.unrecognized_records += 1;
            blocks.push(Block::omitted("unknown qoder record"));
        }
    }
    let ts = timestamp
        .filter(|ts| recorded::timestamp(ts))
        .unwrap_or_default();
    collector.admit(role, ts, blocks);
}

/// Whether every session identity spelling present on the row agrees with
/// the locator's UUID. Any contradiction refuses the whole transcript.
fn session_id_matches(row: &Row, uuid: &str) -> bool {
    row.session_id.as_deref().is_none_or(|id| id == uuid)
        && row.session_id_camel.as_deref().is_none_or(|id| id == uuid)
}

/// Project a kept Qoder transcript. `locator` names the file
/// `projects/<cwd-slug>/<UUID>.jsonl`; a row naming another session refuses
/// the projection.
pub(super) fn project(admitted: &Admitted<'_>, locator: Option<&str>, projection: &mut Projection) {
    let uuid = locator.and_then(|locator| {
        let name = locator.rsplit('/').next()?;
        name.strip_suffix(".jsonl")
    });
    let mut collector = TurnCollector::new(admitted.overflow);
    let mut seen = false;
    for line in admitted.text.split_inclusive('\n') {
        if !line.ends_with('\n') && admitted.overflow {
            break;
        }
        if !line.trim_start().starts_with('{') {
            projection.unavailable = Some(Unavailable::UnsupportedFormat);
            return;
        }
        let Ok(row) = serde_json::from_str::<Row>(line) else {
            projection.unavailable = Some(Unavailable::UnsupportedFormat);
            return;
        };
        if uuid.is_some_and(|uuid| !session_id_matches(&row, uuid)) {
            projection.unavailable = Some(Unavailable::InvalidReference);
            return;
        }
        seen = true;
        project_row(row, &mut collector, projection);
    }
    if !seen {
        projection.unavailable = Some(Unavailable::UnsupportedFormat);
        return;
    }
    collector.finish(projection);
}

#[cfg(test)]
mod tests;
