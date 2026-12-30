//! Read committed messages and tool exchanges, omitting deltas and private
//! provider context. The same session can contain several completed turns.

use serde::Deserialize;

use super::{Admitted, Block, Projection, Role, TurnCollector, Unavailable};

#[derive(Deserialize)]
#[serde(untagged)]
enum Row {
    Envelope(Envelope),
    Frame {
        #[serde(rename = "retained_frame")]
        _frame: String,
    },
    Marker {
        #[serde(rename = "retained_marker")]
        _marker: String,
    },
}

#[derive(Deserialize)]
struct Envelope {
    schema_version: u32,
    stream: Stream,
    #[serde(flatten)]
    payload: Payload,
}

#[derive(Deserialize)]
struct Stream {
    id: String,
}

#[derive(Deserialize)]
#[serde(tag = "payload_type")]
enum Payload {
    #[serde(rename = "runtime.session")]
    Session { payload: Session },
    #[serde(other)]
    Metadata,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Session {
    Run {
        event: Event,
    },
    #[serde(other)]
    Metadata,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Event {
    Started {
        prompt: String,
    },
    AssistantMessageCommitted {
        text: String,
    },
    ReasoningSummaryCommitted {
        text: String,
    },
    AssistantToolCallsCommitted {
        tool_calls: Vec<Call>,
    },
    ToolResultBatchCommitted {
        results: Vec<Output>,
    },
    #[serde(other)]
    Metadata,
}

#[derive(Deserialize)]
struct Call {
    name: String,
    call_id: String,
    args: String,
}

#[derive(Deserialize)]
struct Output {
    tool_call_id: String,
    text: String,
}

impl Event {
    fn display(self) -> (Role, Vec<Block>) {
        match self {
            Self::Started { prompt } => (Role::User, vec![Block::text(prompt)]),
            Self::AssistantMessageCommitted { text } => (Role::Assistant, vec![Block::text(text)]),
            Self::ReasoningSummaryCommitted { text } => {
                (Role::Assistant, vec![Block::reasoning(text)])
            }
            Self::AssistantToolCallsCommitted { tool_calls } => (
                Role::Assistant,
                tool_calls
                    .into_iter()
                    .map(|call| {
                        Block::tool(format!("{} ({}) {}", call.name, call.call_id, call.args))
                    })
                    .collect(),
            ),
            Self::ToolResultBatchCommitted { results } => (
                Role::Tool,
                results
                    .into_iter()
                    .map(|result| {
                        Block::tool_result(format!("{} {}", result.tool_call_id, result.text))
                    })
                    .collect(),
            ),
            Self::Metadata => (Role::NoTurn, Vec::new()),
        }
    }
}

pub(super) fn project(admitted: &Admitted<'_>, locator: Option<&str>, projection: &mut Projection) {
    let mut collector = TurnCollector::new(admitted.overflow);
    let mut session = locator
        .and_then(brokkr_core::seat::muse_session_id)
        .map(str::to_owned);
    for line in admitted.text.split_inclusive('\n') {
        if admitted.overflow && !line.ends_with('\n') {
            break;
        }
        let Ok(row) = serde_json::from_str::<Row>(line) else {
            projection.skipped_lines += 1;
            continue;
        };
        let Row::Envelope(row) = row else { continue };
        if row.schema_version != 1 || session.get_or_insert(row.stream.id.clone()) != &row.stream.id
        {
            projection.unavailable = Some(Unavailable::UnsupportedFormat);
            return;
        }
        if let Payload::Session {
            payload: Session::Run { event },
        } = row.payload
        {
            let (role, blocks) = event.display();
            collector.admit(role, String::new(), blocks);
        }
    }
    collector.finish(projection);
}

#[cfg(test)]
mod tests;
