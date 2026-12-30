//! Unit tests covering every [`EngineStore`] and [`JournalFence`] path on
//! decoupled ports (`fs:` and remote `local_path: None`).

use std::path::Path;

use crate::engine::EngineError;
use crate::run_lock::RunLockError;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::summary::Account;
use brokkr_store::ports::{
    DynJournal, FsEventLog, ProbeHolds, SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store::{
    CooldownAggregate, CooldownRound, Cooling, Landed, ProbeHold, QueueRefusal, RoundAppend, Rows,
    SeatRecordError, Store, StoreError,
};
use serde_json::{json, Value};
use time::OffsetDateTime;

use super::{AppendAsk, EngineStore, FencedAppendAsk};

fn open_fs_store(dir: &Path, local: bool) -> EngineStore {
    let log = FsEventLog::open(dir.join("runs")).unwrap();
    let proj = SqliteProjectionStore::open(dir.join("index.db")).unwrap();
    let coord = SqliteCoordinationStore::open(dir.join("queue.db")).unwrap();
    let journal: DynJournal =
        DynJournal::new(Box::new(log), Box::new(proj), Box::new(coord)).unwrap();
    EngineStore::ports(journal, local.then(|| dir.to_path_buf()))
}

fn manifest(feature: &str) -> Value {
    json!({
        "engine": env!("CARGO_PKG_VERSION"),
        "feature": feature,
        "recipe": "test",
        "bundle_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
    })
}

fn start_port_run(store: &mut EngineStore, run_id: &str, feature: &str) -> Value {
    let m = manifest(feature);
    store
        .start_run(
            run_id,
            feature,
            "test",
            &m,
            json!({"feature": feature, "manifest": m}),
            None,
        )
        .unwrap();
    m
}

fn enter_work_phase(store: &mut EngineStore, run_id: &str, cause: &str) -> EventEnvelope {
    store
        .append_checked(AppendAsk {
            run_id,
            expected_head: None,
            event_type: EventType::PhaseEntered,
            payload: json!({"phase": "work"}),
            causation_id: Some(cause),
            attempt_id: None,
        })
        .unwrap()
}

fn sonnet_cooling(until: OffsetDateTime) -> [Cooling; 1] {
    [Cooling {
        site: String::new(),
        provider: "anthropic".into(),
        route: "sonnet".into(),
        until_at: until,
        reason: "429".into(),
        retry_after_seconds: None,
        rounds: 1,
        held: None,
    }]
}

fn rate_limit_payload(route: &str, until: OffsetDateTime) -> serde_json::Value {
    let until_s = super::format_rfc3339(until);
    json!({
        "effect_id": "eff-1",
        "attempt_id": "att-1",
        "error": "rate limited",
        "waits": [{
            "provider": "anthropic",
            "route": route,
            "words": "429",
            "seconds": 600,
            "until": until_s,
            "rounds": 1
        }]
    })
}

fn append_rate_limit_failed(
    store: &mut EngineStore,
    run_id: &str,
    prev: &EventEnvelope,
    payload: &serde_json::Value,
    cooling: &[Cooling],
) -> Landed {
    store
        .append_fenced(&FencedAppendAsk {
            run_id,
            expected_head: Some((prev.seq, &prev.event_hash)),
            event_type: EventType::EffectFailed,
            payload,
            causation_id: Some(&prev.event_id),
            attempt_id: Some("att-1"),
            clear_at: None,
            routes: &[],
            cooling,
        })
        .unwrap()
}

fn start_effect_clear_at(
    store: &mut EngineStore,
    run_id: &str,
    prev: &EventEnvelope,
    now: OffsetDateTime,
    routes: &[(&str, &str)],
) -> Result<Landed, StoreError> {
    store.append_fenced(&FencedAppendAsk {
        run_id,
        expected_head: Some((prev.seq, &prev.event_hash)),
        event_type: EventType::EffectStarted,
        payload: &json!({"effect_id": "eff-2", "attempt_id": "att-2"}),
        causation_id: Some(&prev.event_id),
        attempt_id: Some("att-2"),
        clear_at: Some(now),
        routes,
        cooling: &[],
    })
}

#[test]
fn ports_engine_store_covers_metadata_appends_and_sqlite_fallbacks() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_fs_store(dir.path(), false);
    assert!(store.as_sqlite().is_none());
    assert!(store.as_sqlite_mut().is_none());
    assert_eq!(store.local_path(), None);
    assert_eq!(store.host_fingerprint(), None);
    assert!(matches!(
        crate::run_lock::take_for_store(&store, "r-port").unwrap_err(),
        EngineError::RunLock(RunLockError::Directory(_))
    ));

    let run_id = "r-port";
    let m = start_port_run(&mut store, run_id, "port-feat");
    assert!(!store.started_here(run_id).unwrap());
    assert_eq!(store.manifest(run_id).unwrap(), m);
    assert_eq!(store.list_runs().unwrap().len(), 1);
    assert_eq!(store.high_water(run_id).unwrap(), 1);
    assert_eq!(store.lift_high_water(), Some(0));
    store
        .record_seat_tree(run_id, "e1", "a1", dir.path())
        .unwrap();

    let (seq1, hash1) = store.head(run_id).unwrap();
    let e1 = store.load(run_id).unwrap();
    store.carry(Account::whole(run_id, &e1));

    let e2 = enter_work_phase(&mut store, run_id, &e1[0].event_id);
    assert_eq!(e2.seq, seq1 + 1);
    assert_eq!(store.load_after(run_id, seq1, &hash1).unwrap().len(), 1);

    assert!(store.cooldown_rounds(run_id, 2, "").unwrap().is_empty());
    assert!(store
        .cooldown_held_rounds(run_id, 2, "")
        .unwrap()
        .is_empty());
    let lifts = store.effect_lifts(run_id, "eff-1").unwrap();
    assert!(lifts.unconsumed.is_empty() && lifts.answered.is_empty());
    assert!(store.into_sqlite().is_none());
}

