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
/// by name (`TableConstraint` for DDL CHECK violations and `LiftProbeSnapshot`
/// for above-max) and never clears a later cool-down row.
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
        // `answer_probe` decodes starts through the shared decoder and refuses
        // invalid rows, so plant the answer directly to prove the pass and
        // claim also refuse an answered invalid start.
        conn.execute(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2)",
            rusqlite::params![start_seq, t.unix_timestamp()],
        )
        .unwrap();
        drop(conn);

        refuse(
            &mut fixture.store,
            "run-c",
            &[row("beta", "cloud", end, "after probe")],
        );

        let check_violated = label != "above-max";
        assert_pass_and_claim_refuse(&mut fixture, &file, &room, check, label, |e| {
            if check_violated {
                matches!(
                    e,
                    AdmissionError::Store(StoreError::Queue(QueueRefusal::TableConstraint(v)))
                        if v.table == "provider_lift_probes" && v.seq == Some(start_seq)
                )
            } else {
                matches!(
                    e,
                    AdmissionError::Store(StoreError::Queue(QueueRefusal::LiftProbeSnapshot { seq }))
                        if *seq == start_seq
                )
            }
        });
    }
}

/// An unreadable cool-down row (`until_at = i64::MAX`) refuses `start_probe`
/// (snapshot-bound judgment) and, even when a valid expired cool-down at seq 2
/// satisfies the A1 snapshot bound and a valid answered probe covers seq 1,
/// still refuses both the pass and the claim by name (`CooldownTime`).
#[test]
fn an_unreadable_cooldown_row_covered_by_an_answered_probe_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    let check = at(600);
    let event = stopped_run(&mut fixture.store, "run-planted");
    let event_a = stopped_run(&mut fixture.store, "run-a");

    let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
    conn.execute(
        "INSERT INTO provider_cooldowns
            (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
         VALUES ('run-planted', ?1, '', 'beta', 'cloud', ?2, 'unreadable', 1, ?3)",
        rusqlite::params![event.seq as i64, i64::MAX, t.unix_timestamp()],
    )
    .unwrap();
    drop(conn);

    let start_err = fixture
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
        .unwrap_err();
    assert!(
        matches!(
            start_err,
            StoreError::Queue(QueueRefusal::CooldownTime { seq: 1 })
        ),
        "start_probe must refuse an unreadable bound row: {start_err:?}"
    );

    let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
    // Valid expired cool-down at seq 2 so decode_bound_seq succeeds and only
    // candidate decoding refuses seq 1.
    conn.execute(
        "INSERT INTO provider_cooldowns
            (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
         VALUES ('run-a', ?1, '', 'beta', 'cloud', ?2, 'valid-expired', 1, ?3)",
        rusqlite::params![
            event_a.seq as i64,
            (t + Duration::seconds(60)).unix_timestamp(),
            t.unix_timestamp(),
        ],
    )
    .unwrap();
    plant_answered_probe(
        &conn,
        "probe-a",
        1,
        (t - Duration::seconds(5)).unix_timestamp(),
        t.unix_timestamp(),
    );
    drop(conn);

    assert_pass_and_claim_refuse(
        &mut fixture,
        &file,
        &room,
        check,
        "unreadable-covered",
        |e| {
            matches!(
                e,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::CooldownTime { seq: 1 }))
            )
        },
    );
}

fn plant_answered_probe(
    conn: &rusqlite::Connection,
    probe: &str,
    cleared_through_seq: i64,
    started_at: i64,
    answered_at: i64,
) {
    let start_seq: i64 = conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', ?1, 'run-a', 'eff-1', '', 1, 'beta', 'cloud', ?2, ?3)
             RETURNING seq",
            rusqlite::params![probe, cleared_through_seq, started_at],
            |r| r.get(0),
        )
        .unwrap();
    conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
         VALUES ('answer', ?1, ?2)",
        rusqlite::params![start_seq, answered_at],
    )
    .unwrap();
}

