//! Round-17 PostgreSQL route-fence regression and topology-refusal tests
//! (decision 0156, 2026-12-15 second ruling and security-hold fixes).

use std::time::Duration;

use brokkr_core::envelope::EventType;
use brokkr_store::ports::{
    CoordinationStore, DynJournal, EventLog, NewEvent, OffsetDateTime, ProjectionStore,
};
use brokkr_store::{QueueRefusal, StoreError, TopologyRefusal};
use serde_json::json;

use crate::test_support::{route_epoch_subject, sample_manifest, MockPgServer, MultiTargetProxy};
use crate::{PgConfig, PgError, PgEventLog, PgProjectionStore, PgStore};

fn r17_cfg(url: &str) -> PgConfig {
    let mut cfg = PgConfig::parse(url).unwrap();
    cfg.io_timeout = Duration::from_secs(2);
    cfg
}

fn r17_start(journal: &DynJournal, run_id: &str) {
    let mf = sample_manifest(run_id);
    let started = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": run_id, "manifest": mf}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-09T00:00:00Z",
    };
    journal.start_run(run_id, &mf, started).unwrap();
}

fn clear_epoch_row(srv: &MockPgServer, subject: &str) {
    let mut db = srv.db.lock().unwrap();
    let key = ("public".to_string(), subject.to_string());
    db.fence_epochs.remove(&key);
    db.fence_cooldown_until.remove(&key);
    db.fence_seeded.remove(&key);
}

fn r17_wait(provider: &str, route: &str, until: &str, ts: &'static str) -> NewEvent<'static> {
    NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "fx-r17",
            "error": "rate limited",
            "waits": [{
                "provider": provider,
                "route": route,
                "until": until,
                "words": "limited",
                "retry_after_seconds": 30,
                "seconds": 30,
                "rounds": 1
            }]
        }),
        causation_id: None,
        attempt_id: None,
        ts,
    }
}

