//! Regression tests for Slice 2B residuals (`1455b3`): `FsEventLog` tip
//! terminal verification (Item 5), O(1) `tip.json` + per-attempt `marked/` +
//! post-sync `ENOSPC` safety (Item 15), and SQLite port cooldown `held_rows`
//! accounting, pending-cooldown markers, latches, claim generation, and lift
//! grants (Items 3, 4, 8, 9).

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::Held;
use serde_json::{json, Value};
use time::OffsetDateTime;

use crate::ports::{
    ClaimCandidate, ClaimOutcome, ClaimRequest, CoordinationStore, EventLog, FsEventLog, Judgement,
    NewEvent,
};
use crate::{Attribution, EntryId, NewEntry, NewLiftGrant, Seen, StoreError};

pub(super) fn seal(
    run_id: &str,
    seq: u64,
    prev: &str,
    event_type: EventType,
    payload: Value,
    attempt_id: Option<&str>,
    ts: &str,
) -> EventEnvelope {
    NewEvent {
        event_type,
        payload,
        causation_id: None,
        attempt_id,
        ts,
    }
    .seal(run_id, seq, format!("ev-{run_id}-{seq}"), prev)
}

#[test]
fn fs_event_log_verifies_tip_terminal_against_tail_and_refuses_post_terminal_append() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path()).unwrap();
    let manifest = json!({"engine": "0.17.0", "feature": "term-tip"});

    for (run_id, term_type, term_payload, bogus_terminal) in [
        (
            "r-stopped",
            EventType::RunStopped,
            json!({"reason": "op"}),
            Value::Null,
        ),
        (
            "r-completed",
            EventType::RunCompleted,
            json!({}),
            Value::Null,
        ),
        (
            "r-wrong-term",
            EventType::RunStopped,
            json!({"reason": "op"}),
            json!("completed"),
        ),
    ] {
        let e1 = seal(
            run_id,
            1,
            ZERO_HASH,
            EventType::RunStarted,
            json!({"feature": "term-tip", "manifest": manifest}),
            None,
            "2026-12-06T00:00:01Z",
        );
        let e2 = seal(
            run_id,
            2,
            &e1.event_hash,
            term_type,
            term_payload,
            None,
            "2026-12-06T00:00:02Z",
        );
        log.create_run_with_events(run_id, &manifest, &[e1, e2.clone()])
            .unwrap();

        let tip_path = dir.path().join(run_id).join("tip.json");
        let mut tip_val: Value = serde_json::from_slice(&fs::read(&tip_path).unwrap()).unwrap();
        tip_val["terminal"] = bogus_terminal;
        fs::write(&tip_path, serde_json::to_vec(&tip_val).unwrap()).unwrap();

        let e3 = seal(
            run_id,
            3,
            &e2.event_hash,
            EventType::EffectStarted,
            json!({"effect_id": "fx-1", "attempt_id": "att-1", "phase": "work", "kind": "seat"}),
            Some("att-1"),
            "2026-12-06T00:00:03Z",
        );
        let err = log
            .append_envelopes(run_id, (2, &e2.event_hash), &[e3])
            .unwrap_err();
        assert!(
            matches!(
                err,
                StoreError::AfterTerminal {
                    event_type: EventType::EffectStarted,
                    ..
                }
            ),
            "expected AfterTerminal for {run_id}, got {err:?}"
        );
    }

    log.create_run("r-empty", &manifest).unwrap();
    let empty_tip = dir.path().join("r-empty/tip.json");
    let mut tip_val: Value = serde_json::from_slice(&fs::read(&empty_tip).unwrap()).unwrap();
    tip_val["terminal"] = json!("stopped");
    fs::write(&empty_tip, serde_json::to_vec(&tip_val).unwrap()).unwrap();
    assert_eq!(log.head("r-empty").unwrap(), (0, ZERO_HASH.to_string()));
}

#[test]
fn fs_event_log_keeps_tip_o1_with_per_attempt_marked_files_and_handles_post_sync_enospc() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path()).unwrap();
    let manifest = json!({"engine": "0.17.0", "feature": "o1-tip"});
    let run_id = "r-o1-marked";

    let e1 = seal(
        run_id,
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "o1-tip", "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    );
    let mk_cp = |att: &str| {
        let mut p = super::panel_member_checkpoint();
        p["attempt_id"] = json!(att);
        p
    };
    let cp0 = seal(
        run_id,
        2,
        &e1.event_hash,
        EventType::EffectCheckpointed,
        mk_cp("att-000"),
        Some("att-000"),
        "2026-12-06T00:00:02Z",
    );
    log.create_run_with_events(run_id, &manifest, &[e1, cp0.clone()])
        .unwrap();

    let tip_path = dir.path().join(run_id).join("tip.json");
    let tip_after_1 = fs::read(&tip_path).unwrap();
    let tip_json: Value = serde_json::from_slice(&tip_after_1).unwrap();
    assert!(tip_json.get("marked_members").is_none());

    let mut seq = 2u64;
    let mut prev = cp0.event_hash.clone();
    for i in 1..=40u64 {
        let attempt = format!("att-{i:03}");
        let cp = seal(
            run_id,
            seq + 1,
            &prev,
            EventType::EffectCheckpointed,
            mk_cp(&attempt),
            Some(&attempt),
            "2026-12-06T00:00:03Z",
        );
        log.append_envelopes(run_id, (seq, &prev), std::slice::from_ref(&cp))
            .unwrap();
        seq = cp.seq;
        prev = cp.event_hash;
    }
    let tip_after_41 = fs::read(&tip_path).unwrap();
    assert!(
        (tip_after_41.len() as isize - tip_after_1.len() as isize).abs() <= 16,
        "tip.json grew across 40 marked attempts: {} vs {}",
        tip_after_1.len(),
        tip_after_41.len()
    );

    fs::remove_file(&tip_path).unwrap();
    fs::remove_dir_all(dir.path().join(run_id).join("marked")).unwrap();
    log.append_envelopes(run_id, (seq, &prev), &[]).unwrap();
    assert!(tip_path.exists());
    assert!(dir.path().join(run_id).join("marked").is_dir());

    verify_post_sync_enospc_recovery(&log, run_id, seq, &prev);
}

fn verify_post_sync_enospc_recovery(log: &FsEventLog, run_id: &str, seq: u64, prev: &str) {
    let next = seal(
        run_id,
        seq + 1,
        prev,
        EventType::PhaseEntered,
        json!({"phase": "review"}),
        None,
        "2026-12-06T00:00:04Z",
    );
    let lag = log
        .append_envelopes_with_tip(
            run_id,
            (seq, prev),
            std::slice::from_ref(&next),
            || {},
            |_, _| Err(StoreError::Io(io::Error::from_raw_os_error(28))),
        )
        .unwrap_err();
    assert!(
        matches!(lag, StoreError::ProjectionLag { run_id: ref r, committed_head: Some(ref head), .. }
            if r == run_id && head.0 == next.seq && head.1 == next.event_hash)
    );
    assert!(!lag.is_contention());

    assert_eq!(
        log.head(run_id).unwrap(),
        (next.seq, next.event_hash.clone())
    );

    let dup_err = log
        .append_envelopes(run_id, (seq, prev), std::slice::from_ref(&next))
        .unwrap_err();
    assert!(matches!(
        dup_err,
        StoreError::HeadMoved { expected_seq, found_seq } if expected_seq == seq && found_seq == next.seq
    ));

    let after = seal(
        run_id,
        next.seq + 1,
        &next.event_hash,
        EventType::PhaseEntered,
        json!({"phase": "done"}),
        None,
        "2026-12-06T00:00:05Z",
    );
    log.append_envelopes(
        run_id,
        (next.seq, &next.event_hash),
        std::slice::from_ref(&after),
    )
    .unwrap();
    assert_eq!(
        log.read_stream(run_id, 1).unwrap().len(),
        after.seq as usize
    );
}