#[test]
fn ports_engine_store_persists_cooldown_rounds_and_probe_holds() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_fs_store(dir.path(), true);
    let run_id = "r-rounds";
    start_port_run(&mut store, run_id, "round-feat");
    let e1 = store.load(run_id).unwrap();
    let e2 = enter_work_phase(&mut store, run_id, &e1[0].event_id);
    let now = OffsetDateTime::now_utc();
    let until = now + time::Duration::minutes(10);
    // Appending round 2 before round 1 exists is refused (real coordination fence, no stub).
    let round_missing = CooldownRound {
        run_id,
        event_seq: 2,
        site: "",
        provider: "anthropic",
        route: "sonnet",
        until_at: until,
        reason: "429",
        retry_after_seconds: None,
        rounds: 2,
        seconds: 60,
        ends: None,
    };
    assert!(matches!(
        store.append_round(round_missing, None).unwrap_err(),
        StoreError::Queue(QueueRefusal::CooldownRoundWait { event_seq: 2, .. })
    ));

    // Record round 1 via a wait event + apply_port_cooldowns, then append round 2 and hold a probe.
    let until_s = super::format_rfc3339(until);
    let e3 = store
        .append_checked(AppendAsk {
            run_id,
            expected_head: Some((e2.seq, &e2.event_hash)),
            event_type: EventType::EffectFailed,
            payload: json!({
                "effect_id": "eff-1",
                "attempt_id": "att-1",
                "error": "rate limited",
                "waits": [{
                    "provider": "anthropic",
                    "route": "sonnet",
                    "words": "429",
                    "seconds": 600,
                    "until": until_s,
                    "rounds": 1
                }]
            }),
            causation_id: Some(&e2.event_id),
            attempt_id: Some("att-1"),
        })
        .unwrap();
    assert_eq!(
        store
            .ports_journal()
            .unwrap()
            .apply_cooldowns(run_id, std::slice::from_ref(&e3))
            .unwrap(),
        1
    );
    assert_eq!(store.cooldown_rounds(run_id, e3.seq, "").unwrap().len(), 1);
    let probe_now = until + time::Duration::seconds(1);
    let probe_deadline = probe_now + time::Duration::minutes(5);
    let hold = ProbeHold {
        run_id,
        effect_id: "eff-1",
        attempt_id: "att-1",
        site: "",
        rounds: 1,
        provider: "anthropic",
        route: "sonnet",
        deadline: probe_deadline,
    };
    let held_probe = store.hold_probe_mode(&hold, None, probe_now).unwrap();
    let round2 = CooldownRound {
        run_id,
        event_seq: e3.seq,
        site: "",
        provider: "anthropic",
        route: "sonnet",
        until_at: probe_deadline,
        reason: "429",
        retry_after_seconds: None,
        rounds: 2,
        seconds: 60,
        ends: Some(held_probe.hold()),
    };
    assert_eq!(
        store.append_round(round2, None).unwrap(),
        RoundAppend::Written
    );
    assert_eq!(store.cooldown_rounds(run_id, e3.seq, "").unwrap().len(), 2);
    store.end_probe(Some(held_probe), false, probe_now).unwrap();
    store
        .probe_holds()
        .settle_probe_holds(run_id, &[], now)
        .unwrap();
    assert!(store.into_sqlite().is_none());
}

