//! Additive attempt evidence for decision 0146.

use serde::{Deserialize, Serialize};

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