#[test]
fn fs_event_log_post_sync_readonly_marked_dir_returns_projection_lag() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path()).unwrap();
    let manifest = json!({"engine": "0.17.0", "feature": "o1-tip"});
    let mk_cp = |att: &str| {
        let mut p = super::panel_member_checkpoint();
        p["attempt_id"] = json!(att);
        p
    };
    log.create_run("r-ro", &manifest).unwrap();
    let ro_dir = dir.path().join("r-ro");
    let e_ro1 = seal(
        "r-ro",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "o1-tip", "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    );
    let e_ro2 = seal(
        "r-ro",
        2,
        &e_ro1.event_hash,
        EventType::EffectCheckpointed,
        mk_cp("att-ro"),
        Some("att-ro"),
        "2026-12-06T00:00:02Z",
    );
    let mut perms = fs::metadata(&ro_dir).unwrap().permissions();
    perms.set_mode(0o555);
    fs::set_permissions(&ro_dir, perms).unwrap();
    let ro_res = log.append_envelopes("r-ro", (0, ZERO_HASH), &[e_ro1, e_ro2]);
    let mut perms = fs::metadata(&ro_dir).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&ro_dir, perms).unwrap();
    assert!(matches!(ro_res, Err(StoreError::ProjectionLag { .. })));

    // Also cover write_atomic_file error when marked/ exists but is read-only.
    let marked = ro_dir.join("marked");
    fs::create_dir_all(&marked).unwrap();
    let e_ro3 = seal(
        "r-ro",
        3,
        &log.head("r-ro").unwrap().1,
        EventType::EffectCheckpointed,
        mk_cp("att-ro2"),
        Some("att-ro2"),
        "2026-12-06T00:00:03Z",
    );
    let mut mp = fs::metadata(&marked).unwrap().permissions();
    mp.set_mode(0o555);
    fs::set_permissions(&marked, mp).unwrap();
    let ro_m = log.append_envelopes(
        "r-ro",
        (2, &log.head("r-ro").unwrap().1),
        std::slice::from_ref(&e_ro3),
    );
    let mut mp = fs::metadata(&marked).unwrap().permissions();
    mp.set_mode(0o755);
    fs::set_permissions(&marked, mp).unwrap();
    assert!(matches!(ro_m, Err(StoreError::ProjectionLag { .. })));
}

fn enqueue_simple(journal: &crate::ports::DynJournal, priority: i64, ts: &str) -> crate::EntryId {
    journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: "{}",
                priority,
                waits: &[],
            },
            ts,
        )
        .unwrap()
}

fn claim_one(journal: &crate::ports::DynJournal, worker: &str, generation: crate::Generation) {
    let ask = ClaimRequest {
        worker,
        generation,
        now: "2026-12-06T00:00:02Z",
    };
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    assert!(matches!(
        journal.coordination().claim_next(&ask, &mut admit).unwrap(),
        ClaimOutcome::Claimed(_)
    ));
}

#[test]
fn sqlite_coordination_counts_only_active_held_rows_persists_held_kind_pending_latch_claim_gen_and_lifts(
) {
    let dir = tempfile::tempdir().unwrap();
    let journal = super::slice2b::open_split_dyn(dir.path());

    let manifest = json!({"engine": "0.17.0", "feature": "held-acct"});
    let e1 = journal
        .start_run(
            "r-held",
            &manifest,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "held-acct", "manifest": manifest}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();

    // Terminal with ONE ordinary future wait and ONE EXPIRED held wait:
    // ordinary row writes (inserted == 1), expired held row skips -> held == 0, active_held == 0!
    let mixed = journal
        .append_if_head(
            "r-held",
            (1, &e1.event_hash),
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "fx-1",
                    "attempt_id": "att-1",
                    "error": "429",
                    "waits": [
                        {
                            "site": "ordinary-site",
                            "provider": "anthropic",
                            "route": "sonnet",
                            "until": "2026-12-06T01:00:00Z",
                            "words": "ordinary",
                            "seconds": 3600,
                            "rounds": 1
                        },
                        {
                            "site": "expired-held-site",
                            "provider": "anthropic",
                            "route": "opus",
                            "until": "2026-12-05T23:00:00Z",
                            "words": "expired held",
                            "retry_after_seconds": 3600,
                            "seconds": 3600,
                            "rounds": 1,
                            "held": true,
                            "max_seconds": 60
                        }
                    ]
                }),
                causation_id: Some(&e1.event_id),
                attempt_id: Some("att-1"),
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![("r-held".to_string(), mixed.seq)]
    );

    let applied_mixed = journal
        .apply_cooldowns_counted("r-held", std::slice::from_ref(&mixed))
        .unwrap();
    assert_eq!((applied_mixed.inserted, applied_mixed.active_held), (1, 0));
    assert!(journal
        .coordination()
        .cooldown_held_rounds("r-held", mixed.seq, "expired-held-site")
        .unwrap()
        .is_empty());

    verify_active_held_and_pending_sync(&journal, &mixed);
}

fn verify_active_held_and_pending_sync(journal: &crate::ports::DynJournal, mixed: &EventEnvelope) {
    let active_held = journal
        .append_if_head(
            "r-held",
            (2, &mixed.event_hash),
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "fx-2",
                    "attempt_id": "att-2",
                    "error": "429",
                    "waits": [{
                        "site": "held-site",
                        "provider": "anthropic",
                        "route": "haiku",
                        "until": "2026-12-06T02:00:00Z",
                        "words": "active held",
                        "retry_after_seconds": 7200,
                        "seconds": 7200,
                        "rounds": 1,
                        "held": true,
                        "max_seconds": 120
                    }]
                }),
                causation_id: Some(&mixed.event_id),
                attempt_id: Some("att-2"),
                ts: "2026-12-06T00:00:03Z",
            },
        )
        .unwrap();
    let applied_held = journal
        .apply_cooldowns_counted("r-held", std::slice::from_ref(&active_held))
        .unwrap();
    assert_eq!((applied_held.inserted, applied_held.active_held), (1, 1));
    assert_eq!(
        journal
            .coordination()
            .cooldown_held_rounds("r-held", active_held.seq, "held-site")
            .unwrap()
            .get(&1),
        Some(&Held { max_seconds: 120 })
    );
    let reapplied = journal
        .apply_cooldowns_counted("r-held", std::slice::from_ref(&active_held))
        .unwrap();
    assert_eq!((reapplied.inserted, reapplied.active_held), (0, 1));
    journal
        .coordination()
        .clear_cooldown_pending("r-held", active_held.seq)
        .unwrap();
    assert!(journal
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());

    journal
        .coordination()
        .mark_cooldown_pending("r-held", active_held.seq)
        .unwrap();
    assert_eq!(journal.sync_pending_cooldowns().unwrap(), 0);
    assert!(journal
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());
}

