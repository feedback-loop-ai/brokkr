//! Regression tests for `#1455` Slice 2B Revision 7 (`1455b7`).

use std::fs;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{EventEnvelope, EventType};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::ports::{
    ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, FsEventLog, Journal, Judgement,
    NewEvent, SqliteCoordinationStore, SqliteProjectionStore,
};
use crate::{NewEntry, QueueRefusal, StoreError};

use super::slice2b_residuals::{open_cooldown_journal, run_started, seal};

fn wait_terminal_ev(
    run_id: &str,
    seq: u64,
    prev: &str,
    provider: &str,
    route: &str,
) -> EventEnvelope {
    seal(
        run_id,
        seq,
        prev,
        EventType::EffectFailed,
        json!({
            "effect_id": "eff-1",
            "attempt_id": "att-1",
            "error": "rate limited",
            "waits": [{
                "provider": provider,
                "route": route,
                "until": "2099-01-01T00:00:00Z",
                "words": "rate limit",
                "seconds": 60,
                "retry_after_seconds": 60,
                "rounds": 1
            }]
        }),
        Some("att-1"),
        "2026-12-06T00:00:10Z",
    )
}

#[test]
fn b7_item1_sqlite_spawn_fence_prelink_reconcile_and_postlink_adopt() {
    let dir = tempfile::tempdir().unwrap();
    let coord = Box::new(SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap());
    let enqueue = |payload, priority, now| {
        coord
            .enqueue(
                &NewEntry {
                    payload,
                    priority,
                    waits: &[],
                },
                now,
            )
            .unwrap()
    };
    let e1 = enqueue(r#"{"v":1}"#, 10, "2026-12-06T00:00:00Z");
    let e2 = enqueue(r#"{"v":2}"#, 5, "2026-12-06T00:00:01Z");

    let g1 = coord.dispatch_hold(101).unwrap();
    let ask1 = ClaimRequest {
        worker: "D1",
        generation: g1,
        now: "2026-12-06T00:00:02Z",
    };
    let ClaimOutcome::Claimed(c1) = coord.claim_next(&ask1, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e1 claimed by D1");
    };
    assert_eq!(c1.id, e1);

    let g2 = coord.dispatch_hold(202).unwrap();
    assert!(g2.0 > g1.0);
    coord
        .queue_reconcile_link(e1, "D2", g2, "run-e1", "pre-link reconcile")
        .unwrap();
    assert_eq!(coord.queue_entry_claim_generation(e1).unwrap(), Some(g2));
    assert_eq!(
        coord.queue_entry_claim_lease(e1).unwrap(),
        Some((format!("{}:D2", g2.0), g2))
    );
    assert!(matches!(
        coord.queue_spawn_port(e1, "D1", g1, "stale gen"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g1
    ));
    assert!(matches!(
        coord.queue_spawn_port(e1, "D-wrong", g2, "wrong worker"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g2
    ));
    assert!(!coord.queue_entry_spawned(e1).unwrap());
    coord.queue_spawn_port(e1, "D2", g2, "spawned").unwrap();
    assert!(coord.queue_entry_spawned(e1).unwrap());

    let ask2 = ClaimRequest {
        worker: "D2",
        generation: g2,
        now: "2026-12-06T00:00:03Z",
    };
    let ClaimOutcome::Claimed(c2) = coord.claim_next(&ask2, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected e2 claimed by D2");
    };
    assert_eq!(c2.id, e2);
    assert!(matches!(
        coord.queue_reconcile_reclaim(e2, "D1", g1, "stale reclaim"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g1
    ));
    assert!(coord.claim_lease_stands(e2, "D2", g2).unwrap());
    coord
        .queue_link_port(e2, "D2", g2, "run-e2", "linked by D2")
        .unwrap();

    let old_lease = format!("{}:D2", g2.0);
    let unregistered = crate::Generation(g2.0 + 1);
    assert!(matches!(
        coord.queue_adopt_port(e2, "D3", unregistered, &old_lease, "no holder"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == unregistered
    ));
    assert_eq!(coord.queue_entry_claim_generation(e2).unwrap(), Some(g2));
    let g3 = coord.dispatch_hold(303).unwrap();
    assert!(matches!(
        coord.queue_spawn_port(e2, "D2", g2, "stale D2"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g2
    ));
    assert!(matches!(
        coord.queue_adopt_port(e2, "D3", g3, "1:D1", "wrong expected lease"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g3
    ));
    coord
        .queue_adopt_port(e2, "D3", g3, &old_lease, "adopt unspawned")
        .unwrap();
    assert_eq!(coord.queue_entry_claim_generation(e2).unwrap(), Some(g3));
    assert_eq!(
        coord.queue_entry_claim_lease(e2).unwrap(),
        Some((format!("{}:D3", g3.0), g3))
    );
    coord.queue_spawn_port(e2, "D3", g3, "spawned D3").unwrap();
    assert!(coord.queue_entry_spawned(e2).unwrap());
    let g4 = coord.dispatch_hold(404).unwrap();
    let d3_lease = format!("{}:D3", g3.0);
    assert!(matches!(
        coord.queue_adopt_port(e2, "D4", g4, &d3_lease, "already spawned"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == g4
    ));
}

#[test]
fn b7_item2_pending_cooldown_writer_isolation_numeric_run_id_and_crash_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let proj = SqliteProjectionStore::open(dir.path().join("index.db")).unwrap();
    let coord = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let journal = Journal::new(log, proj, coord).unwrap();
    let manifest = super::sample_manifest("b7-item2");
    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();

    let e1_num = seal(
        "2",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "b7-item2", "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    );
    journal
        .event_log()
        .create_run_with_events("2", &manifest, std::slice::from_ref(&e1_num))
        .unwrap();
    journal
        .coordination()
        .mark_cooldown_pending("2", 2)
        .unwrap();
    let raw_conn = rusqlite::Connection::open(dir.path().join("queue.db")).unwrap();
    let stored_val: String = raw_conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'pending_cooldown:2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_val, "v2:2:default");
    journal
        .coordination()
        .clear_cooldown_pending("2", 1)
        .unwrap();
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![("2".to_string(), 2)]
    );
    journal
        .coordination()
        .clear_cooldown_pending("2", 2)
        .unwrap();
    assert!(journal
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());

    let b_lock = journal.coordination().lock_cooldown_append().unwrap();
    journal
        .coordination()
        .mark_cooldown_pending_writer("2", 2, "writer-b")
        .unwrap();
    let wait_bad_head = wait_terminal_ev("2", 2, ZERO_HASH, "openai", "responses");
    let err_batch = journal
        .append_envelopes_if_head("2", (0, ZERO_HASH), std::slice::from_ref(&wait_bad_head))
        .unwrap_err();
    assert!(matches!(err_batch, StoreError::HeadMoved { .. }));
    let err_single = journal
        .append_if_head(
            "2",
            (0, ZERO_HASH),
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: wait_bad_head.payload.clone(),
                causation_id: None,
                attempt_id: Some("att-1"),
                ts: "2026-12-06T00:00:10Z",
            },
        )
        .unwrap_err();
    assert!(matches!(err_single, StoreError::HeadMoved { .. }));
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![("2".to_string(), 2)]
    );

    let held_live = journal
        .append_clear_fenced("r-other", &[("anthropic", "messages")], now, &mut || {
            Ok(e1_num.clone())
        })
        .unwrap_err();
    assert!(matches!(
        held_live,
        StoreError::Queue(QueueRefusal::StartHeld(_))
    ));
    drop(b_lock);

    let admitted = journal
        .append_clear_fenced("r-other", &[("anthropic", "messages")], now, &mut || {
            Ok(e1_num.clone())
        })
        .unwrap();
    assert_eq!(admitted.seq, 1);
    assert!(journal
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());
}

#[test]
fn b7_item4_sqlite_claim_next_commits_realm_drift_latch_before_returning_deferred() {
    let dir = tempfile::tempdir().unwrap();
    let coord = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let id = coord
        .enqueue(
            &NewEntry {
                payload: r#"{"v":1}"#,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let g1 = coord.dispatch_hold(10).unwrap();
    let ask = ClaimRequest {
        worker: "D1",
        generation: g1,
        now: "2026-12-06T00:00:01Z",
    };
    let outcome = coord
        .claim_next(&ask, &mut |_| Judgement::Latch("drifted-now".into()))
        .unwrap();
    assert_eq!(outcome, ClaimOutcome::Deferred { judged: 1 });
    let entry = coord.queue_entry(id).unwrap();
    assert_eq!(
        entry.latch.as_ref().map(|l| l.finding.as_str()),
        Some("drifted-now"),
        "realm-drift latch must already be durable when claim_next returns Deferred"
    );
}

fn fs_tip_fixture() -> (tempfile::TempDir, FsEventLog, Value) {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let manifest = super::sample_manifest("b7-item6");
    (dir, log, manifest)
}

#[test]
fn b7_item6_fs_log_legacy_unversioned_marker_and_o1_new_attempt() {
    let (dir, log, manifest) = fs_tip_fixture();

    let e1 = run_started("r-b5-mark", "b7-item6", &manifest);
    let checkpoint = |seq, prev: &str, member, ts| {
        let mut payload = super::panel_member_checkpoint();
        payload["attempt_id"] = json!("att-1");
        payload["checkpoint"]["member"] = json!(member);
        seal(
            "r-b5-mark",
            seq,
            prev,
            EventType::EffectCheckpointed,
            payload,
            Some("att-1"),
            ts,
        )
    };
    let e2 = checkpoint(2, &e1.event_hash, "alpha", "2026-12-06T00:00:02Z");
    let e3 = checkpoint(3, &e2.event_hash, "beta", "2026-12-06T00:00:03Z");
    log.create_run_with_events("r-b5-mark", &manifest, &[e1, e2, e3.clone()])
        .unwrap();

    // Plant legacy unversioned b5 partial marker containing only ["beta"].
    let marker_file = format!("{}.json", hex::encode(Sha256::digest(b"att-1")));
    let marker_path = dir.path().join("runs/r-b5-mark/marked").join(&marker_file);
    fs::write(&marker_path, br#"["beta"]"#).unwrap();

    // Invalid settled_members.alpha MUST still be refused (legacy marker treated as partial).
    let bad_fail = seal(
        "r-b5-mark",
        4,
        &e3.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-1",
            "attempt_id": "att-1",
            "error": "boom",
            "settled_members": {
                "alpha": "not-an-object",
                "beta": {"result": "complete", "notes": "ok"}
            }
        }),
        Some("att-1"),
        "2026-12-06T00:00:04Z",
    );
    let err = log
        .append_envelopes("r-b5-mark", (3, &e3.event_hash), &[bad_fail])
        .unwrap_err();
    assert!(matches!(err, StoreError::SeatRecord(_)), "got {err:?}");

    // Appending a gamma checkpoint rebuilds authoritatively and upgrades marker to v2.
    let e4 = checkpoint(4, &e3.event_hash, "gamma", "2026-12-06T00:00:04Z");
    log.append_envelopes("r-b5-mark", (3, &e3.event_hash), std::slice::from_ref(&e4))
        .unwrap();
    let upgraded: Value = serde_json::from_slice(&fs::read(&marker_path).unwrap()).unwrap();
    assert_eq!(
        upgraded,
        json!({"version": 2, "members": ["alpha", "beta", "gamma"]})
    );
    // Replaying the same attempt after cache loss must rebuild its members.
    fs::remove_file(&marker_path).unwrap();
    let repeated = seal(
        "r-b5-mark",
        5,
        &e4.event_hash,
        EventType::EffectStarted,
        json!({"effect_id": "fx-1", "attempt_id": "att-1"}),
        Some("att-1"),
        "2026-12-06T00:00:05Z",
    );
    log.append_envelopes(
        "r-b5-mark",
        (4, &e4.event_hash),
        std::slice::from_ref(&repeated),
    )
    .unwrap();
    let bad_settlement = seal(
        "r-b5-mark",
        6,
        &repeated.event_hash,
        EventType::EffectFailed,
        json!({"effect_id": "fx-1", "attempt_id": "att-1", "error": "failed",
               "settled_members": {"alpha": "not-an-object"}}),
        Some("att-1"),
        "2026-12-06T00:00:06Z",
    );
    assert!(matches!(
        log.append_envelopes("r-b5-mark", (5, &repeated.event_hash), &[bad_settlement]),
        Err(StoreError::SeatRecord(_))
    ));
}

#[test]
fn b7_item6_fs_log_new_attempt_first_checkpoint_stays_o1() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let manifest = super::sample_manifest("b7-item6-o1");
    let e1 = seal(
        "r-new-att",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "b7-item6-o1", "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    );
    log.create_run_with_events("r-new-att", &manifest, std::slice::from_ref(&e1))
        .unwrap();
    let _ = crate::ports::fs_log::take_full_fs_loads();
    let e2_start = seal(
        "r-new-att",
        2,
        &e1.event_hash,
        EventType::EffectStarted,
        json!({"effect_id": "fx-2", "attempt_id": "att-new"}),
        Some("att-new"),
        "2026-12-06T00:00:02Z",
    );
    log.append_envelopes(
        "r-new-att",
        (1, &e1.event_hash),
        std::slice::from_ref(&e2_start),
    )
    .unwrap();
    assert_eq!(
        crate::ports::fs_log::take_full_fs_loads(),
        0,
        "EffectStarted must initialize an empty v2 marker in O(1) without full-stream rebuild"
    );
    let events_path = dir.path().join("runs/r-new-att/events.ndjson");
    let orig_bytes = fs::read(&events_path).unwrap();
    let mut prefix_flipped = orig_bytes.clone();
    let needle = b"b7-item6-o1";
    let pos = prefix_flipped
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    prefix_flipped[pos] = b'X';
    fs::write(&events_path, &prefix_flipped).unwrap();

    let mut new_cp = super::panel_member_checkpoint();
    new_cp["attempt_id"] = json!("att-new");
    new_cp["checkpoint"]["member"] = json!("delta");
    let e3_cp = seal(
        "r-new-att",
        3,
        &e2_start.event_hash,
        EventType::EffectCheckpointed,
        new_cp,
        Some("att-new"),
        "2026-12-06T00:00:03Z",
    );
    log.append_envelopes("r-new-att", (2, &e2_start.event_hash), &[e3_cp])
        .unwrap();
    assert_eq!(
        crate::ports::fs_log::take_full_fs_loads(),
        0,
        "first checkpoint on a newly started attempt must stay O(1)"
    );
    fs::write(&events_path, orig_bytes).unwrap();
}

#[test]
fn b7_item6_fs_log_legacy_string_tip_terminal_verifies_o1() {
    let (dir, log, manifest) = fs_tip_fixture();
    let c1 = run_started("r-b5-tip", "legacy-term", &manifest);
    let c2 = seal(
        "r-b5-tip",
        2,
        &c1.event_hash,
        EventType::RunCompleted,
        json!({"summary": "done"}),
        None,
        "2026-12-06T00:00:02Z",
    );
    let rejected = seal(
        "r-b5-tip",
        3,
        &c2.event_hash,
        EventType::OperatorRejected,
        json!({"command_id":"late", "reason":"already completed"}),
        None,
        "2026-12-06T00:00:03Z",
    );
    log.create_run_with_events("r-b5-tip", &manifest, &[c1, c2, rejected.clone()])
        .unwrap();
    let tip_path = dir.path().join("runs/r-b5-tip/tip.json");
    let mut tip_json: Value = serde_json::from_slice(&fs::read(&tip_path).unwrap()).unwrap();
    tip_json["terminal"] = json!("completed");
    fs::write(&tip_path, serde_json::to_vec(&tip_json).unwrap()).unwrap();

    let term_events = dir.path().join("runs/r-b5-tip/events.ndjson");
    let term_orig = fs::read(&term_events).unwrap();
    let mut term_flipped = term_orig.clone();
    let t_needle = b"legacy-term";
    let t_pos = term_flipped
        .windows(t_needle.len())
        .position(|w| w == t_needle)
        .unwrap();
    term_flipped[t_pos] = b'Z';
    fs::write(&term_events, &term_flipped).unwrap();

    let journal = open_cooldown_journal(dir.path());
    assert_eq!(
        journal.head("r-b5-tip").unwrap(),
        (3, rejected.event_hash.clone())
    );
    assert!(journal
        .load_after("r-b5-tip", 3, &rejected.event_hash)
        .unwrap()
        .is_empty());
    assert!(journal.load_verified("r-b5-tip").is_err());

    fs::write(&term_events, &term_orig).unwrap();
    tip_json["terminal"] = json!("stopped");
    fs::write(&tip_path, serde_json::to_vec(&tip_json).unwrap()).unwrap();
    assert_eq!(journal.head("r-b5-tip").unwrap(), (3, rejected.event_hash));
}

#[test]
fn legacy_pending_wait_stays_fenced_without_a_flock() {
    let dir = tempfile::tempdir().unwrap();
    let journal = open_cooldown_journal(dir.path());
    let run_id = "legacy-live";
    let manifest = super::sample_manifest(run_id);
    let first = run_started(run_id, run_id, &manifest);
    journal
        .event_log()
        .create_run_with_events(run_id, &manifest, std::slice::from_ref(&first))
        .unwrap();
    let db = rusqlite::Connection::open(dir.path().join("queue.db")).unwrap();
    db.execute(
        "INSERT INTO meta (key, value) VALUES ('pending_cooldown:legacy-live', '2')",
        [],
    )
    .unwrap();
    assert_eq!(journal.sync_pending_cooldowns().unwrap(), 0);

    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    assert!(matches!(
        journal.append_clear_fenced("peer", &[("openai", "responses")], now, &mut || Ok(first.clone())),
        Err(StoreError::Queue(QueueRefusal::StartHeld(hold)))
            if hold.run_id == "peer" && hold.provider == "openai" && hold.route == "responses"
    ));
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![(run_id.into(), 2)]
    );
}

#[test]
fn abandoned_torn_wait_projects_the_verified_prefix_and_admits_other_routes() {
    let dir = tempfile::tempdir().unwrap();
    let journal = open_cooldown_journal(dir.path());
    let run_id = "torn-wait";
    let manifest = super::sample_manifest(run_id);
    let first = run_started(run_id, run_id, &manifest);
    let committed = wait_terminal_ev(run_id, 2, &first.event_hash, "openai", "responses");
    journal
        .event_log()
        .create_run_with_events(run_id, &manifest, &[first.clone(), committed.clone()])
        .unwrap();
    let events_path = dir.path().join("runs").join(run_id).join("events.ndjson");
    let clean = fs::read(&events_path).unwrap();
    let coord = journal.coordination();
    let guard = coord.lock_cooldown_append().unwrap();
    coord
        .mark_cooldown_pending_writer(run_id, 3, "crashed")
        .unwrap();
    let next = wait_terminal_ev(run_id, 3, &committed.event_hash, "anthropic", "messages");
    let encoded = crate::ports::format_canonical_ndjson(std::slice::from_ref(&next)).unwrap();
    let torn = [&clean[..], &encoded.as_bytes()[..encoded.len() / 2]].concat();
    fs::write(&events_path, &torn).unwrap();

    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let fence = |provider, route| {
        journal.append_clear_fenced("peer", &[(provider, route)], now, &mut || Ok(first.clone()))
    };
    assert!(matches!(
        fence("anthropic", "messages"),
        Err(StoreError::Damaged { .. })
    ));
    drop(guard);
    let invalid_utf8 = [&clean[..], b"{\"reason\":\"\xff"].concat();
    fs::write(&events_path, &invalid_utf8).unwrap();
    assert!(matches!(
        fence("openai", "responses"),
        Err(StoreError::Damaged {
            damage: crate::Damage::MalformedJson { .. },
            ..
        })
    ));
    fs::write(&events_path, [&torn[..], b"\n"].concat()).unwrap();
    assert!(matches!(
        fence("openai", "responses"),
        Err(StoreError::Damaged { .. })
    ));
    fs::write(&events_path, &torn).unwrap();

    // A cached durable tip beyond the complete prefix makes the same tail
    // evidence of damage instead of an unfinished append.
    let tip_path = events_path.with_file_name("tip.json");
    let prefix_tip = fs::read(&tip_path).unwrap();
    fs::write(&events_path, &clean).unwrap();
    journal
        .event_log()
        .append_envelopes(
            run_id,
            (2, &committed.event_hash),
            std::slice::from_ref(&next),
        )
        .unwrap();
    fs::write(&events_path, &torn).unwrap();
    assert!(matches!(
        fence("openai", "responses"),
        Err(StoreError::Damaged { .. })
    ));
    fs::write(&tip_path, prefix_tip).unwrap();

    assert!(matches!(
        fence("openai", "responses"),
        Err(StoreError::Queue(QueueRefusal::StartHeld(hold))) if hold.route == "responses"
    ));
    assert_eq!(
        fence("anthropic", "messages").unwrap().event_hash,
        first.event_hash
    );
    assert_eq!(fs::read(&events_path).unwrap(), torn);
    assert!(matches!(
        journal.load_verified(run_id),
        Err(StoreError::Damaged { .. })
    ));
}

/// `run_id` started in `log`, and the wait-bearing failure that would follow.
pub(super) fn started_before_a_wait(
    log: &impl EventLog,
    run_id: &str,
) -> (EventEnvelope, EventEnvelope) {
    let manifest = super::sample_manifest(run_id);
    let first = run_started(run_id, run_id, &manifest);
    log.create_run_with_events(run_id, &manifest, std::slice::from_ref(&first))
        .unwrap();
    let wait = wait_terminal_ev(run_id, 2, &first.event_hash, "openai", "responses");
    (first, wait)
}

#[test]
fn append_error_after_committing_wait_keeps_the_writer_marker() {
    let dir = tempfile::tempdir().unwrap();
    let run_id = "post-write";
    let journal = Journal::new(
        super::MemEventLog::default(),
        super::MemProjectionStore::default(),
        SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap(),
    )
    .unwrap();
    let (first, wait) = started_before_a_wait(journal.event_log(), run_id);
    journal
        .event_log()
        .after_append
        .replace(Some(StoreError::SymlinkRefused(dir.path().into())));
    assert!(matches!(
        journal.append_envelopes_if_head(run_id, (1, &first.event_hash), std::slice::from_ref(&wait)),
        Err(StoreError::SymlinkRefused(path)) if path == dir.path()
    ));
    assert_eq!(journal.head(run_id).unwrap(), (2, wait.event_hash));
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![(run_id.into(), 2)]
    );
    assert_eq!(journal.sync_pending_cooldowns().unwrap(), 1);
}

#[test]
fn pending_cooldown_rejects_malformed_writer_keys() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("queue.db");
    let coord = SqliteCoordinationStore::open(&db).unwrap();
    let raw = rusqlite::Connection::open(db).unwrap();

    for writer in ["", "alice:peer"] {
        let err = coord.mark_cooldown_pending_writer("run", 2, writer);
        assert!(matches!(err, Err(StoreError::Io(err))
            if err.kind() == std::io::ErrorKind::InvalidData
                && err.to_string() == format!("invalid pending_cooldown writer_id '{writer}'")));
        assert_eq!(coord.pending_cooldown_runs().unwrap(), []);
    }

    for suffix in ["alice", "alice:", "bob:run"] {
        let key = format!("pending_cooldown_v2:{suffix}");
        raw.execute(
            "INSERT INTO meta (key, value) VALUES (?1, 'v2:2:alice')",
            [&key],
        )
        .unwrap();
        let err = coord.pending_cooldown_runs();
        assert!(matches!(err, Err(StoreError::Io(err))
            if err.kind() == std::io::ErrorKind::InvalidData
                && err.to_string() == format!("invalid pending_cooldown_v2 key '{key}'")));
        raw.execute("DELETE FROM meta WHERE key = ?1", [&key])
            .unwrap();
    }
}

#[test]
fn a_new_cooldown_mark_replaces_a_malformed_legacy_value() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("queue.db");
    let coord = SqliteCoordinationStore::open(&db).unwrap();
    rusqlite::Connection::open(db)
        .unwrap()
        .execute(
            "INSERT INTO meta (key, value) VALUES ('pending_cooldown:run', 'incomplete')",
            [],
        )
        .unwrap();
    coord.mark_cooldown_pending("run", 9).unwrap();
    assert_eq!(coord.pending_cooldown_runs().unwrap(), [("run".into(), 9)]);
}

#[test]
fn boxed_coordination_clears_its_writer_and_records_handled_lift() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("queue.db");
    let coord: Box<dyn CoordinationStore> = Box::new(SqliteCoordinationStore::open(&db).unwrap());
    let run = "awaiting";
    coord.mark_cooldown_pending_writer(run, 3, "peer").unwrap();
    coord.mark_cooldown_pending_writer(run, 4, "mine").unwrap();
    coord.clear_cooldown_pending_writer(run, "mine").unwrap();
    assert_eq!(coord.pending_cooldown_runs().unwrap(), [(run.into(), 3)]);

    coord.mark_lift_handled(run, "cmd-1").unwrap();
    assert!(coord.is_lift_handled(run, "cmd-1").unwrap());
    assert!(!coord.is_lift_handled(run, "cmd-2").unwrap());
    rusqlite::Connection::open(db)
        .unwrap()
        .execute("UPDATE meta SET value = '7' WHERE key = 'queue_schema'", [])
        .unwrap();
    assert!(matches!(
        coord.mark_lift_handled(run, "cmd-2"),
        Err(StoreError::Queue(QueueRefusal::LiftUnstorable))
    ));
}
