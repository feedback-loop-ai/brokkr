//! Regression tests for Commission 1455b5 final Slice 2B + `#288` residuals:
//! - Item 2: TOCTOU pending-cooldown recheck inside `append_clear_fenced`
//! - Item 5: durable realm-latch persistence when drift is observed in `judge_candidate`
//! - Item 6: cross-queue `(entry, generation)` hijacking blocked on imported runs
//! - Item 8: spawn fact distinguishes never-spawned vs already-spawned held-wait runs
//! - Item 9: lift-grant durability recovery across `ProjectionLag` and crash before `grant_lifts`
//! - Item 13: typed `Refusal` preserved in `conclude_in_journal` (`EmptyReason`)

use brokkr_core::ending::Ending;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::fold::{OperatorCommand, Refusal};
use brokkr_runtime::admission::{release_in_coordination, AdmissionError};
use brokkr_runtime::dispatch::{
    port_pass_held, take_port_dispatch, PortDispatcher, PortPassReport, PortPassRequest,
};
use brokkr_runtime::launch::{self, QueuedLaunch, RunMap};
use brokkr_runtime::realms::World;
use brokkr_runtime::{
    conclude_in_journal, operator_command_in_journal, Cause, CitedStore, ConcludeRefusal,
    EngineError, Named,
};
use brokkr_store::ports::{
    ClaimLease, ClaimOutcome, ClaimRequest, DynJournal, FsEventLog, Judgement, NewEvent,
    SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store::{Attribution, EntryId, NewEntry, QueueRefusal, StoreError};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;

use super::slice2b_edges::{
    append_ev, mk_adm_payload, setup_adm_ws, start_ev, write_rate_limit_bundle, LaggingProjection,
    RemoteLockCoord,
};
use super::{launch_req, new_run, open_fs_journal, write_parity_bundle};

fn journal_with_coord(root: &Path, coord: RemoteLockCoord) -> DynJournal {
    let log = FsEventLog::open(root.join("runs")).unwrap();
    let index = SqliteProjectionStore::open(root.join("index.db")).unwrap();
    DynJournal::new(Box::new(log), Box::new(index), Box::new(coord)).unwrap()
}

fn write_realms_map(ws: &Path, boundary: &str) -> std::path::PathBuf {
    let map_path = ws.join("realms.json");
    let map = json!({
        "schema": "forge.realms/v4",
        "realms": [{
            "name": "app",
            "path": ".",
            "default_branch": "main",
            "boundary": boundary
        }],
        "journal": "forge.db"
    });
    fs::write(&map_path, serde_json::to_vec_pretty(&map).unwrap()).unwrap();
    map_path
}

pub(super) fn minimal_run_manifest(feature: &str, entry_claim: Option<(i64, i64)>) -> Value {
    let mut m = json!({
        "engine": env!("CARGO_PKG_VERSION"),
        "feature": feature,
        "recipe": "test",
        "bundle_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
    });
    if let Some((entry, claim)) = entry_claim {
        m["queue_entry"] = json!({"entry": entry, "claim": claim});
    }
    m
}

fn run_pass_at(journal: &DynJournal, disp: &PortDispatcher, root: &Path) -> PortPassReport {
    let req = PortPassRequest::new(
        Some(root.to_path_buf()),
        std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin")),
        None,
    );
    port_pass_held(
        journal,
        disp,
        &req,
        || Ok(open_fs_journal(root)),
        |_, _| Ok(()),
        &mut |_| {},
    )
    .unwrap()
}

pub(super) fn failed_effect_id(events: &[EventEnvelope]) -> String {
    events
        .iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .and_then(|e| e.payload.get("effect_id").and_then(Value::as_str))
        .unwrap()
        .to_string()
}

fn append_held_wait_sequence(j: &DynJournal, run_id: &str, eff: &str, att: &str) -> EventEnvelope {
    let e1 = j.load_verified(run_id).unwrap().pop().unwrap();
    let e2 = append_ev(
        j,
        run_id,
        EventType::PhaseEntered,
        json!({"phase": "intake"}),
        Some(&e1.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let e2b = append_ev(
        j,
        run_id,
        EventType::EffectRequested,
        json!({"effect_id": eff, "phase": "intake", "seat": "intake"}),
        Some(&e2.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let e3 = append_ev(
        j,
        run_id,
        EventType::EffectStarted,
        json!({"effect_id": eff, "attempt_id": att}),
        Some(&e2b.event_id),
        Some(att),
        "2026-12-06T00:00:03Z",
    );
    append_ev(
        j,
        run_id,
        EventType::EffectFailed,
        json!({
            "effect_id": eff,
            "attempt_id": att,
            "error": "429",
            "waits": [{
                "provider": "openai",
                "route": "responses",
                "until": "2099-01-01T00:00:00Z",
                "words": "long hold",
                "seconds": 36000,
                "retry_after_seconds": 36000,
                "rounds": 1,
                "held": true,
                "max_seconds": 60
            }]
        }),
        Some(&e3.event_id),
        Some(att),
        "2026-12-06T00:00:04Z",
    )
}

fn inject_pending_peer_wait(fs_root: &Path, b3_id: &str, b3_hash: &str) {
    let log = FsEventLog::open(fs_root.join("runs")).unwrap();
    let coord_b = SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap();
    brokkr_store::ports::CoordinationStore::mark_cooldown_pending(&coord_b, "run-b-toctou", 4)
        .unwrap();
    let wait_env = NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "eff-b", "attempt_id": "att-b", "error": "429",
            "waits": [{
                "provider": "openai", "route": "responses",
                "until": "2099-01-01T00:00:00Z", "words": "rate limited",
                "seconds": 3600, "rounds": 1
            }]
        }),
        causation_id: Some(b3_id),
        attempt_id: Some("att-b"),
        ts: "2026-12-06T00:00:04Z",
    }
    .seal("run-b-toctou", 4, "ev-b-wait".into(), b3_hash);
    brokkr_store::ports::EventLog::append_envelopes(
        &log,
        "run-b-toctou",
        (3, b3_hash),
        &[wait_env],
    )
    .unwrap();
}

#[test]
fn b5_item2_append_clear_fenced_rechecks_pending_peer_after_external_scan() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-toctou");
    fs::create_dir_all(&fs_root).unwrap();

    let setup = open_fs_journal(&fs_root);
    let m_b = minimal_run_manifest("peer-b", None);
    let b1 = start_ev(
        &setup,
        "run-b-toctou",
        &m_b,
        "peer-b",
        "2026-12-06T00:00:01Z",
    );
    let b2 = append_ev(
        &setup,
        "run-b-toctou",
        EventType::PhaseEntered,
        json!({"phase": "intake"}),
        Some(&b1.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let b3 = append_ev(
        &setup,
        "run-b-toctou",
        EventType::EffectStarted,
        json!({"effect_id": "eff-b", "attempt_id": "att-b", "phase": "intake", "kind": "seat"}),
        Some(&b2.event_id),
        Some("att-b"),
        "2026-12-06T00:00:03Z",
    );
    let m_a = minimal_run_manifest("run-a", None);
    let a1 = start_ev(
        &setup,
        "run-a-toctou",
        &m_a,
        "run-a",
        "2026-12-06T00:00:01Z",
    );
    assert!(setup
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());
    drop(setup);

    let fs_for_hook = fs_root.clone();
    let b3_hash = b3.event_hash.clone();
    let coord =
        RemoteLockCoord::local(SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap())
            .with_before_clear_fence(move || {
                inject_pending_peer_wait(&fs_for_hook, &b3.event_id, &b3_hash);
            });

    let journal_a: DynJournal = journal_with_coord(&fs_root, coord);
    assert_eq!(journal_a.sync_pending_cooldowns().unwrap(), 0);
    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let err = journal_a
        .append_clear_fenced("run-a-toctou", &[("openai", "responses")], now, &mut || {
            journal_a.append_if_head(
                "run-a-toctou",
                (1, &a1.event_hash),
                NewEvent {
                    event_type: EventType::EffectStarted,
                    payload: json!({"effect_id": "eff-a", "attempt_id": "att-a"}),
                    causation_id: Some(&a1.event_id),
                    attempt_id: Some("att-a"),
                    ts: "2026-12-06T00:00:05Z",
                },
            )
        })
        .unwrap_err();
    assert!(matches!(err, StoreError::Queue(QueueRefusal::StartHeld(_))));
    assert_eq!(journal_a.load_verified("run-a-toctou").unwrap().len(), 1);
}

#[test]
fn b5_item5_port_pass_persists_realm_drift_observed_during_claim_judge() {
    let (_tmp, ws, bundle) = setup_adm_ws();
    let fs_root = ws.join("fs-item5");
    fs::create_dir_all(&fs_root).unwrap();
    let map_path = write_realms_map(&ws, "namespace");
    let mut run = new_run("item5-drift");
    run.map = RunMap::Named(World::load(&map_path).unwrap());
    let payload = QueuedLaunch::of(&launch_req(&ws, &bundle, fs_root.join("runs")), &run)
        .unwrap()
        .encode()
        .unwrap();

    let base_j = open_fs_journal(&fs_root);
    let entry = base_j
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();

    let ws_for_hook = ws.clone();
    let coord =
        RemoteLockCoord::local(SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap())
            .with_before_claim(move || {
                write_realms_map(&ws_for_hook, "open");
            });
    let journal: DynJournal = journal_with_coord(&fs_root, coord);
    let dispatcher = take_port_dispatch(&journal, Some(&fs_root))
        .unwrap()
        .unwrap();
    let report = run_pass_at(&journal, &dispatcher, &fs_root);
    assert!(report.started.is_empty());
    assert_eq!(report.deferred, 1);

    let queued = journal.coordination().queue_entry(entry).unwrap();
    assert!(
        queued.latch.is_some(),
        "drift observed in claim judge must be latched durably"
    );

    // Restoring the map before the latch is updated fails repin with MapMoved,
    // and a subsequent pass still refuses to start until an operator releases it.
    write_realms_map(&ws, "namespace");
    let restored_rel = release_in_coordination(
        base_j.coordination(),
        entry,
        Attribution {
            operator: "op",
            reason: "repin",
        },
    );
    assert!(
        matches!(restored_rel, Err(AdmissionError::MapMoved(id)) if id == entry),
        "expected MapMoved after restoring map, got: {restored_rel:?}"
    );
    let report2 = run_pass_at(&base_j, &dispatcher, &fs_root);
    assert!(report2.started.is_empty());
    assert!(base_j
        .coordination()
        .queue_entry(entry)
        .unwrap()
        .latch
        .is_some());

    // After restoring and refreshing the latch, release_in_coordination clears it cleanly.
    let released = release_in_coordination(
        base_j.coordination(),
        entry,
        Attribution {
            operator: "op",
            reason: "accept restored map",
        },
    )
    .unwrap();
    assert!(released.to_string().contains("no difference"));
    assert!(base_j
        .coordination()
        .queue_entry(entry)
        .unwrap()
        .latch
        .is_none());
}

fn seed_and_export_fenced_run(
    journal_a: &DynJournal,
    root_a: &Path,
) -> (PortDispatcher, Value, String) {
    let disp_a = take_port_dispatch(journal_a, Some(root_a))
        .unwrap()
        .unwrap();
    let ClaimOutcome::Claimed(claimed_a) = journal_a
        .coordination()
        .claim_next(
            &ClaimRequest {
                worker: &disp_a.worker,
                generation: disp_a.generation,
                now: "2026-12-06T00:00:01Z",
            },
            &mut |_| Judgement::Admit,
        )
        .unwrap()
    else {
        panic!("expected claim on queue A");
    };
    let manifest_a = minimal_run_manifest("queue-a-feat", Some((1, disp_a.generation.0)));
    let lease_a = ClaimLease {
        entry: claimed_a.id,
        worker: &disp_a.worker,
        generation: disp_a.generation,
    };
    journal_a
        .start_run_fenced(
            "run-imported-from-a",
            &manifest_a,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "queue-a-feat", "recipe": "test", "manifest": manifest_a}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
            lease_a,
        )
        .unwrap();
    let ndjson = journal_a.export_ndjson("run-imported-from-a").unwrap();
    (disp_a, manifest_a, ndjson)
}

#[test]
fn b5_item6_imported_run_cannot_hijack_local_stranded_launching_entry() {
    let test = "journal_ports_parity::slice2b_b5::b5_item6_imported_run_cannot_hijack_local_stranded_launching_entry";
    if !crate::own_home::in_own_home(test) {
        return;
    }
    let (_tmp, ws, bundle) = setup_adm_ws();
    let root_a = ws.join("queue-a");
    let root_b = ws.join("queue-b");
    let journal_a = open_fs_journal(&root_a);
    let journal_b = open_fs_journal(&root_b);

    let payload_b = mk_adm_payload(&ws, &bundle, &root_b);
    let entry_a = journal_a
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload_b,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let entry_b = journal_b
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload_b,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    assert_eq!(entry_a, EntryId(1));
    assert_eq!(entry_b, EntryId(1));

    let (disp_a, manifest_a, ndjson) = seed_and_export_fenced_run(&journal_a, &root_a);
    journal_b
        .import_ndjson("run-imported-from-a", &manifest_a, &ndjson)
        .unwrap();
    assert_eq!(
        journal_b
            .event_log()
            .run_claim_lease("run-imported-from-a")
            .unwrap(),
        None
    );

    let disp_b = take_port_dispatch(&journal_b, Some(&root_b))
        .unwrap()
        .unwrap();
    assert_eq!(disp_b.generation, disp_a.generation);
    let ClaimOutcome::Claimed(_) = journal_b
        .coordination()
        .claim_next(
            &ClaimRequest {
                worker: &disp_b.worker,
                generation: disp_b.generation,
                now: "2026-12-06T00:00:01Z",
            },
            &mut |_| Judgement::Admit,
        )
        .unwrap()
    else {
        panic!("expected claim on queue B");
    };

    let report = run_pass_at(&journal_b, &disp_b, &root_b);
    assert!(
        report.adopted.is_empty(),
        "imported run must never hijack local stranded launching entry: {report:?}"
    );
    assert_eq!(report.reconciled_reclaimed, vec![EntryId(1)]);
    assert_eq!(report.started.len(), 1);
    assert_ne!(report.started[0].run_id, "run-imported-from-a");
    assert!(journal_b
        .event_log()
        .run_claim_lease(&report.started[0].run_id)
        .unwrap()
        .is_some());
}

#[test]
fn b5_item8_spawned_held_wait_run_is_not_readopted_on_standing_tick() {
    let test = "journal_ports_parity::slice2b_b5::b5_item8_spawned_held_wait_run_is_not_readopted_on_standing_tick";
    if !crate::own_home::in_own_home(test) {
        return;
    }
    let (_tmp, ws, bundle) = setup_adm_ws();
    let fs_root = ws.join("fs-item8");
    let journal = open_fs_journal(&fs_root);
    let payload = mk_adm_payload(&ws, &bundle, &fs_root);
    let entry = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();

    let disp = take_port_dispatch(&journal, Some(&fs_root))
        .unwrap()
        .unwrap();
    let first = run_pass_at(&journal, &disp, &fs_root);
    assert_eq!(first.started.len(), 1);
    let run_id = first.started[0].run_id.clone();

    let _held_ev = append_held_wait_sequence(&journal, &run_id, "eff-item8", "att-item8");
    assert!(!journal.coordination().queue_entry_spawned(entry).unwrap());

    let second = run_pass_at(&journal, &disp, &fs_root);
    assert_eq!(second.adopted.len(), 1);
    assert_eq!(second.adopted[0].run_id, run_id);

    // The driver starts after the active listing includes the unspawned claim.
    let coord =
        RemoteLockCoord::local(SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap());
    let worker = disp.worker.clone();
    let generation = disp.generation;
    *coord.after_listing.lock().unwrap() = Some(Box::new(move || {
        journal
            .coordination()
            .queue_spawn_port(entry, &worker, generation, "driver spawned")
            .unwrap();
    }));
    let journal = journal_with_coord(&fs_root, coord);
    let third = run_pass_at(&journal, &disp, &fs_root);
    assert!(journal.coordination().queue_entry_spawned(entry).unwrap());
    assert!(
        third.adopted.is_empty(),
        "already-spawned held-wait run must not be re-adopted on every standing tick"
    );
    assert!(third.started.is_empty());
}

pub(super) fn rate_limit_bundle_in(base: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let ws = base.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let rl_root = base.join("rl");
    let bundle = write_rate_limit_bundle(&ws, &rl_root);
    let bjson_path = bundle.join("bundle.json");
    let mut bjson: Value = serde_json::from_str(&fs::read_to_string(&bjson_path).unwrap()).unwrap();
    bjson["seats"]["intake"]["limits"] = json!({"max_attempts": 3});
    fs::write(&bjson_path, serde_json::to_vec_pretty(&bjson).unwrap()).unwrap();
    (ws, bundle)
}

pub(super) fn drive_rate_limited_run(
    root: &Path,
    ws: &Path,
    bundle: &Path,
    feature: &str,
) -> String {
    fs::create_dir_all(root).unwrap();
    let mut engine = launch::start_in_journal(
        launch_req(ws, bundle, root.join("runs")),
        new_run(feature),
        open_fs_journal(root),
        Some(root.to_path_buf()),
        &mut |_| {},
    )
    .unwrap();
    engine.drive().unwrap();
    engine.run_id.clone()
}

pub(super) fn resume_fs_run(
    root: &Path,
    ws: &Path,
    bundle: &Path,
    run_id: &str,
) -> brokkr_runtime::Engine {
    launch::resume_in_journal(
        launch_req(ws, bundle, root.join("runs")),
        run_id,
        open_fs_journal(root),
        Some(root.to_path_buf()),
    )
    .unwrap()
}

pub(super) fn open_rate_limited_run(
    root: &Path,
    run_id: &str,
) -> (DynJournal, Vec<EventEnvelope>, String) {
    let journal = open_fs_journal(root);
    let events = journal.load_verified(run_id).unwrap();
    let effect = failed_effect_id(&events);
    (journal, events, effect)
}

#[test]
fn b5_item9_lift_grants_recover_across_projection_lag_and_crash_before_grant_write() {
    if !crate::own_home::in_own_home(
        "journal_ports_parity::slice2b_b5::b5_item9_lift_grants_recover_across_projection_lag_and_crash_before_grant_write",
    ) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (ws, bundle) = rate_limit_bundle_in(tmp.path());

    // Subcase A: ProjectionLag on operator/command_accepted(lift) still persists the lift grant.
    let root_a = tmp.path().join("fs-item9a");
    fs::create_dir_all(&root_a).unwrap();
    let mut eng_a = launch::start_in_journal(
        launch_req(&ws, &bundle, root_a.join("runs")),
        new_run("item9-lag"),
        open_fs_journal(&root_a),
        Some(root_a.clone()),
        &mut |_| {},
    )
    .unwrap();
    let run_a = eng_a.run_id.clone();
    let _ = eng_a.drive();
    drop(eng_a);

    let events_a = open_fs_journal(&root_a).load_verified(&run_a).unwrap();
    let accept_seq = events_a.len() + 2;
    let eff_a = failed_effect_id(&events_a);
    let tripped = Arc::new(AtomicBool::new(false));
    let lag_j: DynJournal = DynJournal::new(
        Box::new(FsEventLog::open(root_a.join("runs")).unwrap()),
        Box::new(LaggingProjection {
            inner: SqliteProjectionStore::open(root_a.join("index.db")).unwrap(),
            fail_on_seq: Arc::new(AtomicUsize::new(accept_seq)),
            tripped: Arc::clone(&tripped),
        }),
        Box::new(SqliteCoordinationStore::open(root_a.join("queue.db")).unwrap()),
    )
    .unwrap();
    let err = operator_command_in_journal(
        &lag_j,
        Some(&root_a),
        &run_a,
        OperatorCommand::Lift,
        "op",
        "probe now",
    )
    .unwrap_err();
    assert!(matches!(
        err,
        EngineError::Store(StoreError::ProjectionLag { .. })
    ));
    assert!(tripped.load(std::sync::atomic::Ordering::SeqCst));
    let lifts_a = lag_j.coordination().effect_lifts(&run_a, &eff_a).unwrap();
    assert!(
        !lifts_a.unconsumed.is_empty(),
        "best-effort lift grant must be persisted even on ProjectionLag; events={:?}",
        lag_j.load_verified(&run_a).unwrap()
    );

    assert_item9_crash_recovery(tmp.path(), &ws, &bundle);
}

fn assert_item9_crash_recovery(base: &Path, ws: &Path, bundle: &Path) {
    // Subcase B: hard crash after appending [commanded(lift), accepted] before grant_lifts.
    let root_b = base.join("fs-item9b");
    fs::create_dir_all(&root_b).unwrap();
    let mut eng_b = launch::start_in_journal(
        launch_req(ws, bundle, root_b.join("runs")),
        new_run("item9-crash"),
        open_fs_journal(&root_b),
        Some(root_b.clone()),
        &mut |_| {},
    )
    .unwrap();
    let run_b = eng_b.run_id.clone();
    let _ = eng_b.drive();
    drop(eng_b);

    let jb = open_fs_journal(&root_b);
    let events_b = jb.load_verified(&run_b).unwrap();
    let eff_b = failed_effect_id(&events_b);
    let tail = events_b.last().unwrap();
    let ev_rej = seed_nonlift_operator_events(&jb, &run_b, &tail.event_id);
    let cmd_id = "cmd-item9-crash";
    let ev_cmd = append_ev(
        &jb,
        &run_b,
        EventType::OperatorCommanded,
        json!({
            "command_id": cmd_id,
            "command": "lift",
            "operator": "op",
            "reason": "crash before grant_lifts",
            "args": {}
        }),
        Some(&ev_rej.event_id),
        None,
        "2026-12-06T00:05:00Z",
    );
    let _ev_acc = append_ev(
        &jb,
        &run_b,
        EventType::OperatorAccepted,
        json!({
            "command_id": cmd_id,
            "command": "lift",
            "operator": "op",
            "reason": "crash before grant_lifts"
        }),
        Some(&ev_cmd.event_id),
        None,
        "2026-12-06T00:05:01Z",
    );
    assert!(jb
        .coordination()
        .effect_lifts(&run_b, &eff_b)
        .unwrap()
        .unconsumed
        .is_empty());
    assert_eq!(jb.coordination().lift_high_water().unwrap(), Some(0));

    assert_item9_nolift_refusal(base, ws, bundle, &root_b, &run_b);

    let mut resumed = launch::resume_in_journal(
        launch_req(ws, bundle, root_b.join("runs")),
        &run_b,
        open_fs_journal(&root_b),
        Some(root_b.clone()),
    )
    .unwrap();
    let drive_res = resumed.drive();
    drop(resumed);

    let end = drive_res
        .expect("recovered lift grant must authorize probe rather than refusing held wait");
    assert_eq!(
        jb.coordination().lift_high_water().unwrap(),
        Some(1),
        "sync_port_lifts must materialize the missing provider_lifts grant row"
    );
    assert!(
        matches!(
            end.state.run,
            brokkr_core::fold::Run::AwaitingOperator { .. }
        ),
        "expected recovered lift grant to drive the probe attempt, got: {:?}",
        end.state.run
    );
}

#[test]
fn b5_item13_conclude_in_journal_carries_typed_empty_reason_refusal() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    fs::create_dir_all(&ws).unwrap();
    let bundle = write_parity_bundle(&ws, &tmp.path().join("b"), "item13-agent", None);
    let fs_root = tmp.path().join("fs-item13");
    let eng = launch::start_in_journal(
        launch_req(&ws, &bundle, fs_root.join("runs")),
        new_run("item13-conclude"),
        open_fs_journal(&fs_root),
        Some(fs_root.clone()),
        &mut |_| {},
    )
    .unwrap();
    let run_id = eng.run_id.clone();
    drop(eng);

    let j = open_fs_journal(&fs_root);
    let named = Named {
        operator: "op",
        reason: "   ",
        cause: Cause {
            ending: Ending::Withdrawn,
            by_realm: None,
            by_run: None,
            by_ref: None,
        },
    };
    let err = conclude_in_journal(
        &j,
        &CitedStore::Journal(&j),
        Some(&fs_root),
        &run_id,
        &named,
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            EngineError::ConcludeRefused {
                why: ConcludeRefusal::StopRefused {
                    refusal: Refusal::EmptyReason,
                },
                ..
            }
        ),
        "expected typed EmptyReason refusal, got: {err:?}"
    );
}