#[test]
fn sqlite_coordination_persists_claim_generation_latches_and_lifts() {
    let dir = tempfile::tempdir().unwrap();
    let journal = super::slice2b::open_split_dyn(dir.path());
    let id = enqueue_simple(&journal, 10, "2026-12-06T00:00:01Z");
    assert_eq!(
        journal
            .coordination()
            .queue_entry_claim_generation(id)
            .unwrap(),
        None
    );
    let gen = journal.coordination().dispatch_hold(1234).unwrap();
    claim_one(&journal, "w-1", gen);
    assert_eq!(
        journal
            .coordination()
            .queue_entry_claim_generation(id)
            .unwrap(),
        Some(gen)
    );

    let id2 = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: "{}",
                priority: 5,
                waits: &[],
            },
            "2026-12-06T00:00:03Z",
        )
        .unwrap();
    let by = Attribution {
        operator: "disp",
        reason: "realm drift",
    };
    journal
        .coordination()
        .queue_latch(id2, r#"{"realm":"r"}"#, Seen::default(), by)
        .unwrap();
    assert!(journal
        .coordination()
        .queue_entry(id2)
        .unwrap()
        .latch
        .is_some());

    let now = OffsetDateTime::now_utc();
    let grant = NewLiftGrant {
        command_id: "cmd-1",
        run_id: "r-held",
        effect_id: "fx-2",
        site: "held-site",
        rounds: 1,
        probe: "probe-1",
        provider: "anthropic",
        route: "haiku",
        until_at: now + time::Duration::hours(1),
        operator: "op",
        reason: "quota restored",
    };
    let ids = journal.coordination().grant_lifts(&[grant], now).unwrap();
    assert_eq!(ids.len(), 1);
    let lifts = journal
        .coordination()
        .effect_lifts("r-held", "fx-2")
        .unwrap();
    assert_eq!(lifts.unconsumed.len(), 1);
    assert_eq!(lifts.unconsumed[0].probe, "probe-1");
    assert_eq!(
        journal
            .coordination()
            .queue_entry_claim_generation(EntryId(999))
            .unwrap(),
        None
    );
}

#[test]
fn fs_event_log_marked_rebuilt_and_missing_paths_and_start_run_fenced() {
    let dir = tempfile::tempdir().unwrap();
    let journal = super::slice2b::open_split_dyn(dir.path());

    let manifest = json!({"engine": "0.17.0", "feature": "fenced-cov"});
    let id = enqueue_simple(&journal, 10, "2026-12-06T00:00:01Z");
    let gen = journal.coordination().dispatch_hold(42).unwrap();
    let stale_lease = crate::ports::ClaimLease {
        entry: id,
        worker: "w-1",
        generation: gen,
    };
    let sup = journal
        .start_run_fenced(
            "r-sup",
            &manifest,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "fenced-cov", "manifest": manifest}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
            stale_lease,
        )
        .unwrap_err();
    assert!(matches!(sup, StoreError::Queue(crate::QueueRefusal::Superseded(g)) if g == gen));

    claim_one(&journal, "w-1", gen);
    let e1 = journal
        .start_run_fenced(
            "r-ok",
            &manifest,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "fenced-cov", "manifest": manifest}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:02Z",
            },
            stale_lease,
        )
        .unwrap();

    // Wait-bearing batch through append_envelopes_if_head marks pending cooldown.
    let wait_ev = seal(
        "r-ok",
        2,
        &e1.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-w",
            "attempt_id": "att-w",
            "error": "429",
            "waits": [{"provider": "anthropic", "route": "sonnet", "words": "429", "seconds": 60, "until": "2099-01-01T00:00:00Z", "rounds": 1}]
        }),
        Some("att-w"),
        "2026-12-06T00:00:03Z",
    );
    journal
        .append_envelopes_if_head("r-ok", (1, &e1.event_hash), std::slice::from_ref(&wait_ev))
        .unwrap();
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![("r-ok".to_string(), wait_ev.seq)]
    );
}

#[test]
fn fs_event_log_marked_members_rebuilt_empty_dir_and_symlink_edges() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path()).unwrap();
    let manifest = super::sample_manifest("mk-cov");
    let e1 = seal(
        "r-m",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "mk-cov", "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    );
    log.create_run_with_events("r-m", &manifest, std::slice::from_ref(&e1))
        .unwrap();

    // 1. Tip-present path with NO marked/ dir yet when settling an effect.
    let e2 = seal(
        "r-m",
        2,
        &e1.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-1",
            "attempt_id": "att-none",
            "error": "boom",
            "settled_members": {"alpha": {"result": "pass", "notes": "ok"}}
        }),
        Some("att-none"),
        "2026-12-06T00:00:02Z",
    );
    log.append_envelopes("r-m", (1, &e1.event_hash), std::slice::from_ref(&e2))
        .unwrap();

    // 2. Checkpoint att-1 (creates marked/), then settle att-other (no file for att-other).
    let mut cp_p = super::panel_member_checkpoint();
    cp_p["attempt_id"] = json!("att-1");
    let e3 = seal(
        "r-m",
        3,
        &e2.event_hash,
        EventType::EffectCheckpointed,
        cp_p,
        Some("att-1"),
        "2026-12-06T00:00:03Z",
    );
    log.append_envelopes("r-m", (2, &e2.event_hash), std::slice::from_ref(&e3))
        .unwrap();
    let e4 = seal(
        "r-m",
        4,
        &e3.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-3",
            "attempt_id": "att-other",
            "error": "boom",
            "settled_members": {"alpha": {"result": "pass", "notes": "ok"}}
        }),
        Some("att-other"),
        "2026-12-06T00:00:04Z",
    );
    log.append_envelopes("r-m", (3, &e3.event_hash), std::slice::from_ref(&e4))
        .unwrap();

    // 2b. Tip-present settle on att-1 reads non-empty marker file from marked/.
    let e4b = seal(
        "r-m",
        5,
        &e4.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-2",
            "attempt_id": "att-1",
            "error": "boom",
            "settled_members": {"alpha": {"result": "pass", "notes": "ok"}}
        }),
        Some("att-1"),
        "2026-12-06T00:00:05Z",
    );
    log.append_envelopes("r-m", (4, &e4.event_hash), std::slice::from_ref(&e4b))
        .unwrap();

    assert_rebuilt_marked_and_symlink_refusal(dir.path(), &log, &e4b);
}

