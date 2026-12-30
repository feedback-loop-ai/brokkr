//! Slice 2B storage-port tests (`#1455`): [`OwnedSqlitePorts`],
//! [`DynJournal`] (`Box<dyn ...>` forwarding), [`Journal`] Slice 2B helpers
//! (`start_run`, `load_after`, `head`, `manifest`, `list_runs`,
//! `apply_cooldowns`), and fenced port dispatch hold/link/reclaim across
//! monolith SQLite and split `SqliteCoordinationStore`.

use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{ChainError, EventType};
use brokkr_core::summary::Account;
use serde_json::{json, Value};
use tempfile::tempdir;

use super::split::waits_effect_payload;
use crate::ports::{
    ClaimCandidate, ClaimOutcome, ClaimRequest, CoordinationStore, DynJournal, EventLog,
    FsEventLog, Journal, Judgement, NewEvent, OwnedSqlitePorts, ProjectionStore,
    SqliteCoordinationStore, SqlitePorts, SqliteProjectionStore,
};
use crate::test_support::every_run_reads_as_its_fold;
use crate::{
    CooldownAppend, EntryId, EntryState, Generation, NewEntry, QueueRefusal, Store, StoreError,
};

fn sample_manifest(feature: &str) -> Value {
    json!({
        "engine": env!("CARGO_PKG_VERSION"),
        "feature": feature,
        "recipe": "test-recipe",
        "bundle_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
    })
}

fn started_payload(feature: &str, manifest: &Value) -> Value {
    json!({"feature": feature, "manifest": manifest})
}

pub(super) fn open_split_dyn(dir: &std::path::Path) -> DynJournal {
    let log = FsEventLog::open(dir.join("runs")).unwrap();
    let proj = SqliteProjectionStore::open(dir.join("index.db")).unwrap();
    let coord = SqliteCoordinationStore::open(dir.join("queue.db")).unwrap();
    DynJournal::new(Box::new(log), Box::new(proj), Box::new(coord)).unwrap()
}

