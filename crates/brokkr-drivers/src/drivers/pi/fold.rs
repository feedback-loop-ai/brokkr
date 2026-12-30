//! Typed projections of pi's JSONL turn. Only completed assistant messages
//! contribute identity, answer text and usage. Delta and summary rows repeat
//! these data, so they are read through without contributing them.

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::adapters::escapes::plain_evidence;
use crate::adapters::probe::admitted_tool_name;
use crate::adapters::refusal::bounded_wire_line;
use crate::adapters::stderr::StderrEnd;
use crate::adapters::step::{Emitted, Step};
use crate::adapters::stream_turn::{Line, Observed, Turn, STOPPED_AT_REFUSAL};
use crate::adapters::{insert_positive, insert_subset_positive, Invocation, LaunchTerminal};
use crate::drivers::secret_mask::AttemptSecrets;
use crate::drivers::DriverError;
use crate::secret::{self, BoundSecret};
use crate::{PreSessionRefusal, RefusalClass, REFUSAL_WORDS_LIMIT};

use super::auth::SIGN_IN;
use super::session::{Header, IdentityMismatch, Start};
use super::{split_route, PI_ULTRA_ROUTE};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Event {
    Session(Header),
    MessageEnd {
        message: Message,
    },
    #[serde(rename_all = "camelCase")]
    ToolExecutionStart {
        #[serde(rename = "toolCallId")]
        _tool_call_id: String,
        #[serde(deserialize_with = "wire_tool_name")]
        tool_name: String,
        args: ToolArgs,
    },
    #[serde(rename_all = "camelCase")]
    ToolExecutionEnd {
        #[serde(rename = "toolCallId")]
        _tool_call_id: String,
        #[serde(deserialize_with = "wire_tool_name")]
        tool_name: String,
        #[serde(rename = "isError")]
        _is_error: bool,
    },
    AgentSettled {
        aborted: bool,
    },
    #[serde(other)]
    Informational,
}

/// A wire tool name must be one the seat-record checkpoint `tool` field
/// accepts: a non-empty ASCII identifier at most 80 bytes, beginning with
/// an alphanumeric. Anything else fails the stream decode.
fn wire_tool_name<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let name = String::deserialize(deserializer)?;
    if admitted_tool_name(&name) {
        Ok(name)
    } else {
        Err(serde::de::Error::custom("invalid pi tool name"))
    }
}

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "camelCase")]
enum Message {
    Assistant(Box<Assistant>),
    System {
        #[serde(flatten)]
        declaration: ToolDeclaration,
    },
    User,
    ToolResult,
}