fn assert_rebuilt_marked_and_symlink_refusal(
    root: &std::path::Path,
    log: &FsEventLog,
    e4b: &EventEnvelope,
) {
    // 3. Remove tip.json so append takes rebuilt path and exercises filter_marked
    //    for both a matching attempt (att-1) and a non-matching attempt (att-2).
    fs::remove_file(root.join("r-m/tip.json")).unwrap();
    let e5 = seal(
        "r-m",
        6,
        &e4b.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-2",
            "attempt_id": "att-2",
            "error": "boom",
            "settled_members": {"beta": {"result": "pass", "notes": "ok"}}
        }),
        Some("att-2"),
        "2026-12-06T00:00:05Z",
    );
    log.append_envelopes("r-m", (5, &e4b.event_hash), std::slice::from_ref(&e5))
        .unwrap();
    fs::remove_file(root.join("r-m/tip.json")).unwrap();
    let e5b = seal(
        "r-m",
        7,
        &e5.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-2",
            "attempt_id": "att-1",
            "error": "boom",
            "settled_members": {"alpha": {"result": "pass", "notes": "ok"}}
        }),
        Some("att-1"),
        "2026-12-06T00:00:06Z",
    );
    log.append_envelopes("r-m", (6, &e5.event_hash), std::slice::from_ref(&e5b))
        .unwrap();

    // 4. Plant a directory then a symlink inside marked/ for att-1 -> read_marker_set
    //    covers non-NotFound StoreError::Io and SymlinkRefused branches.
    let marked_dir = root.join("r-m/marked");
    let marker_file = fs::read_dir(&marked_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| fs::read_to_string(p).unwrap().contains("alpha"))
        .unwrap();
    let e6 = seal(
        "r-m",
        8,
        &e5b.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-2",
            "attempt_id": "att-1",
            "error": "boom",
            "settled_members": {"alpha": {"result": "pass", "notes": "ok"}}
        }),
        Some("att-1"),
        "2026-12-06T00:00:07Z",
    );
    fs::remove_file(&marker_file).unwrap();
    fs::create_dir(&marker_file).unwrap();
    let non_reg = log
        .append_envelopes("r-m", (7, &e5b.event_hash), std::slice::from_ref(&e6))
        .unwrap_err();
    assert!(matches!(non_reg, StoreError::Io(_)));
    fs::remove_dir(&marker_file).unwrap();
    let decoy = root.join("decoy.json");
    fs::write(&decoy, "[]").unwrap();
    std::os::unix::fs::symlink(&decoy, &marker_file).unwrap();
    let sym = log
        .append_envelopes("r-m", (7, &e5b.event_hash), std::slice::from_ref(&e6))
        .unwrap_err();
    assert!(matches!(sym, StoreError::SymlinkRefused(_)));

    // 5. Tamper payload byte of tail line without changing length or stored event_hash
    //    -> verify_nonempty_tip rejects mismatched compute_hash() and falls back to full verify.
    fs::remove_file(&marker_file).unwrap();
    let events_path = root.join("r-m/events.ndjson");
    let raw_events = fs::read_to_string(&events_path).unwrap();
    let pos = raw_events.rfind(r#""boom""#).unwrap();
    let mut tampered = raw_events.clone();
    tampered.replace_range(pos..pos + 6, r#""doom""#);
    assert_eq!(tampered.len(), raw_events.len());
    fs::write(&events_path, tampered).unwrap();
    let hash_err = log
        .append_envelopes("r-m", (7, &e5b.event_hash), std::slice::from_ref(&e6))
        .unwrap_err();
    assert!(matches!(hash_err, StoreError::Chain(_)));
}

#[test]
fn split_coordination_effect_lifts_refuses_non_runs_foreign_key_violation() {
    use crate::ports::{CoordinationStore, SqliteCoordinationStore};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("queue.db");
    let coord = SqliteCoordinationStore::open(&db).unwrap();
    let raw = rusqlite::Connection::open(&db).unwrap();
    raw.execute_batch(
        "PRAGMA foreign_keys = OFF;
         INSERT INTO provider_lift_probes
           (kind, probe, lift, run_id, effect_id, site, rounds, provider, route, cleared_through_seq, started_at)
         VALUES ('start', 'p1', 9999, 'r-fk', 'fx-1', 's', 1, 'anthropic', 'opus', 1, 1700000000);",
    )
    .unwrap();
    let err = coord.effect_lifts("r-fk", "fx-1").unwrap_err();
    assert!(matches!(
        err,
        StoreError::Queue(crate::QueueRefusal::TableConstraint(_))
    ));
}

pub(super) fn run_started(run_id: &str, feature: &str, manifest: &Value) -> EventEnvelope {
    seal(
        run_id,
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": feature, "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    )
}

pub(super) fn open_cooldown_journal(
    dir: &std::path::Path,
) -> crate::ports::Journal<
    FsEventLog,
    crate::ports::SqliteProjectionStore,
    crate::ports::SqliteCoordinationStore,
> {
    crate::ports::Journal::new(
        FsEventLog::open(dir.join("runs")).unwrap(),
        crate::ports::SqliteProjectionStore::open(dir.join("index.db")).unwrap(),
        crate::ports::SqliteCoordinationStore::open(dir.join("queue.db")).unwrap(),
    )
    .unwrap()
}

fn start_simple_run(
    journal: &crate::ports::DynJournal,
    run_id: &str,
    feature: &str,
    manifest: &Value,
) -> EventEnvelope {
    journal
        .start_run(
            run_id,
            manifest,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": feature, "manifest": manifest}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap()
}

fn wait_terminal_ev(
    run_id: &str,
    seq: u64,
    prev_hash: &str,
    provider: &str,
    route: &str,
) -> EventEnvelope {
    let att = format!("att-{seq}");
    seal(
        run_id,
        seq,
        prev_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": format!("eff-{seq}"),
            "attempt_id": att,
            "error": "429",
            "waits": [{
                "provider": provider,
                "route": route,
                "until": "2099-01-01T00:00:00Z",
                "words": "rate limited",
                "seconds": 3600,
                "rounds": 1
            }]
        }),
        Some(&att),
        "2026-12-06T00:00:02Z",
    )
}

#[test]
fn pending_cooldown_marker_cleared_only_after_peer_commits_target_seq() {
    let dir = tempfile::tempdir().unwrap();
    let journal = super::slice2b::open_split_dyn(dir.path());
    let manifest = json!({"engine": "0.17.0", "feature": "pending-cond"});
    let e1 = start_simple_run(&journal, "r-peer-b", "pending-cond", &manifest);

    // Run B holds the cooldown-append shared lock and marks pending for seq 2
    // BEFORE appending seq 2 to the event log.
    let writer_lock = journal.coordination().lock_cooldown_append().unwrap();
    journal
        .coordination()
        .mark_cooldown_pending("r-peer-b", 2)
        .unwrap();
    // Peer A syncs while B is live pre-append -> stream head is still 1 < 2, so B's marker MUST stay!
    assert_eq!(journal.sync_pending_cooldowns().unwrap(), 0);
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![("r-peer-b".to_string(), 2)]
    );

    // Run B appends its cooldown terminal at seq 2 directly to EventLog (simulating crash before apply_cooldowns).
    drop(writer_lock);
    let wait_ev = wait_terminal_ev("r-peer-b", 2, &e1.event_hash, "openai", "responses");
    journal
        .event_log()
        .append_envelopes(
            "r-peer-b",
            (1, &e1.event_hash),
            std::slice::from_ref(&wait_ev),
        )
        .unwrap();

    // Next sync sees head 2 >= target 2 -> applies cooldown AND clears marker.
    assert_eq!(journal.sync_pending_cooldowns().unwrap(), 1);
    assert!(journal
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());

    // Newer marker (target 3) is never erased by clearing through seq 2.
    journal
        .coordination()
        .mark_cooldown_pending("r-peer-b", 3)
        .unwrap();
    journal
        .coordination()
        .clear_cooldown_pending("r-peer-b", 2)
        .unwrap();
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![("r-peer-b".to_string(), 3)]
    );

    // Writer B's pending marker is isolated by writer_id: a contending writer C
    // getting HeadMoved rolls back ONLY C's marker and NEVER erases writer B's
    // live marker; the next sync_pending_cooldowns drains and clears B's marker.
    journal
        .coordination()
        .clear_cooldown_pending("r-peer-b", 3)
        .unwrap();
    journal
        .coordination()
        .mark_cooldown_pending_writer("r-peer-b", 2, "writer-b")
        .unwrap();
    let err = journal
        .append_envelopes_if_head("r-peer-b", (1, &e1.event_hash), &[wait_ev])
        .unwrap_err();
    assert!(matches!(err, StoreError::HeadMoved { .. }));
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![("r-peer-b".to_string(), 2)]
    );
    assert_eq!(journal.sync_pending_cooldowns().unwrap(), 0);
    assert!(journal
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());
}