#[test]
fn owned_sqlite_ports_keeps_carried_appends_incremental_and_serves_event_and_projection_ports() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("owned.db")).unwrap();
    let mut owned = OwnedSqlitePorts::new(store);
    let run_id = "owned-run-1";
    let m = sample_manifest("owned-feat");

    let e1 = owned
        .journal()
        .start_run(
            run_id,
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: started_payload("owned-feat", &m),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    assert_eq!(
        owned.journal().head(run_id).unwrap(),
        (1, e1.event_hash.clone())
    );
    assert_eq!(owned.journal().manifest(run_id).unwrap(), m);
    assert_eq!(owned.journal().list_runs().unwrap().len(), 1);
    assert!(owned.run_metadata(run_id).unwrap().is_some());
    assert_eq!(owned.list_run_ids().unwrap(), vec![run_id.to_string()]);
    assert_eq!(owned.read_stream(run_id, 1).unwrap().len(), 1);

    let account = Account::whole(run_id, std::slice::from_ref(&e1));
    owned.carry(account);
    let _ = crate::ports::sqlite::take_full_local_loads();

    let e2 = owned
        .journal()
        .append_if_head(
            run_id,
            (1, &e1.event_hash),
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: waits_effect_payload("2026-12-06T01:00:00Z", "2026-12-06T00:30:00Z"),
                causation_id: Some(&e1.event_id),
                attempt_id: Some("a1"),
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();
    assert_eq!(
        crate::ports::sqlite::take_full_local_loads(),
        0,
        "OwnedSqlitePorts must keep carried projections O(1)"
    );
    assert_eq!(
        owned
            .journal()
            .apply_cooldowns(run_id, std::slice::from_ref(&e2))
            .unwrap(),
        2
    );
    assert_eq!(
        owned
            .active_cooldowns("2026-12-06T00:10:00Z")
            .unwrap()
            .len(),
        2
    );

    let imp_m = sample_manifest("imp");
    let import_events = vec![NewEvent {
        event_type: EventType::RunStarted,
        payload: started_payload("imp", &imp_m),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:03Z",
    }
    .seal("owned-run-import", 1, "ev-imp-1".into(), ZERO_HASH)];
    owned
        .import_run_stream("owned-run-import", &imp_m, &import_events)
        .unwrap();
    assert_eq!(owned.rebuild_from(&owned).unwrap(), 3);
    let _ = owned.store().path();
    let _ = owned.store_mut().path();
    assert_eq!(owned.into_store().head_hash(run_id).unwrap().0, 2);
}

#[test]
fn owned_sqlite_ports_and_by_ref_serve_coordination_hold_claim_reclaim_and_link() {
    let dir = tempdir().unwrap();
    let owned = OwnedSqlitePorts::new(Store::open(&dir.path().join("coord.db")).unwrap());
    assert_eq!(owned.dispatch_holder().unwrap(), None);
    let gen1 = owned.dispatch_hold(4242).unwrap();
    assert_eq!(gen1, Generation(1));
    assert_eq!(
        owned.dispatch_holder().unwrap().map(|(g, p, _)| (g, p)),
        Some((gen1, 4242))
    );

    let entry_id = owned
        .enqueue(
            &NewEntry {
                payload: "feature: owned",
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:04Z",
        )
        .unwrap();
    assert_eq!(owned.list_queue().unwrap().len(), 1);
    assert_eq!(owned.queue_entry(entry_id).unwrap().id, entry_id);

    let ask = ClaimRequest {
        worker: "w-owned",
        generation: gen1,
        now: "2026-12-06T00:00:05Z",
    };
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    assert!(matches!(
        owned.claim_next(&ask, &mut admit).unwrap(),
        ClaimOutcome::Claimed(ref c) if c.id == entry_id
    ));
    owned
        .queue_reclaim_port(entry_id, "w-owned", gen1, "retry test")
        .unwrap();
    assert_eq!(
        owned.queue_entry(entry_id).unwrap().state,
        EntryState::Queued
    );

    assert!(matches!(
        owned.claim_next(&ask, &mut admit).unwrap(),
        ClaimOutcome::Claimed(ref c) if c.id == entry_id
    ));
    owned
        .create_run("run-owned-1", &sample_manifest("owned"))
        .unwrap();
    owned
        .queue_link_port(entry_id, "w-owned", gen1, "run-owned-1", "started")
        .unwrap();
    assert_eq!(
        owned.queue_entry(entry_id).unwrap().state,
        EntryState::Claimed {
            run: "run-owned-1".into(),
            merged: false,
        }
    );

    check_borrowed_ports(dir.path());
}

fn check_borrowed_ports(root: &std::path::Path) {
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    let ref_store = Store::open(&root.join("ref.db")).unwrap();
    let ports = SqlitePorts::new(&ref_store);
    let r: &SqlitePorts<'_> = &ports;
    let g = CoordinationStore::dispatch_hold(&r, 3333).unwrap();
    assert_eq!(
        CoordinationStore::dispatch_holder(&r).unwrap().map(|x| x.0),
        Some(g)
    );
    let eid = CoordinationStore::enqueue(
        &r,
        &NewEntry {
            payload: "p",
            priority: 1,
            waits: &[],
        },
        "2026-12-06T00:00:05Z",
    )
    .unwrap();
    assert_eq!(CoordinationStore::queue_entry(&r, eid).unwrap().id, eid);
    let req = ClaimRequest {
        worker: "w-ref",
        generation: g,
        now: "2026-12-06T00:00:06Z",
    };
    assert!(matches!(
        CoordinationStore::claim_next(&r, &req, &mut admit).unwrap(),
        ClaimOutcome::Claimed(_)
    ));
    CoordinationStore::queue_reclaim_port(&r, eid, "w-ref", g, "reclaim").unwrap();
    assert!(matches!(
        CoordinationStore::claim_next(&r, &req, &mut admit).unwrap(),
        ClaimOutcome::Claimed(_)
    ));
    EventLog::create_run(&r, "r-ref", &sample_manifest("ref")).unwrap();
    CoordinationStore::queue_link_port(&r, eid, "w-ref", g, "r-ref", "link").unwrap();
    assert!(EventLog::subscriber(&r).is_some());
    let boxed_ports: Box<SqlitePorts<'_>> = Box::new(SqlitePorts::new(&ref_store));
    assert!(EventLog::subscriber(&boxed_ports).is_some());
    assert_eq!(
        EventLog::list_active_run_ids(&r).unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        EventLog::find_run_by_claim_lease(&r, "1:w-ref").unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        CoordinationStore::list_active_queue(&r).unwrap(),
        [ports.queue_entry(eid).unwrap()]
    );
    assert_eq!(
        CoordinationStore::apply_cooldowns(&r, "r-ref", &[]).unwrap(),
        0
    );
}

#[test]
fn dyn_journal_load_after_export_import_and_cooldowns_cover_boxed_ports() {
    let dir = tempdir().unwrap();
    let dyn_j = open_split_dyn(dir.path());
    let run_id = "split-run-1";
    let m = sample_manifest("split-feat");

    let e1 = dyn_j
        .start_run(
            run_id,
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: started_payload("split-feat", &m),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    let e2 = dyn_j
        .append_event(
            run_id,
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: waits_effect_payload("2026-12-06T02:00:00Z", "2026-12-06T01:30:00Z"),
                causation_id: Some(&e1.event_id),
                attempt_id: Some("a1"),
                ts: "2026-12-06T00:00:02Z",
            },
        )
        .unwrap();

    assert_eq!(dyn_j.load_after(run_id, 0, ZERO_HASH).unwrap().len(), 2);
    assert_eq!(
        dyn_j.load_after(run_id, 1, &e1.event_hash).unwrap().len(),
        1
    );
    assert!(dyn_j
        .load_after(run_id, 2, &e2.event_hash)
        .unwrap()
        .is_empty());
    assert!(matches!(
        dyn_j.load_after(run_id, 2, "wrong-hash"),
        Err(StoreError::UnknownHead { seq: 2 })
    ));
    assert!(matches!(
        dyn_j.load_after(run_id, 9, &e2.event_hash),
        Err(StoreError::UnknownHead { seq: 9 })
    ));
    assert!(matches!(
        dyn_j.load_after(run_id, u64::MAX, ZERO_HASH),
        Err(StoreError::UnknownHead { seq: u64::MAX })
    ));
    assert!(matches!(
        dyn_j.load_after(run_id, 1, "bad-hash"),
        Err(StoreError::Chain(ChainError::BrokenChain {
            seq: 2,
            prev_seq: 1
        }))
    ));

    assert_eq!(dyn_j.head(run_id).unwrap(), (2, e2.event_hash.clone()));
    assert_eq!(dyn_j.manifest(run_id).unwrap(), m);
    assert_eq!(dyn_j.list_runs().unwrap().len(), 1);
    assert_eq!(dyn_j.event_log().run_metadata(run_id).unwrap(), None);
    assert_eq!(
        dyn_j.event_log().list_run_ids().unwrap(),
        vec![run_id.to_string()]
    );
    assert_eq!(
        dyn_j
            .apply_cooldowns(run_id, std::slice::from_ref(&e2))
            .unwrap(),
        2
    );
    assert_eq!(
        dyn_j
            .apply_cooldowns(run_id, std::slice::from_ref(&e2))
            .unwrap(),
        0
    );
    assert_eq!(
        dyn_j
            .coordination()
            .active_cooldowns("2026-12-06T00:10:00Z")
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn dyn_journal_export_import_and_reindex_cover_boxed_ports() {
    let dir = tempdir().unwrap();
    let dyn_j = open_split_dyn(dir.path());
    let imp_id = "split-import-1";
    let imp_m = sample_manifest("split-imp");
    dyn_j
        .start_run(
            imp_id,
            &imp_m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: started_payload("split-imp", &imp_m),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:03Z",
            },
        )
        .unwrap();
    let ndjson = dyn_j.export_ndjson(imp_id).unwrap();
    let dir2 = tempdir().unwrap();
    let dyn_j2 = open_split_dyn(dir2.path());
    assert_eq!(dyn_j2.import_ndjson(imp_id, &imp_m, &ndjson).unwrap(), 1);
    assert_eq!(dyn_j2.reindex().unwrap(), 1);
}

#[test]
fn split_coordination_fences_dispatch_hold_claim_link_and_reclaim() {
    let dir = tempdir().unwrap();
    let dyn_j = open_split_dyn(dir.path());
    let coord = dyn_j.coordination();
    assert_eq!(coord.dispatch_holder().unwrap(), None);
    let gen1 = coord.dispatch_hold(1111).unwrap();
    assert_eq!(gen1, Generation(1));
    assert_eq!(
        coord.dispatch_holder().unwrap().map(|(g, p, _)| (g, p)),
        Some((gen1, 1111))
    );

    let id1 = coord
        .enqueue(
            &NewEntry {
                payload: "feature: split-1",
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:03Z",
        )
        .unwrap();
    let id2 = coord
        .enqueue(
            &NewEntry {
                payload: "feature: split-2",
                priority: 5,
                waits: &[],
            },
            "2026-12-06T00:00:04Z",
        )
        .unwrap();
    assert_eq!(coord.list_queue().unwrap().len(), 2);
    assert!(matches!(
        coord.queue_entry(EntryId(9999)),
        Err(StoreError::Queue(QueueRefusal::UnknownEntry(EntryId(9999))))
    ));

    let ask = ClaimRequest {
        worker: "w-split",
        generation: gen1,
        now: "2026-12-06T00:00:05Z",
    };
    let mut admit = |_: &ClaimCandidate<'_>| Judgement::Admit;
    let ClaimOutcome::Claimed(c1) = coord.claim_next(&ask, &mut admit).unwrap() else {
        panic!("expected first claim");
    };
    assert_eq!(c1.id, id1);
    coord
        .queue_link_port(id1, "w-split", gen1, "split-run-1", "dispatched")
        .unwrap();
    assert_eq!(
        coord.queue_entry(id1).unwrap().state,
        EntryState::Claimed {
            run: "split-run-1".into(),
            merged: false,
        }
    );

    let ClaimOutcome::Claimed(c2) = coord.claim_next(&ask, &mut admit).unwrap() else {
        panic!("expected second claim");
    };
    assert_eq!(c2.id, id2);
    assert!(matches!(
        coord.queue_link_port(id2, "w-split", gen1, "split-run-1", "dup"),
        Err(StoreError::Queue(QueueRefusal::RunTaken { .. }))
    ));

    let gen2 = coord.dispatch_hold(2222).unwrap();
    assert_eq!(gen2, Generation(2));
    assert!(matches!(
        coord.queue_link_port(id2, "w-split", gen1, "other-run", "stale"),
        Err(StoreError::Queue(QueueRefusal::Superseded { .. }))
    ));
    assert!(matches!(
        coord.queue_reclaim_port(id2, "w-split", gen1, "stale"),
        Err(StoreError::Queue(QueueRefusal::Superseded { .. }))
    ));

    assert!(matches!(
        coord.queue_reclaim_port(id2, "w-split", gen2, "wrong gen"),
        Err(StoreError::Queue(QueueRefusal::Superseded(Generation(2))))
    ));
    coord
        .queue_reconcile_reclaim(id2, "w-split", gen2, "reconciled stranded claim")
        .unwrap();
    assert_eq!(coord.queue_entry(id2).unwrap().state, EntryState::Queued);
    assert!(matches!(
        coord.queue_reclaim_port(id2, "w-split", gen2, "already queued"),
        Err(StoreError::Queue(QueueRefusal::Superseded { .. }))
    ));
    assert!(matches!(
        coord.queue_link_port(id2, "w-split", gen2, "run-x", "not claimed"),
        Err(StoreError::Queue(QueueRefusal::Superseded { .. }))
    ));
}

fn phase_event<'a>(phase: &str, cause: &'a str, ts: &'a str) -> NewEvent<'a> {
    NewEvent {
        event_type: EventType::PhaseEntered,
        payload: json!({"phase": phase}),
        causation_id: Some(cause),
        attempt_id: None,
        ts,
    }
}

#[test]
fn owned_pair_advances_a_cached_run_without_displacing_the_store_run() {
    let dir = tempdir().unwrap();
    let mut owned = OwnedSqlitePorts::new(Store::open(&dir.path().join("pair.db")).unwrap());
    let start = |owned: &mut OwnedSqlitePorts, run: &str| {
        let m = sample_manifest(run);
        let first = owned
            .store_mut()
            .start_run(run, run, "test-recipe", &m, started_payload(run, &m), None)
            .unwrap();
        owned.carry(Account::whole(run, std::slice::from_ref(&first)));
        first
    };
    let run = "cached";
    let first = start(&mut owned, run);
    let other = start(&mut owned, "other");
    let ts = "2026-12-06T00:00:02Z";
    let command = super::sealed_event(
        run,
        2,
        EventType::OperatorCommanded,
        json!({"command_id":"retry","command":"retry","operator":"member","args":{"members":["b"]}}),
        &first.event_hash,
        ts,
    );
    let disposition = super::sealed_event(
        run,
        3,
        EventType::OperatorRejected,
        json!({"command_id":"retry","operator":"member","reason":"lost_fence"}),
        &command.event_hash,
        ts,
    );
    let pair = [command, disposition];
    owned
        .append_pair_if_head(run, (1, &first.event_hash), &pair)
        .unwrap();
    assert_eq!(
        owned
            .store()
            .carried
            .borrow()
            .as_ref()
            .unwrap()
            .account
            .head(),
        (1, other.event_hash.as_str())
    );
    assert!(every_run_reads_as_its_fold(owned.store()).is_empty());

    // Only the cache can serve the next append without reloading the run.
    let _ = crate::ports::sqlite::take_full_local_loads();
    let next = owned
        .journal()
        .append_if_head(
            run,
            (3, &pair[1].event_hash),
            phase_event("work", &pair[1].event_id, "2026-12-06T00:00:03Z"),
        )
        .unwrap();
    assert_eq!(next.seq, 4);
    assert_eq!(crate::ports::sqlite::take_full_local_loads(), 0);
    assert!(every_run_reads_as_its_fold(owned.store()).is_empty());
}

#[test]
fn owned_sqlite_ports_and_store_keep_carried_summary_in_sync_across_mixed_appends() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("sync.db")).unwrap();
    let run_a = "sync-run-a";
    let m = sample_manifest("sync-feat");

    let e1 = store
        .start_run(
            run_a,
            "sync-feat",
            "test-recipe",
            &m,
            started_payload("sync-feat", &m),
            None,
        )
        .unwrap();
    // Wrapping a Store that already carries a run seeds OwnedSqlitePorts's cache.
    let mut owned = OwnedSqlitePorts::new(store);
    let _ = crate::ports::sqlite::take_full_local_loads();

    // Seq 2 via Journal::append_if_head advances both CarriedCache and Store::carried in O(1).
    let e2 = owned
        .journal()
        .append_if_head(
            run_a,
            (1, &e1.event_hash),
            phase_event("implement", &e1.event_id, "2026-12-06T00:00:02Z"),
        )
        .unwrap();
    assert_eq!(crate::ports::sqlite::take_full_local_loads(), 0);

    // Seq 3 via Store::append_with_cooldowns must see Store::carried at seq 2 (not stale seq 1)
    // so run_summary advances to seq 3 and Store::drop agrees with the fold.
    let landed = owned
        .store_mut()
        .append_with_cooldowns(
            CooldownAppend {
                run_id: run_a,
                fenced: Some((2, &e2.event_hash)),
                event_type: EventType::PhaseEntered,
                payload: json!({"phase": "verify"}),
                causation_id: Some(e2.event_id.clone()),
                attempt_id: None,
            },
            &[],
        )
        .unwrap();
    assert_eq!(landed.envelope.seq, 3);
    assert!(every_run_reads_as_its_fold(owned.store()).is_empty());

    // Seq 4 via Journal::append_if_head sees stale CarriedCache (seq 2) and falls back
    // to Store::carried (seq 3), keeping projections O(1) without a full local reload.
    let _ = crate::ports::sqlite::take_full_local_loads();
    let e4 = owned
        .journal()
        .append_if_head(
            run_a,
            (3, &landed.envelope.event_hash),
            phase_event("review", &landed.envelope.event_id, "2026-12-06T00:00:04Z"),
        )
        .unwrap();
    assert_eq!(e4.seq, 4);
    assert_eq!(crate::ports::sqlite::take_full_local_loads(), 0);
    assert!(every_run_reads_as_its_fold(owned.store()).is_empty());
}

#[test]
fn apply_envelopes_carried_fallback_handles_other_run_stale_head_and_empty_runs() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("edge.db")).unwrap();
    let m = sample_manifest("edge-feat");
    let e1_b = store
        .start_run(
            "edge-b",
            "edge-feat",
            "test-recipe",
            &m,
            started_payload("edge-feat", &m),
            None,
        )
        .unwrap();
    // Create edge-c so store.carried now points at edge-c (not edge-b).
    store
        .create_run("edge-c", "edge-feat", "test-recipe", &m)
        .unwrap();
    let fresh = SqlitePorts::new(&store);
    fresh.apply_envelopes("edge-b", None, &[]).unwrap();
    let e2_b = phase_event("implement", &e1_b.event_id, "2026-12-06T00:00:02Z").seal(
        "edge-b",
        2,
        "ev-edge-b-2".into(),
        &e1_b.event_hash,
    );
    fresh
        .append_envelopes("edge-b", (1, &e1_b.event_hash), std::slice::from_ref(&e2_b))
        .unwrap();
    fresh
        .apply_envelopes("edge-b", None, std::slice::from_ref(&e2_b))
        .unwrap();

    // Applying edge-b must not clobber store.carried (which still holds edge-c).
    assert!(store
        .carried
        .borrow()
        .as_ref()
        .is_some_and(|c| c.account.run_id() == "edge-c"));
    // Empty run for a different run leaves store.carried intact; same run clears it.
    fresh.create_run("edge-d", &m).unwrap();
    fresh.apply_envelopes("edge-d", None, &[]).unwrap();
    assert!(store
        .carried
        .borrow()
        .as_ref()
        .is_some_and(|c| c.account.run_id() == "edge-c"));
    fresh.apply_envelopes("edge-c", None, &[]).unwrap();
    assert!(store.carried.borrow().is_none());

    // Same run in store.carried at stale head (seq 1) while seq 2..3 land without apply.
    let e1_s = store
        .start_run(
            "edge-stale",
            "edge-feat",
            "test-recipe",
            &m,
            started_payload("edge-feat", &m),
            None,
        )
        .unwrap();
    let e2_s = phase_event("implement", &e1_s.event_id, "2026-12-06T00:00:02Z").seal(
        "edge-stale",
        2,
        "ev-stale-2".into(),
        &e1_s.event_hash,
    );
    let e3_s = phase_event("verify", &e2_s.event_id, "2026-12-06T00:00:03Z").seal(
        "edge-stale",
        3,
        "ev-stale-3".into(),
        &e2_s.event_hash,
    );
    let fresh2 = SqlitePorts::new(&store);
    fresh2
        .append_envelopes("edge-stale", (1, &e1_s.event_hash), &[e2_s, e3_s.clone()])
        .unwrap();
    fresh2
        .apply_envelopes("edge-stale", None, std::slice::from_ref(&e3_s))
        .unwrap();
    assert!(every_run_reads_as_its_fold(&store).is_empty());
}

