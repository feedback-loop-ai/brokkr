//! Grok Build's kept `chat_history.jsonl` session transcript.
//!
//! Each line is one typed JSON object (`system`, `user`, `reasoning`,
//! `assistant`, or `tool_result`) stored under
//! `<home>/.grok/sessions/<encoded-cwd>/<uuid>/chat_history.jsonl`.
//! The reader is fail-closed: an empty file, a non-object line, or a malformed
//! known record refuses the whole transcript with `unsupported-format`.

use serde::Deserialize;

use super::{Admitted, Block, Projection, Role, TurnCollector, Unavailable};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Row {
    System(SystemRow),
    User(UserRow),
    Reasoning(ReasoningRow),
    Assistant(AssistantRow),
    ToolResult(ToolResultRow),
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SystemRow {
    #[serde(rename = "content")]
    _content: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserRow {
    content: Vec<TextBlock>,
    #[serde(default, rename = "prompt_index")]
    _prompt_index: Option<u64>,
    #[serde(default, rename = "synthetic_reason")]
    _synthetic_reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReasoningRow {
    #[serde(rename = "id")]
    _id: String,
    #[serde(rename = "encrypted_content")]
    _encrypted_content: String,
    #[serde(rename = "status")]
    _status: String,
    summary: Vec<TextBlock>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssistantRow {
    content: String,
    model_id: String,
    #[serde(rename = "model_fingerprint")]
    _model_fingerprint: String,
    reasoning_effort: String,
    #[serde(default)]
    tool_calls: Vec<ToolCall>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolResultRow {
    tool_call_id: String,
    content: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextBlock {
    #[serde(rename = "type")]
    _kind: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolCall {
    id: String,
    name: String,
    arguments: String,
}

impl Row {
    fn project(self) -> (Role, Vec<Block>) {
        match self {
            Self::System(row) => {
                let _ = row._content;
                (Role::NoTurn, Vec::new())
            }
            Self::User(UserRow { content, .. }) => {
                let blocks = text_blocks(content, Block::text);
                if blocks.is_empty() {
                    (Role::NoTurn, Vec::new())
                } else {
                    (Role::User, blocks)
                }
            }
            Self::Reasoning(ReasoningRow { summary, .. }) => {
                let blocks = text_blocks(summary, Block::reasoning);
                if blocks.is_empty() {
                    (Role::NoTurn, Vec::new())
                } else {
                    (Role::Assistant, blocks)
                }
            }
            Self::Assistant(AssistantRow {
                content,
                model_id,
                reasoning_effort,
                tool_calls,
                ..
            }) => {
                let mut blocks = vec![Block::text(format!(
                    "{model_id} · reasoning {reasoning_effort}"
                ))];
                if !content.is_empty() {
                    blocks.push(Block::text(content));
                }
                for call in tool_calls {
                    let rendered = if call.arguments.is_empty() {
                        format!("{} ({})", call.name, call.id)
                    } else {
                        format!("{} ({}) {}", call.name, call.id, call.arguments)
                    };
                    blocks.push(Block::tool(rendered));
                }
                (Role::Assistant, blocks)
            }
            Self::ToolResult(ToolResultRow {
                tool_call_id,
                content,
            }) => {
                let rendered = if content.is_empty() {
                    format!("tool result ({tool_call_id})")
                } else {
                    format!("tool result ({tool_call_id}): {content}")
                };
                (Role::Tool, vec![Block::tool_result(rendered)])
            }
            Self::Unknown => (
                Role::InvalidRecorded,
                vec![Block::omitted("unknown grok record")],
            ),
        }
    }
}

fn text_blocks(items: Vec<TextBlock>, build: fn(String) -> Block) -> Vec<Block> {
    items
        .into_iter()
        .filter(|item| !item.text.is_empty())
        .map(|item| build(item.text))
        .collect()
}

fn parse_row(line: &str) -> Option<Row> {
    line.trim_start()
        .starts_with('{')
        .then(|| serde_json::from_str::<Row>(line).ok())
        .flatten()
}

pub(super) fn project(admitted: &Admitted<'_>, projection: &mut Projection) {
    let mut collector = TurnCollector::new(admitted.overflow);
    let mut count = 0usize;
    for line in admitted.text.split_inclusive('\n') {
        if admitted.overflow && !line.ends_with('\n') {
            break;
        }
        let Some(row) = parse_row(line) else {
            projection.unavailable = Some(Unavailable::UnsupportedFormat);
            return;
        };
        count += 1;
        let (role, blocks) = row.project();
        if role == Role::InvalidRecorded {
            projection.unrecognized_records += 1;
        }
        collector.admit(role, String::new(), blocks);
    }
    if count == 0 {
        projection.unavailable = Some(Unavailable::UnsupportedFormat);
        return;
    }
    collector.finish(projection);
}

#[cfg(test)]
mod tests;