#[test]
fn ports_engine_store_enforces_cooldown_persist_query_and_start_clear() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_fs_store(dir.path(), true);
    let run_id = "r-cool";
    start_port_run(&mut store, run_id, "cool-feat");
    let e1 = store.load(run_id).unwrap();

    let now = OffsetDateTime::now_utc();
    let until = now + time::Duration::minutes(10);
    let wait_payload = rate_limit_payload("sonnet", until);
    let cooling = sonnet_cooling(until);
    let landed = append_rate_limit_failed(&mut store, run_id, &e1[0], &wait_payload, &cooling);
    assert_eq!(landed.held_rows, 0);
    assert_eq!(
        store
            .ports_journal()
            .unwrap()
            .apply_cooldowns(run_id, std::slice::from_ref(&landed.envelope))
            .unwrap(),
        1
    );
    assert!(matches!(
        store.cooldown("anthropic", "sonnet", now).unwrap(),
        Some(CooldownAggregate::Ordinary(_))
    ));
    assert!(store.cooldown("openai", "gpt", now).unwrap().is_none());

    let err = start_effect_clear_at(
        &mut store,
        run_id,
        &landed.envelope,
        now,
        &[("anthropic", "sonnet")],
    )
    .unwrap_err();
    assert!(matches!(err, StoreError::Queue(QueueRefusal::StartHeld(_))));

    let clear = start_effect_clear_at(
        &mut store,
        run_id,
        &landed.envelope,
        now,
        &[("openai", "gpt")],
    )
    .unwrap();
    assert_eq!(clear.held_rows, 0);
}

#[test]
fn ports_engine_store_append_chain_mode_handles_success_refusal_and_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_fs_store(dir.path(), true);
    assert_eq!(store.local_path(), Some(dir.path()));
    let run_id = "r-chain";
    start_port_run(&mut store, run_id, "chain-feat");
    let e1 = store.load(run_id).unwrap();

    let items = [json!({
        "effect_id": "e1",
        "attempt_id": "a1",
        "checkpoint": {
            "step": "panel-member-finished",
            "outcome": "succeeded",
            "member": "alpha",
            "authored": "engine"
        }
    })];
    let ok = store
        .append_chain_mode(
            true,
            run_id,
            EventType::EffectCheckpointed,
            Rows {
                rows: &items,
                payload: &|v: &Value| v.clone(),
            },
            Some(e1[0].event_id.clone()),
            Some("a1".into()),
        )
        .unwrap();
    assert_eq!(ok.appended.len(), 1);
    assert!(ok.refused.is_none());

    let bad = [json!({
        "effect_id": "e1",
        "attempt_id": "a1",
        "checkpoint": {
            "not_a_valid_field": true
        }
    })];
    let refused = store
        .append_chain_mode(
            false,
            run_id,
            EventType::EffectCheckpointed,
            Rows {
                rows: &bad,
                payload: &|v: &Value| v.clone(),
            },
            Some(ok.appended[0].event_id.clone()),
            Some("a1".into()),
        )
        .unwrap();
    assert!(refused.appended.is_empty());
    assert_eq!(
        refused.refused,
        Some(SeatRecordError {
            seq: 3,
            path: "/".into(),
            contract: "contracts/seat-record.v10.schema.json",
            settled_member: None,
        })
    );

    let err = store
        .append_chain_mode(
            true,
            "no-such-run",
            EventType::EffectCheckpointed,
            Rows {
                rows: &items,
                payload: &|v: &Value| v.clone(),
            },
            None,
            None,
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::RunNotFound(_)));
}

