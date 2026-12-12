//! Run inspection counts from host-authored egress checkpoints.

use brokkr_core::egress::{EgressCounts, EgressEvidence};
use brokkr_core::{EventEnvelope, EventType};
use serde::Serialize;

/// Run-wide totals, including decisions beyond the journal cap.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct EgressSummary {
    pub counts: EgressCounts,
    pub dropped: EgressCounts,
    pub text: String,
}

pub(super) fn summarize(events: &[EventEnvelope]) -> Option<EgressSummary> {
    let mut evidence = events.iter().filter_map(read).peekable();
    evidence.peek()?;
    let (mut counts, mut dropped) = (EgressCounts::default(), EgressCounts::default());
    for record in evidence {
        dropped.add(record.dropped);
        for decision in record.decisions {
            counts.record(&decision.decision);
        }
    }
    counts.add(dropped);
    let text = format!(
        "{} allowed, {} denied, {} failed after egress, {} beyond the journal cap",
        counts.allowed,
        counts.denied,
        counts.upstream_failed_after_egress,
        dropped.total()
    );
    Some(EgressSummary {
        counts,
        dropped,
        text,
    })
}

fn read(event: &EventEnvelope) -> Option<EgressEvidence> {
    if event.event_type != EventType::EffectCheckpointed {
        return None;
    }
    serde_json::from_value(event.payload.get("egress")?.clone()).ok()
}