fn seed_nonlift_operator_events(
    jb: &DynJournal,
    run_id: &str,
    cause_id: &str,
) -> brokkr_core::EventEnvelope {
    let ev_other_cmd = append_ev(
        jb,
        run_id,
        EventType::OperatorCommanded,
        json!({
            "command_id": "cmd-nonlift-release",
            "command": "release",
            "operator": "op",
            "reason": "non-lift release",
            "args": {"reason": "non-lift release"}
        }),
        Some(cause_id),
        None,
        "2026-12-06T00:04:50Z",
    );
    let ev_other_acc = append_ev(
        jb,
        run_id,
        EventType::OperatorAccepted,
        json!({
            "command_id": "cmd-nonlift-release",
            "command": "release",
            "operator": "op",
            "reason": "non-lift release"
        }),
        Some(&ev_other_cmd.event_id),
        None,
        "2026-12-06T00:04:51Z",
    );
    let ev_rej_cmd = append_ev(
        jb,
        run_id,
        EventType::OperatorCommanded,
        json!({
            "command_id": "cmd-nonlift-rej",
            "command": "retry",
            "operator": "op",
            "reason": "rejected retry",
            "args": {}
        }),
        Some(&ev_other_acc.event_id),
        None,
        "2026-12-06T00:04:54Z",
    );
    append_ev(
        jb,
        run_id,
        EventType::OperatorRejected,
        json!({
            "command_id": "cmd-nonlift-rej",
            "command": "retry",
            "operator": "op",
            "reason": "not_parked"
        }),
        Some(&ev_rej_cmd.event_id),
        None,
        "2026-12-06T00:04:55Z",
    )
}