#[test]
fn fs_event_log_append_and_head_scale_o1_without_full_stream_reads() {
    use crate::ports::fs_log::take_full_fs_loads;
    let dir = tempfile::tempdir().unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    let m = sample_manifest("o1-fs");
    let run_id = "fs-o1-run";

    let e1 = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "o1-fs", "manifest": m}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:01Z",
    }
    .seal(run_id, 1, "ev-1".into(), ZERO_HASH);

    let _ = take_full_fs_loads();
    log.create_run_with_events(run_id, &m, std::slice::from_ref(&e1))
        .unwrap();
    assert_eq!(take_full_fs_loads(), 0);

    let mut prev = e1;
    for seq in 2..=60u64 {
        let next = NewEvent {
            event_type: EventType::PhaseEntered,
            payload: json!({"phase": format!("p-{seq}")}),
            causation_id: Some(&prev.event_id),
            attempt_id: None,
            ts: "2026-12-06T00:00:02Z",
        }
        .seal(run_id, seq, format!("ev-{seq}"), &prev.event_hash);
        log.append_envelopes(
            run_id,
            (prev.seq, &prev.event_hash),
            std::slice::from_ref(&next),
        )
        .unwrap();
        assert_eq!(
            log.head(run_id).unwrap(),
            (next.seq, next.event_hash.clone())
        );
        prev = next;
    }
    assert_eq!(
        take_full_fs_loads(),
        0,
        "60 appends + head probes must not full-scan events.ndjson"
    );

    // Explicit read_stream still performs full-chain verification.
    let all = log.read_stream(run_id, 1).unwrap();
    assert_eq!(all.len(), 60);
    assert_eq!(take_full_fs_loads(), 1);

    // Deleting tip.json falls back cleanly to full-stream verification and heals tip.json.
    std::fs::remove_file(dir.path().join("runs").join(run_id).join("tip.json")).unwrap();
    let e61 = NewEvent {
        event_type: EventType::PhaseEntered,
        payload: json!({"phase": "p-61"}),
        causation_id: Some(&prev.event_id),
        attempt_id: None,
        ts: "2026-12-06T00:00:03Z",
    }
    .seal(run_id, 61, "ev-61".into(), &prev.event_hash);
    log.append_envelopes(
        run_id,
        (prev.seq, &prev.event_hash),
        std::slice::from_ref(&e61),
    )
    .unwrap();
    assert_eq!(take_full_fs_loads(), 1);

    // Next append after healed tip.json is O(1) again.
    let e62 = NewEvent {
        event_type: EventType::PhaseEntered,
        payload: json!({"phase": "p-62"}),
        causation_id: Some(&e61.event_id),
        attempt_id: None,
        ts: "2026-12-06T00:00:04Z",
    }
    .seal(run_id, 62, "ev-62".into(), &e61.event_hash);
    log.append_envelopes(
        run_id,
        (e61.seq, &e61.event_hash),
        std::slice::from_ref(&e62),
    )
    .unwrap();
    assert_eq!(take_full_fs_loads(), 0);
}

