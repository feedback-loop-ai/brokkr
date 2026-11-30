//! Decision 0106 ruling 3 & amendment of decision 0103 ruling 6 (slice 0106c1):
//! an answered probe clears unexpired cool-down rows at or below its start's
//! snapshot for both the admission pass (`Measure::room`) and the claim, while
//! a row recorded during or after the probe still refuses both.

use std::path::PathBuf;

use brokkr_store::ProbeStart;
use rusqlite::types::Value;

use super::*;

fn room_with_held_beta(reason: &str) -> (Fixture, PathBuf, crate::admission::capacity::Room) {
    let (mut fixture, file, room) = room_before_rows();
    refuse(
        &mut fixture.store,
        "run-b",
        &[row("beta", "cloud", at(3600), reason)],
    );
    stopped_run(&mut fixture.store, "run-a");
    (fixture, file, room)
}

fn start_beta(
    store: &mut Store,
    probe: &str,
    route: &str,
    rounds: u64,
    offset_secs: i64,
) -> Result<brokkr_store::StartedProbe, StoreError> {
    store.start_probe(
        &ProbeStart {
            probe,
            lift: None,
            run_id: "run-a",
            effect_id: "eff-1",
            site: "",
            rounds,
            provider: "beta",
            route,
        },
        base() + Duration::seconds(offset_secs),
    )
}

fn with_db<T>(fixture: &Fixture, f: impl FnOnce(&rusqlite::Connection) -> T) -> T {
    let conn = rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap();
    f(&conn)
}

fn room_with_planted_runs() -> (Fixture, PathBuf, crate::admission::capacity::Room, i64, i64) {
    let (mut fixture, file, room) = room_before_rows();
    let ev_planted = stopped_run(&mut fixture.store, "run-planted").seq as i64;
    let ev_a = stopped_run(&mut fixture.store, "run-a").seq as i64;
    (fixture, file, room, ev_planted, ev_a)
}

fn claim_once(
    room: &crate::admission::capacity::Room,
    store: &mut Store,
    at_time: OffsetDateTime,
) -> Result<Result<brokkr_store::Claim, Unclaimed>, AdmissionError> {
    room.claim_at(store, Generation(1), "admitted", &mut || true, at_time)
}

fn open_db(fixture: &Fixture) -> rusqlite::Connection {
    rusqlite::Connection::open(fixture.root.join("forge.db")).unwrap()
}

fn plant_answer(conn: &rusqlite::Connection, start_seq: i64, answered_at: i64) {
    conn.execute(
        "INSERT INTO provider_lift_probes (kind, start_seq, answered_at)
         VALUES ('answer', ?1, ?2)",
        rusqlite::params![start_seq, answered_at],
    )
    .unwrap();
}

fn plant_raw_start(
    conn: &rusqlite::Connection,
    probe_sql: &str,
    run_sql: &str,
    cleared_through_sql: &str,
    started_at: i64,
) -> i64 {
    let sql = format!(
        "INSERT INTO provider_lift_probes
            (started_at, cleared_through_seq, provider, route, rounds, site,
             effect_id, run_id, probe, kind)
         VALUES (?1, {cleared_through_sql}, 'beta', 'cloud', 1, '',
                 'eff-1', {run_sql}, {probe_sql}, 'start')
         RETURNING seq"
    );
    conn.query_row(&sql, [started_at], |r| r.get(0)).unwrap()
}

fn plant_answered_probe(
    conn: &rusqlite::Connection,
    probe: &str,
    cleared_through_seq: i64,
    started_at: i64,
    answered_at: i64,
) {
    let start_seq = plant_raw_start(
        conn,
        &format!("'{probe}'"),
        "'run-a'",
        &cleared_through_seq.to_string(),
        started_at,
    );
    plant_answer(conn, start_seq, answered_at);
}

fn plant_raw_cooldown(
    conn: &rusqlite::Connection,
    run_id: &str,
    event_seq: i64,
    site_sql: &str,
    until: impl rusqlite::ToSql,
    reason_sql: &str,
    recorded_at: i64,
) {
    let sql = format!(
        "INSERT INTO provider_cooldowns
            (provider, route, rounds, recorded_at, until_at, reason, site, event_seq, run_id)
         VALUES ('beta', 'cloud', 1, ?1, ?2, {reason_sql}, {site_sql}, ?3, ?4)"
    );
    conn.execute(
        &sql,
        rusqlite::params![recorded_at, until, event_seq, run_id],
    )
    .unwrap();
}