fn assert_item9_nolift_refusal(base: &Path, ws: &Path, bundle: &Path, root_b: &Path, run_b: &str) {
    let root_bad = base.join("fs-item9-nolift");
    fs::create_dir_all(root_bad.join("runs").join(run_b)).unwrap();
    for name in ["manifest.json", "events.ndjson", "tip.json"] {
        let src_f = root_b.join("runs").join(run_b).join(name);
        if src_f.exists() {
            fs::copy(&src_f, root_bad.join("runs").join(run_b).join(name)).unwrap();
        }
    }
    fs::copy(root_b.join("queue.db"), root_bad.join("queue.db")).unwrap();
    fs::copy(root_b.join("index.db"), root_bad.join("index.db")).unwrap();
    let bad_coord = SqliteCoordinationStore::open(root_bad.join("queue.db")).unwrap();
    let conn = rusqlite::Connection::open(root_bad.join("queue.db")).unwrap();
    conn.execute("UPDATE meta SET value = '7' WHERE key = 'queue_schema'", [])
        .unwrap();
    drop(conn);
    let nolift_j: DynJournal = DynJournal::new(
        Box::new(FsEventLog::open(root_bad.join("runs")).unwrap()),
        Box::new(SqliteProjectionStore::open(root_bad.join("index.db")).unwrap()),
        Box::new(bad_coord),
    )
    .unwrap();
    let mut bad_resumed = launch::resume_in_journal(
        launch_req(ws, bundle, root_bad.join("runs")),
        run_b,
        nolift_j,
        Some(root_bad.clone()),
    )
    .unwrap();
    let bad_res = bad_resumed.drive();
    drop(bad_resumed);
    assert!(
        matches!(bad_res, Err(EngineError::HeldWait(_)))
            || matches!(
                bad_res,
                Ok(ref end) if matches!(end.state.run, brokkr_core::fold::Run::AwaitingOperator { .. })
            ),
        "resume against a lift-less queue.db must fail closed (park or refuse), got: {bad_res:?}"
    );
}

