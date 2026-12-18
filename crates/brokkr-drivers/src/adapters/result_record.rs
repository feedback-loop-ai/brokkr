//! Driver-folded accounting overlay applied to a seat's JSON result object.
//!
//! Model harness adapters own [`RESULT_RECORD_FIELDS`] and strip any key absent
//! from the driver's folded `result_record` so seat-authored JSON cannot forge
//! omitted accounting fields; `Exec` scripts carry no harness stream fold, so
//! script-authored fields pass through to the store's `seat-record` validation
//! fence.

use brokkr_protocol::adapter_data::AdapterKind;
use serde_json::{Map, Value};

const RESULT_RECORD_FIELDS: [&str; 12] = [
    "num_turns",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "cache_write_5m_tokens",
    "cache_write_1h_tokens",
    "reasoning_output_tokens",
    "total_cost_usd",
    "model_usage",
    "session_id",
    "transcript",
];

pub(super) fn apply(
    kind: AdapterKind,
    result: &mut Map<String, Value>,
    result_record: &Map<String, Value>,
) {
    let strip_unreported = match kind {
        AdapterKind::Exec => false,
        AdapterKind::Claude
        | AdapterKind::Lanetally
        | AdapterKind::Codex
        | AdapterKind::Dsh
        | AdapterKind::Opencode
        | AdapterKind::Qoder
        | AdapterKind::Pi
        | AdapterKind::Grok
        | AdapterKind::Muse
        | AdapterKind::Agy => true,
    };
    for key in RESULT_RECORD_FIELDS {
        match result_record.get(key) {
            Some(value) => {
                result.insert(key.into(), value.clone());
            }
            None if strip_unreported => {
                result.remove(key);
            }
            None => {}
        }
    }
}