#[test]
fn append_clear_fenced_rechecks_and_syncs_pending_peer_inside_tx() {
    let dir = tempfile::tempdir().unwrap();
    let journal = super::slice2b::open_split_dyn(dir.path());
    let manifest = json!({"engine": "0.17.0", "feature": "fenced-sync"});
    let e1 = start_simple_run(&journal, "r-peer-c", "fenced-sync", &manifest);
    journal
        .coordination()
        .mark_cooldown_pending("r-peer-c", 2)
        .unwrap();
    let wait_ev = wait_terminal_ev("r-peer-c", 2, &e1.event_hash, "anthropic", "messages");
    journal
        .event_log()
        .append_envelopes("r-peer-c", (1, &e1.event_hash), &[wait_ev])
        .unwrap();

    // `append_clear_fenced` syncs pending markers inside its IMMEDIATE tx and refuses StartHeld.
    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let mut ran_append = false;
    let err = journal
        .append_clear_fenced("r-run-a", &[("anthropic", "messages")], now, &mut || {
            ran_append = true;
            unreachable!()
        })
        .unwrap_err();
    assert!(!ran_append);
    assert!(matches!(
        err,
        StoreError::Queue(crate::QueueRefusal::StartHeld(_))
    ));
    assert!(journal
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());
    let active = journal
        .coordination()
        .active_cooldowns("2027-01-01T00:00:00Z")
        .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].provider, "anthropic");
}

#[test]
fn fs_log_post_terminal_operator_tail_ignores_tampered_null_terminal_in_tip() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let manifest = json!({"engine": "0.17.0", "feature": "post-term-tip"});

    for (run_id, tail_type, tail_payload) in [
        (
            "r-post-cmd",
            EventType::OperatorCommanded,
            json!({"command_id": "c-1", "command": "classify", "operator": "op", "args": {}}),
        ),
        (
            "r-post-rej",
            EventType::OperatorRejected,
            json!({"command_id": "c-1", "operator": "op", "reason": "already_terminal"}),
        ),
    ] {
        log.create_run(run_id, &manifest).unwrap();
        let e1 = seal(
            run_id,
            1,
            ZERO_HASH,
            EventType::RunStarted,
            json!({"feature": "post-term-tip", "manifest": manifest}),
            None,
            "2026-12-06T00:00:01Z",
        );
        let e2 = seal(
            run_id,
            2,
            &e1.event_hash,
            EventType::RunStopped,
            json!({"reason": "operator stop"}),
            None,
            "2026-12-06T00:00:02Z",
        );
        let e3 = seal(
            run_id,
            3,
            &e2.event_hash,
            tail_type,
            tail_payload,
            None,
            "2026-12-06T00:00:03Z",
        );
        log.append_envelopes(run_id, (0, ZERO_HASH), &[e1, e2, e3.clone()])
            .unwrap();

        let tip_path = dir.path().join("runs").join(run_id).join("tip.json");
        let mut tip_json: Value = serde_json::from_slice(&fs::read(&tip_path).unwrap()).unwrap();
        assert_eq!(tip_json["terminal"]["status"], json!("stopped"));
        tip_json["terminal"] = Value::Null;
        fs::write(&tip_path, serde_json::to_vec(&tip_json).unwrap()).unwrap();

        let bad = seal(
            run_id,
            4,
            &e3.event_hash,
            EventType::EffectStarted,
            json!({"effect_id": "eff-after", "attempt_id": "att-after"}),
            Some("att-after"),
            "2026-12-06T00:00:04Z",
        );
        let err = log
            .append_envelopes(run_id, (3, &e3.event_hash), &[bad])
            .unwrap_err();
        assert!(matches!(
            err,
            StoreError::AfterTerminal {
                status: brokkr_core::fold::Status::Stopped,
                event_type: EventType::EffectStarted,
                ..
            }
        ));
    }
}

#[test]
fn fs_log_missing_marked_file_or_dir_rebuilds_from_log_and_refuses_invalid_settled() {
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let manifest = json!({"engine": "0.17.0", "feature": "missing-marked"});
    let run_id = "r-missing-marked";
    log.create_run(run_id, &manifest).unwrap();
    let e1 = seal(
        run_id,
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "missing-marked", "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    );
    let e2 = seal(
        run_id,
        2,
        &e1.event_hash,
        EventType::EffectCheckpointed,
        super::panel_member_checkpoint(),
        Some("att-1"),
        "2026-12-06T00:00:02Z",
    );
    log.append_envelopes(run_id, (0, ZERO_HASH), &[e1, e2.clone()])
        .unwrap();

    let marked_dir = dir.path().join("runs").join(run_id).join("marked");
    let marker_files: Vec<_> = fs::read_dir(&marked_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(marker_files.len(), 1);

    let bad_settled = seal(
        run_id,
        3,
        &e2.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "eff-1",
            "attempt_id": "att-1",
            "error": "panel partial",
            "settled_members": {"alpha": {"not_a_valid_record": true}}
        }),
        Some("att-1"),
        "2026-12-06T00:00:03Z",
    );
    fs::remove_file(&marker_files[0]).unwrap();
    let err = log
        .append_envelopes(
            run_id,
            (2, &e2.event_hash),
            std::slice::from_ref(&bad_settled),
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::SeatRecord(_)));

    fs::remove_dir_all(&marked_dir).unwrap();
    let err2 = log
        .append_envelopes(run_id, (2, &e2.event_hash), &[bad_settled])
        .unwrap_err();
    assert!(matches!(err2, StoreError::SeatRecord(_)));
}

#[test]
fn fs_log_read_stream_empty_suffix_skips_full_rehash_and_fails_closed_on_tampered_tip() {
    let dir = tempfile::tempdir().unwrap();
    let journal = super::slice2b::open_split_dyn(dir.path());
    let manifest = json!({"engine": "0.17.0", "feature": "empty-suffix"});
    let run_id = "r-empty-suffix";
    let mut head = start_simple_run(&journal, run_id, "empty-suffix", &manifest);
    for step in 2..=5u64 {
        head = journal
            .append_if_head(
                run_id,
                (head.seq, &head.event_hash),
                NewEvent {
                    event_type: EventType::PhaseEntered,
                    payload: json!({"phase": format!("p-{step}")}),
                    causation_id: Some(&head.event_id),
                    attempt_id: None,
                    ts: "2026-12-06T00:00:02Z",
                },
            )
            .unwrap();
    }

    let _ = crate::ports::fs_log::take_full_fs_loads();
    let suffix = journal
        .load_after(run_id, head.seq, &head.event_hash)
        .unwrap();
    assert!(suffix.is_empty());
    assert_eq!(crate::ports::fs_log::take_full_fs_loads(), 0);

    let run_dir = dir.path().join("runs").join(run_id);
    let events_path = run_dir.join("events.ndjson");
    let mut bytes = fs::read(&events_path).unwrap();
    bytes[1] = b'X';
    fs::write(&events_path, &bytes).unwrap();
    fs::write(run_dir.join("tip.json"), b"not-json").unwrap();

    let err = journal
        .event_log()
        .read_stream(run_id, head.seq + 1)
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::Damaged { .. } | StoreError::Chain(_)
    ));
    assert_eq!(crate::ports::fs_log::take_full_fs_loads(), 1);
}

