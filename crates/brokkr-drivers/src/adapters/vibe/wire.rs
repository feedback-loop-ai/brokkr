//! Typed edges for Mistral Vibe's streaming NDJSON and export.json.

use serde::de::IgnoredAny;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum RowKind {
    Message,
    Reasoning,
    Effect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    User,
    Assistant,
}

/// A row's `content`, accepting both a plain string and Mistral Vibe 3.2.7's
/// array of text blocks (`[{"type": "text", "text": "..."}]`).
#[derive(Default)]
pub(super) enum ContentField {
    #[default]
    Missing,
    Text(String),
    Other,
}

#[derive(Deserialize)]
struct TextPart {
    text: String,
}

impl<'de> Deserialize<'de> for ContentField {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Present {
            Text(String),
            Parts(Vec<TextPart>),
            Other(IgnoredAny),
        }
        Present::deserialize(deserializer).map(|present| match present {
            Present::Text(text) => Self::Text(text),
            Present::Parts(parts) => {
                let mut joined = String::new();
                for part in parts {
                    joined.push_str(&part.text);
                }
                Self::Text(joined)
            }
            Present::Other(_) => Self::Other,
        })
    }
}

/// A row's `role`: absent or `null` on `reasoning`/`effect` rows, or
/// `"user"`/`"assistant"` on `message` rows.
#[derive(Default)]
pub(super) struct RowRole(pub(super) Option<Role>);

impl<'de> Deserialize<'de> for RowRole {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct RoleVisitor;
        impl<'de> serde::de::Visitor<'de> for RoleVisitor {
            type Value = RowRole;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a role string or null")
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<RowRole, E> {
                Ok(RowRole(None))
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<RowRole, E> {
                match value {
                    "user" => Ok(RowRole(Some(Role::User))),
                    "assistant" => Ok(RowRole(Some(Role::Assistant))),
                    other => Err(E::unknown_variant(other, &["user", "assistant"])),
                }
            }
        }
        deserializer.deserialize_any(RoleVisitor)
    }
}

#[derive(Deserialize)]
pub(super) struct StreamRow {
    #[serde(rename = "type")]
    pub(super) kind: RowKind,
    #[serde(default)]
    pub(super) role: RowRole,
    #[serde(rename = "sessionId")]
    pub(super) session_id: String,
    #[serde(rename = "turnId")]
    pub(super) turn_id: String,
    #[serde(default)]
    pub(super) content: ContentField,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Outcome {
    Finished,
    UsageError,
    ConfigError,
    InfrastructureFailure,
    TurnLimit,
    TokenLimit,
    PriceLimit,
    Deadline,
    Terminated,
    Length,
    Refusal,
    Aborted,
}

impl Outcome {
    pub(super) fn token(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::UsageError => "usage_error",
            Self::ConfigError => "config_error",
            Self::InfrastructureFailure => "infrastructure_failure",
            Self::TurnLimit => "turn_limit",
            Self::TokenLimit => "token_limit",
            Self::PriceLimit => "price_limit",
            Self::Deadline => "deadline",
            Self::Terminated => "terminated",
            Self::Length => "length",
            Self::Refusal => "refusal",
            Self::Aborted => "aborted",
        }
    }

    pub(super) fn expected_exit(self) -> i32 {
        match self {
            Self::Finished => 0,
            Self::UsageError | Self::ConfigError => 1,
            Self::InfrastructureFailure => 2,
            Self::TurnLimit
            | Self::TokenLimit
            | Self::PriceLimit
            | Self::Deadline
            | Self::Terminated
            | Self::Length
            | Self::Refusal => 3,
            Self::Aborted => 4,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ErrorDetail {
    pub(super) message: String,
    #[serde(default)]
    pub(super) code: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Config {
    pub(super) active_model: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Usage {
    pub(super) input_tokens: u64,
    pub(super) output_tokens: u64,
    pub(super) cached_input_tokens: u64,
    pub(super) total_tokens: u64,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Warning {
    Text(String),
    Record {
        message: String,
        source: Option<String>,
    },
}

impl Warning {
    pub(super) fn message(&self) -> &str {
        match self {
            Self::Text(text) | Self::Record { message: text, .. } => text,
        }
    }

    pub(super) fn unavailable(&self) -> bool {
        matches!(self, Self::Record { source: Some(source), .. } if source == "integrations_unavailable")
            || self
                .message()
                .contains("MCP server 'brokkr' failed to connect")
    }
}

fn deserialize_or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Deserialize)]
pub(super) struct Export {
    pub(super) schema_version: u32,
    pub(super) vibe_version: String,
    pub(super) session_id: String,
    pub(super) outcome: Outcome,
    #[serde(default, deserialize_with = "deserialize_or_default")]
    pub(super) steps: u64,
    pub(super) stop_reason: Option<String>,
    pub(super) error: Option<ErrorDetail>,
    #[serde(default, deserialize_with = "deserialize_or_default")]
    pub(super) warnings: Vec<Warning>,
    pub(super) config: Config,
    #[serde(default, deserialize_with = "deserialize_or_default")]
    pub(super) usage: Usage,
    #[serde(default, deserialize_with = "deserialize_or_default")]
    pub(super) cost_usd: f64,
}

pub(super) fn parse_stream_row(bytes: &[u8]) -> Result<StreamRow, serde_json::Error> {
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "vibe stream row must be a JSON object",
        ));
    }
    serde_json::from_slice(bytes)
}

pub(super) fn parse_export(bytes: &[u8]) -> Result<Export, serde_json::Error> {
    serde_json::from_slice(bytes)
}
