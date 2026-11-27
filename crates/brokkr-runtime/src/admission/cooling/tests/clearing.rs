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

fn pass_at(store: &Store, file: &Path, now: OffsetDateTime) -> Result<Vec<Judged>, AdmissionError> {
    let probe = |_: &Path| Ok(PLENTY);
    let host = Host {
        file,
        temp: TEMP.as_ref(),
        free: &probe,
        machine: None,
    };
    pass_within_at(store, &host, now).map(|(judged, _)| judged)
}

/// A probe start carrying a TEXT, REAL, negative, or above-max
/// `cleared_through_seq` refuses both the pass (`Measure::room`) and the claim
/// by name (`LiftProbeSnapshot`) and never clears a later cool-down row.
#[test]
fn a_start_with_an_unreadable_snapshot_refuses_the_pass_and_the_claim() {
    let t = base();
    let end = at(3600);
    let check = at(600);
    let cases: [(&str, rusqlite::types::Value); 4] = [
        ("text", rusqlite::types::Value::Text("x".into())),
        ("real", rusqlite::types::Value::Real(1.5)),
        ("negative", rusqlite::types::Value::Integer(-1)),
        ("above-max", rusqlite::types::Value::Integer(99)),
    ];

    for (label, snapshot) in cases {
        let (mut fixture, file, room) = room_before_rows();
        refuse(
            &mut fixture.store,
            "run-b",
            &[row("beta", "cloud", end, "before probe")],
        );
        stopped_run(&mut fixture.store, "run-a");

        let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
        conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        let start_seq: i64 = conn
            .query_row(
                "INSERT INTO provider_lift_probes
                    (kind, probe, run_id, effect_id, site, rounds, provider, route,
                     cleared_through_seq, started_at)
                 VALUES ('start', 'probe-bad', 'run-a', 'eff-1', '', 1, 'beta', 'cloud', ?1, ?2)
                 RETURNING seq",
                rusqlite::params![snapshot, (t - Duration::seconds(5)).unix_timestamp()],
                |row| row.get(0),
            )
            .unwrap();
        conn.execute_batch("PRAGMA ignore_check_constraints = OFF;")
            .unwrap();
        drop(conn);

        fixture
            .store
            .answer_probe(brokkr_store::ProbeStartId(start_seq), t)
            .unwrap();
        // A later row recorded after the probe must never be cleared.
        refuse(
            &mut fixture.store,
            "run-c",
            &[row("beta", "cloud", end, "after probe")],
        );

        let pass_err = pass_at(&fixture.store, &file, check).unwrap_err();
        assert!(
            matches!(
                pass_err,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::LiftProbeSnapshot { seq }))
                    if seq == start_seq
            ),
            "{label}: pass returned {pass_err:?}"
        );

        let claim_err = room
            .claim_at(
                &mut fixture.store,
                Generation(1),
                "admitted",
                &mut || true,
                check,
            )
            .unwrap_err();
        assert!(
            matches!(
                claim_err,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::LiftProbeSnapshot { seq }))
                    if seq == start_seq
            ),
            "{label}: claim returned {claim_err:?}"
        );
    }
}

/// An unreadable cool-down row (`until_at = i64::MAX`) covered by a valid
/// answered probe still refuses both the pass and the claim by name
/// (`CooldownTime`).
#[test]
fn an_unreadable_cooldown_row_covered_by_an_answered_probe_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    let check = at(600);
    let event = stopped_run(&mut fixture.store, "run-planted");
    stopped_run(&mut fixture.store, "run-a");

    let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
    conn.execute(
        "INSERT INTO provider_cooldowns
            (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
         VALUES ('run-planted', ?1, '', 'beta', 'cloud', ?2, 'unreadable', 1, ?3)",
        rusqlite::params![event.seq as i64, i64::MAX, t.unix_timestamp()],
    )
    .unwrap();
    drop(conn);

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

    let pass_err = pass_at(&fixture.store, &file, check).unwrap_err();
    assert!(
        matches!(
            pass_err,
            AdmissionError::Store(StoreError::Queue(QueueRefusal::CooldownTime { seq: 1 }))
        ),
        "pass returned {pass_err:?}"
    );

    let claim_err = room
        .claim_at(
            &mut fixture.store,
            Generation(1),
            "admitted",
            &mut || true,
            check,
        )
        .unwrap_err();
    assert!(
        matches!(
            claim_err,
            AdmissionError::Store(StoreError::Queue(QueueRefusal::CooldownTime { seq: 1 }))
        ),
        "claim returned {claim_err:?}"
    );
}
