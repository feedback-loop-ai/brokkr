//! Driver-folded accounting overlay applied to a seat's JSON result object.
//!
//! Model harness adapters own [`RESULT_RECORD_FIELDS`] and strip any key absent
//! from the driver's folded `result_record` so seat-authored JSON cannot forge
//! omitted accounting fields; `Exec` scripts carry no harness stream fold, so
//! script-authored fields pass through to the store's `seat-record` validation
//! fence.

use brokkr_protocol::adapter_data::AdapterKind;
use serde_json::{Map, Value};

const RESULT_RECORD_FIELDS: [&str; 15] = [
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
    "total_credits",
    "billed_requests",
    "context_usage_ratio",
    "session_id",
    "transcript",
];

/// Insert a seat-record `positive_count` only when it is above zero, so a
/// counter the harness reports as zero stays absent instead of violating
/// the current seat-record contract's `minimum: 1`. Returns whether the
/// counter was inserted.
pub(crate) fn insert_positive(map: &mut Map<String, Value>, key: &str, count: u64) -> bool {
    if count > 0 {
        map.insert(key.into(), Value::from(count));
        true
    } else {
        false
    }
}

/// Whether a reported subset counter is admissible beside its total: the
/// counter must be positive, and no larger than the total where that total
/// was reported. An absent total leaves a positive subset admissible because
/// the store's v9 subset fence compares present pairs only. This is the one
/// home of the subset upper-bound rule, shared by the cold/resumed folds and
/// Claude's thinking check.
pub(crate) fn subset_admitted(count: u64, total: Option<u64>) -> bool {
    count > 0 && total.is_none_or(|total| count <= total)
}

/// Insert a reported subset counter only when its total is positive and at
/// least as large, so a contradictory pair (`reasoning_output_tokens >
/// output_tokens`) stays absent instead of the store's v9 subset fence
/// refusing an otherwise finished seat record. Returns whether the counter
/// was inserted.
pub(crate) fn insert_subset_positive(
    map: &mut Map<String, Value>,
    key: &str,
    count: u64,
    total: u64,
) -> bool {
    if subset_admitted(count, Some(total)) {
        map.insert(key.into(), Value::from(count));
        true
    } else {
        false
    }
}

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
        | AdapterKind::Vibe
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
