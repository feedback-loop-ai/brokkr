//! Cohesive wire-row admission helpers for Qoder's live JSONL stream:
//! duplicate-key rejection on identity fields, typed late-refusal kinds, and
//! real-work detection for assistant rows.

use serde_json::{Map, Value};

/// Typed classification of a late refusal observed on a Qoder turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LateKind {
    InitSessionMismatch,
    ResultSessionMismatch,
    ModelMismatch,
    Exit42,
    Other,
}

/// Top-level JSON object that rejects duplicate identity keys (`session_id`,
/// `model`) so a later key can never overwrite an earlier foreign value.
pub(super) struct UniqueKeysObject(pub(super) Map<String, Value>);

struct ObjectVisitor;

impl<'de> serde::de::Visitor<'de> for ObjectVisitor {
    type Value = UniqueKeysObject;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON object without duplicate session_id or model keys")
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::MapAccess<'de>,
    {
        let mut object = Map::new();
        while let Some((key, value)) = map.next_entry::<String, Value>()? {
            if matches!(key.as_str(), "session_id" | "model") && object.contains_key(&key) {
                return Err(serde::de::Error::custom("duplicate identity key"));
            }
            object.insert(key, value);
        }
        Ok(UniqueKeysObject(object))
    }
}

impl<'de> serde::Deserialize<'de> for UniqueKeysObject {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_map(ObjectVisitor)
    }
}

/// Whether an assistant row carries real trimmed text, thinking, or a
/// complete `tool_use` block (trimmed non-empty `name`, non-empty `id`,
/// non-empty object `input`).
pub(super) fn has_assistant_work(raw: &Map<String, Value>) -> bool {
    let Some(content) = raw.get("message").and_then(|msg| msg.get("content")) else {
        return false;
    };
    match content {
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(items) => items.iter().any(has_content_block_work),
        _ => false,
    }
}

fn has_content_block_work(block: &Value) -> bool {
    let Some(obj) = block.as_object() else {
        return false;
    };
    let nonempty = |key: &str| {
        obj.get(key)
            .and_then(Value::as_str)
            .is_some_and(|text| !text.trim().is_empty())
    };
    match obj.get("type").and_then(Value::as_str) {
        Some("tool_use") => {
            let valid_name = obj
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| !name.trim().is_empty() && name == name.trim());
            valid_name
                && nonempty("id")
                && obj
                    .get("input")
                    .and_then(Value::as_object)
                    .is_some_and(|input| !input.is_empty())
        }
        Some("text") => nonempty("text"),
        Some("thinking") => nonempty("thinking"),
        _ => false,
    }
}