fn assert_pass_and_claim_admit(
    fixture: &mut Fixture,
    file: &Path,
    room: &crate::admission::capacity::Room,
    at_time: OffsetDateTime,
) {
    let judged = judged_in(&fixture.store, file, at_time);
    assert!(judged[0].room.is_some(), "the pass admitted after clearing");
    assert_eq!(verdicts(judged), vec![Vec::<Reason>::new()]);
    assert!(
        claim_once(room, &mut fixture.store, at_time)
            .unwrap()
            .is_ok(),
        "the claim admitted after clearing"
    );
}

fn assert_pass_and_claim_queue_refusal(
    fixture: &mut Fixture,
    file: &Path,
    room: &crate::admission::capacity::Room,
    at_time: OffsetDateTime,
    label: &str,
    pred: impl Fn(&QueueRefusal) -> bool,
) {
    let probe = |_: &Path| Ok(PLENTY);
    let pass_err = pass_within_at(
        &fixture.store,
        &Host {
            file,
            temp: TEMP.as_ref(),
            free: &probe,
            machine: None,
        },
        at_time,
    )
    .unwrap_err();
    assert!(
        matches!(&pass_err, AdmissionError::Store(StoreError::Queue(r)) if pred(r)),
        "{label}: pass returned {pass_err:?}"
    );
    let claim_err = claim_once(room, &mut fixture.store, at_time).unwrap_err();
    assert!(
        matches!(&claim_err, AdmissionError::Store(StoreError::Queue(r)) if pred(r)),
        "{label}: claim returned {claim_err:?}"
    );
}

/// B's seq-1 row whose own end is T+1h, then A's probe start with snapshot 1
/// and its answer at T. At T+10m, both the pass (`Measure::room`) and the
/// claim admit.
#[test]
fn an_admission_and_a_claim_admit_after_an_answered_probe_clears_an_unexpired_row() {
    let (mut fixture, file, room) = room_with_held_beta("rate limited");
    let start = start_beta(&mut fixture.store, "probe-a", "cloud", 1, -5).unwrap();
    assert_eq!(start.cleared_through_seq, 1);
    fixture.store.answer_probe(start.id, base()).unwrap();

    assert_pass_and_claim_admit(&mut fixture, &file, &room, at(600));
}