#[test]
fn split_coordination_persists_probe_holds_rounds_and_route_fence() {
    use crate::{CooldownRound, ProbeHold};
    use time::OffsetDateTime;

    let dir = tempfile::tempdir().unwrap();
    let coord = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let deadline = OffsetDateTime::from_unix_timestamp(1_800_000_060).unwrap();

    // Seed initial round 1 cooldown from a terminal rate-limit event.
    let failed = NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "fx-1",
            "error": "429",
            "waits": [{
                "provider": "openai",
                "route": "responses",
                "until": "2027-01-15T08:00:30Z",
                "words": "rate limited",
                "retry_after_seconds": 30,
                "seconds": 30,
                "rounds": 1
            }]
        }),
        causation_id: None,
        attempt_id: Some("att-1"),
        ts: "2027-01-15T08:00:00Z",
    }
    .seal("run-cd", 2, "ev-2".into(), ZERO_HASH);
    assert_eq!(coord.apply_cooldowns("run-cd", &[failed]).unwrap(), 1);
    assert_eq!(coord.cooldown_rounds("run-cd", 2, "").unwrap().len(), 1);
    assert_eq!(coord.lift_high_water().unwrap(), Some(0));
    assert!(coord
        .effect_lifts("run-cd", "fx-1")
        .unwrap()
        .unconsumed
        .is_empty());

    // After round 1 expires, acquire a probe hold; a second concurrent probe hold MUST fail closed.
    let expired = OffsetDateTime::from_unix_timestamp(1_800_000_100).unwrap();
    let hold1 = ProbeHold {
        run_id: "run-cd",
        effect_id: "fx-1",
        attempt_id: "probe-1",
        site: "",
        rounds: 2,
        provider: "openai",
        route: "responses",
        deadline: OffsetDateTime::from_unix_timestamp(1_800_000_160).unwrap(),
    };
    let held = coord.hold_probe(&hold1, None, expired).unwrap();
    let hold2 = ProbeHold {
        run_id: "run-cd-2",
        attempt_id: "probe-2",
        ..hold1
    };
    assert!(matches!(
        coord.hold_probe(&hold2, None, expired),
        Err(StoreError::Queue(QueueRefusal::ProbeHoldContended(_)))
    ));

    // append_clear_fenced refuses while probe hold stands.
    let mut called = false;
    let err = coord
        .append_clear_fenced(
            "run-other",
            &[("openai", "responses")],
            expired,
            &mut |_, _| Ok(Vec::new()),
            &mut || {
                called = true;
                unreachable!()
            },
        )
        .unwrap_err();
    assert!(!called);
    assert!(matches!(err, StoreError::Queue(QueueRefusal::StartHeld(_))));

    // Append round 2 ending the hold, verify durable round persistence.
    let round2 = CooldownRound {
        run_id: "run-cd",
        event_seq: 2,
        site: "",
        provider: "openai",
        route: "responses",
        until_at: OffsetDateTime::from_unix_timestamp(1_800_000_200).unwrap(),
        seconds: 60,
        reason: "still limited",
        retry_after_seconds: Some(60),
        rounds: 2,
        ends: Some(held.hold()),
    };
    assert_eq!(
        coord.append_round(round2, None).unwrap(),
        crate::RoundAppend::Written
    );
    assert_eq!(coord.cooldown_rounds("run-cd", 2, "").unwrap().len(), 2);
    assert!(coord
        .cooldown_held_rounds("run-cd", 2, "")
        .unwrap()
        .is_empty());
    let _ = (now, deadline);
}

