//! The run summary's crew columns (decision 0136, ruling 7): the crew summary
//! label cut to [`CREW_BYTES`](brokkr_core::crew::CREW_BYTES) by
//! [`CrewLabel`](brokkr_core::crew::CrewLabel), and the stamp that proves the
//! column was folded at the row's head, as the late-tail and accepted-stop
//! columns carry theirs (#909). A writer from before the column leaves its
//! stamp off, so a trigger sends the row behind and the open's backfill refolds
//! it; a reader of a journal that lacks it reads every run whole.

use brokkr_core::summary::Summary;
use rusqlite::types::Value;

use super::columns::Stamped;

/// The columns in the row's order, their stamp and their trigger, which
/// the summary's intact check lists.
pub(super) const PART: Stamped = Stamped {
    columns: &[("crew", "TEXT"), ("crew_folded_seq", "INTEGER")],
    stamp: "crew_folded_seq",
    shared: None,
    trigger: "run_summary_crew",
};

/// The columns `summary`'s crew label, folded at its seq, is written as:
/// already bounded to `CREW_BYTES` by [`brokkr_core::crew::CrewLabel`], or
/// `NULL` for an unbound run.
pub(super) fn written(summary: &Summary) -> Vec<(&'static str, Value)> {
    let crew = summary
        .crew
        .as_deref()
        .map_or(Value::Null, |label| Value::Text(label.as_str().to_string()));
    vec![
        ("crew", crew),
        ("crew_folded_seq", Value::Integer(summary.folded_seq as i64)),
    ]
}

#[cfg(test)]
mod tests;
