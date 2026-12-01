//! The one place a CLI test spells the failed effect that cools a provider
//! route down. Each test binary includes this file once through `#[path]`;
//! it is test code by its path, so it stays outside the coverage
//! denominator.

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::ports::NewEvent;
use serde_json::json;

/// Event `seq` of `run_id`, chained to `prev`: an effect that failed rate
/// limited, cooling `anthropic/sonnet` until 2026-11-28T13:00:00Z.
pub(crate) fn rate_limited_failure(
    run_id: &str,
    seq: u64,
    event_id: &str,
    prev: &str,
) -> EventEnvelope {
    NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "eff-1",
            "attempt_id": "att-1",
            "waits": [{
                "provider": "anthropic",
                "route": "sonnet",
                "until": "2026-11-28T13:00:00Z",
                "words": "rate limited",
                "retry_after_seconds": 60,
                "seconds": 60,
                "rounds": 1
            }]
        }),
        causation_id: None,
        attempt_id: Some("att-1"),
        ts: "2026-11-28T11:59:00Z",
    }
    .seal(run_id, seq, event_id.into(), prev)
}