fn exercise_claim_and_fail(c: &dyn crate::ports::CoordinationStore, tag: &str) {
    use std::num::NonZeroU32;

    use crate::ports::{ClaimOutcome, ClaimRequest, Judgement, PortLockOutcome};
    use crate::{Disposal, EntryState, NewEntry, StartRefusal};

    assert!(matches!(
        c.try_lock_run("r1").unwrap(),
        PortLockOutcome::LocalFilesystem
    ));
    assert!(matches!(
        c.try_lock_dispatch().unwrap(),
        PortLockOutcome::LocalFilesystem
    ));
    let g = c.dispatch_hold(42).unwrap();
    let e1 = c
        .enqueue(
            &NewEntry {
                payload: tag,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    let e2 = c
        .enqueue(
            &NewEntry {
                payload: tag,
                priority: 5,
                waits: &[],
            },
            "2026-12-06T00:00:02Z",
        )
        .unwrap();
    let ask = ClaimRequest {
        worker: "w-1",
        generation: g,
        now: "2026-12-06T00:00:03Z",
    };
    let ClaimOutcome::Claimed(cl1) = c.claim_next(&ask, &mut |_| Judgement::Admit).unwrap() else {
        panic!("expected e1 claimed");
    };
    assert_eq!(cl1.id, e1);
    assert!(c.claim_lease_stands(e1, "w-1", g).unwrap());
    assert!(!c.claim_lease_stands(e1, "other", g).unwrap());
    let g2 = c.dispatch_hold(43).unwrap();
    c.queue_reconcile_link(e1, "w-2", g2, &format!("run-{tag}-1"), "adopt")
        .unwrap();
    assert_eq!(
        c.queue_entry(e1).unwrap().state,
        EntryState::Claimed {
            run: format!("run-{tag}-1"),
            merged: false
        }
    );

    let ask2 = ClaimRequest {
        worker: "w-2",
        generation: g2,
        now: "2026-12-06T00:00:04Z",
    };
    let ClaimOutcome::Claimed(cl2) = c.claim_next(&ask2, &mut |_| Judgement::Admit).unwrap() else {
        panic!("expected e2 claimed");
    };
    assert_eq!(cl2.id, e2);
    let g3 = c.dispatch_hold(44).unwrap();
    c.queue_reconcile_reclaim(e2, "w-3", g3, "stranded")
        .unwrap();
    assert_eq!(c.queue_entry(e2).unwrap().state, EntryState::Queued);

    let ask3 = ClaimRequest {
        worker: "w-3",
        generation: g3,
        now: "2026-12-06T00:00:05Z",
    };
    let bound = NonZeroU32::new(2).unwrap();
    for (refusal, note, expected) in [
        (None, "t", Disposal::Reclaimed(0)),
        (Some(StartRefusal::Compile), "b1", Disposal::Reclaimed(1)),
        (
            Some(StartRefusal::Compile),
            "b2",
            Disposal::Held(StartRefusal::Compile, 2),
        ),
    ] {
        assert!(matches!(
            c.claim_next(&ask3, &mut |_| Judgement::Admit).unwrap(),
            ClaimOutcome::Claimed(_)
        ));
        assert_eq!(
            c.queue_fail_port(e2, "w-3", g3, refusal, bound, note)
                .unwrap(),
            expected
        );
    }
}

fn openai_wait_envelope(causation_id: Option<&str>, prev_hash: &str) -> brokkr_core::EventEnvelope {
    crate::ports::NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "fx-1",
            "error": "rate limited",
            "waits": [{
                "provider": "openai",
                "route": "responses",
                "until": "2027-01-16T00:00:00Z",
                "words": "limited",
                "retry_after_seconds": 30,
                "seconds": 30,
                "rounds": 1
            }]
        }),
        causation_id,
        attempt_id: Some("att-1"),
        ts: "2026-12-06T00:00:01Z",
    }
    .seal("run-cd", 2, "ev-cd".into(), prev_hash)
}

fn exercise_cooldown_and_probes(c: &dyn crate::ports::CoordinationStore) {
    use crate::ports::OffsetDateTime;
    use crate::{QueueRefusal, StoreError};

    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let wait_env = openai_wait_envelope(None, ZERO_HASH);

    let passed = c
        .append_clear_fenced(
            "run-cd",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || Ok(wait_env.clone()),
        )
        .unwrap();
    assert_eq!(passed.seq, 2);
    assert_eq!(
        c.apply_cooldowns("run-cd", std::slice::from_ref(&wait_env))
            .unwrap(),
        1
    );
    assert!(matches!(
        c.append_clear_fenced(
            "run-cd",
            &[("openai", "responses")],
            now,
            &mut |_, _| Ok(Vec::new()),
            &mut || unreachable!(),
        ),
        Err(StoreError::Queue(QueueRefusal::StartHeld(_)))
    ));
    assert_eq!(c.cooldown_rounds("run-cd", 2, "").unwrap().len(), 1);
    assert!(c.cooldown_held_rounds("run-cd", 2, "").unwrap().is_empty());
    assert!(c
        .effect_lifts("run-cd", "fx-1")
        .unwrap()
        .unconsumed
        .is_empty());
    assert_eq!(c.lift_high_water().unwrap(), Some(0));
}

fn exercise_probe_holds_and_rounds(c: &dyn crate::ports::CoordinationStore) {
    use crate::ports::OffsetDateTime;
    use crate::{CooldownRound, ProbeHold, QueueRefusal, RoundAppend, StoreError};

    let after_cd = OffsetDateTime::from_unix_timestamp(1_850_000_000).unwrap();
    let hold1 = ProbeHold {
        run_id: "run-cd",
        effect_id: "fx-1",
        attempt_id: "att-p1",
        site: "",
        rounds: 2,
        provider: "openai",
        route: "responses",
        deadline: OffsetDateTime::from_unix_timestamp(1_850_000_060).unwrap(),
    };
    let h1 = c.hold_probe(&hold1, None, after_cd).unwrap();
    c.end_probe(Some(h1), true, after_cd).unwrap();
    let h2 = c
        .hold_probe(
            &ProbeHold {
                attempt_id: "att-p2",
                ..hold1
            },
            None,
            after_cd,
        )
        .unwrap();
    c.end_probe(Some(h2), false, after_cd).unwrap();
    let _h3 = c
        .hold_probe(
            &ProbeHold {
                attempt_id: "att-p3",
                ..hold1
            },
            None,
            after_cd,
        )
        .unwrap();
    c.settle_probe_holds("run-cd", &["att-p3".to_string()], after_cd)
        .unwrap();

    let missing_wait = CooldownRound {
        run_id: "run-missing",
        event_seq: 9,
        site: "",
        provider: "openai",
        route: "responses",
        until_at: after_cd,
        seconds: 10,
        reason: "429",
        retry_after_seconds: Some(10),
        rounds: 2,
        ends: None,
    };
    assert!(matches!(
        c.append_round(missing_wait, None),
        Err(StoreError::Queue(QueueRefusal::CooldownRoundWait { .. }))
    ));
    let wrong_round = CooldownRound {
        run_id: "run-cd",
        event_seq: 2,
        site: "",
        provider: "openai",
        route: "responses",
        until_at: after_cd,
        seconds: 10,
        reason: "429",
        retry_after_seconds: Some(10),
        rounds: 5,
        ends: None,
    };
    assert!(matches!(
        c.append_round(wrong_round, None),
        Err(StoreError::Queue(QueueRefusal::CooldownRoundNotNext(_)))
    ));
    let valid_round = CooldownRound {
        run_id: "run-cd",
        event_seq: 2,
        site: "",
        provider: "openai",
        route: "responses",
        until_at: OffsetDateTime::from_unix_timestamp(1_850_000_100).unwrap(),
        seconds: 10,
        reason: "429",
        retry_after_seconds: Some(10),
        rounds: 2,
        ends: None,
    };
    assert_eq!(
        c.append_round(valid_round, Some(brokkr_core::Held { max_seconds: 60 }))
            .unwrap(),
        RoundAppend::Written
    );
    assert_eq!(c.cooldown_held_rounds("run-cd", 2, "").unwrap().len(), 1);
}