fn r17_phase(phase: &str, ts: &'static str) -> NewEvent<'static> {
    NewEvent {
        event_type: EventType::PhaseEntered,
        payload: json!({"phase": phase}),
        causation_id: None,
        attempt_id: None,
        ts,
    }
}

#[test]
fn r17_one_event_log_per_coordination_store_refuses_mismatched_logs() {
    // 1. Multi-address High turned into refusal: event logs on A and B sharing coordination on C.
    let srv_a = MockPgServer::start();
    let srv_b = MockPgServer::start();
    let srv_c = MockPgServer::start();
    let cfg_a = r17_cfg(&srv_a.url());
    let cfg_b = r17_cfg(&srv_b.url());
    let cfg_c = r17_cfg(&srv_c.url());

    let _store_ac_1 = PgStore::connect_split(&cfg_a, &cfg_a, &cfg_c).unwrap();
    // Second store pointing to the SAME event log A and coordination C succeeds.
    let _store_ac_2 = PgStore::connect_split(&cfg_a, &cfg_a, &cfg_c).unwrap();
    // Store pointing to a DIFFERENT event log B with the same coordination C is refused.
    let err_bc = PgStore::connect_split(&cfg_b, &cfg_b, &cfg_c)
        .err()
        .expect("second event log B sharing coordination C must be refused");
    assert!(
        matches!(
            err_bc,
            PgError::UnsupportedTopology(TopologyRefusal::EventLogMismatch)
        ),
        "expected EventLogMismatch for (B, C) after (A, C), got: {err_bc:?}"
    );
    assert_eq!(err_bc.sqlstate(), None);
    assert!(matches!(
        err_bc.into_store_error(),
        StoreError::UnsupportedTopology(TopologyRefusal::EventLogMismatch)
    ));

    // Same refusal through a multi-address TCP proxy routing store 1 -> (A,A,C) and store 2 -> (B,B,C).
    let srv_c2 = MockPgServer::start();
    let proxy = MultiTargetProxy::start(vec![
        srv_a.port,
        srv_a.port,
        srv_c2.port,
        srv_b.port,
        srv_b.port,
        srv_c2.port,
    ]);
    let proxy_cfg = r17_cfg(&proxy.url());
    let _first = PgStore::connect(&proxy_cfg).unwrap();
    let second_err = PgStore::connect(&proxy_cfg)
        .err()
        .expect("multi-address second store routed to event log B must be refused");
    assert!(matches!(
        second_err,
        PgError::UnsupportedTopology(TopologyRefusal::EventLogMismatch)
    ));

    // 2. Different schemas on the same server sharing one coordination schema.
    let srv_same = MockPgServer::start();
    let cfg_s1 = r17_cfg(&format!("{}?search_path=s1", srv_same.url()));
    let cfg_s2 = r17_cfg(&format!("{}?search_path=s2", srv_same.url()));
    let cfg_sc = r17_cfg(&format!("{}?search_path=sc", srv_same.url()));
    let _s1c = PgStore::connect_split(&cfg_s1, &cfg_s1, &cfg_sc).unwrap();
    let err_s2c = PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_sc)
        .err()
        .expect("second schema s2 sharing coordination sc must be refused");
    assert!(matches!(
        err_s2c,
        PgError::UnsupportedTopology(TopologyRefusal::EventLogMismatch)
    ));

    // 3. Different database names on the same server sharing one coordination schema.
    let srv_db = MockPgServer::start();
    let base_url = format!("postgres://brokkr:pw@127.0.0.1:{}", srv_db.port);
    let cfg_db1 = r17_cfg(&format!("{base_url}/db_one?search_path=ev"));
    let cfg_db2 = r17_cfg(&format!("{base_url}/db_two?search_path=ev"));
    let cfg_dbc = r17_cfg(&format!("{base_url}/db_coord?search_path=co"));
    let _db1c = PgStore::connect_split(&cfg_db1, &cfg_db1, &cfg_dbc).unwrap();
    let err_db2c = PgStore::connect_split(&cfg_db2, &cfg_db2, &cfg_dbc)
        .err()
        .expect("second database db_two sharing coordination must be refused");
    assert!(matches!(
        err_db2c,
        PgError::UnsupportedTopology(TopologyRefusal::EventLogMismatch)
    ));

    // 4. Cloned event log with copied binding token still refused when same_live_server differs.
    let srv_orig = MockPgServer::start();
    let srv_clone = MockPgServer::start();
    let cfg_orig = r17_cfg(&srv_orig.url());
    let cfg_clone = r17_cfg(&srv_clone.url());
    let _orig = PgStore::connect(&cfg_orig).unwrap();
    {
        let orig_tokens = srv_orig.db.lock().unwrap().event_log_bindings.clone();
        srv_clone.db.lock().unwrap().event_log_bindings = orig_tokens;
    }
    let err_clone = PgStore::connect_split(&cfg_clone, &cfg_clone, &cfg_orig)
        .err()
        .expect("cloned server cannot reuse colocated coordination binding");
    assert!(matches!(
        err_clone,
        PgError::UnsupportedTopology(TopologyRefusal::EventLogMismatch)
    ));
}

#[test]
fn r17_pre_epoch_waits_seed_regardless_of_who_created_epoch_row() {
    let srv_a = MockPgServer::start();
    let srv_b = MockPgServer::start();
    let cfg_a = r17_cfg(&srv_a.url());
    let cfg_b = r17_cfg(&srv_b.url());

    // 1. Adversarial member's exact reproduction: pre-epoch W1 (until 2027-01-16) plus
    // unfenced W2 (until 2026-12-10T00:00:30Z) before first prepare at 2026-12-10T01:00:00Z.
    let unified_a = PgStore::connect(&cfg_a).unwrap().into_dyn_journal();
    r17_start(&unified_a, "run-adv-w1");
    unified_a
        .append_event(
            "run-adv-w1",
            r17_wait(
                "gemini",
                "generate",
                "2027-01-16T00:00:00Z",
                "2026-12-10T00:00:01Z",
            ),
        )
        .unwrap();
    let subj_g = route_epoch_subject("gemini", "generate");
    clear_epoch_row(&srv_a, &subj_g);

    let split = PgStore::connect_split(&cfg_a, &cfg_a, &cfg_b)
        .unwrap()
        .into_dyn_journal();
    r17_start(&split, "run-adv-w2");
    split
        .append_event(
            "run-adv-w2",
            r17_wait(
                "gemini",
                "generate",
                "2026-12-10T00:00:30Z",
                "2026-12-10T00:00:02Z",
            ),
        )
        .unwrap();
    r17_start(&split, "run-adv-p");
    let at_0100 = OffsetDateTime::from_unix_timestamp(1_796_864_400).unwrap();
    let held_adv = split
        .append_clear_fenced("run-adv-p", &[("gemini", "generate")], at_0100, &mut || {
            split.append_event(
                "run-adv-p",
                r17_phase("must-not-land", "2026-12-10T01:00:01Z"),
            )
        })
        .unwrap_err();
    assert!(
        matches!(
            &held_adv,
            StoreError::Queue(QueueRefusal::StartHeld(h))
                if h.provider == "gemini" && h.route == "generate"
        ),
        "adversarial W1+W2 reproduction must refuse StartHeld, got: {held_adv:?}"
    );
    assert_eq!(split.head("run-adv-p").unwrap().0, 1);
}

