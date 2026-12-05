//! Run-level notices derived from `run/started`'s manifest and `effect/started`
//! fallback provenance.

use brokkr_core::{EventEnvelope, EventType};
use serde_json::Value;

use crate::{field, provenance_of, RunNotice};

/// Run-level notices, from two journaled sources and no third: the
/// compile-time record already carried inside `run/started`'s manifest,
/// and the fallbacks that actually happened. Deduplicated by text, in
/// first-seen order.
pub(crate) fn run_notices(events: &[EventEnvelope]) -> Vec<RunNotice> {
    let mut out: Vec<RunNotice> = Vec::new();
    let mut push = |kind: &str, text: String| {
        let notice = RunNotice {
            kind: kind.to_string(),
            text,
        };
        if !out.contains(&notice) {
            out.push(notice);
        }
    };
    let agents = events
        .iter()
        .find(|event| event.event_type == EventType::RunStarted)
        .and_then(|event| event.payload.pointer("/manifest/agents"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (site, record) in &agents {
        let notices = record
            .get("notices")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for notice in notices {
            let message = field(&notice, "message").unwrap_or("capability gap");
            push("capability-gap", format!("{site}: {message}"));
        }
    }
    for event in events {
        if event.event_type != EventType::EffectStarted {
            continue;
        }
        let entries = event
            .payload
            .get("provenance")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for entry in entries {
            let derived = provenance_of(&entry);
            if derived.fallback {
                let site = field(&entry, "member").unwrap_or("seat").to_string();
                push("fallback", format!("{site}: {}", derived.line));
            }
        }
    }
    out
}