fn mk_mapped_payload(
    ws: &Path,
    bundle: &Path,
    map_path: &Path,
    fs_root: &Path,
    name: &str,
) -> String {
    let mut run = new_run(name);
    run.map = RunMap::Named(World::load(map_path).unwrap());
    QueuedLaunch::of(&launch_req(ws, bundle, fs_root.join("unused.db")), &run)
        .unwrap()
        .encode()
        .unwrap()
}

#[test]
fn b6_item2_port_pass_drift_deferred_repin_race_and_benign_latch_refusal() {
    let test = "journal_ports_parity::slice2b_b5::b6_item2_port_pass_drift_deferred_repin_race_and_benign_latch_refusal";
    if !crate::own_home::in_own_home(test) {
        return;
    }
    let (_tmp, ws, bundle) = setup_adm_ws();
    let map_path = write_realms_map(&ws, "namespace");
    assert_b6_item2_deferred_drift_persists(&ws, &bundle, &map_path);
    assert_b6_item2_repin_race_refuses_stale_latch(&ws, &bundle, &map_path);
    assert_b6_item2_benign_latch_refusal_settles_claimed(&ws, &bundle, &map_path);
}

fn assert_b6_item2_deferred_drift_persists(ws: &Path, bundle: &Path, map_path: &Path) {
    use brokkr_store::{Wait, WaitOn};
    // (a) Drift observed during claim_next is persisted durably BEFORE returning Deferred
    //     (even when multiple entries are deferred) and survives crash + restore of A.
    let root_a = ws.join("fs-b6-item2a");
    fs::create_dir_all(&root_a).unwrap();
    let base_a = open_fs_journal(&root_a);
    let payload_a = mk_mapped_payload(ws, bundle, map_path, &root_a, "b6-2a-first");
    let entry_a = base_a
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload_a,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let payload_b = mk_adm_payload(ws, bundle, &root_a);
    let wait_a = [Wait {
        entry: entry_a,
        on: WaitOn::Completed,
    }];
    let _entry_b = base_a
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload_b,
                priority: 1,
                waits: &wait_a,
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    let ws_a = ws.to_path_buf();
    let coord_a =
        RemoteLockCoord::local(SqliteCoordinationStore::open(root_a.join("queue.db")).unwrap())
            .with_before_claim(move || {
                write_realms_map(&ws_a, "open");
            });
    let j_a: DynJournal = DynJournal::new(
        Box::new(FsEventLog::open(root_a.join("runs")).unwrap()),
        Box::new(SqliteProjectionStore::open(root_a.join("index.db")).unwrap()),
        Box::new(coord_a),
    )
    .unwrap();
    let disp_a = take_port_dispatch(&j_a, Some(&root_a)).unwrap().unwrap();
    let rep_a = run_pass_at(&j_a, &disp_a, &root_a);
    assert!(rep_a.started.is_empty());
    assert_eq!(rep_a.deferred, 2);
    drop(disp_a);
    // Simulate crash + operator restoring A's realms map without repinning.
    write_realms_map(ws, "namespace");
    assert!(
        base_a
            .coordination()
            .queue_entry(entry_a)
            .unwrap()
            .latch
            .is_some(),
        "drift latch must already be durable before Deferred returned"
    );
    let disp_a2 = take_port_dispatch(&base_a, Some(&root_a)).unwrap().unwrap();
    let rep_a2 = run_pass_at(&base_a, &disp_a2, &root_a);
    assert!(rep_a2.started.is_empty());
    drop(disp_a2);
}