#[test]
fn r17_cooldown_writer_created_epoch_row_still_seeds() {
    let srv_a = MockPgServer::start();
    let cfg_a = r17_cfg(&srv_a.url());
    let at_0100 = OffsetDateTime::from_unix_timestamp(1_796_864_400).unwrap();
    let unified_cd = PgStore::connect(&cfg_a).unwrap().into_dyn_journal();
    r17_start(&unified_cd, "run-cd-w1");
    let w_cd = unified_cd
        .append_event(
            "run-cd-w1",
            r17_wait(
                "openai",
                "responses",
                "2027-01-16T00:00:00Z",
                "2026-12-10T00:00:01Z",
            ),
        )
        .unwrap();
    let subj_o = route_epoch_subject("openai", "responses");
    clear_epoch_row(&srv_a, &subj_o);
    // Separate cooldown writer on a split store targeting an unrelated expired wait
    // (or bumping via apply_cooldowns on a fresh coordination store C) creates the epoch row on A.
    let srv_c = MockPgServer::start();
    let cfg_c = r17_cfg(&srv_c.url());
    let split_cd = PgStore::connect_split(&cfg_a, &cfg_a, &cfg_c).unwrap();
    let expired_o = unified_cd
        .append_event(
            "run-cd-w1",
            r17_wait(
                "openai",
                "responses",
                "2026-12-09T23:59:30Z",
                "2026-12-09T23:59:00Z",
            ),
        )
        .unwrap();
    // Remove row again so ONLY apply_cooldowns link bump creates it.
    clear_epoch_row(&srv_a, &subj_o);
    assert_eq!(
        split_cd
            .apply_cooldowns("run-cd-w1", std::slice::from_ref(&expired_o))
            .unwrap(),
        1
    );
    let _ = w_cd;
    let split_cd_j = split_cd.into_dyn_journal();
    r17_start(&split_cd_j, "run-cd-p");
    let held_cd = split_cd_j
        .append_clear_fenced("run-cd-p", &[("openai", "responses")], at_0100, &mut || {
            split_cd_j.append_event(
                "run-cd-p",
                r17_phase("must-not-land", "2026-12-10T01:00:01Z"),
            )
        })
        .unwrap_err();
    assert!(
        matches!(
            &held_cd,
            StoreError::Queue(QueueRefusal::StartHeld(h))
                if h.provider == "openai" && h.route == "responses"
        ),
        "cooldown-writer-created epoch row must still seed historical wait, got: {held_cd:?}"
    );
    assert_eq!(split_cd_j.head("run-cd-p").unwrap().0, 1);
}