#[test]
fn canonical_fs_store_root_contends_across_trailing_slash() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().to_path_buf();
    let mut slashed_os = plain.as_os_str().to_os_string();
    slashed_os.push("/");
    let slashed = std::path::PathBuf::from(slashed_os);

    let store_a = {
        let log = FsEventLog::open(plain.join("runs")).unwrap();
        let proj = SqliteProjectionStore::open(plain.join("index.db")).unwrap();
        let coord = SqliteCoordinationStore::open(plain.join("queue.db")).unwrap();
        EngineStore::ports(
            DynJournal::new(Box::new(log), Box::new(proj), Box::new(coord)).unwrap(),
            Some(plain.clone()),
        )
    };
    let store_b = {
        let log = FsEventLog::open(slashed.join("runs")).unwrap();
        let proj = SqliteProjectionStore::open(slashed.join("index.db")).unwrap();
        let coord = SqliteCoordinationStore::open(slashed.join("queue.db")).unwrap();
        EngineStore::ports(
            DynJournal::new(Box::new(log), Box::new(proj), Box::new(coord)).unwrap(),
            Some(slashed),
        )
    };

    let held = crate::run_lock::take_for_store(&store_a, "r-canon").unwrap();
    let err = crate::run_lock::take_for_store(&store_b, "r-canon").unwrap_err();
    assert!(matches!(
        err,
        EngineError::RunLock(RunLockError::Driven { ref run_id, holder: Some(_) }) if run_id == "r-canon"
    ));
    drop(held);
    let _reacquired = crate::run_lock::take_for_store(&store_b, "r-canon").unwrap();
}

#[test]
fn sqlite_engine_store_append_fenced_and_checked_are_single_tx_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("journal.db");
    let raw = Store::open(&db).unwrap();
    let mut store = EngineStore::sqlite(raw);
    let run_id = "r-atomic";
    start_port_run(&mut store, run_id, "atomic-feat");
    let e1 = store.load(run_id).unwrap();

    let now = OffsetDateTime::now_utc();
    let until = now + time::Duration::minutes(5);
    let cooling = sonnet_cooling(until);
    let landed = append_rate_limit_failed(
        &mut store,
        run_id,
        &e1[0],
        &json!({"effect_id": "eff-1", "attempt_id": "att-1", "error": "rate limited"}),
        &cooling,
    );
    assert_eq!(landed.held_rows, 0);
    assert_eq!(landed.envelope.seq, 2);
    assert_eq!(store.high_water(run_id).unwrap(), 2);
    assert!(matches!(
        store.cooldown("anthropic", "sonnet", now).unwrap(),
        Some(CooldownAggregate::Ordinary(_))
    ));

    // Stale head on append_checked fails without writing or moving projection.
    let stale = store
        .append_checked(AppendAsk {
            run_id,
            expected_head: Some((e1[0].seq, &e1[0].event_hash)),
            event_type: EventType::PhaseEntered,
            payload: json!({"phase": "work"}),
            causation_id: Some(&e1[0].event_id),
            attempt_id: None,
        })
        .unwrap_err();
    assert!(matches!(stale, StoreError::HeadMoved { .. }));
    assert_eq!(store.high_water(run_id).unwrap(), 2);

    // Matching head commits atomically in SQLite.
    let ok = store
        .append_checked(AppendAsk {
            run_id,
            expected_head: Some((landed.envelope.seq, &landed.envelope.event_hash)),
            event_type: EventType::PhaseEntered,
            payload: json!({"phase": "work"}),
            causation_id: Some(&landed.envelope.event_id),
            attempt_id: None,
        })
        .unwrap();
    assert_eq!(ok.seq, 3);
    assert_eq!(store.high_water(run_id).unwrap(), 3);

    // Item 16 / 1455b5 #13: a BEFORE UPDATE OF folded_seq trigger raising
    // ABORT on run_summary rolls back the events insert too (proving
    // summary::judge runs inside the same SQLite transaction as append_checked).
    let raw_conn = rusqlite::Connection::open(&db).unwrap();
    raw_conn
        .execute_batch(
            "CREATE TRIGGER abort_idx BEFORE UPDATE OF folded_seq ON run_summary
             WHEN NEW.folded_seq IS NOT NULL
             BEGIN SELECT RAISE(ABORT, 'injected summary abort'); END;",
        )
        .unwrap();
    let idx_err = store
        .append_checked(AppendAsk {
            run_id,
            expected_head: Some((ok.seq, &ok.event_hash)),
            event_type: EventType::PhaseEntered,
            payload: json!({"phase": "review"}),
            causation_id: Some(&ok.event_id),
            attempt_id: None,
        })
        .unwrap_err();
    assert!(matches!(idx_err, StoreError::Sqlite(_)));
    assert_eq!(store.load(run_id).unwrap().len(), 3);
    assert_eq!(store.high_water(run_id).unwrap(), 3);
    raw_conn.execute_batch("DROP TRIGGER abort_idx;").unwrap();

    // Item 16: a BEFORE INSERT trigger raising ABORT on provider_cooldowns
    // rolls back the events insert on append_fenced too.
    raw_conn
        .execute_batch(
            "CREATE TRIGGER abort_cd BEFORE INSERT ON provider_cooldowns
             BEGIN SELECT RAISE(ABORT, 'injected cooldown abort'); END;",
        )
        .unwrap();
    let cd_payload = json!({"effect_id": "eff-2", "attempt_id": "att-2", "error": "429"});
    let cd_err = store
        .append_fenced(&FencedAppendAsk {
            run_id,
            expected_head: Some((ok.seq, &ok.event_hash)),
            event_type: EventType::EffectFailed,
            payload: &cd_payload,
            causation_id: Some(&ok.event_id),
            attempt_id: Some("att-2"),
            clear_at: None,
            routes: &[],
            cooling: &cooling,
        })
        .unwrap_err();
    assert!(matches!(cd_err, StoreError::Sqlite(_)));
    assert_eq!(store.load(run_id).unwrap().len(), 3);
    assert_eq!(store.high_water(run_id).unwrap(), 3);
    raw_conn.execute_batch("DROP TRIGGER abort_cd;").unwrap();
}

