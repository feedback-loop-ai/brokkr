//! Fix round 0106c3ar1, S1: re-admitting an attempt that already appears in a
//! reservation's `settled` set (as a lifted probe re-admitted under its grant
//! token after a contended first hold does) removes that attempt from `settled`
//! inside the same seal, while leaving every other settled attempt's proof
//! intact.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::engine::broker::admission::seal::joined;
use crate::engine::broker::inventory::Standing;

/// `joined` over a reservation whose `settled` set holds the claim's attempt
/// yields that attempt in `attempts` and not in `settled`; an attempt that is
/// not re-admitted keeps its settled proof.
#[test]
fn joined_removes_a_readmitted_attempt_from_settled_and_keeps_others() {
    let host = Host::new();
    let work = host.worktree("work");
    let claim = open(&work, ["run-a", "tok-contend"]);
    let whole = Reservation {
        repo: claim.repo.clone(),
        run: claim.run.clone(),
        workdir: claim.workdir.clone(),
        artifacts: claim.artifacts.clone(),
        journal: claim.journal.clone(),
        attempts: BTreeMap::new(),
        settled: BTreeSet::from(["earlier".to_string(), "tok-contend".to_string()]),
    };

    let (reservation, read) = joined(&claim, vec![Standing::from(whole.clone())]);
    assert_eq!(read, Some(whole));
    assert!(reservation.attempts.contains_key("tok-contend"));
    assert!(!reservation.settled.contains("tok-contend"));
    assert_eq!(reservation.settled, BTreeSet::from(["earlier".to_string()]));
}

/// Through full admission and release at a protected root, settling and then
/// re-admitting the same attempt leaves it standing in `attempts` and absent
/// from `settled`, while another settled attempt stays in `settled`.
#[test]
fn readmitting_a_settled_attempt_seals_it_out_of_settled() {
    let host = Host::new();
    let work = host.worktree("work");

    for attempt in ["earlier", "tok-contend"] {
        let held = host.admit(&open(&work, ["run-a", attempt])).unwrap();
        freed(&held);
    }
    assert_eq!(
        host.attempts(&work, "run-a"),
        (
            Vec::new(),
            vec!["earlier".to_string(), "tok-contend".to_string()],
        )
    );

    let _rejoined = host.admit(&open(&work, ["run-a", "tok-contend"])).unwrap();
    assert_eq!(
        host.attempts(&work, "run-a"),
        (vec!["tok-contend".to_string()], vec!["earlier".to_string()])
    );
}
