//! Run inspection counts from host-authored egress checkpoints.

use brokkr_core::egress::{EgressCounts, EgressTally, EgressTotals};
use brokkr_core::fold::RunState;
use brokkr_core::EventEnvelope;
use serde::Serialize;

/// Run-wide totals, including decisions beyond the journal cap.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct EgressSummary {
    pub counts: EgressCounts,
    pub dropped: EgressCounts,
    pub text: String,
}

pub(super) fn summarize(
    events: &[EventEnvelope],
    state: Option<&RunState>,
) -> Option<EgressTotals> {
    let mut tally = EgressTally::default();
    for event in events {
        tally.observe(event);
    }
    tally.totals(state)
}

impl From<EgressTotals> for EgressSummary {
    fn from(EgressTotals { counts, dropped }: EgressTotals) -> Self {
        let text = format!(
            "{} allowed, {} denied, {} failed after egress, {} beyond the journal cap",
            counts.allowed,
            counts.denied,
            counts.upstream_failed_after_egress,
            dropped.total()
        );
        Self {
            counts,
            dropped,
            text,
        }
    }
}