fn assert_b6_item2_repin_race_refuses_stale_latch(ws: &Path, bundle: &Path, map_path: &Path) {
    use brokkr_store::ports::CoordinationStore;
    // (b) Concurrent repin from P1 to P2 between claim judge and latch write MUST refuse
    //     latching stale P1 drift over P2 (fenced against the exact measured Seen pin).
    let root_b = ws.join("fs-b6-item2b");
    fs::create_dir_all(&root_b).unwrap();
    write_realms_map(ws, "namespace");
    let p1 = mk_mapped_payload(ws, bundle, map_path, &root_b, "b6-2b-p1");
    let base_b = open_fs_journal(&root_b);
    let entry_repin = base_b
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &p1,
                priority: 5,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let seen_p1 = base_b
        .coordination()
        .queue_entry(entry_repin)
        .unwrap()
        .seen();
    let ws_b = ws.to_path_buf();
    let root_b_hook = root_b.clone();
    let bundle_b = bundle.to_path_buf();
    let ws_b_latch = ws.to_path_buf();
    let coord_b =
        RemoteLockCoord::local(SqliteCoordinationStore::open(root_b.join("queue.db")).unwrap())
            .with_before_claim(move || {
                write_realms_map(&ws_b, "open");
            })
            .with_after_claim(move || {
                // Concurrent operator repins entry from P1 -> P2 right after judge measured P1.
                let map_p2 = ws_b_latch.join("realms.json");
                let p2 = mk_mapped_payload(
                    &ws_b_latch,
                    &bundle_b,
                    &map_p2,
                    &root_b_hook,
                    "b6-2b-p2",
                );
                let peer = SqliteCoordinationStore::open(root_b_hook.join("queue.db")).unwrap();
                // Because claim_next now commits realm-drift latches atomically
                // BEFORE returning Deferred, the latch is ALREADY durable here:
                // stale seen_p1 (latch=None) is refused with LatchMoved, and
                // repinning against the observed latch releases it cleanly to P2.
                let stale = peer.queue_repin(
                    entry_repin,
                    &p2,
                    seen_p1,
                    Attribution {
                        operator: "op",
                        reason: "stale repin to P2",
                    },
                );
                assert!(
                    matches!(
                        stale,
                        Err(StoreError::Queue(brokkr_store::QueueRefusal::LatchMoved {
                            standing: Some(_),
                            ..
                        }))
                    ),
                    "expected LatchMoved because drift is already durable when claim_next returns Deferred, got {stale:?}"
                );
                let live_seen = peer.queue_entry(entry_repin).unwrap().seen();
                assert!(live_seen.latch().is_some());
                peer.queue_repin(
                    entry_repin,
                    &p2,
                    live_seen,
                    Attribution {
                        operator: "op",
                        reason: "repin to P2 over durable latch",
                    },
                )
                .unwrap();
            });
    let j_b: DynJournal = DynJournal::new(
        Box::new(FsEventLog::open(root_b.join("runs")).unwrap()),
        Box::new(SqliteProjectionStore::open(root_b.join("index.db")).unwrap()),
        Box::new(coord_b),
    )
    .unwrap();
    let disp_b = take_port_dispatch(&j_b, Some(&root_b)).unwrap().unwrap();
    let rep_b = run_pass_at(&j_b, &disp_b, &root_b);
    assert!(rep_b.started.is_empty());
    let after_b = base_b.coordination().queue_entry(entry_repin).unwrap();
    assert!(
        after_b.latch.is_none(),
        "repin over durable latch must leave P2 unlatched"
    );
    assert!(after_b.payload.contains("b6-2b-p2"));
    drop(disp_b);
}