#[test]
fn r17_round15_v5_zero_cooldown_row_migrates_and_seeds() {
    let at_0100 = OffsetDateTime::from_unix_timestamp(1_796_864_400).unwrap();
    let srv_v5 = MockPgServer::start();
    let srv_v5_coord = MockPgServer::start();
    let cfg_v5 = r17_cfg(&srv_v5.url());
    let cfg_v5_coord = r17_cfg(&srv_v5_coord.url());
    let log_v5 = PgEventLog::connect(&cfg_v5).unwrap();
    let mf = sample_manifest("run-r15");
    let e1 = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "run-r15", "manifest": mf}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-09T00:00:00Z",
    }
    .seal(
        "run-r15",
        1,
        "ev-r15-1".into(),
        brokkr_core::canonical::ZERO_HASH,
    );
    let e2 = r17_wait(
        "anthropic",
        "messages",
        "2027-01-16T00:00:00Z",
        "2026-12-10T00:00:01Z",
    )
    .seal("run-r15", 2, "ev-r15-2".into(), &e1.event_hash);
    log_v5
        .create_run_with_events("run-r15", &mf, &[e1, e2])
        .unwrap();
    let subj_a = route_epoch_subject("anthropic", "messages");
    {
        let mut db = srv_v5.db.lock().unwrap();
        // Simulate round-15 v5 database state: schema version 5, NOT NULL cooldown_until=0, no seeded column/check.
        db.schema_meta.insert("event_log".into(), 5);
        db.override_column_meta.insert(
            ("brokkr_fence_epochs".into(), "cooldown_until".into()),
            ("bigint".into(), "NO".into()),
        );
        db.omit_columns
            .insert(("brokkr_fence_epochs".into(), "seeded".into()));
        db.omit_checks.insert((
            "brokkr_fence_epochs".into(),
            "brokkr_fence_seeded_bool_chk".into(),
        ));
        let key = ("public".to_string(), subj_a.clone());
        db.fence_epochs.insert(key.clone(), 1);
        db.fence_cooldown_until.insert(key.clone(), Some(0));
        db.fence_seeded.insert(key, false);
    }
    let split_v6 = PgStore::connect_split(&cfg_v5, &cfg_v5, &cfg_v5_coord)
        .unwrap()
        .into_dyn_journal();
    assert_eq!(
        srv_v5.db.lock().unwrap().schema_meta.get("event_log"),
        Some(&crate::schema::CURRENT_SCHEMA_VERSION)
    );
    assert_eq!(
        srv_v5
            .db
            .lock()
            .unwrap()
            .fence_cooldown_until
            .get(&("public".to_string(), subj_a)),
        Some(&None),
        "v5->v6 migration must convert legacy 0 sentinel to SQL NULL"
    );
    r17_start(&split_v6, "run-r15-check");
    let held_r15 = split_v6
        .append_clear_fenced(
            "run-r15-check",
            &[("anthropic", "messages")],
            at_0100,
            &mut || {
                split_v6.append_event(
                    "run-r15-check",
                    r17_phase("must-not-land", "2026-12-10T01:00:01Z"),
                )
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            &held_r15,
            StoreError::Queue(QueueRefusal::StartHeld(h))
                if h.provider == "anthropic" && h.route == "messages"
        ),
        "round-15 cooldown_until=0 row must seed after v6 upgrade and refuse StartHeld, got: {held_r15:?}"
    );
    assert_eq!(split_v6.head("run-r15-check").unwrap().0, 1);
}

#[test]
fn r17_negative_and_zero_unix_epoch_cooldowns_hold_and_seed() {
    let srv_ev = MockPgServer::start();
    let srv_co = MockPgServer::start();
    let cfg_ev = r17_cfg(&srv_ev.url());
    let cfg_co = r17_cfg(&srv_co.url());

    let split = PgStore::connect_split(&cfg_ev, &cfg_ev, &cfg_co)
        .unwrap()
        .into_dyn_journal();
    r17_start(&split, "run-1969");

    // Commit wait at 1969-12-31T23:59:55Z (-5) with end at 1969-12-31T23:59:59Z (-1).
    split
        .append_event(
            "run-1969",
            r17_wait(
                "openai",
                "responses",
                "1969-12-31T23:59:59Z",
                "1969-12-31T23:59:55Z",
            ),
        )
        .unwrap();

    // Clear-check twice at 1969-12-31T23:59:58Z (-2): first seeds, second reads stored
    // negative cooldown_until directly via decode_epoch_state; both MUST refuse StartHeld.
    let at_minus_2 = OffsetDateTime::from_unix_timestamp(-2).unwrap();
    for attempt in 0..2 {
        let held = split
            .append_clear_fenced(
                "run-1969",
                &[("openai", "responses")],
                at_minus_2,
                &mut || {
                    split.append_event("run-1969", r17_phase("stale-1969", "1969-12-31T23:59:58Z"))
                },
            )
            .unwrap_err();
        assert!(
            matches!(
                &held,
                StoreError::Queue(QueueRefusal::StartHeld(h))
                    if h.provider == "openai" && h.route == "responses"
            ),
            "attempt {attempt}: active 1969-12-31 wait must refuse StartHeld at -2, got: {held:?}"
        );
    }
    assert_eq!(split.head("run-1969").unwrap().0, 2);

    // Pre-epoch seeding of a negative-timestamp wait also preserves the hold.
    let subj = route_epoch_subject("openai", "responses");
    clear_epoch_row(&srv_ev, &subj);
    let held_seeded = split
        .append_clear_fenced(
            "run-1969",
            &[("openai", "responses")],
            at_minus_2,
            &mut || unreachable!("seeded negative wait must refuse StartHeld"),
        )
        .unwrap_err();
    assert!(matches!(
        &held_seeded,
        StoreError::Queue(QueueRefusal::StartHeld(h))
            if h.provider == "openai" && h.route == "responses"
    ));

    // At 1969-12-31T23:59:59Z (-1), cooldown has expired -> append succeeds.
    let at_minus_1 = OffsetDateTime::from_unix_timestamp(-1).unwrap();
    let ok = split
        .append_clear_fenced(
            "run-1969",
            &[("openai", "responses")],
            at_minus_1,
            &mut || {
                split.append_event(
                    "run-1969",
                    r17_phase("clear-at-minus-1", "1969-12-31T23:59:59Z"),
                )
            },
        )
        .unwrap();
    assert_eq!(ok.seq, 3);

    assert_epoch_zero_and_null_negative_clear(&split, at_minus_2, at_minus_1);
}

