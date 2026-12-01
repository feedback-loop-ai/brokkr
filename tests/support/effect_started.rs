//! The one place a storage test spells a member's `effect/started` after a
//! run's first event. brokkr-store's tests and brokkr-store-pg's both seal
//! it. Each test binary includes this file once through `#[path]`, from a
//! module that imports its crate's `NewEvent`; it is test code by its path,
//! so it stays outside the coverage denominator.

use brokkr_core::envelope::{EventEnvelope, EventType};
use serde_json::json;

use super::NewEvent;

/// Event 2 of `run_id`, caused by and chained to `first`: member `m1`'s
/// effect `eff-1` starting, under the id `event_id`.
pub(crate) fn effect_started_after(
    first: &EventEnvelope,
    run_id: &str,
    event_id: String,
) -> EventEnvelope {
    NewEvent {
        event_type: EventType::EffectStarted,
        payload: json!({ "effect_id": "eff-1", "attempt_id": "att-1", "member": "m1" }),
        causation_id: Some(&first.event_id),
        attempt_id: Some("att-1"),
        ts: "2026-11-28T10:01:00Z",
    }
    .seal(run_id, 2, event_id, &first.event_hash)
}
