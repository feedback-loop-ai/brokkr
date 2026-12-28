//! Decision 0109 ruling 5. Place prior findings in the read the engine
//! can prove, and retain locators in the revision the visit covered.

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use crate::findings::{blocking, Finding, FindingKey, Line};
use crate::policy::Severity;

use super::{present, GateReadPlan, GateReadRecordError, WholeReadTrigger};

/// The observation of a standing finding against the old side of a delta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingPlacement {
    Inside,
    Outside { translated_line: NonZeroU64 },
    Unplaceable,
}

/// A journaled carry references the prior finding and records its line
/// in the new head, if that line could be established.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CarriedFinding {
    key: FindingKey,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    line: Option<Line>,
}

impl From<&Finding> for CarriedFinding {
    fn from(finding: &Finding) -> Self {
        Self {
            key: finding.key(),
            line: finding.locator(),
        }
    }
}

pub(super) fn hydrate(
    records: &[CarriedFinding],
    prior: &mut BTreeMap<FindingKey, &Finding>,
) -> Result<Vec<Finding>, GateReadRecordError> {
    records
        .iter()
        .map(|record| {
            let finding = prior
                .remove(&record.key)
                .filter(|finding| !blocking(finding))
                .ok_or(GateReadRecordError::InvalidFindingPartition)?;
            Ok(finding.clone().at_line(record.line))
        })
        .collect()
}

impl GateReadPlan {
    /// Apply ruling 5 to a candidate delta. Return-worthy findings whose
    /// locator is beyond its coverage require a whole read.
    pub fn place_findings(
        self,
        threshold: Option<Severity>,
        mut placement: impl FnMut(&Finding) -> FindingPlacement,
    ) -> Self {
        let Self::Delta {
            since_head,
            current_head,
            changed_files,
            changed_files_total,
            standing_findings,
            ..
        } = self
        else {
            return self;
        };
        let mut inside = Vec::new();
        let mut carried = Vec::new();
        for finding in standing_findings {
            match place(finding, threshold, &mut placement) {
                Ok(Placed::Inside(finding)) => inside.push(finding),
                Ok(Placed::Carried(finding)) => carried.push(finding),
                Err(trigger) => {
                    return Self::Full {
                        trigger,
                        since_head: Some(since_head),
                        current_head: Some(current_head),
                        worktree_dirty: false,
                    }
                }
            }
        }
        Self::Delta {
            since_head,
            current_head,
            changed_files,
            changed_files_total,
            standing_findings: inside,
            carried_findings: carried,
        }
    }
}

enum Placed {
    Inside(Finding),
    Carried(Finding),
}

fn place(
    finding: Finding,
    threshold: Option<Severity>,
    placement: &mut impl FnMut(&Finding) -> FindingPlacement,
) -> Result<Placed, WholeReadTrigger> {
    match placement(&finding) {
        FindingPlacement::Inside => Ok(Placed::Inside(finding)),
        FindingPlacement::Outside { .. }
            if blocking(&finding) || threshold.is_some_and(|floor| finding.severity() >= floor) =>
        {
            Err(WholeReadTrigger::OutsideThreshold)
        }
        FindingPlacement::Unplaceable if blocking(&finding) => {
            Err(WholeReadTrigger::UnplaceableFinding)
        }
        FindingPlacement::Outside { translated_line } => Ok(Placed::Carried(
            finding.at_line(Some(translated_line.into())),
        )),
        FindingPlacement::Unplaceable => Ok(Placed::Carried(finding.at_line(None))),
    }
}