fn assert_b6_item2_benign_latch_refusal_settles_claimed(ws: &Path, bundle: &Path, map_path: &Path) {
    use brokkr_store::ports::CoordinationStore;
    use brokkr_store::EntryState;
    // (c) Benign latch refusal on drifted entry A does NOT strand a concurrently Claimed entry B.
    let root_c = ws.join("fs-b6-item2c");
    fs::create_dir_all(&root_c).unwrap();
    write_realms_map(ws, "namespace");
    let base_c = open_fs_journal(&root_c);
    let payload_c_drift = mk_mapped_payload(ws, bundle, map_path, &root_c, "b6-2c-drift");
    let entry_c_drift = base_c
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload_c_drift,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let seen_c_drift = base_c
        .coordination()
        .queue_entry(entry_c_drift)
        .unwrap()
        .seen();
    let payload_c_ok = mk_adm_payload(ws, bundle, &root_c);
    let entry_c_ok = base_c
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload_c_ok,
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    let ws_c = ws.to_path_buf();
    let root_c_hook = root_c.clone();
    let coord_c =
        RemoteLockCoord::local(SqliteCoordinationStore::open(root_c.join("queue.db")).unwrap())
            .with_before_claim(move || {
                write_realms_map(&ws_c, "open");
            })
            .with_after_claim(move || {
                // Entry A is already durably latched inside claim_next before
                // claim_next returns Claimed(B), and repinning over the latch
                // while B is Claimed still leaves settle_claimed linking B.
                let peer = SqliteCoordinationStore::open(root_c_hook.join("queue.db")).unwrap();
                let live_seen = peer.queue_entry(entry_c_drift).unwrap().seen();
                assert!(
                    live_seen.latch().is_some(),
                    "drifted entry A must already be latched when claim_next returns"
                );
                assert_ne!(live_seen, seen_c_drift);
                peer.queue_repin(
                    entry_c_drift,
                    &payload_c_ok,
                    live_seen,
                    Attribution {
                        operator: "op",
                        reason: "concurrent repin over durable latch",
                    },
                )
                .unwrap();
            });
    let j_c: DynJournal = DynJournal::new(
        Box::new(FsEventLog::open(root_c.join("runs")).unwrap()),
        Box::new(SqliteProjectionStore::open(root_c.join("index.db")).unwrap()),
        Box::new(coord_c),
    )
    .unwrap();
    let disp_c = take_port_dispatch(&j_c, Some(&root_c)).unwrap().unwrap();
    let rep_c = run_pass_at(&j_c, &disp_c, &root_c);
    assert!(
        rep_c.started.iter().any(|s| s.entry == entry_c_ok),
        "claimed entry B must still be settled and started: {rep_c:?}"
    );
    assert!(
        matches!(
            base_c.coordination().queue_entry(entry_c_ok).unwrap().state,
            EntryState::Claimed { .. }
        ),
        "entry B must be linked (Claimed), never stranded in Launching"
    );
}

#[test]
fn b6_item8_held_drive_distinguishes_written_already_materialized_and_expired() {
    if !crate::own_home::in_own_home(
        "journal_ports_parity::slice2b_b5::b6_item8_held_drive_distinguishes_written_already_materialized_and_expired",
    ) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (ws, bundle) = rate_limit_bundle_in(tmp.path());

    // Run on fs: with RemoteLockCoord::with_pre_materialize_cooldowns(), so when
    // apply_port_cooldowns runs, newly_inserted_held == 0 while active_held == 1
    // (simulating peer sync / PG atomic cooldown insertion).
    let root = tmp.path().join("fs-item8");
    fs::create_dir_all(&root).unwrap();
    let coord =
        RemoteLockCoord::local(SqliteCoordinationStore::open(root.join("queue.db")).unwrap())
            .with_pre_materialize_cooldowns();
    let journal = super::fs_journal_over(&root, Box::new(coord));
    let mut eng = launch::start_in_journal(
        launch_req(&ws, &bundle, root.join("runs")),
        new_run("b6-item8"),
        journal,
        Some(root.clone()),
        &mut |_| {},
    )
    .unwrap();
    let run_id = eng.run_id.clone();
    // Drive MUST end quietly (honoring HeldDrive::AlreadyMaterialized), NOT err HeldWait!
    let ended = eng
        .drive()
        .expect("already-materialized held drive must end quietly");
    assert!(matches!(
        ended.state.run,
        brokkr_core::fold::Run::Running(_)
    ));
    drop(eng);

    // Verify exact counts on replay vs fresh insert via apply_cooldowns_counted.
    let check_j = open_fs_journal(&root);
    let evs = check_j.load_verified(&run_id).unwrap();
    let fail_ev = evs
        .iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .unwrap();
    // Fresh store: first insert reports (1, 1, 1); peer-materialized replay reports (0, 1, 0).
    let fresh_coord =
        SqliteCoordinationStore::open(tmp.path().join("fresh-item8-queue.db")).unwrap();
    let fresh = brokkr_store::ports::CoordinationStore::apply_cooldowns_counted(
        &fresh_coord,
        &run_id,
        std::slice::from_ref(fail_ev),
    )
    .unwrap();
    assert_eq!(
        (fresh.inserted, fresh.active_held, fresh.newly_inserted_held),
        (1, 1, 1)
    );
    let replay = check_j
        .apply_cooldowns_counted(&run_id, std::slice::from_ref(fail_ev))
        .unwrap();
    assert_eq!(
        (
            replay.inserted,
            replay.active_held,
            replay.newly_inserted_held
        ),
        (0, 1, 0)
    );

    // A fresh resume BEFORE the wait end MUST still refuse with HeldWait.
    let mut resumed = resume_fs_run(&root, &ws, &bundle, &run_id);
    assert!(matches!(resumed.drive(), Err(EngineError::HeldWait(_))));
}

#[test]
fn b6_item4_zero_row_lift_round_scoping_live_wait_reload_and_typed_readers() {
    if !crate::own_home::in_own_home(
        "journal_ports_parity::slice2b_b5::b6_item4_zero_row_lift_round_scoping_live_wait_reload_and_typed_readers",
    ) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (ws, bundle) = rate_limit_bundle_in(tmp.path());

    assert_b6_item4_zero_row_l2_idempotency(tmp.path(), &ws, &bundle);
    assert_b6_item4_round1_lift_never_grants_round2(tmp.path(), &ws, &bundle);
    assert_b6_item4_missing_operator_refused(tmp.path(), &ws, &bundle);
    assert_b6_item4_live_wait_reloads_crashed_lift(tmp.path(), &ws);
}