#[test]
fn sqlite_port_claim_lease_spawn_repin_and_idempotent_lift_grants() {
    let dir = tempfile::tempdir().unwrap();
    let journal = super::slice2b::open_split_dyn(dir.path());
    let id = enqueue_simple(&journal, 10, "2026-12-06T00:00:01Z");
    assert!(!journal.coordination().queue_entry_spawned(id).unwrap());
    assert_eq!(
        journal.coordination().queue_entry_claim_lease(id).unwrap(),
        None
    );

    let gen = journal.coordination().dispatch_hold(77).unwrap();
    claim_one(&journal, "dispatch-77-uuid", gen);
    let lease_info = journal
        .coordination()
        .queue_entry_claim_lease(id)
        .unwrap()
        .unwrap();
    assert_eq!(
        lease_info,
        (crate::ports::lease_text("dispatch-77-uuid", gen), gen)
    );

    let manifest = json!({"engine": "0.17.0", "feature": "lease-spawn"});
    let _ = journal
        .start_run_fenced(
            "r-local",
            &manifest,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "lease-spawn", "manifest": manifest}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:02Z",
            },
            crate::ports::ClaimLease {
                entry: id,
                worker: "dispatch-77-uuid",
                generation: gen,
            },
        )
        .unwrap();
    assert_eq!(
        journal.event_log().run_claim_lease("r-local").unwrap(),
        Some(lease_info.0.clone())
    );
    let exported = journal.export_ndjson("r-local").unwrap();
    let dir2 = tempfile::tempdir().unwrap();
    let journal2 = super::slice2b::open_split_dyn(dir2.path());
    journal2
        .import_ndjson("r-local", &manifest, &exported)
        .unwrap();
    assert_eq!(
        journal2.event_log().run_claim_lease("r-local").unwrap(),
        None
    );

    journal
        .coordination()
        .queue_link_port(id, "dispatch-77-uuid", gen, "r-local", "linked")
        .unwrap();
    assert!(!journal.coordination().queue_entry_spawned(id).unwrap());
    journal
        .coordination()
        .queue_spawn_port(id, "dispatch-77-uuid", gen, "spawned")
        .unwrap();
    assert!(journal.coordination().queue_entry_spawned(id).unwrap());
    journal
        .coordination()
        .queue_spawn_port(id, "dispatch-77-uuid", gen, "spawned")
        .unwrap();

    assert_sqlite_port_repin_and_idempotent_lifts(&journal, dir.path(), &manifest);
}