/// A cool-down row recorded during or after the probe carries a higher `seq`
/// than the start's snapshot, so it is not cleared and still refuses both the
/// pass and the claim.
#[test]
fn a_row_recorded_during_or_after_the_probe_still_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_with_held_beta("before probe");
    let t = base();
    let end = at(3600);
    let check = at(600);

    let start = start_beta(&mut fixture.store, "probe-a", "cloud", 1, -5).unwrap();
    assert_eq!(start.cleared_through_seq, 1);

    refuse(
        &mut fixture.store,
        "run-c",
        &[row("beta", "cloud", end, "during probe")],
    );
    fixture.store.answer_probe(start.id, t).unwrap();

    let judged = judged_in(&fixture.store, &file, check);
    assert!(judged[0].room.is_none(), "the pass refused the later row");
    assert_eq!(
        verdicts(judged),
        vec![vec![cooling("beta", "cloud", end, "during probe")]]
    );

    match claim_once(&room, &mut fixture.store, check).unwrap() {
        Err(Unclaimed::Refused(reason)) => {
            assert_eq!(reason, cooling("beta", "cloud", end, "during probe"));
        }
        Err(stopped) => panic!("nothing asked the claim to stop: {stopped:?}"),
        Ok(claim) => panic!("the claim took {claim:?} over an uncleared cool-down"),
    }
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
    let cases = [
        ("text", "'x'"),
        ("real", "1.5"),
        ("negative", "-1"),
        ("above-max", "99"),
    ];

    for (label, snapshot_sql) in cases {
        let (mut fixture, file, room) = room_with_held_beta("before probe");
        let conn = open_db(&fixture);
        conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        let start_seq = plant_raw_start(
            &conn,
            "'probe-bad'",
            "'run-a'",
            snapshot_sql,
            (t - Duration::seconds(5)).unix_timestamp(),
        );
        conn.execute_batch("PRAGMA ignore_check_constraints = OFF;")
            .unwrap();
        plant_answer(&conn, start_seq, t.unix_timestamp());
        drop(conn);

        refuse(
            &mut fixture.store,
            "run-c",
            &[row("beta", "cloud", end, "after probe")],
        );

        let check_violated = label != "above-max";
        assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, check, label, |r| {
            match (check_violated, r) {
                (true, QueueRefusal::TableConstraint(v)) => {
                    v.table == "provider_lift_probes" && v.seq == Some(start_seq)
                }
                (false, QueueRefusal::LiftProbeSnapshot { seq }) => *seq == start_seq,
                _ => false,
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
    let (mut fixture, file, room, ev_planted, ev_a) = room_with_planted_runs();
    let t = base();
    let check = at(600);

    with_db(&fixture, |conn| {
        plant_raw_cooldown(
            conn,
            "run-planted",
            ev_planted,
            "''",
            i64::MAX,
            "'unreadable'",
            t.unix_timestamp(),
        );
    });

    let start_err = start_beta(&mut fixture.store, "probe-a", "cloud", 1, -5).unwrap_err();
    let StoreError::Queue(QueueRefusal::CooldownTime { seq: 1 }) = start_err else {
        panic!("start_probe must refuse an unreadable bound row: {start_err:?}");
    };

    let conn = open_db(&fixture);
    plant_raw_cooldown(
        &conn,
        "run-a",
        ev_a,
        "''",
        (t + Duration::seconds(60)).unix_timestamp(),
        "'valid-expired'",
        t.unix_timestamp(),
    );
    plant_answered_probe(
        &conn,
        "probe-a",
        1,
        (t - Duration::seconds(5)).unix_timestamp(),
        t.unix_timestamp(),
    );
    drop(conn);

    assert_pass_and_claim_queue_refusal(
        &mut fixture,
        &file,
        &room,
        check,
        "unreadable-covered",
        |r| matches!(r, QueueRefusal::CooldownTime { seq: 1 }),
    );
}

/// HIGH 1: a `'start'` row with a BLOB `probe` token refuses both the pass and
/// the claim by name (`TableConstraint`).
#[test]
fn a_blob_probe_token_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_with_held_beta("held");
    let t = base();

    let start_seq = with_db(&fixture, |conn| {
        conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        let seq = plant_raw_start(
            conn,
            "X'70726f6265'",
            "'run-a'",
            "1",
            (t - Duration::seconds(5)).unix_timestamp(),
        );
        plant_answer(conn, seq, t.unix_timestamp());
        conn.execute_batch("PRAGMA ignore_check_constraints = OFF;")
            .unwrap();
        seq
    });

    assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, at(600), "blob-probe", |r| {
        matches!(
            r,
            QueueRefusal::TableConstraint(v)
                if v.table == "provider_lift_probes" && v.seq == Some(start_seq)
        )
    });
}

/// HIGH 2: an `'answer'` whose `seq` precedes its start's refuses both the
/// pass and the claim by name (`TableConstraint`).
#[test]
fn an_answer_preceding_its_start_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_with_held_beta("held");
    let t = base();

    let conn = open_db(&fixture);
    conn.execute_batch(
        "PRAGMA ignore_check_constraints = ON;
         PRAGMA defer_foreign_keys = ON;
         BEGIN;",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO provider_lift_probes (seq, kind, start_seq, answered_at)
         VALUES (1, 'answer', 2, ?1)",
        [t.unix_timestamp()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO provider_lift_probes
            (seq, kind, probe, run_id, effect_id, site, rounds, provider, route,
             cleared_through_seq, started_at)
         VALUES (2, 'start', 'p-late', 'run-a', 'eff-1', '', 1, 'beta', 'cloud', 1, ?1)",
        [(t - Duration::seconds(5)).unix_timestamp()],
    )
    .unwrap();
    conn.execute_batch("COMMIT; PRAGMA ignore_check_constraints = OFF;")
        .unwrap();
    drop(conn);

    assert_pass_and_claim_queue_refusal(
        &mut fixture,
        &file,
        &room,
        at(600),
        "answer-before-start",
        |r| {
            matches!(
                r,
                QueueRefusal::TableConstraint(v)
                    if v.table == "provider_lift_probes" && v.seq == Some(1)
            )
        },
    );
}