fn assert_b6_item4_zero_row_l2_idempotency(base: &Path, ws: &Path, bundle: &Path) {
    let root = base.join("fs-item4a");
    let run_id = drive_rate_limited_run(&root, ws, bundle, "b6-item4a");
    let (j, _, eff_id) = open_rate_limited_run(&root, &run_id);

    // L1 accepted -> mints grant G1.
    operator_command_in_journal(&j, Some(&root), &run_id, OperatorCommand::Lift, "op", "L1")
        .unwrap();
    let lifts1 = j.coordination().effect_lifts(&run_id, &eff_id).unwrap();
    assert_eq!(lifts1.unconsumed.len(), 1);
    let g1 = lifts1.unconsumed[0].clone();

    // L2 accepted while L1 still covers the held site -> plans zero new rows,
    // durably records L2 as handled.
    operator_command_in_journal(&j, Some(&root), &run_id, OperatorCommand::Lift, "op", "L2")
        .unwrap();
    assert_eq!(
        j.coordination()
            .effect_lifts(&run_id, &eff_id)
            .unwrap()
            .unconsumed
            .len(),
        1
    );

    answer_grant_and_peer_recool(&j, &run_id, &eff_id, &g1);

    // Resuming runs sync_port_lifts: old already-satisfied L2 MUST NOT mint a fresh grant!
    let mut resumed = resume_fs_run(&root, ws, bundle, &run_id);
    let dr = resumed.drive();
    assert!(
        j.coordination()
            .effect_lifts(&run_id, &eff_id)
            .unwrap()
            .unconsumed
            .is_empty(),
        "already-satisfied L2 must never replan a fresh grant after L1 answered + peer re-cool; drive={dr:?}"
    );
    let qconn = rusqlite::Connection::open(root.join("queue.db")).unwrap();
    let total_lift_rows: i64 = qconn
        .query_row(
            "SELECT COUNT(*) FROM provider_lifts WHERE run_id = ?1",
            [&run_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        total_lift_rows, 1,
        "already-satisfied L2 must never insert a second provider_lifts row"
    );
    assert_eq!(
        j.coordination()
            .effect_lifts(&run_id, &eff_id)
            .unwrap()
            .answered
            .len(),
        1,
        "only L1 may ever have been granted/answered"
    );
    assert!(
        matches!(
            dr,
            Ok(ref end)
                if matches!(end.state.run, brokkr_core::fold::Run::AwaitingOperator { .. })
        ),
        "peer re-cool must park instead of being bypassed by old L2; got {dr:?}"
    );
}

pub(super) fn answer_grant_and_peer_recool(
    j: &DynJournal,
    run_id: &str,
    eff_id: &str,
    g1: &brokkr_store::LiftGrant,
) {
    let now = time::OffsetDateTime::now_utc();
    let hold = brokkr_store::ProbeHold {
        run_id,
        effect_id: eff_id,
        attempt_id: &g1.probe,
        site: "",
        rounds: 1,
        provider: "s2b-rl",
        route: "s2b-rl",
        deadline: now + time::Duration::seconds(30),
    };
    let held = j.coordination().hold_probe(&hold, Some(g1), now).unwrap();
    j.coordination()
        .end_probe(Some(held), true, now + time::Duration::seconds(1))
        .unwrap();
    let _ = j
        .start_run(
            "peer-recool",
            &json!({"engine": "0.17.0", "feature": "peer"}),
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "peer", "manifest": {"engine": "0.17.0", "feature": "peer"}}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:00Z",
            },
        )
        .unwrap();
    let future_recorded = (now + time::Duration::seconds(5))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let future_until = (now + time::Duration::seconds(3600))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let peer_fail = append_ev(
        j,
        "peer-recool",
        EventType::EffectFailed,
        json!({
            "effect_id": "peer-fx",
            "attempt_id": "peer-att",
            "error": "rate_limit",
            "waits": [{
                "provider": "s2b-rl",
                "route": "s2b-rl",
                "words": "429",
                "seconds": 3600,
                "until": future_until,
                "rounds": 1
            }]
        }),
        None,
        Some("peer-att"),
        &future_recorded,
    );
    j.apply_cooldowns("peer-recool", &[peer_fail]).unwrap();
}

pub(super) fn append_accepted_lift(
    j: &DynJournal,
    run_id: &str,
    cause_id: &str,
    cmd_id: &str,
    args: Value,
    ts: &str,
) -> String {
    let c = append_ev(
        j,
        run_id,
        EventType::OperatorCommanded,
        json!({"command_id": cmd_id, "command": "lift", "operator": "op", "args": args}),
        Some(cause_id),
        None,
        ts,
    );
    let a = append_ev(
        j,
        run_id,
        EventType::OperatorAccepted,
        json!({"command_id": cmd_id, "operator": "op", "reason": "lift r1"}),
        Some(&c.event_id),
        None,
        ts,
    );
    a.event_id
}

fn assert_b6_item4_round1_lift_never_grants_round2(base: &Path, ws: &Path, bundle: &Path) {
    let root = base.join("fs-item4c");
    let run_id = drive_rate_limited_run(&root, ws, bundle, "b6-item4c");
    let (j, evs, eff_id) = open_rate_limited_run(&root, &run_id);
    let wait_seq = evs
        .iter()
        .rfind(|e| e.event_type == EventType::EffectFailed)
        .unwrap()
        .seq;
    let tail = evs.last().unwrap();

    let now = time::OffsetDateTime::now_utc();
    let ts_r1 = (now - time::Duration::seconds(30))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let a1_id = append_accepted_lift(
        &j,
        &run_id,
        &tail.event_id,
        "cmd-r1-scoped",
        json!({"waiting_seq": wait_seq, "rounds": {"": 1}}),
        &ts_r1,
    );
    let _ = append_accepted_lift(&j, &run_id, &a1_id, "cmd-r1-legacy", json!({}), &ts_r1);

    let round2_until = now + time::Duration::seconds(3600);
    j.coordination()
        .append_round(
            brokkr_store::CooldownRound {
                run_id: &run_id,
                event_seq: wait_seq,
                site: "",
                provider: "s2b-rl",
                route: "s2b-rl",
                until_at: round2_until,
                reason: "probe failed",
                retry_after_seconds: Some(3600),
                rounds: 2,
                seconds: 3600,
                ends: None,
            },
            Some(brokkr_core::Held { max_seconds: 60 }),
        )
        .unwrap();

    let mut resumed = resume_fs_run(&root, ws, bundle, &run_id);
    assert!(matches!(resumed.drive(), Err(EngineError::HeldWait(_))));
    assert!(
        j.coordination()
            .effect_lifts(&run_id, &eff_id)
            .unwrap()
            .unconsumed
            .is_empty(),
        "round-1 lift must never mint a grant for round 2"
    );
}

fn assert_b6_item4_missing_operator_refused(base: &Path, ws: &Path, bundle: &Path) {
    let root = base.join("fs-item4d");
    let run_id = drive_rate_limited_run(&root, ws, bundle, "b6-item4d");
    let (j, evs, eff_id) = open_rate_limited_run(&root, &run_id);
    let tail = evs.last().unwrap();

    let c_bad = append_ev(
        &j,
        &run_id,
        EventType::OperatorCommanded,
        json!({"command_id": "cmd-no-op", "command": "lift", "args": {}}),
        Some(&tail.event_id),
        None,
        "2026-12-06T00:05:00Z",
    );
    let _a_bad = append_ev(
        &j,
        &run_id,
        EventType::OperatorAccepted,
        json!({"command_id": "cmd-no-op", "reason": "missing op"}),
        Some(&c_bad.event_id),
        None,
        "2026-12-06T00:05:01Z",
    );

    let mut resumed = resume_fs_run(&root, ws, bundle, &run_id);
    let res = resumed.drive();
    drop(resumed);
    assert!(
        j.coordination()
            .effect_lifts(&run_id, &eff_id)
            .unwrap()
            .unconsumed
            .is_empty(),
        "malformed lift missing operator must never mint a grant"
    );
    let end = res.expect("malformed lift must park with explicit lift refusal");
    assert!(
        matches!(
            end.state.run,
            brokkr_core::fold::Run::AwaitingOperator { .. }
        ),
        "expected AwaitingOperator park for malformed lift, got {:?}",
        end.state.run
    );
    let parked_evs = j.load_verified(&run_id).unwrap();
    let park_reason = parked_evs
        .iter()
        .rev()
        .find(|e| e.event_type == EventType::RunParked)
        .and_then(|e| e.payload.get("reason").and_then(Value::as_str))
        .unwrap_or("");
    assert!(
        park_reason.contains("malformed operator/commanded payload"),
        "expected specific malformed-lift refusal in run/parked reason, got: {park_reason}"
    );
}