#[test]
fn port_lock_now_clock_and_by_ref_coordination_coverage() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use crate::ports::{
        now_rfc3339, EventLog, NewEvent, OwnedSqlitePorts, PortLock, SqliteCoordinationStore,
        SqlitePorts,
    };
    use crate::Store;

    let dropped = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&dropped);
    let mut lock = PortLock::new(move || flag.store(true, Ordering::SeqCst));
    assert!(lock.is_held());
    assert!(format!("{lock:?}").contains("PortLock"));
    drop(lock);
    assert!(dropped.load(Ordering::SeqCst));

    let alive = Arc::new(AtomicBool::new(true));
    let alive_check = Arc::clone(&alive);
    let released = Arc::new(AtomicBool::new(false));
    let released_flag = Arc::clone(&released);
    let mut checked = PortLock::checked(
        move || released_flag.store(true, Ordering::SeqCst),
        move || alive_check.load(Ordering::SeqCst),
    );
    assert!(checked.is_held());
    alive.store(false, Ordering::SeqCst);
    assert!(!checked.is_held());
    drop(checked);
    assert!(released.load(Ordering::SeqCst));
    assert!(now_rfc3339().contains('T'));

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("mono.db")).unwrap();
    let owned = OwnedSqlitePorts::new(Store::open(&dir.path().join("owned.db")).unwrap());
    let coord = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();

    let ports = SqlitePorts::new(&store);
    let m_fk = json!({"schema_version": "run-manifest/v14", "feature": "fk"});
    let cd_e1 = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "fk", "manifest": m_fk}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:00Z",
    }
    .seal("run-cd", 1, "cd-e1".into(), ZERO_HASH);
    let cd_e2 = openai_wait_envelope(Some(&cd_e1.event_id), &cd_e1.event_hash);
    ports.create_run("run-sqlite-ref-1", &m_fk).unwrap();
    ports
        .create_run_with_events("run-cd", &m_fk, &[cd_e1.clone(), cd_e2.clone()])
        .unwrap();
    owned.create_run("run-owned-sqlite-1", &m_fk).unwrap();
    owned
        .create_run_with_events("run-cd", &m_fk, &[cd_e1, cd_e2])
        .unwrap();
    let ports_ref: &SqlitePorts<'_> = &ports;
    let coord_ref: &SqliteCoordinationStore = &coord;
    exercise_claim_and_fail(&ports_ref, "sqlite-ref");
    exercise_cooldown_and_probes(&ports_ref);
    exercise_probe_holds_and_rounds(&ports_ref);
    exercise_claim_and_fail(&owned, "owned-sqlite");
    exercise_cooldown_and_probes(&owned);
    exercise_probe_holds_and_rounds(&owned);
    exercise_claim_and_fail(&coord_ref, "split-coord-ref");
    exercise_cooldown_and_probes(&coord_ref);
    exercise_probe_holds_and_rounds(&coord_ref);
}

#[test]
fn by_ref_batch_append_and_claim_lease_errors() {
    use crate::ports::{
        CoordinationStore, EventLog, NewEvent, SqliteCoordinationStore, SqlitePorts,
    };
    use crate::Store;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("mono.db")).unwrap();
    let coord = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let ports = SqlitePorts::new(&store);
    let ports_ref: &SqlitePorts<'_> = &ports;
    let coord_ref: &SqliteCoordinationStore = &coord;
    let j = Journal::new(&ports, &ports, &ports).unwrap();
    let m = json!({"schema_version": "run-manifest/v14", "feature": "batch-test"});
    let e1 = j
        .start_run(
            "batch-run",
            &m,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "batch-test", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    j.append_envelopes_if_head("batch-run", (1, &e1.event_hash), &[])
        .unwrap();
    let e2 = NewEvent {
        event_type: EventType::OperatorCommanded,
        payload: json!({"command_id": "c1", "command": "stop", "operator": "op", "args": {}}),
        causation_id: Some(&e1.event_id),
        attempt_id: None,
        ts: "2026-12-06T00:00:02Z",
    }
    .seal("batch-run", 2, "ev-2".into(), &e1.event_hash);
    j.append_envelopes_if_head("batch-run", (1, &e1.event_hash), &[e2])
        .unwrap();
    assert_eq!(j.head("batch-run").unwrap().0, 2);

    let e_ref = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "ref-run", "manifest": m}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:01Z",
    }
    .seal("ref-run", 1, "ev-ref-1".into(), ZERO_HASH);
    ports_ref
        .create_run_with_events("ref-run", &m, &[e_ref])
        .unwrap();
    assert_eq!(ports_ref.head("ref-run").unwrap().0, 1);

    // Unknown entry returns Ok(false) (no standing lease).
    let g_now = coord_ref.dispatch_hold(99).unwrap();
    assert!(!coord_ref
        .claim_lease_stands(crate::EntryId(99999), "w", g_now)
        .unwrap());
    // Non-Superseded store error in claim_lease_stands propagates.
    let broken_db = Store::open(&dir.path().join("broken_claims.db")).unwrap();
    let broken_ports = SqlitePorts::new(&broken_db);
    let g_broken = broken_ports.dispatch_hold(1).unwrap();
    broken_db
        .conn
        .execute_batch("DROP TABLE queue_claims;")
        .unwrap();
    assert!(broken_ports
        .claim_lease_stands(crate::EntryId(1), "w", g_broken)
        .is_err());
}

#[test]
fn cooldown_unwritten_trigger_and_v3_no_table_fenced_append() {
    use crate::ports::{CoordinationStore, OffsetDateTime, SqliteCoordinationStore};
    use crate::{CooldownRound, QueueRefusal, StoreError};

    let dir = tempfile::tempdir().unwrap();
    let coord = SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap();
    let coord_ref: &SqliteCoordinationStore = &coord;
    let wait_env = openai_wait_envelope(None, ZERO_HASH);
    assert_eq!(
        coord_ref
            .apply_cooldowns("run-cd", std::slice::from_ref(&wait_env))
            .unwrap(),
        1
    );
    // A BEFORE INSERT RAISE(IGNORE) trigger triggers CooldownRoundUnwritten.
    coord
        .conn()
        .execute_batch(
            "CREATE TRIGGER ignored_round BEFORE INSERT ON provider_cooldowns
             BEGIN SELECT RAISE(IGNORE); END;",
        )
        .unwrap();
    let ignored_round = CooldownRound {
        run_id: "run-cd",
        event_seq: 2,
        site: "",
        provider: "openai",
        route: "responses",
        until_at: OffsetDateTime::from_unix_timestamp(1_850_000_200).unwrap(),
        seconds: 10,
        reason: "ignored",
        retry_after_seconds: None,
        rounds: 2,
        ends: None,
    };
    assert!(matches!(
        coord_ref.append_round(ignored_round, None),
        Err(StoreError::Queue(QueueRefusal::CooldownRoundUnwritten(_)))
    ));
}