fn assert_pass_and_claim_refuse(
    fixture: &mut Fixture,
    file: &Path,
    room: &crate::admission::capacity::Room,
    at_time: OffsetDateTime,
    label: &str,
    pred: impl Fn(&AdmissionError) -> bool,
) {
    let pass_err = pass_at(&fixture.store, file, at_time).unwrap_err();
    assert!(pred(&pass_err), "{label}: pass returned {pass_err:?}");
    let claim_err = room
        .claim_at(
            &mut fixture.store,
            Generation(1),
            "admitted",
            &mut || true,
            at_time,
        )
        .unwrap_err();
    assert!(pred(&claim_err), "{label}: claim returned {claim_err:?}");
}

/// HIGH 1: a `'start'` row with a BLOB `probe` token refuses both the pass and
/// the claim by name (`LiftProbeRow { seq }`).
#[test]
fn a_blob_probe_token_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "cloud", at(3600), "held")],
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
             VALUES ('start', X'70726f6265', 'run-a', 'eff-1', '', 1, 'beta', 'cloud', 1, ?1)
             RETURNING seq",
            [(t - Duration::seconds(5)).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at) VALUES ('answer', ?1, ?2)",
        rusqlite::params![start_seq, t.unix_timestamp()],
    )
    .unwrap();
    conn.execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();
    drop(conn);

    assert_pass_and_claim_refuse(
        &mut fixture,
        &file,
        &room,
        at(600),
        "blob-probe",
        |e| matches!(e, AdmissionError::Store(StoreError::Queue(QueueRefusal::TableConstraint(v))) if v.table == "provider_lift_probes" && v.seq == Some(start_seq)),
    );
}

/// HIGH 2: an `'answer'` whose `seq` precedes its start's refuses both the
/// pass and the claim by name (`LiftProbeAnswerOrder { seq }`).
#[test]
fn an_answer_preceding_its_start_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "cloud", at(3600), "held")],
    );
    stopped_run(&mut fixture.store, "run-a");

    let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
    conn.execute_batch(&format!(
        "PRAGMA ignore_check_constraints = ON;
         PRAGMA defer_foreign_keys = ON;
         BEGIN;
         INSERT INTO provider_lift_probes (seq, kind, start_seq, answered_at)
         VALUES (1, 'answer', 2, {});
         INSERT INTO provider_lift_probes
            (seq, kind, probe, run_id, effect_id, site, rounds, provider, route,
             cleared_through_seq, started_at)
         VALUES (2, 'start', 'p-late', 'run-a', 'eff-1', '', 1, 'beta', 'cloud', 1, {});
         COMMIT;
         PRAGMA ignore_check_constraints = OFF;",
        t.unix_timestamp(),
        (t - Duration::seconds(5)).unix_timestamp(),
    ))
    .unwrap();
    drop(conn);

    assert_pass_and_claim_refuse(
        &mut fixture,
        &file,
        &room,
        at(600),
        "answer-before-start",
        |e| {
            matches!(
                e,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::TableConstraint(v)))
                    if v.table == "provider_lift_probes" && v.seq == Some(1)
            )
        },
    );
}

/// HIGH 3: a planted start consuming a grant for another run/route refuses the
/// pass and the claim by name (`LiftProbeGrant { seq, lift }`).
#[test]
fn a_lifted_start_consuming_a_mismatched_grant_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "cloud", at(3600), "held")],
    );
    stopped_run(&mut fixture.store, "run-a");

    let lift = fixture
        .store
        .grant_lifts(
            &[brokkr_store::NewLiftGrant {
                command_id: "cmd-1",
                run_id: "run-b",
                effect_id: "eff-other",
                site: "",
                rounds: 1,
                probe: "tok-other",
                provider: "beta",
                route: "other",
                until_at: at(3600),
                operator: "op",
                reason: "recover",
            }],
            t - Duration::seconds(10),
        )
        .unwrap()[0]
        .0;

    let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
    let start_seq: i64 = conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, lift, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'probe-a', ?1, 'run-a', 'eff-1', '', 1, 'beta', 'cloud', 1, ?2)
             RETURNING seq",
            rusqlite::params![lift, (t - Duration::seconds(5)).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
         VALUES ('answer', ?1, ?2)",
        rusqlite::params![start_seq, t.unix_timestamp()],
    )
    .unwrap();
    drop(conn);

    assert_pass_and_claim_refuse(
        &mut fixture,
        &file,
        &room,
        at(600),
        "mismatched-grant",
        |e| {
            matches!(
                e,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::LiftProbeGrant { seq, lift: got }))
                    if *seq == start_seq && *got == lift
            )
        },
    );
}