/// HIGH 3: a planted start consuming a grant for another run/route refuses the
/// pass and the claim by name (`LiftProbeGrant { seq, lift }`).
#[test]
fn a_lifted_start_consuming_a_mismatched_grant_refuses_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_with_held_beta("held");
    let t = base();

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

    let conn = open_db(&fixture);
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
    plant_answer(&conn, start_seq, t.unix_timestamp());
    drop(conn);

    assert_pass_and_claim_queue_refusal(
        &mut fixture,
        &file,
        &room,
        at(600),
        "mismatched-grant",
        |r| matches!(r, QueueRefusal::LiftProbeGrant { seq, lift: got } if *seq == start_seq && *got == lift),
    );
}

/// HIGH 4: decreasing snapshots across starts refuse both the pass and the
/// claim by name (`LiftProbeSnapshot { seq }`).
#[test]
fn decreasing_probe_snapshots_refuse_the_pass_and_the_claim() {
    let (mut fixture, file, room) = room_with_held_beta("first");
    let t = base();

    let conn = open_db(&fixture);
    let s1 = plant_raw_start(
        &conn,
        "'p-1'",
        "'run-a'",
        "2",
        (t - Duration::seconds(10)).unix_timestamp(),
    );
    drop(conn);
    let s2 = start_beta(&mut fixture.store, "p-2", "cloud", 2, -5).unwrap();
    refuse(
        &mut fixture.store,
        "run-c",
        &[row("beta", "cloud", at(3600), "second")],
    );
    plant_answer(&open_db(&fixture), s1, t.unix_timestamp());

    assert_pass_and_claim_queue_refusal(
        &mut fixture,
        &file,
        &room,
        at(600),
        "decreasing-snapshot",
        |r| matches!(r, QueueRefusal::LiftProbeSnapshot { seq } if *seq == s2.id.0),
    );
}

/// Kind LOW and Shape LOW: INTEGER/BLOB `kind` and an `'answer'` carrying
/// `lift` or another start column refuse both the pass and the claim by name.
#[test]
fn bad_probe_kind_and_answer_shape_refuse_the_pass_and_the_claim() {
    let t = base();
    let drifted_cols = [
        ("seq", "INTEGER PRIMARY KEY"),
        ("kind", "BLOB"),
        ("probe", "TEXT"),
        ("lift", "INTEGER"),
        ("run_id", "TEXT"),
        ("effect_id", "TEXT"),
        ("site", "TEXT"),
        ("rounds", "INTEGER"),
        ("provider", "TEXT"),
        ("route", "TEXT"),
        ("cleared_through_seq", "INTEGER"),
        ("started_at", "INTEGER"),
        ("start_seq", "INTEGER"),
        ("answered_at", "INTEGER"),
    ]
    .iter()
    .map(|(col, ty)| format!("{col} {ty}"))
    .collect::<Vec<_>>()
    .join(", ");
    let drifted_ddl = format!(
        "DROP TABLE provider_lift_probes; CREATE TABLE provider_lift_probes ({drifted_cols});"
    );

    for (label, bad_kind) in [
        ("int-kind", Value::Integer(7)),
        ("blob-kind", Value::Blob(b"start".to_vec())),
    ] {
        let (mut fixture, file, room) = room_before_rows();
        let conn = open_db(&fixture);
        conn.execute_batch(&drifted_ddl).unwrap();
        conn.execute(
            "INSERT INTO provider_lift_probes (seq, kind, started_at) VALUES (7, ?1, ?2)",
            rusqlite::params![bad_kind, t.unix_timestamp()],
        )
        .unwrap();
        drop(conn);
        assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, at(600), label, |r| {
            matches!(
                r,
                QueueRefusal::TableSchema(d)
                    if d.table == "provider_lift_probes"
                        && d.drift == brokkr_store::SchemaDriftKind::Changed
            )
        });
    }

    for (label, sql_col, val) in [
        ("answer-with-lift", "lift", Value::Integer(1)),
        ("answer-with-probe", "probe", Value::Text("p-x".into())),
    ] {
        let (mut fixture, file, room) = room_before_rows();
        stopped_run(&mut fixture.store, "run-a");
        let start = start_beta(&mut fixture.store, "p-ok", "cloud", 1, -5).unwrap();
        let ans_seq: i64 = with_db(&fixture, |conn| {
            conn.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;")
                .unwrap();
            let seq = conn.query_row(
                &format!("INSERT INTO provider_lift_probes (kind, start_seq, answered_at, {sql_col}) VALUES ('answer', ?1, ?2, ?3) RETURNING seq"),
                rusqlite::params![start.id.0, t.unix_timestamp(), val],
                |r| r.get(0),
            ).unwrap();
            conn.execute_batch("PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;")
                .unwrap();
            seq
        });
        assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, at(600), label, |r| {
            let QueueRefusal::TableConstraint(v) = r else {
                return false;
            };
            v.table == "provider_lift_probes" && v.seq == Some(ans_seq)
        });
    }
}

