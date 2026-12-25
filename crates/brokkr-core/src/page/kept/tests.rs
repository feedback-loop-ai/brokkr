//! What a kept row states of a run that runs, one that is stopping and one
//! that waits on its operator, and that its JSON reads back.

use serde_json::{json, Value};

use super::*;
use crate::envelope::EventType;
use crate::summary::test_support::journal;

const AT: &str = "2026-01-01T00:00:01Z";

/// What is kept of the run that opened and then took `steps`.
fn kept_after(steps: &[(EventType, Value)]) -> Kept {
    let started = json!({ "feature": "List the runs", "manifest": {} });
    let mut run = vec![(EventType::RunStarted, started, AT)];
    run.extend(steps.iter().map(|(of, payload)| (*of, payload.clone(), AT)));
    let events = journal(&run);
    let listing = Listing {
        feature: "List the runs",
        created_at: AT,
    };
    let account = Account::whole("run-1", &events);
    Kept::of_account("run-1", &account, listing, events.last())
}

/// The row's status, whether it stands in the running lane, and the seq of
/// the head event kept with it.
fn standing(kept: &Kept) -> (Option<Status>, bool, Option<u64>) {
    let head = kept.head.as_ref().map(|event| event.seq);
    (kept.row.status, kept.row.lane_running, head)
}

#[test]
fn a_running_run_keeps_its_head_and_a_stopping_one_leaves_the_running_lane() {
    let running = kept_after(&[]);
    assert_eq!(standing(&running), (Some(Status::Running), true, Some(1)));

    let stopping = kept_after(&[
        (
            EventType::OperatorCommanded,
            json!({ "command_id": "c1", "command": "stop" }),
        ),
        (EventType::OperatorAccepted, json!({ "command_id": "c1" })),
    ]);
    assert_eq!(stopping.row.refused, None);
    assert_eq!(stopping.row.stop_accepted_seq, Some(3));
    assert_eq!(standing(&stopping), (Some(Status::Running), false, Some(3)));
}

#[test]
fn a_parked_run_keeps_no_head_and_its_json_reads_back() {
    let parked = kept_after(&[(EventType::RunParked, json!({ "reason": "a ruling" }))]);
    let waiting = Some(Status::AwaitingOperator);
    assert_eq!(standing(&parked), (waiting, false, None));

    let text = serde_json::to_string(&parked).unwrap();
    let read: Kept = serde_json::from_str(&text).unwrap();
    assert_eq!(serde_json::to_string(&read).unwrap(), text);
    assert_eq!(standing(&read), standing(&parked));
}