#[test]
fn ports_sync_run_cooldowns_recovers_cooldown_after_crash_before_apply() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_fs_store(dir.path(), true);
    let run_id = "r-recover";
    start_port_run(&mut store, run_id, "recover-feat");
    let e1 = store.load(run_id).unwrap();

    let now = OffsetDateTime::now_utc();
    let until = now + time::Duration::minutes(10);
    // append_checked marks cooldown pending before writing to the event log,
    // so cooldown() automatically syncs pending cooldowns cross-run (Item 8).
    let wait_payload = rate_limit_payload("opus", until);
    let landed = store
        .append_checked(AppendAsk {
            run_id,
            expected_head: Some((e1[0].seq, &e1[0].event_hash)),
            event_type: EventType::EffectFailed,
            payload: wait_payload,
            causation_id: Some(&e1[0].event_id),
            attempt_id: Some("att-1"),
        })
        .unwrap();
    assert_eq!(landed.seq, 2);
    assert!(matches!(
        store.cooldown("anthropic", "opus", now).unwrap(),
        Some(CooldownAggregate::Ordinary(_))
    ));

    // Also verify sync_run_cooldowns recovers a wait written directly to the
    // event log without a pending marker (e.g., imported or raw event log).
    let run_raw = "r-recover-raw";
    start_port_run(&mut store, run_raw, "recover-raw");
    let raw_e1 = store.load(run_raw).unwrap();
    let raw_until = now + time::Duration::minutes(10);
    let raw_env = EventEnvelope {
        event_id: "evt-raw-2".to_string(),
        seq: 2,
        recorded_at: "2026-12-06T00:00:02Z".to_string(),
        event_type: EventType::EffectFailed,
        payload: rate_limit_payload("haiku", raw_until),
        causation_id: Some(raw_e1[0].event_id.clone()),
        attempt_id: Some("att-raw".into()),
        previous_hash: raw_e1[0].event_hash.clone(),
        event_hash: String::new(),
        ..raw_e1[0].clone()
    }
    .sealed();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    brokkr_store::ports::EventLog::append_envelopes(
        &log,
        run_raw,
        (raw_e1[0].seq, &raw_e1[0].event_hash),
        &[raw_env],
    )
    .unwrap();
    assert!(store.cooldown("anthropic", "haiku", now).unwrap().is_none());
    let events = store.load(run_raw).unwrap();
    store.sync_run_cooldowns(run_raw, &events).unwrap();
    assert!(matches!(
        store.cooldown("anthropic", "haiku", now).unwrap(),
        Some(CooldownAggregate::Ordinary(_))
    ));
}

