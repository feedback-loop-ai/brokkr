//! Additive attempt evidence for decision 0146.

use serde::{Deserialize, Serialize};

use crate::fold::{terminal_event, RunState};
use crate::{EventEnvelope, EventType};

use super::{EgressDecision, HttpMethod};

/// The winning rule and its longest matching configured prefix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressMatch {
    pub rule_index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_prefix: Option<String>,
}

/// A decision with coordinates the host could safely establish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressRecord {
    pub decision: EgressDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub denied_method: Option<HttpMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched: Option<EgressMatch>,
}

/// The number of decisions of each kind.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressCounts {
    pub allowed: u64,
    pub denied: u64,
    pub upstream_failed_after_egress: u64,
}

impl EgressCounts {
    /// Combine counts across attempts.
    pub fn add(&mut self, counts: Self) {
        self.allowed = self.allowed.saturating_add(counts.allowed);
        self.denied = self.denied.saturating_add(counts.denied);
        self.upstream_failed_after_egress = self
            .upstream_failed_after_egress
            .saturating_add(counts.upstream_failed_after_egress);
    }

    /// Total decisions of all kinds.
    pub fn total(self) -> u64 {
        self.allowed
            .saturating_add(self.denied)
            .saturating_add(self.upstream_failed_after_egress)
    }

    /// Count one proxy decision without retaining its details.
    pub fn record(&mut self, decision: &EgressDecision) {
        let count = match decision {
            EgressDecision::Allowed { .. } => &mut self.allowed,
            EgressDecision::Denied { .. } => &mut self.denied,
            EgressDecision::UpstreamFailedAfterEgress { .. } => {
                &mut self.upstream_failed_after_egress
            }
        };
        *count = count.saturating_add(1);
    }
}

/// The bounded proxy log and counts of decisions beyond its cap.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressEvidence {
    pub decisions: Vec<EgressRecord>,
    pub dropped: EgressCounts,
}

/// Run-wide evidence counts, including the counts past the journal cap.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EgressTotals {
    pub counts: EgressCounts,
    pub dropped: EgressCounts,
}

/// The compact egress read at a verified head. The tally also remembers
/// the totals when the run concluded, for a fold that repairs a late tail.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EgressTally {
    all: Option<EgressTotals>,
    through_terminal: Option<EgressTotals>,
    concluded: bool,
}

impl EgressTally {
    /// Observe one envelope, in journal order, holding no decision details.
    pub fn observe(&mut self, event: &EventEnvelope) {
        if event.event_type == EventType::EffectCheckpointed {
            if let Some(evidence) = event
                .payload
                .get("egress")
                .and_then(|raw| EgressEvidence::deserialize(raw).ok())
            {
                let totals = self.all.get_or_insert_default();
                totals.dropped.add(evidence.dropped);
                totals.counts.add(evidence.dropped);
                for record in evidence.decisions {
                    totals.counts.record(&record.decision);
                }
            }
        } else if !self.concluded && terminal_event(event.event_type).is_some() {
            self.through_terminal = self.all;
            self.concluded = true;
        }
    }

    /// The totals visible at this head. In a valid repaired fold all
    /// post-terminal checkpoints are in its late tail: the relation
    /// refuses a checkpoint positioned after the terminal event.
    pub fn totals(self, state: Option<&RunState>) -> Option<EgressTotals> {
        if state.is_some_and(|state| state.late_tail.is_some()) {
            self.through_terminal
        } else {
            self.all
        }
    }
}