/// HIGH 4: decreasing snapshots across starts refuse both the pass and the
/// claim by name (`LiftProbeSnapshot { seq }`).
#[test]
fn decreasing_probe_snapshots_refuse_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "cloud", at(3600), "first")],
    );
    stopped_run(&mut fixture.store, "run-a");

    let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
    let s1: i64 = conn
        .query_row(
            "INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-1', 'run-a', 'eff-1', '', 1, 'beta', 'cloud', 2, ?1)
             RETURNING seq",
            [(t - Duration::seconds(10)).unix_timestamp()],
            |r| r.get(0),
        )
        .unwrap();
    drop(conn);
    let s2 = fixture
        .store
        .start_probe(
            &ProbeStart {
                probe: "p-2",
                lift: None,
                run_id: "run-a",
                effect_id: "eff-1",
                site: "",
                rounds: 2,
                provider: "beta",
                route: "cloud",
            },
            t - Duration::seconds(5),
        )
        .unwrap();
    refuse(
        &mut fixture.store,
        "run-c",
        &[row("beta", "cloud", at(3600), "second")],
    );
    rusqlite::Connection::open(fixture.root.join("forge.db"))
        .unwrap()
        .execute(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2)",
            rusqlite::params![s1, t.unix_timestamp()],
        )
        .unwrap();

    assert_pass_and_claim_refuse(
        &mut fixture,
        &file,
        &room,
        at(600),
        "decreasing-snapshot",
        |e| {
            matches!(
                e,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::LiftProbeSnapshot { seq }))
                    if *seq == s2.id.0
            )
        },
    );
}

/// Kind LOW and Shape LOW: INTEGER/BLOB `kind` and an `'answer'` carrying
/// `lift` or another start column refuse both the pass and the claim by name.
#[test]
fn bad_probe_kind_and_answer_shape_refuse_the_pass_and_the_claim() {
    let t = base();
    for (label, bad_kind) in [
        ("int-kind", rusqlite::types::Value::Integer(7)),
        ("blob-kind", rusqlite::types::Value::Blob(b"start".to_vec())),
    ] {
        let (mut fixture, file, room) = room_before_rows();
        let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
        conn.execute_batch(
            "DROP TABLE provider_lift_probes;
             CREATE TABLE provider_lift_probes (
                 seq INTEGER PRIMARY KEY, kind BLOB, probe TEXT, lift INTEGER,
                 run_id TEXT, effect_id TEXT, site TEXT, rounds INTEGER, provider TEXT,
                 route TEXT, cleared_through_seq INTEGER, started_at INTEGER,
                 start_seq INTEGER, answered_at INTEGER
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO provider_lift_probes (seq, kind, started_at) VALUES (7, ?1, ?2)",
            rusqlite::params![bad_kind, t.unix_timestamp()],
        )
        .unwrap();
        drop(conn);
        assert_pass_and_claim_refuse(&mut fixture, &file, &room, at(600), label, |e| {
            matches!(
                e,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::TableSchema(d)))
                    if d.table == "provider_lift_probes"
                        && d.drift == brokkr_store::SchemaDriftKind::Changed
            )
        });
    }

    for (label, sql_col, val) in [
        (
            "answer-with-lift",
            "lift",
            rusqlite::types::Value::Integer(1),
        ),
        (
            "answer-with-probe",
            "probe",
            rusqlite::types::Value::Text("p-x".into()),
        ),
    ] {
        let (mut fixture, file, room) = room_before_rows();
        stopped_run(&mut fixture.store, "run-a");
        let start = fixture
            .store
            .start_probe(
                &ProbeStart {
                    probe: "p-ok",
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
        let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        let ans_seq: i64 = conn
            .query_row(
                &format!(
                    "INSERT INTO provider_lift_probes (kind, start_seq, answered_at, {sql_col})
                     VALUES ('answer', ?1, ?2, ?3) RETURNING seq"
                ),
                rusqlite::params![start.id.0, t.unix_timestamp(), val],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute_batch("PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;")
            .unwrap();
        drop(conn);
        assert_pass_and_claim_refuse(&mut fixture, &file, &room, at(600), label, |e| {
            matches!(
                e,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::TableConstraint(v)))
                    if v.table == "provider_lift_probes" && v.seq == Some(ans_seq)
            )
        });
    }
}