#[test]
fn sqlite_engine_store_appends_without_an_expected_head() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = EngineStore::sqlite(Store::open(&dir.path().join("journal.db")).unwrap());
    let run_id = "unfenced-append";
    start_port_run(&mut store, run_id, "unfenced");
    let started = &store.load(run_id).unwrap()[0];

    let entered = enter_work_phase(&mut store, run_id, &started.event_id);

    assert_eq!(entered.seq, 2);
    assert_eq!(entered.previous_hash, started.event_hash);
    assert_eq!(entered.causation_id, Some(started.event_id.clone()));
    let events = store.load(run_id).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].event_hash, entered.event_hash);
}

#[test]
fn a_projection_lag_keeps_the_pending_marker_until_cooldown_recovery_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_fs_store(dir.path(), true);
    let run_id = "lagged-cooldown";
    start_port_run(&mut store, run_id, "lagged");
    let first = &store.load(run_id).unwrap()[0];
    let index = rusqlite::Connection::open(dir.path().join("index.db")).unwrap();
    let queue = rusqlite::Connection::open(dir.path().join("queue.db")).unwrap();
    index
        .execute_batch(
            "CREATE TRIGGER reject_projection BEFORE INSERT ON projected_events
         BEGIN SELECT RAISE(ABORT, 'projection unavailable'); END;",
        )
        .unwrap();
    queue
        .execute_batch(
            "CREATE TRIGGER reject_cooldown BEFORE INSERT ON provider_cooldowns
         BEGIN SELECT RAISE(ABORT, 'cooldown unavailable'); END;",
        )
        .unwrap();

    let until = OffsetDateTime::now_utc() + time::Duration::minutes(10);
    let failure = store.append_fenced(&FencedAppendAsk {
        run_id,
        expected_head: Some((first.seq, &first.event_hash)),
        event_type: EventType::EffectFailed,
        payload: &rate_limit_payload("sonnet", until),
        causation_id: Some(&first.event_id),
        attempt_id: Some("att-1"),
        clear_at: None,
        routes: &[],
        cooling: &sonnet_cooling(until),
    });
    assert!(
        matches!(failure, Err(StoreError::ProjectionLag { ref run_id, .. }) if run_id == "lagged-cooldown")
    );
    let journal = store.ports_journal().unwrap();
    assert_eq!(journal.head(run_id).unwrap().0, 2);
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        [(run_id.into(), 2)]
    );
    queue.execute_batch("DROP TRIGGER reject_cooldown").unwrap();
    assert_eq!(journal.sync_pending_cooldowns().unwrap(), 1);
    assert_eq!(journal.coordination().pending_cooldown_runs().unwrap(), []);
}

#[test]
fn lagged_cooldown_recovery_keeps_the_marker_when_the_suffix_is_unreadable_or_empty() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_fs_store(dir.path(), true);
    let run_id = "recovering";
    start_port_run(&mut store, run_id, "recovering");
    let first = store.load(run_id).unwrap()[0].clone();
    let until = OffsetDateTime::now_utc() + time::Duration::minutes(10);
    let cooling = sonnet_cooling(until);
    let payload = rate_limit_payload("sonnet", until);
    append_rate_limit_failed(&mut store, run_id, &first, &payload, &cooling);
    let failed = store.load(run_id).unwrap()[1].clone();
    let journal = store.ports_journal().unwrap();
    journal
        .coordination()
        .mark_cooldown_pending(run_id, 2)
        .unwrap();
    let ask = FencedAppendAsk {
        run_id,
        expected_head: Some((first.seq, &first.event_hash)),
        event_type: EventType::EffectFailed,
        payload: &payload,
        causation_id: Some(&first.event_id),
        attempt_id: Some("att-1"),
        clear_at: None,
        routes: &[],
        cooling: &cooling,
    };
    let pending = || journal.coordination().pending_cooldown_runs().unwrap();

    super::recover_lagged_cooldowns(journal, &ask, (1, "not-the-head".into()));
    assert_eq!(pending(), [(run_id.into(), 2)]);
    super::recover_lagged_cooldowns(journal, &ask, (2, failed.event_hash.clone()));
    assert_eq!(pending(), [(run_id.into(), 2)]);
    super::recover_lagged_cooldowns(journal, &ask, (1, first.event_hash.clone()));
    assert_eq!(pending(), []);
}