fn assert_sqlite_port_repin_and_idempotent_lifts(
    journal: &crate::ports::DynJournal,
    dir: &std::path::Path,
    manifest: &serde_json::Value,
) {
    let id2 = enqueue_simple(journal, 5, "2026-12-06T00:00:03Z");
    let by = Attribution {
        operator: "op",
        reason: "drift",
    };
    journal
        .coordination()
        .queue_latch(id2, r#"{"realm":"a"}"#, Seen::default(), by)
        .unwrap();
    let latched = journal.coordination().queue_entry(id2).unwrap();
    journal
        .coordination()
        .queue_repin(id2, r#"{"repinned":true}"#, latched.seen(), by)
        .unwrap();
    let repinned = journal.coordination().queue_entry(id2).unwrap();
    assert!(repinned.latch.is_none());
    assert_eq!(repinned.payload, r#"{"repinned":true}"#);

    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let grant1 = crate::NewLiftGrant {
        command_id: "cmd-idem",
        run_id: "r-local",
        effect_id: "eff-1",
        site: "",
        rounds: 1,
        probe: "probe-1",
        provider: "openai",
        route: "responses",
        until_at: now + time::Duration::minutes(5),
        operator: "op",
        reason: "lift",
    };
    assert_eq!(
        journal
            .coordination()
            .grant_lifts(std::slice::from_ref(&grant1), now)
            .unwrap()
            .len(),
        1
    );
    let grant_r2 = crate::NewLiftGrant {
        rounds: 2,
        probe: "probe-2",
        ..grant1
    };
    assert!(journal
        .coordination()
        .grant_lifts(&[grant_r2], now)
        .unwrap()
        .is_empty());

    let sq =
        crate::ports::OwnedSqlitePorts::new(crate::Store::open(&dir.join("monolith.db")).unwrap());
    let e_sq = seal(
        "r-sq-fenced",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "lease-spawn", "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    );
    sq.create_run_with_events_fenced(
        "r-sq-fenced",
        manifest,
        &[e_sq],
        crate::ports::ClaimLease {
            entry: EntryId(1),
            worker: "w-sq",
            generation: crate::Generation(2),
        },
    )
    .unwrap();
    assert_eq!(
        sq.run_claim_lease("r-sq-fenced").unwrap(),
        Some(crate::ports::lease_text("w-sq", crate::Generation(2)))
    );
}

#[test]
fn b5_pending_markers_monotonic_corrupt_and_fs_claim_lease_edges() {
    use crate::ports::{CoordinationStore, EventLog, FsEventLog, SqliteCoordinationStore};
    use crate::StoreError;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let log = FsEventLog::open(dir.join("runs")).unwrap();
    let coord = SqliteCoordinationStore::open(dir.join("queue.db")).unwrap();
    let manifest = super::sample_manifest("b5-edges");
    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();

    // Monotonic mark_cooldown_pending: lower seq never downgrades higher standing seq.
    coord.mark_cooldown_pending("r-mono", 5).unwrap();
    coord.mark_cooldown_pending("r-mono", 2).unwrap();
    assert_eq!(
        coord.pending_cooldown_runs().unwrap(),
        vec![("r-mono".to_string(), 5)]
    );

    // append_clear_fenced with pre-append pending peer (head_seq < target_seq)
    // fails closed with StartHeld instead of admitting a concurrent effect/started
    // before the peer's wait-bearing terminal lands, and leaves the marker intact.
    let e1 = seal(
        "r-mono",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "b5-edges", "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    );
    log.create_run_with_events("r-mono", &manifest, std::slice::from_ref(&e1))
        .unwrap();
    let writer_lock = coord.lock_cooldown_append().unwrap();
    let mut loader = |peer: &str, _| log.read_stream(peer, 1);
    let mut append_called = false;
    let mut do_append = || {
        append_called = true;
        Ok(e1.clone())
    };
    let refused = coord
        .append_clear_fenced(
            "r-other",
            &[("openai", "responses")],
            now,
            &mut loader,
            &mut do_append,
        )
        .unwrap_err();
    assert!(matches!(
        refused,
        StoreError::Queue(crate::QueueRefusal::StartHeld(_))
    ));
    assert!(!append_called);
    assert_eq!(
        coord.pending_cooldown_runs().unwrap(),
        vec![("r-mono".to_string(), 5)]
    );
    drop(writer_lock);

    // Corrupt non-numeric pending_cooldown value fails closed with InvalidData.
    let raw_conn = rusqlite::Connection::open(dir.join("queue.db")).unwrap();
    raw_conn
        .execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('pending_cooldown:r-bad', 'not-a-seq')",
            [],
        )
        .unwrap();
    let bad = coord.pending_cooldown_runs().unwrap_err();
    assert!(
        matches!(bad, StoreError::Io(ref err) if err.kind() == std::io::ErrorKind::InvalidData)
    );
    raw_conn
        .execute("DELETE FROM meta WHERE key = 'pending_cooldown:r-bad'", [])
        .unwrap();

    // Invalid UTF-8 in <run-dir>/claim_lease fails closed with InvalidData.
    std::fs::write(dir.join("runs/r-mono/claim_lease"), [0xff, 0xfe]).unwrap();
    let bad_lease = log.run_claim_lease("r-mono").unwrap_err();
    assert!(
        matches!(bad_lease, StoreError::Io(ref err) if err.kind() == std::io::ErrorKind::InvalidData)
    );

    // Empty [] marker file in <run-dir>/marked/ exercises read_marked_for empty-set branch.
    let marked_dir = dir.join("runs/r-mono/marked");
    std::fs::create_dir_all(&marked_dir).unwrap();
    let hash = {
        use sha2::{Digest, Sha256};
        format!("{:x}.json", Sha256::digest(b"att-empty"))
    };
    std::fs::write(marked_dir.join(hash), b"[]").unwrap();
    let settled_empty = seal(
        "r-mono",
        2,
        &e1.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-1",
            "attempt_id": "att-empty",
            "error": "empty marker test",
            "settled_members": {"M": {"result": "complete", "notes": "ok"}}
        }),
        Some("att-empty"),
        "2026-12-06T00:00:02Z",
    );
    log.append_envelopes("r-mono", (1, &e1.event_hash), &[settled_empty])
        .unwrap();
}

#[test]
fn b5_grant_lifts_command_idempotency_and_spawn_port_edges() {
    use crate::ports::{CoordinationStore, SqliteCoordinationStore};
    use crate::{NewEntry, QueueRefusal, StoreError};

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let coord = SqliteCoordinationStore::open(dir.join("queue.db")).unwrap();
    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();

    // Multi-site atomic grant_lifts + per-command_id idempotency (cannot re-mint another site).
    let g_a = crate::NewLiftGrant {
        command_id: "cmd-multi",
        run_id: "r-mono",
        effect_id: "fx-1",
        site: "site-a",
        rounds: 1,
        probe: "probe-a",
        provider: "openai",
        route: "responses",
        until_at: now + time::Duration::minutes(5),
        operator: "op",
        reason: "lift",
    };
    let g_b = crate::NewLiftGrant {
        site: "site-b",
        probe: "probe-b",
        ..g_a.clone()
    };
    assert_eq!(
        coord.grant_lifts(&[g_a.clone(), g_b], now).unwrap().len(),
        2
    );
    let g_c = crate::NewLiftGrant {
        site: "site-c",
        rounds: 2,
        probe: "probe-c",
        ..g_a.clone()
    };
    assert!(coord.grant_lifts(&[g_c], now).unwrap().is_empty());

    let no_cool_path = dir.join("no-cool.db");
    let no_cool = SqliteCoordinationStore::open(&no_cool_path).unwrap();
    let nc_conn = rusqlite::Connection::open(&no_cool_path).unwrap();
    nc_conn
        .execute("UPDATE meta SET value = '7' WHERE key = 'queue_schema'", [])
        .unwrap();
    assert!(matches!(
        no_cool.grant_lifts(&[g_a], now),
        Err(StoreError::Queue(QueueRefusal::LiftUnstorable))
    ));

    // queue_entry_spawned on unclaimed entry == false; queue_spawn_port on unlinked == Superseded;
    // repeated queue_spawn_port on linked entry is idempotent.
    let e_id = coord
        .enqueue(
            &NewEntry {
                payload: r#"{"v":1}"#,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    assert!(!coord.queue_entry_spawned(e_id).unwrap());
    let gen = coord.dispatch_hold(99).unwrap();
    assert!(matches!(
        coord.queue_spawn_port(e_id, "w", gen, "not linked"),
        Err(StoreError::Queue(QueueRefusal::Superseded(g))) if g == gen
    ));
    let _ = coord
        .claim_next(
            &crate::ports::ClaimRequest {
                worker: "w",
                generation: gen,
                now: "2026-12-06T00:00:02Z",
            },
            &mut |_| crate::ports::Judgement::Admit,
        )
        .unwrap();
    coord
        .queue_link_port(e_id, "w", gen, "r-mono", "linked")
        .unwrap();
    coord.queue_spawn_port(e_id, "w", gen, "spawn 1").unwrap();
    coord.queue_spawn_port(e_id, "w", gen, "spawn 2").unwrap();
    assert!(coord.queue_entry_spawned(e_id).unwrap());
}

#[test]
fn b6_item1_refused_after_terminal_wait_clears_pending_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let journal = open_cooldown_journal(tmp.path());
    let manifest = super::sample_manifest("b6-item1");
    let e1 = journal
        .start_run(
            "r-term",
            &manifest,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "b6-item1", "manifest": manifest}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    let e2 = journal
        .append_event(
            "r-term",
            NewEvent {
                event_type: EventType::RunStopped,
                payload: json!({"reason": "stopped"}),
                causation_id: Some(&e1.event_id),
                attempt_id: None,
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();
    let wait_payload = json!({
        "effect_id": "fx-1",
        "attempt_id": "att-1",
        "error": "rate limited",
        "waits": [{
            "provider": "openai",
            "route": "responses",
            "until": "2027-01-01T00:00:00Z",
            "reason": "429"
        }]
    });
    let err = journal
        .append_event(
            "r-term",
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: wait_payload.clone(),
                causation_id: Some(&e2.event_id),
                attempt_id: Some("att-1"),
                ts: "2026-12-06T00:00:03Z",
            },
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::AfterTerminal { .. }));
    assert!(
        journal
            .coordination()
            .pending_cooldown_runs()
            .unwrap()
            .is_empty(),
        "refused append_event must clear pending_cooldown marker immediately"
    );

    // Also verify append_envelopes_if_head clears its pending marker on refusal.
    let bad_env = seal(
        "r-term",
        3,
        &e2.event_hash,
        EventType::EffectFailed,
        wait_payload,
        Some("att-1"),
        "2026-12-06T00:00:04Z",
    );
    let err2 = journal
        .append_envelopes_if_head("r-term", (2, &e2.event_hash), &[bad_env])
        .unwrap_err();
    assert!(matches!(err2, StoreError::AfterTerminal { .. }));
    assert!(journal
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());

    // An unrelated peer's fenced start is admitted cleanly (no immortal marker).
    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let ok = journal
        .append_clear_fenced("r-other", &[("openai", "responses")], now, &mut || {
            Ok(e1.clone())
        })
        .unwrap();
    assert_eq!(ok.seq, 1);
}

#[test]
fn b6_item3_deleted_marked_file_rebuilds_before_new_checkpoint_and_refuses_invalid_alpha() {
    use crate::ports::EventLog;
    use sha2::{Digest, Sha256};

    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let manifest = json!({"engine": "0.17.0", "feature": "b6-item3"});
    let e1 = seal(
        "r-mark",
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"feature": "b6-item3", "manifest": manifest}),
        None,
        "2026-12-06T00:00:01Z",
    );
    let e2 = seal(
        "r-mark",
        2,
        &e1.event_hash,
        EventType::EffectCheckpointed,
        super::panel_member_checkpoint(),
        Some("att-1"),
        "2026-12-06T00:00:02Z",
    );
    log.create_run_with_events("r-mark", &manifest, &[e1, e2.clone()])
        .unwrap();

    // Delete ONLY the attempt's marker file while keeping valid tip.json intact.
    let marker_name = format!("{:x}.json", Sha256::digest(b"att-1"));
    let marker_path = dir.path().join("runs/r-mark/marked").join(&marker_name);
    assert!(marker_path.exists());
    fs::remove_file(&marker_path).unwrap();

    // Appending a new `beta` checkpoint must NOT create a partial marker with only `beta`.
    let mut beta_payload = super::panel_member_checkpoint();
    beta_payload["checkpoint"]["member"] = json!("beta");
    let e3 = seal(
        "r-mark",
        3,
        &e2.event_hash,
        EventType::EffectCheckpointed,
        beta_payload,
        Some("att-1"),
        "2026-12-06T00:00:03Z",
    );
    log.append_envelopes("r-mark", (2, &e2.event_hash), std::slice::from_ref(&e3))
        .unwrap();

    let saved: Value = serde_json::from_slice(&fs::read(&marker_path).unwrap()).unwrap();
    assert_eq!(saved, json!({"version": 2, "members": ["alpha", "beta"]}));

    // A later effect/failed with invalid `settled_members.alpha` MUST still be refused.
    let bad_failed = seal(
        "r-mark",
        4,
        &e3.event_hash,
        EventType::EffectFailed,
        json!({
            "effect_id": "fx-1",
            "attempt_id": "att-1",
            "error": "panel failed",
            "settled_members": {
                "alpha": "not-an-object",
                "beta": {"result": "complete", "notes": "ok"}
            }
        }),
        Some("att-1"),
        "2026-12-06T00:00:04Z",
    );
    let err = log
        .append_envelopes("r-mark", (3, &e3.event_hash), &[bad_failed])
        .unwrap_err();
    assert!(matches!(err, StoreError::SeatRecord(_)), "got {err:?}");
}

#[test]
fn b6_item6_legacy_pending_cooldown_run_id_value_recovers_and_clears() {
    use crate::ports::{
        CoordinationStore, EventLog, FsEventLog, Journal, SqliteCoordinationStore,
        SqliteProjectionStore,
    };

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let log = FsEventLog::open(dir.join("runs")).unwrap();
    let manifest = super::sample_manifest("b6-item6");
    let e1 = run_started("v2:ops", "b6-item6", &manifest);
    let e2 = wait_terminal_ev("v2:ops", 2, &e1.event_hash, "openai", "responses");
    log.create_run_with_events("v2:ops", &manifest, &[e1.clone(), e2])
        .unwrap();

    let queue_path = dir.join("queue.db");
    let coord = SqliteCoordinationStore::open(&queue_path).unwrap();
    let raw = rusqlite::Connection::open(&queue_path).unwrap();
    raw.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('pending_cooldown:v2:ops', 'v2:ops')",
        [],
    )
    .unwrap();

    // Legacy marker reads cleanly as target_seq 0 (never InvalidData).
    assert_eq!(
        coord.pending_cooldown_runs().unwrap(),
        vec![("v2:ops".to_string(), 0)]
    );

    // append_clear_fenced on an unrelated route recovers v2:ops's cooldown,
    // clears the legacy marker, and admits the unrelated route cleanly.
    let journal = Journal::new(
        FsEventLog::open(dir.join("runs")).unwrap(),
        SqliteProjectionStore::open(dir.join("index.db")).unwrap(),
        coord,
    )
    .unwrap();
    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let ok = journal
        .append_clear_fenced("r-other", &[("anthropic", "messages")], now, &mut || {
            Ok(e1.clone())
        })
        .unwrap();
    assert_eq!(ok.seq, 1);
    assert!(journal
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());
    let cooling = journal
        .coordination()
        .active_cooldowns("2026-12-06T00:01:00Z")
        .unwrap();
    assert_eq!(cooling.len(), 1);
    assert_eq!(cooling[0].provider, "openai");

    // Re-insert legacy marker and confirm mark_cooldown_pending upgrades it to numeric seq.
    raw.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('pending_cooldown:v2:ops', 'v2:ops')",
        [],
    )
    .unwrap();
    journal
        .coordination()
        .mark_cooldown_pending("v2:ops", 4)
        .unwrap();
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![("v2:ops".to_string(), 4)]
    );
}