fn r17_empty_waits(effect_id: &str) -> NewEvent<'static> {
    NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({ "effect_id": effect_id, "error": "bad waits", "waits": [] }),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:02Z",
    }
}

fn assert_epoch_zero_and_null_negative_clear(
    split: &DynJournal,
    at_minus_2: OffsetDateTime,
    at_minus_1: OffsetDateTime,
) {
    // Wait ending at exact Unix epoch 0 (1970-01-01T00:00:00Z) also holds at -1.
    split
        .append_event(
            "run-1969",
            r17_wait(
                "anthropic",
                "messages",
                "1970-01-01T00:00:00Z",
                "1969-12-31T23:59:55Z",
            ),
        )
        .unwrap();
    let held_zero = split
        .append_clear_fenced(
            "run-1969",
            &[("anthropic", "messages")],
            at_minus_1,
            &mut || unreachable!("wait ending at Unix epoch 0 must hold at -1"),
        )
        .unwrap_err();
    assert!(matches!(
        &held_zero,
        StoreError::Queue(QueueRefusal::StartHeld(h))
            if h.provider == "anthropic" && h.route == "messages"
    ));

    // Empty (SQL NULL) marker on a fresh route is clear at a negative timestamp.
    let ok_null = split
        .append_clear_fenced("run-1969", &[("fresh", "route")], at_minus_2, &mut || {
            split.append_event("run-1969", r17_phase("null-clear", "1969-12-31T23:59:58Z"))
        })
        .unwrap();
    assert_eq!(ok_null.seq, 5);
}

#[test]
fn r17_split_path_projection_checks_store_identity() {
    let srv = MockPgServer::start();
    let cfg_s1 = r17_cfg(&format!("{}?search_path=s1", srv.url()));
    let cfg_s2 = r17_cfg(&format!("{}?search_path=s2", srv.url()));
    let split_store = PgStore::connect_split(&cfg_s2, &cfg_s2, &cfg_s1).unwrap();
    let foreign_proj = PgProjectionStore::connect(&cfg_s2).unwrap();

    let mf = sample_manifest("run-split-proj");
    let started = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "run-split-proj", "manifest": mf}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:00Z",
    }
    .seal(
        "run-split-proj",
        1,
        "ev-sp-1".into(),
        brokkr_core::canonical::ZERO_HASH,
    );
    split_store
        .create_run_with_events("run-split-proj", &mf, std::slice::from_ref(&started))
        .unwrap();
    let phase = r17_phase("after-split", "2026-12-10T00:00:01Z").seal(
        "run-split-proj",
        2,
        "ev-sp-2".into(),
        &started.event_hash,
    );
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();

    let err = split_store
        .append_clear_fenced(
            "run-split-proj",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                split_store.append_envelopes(
                    "run-split-proj",
                    (1, &started.event_hash),
                    std::slice::from_ref(&phase),
                )?;
                let proj_err = foreign_proj
                    .apply_envelopes("run-split-proj", Some(&mf), std::slice::from_ref(&phase))
                    .unwrap_err();
                assert!(
                    matches!(
                        proj_err,
                        StoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles)
                    ),
                    "foreign PgProjectionStore after split event commit must refuse MixedStoreHandles, got: {proj_err:?}"
                );
                Err(proj_err)
            },
        )
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::FencedAppendLanded { envelope, source }
            if envelope.event_hash == phase.event_hash
            && matches!(*source, StoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles))
    ));
}