#[test]
fn ports_engine_store_append_envelopes_if_head_fences_and_chains() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open_fs_store(dir.path(), true);
    let run_id = "r-batch";
    start_port_run(&mut store, run_id, "batch-feat");
    let first = store.load(run_id).unwrap()[0].clone();

    let batch = store
        .append_envelopes_if_head(
            run_id,
            Some((first.seq, &first.event_hash)),
            (
                EventType::PhaseEntered,
                &[json!({"phase": "work"}), json!({"phase": "review"})],
            ),
            Some(first.event_id.clone()),
        )
        .unwrap();
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].seq, 2);
    assert_eq!(batch[0].previous_hash, first.event_hash);
    assert_eq!(
        batch[0].causation_id.as_deref(),
        Some(first.event_id.as_str())
    );
    assert_eq!(batch[1].seq, 3);
    assert_eq!(batch[1].previous_hash, batch[0].event_hash);
    assert_eq!(
        batch[1].causation_id.as_deref(),
        Some(batch[0].event_id.as_str())
    );

    let tail = store
        .append_envelopes_if_head(
            run_id,
            None,
            (EventType::PhaseEntered, &[json!({"phase": "done"})]),
            None,
        )
        .unwrap();
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].seq, 4);
    assert_eq!(tail[0].previous_hash, batch[1].event_hash);

    assert!(matches!(
        store.append_envelopes_if_head(
            "no-such-run",
            None,
            (EventType::PhaseEntered, &[json!({"phase": "work"})]),
            None,
        ),
        Err(StoreError::RunNotFound(_))
    ));
    assert!(matches!(
        store.append_envelopes_if_head(
            run_id,
            Some((first.seq, &first.event_hash)),
            (EventType::PhaseEntered, &[json!({"phase": "stale"})]),
            None,
        ),
        Err(StoreError::HeadMoved {
            expected_seq: 1,
            found_seq: 4
        })
    ));
}

#[test]
fn terminal_event_for_stop_phase_defaults_reason_without_decision() {
    let dir = tempfile::tempdir().unwrap();
    let mut bundle =
        crate::engine::tests::bundle(dir.path(), crate::engine::tests::single_body(Vec::new()));
    bundle.machine.terminal.push("stop".to_string());
    let state = crate::run_state::run_state("r-stop", 1, brokkr_core::fold::Run::Completed);
    let (event_type, payload) =
        crate::engine::phase_guard::terminal_event_for_phase(&bundle, "stop", &state)
            .expect("stop terminal phase yields RunStopped");
    assert_eq!(event_type, EventType::RunStopped);
    assert_eq!(payload["reason"], "stopped");
}

struct RouteFencedTerminalLog {
    inner: FsEventLog,
    runs_dir: std::path::PathBuf,
    fenced_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    in_shared_tx: std::sync::atomic::AtomicBool,
}