/// D-C (HIGH 5 and cool-down LOW): REAL `until_at` of 99.5 read at 100 and
/// TEXT `until_at`, each covered by an answered probe (with a valid expired
/// seq 2 above it so the A1 snapshot bound succeeds) and each uncovered, refuse
/// both the pass and the claim as `TableConstraint(Check(UntilIsSeconds))`.
#[test]
fn real_and_text_cooldown_until_refuse_pass_and_claim_covered_and_uncovered() {
    let cases: [(&str, rusqlite::types::Value, bool); 4] = [
        ("real-uncovered", rusqlite::types::Value::Real(99.5), false),
        ("real-covered", rusqlite::types::Value::Real(99.5), true),
        (
            "text-uncovered",
            rusqlite::types::Value::Text("x".into()),
            false,
        ),
        (
            "text-covered",
            rusqlite::types::Value::Text("x".into()),
            true,
        ),
    ];
    let check = OffsetDateTime::from_unix_timestamp(100).unwrap();

    for (label, bad_until, covered) in cases {
        let (mut fixture, file, room) = room_before_rows();
        let event = stopped_run(&mut fixture.store, "run-planted");
        let event_a = stopped_run(&mut fixture.store, "run-a");

        let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
        conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        conn.execute(
            "INSERT INTO provider_cooldowns
                (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
             VALUES ('run-planted', ?1, '', 'beta', 'cloud', ?2, 'bad', 1, 50)",
            rusqlite::params![event.seq as i64, bad_until],
        )
        .unwrap();
        conn.execute_batch("PRAGMA ignore_check_constraints = OFF;")
            .unwrap();
        drop(conn);

        if covered {
            let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
            // Valid expired cool-down at seq 2 so decode_bound_seq succeeds and
            // only candidate decoding refuses seq 1.
            conn.execute(
                "INSERT INTO provider_cooldowns
                    (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
                 VALUES ('run-a', ?1, '', 'beta', 'cloud', 90, 'valid-expired', 1, 50)",
                rusqlite::params![event_a.seq as i64],
            )
            .unwrap();
            plant_answered_probe(&conn, "probe-a", 1, 90, 95);
        }

        assert_pass_and_claim_refuse(&mut fixture, &file, &room, check, label, |e| {
            matches!(
                e,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::TableConstraint(v)))
                    if v.table == "provider_cooldowns"
                        && v.constraint == brokkr_store::TableConstraint::Check(brokkr_store::SchemaCheck::UntilIsSeconds)
                        && v.seq == Some(1)
            )
        });
    }
}