#[test]
fn r17_same_schema_split_role_cooldown_writer_bumps_once_without_self_wait() {
    let srv = MockPgServer::start();
    let base = format!("127.0.0.1:{}/brokkr", srv.port);
    let cfg_ev = r17_cfg(&format!("postgres://role_ev:pw@{base}"));
    let cfg_co = r17_cfg(&format!("postgres://role_co:pw@{base}"));
    let store = PgStore::connect_split(&cfg_ev, &cfg_ev, &cfg_co).unwrap();

    let mf = sample_manifest("run-sr-cd");
    let started = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "run-sr-cd", "manifest": mf}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:00Z",
    }
    .seal(
        "run-sr-cd",
        1,
        "ev-sr-1".into(),
        brokkr_core::canonical::ZERO_HASH,
    );
    let wait = r17_wait(
        "openai",
        "responses",
        "2027-01-16T00:00:00Z",
        "2026-12-10T00:00:01Z",
    )
    .seal("run-sr-cd", 2, "ev-sr-2".into(), &started.event_hash);
    store
        .create_run_with_events("run-sr-cd", &mf, &[started, wait.clone()])
        .unwrap();

    let subj = route_epoch_subject("openai", "responses");
    let before = srv
        .db
        .lock()
        .unwrap()
        .fence_epochs
        .get(&("public".to_string(), subj.clone()))
        .copied()
        .unwrap_or(0);
    assert_eq!(
        store
            .apply_cooldowns("run-sr-cd", std::slice::from_ref(&wait))
            .unwrap(),
        1
    );
    let after = srv
        .db
        .lock()
        .unwrap()
        .fence_epochs
        .get(&("public".to_string(), subj))
        .copied()
        .unwrap_or(0);
    assert_eq!(after, before + 1);
}

#[test]
fn r17_nested_call_on_same_pg_store_refuses_without_mutex_deadlock() {
    let srv = MockPgServer::start();
    let cfg = r17_cfg(&srv.url());
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();

    let store = PgStore::connect(&cfg).unwrap();
    let err = store
        .append_clear_fenced(
            "run-nest-same",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                store.append_clear_fenced(
                    "run-nest-same",
                    &[("anthropic", "messages")],
                    now,
                    &mut |_, _| Ok(Vec::new()),
                    &mut || unreachable!("nested callback on same PgStore must not run"),
                )
            },
        )
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::UnsupportedTopology(TopologyRefusal::NestedRouteFence)
    ));

    let journal = store.into_dyn_journal();
    let err_j = journal
        .append_clear_fenced(
            "run-nest-same",
            &[("openai", "responses")],
            now,
            &mut || {
                journal.append_clear_fenced(
                    "run-nest-same",
                    &[("anthropic", "messages")],
                    now,
                    &mut || unreachable!("nested callback on same DynJournal must not run"),
                )
            },
        )
        .unwrap_err();
    assert!(matches!(
        err_j,
        StoreError::UnsupportedTopology(TopologyRefusal::NestedRouteFence)
    ));
}

#[test]
fn r17_shared_and_split_fence_accept_own_epoch_bump() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();

    // 1. Shared fence: expired X wait then phase append in one callback both commit.
    let srv = MockPgServer::start();
    let cfg = r17_cfg(&srv.url());
    let shared_j = PgStore::connect(&cfg).unwrap().into_dyn_journal();
    r17_start(&shared_j, "run-self-bump");
    let landed = shared_j
        .append_clear_fenced(
            "run-self-bump",
            &[("openai", "responses")],
            now,
            &mut || {
                let w = shared_j.append_event(
                    "run-self-bump",
                    r17_wait(
                        "openai",
                        "responses",
                        "2026-12-09T23:59:30Z",
                        "2026-12-09T23:59:00Z",
                    ),
                )?;
                assert_eq!(w.seq, 2);
                shared_j.append_event(
                    "run-self-bump",
                    r17_phase("after-own-expired-wait", "2026-12-10T00:00:01Z"),
                )
            },
        )
        .unwrap();
    assert_eq!(landed.seq, 3);
    assert_eq!(shared_j.head("run-self-bump").unwrap().0, 3);

    // Active X wait followed by a second append in the same shared callback still refuses StartHeld.
    r17_start(&shared_j, "run-self-active");
    let held_active = shared_j
        .append_clear_fenced(
            "run-self-active",
            &[("openai", "responses")],
            now,
            &mut || {
                let _ = shared_j.append_event(
                    "run-self-active",
                    r17_wait(
                        "openai",
                        "responses",
                        "2027-01-16T00:00:00Z",
                        "2026-12-10T00:00:01Z",
                    ),
                )?;
                shared_j.append_event(
                    "run-self-active",
                    r17_phase("must-refuse-start-held", "2026-12-10T00:00:02Z"),
                )
            },
        )
        .unwrap_err();
    assert!(matches!(
        &held_active,
        StoreError::Queue(QueueRefusal::StartHeld(h))
            if h.provider == "openai" && h.route == "responses"
    ));
    assert_eq!(shared_j.head("run-self-active").unwrap().0, 1);
}