fn write_live_rl_bundle(base: &Path, ws: &Path) -> std::path::PathBuf {
    let live_root = base.join("live-rl");
    fs::create_dir_all(live_root.join("bundle/roles")).unwrap();
    let flag = live_root.join("fired");
    let driver = live_root.join("live_driver.py");
    fs::write(
        &driver,
        format!(
            "{}FLAG = {:?}\n{}",
            super::PY_DRIVER_PREAMBLE,
            flag.to_str().unwrap(),
            r#"
if not sys.stdin.readline():
    sys.exit(0)
send({"type": "capabilities", "driver": "live-rl", "version": "1", "supports": [], "probe": True})
start_line = sys.stdin.readline()
if not start_line:
    sys.exit(0)
msg = json.loads(start_line)
eid, aid = msg["effect_id"], msg["attempt_id"]
if not os.path.exists(FLAG):
    open(FLAG, "w").close()
    send({
        "type": "result",
        "effect_id": eid,
        "attempt_id": aid,
        "status": "failed",
        "error": "provider refused",
        "refusal": {
            "class": "rate_limit",
            "provider": "s2b-live",
            "route": "s2b-live",
            "words": "rate_limit: wait 30s",
            "retry_after_seconds": 6
        }
    })
else:
    if msg.get("probe"):
        send({"type": "checkpoint", "effect_id": eid, "attempt_id": aid, "data": {"step": "answer"}})
    res = "resolved" if msg.get("seat") == "intake" else "clean"
    send({
        "type": "result",
        "effect_id": eid,
        "attempt_id": aid,
        "status": "succeeded",
        "result": {"result": res, "notes": "ok"}
    })
sys.stdin.readline()
"#,
        ),
    )
    .unwrap();
    let bundle_dir = live_root.join("bundle");
    crate::committed::committed_repository(ws);
    fs::write(bundle_dir.join("policy.json"), super::parity_policy()).unwrap();
    fs::write(bundle_dir.join("roles/role.md"), "# live rl\n").unwrap();
    let cmd = ["python3", driver.to_str().unwrap()];
    crate::office::hire(&ws.join(".brokkr"), "s2b-live", &cmd, None);
    fs::write(
        bundle_dir.join("bundle.json"),
        json!({
            "name": "s2b-live-bundle",
            "policy": "policy.json",
            "seats": {
                "intake": {"results": ["resolved"], "agent": "s2b-live", "limits": {"max_attempts": 3}},
                "review": {"results": ["clean"], "agent": "s2b-live"},
            }
        })
        .to_string(),
    )
    .unwrap();
    let xdg = std::path::PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap());
    fs::write(
        xdg.join("brokkr/host.json"),
        json!({
            "schema": "forge.host/v2",
            "providers": {
                "s2b-live": {"ceiling": 4, "routes": {"s2b-live": {"ceiling": 4, "class": "cloud"}}},
                "s2b-rl": {"ceiling": 4, "routes": {"s2b-rl": {"ceiling": 4, "class": "cloud"}}}
            },
            "floors": [{"floor_bytes": 1, "path": "/"}],
            "boxed_builds": {"ceiling": 2},
            "cooldowns": {"default_seconds": 5, "max_seconds": 120}
        })
        .to_string(),
    )
    .unwrap();

    bundle_dir
}

fn assert_b6_item4_live_wait_reloads_crashed_lift(base: &Path, ws: &Path) {
    let bundle_dir = write_live_rl_bundle(base, ws);
    let fs_root = base.join("fs-item4b");
    fs::create_dir_all(&fs_root).unwrap();
    let mut eng = launch::start_in_journal(
        launch_req(ws, &bundle_dir, fs_root.join("runs")),
        new_run("b6-item4b"),
        open_fs_journal(&fs_root),
        Some(fs_root.clone()),
        &mut |_| {},
    )
    .unwrap();
    let run_id = eng.run_id.clone();

    let bg_root = fs_root.clone();
    let bg_run = run_id.clone();
    let bg = std::thread::spawn(move || {
        let peer = open_fs_journal(&bg_root);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let evs = peer.load_verified(&bg_run).unwrap();
            if let Some(fail) = evs.iter().find(|e| e.event_type == EventType::EffectFailed) {
                std::thread::sleep(std::time::Duration::from_millis(250));
                let cur = peer.load_verified(&bg_run).unwrap();
                let tail = cur.last().unwrap();
                let now_str = time::OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap();
                let c = append_ev(
                    &peer,
                    &bg_run,
                    EventType::OperatorCommanded,
                    json!({
                        "command_id": "cmd-live-crash",
                        "command": "lift",
                        "operator": "op",
                        "args": {"waiting_seq": fail.seq, "rounds": {"": 1}}
                    }),
                    Some(&tail.event_id),
                    None,
                    &now_str,
                );
                let _ = append_ev(
                    &peer,
                    &bg_run,
                    EventType::OperatorAccepted,
                    json!({"command_id": "cmd-live-crash", "operator": "op", "reason": "live wake"}),
                    Some(&c.event_id),
                    None,
                    &now_str,
                );
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for EffectFailed"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });

    let end = eng.drive().unwrap();
    bg.join().unwrap();
    assert_eq!(
        end.state.run,
        brokkr_core::fold::Run::Completed,
        "live wait must wake on newly appended crashed lift and complete"
    );
    let j_after = open_fs_journal(&fs_root);
    let evs_after = j_after.load_verified(&run_id).unwrap();
    let eff_id = failed_effect_id(&evs_after);
    let fail_ev = evs_after
        .iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .unwrap();
    let fail_until = time::OffsetDateTime::parse(
        fail_ev.payload["waits"][0]["until"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    let lifts = j_after
        .coordination()
        .effect_lifts(&run_id, &eff_id)
        .unwrap();
    assert_eq!(
        lifts.answered.len(),
        1,
        "crashed lift must be discovered via load_after, materialized, and answered during the live wait"
    );
    assert_eq!(lifts.answered[0].grant.command_id, "cmd-live-crash");
    assert!(
        lifts.answered[0].answered_at < fail_until,
        "live wait must probe the crashed lift BEFORE cooldown expires (answered_at={} vs until={})",
        lifts.answered[0].answered_at,
        fail_until
    );
}
