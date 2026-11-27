//! Decision 0106 ruling 3 & amendment of decision 0103 ruling 6 (slice 0106c1):
//! an answered probe clears unexpired cool-down rows at or below its start's
//! snapshot for both the admission pass (`Measure::room`) and the claim, while
//! a row recorded during or after the probe still refuses both.

use brokkr_store::ProbeStart;

use super::*;

/// B's seq-1 row whose own end is T+1h, then A's probe start with snapshot 1
/// and its answer at T. At T+10m, both the pass (`Measure::room`) and the
/// claim admit.
#[test]
fn an_admission_and_a_claim_admit_after_an_answered_probe_clears_an_unexpired_row() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    let end = at(3600);
    let check = at(600);

    refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "cloud", end, "rate limited")],
    );
    stopped_run(&mut fixture.store, "run-a");

    let start = fixture
        .store
        .start_probe(
            &ProbeStart {
                probe: "probe-a",
                lift: None,
                run_id: "run-a",
                effect_id: "eff-1",
                site: "",
                rounds: 1,
                provider: "beta",
                route: "cloud",
            },
            t - Duration::seconds(5),
        )
        .unwrap();
    assert_eq!(start.cleared_through_seq, 1);
    fixture.store.answer_probe(start.id, t).unwrap();

    // The pass at T+10m admits.
    let judged = judged_in(&fixture.store, &file, check);
    assert!(judged[0].room.is_some(), "the pass admitted after clearing");
    assert_eq!(verdicts(judged), vec![Vec::<Reason>::new()]);

    // The claim at T+10m admits too.
    let claimed = room.claim_at(
        &mut fixture.store,
        Generation(1),
        "admitted",
        &mut || true,
        check,
    );
    assert!(
        claimed.unwrap().is_ok(),
        "the claim admitted after clearing"
    );
}

/// A cool-down row recorded during or after the probe carries a higher `seq`
/// than the start's snapshot, so it is not cleared and still refuses both the
/// pass and the claim.
#[test]
fn a_row_recorded_during_or_after_the_probe_still_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    let end = at(3600);
    let check = at(600);

    refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "cloud", end, "before probe")],
    );
    stopped_run(&mut fixture.store, "run-a");

    let start = fixture
        .store
        .start_probe(
            &ProbeStart {
                probe: "probe-a",
                lift: None,
                run_id: "run-a",
                effect_id: "eff-1",
                site: "",
                rounds: 1,
                provider: "beta",
                route: "cloud",
            },
            t - Duration::seconds(5),
        )
        .unwrap();
    assert_eq!(start.cleared_through_seq, 1);

    // A second row recorded during the probe gets seq 2 > 1.
    refuse(
        &mut fixture.store,
        "run-c",
        &[row("beta", "cloud", end, "during probe")],
    );
    fixture.store.answer_probe(start.id, t).unwrap();

    // The pass at T+10m refuses with the surviving seq-2 row.
    let judged = judged_in(&fixture.store, &file, check);
    assert!(judged[0].room.is_none(), "the pass refused the later row");
    assert_eq!(
        verdicts(judged),
        vec![vec![cooling("beta", "cloud", end, "during probe")]]
    );

    // The claim at T+10m refuses with the surviving seq-2 row too.
    let claimed = room.claim_at(
        &mut fixture.store,
        Generation(1),
        "admitted",
        &mut || true,
        check,
    );
    match claimed.unwrap() {
        Err(Unclaimed::Refused(reason)) => {
            assert_eq!(reason, cooling("beta", "cloud", end, "during probe"));
        }
        Err(stopped) => panic!("nothing asked the claim to stop: {stopped:?}"),
        Ok(claim) => panic!("the claim took {claim:?} over an uncleared cool-down"),
    }
}