#[test]
fn r17_malformed_wait_inside_shared_and_split_fence_poisons() {
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let srv = MockPgServer::start();
    let shared_j = PgStore::connect(&r17_cfg(&srv.url()))
        .unwrap()
        .into_dyn_journal();
    r17_start(&shared_j, "run-poison-wait");
    let poison_err = shared_j
        .append_clear_fenced(
            "run-poison-wait",
            &[("anthropic", "messages")],
            now,
            &mut || {
                let good = shared_j.append_event(
                    "run-poison-wait",
                    r17_phase("phase-before-bad-wait", "2026-12-10T00:00:01Z"),
                )?;
                let bad_err = shared_j
                    .append_event("run-poison-wait", r17_empty_waits("fx-bad"))
                    .unwrap_err();
                assert!(
                    matches!(bad_err, StoreError::ProviderWait(_)),
                    "expected ProviderWait for empty waits array, got: {bad_err:?}"
                );
                Ok(good)
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            &poison_err,
            StoreError::Io(io) if io.get_ref().and_then(|e| e.downcast_ref::<PgError>()).is_some_and(|e| matches!(e, PgError::TransactionAborted))
        ),
        "caught ProviderWait must poison shared fence and abort commit, got: {poison_err:?}"
    );
    assert_eq!(shared_j.head("run-poison-wait").unwrap().0, 1);

    // 3. Split fence: expired X wait then phase append both commit; malformed wait refuses.
    let srv_s1 = MockPgServer::start();
    let srv_s2 = MockPgServer::start();
    let split_j = PgStore::connect_split(
        &r17_cfg(&srv_s2.url()),
        &r17_cfg(&srv_s2.url()),
        &r17_cfg(&srv_s1.url()),
    )
    .unwrap()
    .into_dyn_journal();
    r17_start(&split_j, "run-split-self");
    let split_ok = split_j
        .append_clear_fenced(
            "run-split-self",
            &[("openai", "responses")],
            now,
            &mut || {
                let w = split_j.append_event(
                    "run-split-self",
                    r17_wait(
                        "openai",
                        "responses",
                        "2026-12-09T23:59:30Z",
                        "2026-12-09T23:59:00Z",
                    ),
                )?;
                assert_eq!(w.seq, 2);
                split_j.append_event(
                    "run-split-self",
                    r17_phase("split-after-own-wait", "2026-12-10T00:00:01Z"),
                )
            },
        )
        .unwrap();
    assert_eq!(split_ok.seq, 3);

    let split_bad = split_j
        .append_clear_fenced(
            "run-split-self",
            &[("openai", "responses")],
            now,
            &mut || split_j.append_event("run-split-self", r17_empty_waits("fx-bad-split")),
        )
        .unwrap_err();
    assert!(matches!(split_bad, StoreError::ProviderWait(_)));
}

fn deny_index_ddl(srv: &MockPgServer, sql: &str) {
    srv.db.lock().unwrap().on_query = Some((
        sql.into(),
        std::sync::Arc::new(|db| {
            db.denied_ddl_roles.insert("brokkr".into());
        }),
    ));
}

#[test]
fn writer_fallback_refuses_raw_claim_lease_index() {
    let srv = MockPgServer::start();
    let cfg = srv.config();
    PgStore::connect(&cfg).unwrap();
    deny_index_ddl(
        &srv,
        "CREATE INDEX IF NOT EXISTS brokkr_runs_claim_lease_idx ON brokkr_runs (md5(claim_lease)) WHERE claim_lease IS NOT NULL",
    );
    PgStore::connect(&cfg).unwrap();

    let key = ("public".into(), "brokkr_runs_claim_lease_idx".into());
    for columns in ["(claim_lease)", "(md5(claim_lease)) INCLUDE (claim_lease)"] {
        let def = format!("CREATE INDEX brokkr_runs_claim_lease_idx ON public.brokkr_runs USING btree {columns} WHERE (claim_lease IS NOT NULL)");
        srv.db.lock().unwrap().index_defs.insert(key.clone(), def);
        deny_index_ddl(
            &srv,
            r#"DROP INDEX IF EXISTS "public"."brokkr_runs_claim_lease_idx""#,
        );
        assert!(
            matches!(
                PgStore::connect(&cfg),
                Err(PgError::IncompatibleSchema(msg)) if msg == "index 'brokkr_runs_claim_lease_idx' needs recreation"
            ),
            "{columns}"
        );
    }
}