/// A valid multi-route history of several starts and answers still admits both
/// the pass and the claim on cleared routes.
#[test]
fn a_valid_multi_route_probe_history_admits_cleared_routes_through_pass_and_claim() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    let end = at(3600);
    refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "cloud", end, "first-cloud")],
    );
    stopped_run(&mut fixture.store, "run-a");
    let s_cloud_low = fixture
        .store
        .start_probe(
            &ProbeStart {
                probe: "p-cloud-low",
                lift: None,
                run_id: "run-a",
                effect_id: "eff-1",
                site: "",
                rounds: 1,
                provider: "beta",
                route: "cloud",
            },
            t - Duration::seconds(30),
        )
        .unwrap();
    refuse(
        &mut fixture.store,
        "run-c",
        &[row("beta", "other", end, "first-other")],
    );
    let s_other = fixture
        .store
        .start_probe(
            &ProbeStart {
                probe: "p-other",
                lift: None,
                run_id: "run-a",
                effect_id: "eff-1",
                site: "",
                rounds: 1,
                provider: "beta",
                route: "other",
            },
            t - Duration::seconds(20),
        )
        .unwrap();
    refuse(
        &mut fixture.store,
        "run-d",
        &[row("beta", "cloud", end, "second-cloud")],
    );
    let s_cloud_high = fixture
        .store
        .start_probe(
            &ProbeStart {
                probe: "p-cloud-high",
                lift: None,
                run_id: "run-a",
                effect_id: "eff-1",
                site: "",
                rounds: 2,
                provider: "beta",
                route: "cloud",
            },
            t - Duration::seconds(10),
        )
        .unwrap();
    assert_eq!(s_cloud_low.cleared_through_seq, 1);
    assert_eq!(s_cloud_high.cleared_through_seq, 3);
    // Answer the cutoff-3 start BEFORE the cutoff-1 start on beta/cloud so
    // last-answer-wins leaves second-cloud uncleared and fails both pass and claim.
    fixture
        .store
        .answer_probe(s_cloud_high.id, t - Duration::seconds(5))
        .unwrap();
    fixture
        .store
        .answer_probe(s_cloud_low.id, t - Duration::seconds(2))
        .unwrap();
    fixture.store.answer_probe(s_other.id, t).unwrap();

    let judged = judged_in(&fixture.store, &file, at(600));
    assert!(judged[0].room.is_some());
    assert_eq!(verdicts(judged), vec![Vec::<Reason>::new()]);
    assert!(room
        .claim_at(
            &mut fixture.store,
            Generation(1),
            "admitted",
            &mut || true,
            at(600),
        )
        .unwrap()
        .is_ok());
}

/// S (HIGHs 1 & 2): a ghost-run start (FK bypassed) and a NUL-leading probe
/// token (`CAST(X'0070' AS TEXT)`) each refuse both the pass and the claim by
/// typed `TableConstraint` rather than clearing an unexpired row.
#[test]
fn ghost_run_and_nul_token_starts_refuse_pass_and_claim() {
    let t = base();
    let cases = [
        (
            "ghost-run",
            "PRAGMA foreign_keys = OFF;
             INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', 'p-ghost', 'ghost', 'eff-1', '', 1,
                     'beta', 'cloud', 1, ?1);
             INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', 1, ?2);
             PRAGMA foreign_keys = ON;",
            true,
        ),
        (
            "nul-token",
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO provider_lift_probes
                (kind, probe, run_id, effect_id, site, rounds, provider, route,
                 cleared_through_seq, started_at)
             VALUES ('start', CAST(X'0070' AS TEXT), 'run-a', 'eff-1', '', 1,
                     'beta', 'cloud', 1, ?1);
             INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', 1, ?2);
             PRAGMA ignore_check_constraints = OFF;",
            false,
        ),
    ];
    for (label, sql, is_fk) in cases {
        let (mut fixture, file, room) = room_before_rows();
        refuse(
            &mut fixture.store,
            "run-b",
            &[row("beta", "cloud", at(3600), "held")],
        );
        stopped_run(&mut fixture.store, "run-a");
        let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
        let filled = sql
            .replace(
                "?1",
                &(t - Duration::seconds(5)).unix_timestamp().to_string(),
            )
            .replace("?2", &t.unix_timestamp().to_string());
        conn.execute_batch(&filled).unwrap();
        drop(conn);
        assert_pass_and_claim_refuse(&mut fixture, &file, &room, at(600), label, |e| {
            matches!(
                e,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::TableConstraint(v)))
                    if v.table == "provider_lift_probes"
                        && v.seq == Some(1)
                        && (!is_fk || v.constraint == brokkr_store::TableConstraint::ForeignKey(brokkr_store::ForeignKeyParent::Runs))
            )
        });
    }
}