/// D-C (HIGH 5 and cool-down LOW): REAL `until_at` of 99.5 read at 100 and
/// TEXT `until_at`, each covered by an answered probe (with a valid expired
/// seq 2 above it so the A1 snapshot bound succeeds) and each uncovered, refuse
/// both the pass and the claim as `TableConstraint(Check(UntilIsSeconds))`.
#[test]
fn real_and_text_cooldown_until_refuse_pass_and_claim_covered_and_uncovered() {
    let cases: [(&str, Value, bool); 4] = [
        ("real-uncovered", Value::Real(99.5), false),
        ("real-covered", Value::Real(99.5), true),
        ("text-uncovered", Value::Text("x".into()), false),
        ("text-covered", Value::Text("x".into()), true),
    ];
    let check = OffsetDateTime::from_unix_timestamp(100).unwrap();

    for (label, bad_until, covered) in cases {
        let (mut fixture, file, room, ev_planted, ev_a) = room_with_planted_runs();
        with_db(&fixture, |conn| {
            conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
                .unwrap();
            plant_raw_cooldown(
                conn,
                "run-planted",
                ev_planted,
                "''",
                bad_until,
                "'bad'",
                50,
            );
            conn.execute_batch("PRAGMA ignore_check_constraints = OFF;")
                .unwrap();
            if covered {
                plant_raw_cooldown(conn, "run-a", ev_a, "''", 90_i64, "'valid-expired'", 50);
                plant_answered_probe(conn, "probe-a", 1, 90, 95);
            }
        });

        assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, check, label, |r| {
            matches!(
                r,
                QueueRefusal::TableConstraint(v)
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
    let (mut fixture, file, room) = room_with_held_beta("first-cloud");
    let t = base();
    let end = at(3600);
    let s_cloud_low = start_beta(&mut fixture.store, "p-cloud-low", "cloud", 1, -30).unwrap();
    refuse(
        &mut fixture.store,
        "run-c",
        &[row("beta", "other", end, "first-other")],
    );
    let s_other = start_beta(&mut fixture.store, "p-other", "other", 1, -20).unwrap();
    refuse(
        &mut fixture.store,
        "run-d",
        &[row("beta", "cloud", end, "second-cloud")],
    );
    let s_cloud_high = start_beta(&mut fixture.store, "p-cloud-high", "cloud", 2, -10).unwrap();
    assert_eq!(s_cloud_low.cleared_through_seq, 1);
    assert_eq!(s_cloud_high.cleared_through_seq, 3);
    fixture
        .store
        .answer_probe(s_cloud_high.id, t - Duration::seconds(5))
        .unwrap();
    fixture
        .store
        .answer_probe(s_cloud_low.id, t - Duration::seconds(2))
        .unwrap();
    fixture.store.answer_probe(s_other.id, t).unwrap();

    assert_pass_and_claim_admit(&mut fixture, &file, &room, at(600));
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
            "PRAGMA foreign_keys = OFF;",
            "PRAGMA foreign_keys = ON;",
            "'p-ghost'",
            "'ghost'",
            true,
        ),
        (
            "nul-token",
            "PRAGMA ignore_check_constraints = ON;",
            "PRAGMA ignore_check_constraints = OFF;",
            "CAST(X'0070' AS TEXT)",
            "'run-a'",
            false,
        ),
    ];
    for (label, disable_pragma, enable_pragma, probe_sql, run_sql, is_fk) in cases {
        let (mut fixture, file, room) = room_with_held_beta("held");
        with_db(&fixture, |conn| {
            conn.execute_batch(disable_pragma).unwrap();
            let seq = plant_raw_start(
                conn,
                probe_sql,
                run_sql,
                "1",
                (t - Duration::seconds(5)).unix_timestamp(),
            );
            plant_answer(conn, seq, t.unix_timestamp());
            conn.execute_batch(enable_pragma).unwrap();
        });
        assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, at(600), label, |r| {
            matches!(
                r,
                QueueRefusal::TableConstraint(v)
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
        let conn = open_db(&fixture);
        conn.execute_batch(&format!(
            "PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON; {sql};
             PRAGMA ignore_check_constraints = OFF; PRAGMA foreign_keys = ON;"
        ))
        .unwrap();
        let want_seq = if label == "seq-zero" { 0 } else { 1 };
        plant_answered_probe(
            &conn,
            "p-1",
            want_seq.max(0),
            (t - Duration::seconds(5)).unix_timestamp(),
            t.unix_timestamp(),
        );
        drop(conn);
        assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, at(600), label, |r| {
            match &constraint {
                Some(c) => {
                    matches!(r, QueueRefusal::TableConstraint(v) if v.table == "provider_cooldowns" && v.constraint == *c && v.seq == Some(want_seq))
                }
                None => matches!(r, QueueRefusal::CooldownRow { seq } if *seq == want_seq),
            }
        });
    }

    for (label, ddl, want_drift) in [
        ("extra-trigger", "CREATE TRIGGER rogue BEFORE INSERT ON provider_lifts BEGIN SELECT 1; END;", brokkr_store::SchemaDriftKind::Extra),
        ("dropped-unique-idx", "PRAGMA writable_schema = ON; DELETE FROM sqlite_schema WHERE name = 'sqlite_autoindex_provider_lifts_1'; PRAGMA writable_schema = OFF;", brokkr_store::SchemaDriftKind::Missing),
    ] {
        let (mut fixture, file, room) = room_before_rows();
        open_db(&fixture).execute_batch(ddl).unwrap();
        assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, at(600), label, |r| {
            matches!(r, QueueRefusal::TableSchema(d) if d.table == "provider_lifts" && d.drift == want_drift)
        });
    }
}

/// C (UTF-8 MEDIUM): `CAST(X'FF' AS TEXT)` in a start token and in cool-down
/// site/reason — with CHECK clauses and foreign keys ON — refuses both the pass and
/// the claim by name and never panics.
#[test]
fn invalid_utf8_start_and_cooldown_refuse_pass_and_claim_without_panicking() {
    let t = base();
    let (mut fixture, file, room) = room_with_held_beta("held");
    let conn = open_db(&fixture);
    let seq = plant_raw_start(
        &conn,
        "CAST(X'FF' AS TEXT)",
        "'run-a'",
        "1",
        (t - Duration::seconds(5)).unix_timestamp(),
    );
    plant_answer(&conn, seq, t.unix_timestamp());
    drop(conn);
    assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, at(600), "utf8-start", |r| {
        matches!(r, QueueRefusal::LiftProbeRow { seq: 1 })
    });

    for (label, site_sql, reason_sql) in [
        ("utf8-site", "CAST(X'FF' AS TEXT)", "'why'"),
        ("utf8-reason", "''", "CAST(X'FF' AS TEXT)"),
    ] {
        let (mut fixture, file, room) = room_before_rows();
        let ev = stopped_run(&mut fixture.store, "run-b");
        let conn = open_db(&fixture);
        plant_raw_cooldown(
            &conn,
            "run-b",
            ev.seq as i64,
            site_sql,
            at(3600).unix_timestamp(),
            reason_sql,
            t.unix_timestamp(),
        );
        drop(conn);
        assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, at(600), label, |r| {
            matches!(r, QueueRefusal::CooldownRow { seq: 1 })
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

    let conn = open_db(&fixture);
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

    assert_pass_and_claim_queue_refusal(&mut fixture, &file, &room, at(60), "a1-repro", |r| {
        matches!(
            r,
            QueueRefusal::TableConstraint(v)
                if v.table == "provider_cooldowns"
                    && v.constraint == brokkr_store::TableConstraint::Check(brokkr_store::SchemaCheck::ReasonNamed)
                    && v.seq == Some(1000)
        )
    });
}