#[test]
fn r17_writer_fallback_refuses_missing_table_spec_index() {
    let srv = MockPgServer::start();
    let admin_cfg = r17_cfg(&srv.url());
    let _init = PgStore::connect(&admin_cfg).unwrap();

    let dml_url = format!("postgres://dml_role:pw@127.0.0.1:{}/brokkr", srv.port);
    let dml_cfg = r17_cfg(&dml_url);
    srv.db
        .lock()
        .unwrap()
        .denied_ddl_roles
        .insert("dml_role".into());

    let _ok = PgStore::connect(&dml_cfg).unwrap();

    for missing in [
        "brokkr_provider_cooldowns_until_idx",
        "brokkr_queue_entries_dispatch_idx",
    ] {
        let removed = srv
            .db
            .lock()
            .unwrap()
            .index_defs
            .remove(&("public".to_string(), missing.to_string()))
            .expect("index installed by init_schema_tx");
        let err = PgStore::connect(&dml_cfg)
            .err()
            .expect("missing TableSpec index must fail writer fallback");
        assert!(
            matches!(&err, PgError::IncompatibleSchema(msg) if msg.contains(missing)),
            "expected IncompatibleSchema naming '{missing}', got: {err:?}"
        );
        srv.db
            .lock()
            .unwrap()
            .index_defs
            .insert(("public".to_string(), missing.to_string()), removed);
    }
}

#[test]
fn r17_multi_wait_batch_merges_valid_and_expired_windows_and_seeds() {
    let srv_ev = MockPgServer::start();
    let srv_co = MockPgServer::start();
    let split = PgStore::connect_split(
        &r17_cfg(&srv_ev.url()),
        &r17_cfg(&srv_ev.url()),
        &r17_cfg(&srv_co.url()),
    )
    .unwrap()
    .into_dyn_journal();
    r17_start(&split, "run-multi-wait");

    // One event carrying four waits for the same route (expired, negative, higher, expired)
    // plus an unrelated route, exercising every branch of prepared_subject_cooldowns and seeding.
    split
        .append_event(
            "run-multi-wait",
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "fx-mw",
                    "error": "rate limited",
                    "waits": [
                        {
                            "provider": "openai",
                            "route": "responses",
                            "until": "1969-12-31T23:59:50Z",
                            "words": "expired-first",
                            "retry_after_seconds": 5,
                            "seconds": 5,
                            "rounds": 1
                        },
                        {
                            "provider": "openai",
                            "route": "responses",
                            "until": "1969-12-31T23:59:59Z",
                            "words": "neg-valid",
                            "retry_after_seconds": 4,
                            "seconds": 4,
                            "rounds": 2
                        },
                        {
                            "provider": "openai",
                            "route": "responses",
                            "until": "1970-01-01T00:00:05Z",
                            "words": "pos-higher",
                            "retry_after_seconds": 10,
                            "seconds": 10,
                            "rounds": 3
                        },
                        {
                            "provider": "openai",
                            "route": "responses",
                            "until": "1969-12-31T23:59:50Z",
                            "words": "expired-last",
                            "retry_after_seconds": 5,
                            "seconds": 5,
                            "rounds": 4
                        },
                        {
                            "provider": "other",
                            "route": "ignored",
                            "until": "1969-12-31T23:59:50Z",
                            "words": "unrelated-expired",
                            "retry_after_seconds": 5,
                            "seconds": 5,
                            "rounds": 5
                        }
                    ]
                }),
                causation_id: None,
                attempt_id: None,
                ts: "1969-12-31T23:59:55Z",
            },
        )
        .unwrap();

    let subj = route_epoch_subject("openai", "responses");
    clear_epoch_row(&srv_ev, &subj);
    let at_epoch = OffsetDateTime::from_unix_timestamp(0).unwrap();
    let held = split
        .append_clear_fenced(
            "run-multi-wait",
            &[("openai", "responses")],
            at_epoch,
            &mut || unreachable!("max valid wait (epoch + 5) must hold at epoch 0"),
        )
        .unwrap_err();
    assert!(matches!(
        &held,
        StoreError::Queue(QueueRefusal::StartHeld(h))
            if h.provider == "openai" && h.route == "responses"
    ));
}