/// S (HIGHs 3, 4 & 5): malformed cool-down candidates and lift schema drift
/// refuse both the pass and the claim by typed name.
#[test]
fn malformed_cooldown_candidates_and_schema_drift_refuse_pass_and_claim() {
    let t = base();
    let end = at(3600).unix_timestamp();
    let cols = "(run_id, event_seq, site, provider, route, until_at, reason, retry_after_seconds, rounds, recorded_at)";
    let row_cases: [(&str, String, Option<brokkr_store::TableConstraint>); 6] = [
        ("empty-reason", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 1, '', 'beta', 'cloud', {end}, '', NULL, 1, 100)"), Some(brokkr_store::TableConstraint::Check(brokkr_store::SchemaCheck::ReasonNamed))),
        ("rounds-neg", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 1, '', 'beta', 'cloud', {end}, 'why', NULL, -1, 100)"), Some(brokkr_store::TableConstraint::Check(brokkr_store::SchemaCheck::RoundsWhole))),
        ("neg-retry", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 1, '', 'beta', 'cloud', {end}, 'why', -5, 1, 100)"), Some(brokkr_store::TableConstraint::Check(brokkr_store::SchemaCheck::RetryAfterPositive))),
        ("missing-event", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 999, '', 'beta', 'cloud', {end}, 'why', NULL, 1, 100)"), Some(brokkr_store::TableConstraint::ForeignKey(brokkr_store::ForeignKeyParent::Events))),
        ("blob-site", format!("INSERT INTO provider_cooldowns {cols} VALUES ('run-b', 1, X'73', 'beta', 'cloud', {end}, 'why', NULL, 1, 100)"), None),
        ("seq-zero", format!("INSERT INTO provider_cooldowns (seq, run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at) VALUES (0, 'run-b', 1, '', 'beta', 'cloud', {end}, 'why', 1, 100)"), None),
    ];
    for (label, sql, constraint) in row_cases {
        let (mut fixture, file, room) = room_before_rows();
        stopped_run(&mut fixture.store, "run-b");
        stopped_run(&mut fixture.store, "run-a");
        let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
        conn.execute_batch(&format!(
            "PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON; {sql};
             PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;"
        ))
        .unwrap();
        let want_seq = if label == "seq-zero" { 0 } else { 1 };
        let start_seq: i64 = conn
            .query_row(
                "INSERT INTO provider_lift_probes
                    (kind, probe, run_id, effect_id, site, rounds, provider, route,
                     cleared_through_seq, started_at)
                 VALUES ('start', 'p-1', 'run-a', 'eff-1', '', 1, 'beta', 'cloud', ?1, ?2)
                 RETURNING seq",
                rusqlite::params![want_seq.max(0), (t - Duration::seconds(5)).unix_timestamp()],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
             VALUES ('answer', ?1, ?2)",
            rusqlite::params![start_seq, t.unix_timestamp()],
        )
        .unwrap();
        drop(conn);
        assert_pass_and_claim_refuse(&mut fixture, &file, &room, at(600), label, |e| {
            match &constraint {
                Some(c) => {
                    matches!(e, AdmissionError::Store(StoreError::Queue(QueueRefusal::TableConstraint(v))) if v.table == "provider_cooldowns" && v.constraint == *c && v.seq == Some(want_seq))
                }
                None => {
                    matches!(e, AdmissionError::Store(StoreError::Queue(QueueRefusal::CooldownRow { seq })) if *seq == want_seq)
                }
            }
        });
    }

    for (label, ddl, want_drift) in [
        ("extra-trigger", "CREATE TRIGGER rogue BEFORE INSERT ON provider_lifts BEGIN SELECT 1; END;", brokkr_store::SchemaDriftKind::Extra),
        ("dropped-unique-idx", "PRAGMA writable_schema = ON; DELETE FROM sqlite_schema WHERE name = 'sqlite_autoindex_provider_lifts_1'; PRAGMA writable_schema = OFF;", brokkr_store::SchemaDriftKind::Missing),
    ] {
        let (mut fixture, file, room) = room_before_rows();
        let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
        conn.execute_batch(ddl).unwrap();
        drop(conn);
        assert_pass_and_claim_refuse(&mut fixture, &file, &room, at(600), label, |e| {
            matches!(e, AdmissionError::Store(StoreError::Queue(QueueRefusal::TableSchema(d))) if d.table == "provider_lifts" && d.drift == want_drift)
        });
    }
}