/// Preserve level 1's informational system messages. Only boxed turns
/// interpret a declaration and refuse it if it cannot be decoded.
#[derive(Deserialize)]
#[serde(untagged)]
enum ToolDeclaration {
    Tools {
        #[serde(rename = "toolsAdded", default)]
        tools_added: Vec<DeclaredTool>,
        #[serde(rename = "toolsRemoved", default)]
        tools_removed: Vec<DeclaredTool>,
    },
    Malformed(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct DeclaredTool {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assistant {
    provider: String,
    model: String,
    response_model: Option<String>,
    thinking_level: String,
    stop_reason: StopReason,
    error_message: Option<String>,
    usage: Usage,
    content: Vec<Block>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum StopReason {
    Stop,
    ToolUse,
    Error,
    Aborted,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Block {
    Text {
        text: String,
    },
    Thinking,
    ToolCall {
        name: String,
    },
    #[serde(other)]
    Informational,
}

#[derive(Deserialize)]
struct ToolArgs {
    path: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    #[serde(default)]
    reasoning: u64,
}

impl Usage {
    fn add(&mut self, other: Self) {
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.reasoning = self.reasoning.saturating_add(other.reasoning);
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(super) enum Refusal {
    #[error("api_error: pi refused the turn: {0}")]
    Provider(String),
    #[error("rate_limit: {0}")]
    RateLimit(String),
    #[error("quota_exhausted: pi's Google AI Ultra plan allowance was reached: {0}")]
    Quota(String),
    #[error("aborted: pi aborted the turn")]
    Aborted,
    #[error("model_substituted: the seat pinned '{pin}' and pi served '{served}'")]
    Model { pin: String, served: String },
    #[error("effort_substituted: the seat requested '{asked}' and pi served '{served}'")]
    Effort { asked: String, served: String },
    #[error("effort_refused: pi reported Invalid thinking level")]
    InvalidThinking,
    #[error("not_logged_in: pi found no API key; set {0}")]
    SignedOut(&'static str),
    #[error("not_logged_in: pi found no API key for {0}")]
    SignedOutProvider(String),
    #[error("not_logged_in: pi found no {PI_ULTRA_ROUTE} credential; run `{SIGN_IN}`")]
    UltraSignedOut,
    #[error("launch_refused: pi reported Unknown option")]
    UnknownOption,
    #[error("launch_refused: pi exited {0}")]
    Exit(i32),
    #[error("resume_refused: pi reported that it would create a new session")]
    Create,
    #[error("resume_refused: pi did not find the offered session")]
    UnknownSession,
    #[error(transparent)]
    Identity(#[from] IdentityMismatch),
    #[error("stream_unmeasured: pi's stdout did not carry a complete JSONL turn")]
    Stream,
    #[error("stream_unconfirmed: pi's stderr did not reach EOF")]
    Stderr,
    #[error("answer_missing: pi completed no assistant answer")]
    NoAnswer,
    #[error("hands_unconfirmed: pi declared tools [{declared}], expected [{expected}]")]
    HandsUnconfirmed { declared: String, expected: String },
    #[error("hands_unconfirmed: pi {action} tool '{tool}', expected [{expected}]")]
    UnexpectedTool {
        tool: String,
        expected: String,
        action: &'static str,
    },
}

impl Refusal {
    fn masked(self, bindings: &[BoundSecret]) -> PreSessionRefusal {
        let words = plain_evidence(self.to_string().as_bytes(), bindings);
        let words = secret::mask_projected(&words, bindings);
        let words = bounded_wire_line(&words, REFUSAL_WORDS_LIMIT);
        let (class, status) = if matches!(self, Self::Quota(_) | Self::RateLimit(_)) {
            (RefusalClass::RateLimit, Some(429))
        } else {
            (RefusalClass::Other, None)
        };
        PreSessionRefusal::from_parts(class, words, status, None)
    }
}

/// Pi 1.9 appends a hint for final Ultra 429s (decision 0166).
const ULTRA_ALLOWANCE_HINT_END: &str = " Learn more: https://ai.dev/connect";
const ULTRA_NOT_ON_PLAN_HINT_END: &str =
    " is not available on the Google AI Ultra plan. Choose another model.";

fn provider_error(pin: &str, words: String) -> Refusal {
    let (route, model) = split_route(pin);
    if route != Some(PI_ULTRA_ROUTE)
        || words
            .split(|ch: char| ch.is_whitespace() || ch == ':')
            .next()
            != Some("429")
    {
        return Refusal::Provider(words);
    }
    if words.ends_with(&format!(" {model}{ULTRA_NOT_ON_PLAN_HINT_END}")) {
        return Refusal::Provider(words);
    }
    if words.ends_with(ULTRA_ALLOWANCE_HINT_END) {
        return Refusal::Quota(words);
    }
    Refusal::RateLimit(words)
}

/// Provider API-key environment variables from pi 1.9's `--help` record
/// (`docs/evidence/adapters/pi-cli-1-9/help.ndjson` lines 138, 140-142,
/// 147-166, 169-176 and 180).
const PROVIDER_API_KEY_VARS: &[(&str, &str)] = &[
    ("ai-gateway", "AI_GATEWAY_API_KEY"),
    ("amazon-bedrock", "AWS_BEARER_TOKEN_BEDROCK"),
    ("ant-ling", "ANT_LING_API_KEY"),
    ("anthropic", "ANTHROPIC_API_KEY"),
    ("azure-openai", "AZURE_OPENAI_API_KEY"),
    ("azure-openai-responses", "AZURE_OPENAI_API_KEY"),
    ("baseten", "BASETEN_API_KEY"),
    ("cerebras", "CEREBRAS_API_KEY"),
    ("cloudflare", "CLOUDFLARE_API_KEY"),
    ("cloudflare-ai-gateway", "CLOUDFLARE_API_KEY"),
    ("cloudflare-workers-ai", "CLOUDFLARE_API_KEY"),
    ("deepseek", "DEEPSEEK_API_KEY"),
    ("fireworks", "FIREWORKS_API_KEY"),
    ("google", "GEMINI_API_KEY"),
    ("groq", "GROQ_API_KEY"),
    ("kimi-coding", "KIMI_API_KEY"),
    ("kimi-for-coding", "KIMI_API_KEY"),
    ("meta", "META_API_KEY"),
    ("minimax", "MINIMAX_API_KEY"),
    ("mistral", "MISTRAL_API_KEY"),
    ("moonshot", "MOONSHOT_API_KEY"),
    ("nvidia", "NVIDIA_API_KEY"),
    ("openai", "OPENAI_API_KEY"),
    ("opencode", "OPENCODE_API_KEY"),
    ("opencode-go", "OPENCODE_API_KEY"),
    ("openrouter", "OPENROUTER_API_KEY"),
    ("qwen-token-plan", "QWEN_TOKEN_PLAN_TEAM_API_KEY"),
    ("qwen-token-plan-cn", "QWEN_TOKEN_PLAN_TEAM_CN_API_KEY"),
    (
        "qwen-token-plan-individual",
        "QWEN_TOKEN_PLAN_INDIVIDUAL_API_KEY",
    ),
    (
        "qwen-token-plan-individual-cn",
        "QWEN_TOKEN_PLAN_INDIVIDUAL_CN_API_KEY",
    ),
    ("together", "TOGETHER_API_KEY"),
    ("vercel-ai-gateway", "AI_GATEWAY_API_KEY"),
    ("xai", "XAI_API_KEY"),
    ("xiaomi", "XIAOMI_API_KEY"),
    ("xiaomi-token-plan-ams", "XIAOMI_TOKEN_PLAN_AMS_API_KEY"),
    ("xiaomi-token-plan-cn", "XIAOMI_TOKEN_PLAN_CN_API_KEY"),
    ("xiaomi-token-plan-sgp", "XIAOMI_TOKEN_PLAN_SGP_API_KEY"),
    ("zai", "ZAI_API_KEY"),
    ("zai-coding-cn", "ZAI_CODING_CN_API_KEY"),
];

fn provider_api_key_var(provider: &str) -> Option<&'static str> {
    PROVIDER_API_KEY_VARS
        .iter()
        .find_map(|&(route, var)| (route == provider).then_some(var))
}

fn signed_out_refusal(pin: &str) -> Refusal {
    let provider = split_route(pin).0.unwrap_or(pin);
    if provider == PI_ULTRA_ROUTE {
        return Refusal::UltraSignedOut;
    }
    match provider_api_key_var(provider) {
        Some(var) => Refusal::SignedOut(var),
        None => Refusal::SignedOutProvider(provider.to_owned()),
    }
}

#[derive(PartialEq, Eq)]
enum Position {
    Opening,
    Active,
    Settled,
}

struct BoxedTools<'a> {
    expected: &'a [&'a str],
    confirmed: bool,
}

impl BoxedTools<'_> {
    fn verify(&mut self, event: &Event, rejoining: bool) -> Result<(), Refusal> {
        match event {
            Event::MessageEnd {
                message: Message::System { declaration },
            } => {
                self.verify_declaration(declaration)?;
                self.confirmed = true;
                Ok(())
            }
            Event::MessageEnd {
                message: Message::Assistant(assistant),
            } => self.verify_assistant(assistant, rejoining),
            Event::ToolExecutionStart { tool_name, .. } => {
                self.verify_tool_start(tool_name, rejoining)
            }
            Event::ToolExecutionEnd { .. } | Event::AgentSettled { aborted: false }
                if !self.confirmed =>
            {
                Err(self.refused(""))
            }
            Event::ToolExecutionEnd { tool_name, .. }
                if !self.expected.contains(&tool_name.as_str()) =>
            {
                Err(self.unexpected_tool(tool_name, "completed"))
            }
            _ => Ok(()),
        }
    }

    fn verify_assistant(&self, assistant: &Assistant, rejoining: bool) -> Result<(), Refusal> {
        self.verify_calls(assistant)?;
        // Pi 1.10 omits an unchanged declaration on rejoin. Allow the
        // request through, but require the workspace execution before
        // accepting a final answer or a completion checkpoint.
        let needs_confirmation = match assistant.stop_reason {
            StopReason::Stop => true,
            StopReason::ToolUse => !rejoining,
            StopReason::Error | StopReason::Aborted => false,
        };
        if !self.confirmed && needs_confirmation {
            return Err(self.refused(""));
        }
        Ok(())
    }

    fn verify_tool_start(&mut self, tool_name: &str, rejoining: bool) -> Result<(), Refusal> {
        if !self.confirmed && !rejoining {
            return Err(self.refused(""));
        }
        if !self.expected.contains(&tool_name) {
            return Err(self.unexpected_tool(tool_name, "started"));
        }
        self.confirmed = true;
        Ok(())
    }

    fn verify_declaration(&self, declaration: &ToolDeclaration) -> Result<(), Refusal> {
        let ToolDeclaration::Tools {
            tools_added,
            tools_removed,
        } = declaration
        else {
            return Err(Refusal::Stream);
        };
        if !tools_removed.is_empty() {
            return Err(self.refused(""));
        }
        let names = tools_added.iter().map(|tool| tool.name.as_str());
        if !names.clone().eq(self.expected.iter().copied()) {
            return Err(self.refused(&names.collect::<Vec<_>>().join(", ")));
        }
        Ok(())
    }

    fn verify_calls(&self, assistant: &Assistant) -> Result<(), Refusal> {
        for block in &assistant.content {
            if let Block::ToolCall { name } = block {
                if !self.expected.contains(&name.as_str()) {
                    return Err(self.unexpected_tool(name, "requested"));
                }
            }
        }
        Ok(())
    }

    fn unexpected_tool(&self, tool: &str, action: &'static str) -> Refusal {
        Refusal::UnexpectedTool {
            tool: tool.to_owned(),
            expected: self.expected.join(", "),
            action,
        }
    }

    fn refused(&self, declared: &str) -> Refusal {
        Refusal::HandsUnconfirmed {
            declared: declared.into(),
            expected: self.expected.join(", "),
        }
    }
}

#[derive(Default)]
pub(super) struct Shape<'a> {
    pub(super) start: Option<&'a Start>,
    tools: Option<BoxedTools<'a>>,
}

impl<'a> Shape<'a> {
    pub(super) fn boxed(expected: &'a [&'a str]) -> Self {
        Self {
            start: None,
            tools: Some(BoxedTools {
                expected,
                confirmed: false,
            }),
        }
    }
}

pub(super) struct Fold<'a> {
    pin: &'a str,
    effort: &'a str,
    shape: Shape<'a>,
    secrets: &'a AttemptSecrets,
    pub(super) header: Option<Header>,
    position: Position,
    usage: Usage,
    messages: u64,
    answer: String,
    final_message: bool,
    worked: bool,
    refusal: Option<Refusal>,
}

impl<'a> Fold<'a> {
    pub(super) fn new(
        pin: &'a str,
        effort: &'a str,
        shape: Shape<'a>,
        secrets: &'a AttemptSecrets,
    ) -> Self {
        Self {
            pin,
            effort,
            shape,
            secrets,
            header: None,
            position: Position::Opening,
            usage: Usage::default(),
            messages: 0,
            answer: String::new(),
            final_message: false,
            worked: false,
            refusal: None,
        }
    }

    pub(super) fn observed(&self) -> bool {
        self.messages > 0
    }

    #[cfg(test)]
    pub(super) fn pending_refusal(&self) -> Option<&Refusal> {
        self.refusal.as_ref()
    }

    pub(super) fn read(
        &mut self,
        bytes: &[u8],
        emit: &mut dyn FnMut(Option<&Header>, &Emitted),
    ) -> Line {
        let folded = serde_json::from_slice(bytes)
            .map_err(|_| Refusal::Stream)
            .and_then(|event| {
                let rejoining = self.rejoining();
                if let Some(boxed) = &mut self.shape.tools {
                    boxed.verify(&event, rejoining)?;
                }
                self.event(event, emit)
            });
        match folded {
            Ok(()) => Line::Read,
            Err(refusal) => {
                self.refusal = Some(refusal);
                Line::Unsettled
            }
        }
    }

    fn event(
        &mut self,
        event: Event,
        emit: &mut dyn FnMut(Option<&Header>, &Emitted),
    ) -> Result<(), Refusal> {
        match (&self.position, event) {
            (Position::Opening, Event::Session(header)) => {
                if let Some(start) = self.shape.start {
                    start.check(&header)?;
                }
                self.header = Some(header);
                self.position = Position::Active;
            }
            (Position::Opening | Position::Settled, _) | (_, Event::Session(_)) => {
                return Err(Refusal::Stream);
            }
            (_, Event::MessageEnd { message }) => {
                if let Message::Assistant(assistant) = message {
                    self.assistant(*assistant)?;
                }
            }
            (
                _,
                Event::ToolExecutionStart {
                    tool_name, args, ..
                },
            ) => {
                let mut row = json!({"tool": tool_name});
                if let Some(path) = args.path {
                    row["target"] = Value::String(path);
                }
                self.tool(Step::ItemStarted, row, emit);
            }
            (_, Event::ToolExecutionEnd { tool_name, .. }) => {
                self.tool(Step::ItemCompleted, json!({"tool": tool_name}), emit);
            }
            (_, Event::AgentSettled { aborted: true }) => return Err(Refusal::Aborted),
            (_, Event::AgentSettled { aborted: false }) => self.position = Position::Settled,
            (_, Event::Informational) => {}
        }
        Ok(())
    }

    fn assistant(&mut self, message: Assistant) -> Result<(), Refusal> {
        match message.stop_reason {
            StopReason::Error => {
                let words = message.error_message.unwrap_or("provider error".into());
                return Err(provider_error(self.pin, words));
            }
            StopReason::Aborted => {
                return Err(Refusal::Provider(
                    message
                        .error_message
                        .unwrap_or("assistant message aborted".into()),
                ));
            }
            StopReason::Stop | StopReason::ToolUse => {}
        }
        let served = format!("{}/{}", message.provider, message.model);
        if served != self.pin {
            return Err(Refusal::Model {
                pin: self.pin.into(),
                served,
            });
        }
        if let Some(response) = message
            .response_model
            .filter(|response| response != &message.model)
        {
            return Err(Refusal::Model {
                pin: self.pin.into(),
                served: format!("{}/{response}", message.provider),
            });
        }
        if message.thinking_level != self.effort {
            return Err(Refusal::Effort {
                asked: self.effort.into(),
                served: message.thinking_level,
            });
        }
        self.final_message = matches!(message.stop_reason, StopReason::Stop);
        self.answer = message
            .content
            .into_iter()
            .filter_map(|block| match block {
                Block::Text { text } => Some(text),
                Block::Thinking | Block::ToolCall { .. } | Block::Informational => None,
            })
            .collect();
        self.usage.add(message.usage);
        self.messages = self.messages.saturating_add(1);
        Ok(())
    }

    fn tool(
        &mut self,
        step: Step,
        mut row: Value,
        emit: &mut dyn FnMut(Option<&Header>, &Emitted),
    ) {
        self.worked = true;
        // Work before any measured assistant message belongs to the first
        // turn: v9's tool->turn dependency requires a positive turn, and
        // tool checkpoints carry only seat-record checkpoint fields
        // (decision 0175).
        row["turn"] = json!(self.messages.max(1));
        row["model"] = json!(self.pin);
        row["effort"] = json!(self.effort);
        emit(
            self.header.as_ref().filter(|_| self.observed()),
            &Emitted::new(step, row),
        );
    }

    fn stderr_refusal(&self, turn: &Turn) -> Option<Refusal> {
        let observed = Observed::of(turn.captured.bytes());
        if observed.said("Invalid thinking level") {
            return Some(Refusal::InvalidThinking);
        }
        if observed.said("No API key found for") {
            return Some(signed_out_refusal(self.pin));
        }
        if self.rejoining() {
            if observed.said("No project session found with id") {
                return Some(Refusal::Create);
            }
            if observed.said("No session found matching") {
                return Some(Refusal::UnknownSession);
            }
        }
        if observed.said("Unknown option") {
            return Some(Refusal::UnknownOption);
        }
        None
    }

    fn rejoining(&self) -> bool {
        self.shape.start.and_then(Start::rejoining).is_some()
    }

    fn end_refusal(&self, turn: &Turn) -> Option<Refusal> {
        if let Some(refusal) = self.stderr_refusal(turn) {
            return Some(refusal);
        }
        if !turn.clean {
            return Some(Refusal::Exit(turn.exit_code));
        }
        if turn.unread || self.position != Position::Settled {
            return Some(Refusal::Stream);
        }
        if !matches!(turn.captured.end(), StderrEnd::Eof) {
            return Some(Refusal::Stderr);
        }
        if !self.final_message || self.answer.trim().is_empty() {
            return Some(Refusal::NoAnswer);
        }
        None
    }

    fn meta(&self) -> Map<String, Value> {
        let mut meta = Map::from_iter([
            (
                "transcript".into(),
                crate::transcript::Transcript::none().value(),
            ),
            ("model".into(), json!(self.pin)),
            ("effort".into(), json!(self.effort)),
        ]);
        // The journal's input_tokens is inclusive of cache_read_tokens,
        // matching claude, grok and opencode.
        let input = self.usage.input.saturating_add(self.usage.cache_read);
        let output = self.usage.output;
        for (key, count) in [
            ("num_turns", self.messages),
            ("input_tokens", input),
            ("output_tokens", output),
            ("cache_read_tokens", self.usage.cache_read),
            ("cache_write_tokens", self.usage.cache_write),
        ] {
            insert_positive(&mut meta, key, count);
        }
        insert_subset_positive(
            &mut meta,
            "reasoning_output_tokens",
            self.usage.reasoning,
            output,
        );
        meta
    }

    fn retracts_root(&self, end: Option<&Refusal>) -> bool {
        // An interrupted process can leave a resumable partial turn. A
        // specific refusal, including one reported at EOF, invalidates a rejoin.
        self.refusal.is_some()
            || (self.rejoining() && end.is_some_and(|end| !matches!(end, Refusal::Exit(_))))
    }

    pub(super) fn finish(
        self,
        turn: Turn,
        retract: impl FnOnce(),
    ) -> Result<Invocation, DriverError> {
        let rejoining = self.rejoining();
        let meta = self.meta();
        let end = self.end_refusal(&turn);
        if self.retracts_root(end.as_ref()) {
            retract();
        }
        let refusal = match end {
            Some(Refusal::Create) => end,
            _ => self.refusal.or(end),
        };
        let definitive = matches!(refusal, Some(Refusal::Identity(_)));
        let refusal = refusal.map(|refusal| refusal.masked(&self.secrets.current()));
        if let Some(late) = refusal
            .as_ref()
            .filter(|_| definitive || self.worked || rejoining)
        {
            // The shared pre-session refusal path cannot classify a seat
            // that already emitted work. Reject any result file it wrote.
            return Err(DriverError::PiTurn(late.clone()));
        }
        let (exit_code, session_meta, answer) = if refusal.is_some() {
            (STOPPED_AT_REFUSAL, Map::new(), None)
        } else {
            (
                turn.exit_code,
                meta,
                Some(json!({
                    "text": secret::mask_projected(&self.answer, &self.secrets.current())
                })),
            )
        };
        Ok(Invocation {
            exit_code,
            session_meta,
            notes: String::new(),
            failure_diagnostic: String::new(),
            stderr: turn
                .captured
                .evidence(|raw| plain_evidence(raw, &self.secrets.current())),
            state: None,
            refusal,
            refusal_after_start: None,
            answer,
            launch: LaunchTerminal::Cold,
            result_exists: None,
        })
    }
}