#[test]
fn v3_no_table_append_round_and_fenced_clear() {
    use crate::ports::{CoordinationStore, NewEvent, OffsetDateTime, SqlitePorts};
    use crate::{CooldownRound, RoundAppend, Store};

    let dir = tempfile::tempdir().unwrap();
    let m = json!({"schema_version": "run-manifest/v14", "feature": "batch-test"});
    // V3 SQLite store (no cooldowns table) returns RoundAppend::NoTable and admits append_clear_fenced.
    let v3_store = Store::open(&dir.path().join("v3.db")).unwrap();
    v3_store
        .conn
        .execute_batch(
            "DROP TABLE probe_holds;
             DROP TABLE provider_cooldowns;
             UPDATE meta SET value = '3' WHERE key = 'queue_schema';",
        )
        .unwrap();
    let v3_ports = SqlitePorts::new(&v3_store);
    let forwarded: &dyn CoordinationStore = &&v3_ports;
    forwarded
        .check_probe_holds("run-cd", &["old-attempt".to_owned()])
        .unwrap();
    let now_v3 = OffsetDateTime::from_unix_timestamp(1_850_000_200).unwrap();
    let v3_round = CooldownRound {
        run_id: "run-cd",
        event_seq: 2,
        site: "",
        provider: "openai",
        route: "responses",
        until_at: now_v3,
        seconds: 10,
        reason: "v3",
        retry_after_seconds: Some(10),
        rounds: 2,
        ends: None,
    };
    assert_eq!(
        v3_ports.append_round(v3_round, None).unwrap(),
        RoundAppend::NoTable
    );
    let v3_env = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "v3", "manifest": m}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:01Z",
    }
    .seal("v3-run", 1, "v3-1".into(), ZERO_HASH);
    assert_eq!(
        v3_ports
            .append_clear_fenced(
                "v3-run",
                &[("openai", "responses")],
                now_v3,
                &mut |_, _| Ok(Vec::new()),
                &mut || Ok(v3_env.clone()),
            )
            .unwrap()
            .seq,
        1
    );
}

fn open_temp_fs_log() -> (tempfile::TempDir, crate::ports::FsEventLog) {
    let dir = tempfile::tempdir().unwrap();
    let log = crate::ports::FsEventLog::open(dir.path()).unwrap();
    (dir, log)
}

fn seed_tip_run_fixture(
    dir: &std::path::Path,
) -> (
    crate::ports::FsEventLog,
    serde_json::Value,
    brokkr_core::EventEnvelope,
    std::path::PathBuf,
    std::path::PathBuf,
    serde_json::Value,
) {
    use crate::ports::{EventLog, FsEventLog, NewEvent};

    let log = FsEventLog::open(dir).unwrap();
    let m = json!({"schema_version": "run-manifest/v14", "feature": "tip-edges"});
    let mk = |et, payload, cause, att, seq, id: &str, prev: &str| {
        NewEvent {
            event_type: et,
            payload,
            causation_id: cause,
            attempt_id: att,
            ts: "2026-12-06T00:00:01Z",
        }
        .seal("tip-run", seq, id.into(), prev)
    };
    let e1 = mk(
        EventType::RunStarted,
        json!({"feature": "tip-edges", "manifest": m}),
        None,
        None,
        1,
        "e1",
        ZERO_HASH,
    );
    let e2 = mk(
        EventType::EffectCheckpointed,
        json!({"effect_id": "fx-1", "attempt_id": "att-1", "detail": {"kind": "seat_record", "member": "judge-a", "status": "settled", "mark": "engine"}}),
        Some(&e1.event_id),
        Some("att-1"),
        2,
        "e2",
        &e1.event_hash,
    );
    let e3 = mk(
        EventType::RunStopped,
        json!({"reason": "stopped for test"}),
        Some(&e2.event_id),
        None,
        3,
        "e3",
        &e2.event_hash,
    );
    let e4 = mk(
        EventType::OperatorCommanded,
        json!({"command_id": "c1", "command": "classify", "operator": "op", "args": {"cause": "abandoned", "reason": "done"}}),
        Some(&e3.event_id),
        None,
        4,
        "e4",
        &e3.event_hash,
    );
    log.create_run_with_events("tip-run", &m, &[e1, e2, e3, e4.clone()])
        .unwrap();
    let tip_run_dir = dir.join("tip-run");
    let tip_file = tip_run_dir.join("tip.json");
    let valid_tip: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&tip_file).unwrap()).unwrap();
    (log, m, e4, tip_run_dir, tip_file, valid_tip)
}

#[test]
fn fs_event_log_tip_verification_fallbacks_and_edge_cases() {
    use std::fs;

    use crate::ports::{EventLog, NewEvent};

    let (dir, log) = open_temp_fs_log();
    let m = json!({"schema_version": "run-manifest/v14", "feature": "tip-edges"});

    log.create_run(
        "empty-tip",
        &json!({"schema_version": "run-manifest/v1", "feature": "empty-tip"}),
    )
    .unwrap();
    let tip_path = dir.path().join("empty-tip/tip.json");
    assert_eq!(log.head("empty-tip").unwrap().0, 0);
    let mut tip_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&tip_path).unwrap()).unwrap();
    tip_json["head_seq"] = json!(1);
    fs::write(&tip_path, serde_json::to_vec(&tip_json).unwrap()).unwrap();
    assert_eq!(log.head("empty-tip").unwrap().0, 0);

    let e1 = NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "tip-edges", "manifest": m}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:01Z",
    }
    .seal("tip-run", 1, "e1".into(), ZERO_HASH);
    let e2 = NewEvent {
        event_type: EventType::EffectCheckpointed,
        payload: json!({
            "effect_id": "fx-1", "attempt_id": "att-1",
            "detail": {"kind": "seat_record", "member": "judge-a", "status": "settled", "mark": "engine"}
        }),
        causation_id: Some(&e1.event_id), attempt_id: Some("att-1"), ts: "2026-12-06T00:00:02Z",
    }.seal("tip-run", 2, "e2".into(), &e1.event_hash);
    let e3 = NewEvent {
        event_type: EventType::RunStopped,
        payload: json!({"reason": "stopped for test"}),
        causation_id: Some(&e2.event_id),
        attempt_id: None,
        ts: "2026-12-06T00:00:03Z",
    }
    .seal("tip-run", 3, "e3".into(), &e2.event_hash);
    log.create_run_with_events("tip-run", &m, &[e1.clone(), e2.clone(), e3.clone()])
        .unwrap();

    let e4 = NewEvent {
        event_type: EventType::OperatorCommanded,
        payload: json!({"command_id": "c1", "command": "classify", "operator": "op", "args": {"cause": "abandoned", "reason": "done"}}),
        causation_id: Some(&e3.event_id), attempt_id: None, ts: "2026-12-06T00:00:04Z",
    }.seal("tip-run", 4, "e4".into(), &e3.event_hash);
    log.append_envelopes("tip-run", (3, &e3.event_hash), std::slice::from_ref(&e4))
        .unwrap();
    // Unlawful event after RunStopped exercises TipTerminal::Stopped -> Status::Stopped.
    let unlawful = NewEvent {
        event_type: EventType::EffectStarted,
        payload: json!({"effect_id": "fx-late"}),
        causation_id: Some(&e4.event_id),
        attempt_id: Some("att-late"),
        ts: "2026-12-06T00:00:05Z",
    }
    .seal("tip-run", 5, "e5-late".into(), &e4.event_hash);
    assert!(matches!(
        log.append_envelopes("tip-run", (4, &e4.event_hash), &[unlawful]),
        Err(StoreError::AfterTerminal { .. })
    ));
}