impl brokkr_store::ports::EventLog for RouteFencedTerminalLog {
    fn create_run(&self, _: &str, _: &Value) -> Result<(), StoreError> {
        unreachable!("unused in RouteFencedTerminalLog")
    }
    fn create_run_with_events(
        &self,
        run_id: &str,
        manifest: &Value,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.inner
            .create_run_with_events(run_id, manifest, envelopes)
    }
    fn import_run_stream(&self, _: &str, _: &Value, _: &[EventEnvelope]) -> Result<(), StoreError> {
        unreachable!("unused in RouteFencedTerminalLog")
    }
    fn append_envelopes(
        &self,
        run_id: &str,
        expected_head: (u64, &str),
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        self.inner
            .append_envelopes(run_id, expected_head, envelopes)
    }
    fn head(&self, run_id: &str) -> Result<(u64, String), StoreError> {
        self.inner.head(run_id)
    }
    fn read_stream(&self, run_id: &str, from_seq: u64) -> Result<Vec<EventEnvelope>, StoreError> {
        self.inner.read_stream(run_id, from_seq)
    }
    fn manifest(&self, run_id: &str) -> Result<Value, StoreError> {
        self.inner.manifest(run_id)
    }
    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        unreachable!("unused in RouteFencedTerminalLog")
    }
    fn prepare_route_fence(
        &self,
        _run_id: &str,
        routes: &[(&str, &str)],
    ) -> Result<(), StoreError> {
        assert!(!routes.is_empty(), "nonempty routes required");
        self.fenced_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.in_shared_tx
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    fn in_shared_fence_tx(&self, _run_id: &str) -> bool {
        self.in_shared_tx.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn poison_shared_fence(&self, run_id: &str) {
        self.in_shared_tx
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let path = self.runs_dir.join(run_id).join("events.ndjson");
        let text = std::fs::read_to_string(&path).unwrap();
        let cut = text.trim_end().rfind('\n').map_or(0, |i| i + 1);
        std::fs::write(&path, &text[..cut]).unwrap();
    }
}

struct FailingTerminalProjection {
    inner: SqliteProjectionStore,
    remaining_failures: std::sync::atomic::AtomicUsize,
}

impl brokkr_store::ports::ProjectionStore for FailingTerminalProjection {
    fn apply_envelopes(
        &self,
        run_id: &str,
        manifest: Option<&Value>,
        envelopes: &[EventEnvelope],
    ) -> Result<(), StoreError> {
        use std::sync::atomic::Ordering;
        if envelopes
            .iter()
            .any(|e| e.event_type == EventType::EffectSucceeded)
            && self.remaining_failures.load(Ordering::SeqCst) > 0
        {
            self.remaining_failures.fetch_sub(1, Ordering::SeqCst);
            return Err(StoreError::Io(std::io::Error::other(
                "injected terminal projection rollback",
            )));
        }
        self.inner.apply_envelopes(run_id, manifest, envelopes)
    }
    fn rebuild_from(&self, _: &dyn brokkr_store::ports::EventLog) -> Result<u64, StoreError> {
        unreachable!("unused in FailingTerminalProjection")
    }
    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        unreachable!("unused in FailingTerminalProjection")
    }
}

fn run_fenced_terminal_case(
    run_id: &str,
    failures: usize,
) -> (Result<Landed, StoreError>, usize, Vec<EventEnvelope>) {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let fenced_calls = Arc::new(AtomicUsize::new(0));
    let runs_dir = dir.path().join("runs");
    let log = RouteFencedTerminalLog {
        inner: FsEventLog::open(&runs_dir).unwrap(),
        runs_dir,
        fenced_calls: Arc::clone(&fenced_calls),
        in_shared_tx: AtomicBool::new(false),
    };
    let proj = FailingTerminalProjection {
        inner: SqliteProjectionStore::open(dir.path().join("index.db")).unwrap(),
        remaining_failures: AtomicUsize::new(failures),
    };
    let coord = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let journal = DynJournal::new(Box::new(log), Box::new(proj), Box::new(coord)).unwrap();
    let mut store = EngineStore::ports(journal, Some(dir.path().to_path_buf()));
    start_port_run(&mut store, run_id, run_id);
    let head = store.load(run_id).unwrap().pop().unwrap();
    let now = OffsetDateTime::from_unix_timestamp(1_796_860_800).unwrap();
    let payload = json!({"effect_id": "fx-term", "result": {"result": "complete"}});
    let ask = FencedAppendAsk {
        run_id,
        expected_head: Some((head.seq, &head.event_hash)),
        event_type: EventType::EffectSucceeded,
        payload: &payload,
        causation_id: Some(&head.event_id),
        attempt_id: Some("att-1"),
        clear_at: Some(now),
        routes: &[("openai", "responses")],
        cooling: &[],
    };
    let res = crate::Engine::append_fenced_with_retry(&mut store, &ask, 1);
    let events = store.load(run_id).unwrap();
    (res, fenced_calls.load(Ordering::SeqCst), events)
}

#[test]
fn route_fenced_terminal_append_retries_once_through_append_clear_fenced() {
    let (ok_res, ok_calls, ok_events) = run_fenced_terminal_case("r-term-ok", 1);
    let landed = ok_res.unwrap();
    assert_eq!(landed.envelope.event_type, EventType::EffectSucceeded);
    assert_eq!(landed.envelope.seq, 2);
    assert_eq!(ok_calls, 2);
    assert!(ok_events
        .iter()
        .any(|e| e.event_type == EventType::EffectSucceeded));

    let (err_res, err_calls, err_events) = run_fenced_terminal_case("r-term-err", 5);
    let err = err_res.unwrap_err();
    assert!(matches!(
        &err,
        StoreError::FencedAppendRolledBack { run_id, .. } if run_id == "r-term-err"
    ));
    assert_eq!(err_calls, 2);
    assert_eq!(err_events.len(), 1);
}