#[test]
fn b6_item9_post_terminal_annotation_tip_verifies_o1_and_tamper_contract() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let log = FsEventLog::open(dir.join("runs")).unwrap();
    let manifest = super::sample_manifest("b6-item9");
    let e1 = run_started("r-post", "b6-item9", &manifest);
    let e2 = seal(
        "r-post",
        2,
        &e1.event_hash,
        EventType::RunStopped,
        json!({"reason": "operator stop"}),
        None,
        "2026-12-06T00:00:02Z",
    );
    let e3 = seal(
        "r-post",
        3,
        &e2.event_hash,
        EventType::OperatorCommanded,
        json!({"command_id": "c-1", "command": "classify", "operator": "op", "args": {}}),
        None,
        "2026-12-06T00:00:03Z",
    );
    log.create_run_with_events("r-post", &manifest, &[e1.clone(), e2, e3.clone()])
        .unwrap();

    let run_dir = dir.join("runs/r-post");
    let tip_path = run_dir.join("tip.json");
    let mut tip_json: Value = serde_json::from_slice(&fs::read(&tip_path).unwrap()).unwrap();
    assert_eq!(tip_json["terminal"]["status"], json!("stopped"));
    assert_eq!(tip_json["terminal"]["seq"], json!(2));

    // O(1) verification on concluded run with post-terminal operator/commanded tail:
    // even if a non-tail non-terminal prefix byte is flipped at the same length,
    // empty-suffix poll uses O(1) tip verification (proving no full-stream scan
    // occurred), while load_verified detects the prefix corruption immediately.
    let journal = open_cooldown_journal(dir);
    let events_path = run_dir.join("events.ndjson");
    let orig_bytes = fs::read(&events_path).unwrap();
    let mut prefix_tampered = orig_bytes.clone();
    let needle = b"b6-item9";
    let pos = prefix_tampered
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    prefix_tampered[pos] = b'X';
    fs::write(&events_path, &prefix_tampered).unwrap();

    // Empty-suffix load_after at verified head stays O(1) (no full-stream scan on post-terminal tail).
    assert!(journal
        .load_after("r-post", 3, &e3.event_hash)
        .unwrap()
        .is_empty());
    // Full load_verified detects the same-length prefix flip.
    assert!(journal.load_verified("r-post").is_err());

    // Restore valid bytes, then verify tampering tip.terminal.offset falls back cleanly
    // and still refuses post-terminal non-annotation appends.
    fs::write(&events_path, &orig_bytes).unwrap();
    tip_json["terminal"]["offset"] = json!(0);
    fs::write(&tip_path, serde_json::to_vec(&tip_json).unwrap()).unwrap();
    let bad_after = seal(
        "r-post",
        4,
        &e3.event_hash,
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "att"}),
        Some("att"),
        "2026-12-06T00:00:04Z",
    );
    let err = log
        .append_envelopes("r-post", (3, &e3.event_hash), &[bad_after])
        .unwrap_err();
    assert!(matches!(err, StoreError::AfterTerminal { .. }));

    // Same-length byte flip in the TAIL event IS detected by empty-suffix load_after and head.
    let mut tail_tampered = orig_bytes;
    let tail_needle = b"classify";
    let tail_pos = tail_tampered
        .windows(tail_needle.len())
        .position(|w| w == tail_needle)
        .unwrap();
    tail_tampered[tail_pos] = b'C';
    fs::write(&events_path, &tail_tampered).unwrap();
    assert!(journal.head("r-post").is_err());
    assert!(journal.load_after("r-post", 3, &e3.event_hash).is_err());
}