/// C (UTF-8 MEDIUM): `CAST(X'FF' AS TEXT)` in a start token and in cool-down
/// site/reason — with CHECK clauses and foreign keys ON — refuses both the pass and
/// the claim by name and never panics.
#[test]
fn invalid_utf8_start_and_cooldown_refuse_pass_and_claim_without_panicking() {
    let t = base();
    let (mut fixture, file, room) = room_before_rows();
    refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "cloud", at(3600), "held")],
    );
    stopped_run(&mut fixture.store, "run-a");
    let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
    conn.execute(
        "INSERT INTO provider_lift_probes
            (kind, probe, run_id, effect_id, site, rounds, provider, route,
             cleared_through_seq, started_at)
         VALUES ('start', CAST(X'FF' AS TEXT), 'run-a', 'eff-1', '', 1,
                 'beta', 'cloud', 1, ?1)",
        [(t - Duration::seconds(5)).unix_timestamp()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at) VALUES ('answer', 1, ?1)",
        [t.unix_timestamp()],
    )
    .unwrap();
    drop(conn);
    assert_pass_and_claim_refuse(&mut fixture, &file, &room, at(600), "utf8-start", |e| {
        matches!(
            e,
            AdmissionError::Store(StoreError::Queue(QueueRefusal::LiftProbeRow { seq: 1 }))
        )
    });

    for (label, site_sql, reason_sql) in [
        ("utf8-site", "CAST(X'FF' AS TEXT)", "'why'"),
        ("utf8-reason", "''", "CAST(X'FF' AS TEXT)"),
    ] {
        let (mut fixture, file, room) = room_before_rows();
        let ev = stopped_run(&mut fixture.store, "run-b");
        let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
        conn.execute(
            &format!(
                "INSERT INTO provider_cooldowns
                    (run_id, event_seq, site, provider, route, until_at, reason, rounds, recorded_at)
                 VALUES ('run-b', ?1, {site_sql}, 'beta', 'cloud', ?2, {reason_sql}, 1, ?3)"
            ),
            rusqlite::params![ev.seq as i64, at(3600).unix_timestamp(), t.unix_timestamp()],
        ).unwrap();
        drop(conn);
        assert_pass_and_claim_refuse(&mut fixture, &file, &room, at(600), label, |e| {
            matches!(
                e,
                AdmissionError::Store(StoreError::Queue(QueueRefusal::CooldownRow { seq: 1 }))
            )
        });
    }
}

/// Fix round 0106c1r6, A1: an invalid expired cool-down planted at seq 1000
/// above a live row at seq 1 refuses both the pass (`Measure::room`) and the
/// claim by typed `TableConstraint` naming `provider_cooldowns` and seq 1000,
/// instead of letting a start with `cleared_through_seq = 999` clear the live
/// row.
#[test]
fn invalid_expired_max_cooldown_refuses_pass_and_claim() {
    let (mut fixture, file, room) = room_before_rows();
    let t = base();
    refuse(
        &mut fixture.store,
        "run-a",
        &[row("beta", "cloud", at(3600), "live")],
    );

    let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;
         INSERT INTO provider_cooldowns
            (seq, run_id, event_seq, site, provider, route, until_at, reason,
             retry_after_seconds, rounds, recorded_at)
         VALUES (1000, 'ghost', 99, '', 'beta', 'cloud', 2, '', NULL, 0, 1);
         PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;",
    )
    .unwrap();
    plant_answered_probe(
        &conn,
        "p-a1",
        999,
        (t - Duration::seconds(5)).unix_timestamp(),
        t.unix_timestamp(),
    );
    drop(conn);

    assert_pass_and_claim_refuse(&mut fixture, &file, &room, at(60), "a1-repro", |e| {
        matches!(
            e,
            AdmissionError::Store(StoreError::Queue(QueueRefusal::TableConstraint(v)))
                if v.table == "provider_cooldowns"
                    && v.constraint == brokkr_store::TableConstraint::Check(brokkr_store::SchemaCheck::ReasonNamed)
                    && v.seq == Some(1000)
        )
    });
}