#[test]
fn fs_event_log_tip_marked_and_unstarted_streams() {
    use crate::ports::{EventLog, NewEvent};

    let (_dir, log) = open_temp_fs_log();
    let m_v8 = sample_manifest("tip-marked");
    let r2_e1 = NewEvent {
        event_type: EventType::RunStarted,
        payload: started_payload("tip-marked", &m_v8),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:01Z",
    }
    .seal("tip-marked", 1, "m1".into(), ZERO_HASH);
    let r2_e2 = NewEvent {
        event_type: EventType::EffectCheckpointed,
        payload: super::panel_member_checkpoint(),
        causation_id: Some(&r2_e1.event_id),
        attempt_id: Some("att-1"),
        ts: "2026-12-06T00:00:02Z",
    }
    .seal("tip-marked", 2, "m2".into(), &r2_e1.event_hash);
    let mut other_cp = super::panel_member_checkpoint();
    other_cp["attempt_id"] = json!("att-other");
    let r2_e2b = NewEvent {
        event_type: EventType::EffectCheckpointed,
        payload: other_cp,
        causation_id: Some(&r2_e2.event_id),
        attempt_id: Some("att-other"),
        ts: "2026-12-06T00:00:02Z",
    }
    .seal("tip-marked", 3, "m2b".into(), &r2_e2.event_hash);
    log.create_run_with_events(
        "tip-marked",
        &m_v8,
        &[r2_e1.clone(), r2_e2.clone(), r2_e2b.clone()],
    )
    .unwrap();
    let r2_e3 = NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "eff-1",
            "attempt_id": "att-1",
            "reason": "peer failed",
            "settled_members": { "alpha": {"result": "pass", "notes": "ok"} }
        }),
        causation_id: Some(&r2_e2b.event_id),
        attempt_id: Some("att-1"),
        ts: "2026-12-06T00:00:03Z",
    }
    .seal("tip-marked", 4, "m3".into(), &r2_e2b.event_hash);
    log.append_envelopes(
        "tip-marked",
        (3, &r2_e2b.event_hash),
        std::slice::from_ref(&r2_e3),
    )
    .unwrap();
    let r2_done = NewEvent {
        event_type: EventType::RunCompleted,
        payload: json!({"summary": "ok"}),
        causation_id: Some(&r2_e3.event_id),
        attempt_id: None,
        ts: "2026-12-06T00:00:04Z",
    }
    .seal("tip-marked", 5, "m4".into(), &r2_e3.event_hash);
    log.append_envelopes(
        "tip-marked",
        (4, &r2_e3.event_hash),
        std::slice::from_ref(&r2_done),
    )
    .unwrap();
    let r2_after = NewEvent {
        event_type: EventType::OperatorCommanded,
        payload: json!({"command_id": "c-done", "command": "classify", "operator": "op", "args": {"cause": "abandoned", "reason": "done"}}),
        causation_id: Some(&r2_done.event_id), attempt_id: None, ts: "2026-12-06T00:00:05Z",
    }.seal("tip-marked", 6, "m5".into(), &r2_done.event_hash);
    log.append_envelopes("tip-marked", (5, &r2_done.event_hash), &[r2_after])
        .unwrap();
}

#[test]
fn fs_event_log_tip_unstarted_stream_rejects_seat_checkpoint() {
    use crate::ports::{EventLog, NewEvent};

    let (_dir, log) = open_temp_fs_log();
    log.create_run(
        "empty-tip",
        &json!({"schema_version": "run-manifest/v1", "feature": "empty-tip"}),
    )
    .unwrap();
    // Appending a non-RunStarted event at seq 1 then a checkpoint at seq 2 exercises TipFirstStarted::None.
    let e_no_start = NewEvent {
        event_type: EventType::OperatorCommanded,
        payload: json!({"command_id": "c0", "command": "stop", "operator": "op", "args": {}}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:00Z",
    }
    .seal("empty-tip", 1, "es0".into(), ZERO_HASH);
    log.append_envelopes(
        "empty-tip",
        (0, ZERO_HASH),
        std::slice::from_ref(&e_no_start),
    )
    .unwrap();
    let e_empty_cp = NewEvent {
        event_type: EventType::EffectCheckpointed,
        payload: super::panel_member_checkpoint(),
        causation_id: Some(&e_no_start.event_id),
        attempt_id: Some("att-1"),
        ts: "2026-12-06T00:00:01Z",
    }
    .seal("empty-tip", 2, "es1".into(), &e_no_start.event_hash);
    assert!(matches!(
        log.append_envelopes("empty-tip", (1, &e_no_start.event_hash), &[e_empty_cp]),
        Err(StoreError::SeatRecord(_))
    ));
}

#[test]
fn fs_event_log_tip_corrupt_missing_and_permission_edges() {
    use std::fs;

    use crate::ports::EventLog;

    let dir = tempfile::tempdir().unwrap();
    let (log, _m, e4, _tip_run_dir, tip_file, valid_tip) = seed_tip_run_fixture(dir.path());

    fs::remove_file(&tip_file).unwrap();
    assert_eq!(log.head("tip-run").unwrap().0, 4);
    log.append_envelopes("tip-run", (4, &e4.event_hash), &[])
        .unwrap();
    assert!(tip_file.exists());

    fs::write(&tip_file, b"{not json").unwrap();
    assert_eq!(log.head("tip-run").unwrap().0, 4);

    for (key, val) in [
        ("events_len", json!(1)),
        ("head_seq", json!(0)),
        ("head_offset", valid_tip["events_len"].clone()),
        ("head_offset", json!(0)),
        (
            "head_offset",
            json!(valid_tip["head_offset"].as_u64().unwrap() + 5),
        ),
        ("head_hash", json!(ZERO_HASH)),
    ] {
        let mut bad = valid_tip.clone();
        bad[key] = val;
        fs::write(&tip_file, serde_json::to_vec(&bad).unwrap()).unwrap();
        assert_eq!(log.head("tip-run").unwrap().0, 4);
    }
}

#[test]
fn fs_event_log_tip_bad_tail_and_permission_errors() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use crate::ports::EventLog;

    let dir = tempfile::tempdir().unwrap();
    let (log, m, e4, tip_run_dir, tip_file, valid_tip) = seed_tip_run_fixture(dir.path());
    let bad_run = dir.path().join("bad-tail");
    log.create_run("bad-tail", &m).unwrap();
    let bad_events = bad_run.join("events.ndjson");
    let bad_tip = bad_run.join("tip.json");
    let mut t = valid_tip.clone();
    t["head_offset"] = json!(0);
    t["head_seq"] = json!(1);
    for (bytes, len) in [
        (&[0xffu8, 0xfe, b'\n'][..], 3u64),
        (&b"{\"not_newline\":true}"[..], 20u64),
    ] {
        fs::write(&bad_events, bytes).unwrap();
        t["events_len"] = json!(len);
        fs::write(&bad_tip, serde_json::to_vec(&t).unwrap()).unwrap();
        assert!(log.head("bad-tail").is_err());
    }
    let set_mode = |path: &std::path::Path, mode: u32| {
        let mut p = fs::metadata(path).unwrap().permissions();
        p.set_mode(mode);
        fs::set_permissions(path, p).unwrap();
    };
    set_mode(&tip_file, 0o000);
    let err = log.head("tip-run").unwrap_err();
    set_mode(&tip_file, 0o644);
    assert!(matches!(err, StoreError::Io(_)));
    fs::remove_file(&tip_file).unwrap();
    std::os::unix::fs::symlink(tip_run_dir.join("manifest.json"), &tip_file).unwrap();
    assert!(matches!(
        log.head("tip-run"),
        Err(StoreError::SymlinkRefused(_))
    ));
    fs::remove_file(&tip_file).unwrap();
    set_mode(&tip_run_dir, 0o555);
    let res = log.append_envelopes("tip-run", (4, &e4.event_hash), &[]);
    set_mode(&tip_run_dir, 0o755);
    assert!(res.is_err());
}
