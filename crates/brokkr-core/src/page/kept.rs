//! A run's page row as a store without columns for it keeps it: one JSON
//! value beside the head it was folded at (decision 0089 ruling 1, over
//! the ports of decision 0128). The journal's events stay the record: a
//! row is read only while its run's head is the one it was folded at, and
//! a text this build does not read is a row that is not there.

use serde::{Deserialize, Serialize};

use super::{Row, Whole};
use crate::envelope::EventEnvelope;
use crate::fold::Status;
use crate::summary::{Account, Listing, Summary};

/// The shape of [`Kept`]'s JSON. A change to what a row states, or to the
/// fold that states it, takes the next number, so no reader is handed a
/// row an older fold wrote.
pub const KEPT_FORMAT: i64 = 1;

/// One run's row, its whole values, and, for a running run, the event at
/// its head: a wait lives there (decision 0103 ruling 2(a)).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kept {
    pub row: Row,
    pub whole: Whole,
    pub head: Option<EventEnvelope>,
}

impl Kept {
    /// What `account`, the reading a writer carries of `run_id`, keeps for
    /// it. `head` is the event at the account's head. No acknowledgement: it is
    /// a row of the SQLite journal, and a store that keeps this has none.
    pub fn of_account(
        run_id: &str,
        account: &Account,
        listing: Listing<'_>,
        head: Option<&EventEnvelope>,
    ) -> Kept {
        let summary = Summary::of(account, listing);
        let running = summary.status == Some(Status::Running);
        Kept {
            whole: Whole {
                feature: summary.feature.clone(),
                residuals: account.stated(),
                acknowledged: None,
            },
            row: Row::of(run_id, summary),
            head: head.filter(|_| running).cloned(),
        }
    }
}

impl Row {
    /// Keep only page values (decision 0089 ruling 2). The whole record
    /// stays separate from a stored or retained fleet row.
    pub fn compact(&mut self) {
        use crate::ending::Citation;
        use crate::summary::{cut, CITATION_BYTES};

        self.created_at.whole = None;
        for value in [
            self.last_recorded_at.as_mut(),
            self.phase.as_mut(),
            self.park_reason.as_mut(),
            self.hired.as_mut().map(|hired| &mut hired.seat),
            self.refused.as_mut().map(|refused| &mut refused.words),
        ]
        .into_iter()
        .flatten()
        {
            value.whole = None;
        }
        if let Some(ruled) = &mut self.ruled {
            ruled.from.whole = None;
            if let Some(rule) = &mut ruled.rule_id {
                rule.whole = None;
            }
        }
        let bound = |text: &mut String| {
            *text = cut(text, CITATION_BYTES).to_owned();
        };
        match self
            .closing
            .as_mut()
            .and_then(|closing| closing.ended.cited.as_mut())
        {
            Some(Citation::Ref(reference)) => bound(reference),
            Some(Citation::Run { realm, run_id }) => {
                if let Some(realm) = realm {
                    bound(realm);
                }
                bound(run_id);
            }
            None => {}
        }
    }

    /// The row `summary` states for `run_id`, listed in the page's order: a
    /// run whose stamp does not read is listed first.
    fn of(run_id: &str, summary: Summary) -> Row {
        Row {
            run_id: run_id.to_string(),
            feature_line: summary.feature_line,
            created_at: summary.created_at,
            last_recorded_at: summary.last_recorded_at,
            order_at: summary.last_at_ms.unwrap_or(i64::MAX),
            status: summary.status,
            stop_accepted_seq: summary.stop_accepted_seq,
            phase: summary.phase,
            park_cause: summary.park_cause,
            park_reason: summary.park_reason,
            ruled: summary.ruled,
            hired: summary.hired,
            residual_open: summary.residual_open,
            refused: summary.refused,
            folded: (summary.folded_seq, summary.folded_hash),
            acknowledged: None,
            closing: summary.closing,
            late_tail: summary.late_tail,
            lane_running: summary.status == Some(Status::Running)
                && summary.stop_accepted_seq.is_none(),
            crew: summary.crew,
        }
    }
}

#[cfg(test)]
mod tests;
