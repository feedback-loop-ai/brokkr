//! Shared test payloads for the provider cool-down suites.

use serde_json::{json, Value};

/// A failed effect waiting on `openai/responses` until 2027-01-16.
pub fn rate_limited_wait_payload() -> Value {
    json!({
        "effect_id": "fx-1",
        "error": "rate limited",
        "waits": [{
            "provider": "openai",
            "route": "responses",
            "until": "2027-01-16T00:00:00Z",
            "words": "limited",
            "retry_after_seconds": 30,
            "seconds": 30,
            "rounds": 1
        }]
    })
}
