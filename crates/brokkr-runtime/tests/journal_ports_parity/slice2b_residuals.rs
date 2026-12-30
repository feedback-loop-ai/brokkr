//! Regression tests closing Slice 2B + `#288` security & correctness residuals
//! across `brokkr-runtime` (Items 1, 2, 3, 7, 8, 9, 10, 11, 12, 13, 14).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use brokkr_core::ending::Ending;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::fold::{OperatorCommand, Refusal};
use brokkr_runtime::admission::Host;
use brokkr_runtime::dispatch::{port_pass_held, take_port_dispatch, PortPassRequest};
use brokkr_runtime::launch::{self, QueuedLaunch, RunMap};
use brokkr_runtime::realms::World;
use brokkr_runtime::{
    conclude, conclude_in_journal, operator_command_in_journal, operator_stop_in_journal, Cause,
    CitedStore, ConcludeRefusal, EngineError, FencedCommandOutcome, Named,
};
use brokkr_store::ports::{
    ClaimOutcome, ClaimRequest, DynJournal, EventLog, FsEventLog, Judgement, NewEvent,
    SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store::{EntryState, NewEntry, QueueRefusal, Store, StoreError};
use serde_json::{json, Value};

use crate::in_own_home::own_home;

use super::slice2b_edges::{
    append_ev, free_ok_bytes, mk_adm_payload, open_host_dir, run_pass_with_ok_host, setup_adm_ws,
    start_ev, write_ok_host_file, LaggingProjection, LockBehavior, RemoteLockCoord,
};
use super::{launch_req, new_run, open_fs_journal, parity_policy, park_in_fs, write_parity_bundle};

struct CountingLog {
    inner: FsEventLog,
    list_calls: Arc<AtomicUsize>,
}

macro_rules! fwd_log {
    ($(fn $name:ident(&self $(, $arg:ident : $ty:ty)*) -> $ret:ty;)*) => {
        $(fn $name(&self $(, $arg: $ty)*) -> $ret { self.inner.$name($($arg),*) })*
    };
}

impl EventLog for CountingLog {
    fn list_active_run_ids(&self) -> Result<Vec<String>, StoreError> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        // A conservative backend can offer a bare run. The census must
        // still check the stream before folding it.
        self.inner.list_run_ids()
    }
    fwd_log! {
        fn list_run_ids(&self) -> Result<Vec<String>, StoreError>;
        fn create_run(&self, run_id: &str, manifest: &Value) -> Result<(), StoreError>;
        fn create_run_with_events(&self, run_id: &str, manifest: &Value, envelopes: &[EventEnvelope]) -> Result<(), StoreError>;
        fn append_envelopes(&self, run_id: &str, expected_head: (u64, &str), envelopes: &[EventEnvelope]) -> Result<(), StoreError>;
        fn import_run_stream(&self, run_id: &str, manifest: &Value, envelopes: &[EventEnvelope]) -> Result<(), StoreError>;
        fn head(&self, run_id: &str) -> Result<(u64, String), StoreError>;
        fn read_stream(&self, run_id: &str, from_seq: u64) -> Result<Vec<EventEnvelope>, StoreError>;
        fn manifest(&self, run_id: &str) -> Result<Value, StoreError>;
    }
}

fn enqueue_at(
    journal: &DynJournal,
    payload: &str,
    priority: i64,
    ts: &str,
) -> brokkr_store::EntryId {
    journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload,
                priority,
                waits: &[],
            },
            ts,
        )
        .unwrap()
}

fn claim_admit(
    journal: &DynJournal,
    worker: &str,
    generation: brokkr_store::Generation,
    now: &str,
) -> brokkr_store::Generation {
    let ask = ClaimRequest {
        worker,
        generation,
        now,
    };
    let ClaimOutcome::Claimed(claim) = journal
        .coordination()
        .claim_next(&ask, &mut |_| Judgement::Admit)
        .unwrap()
    else {
        panic!("expected claim");
    };
    claim.generation
}

fn host_of<'a>(file: &'a Path, temp: &'a Path) -> Host<'a> {
    Host {
        file,
        temp,
        free: &free_ok_bytes,
        machine: None,
    }
}

fn pass_req<'a>(local: Option<PathBuf>, host: Option<&'a Host<'a>>) -> PortPassRequest<'a> {
    PortPassRequest::new(local, std::env::var_os("PATH").unwrap_or_default(), host)
}

fn open_with_coord(
    fs_root: &Path,
    configure: impl FnOnce(RemoteLockCoord) -> RemoteLockCoord,
) -> DynJournal {
    let coord = configure(RemoteLockCoord::local(
        SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap(),
    ));
    DynJournal::new(
        Box::new(FsEventLog::open(fs_root.join("runs")).unwrap()),
        Box::new(SqliteProjectionStore::open(fs_root.join("index.db")).unwrap()),
        Box::new(coord),
    )
    .unwrap()
}

fn run_pass(
    journal: &DynJournal,
    disp: &brokkr_runtime::dispatch::PortDispatcher,
    local: Option<PathBuf>,
    fs_root: &Path,
    host: Option<&Host<'_>>,
) -> brokkr_runtime::dispatch::PortPassReport {
    let req = pass_req(local, host);
    let mut noop = |_: &str| {};
    port_pass_held(
        journal,
        disp,
        &req,
        || Ok(open_fs_journal(fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap()
}

fn open_lagging_at(
    fs_root: &Path,
    fail_on_seq: &Arc<AtomicUsize>,
    tripped: &Arc<AtomicBool>,
) -> DynJournal {
    DynJournal::new(
        Box::new(FsEventLog::open(fs_root.join("runs")).unwrap()),
        Box::new(LaggingProjection {
            inner: SqliteProjectionStore::open(fs_root.join("index.db")).unwrap(),
            fail_on_seq: Arc::clone(fail_on_seq),
            tripped: Arc::clone(tripped),
        }),
        Box::new(SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap()),
    )
    .unwrap()
}

fn run_contended_lock_pass(
    dir: &Path,
    ws: &Path,
    fs_root: &Path,
    disp: &brokkr_runtime::dispatch::PortDispatcher,
) -> (brokkr_runtime::dispatch::PortPassReport, PathBuf) {
    let locked_j = open_with_coord(fs_root, |c| c.with_run_lock(LockBehavior::Contended));
    let ok_host = write_ok_host_file(dir);
    let host_r = host_of(&ok_host, ws);
    let rep = run_pass(&locked_j, disp, None, fs_root, Some(&host_r));
    (rep, ok_host)
}

fn seed_held_wait_for_lift(
    journal: &DynJournal,
    run_id: &str,
    m: &Value,
    feature: &str,
    eff: &str,
    att: &str,
    site: Option<&str>,
) {
    let s1 = start_ev(journal, run_id, m, feature, "2026-12-06T00:00:01Z");
    let ph = append_ev(
        journal,
        run_id,
        EventType::PhaseEntered,
        json!({"phase": "intake"}),
        Some(&s1.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let er = append_ev(
        journal,
        run_id,
        EventType::EffectRequested,
        json!({"effect_id": eff, "phase": "intake", "seat": "intake"}),
        Some(&ph.event_id),
        None,
        "2026-12-06T00:00:03Z",
    );
    let es = append_ev(
        journal,
        run_id,
        EventType::EffectStarted,
        json!({"effect_id": eff, "attempt_id": att}),
        Some(&er.event_id),
        Some(att),
        "2026-12-06T00:00:04Z",
    );
    let mut wait = json!({
        "provider": "s2b-adm", "route": "s2b-adm", "words": "429",
        "retry_after_seconds": 600, "seconds": 600, "until": "2099-01-01T00:00:00Z",
        "rounds": 1, "held": true, "max_seconds": 60
    });
    if let Some(s) = site {
        wait["site"] = json!(s);
    }
    let ef = append_ev(
        journal,
        run_id,
        EventType::EffectFailed,
        json!({"effect_id": eff, "attempt_id": att, "error": "429", "waits": [wait]}),
        Some(&es.event_id),
        Some(att),
        "2026-12-06T00:00:05Z",
    );
    journal.apply_cooldowns(run_id, &[ef]).unwrap();
}

fn build_unpinned_bundle(dir: &Path) -> PathBuf {
    let b = dir.join("unpinned-bundle");
    fs::create_dir_all(b.join("roles")).unwrap();
    fs::write(b.join("policy.json"), parity_policy()).unwrap();
    fs::write(b.join("roles/role.md"), "# unpinned\n").unwrap();
    fs::write(
        b.join("bundle.json"),
        json!({
            "name": "unpinned-bundle",
            "policy": "policy.json",
            "seats": {
                "intake": {"results": ["resolved"], "role": "roles/role.md", "driver": {"command": ["{brokkr}", "driver", "claude"]}},
                "review": {"results": ["clean"], "role": "roles/role.md", "driver": {"command": ["{brokkr}", "driver", "claude"]}}
            }
        })
        .to_string(),
    )
    .unwrap();
    b
}

fn minimal_manifest() -> Value {
    json!({"schema": "run-manifest/v14"})
}

#[test]
fn item1_unmeasured_model_capacity_refused_in_port_pass() {
    let (dir, ws, _) = setup_adm_ws();
    let unpinned = build_unpinned_bundle(dir.path());
    let (fs_root, journal, disp) = open_host_dir(dir.path());
    let host_file = write_ok_host_file(dir.path());

    let payload = mk_adm_payload(&ws, &unpinned, &fs_root);
    let e = enqueue_at(&journal, &payload, 10, "2026-12-06T00:00:01Z");

    let zero_free = |_: &Path| Ok(0u64);
    let host = Host {
        file: &host_file,
        temp: &ws,
        free: &zero_free,
        machine: None,
    };
    let report = run_pass(
        &journal,
        &disp,
        Some(fs_root.clone()),
        &fs_root,
        Some(&host),
    );
    assert!(report.started.is_empty());
    assert!(report.reclaimed.is_empty());
    assert_eq!(report.deferred, 1);
    assert_eq!(
        journal.coordination().queue_entry(e).unwrap().state,
        EntryState::Queued
    );
}

#[test]
fn item2_port_live_runs_fail_closed_and_single_census_per_pass() {
    let (dir, ws, bundle) = setup_adm_ws();
    let (fs_root, journal, disp) = open_host_dir(dir.path());
    let host_file = write_ok_host_file(dir.path());

    journal
        .event_log()
        .create_run("run-empty-census", &minimal_manifest())
        .unwrap();
    let done = start_ev(
        &journal,
        "run-done-census",
        &minimal_manifest(),
        "done",
        "2026-12-06T00:00:00Z",
    );
    append_ev(
        &journal,
        "run-done-census",
        EventType::RunCompleted,
        json!({"summary": "done"}),
        Some(&done.event_id),
        None,
        "2026-12-06T00:00:01Z",
    );
    let payload = mk_adm_payload(&ws, &bundle, &fs_root);
    let e1 = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload,
                priority: 20,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();
    let e2 = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:02Z",
        )
        .unwrap();

    let list_calls = Arc::new(AtomicUsize::new(0));
    let counted: DynJournal = DynJournal::new(
        Box::new(CountingLog {
            inner: FsEventLog::open(fs_root.join("runs")).unwrap(),
            list_calls: Arc::clone(&list_calls),
        }),
        Box::new(SqliteProjectionStore::open(fs_root.join("index.db")).unwrap()),
        Box::new(SqliteCoordinationStore::open(fs_root.join("queue.db")).unwrap()),
    )
    .unwrap();
    let host = host_of(&host_file, &ws);
    let req = pass_req(Some(fs_root.clone()), Some(&host));
    let rep = run_pass(
        &counted,
        &disp,
        Some(fs_root.clone()),
        &fs_root,
        Some(&host),
    );
    assert_eq!(rep.started.len(), 1);
    assert_eq!(rep.deferred, 1);
    assert_eq!(list_calls.load(Ordering::SeqCst), 1);
    assert!(matches!(
        journal.coordination().queue_entry(e1).unwrap().state,
        EntryState::Claimed { .. }
    ));
    assert_eq!(
        journal.coordination().queue_entry(e2).unwrap().state,
        EntryState::Queued
    );

    assert_corrupt_and_bad_fold_fail_closed(
        &journal,
        &disp,
        &req,
        &fs_root,
        &rep.started[0].run_id,
        e2,
    );
}

fn assert_corrupt_and_bad_fold_fail_closed(
    journal: &DynJournal,
    disp: &brokkr_runtime::dispatch::PortDispatcher,
    req: &PortPassRequest<'_>,
    fs_root: &Path,
    _live_run: &str,
    e2: brokkr_store::EntryId,
) {
    let mut noop = |_: &str| {};
    // Add a second queued candidate so a census failure on the first candidate
    // also exercises the short-circuit `census_err.is_some()` branch on the next.
    let e2_payload = journal.coordination().queue_entry(e2).unwrap().payload;
    let e3 = enqueue_at(journal, &e2_payload, 5, "2026-12-06T00:00:02Z");
    // Create an unlinked live run so `reconcile_port` does not touch it and
    // `port_live_runs` is what must propagate the `load_verified` error.
    let unlinked = "run-corrupt-census";
    let m = minimal_manifest();
    let _ = start_ev(journal, unlinked, &m, "corrupt", "2026-12-06T00:00:02Z");
    let events_file = fs_root.join("runs").join(unlinked).join("events.ndjson");
    let orig = fs::read_to_string(&events_file).unwrap();
    fs::write(&events_file, orig.replace("run/started", "run/tampered")).unwrap();
    let err = port_pass_held(
        journal,
        disp,
        req,
        || Ok(open_fs_journal(fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        launch::LaunchError::Engine(EngineError::Store(_))
    ));
    for id in [e2, e3] {
        assert_eq!(
            journal.coordination().queue_entry(id).unwrap().state,
            EntryState::Queued
        );
    }

    fs::write(&events_file, &orig).unwrap();
    let bad_fold = "run-bad-fold";
    let m = minimal_manifest();
    let s1 = start_ev(journal, bad_fold, &m, "bad-fold", "2026-12-06T00:00:03Z");
    let _ = append_ev(
        journal,
        bad_fold,
        EventType::EffectSucceeded,
        json!({"effect_id": "missing", "attempt_id": "a1", "output": {}}),
        Some(&s1.event_id),
        Some("a1"),
        "2026-12-06T00:00:04Z",
    );
    let fold_err = port_pass_held(
        journal,
        disp,
        req,
        || Ok(open_fs_journal(fs_root)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap_err();
    assert!(matches!(
        fold_err,
        launch::LaunchError::Engine(EngineError::Fold(_))
    ));
}

#[test]
fn item3_realm_drift_latches_durably_in_port_pass() {
    let (dir, ws, bundle) = setup_adm_ws();
    let (fs_root, journal, disp) = open_host_dir(dir.path());

    let map_path = dir.path().join("realms.json");
    let map_a = serde_json::to_vec(&json!({
        "schema": "forge.realms/v9",
        "realms": [{"name": "app", "path": ws, "default_branch": "main"}],
        "journal": ".forge/forge.db"
    }))
    .unwrap();
    let map_b = serde_json::to_vec(&json!({
        "schema": "forge.realms/v9",
        "realms": [{"name": "app-renamed", "path": ws, "default_branch": "main"}],
        "journal": ".forge/forge.db"
    }))
    .unwrap();
    fs::write(&map_path, &map_a).unwrap();

    let world = World::load(&map_path).unwrap();
    let mut run = new_run("latch-feat");
    run.map = RunMap::Named(world);
    let payload = QueuedLaunch::of(&launch_req(&ws, &bundle, fs_root.join("unused.db")), &run)
        .unwrap()
        .encode()
        .unwrap();
    let e = enqueue_at(&journal, &payload, 10, "2026-12-06T00:00:01Z");

    fs::write(&map_path, &map_b).unwrap();
    let rep1 = run_pass_with_ok_host(dir.path(), &ws, &fs_root, &journal, &disp);
    assert!(rep1.started.is_empty());
    assert_eq!(rep1.deferred, 0);
    let after1 = journal.coordination().queue_entry(e).unwrap();
    assert_eq!(after1.state, EntryState::Queued);
    assert!(after1.latch.is_some());

    fs::write(&map_path, &map_a).unwrap();
    let rep2 = run_pass_with_ok_host(dir.path(), &ws, &fs_root, &journal, &disp);
    assert!(rep2.started.is_empty());
    assert_eq!(rep2.deferred, 0);
    let after2 = journal.coordination().queue_entry(e).unwrap();
    assert_eq!(after2.state, EntryState::Queued);
    assert!(after2.latch.is_some());
}

#[test]
fn item7_stop_and_conclude_reject_whitespace_reason_in_ports() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    fs::create_dir_all(&ws).unwrap();
    let fs_root = dir.path().join("fs-stop");
    fs::create_dir_all(&fs_root).unwrap();
    let (_bundle, run_id) = park_in_fs(&ws, &fs_root, dir.path(), "stop-ws");

    let journal = open_fs_journal(&fs_root);
    let before = journal.load_verified(&run_id).unwrap().len();
    let ws_named = Named {
        cause: Cause {
            ending: Ending::Withdrawn,
            by_run: None,
            by_realm: None,
            by_ref: None,
        },
        reason: "  \t\n ",
        operator: "op",
    };

    let stop_out =
        operator_stop_in_journal(&journal, &CitedStore::Journal(&journal), &run_id, &ws_named)
            .unwrap();
    assert!(matches!(
        stop_out,
        FencedCommandOutcome::Rejected { ref reason, .. } if reason == "empty_reason"
    ));
    assert_eq!(journal.load_verified(&run_id).unwrap().len(), before);

    let conc_err = conclude_in_journal(
        &journal,
        &CitedStore::Journal(&journal),
        Some(&fs_root),
        &run_id,
        &ws_named,
    )
    .unwrap_err();
    assert!(matches!(
        conc_err,
        EngineError::ConcludeRefused {
            why: ConcludeRefusal::StopRefused {
                refusal: Refusal::EmptyReason
            },
            ..
        }
    ));
    assert_eq!(journal.load_verified(&run_id).unwrap().len(), before);
}

#[test]
fn item8_fs_cross_run_pending_cooldown_sync_and_active_held_rows() {
    let (dir, ws, bundle) = setup_adm_ws();
    let (fs_root, journal, disp) = open_host_dir(dir.path());

    let run_b = "run-b-crash";
    let m = minimal_manifest();
    let s1 = start_ev(&journal, run_b, &m, "b-crash", "2026-12-06T00:00:01Z");
    let ph = append_ev(
        &journal,
        run_b,
        EventType::PhaseEntered,
        json!({"phase": "intake"}),
        Some(&s1.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let er = append_ev(
        &journal,
        run_b,
        EventType::EffectRequested,
        json!({"effect_id": "eff-b", "phase": "intake", "seat": "intake"}),
        Some(&ph.event_id),
        None,
        "2026-12-06T00:00:03Z",
    );
    let es = append_ev(
        &journal,
        run_b,
        EventType::EffectStarted,
        json!({"effect_id": "eff-b", "attempt_id": "att-b"}),
        Some(&er.event_id),
        Some("att-b"),
        "2026-12-06T00:00:04Z",
    );

    let future = "2099-01-01T00:00:00Z";
    let past = "2020-01-01T00:00:00Z";
    let wait_env = journal
        .append_event(
            run_b,
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "eff-b",
                    "attempt_id": "att-b",
                    "error": "429",
                    "waits": [{"provider": "s2b-adm", "route": "s2b-adm", "words": "429", "seconds": 600, "until": future, "rounds": 1}]
                }),
                causation_id: Some(&es.event_id),
                attempt_id: Some("att-b"),
                ts: "2026-12-06T00:00:05Z",
            },
        )
        .unwrap();
    assert_eq!(wait_env.seq, 5);
    assert_eq!(
        journal.coordination().pending_cooldown_runs().unwrap(),
        vec![(run_b.to_string(), wait_env.seq)]
    );
    assert!(journal
        .coordination()
        .active_cooldowns("2026-12-06T00:00:00Z")
        .unwrap()
        .is_empty());

    let payload = mk_adm_payload(&ws, &bundle, &fs_root);
    let e_a = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:06Z",
        )
        .unwrap();
    let fresh = open_fs_journal(&fs_root);
    let rep = run_pass_with_ok_host(dir.path(), &ws, &fs_root, &fresh, &disp);
    assert!(rep.started.is_empty());
    assert_eq!(rep.deferred, 1);
    assert_eq!(
        fresh.coordination().queue_entry(e_a).unwrap().state,
        EntryState::Queued
    );
    assert!(fresh
        .coordination()
        .pending_cooldown_runs()
        .unwrap()
        .is_empty());

    assert_active_held_counting(&fresh, &m, future, past);
}

fn assert_active_held_counting(fresh: &DynJournal, m: &Value, future: &str, past: &str) {
    let s_mix = start_ev(fresh, "run-mixed", m, "mix", "2026-12-06T00:00:07Z");
    let mixed_env = append_ev(
        fresh,
        "run-mixed",
        EventType::EffectFailed,
        json!({
            "effect_id": "eff-m",
            "attempt_id": "att-m",
            "error": "429",
            "waits": [
                {"site": "s1", "provider": "p-ord", "route": "r-ord", "words": "429", "seconds": 60,
                "retry_after_seconds": 60, "until": future, "rounds": 1},
                {"site": "s2", "provider": "p-exp", "route": "r-exp", "words": "429", "retry_after_seconds": 600, "seconds": 600, "until": past, "rounds": 1, "held": true, "max_seconds": 60}
            ]
        }),
        Some(&s_mix.event_id),
        Some("att-m"),
        "2026-12-06T00:00:08Z",
    );
    let c_mixed = fresh
        .apply_cooldowns_counted("run-mixed", &[mixed_env])
        .unwrap();
    assert_eq!(c_mixed.inserted, 1);
    assert_eq!(c_mixed.active_held, 0);

    let s_h = start_ev(fresh, "run-held", m, "held", "2026-12-06T00:00:09Z");
    let live_held_env = append_ev(
        fresh,
        "run-held",
        EventType::EffectFailed,
        json!({
            "effect_id": "eff-h",
            "attempt_id": "att-h",
            "error": "429",
            "waits": [
                {"provider": "p-held", "route": "r-held", "words": "429", "retry_after_seconds": 600, "seconds": 600, "until": future, "rounds": 1, "held": true, "max_seconds": 60}
            ]
        }),
        Some(&s_h.event_id),
        Some("att-h"),
        "2026-12-06T00:00:10Z",
    );
    let c_held = fresh
        .apply_cooldowns_counted("run-held", std::slice::from_ref(&live_held_env))
        .unwrap();
    assert_eq!(c_held.inserted, 1);
    assert_eq!(c_held.active_held, 1);
    let c_held_replay = fresh
        .apply_cooldowns_counted("run-held", &[live_held_env])
        .unwrap();
    assert_eq!(c_held_replay.inserted, 0);
    assert_eq!(c_held_replay.active_held, 1);
}

#[test]
fn item9_port_retry_lift_grants_preflight_and_unstorable_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let (fs_root, journal, _disp) = open_host_dir(dir.path());
    let run_id = "run-lift-held";
    let m = minimal_manifest();
    seed_held_wait_for_lift(&journal, run_id, &m, "lift-held", "eff-l", "att-l", None);

    assert_no_lift_coord_refuses(&fs_root, &journal, run_id);
    assert_port_lift_acceptance(&fs_root, &journal, run_id, &m);
    assert_bad_waits_preflight_invariant(&fs_root, &journal, &m);
}

fn assert_no_lift_coord_refuses(fs_root: &Path, journal: &DynJournal, run_id: &str) {
    let no_lift_j = open_with_coord(fs_root, |c| c.with_disable_lifts());
    let err_retry = operator_command_in_journal(
        &no_lift_j,
        Some(fs_root),
        run_id,
        OperatorCommand::Retry,
        "op",
        "retry",
    )
    .unwrap_err();
    assert!(matches!(
        err_retry,
        EngineError::Store(StoreError::Queue(QueueRefusal::LiftUnstorable))
    ));
    let err_lift = operator_command_in_journal(
        &no_lift_j,
        Some(fs_root),
        run_id,
        OperatorCommand::Lift,
        "op",
        "lift",
    )
    .unwrap_err();
    assert!(matches!(
        err_lift,
        EngineError::Store(StoreError::Queue(QueueRefusal::LiftUnstorable))
    ));
    assert_eq!(journal.load_verified(run_id).unwrap().len(), 5);
}

fn assert_port_lift_acceptance(fs_root: &Path, journal: &DynJournal, run_id: &str, m: &Value) {
    let out1 = operator_command_in_journal(
        journal,
        Some(fs_root),
        run_id,
        OperatorCommand::Retry,
        "op",
        "retry",
    )
    .unwrap();
    assert!(matches!(out1, FencedCommandOutcome::Accepted { .. }));
    let lifts = journal
        .coordination()
        .effect_lifts(run_id, "eff-l")
        .unwrap();
    assert_eq!(lifts.unconsumed.len(), 1);
    assert_eq!(lifts.unconsumed[0].provider, "s2b-adm");
    assert_eq!(lifts.unconsumed[0].route, "s2b-adm");
    let evs = journal.load_verified(run_id).unwrap();
    assert_eq!(evs[5].event_type, EventType::OperatorCommanded);
    assert_eq!(evs[5].payload["command"], "lift");
    assert_eq!(evs[6].event_type, EventType::OperatorAccepted);

    let repeat_lift = operator_command_in_journal(
        journal,
        Some(fs_root),
        run_id,
        OperatorCommand::Lift,
        "op",
        "lift2",
    )
    .unwrap();
    assert!(matches!(repeat_lift, FencedCommandOutcome::Accepted { .. }));
    assert_eq!(
        journal
            .coordination()
            .effect_lifts(run_id, "eff-l")
            .unwrap()
            .unconsumed
            .len(),
        1
    );

    let nw_run = "run-not-waiting";
    let _ = start_ev(journal, nw_run, m, "nw", "2026-12-06T00:00:01Z");
    let not_waiting = operator_command_in_journal(
        journal,
        Some(fs_root),
        nw_run,
        OperatorCommand::Lift,
        "op",
        "lift",
    )
    .unwrap();
    assert!(matches!(
        not_waiting,
        FencedCommandOutcome::Rejected { ref reason, .. } if reason == "run_not_waiting"
    ));
}

fn assert_bad_waits_preflight_invariant(fs_root: &Path, journal: &DynJournal, m: &Value) {
    let bad_run = "run-bad-waits";
    let bs1 = start_ev(journal, bad_run, m, "bad-w", "2026-12-06T00:00:01Z");
    let bph = append_ev(
        journal,
        bad_run,
        EventType::PhaseEntered,
        json!({"phase": "intake"}),
        Some(&bs1.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let ber = append_ev(
        journal,
        bad_run,
        EventType::EffectRequested,
        json!({"effect_id": "eff-b", "phase": "intake", "seat": "intake"}),
        Some(&bph.event_id),
        None,
        "2026-12-06T00:00:03Z",
    );
    let bes = append_ev(
        journal,
        bad_run,
        EventType::EffectStarted,
        json!({"effect_id": "eff-b", "attempt_id": "att-b"}),
        Some(&ber.event_id),
        Some("att-b"),
        "2026-12-06T00:00:04Z",
    );
    let _ = append_ev(
        journal,
        bad_run,
        EventType::EffectFailed,
        json!({"effect_id": "eff-b", "attempt_id": "att-b", "error": "429", "waits": [{"provider": "s2b-adm"}]}),
        Some(&bes.event_id),
        Some("att-b"),
        "2026-12-06T00:00:05Z",
    );
    let inv_err = operator_command_in_journal(
        journal,
        Some(fs_root),
        bad_run,
        OperatorCommand::Lift,
        "op",
        "lift",
    )
    .unwrap_err();
    assert!(matches!(inv_err, EngineError::Invariant("lift", _)));
    assert_eq!(journal.load_verified(bad_run).unwrap().len(), 5);
}

#[test]
fn item10_claimed_entry_with_running_run_and_no_lock_is_recovered_on_port_pass() {
    let (dir, ws, bundle) = setup_adm_ws();
    let (fs_root, journal, disp) = open_host_dir(dir.path());

    let e = enqueue_at(
        &journal,
        &mk_adm_payload(&ws, &bundle, &fs_root),
        10,
        "2026-12-06T00:00:01Z",
    );
    let claim = claim_admit(&journal, "w-crash", disp.generation, "2026-12-06T00:00:02Z");
    let run_id = "run-unspawned";
    let m = json!({"schema": "run-manifest/v14", "queue_entry": {"entry": e.0, "claim": claim.0}});
    let s1 = start_ev(&journal, run_id, &m, "unspawned", "2026-12-06T00:00:03Z");
    journal
        .coordination()
        .queue_link_port(e, "w-crash", disp.generation, run_id, "linked before spawn")
        .unwrap();

    let rep1 = run_pass_with_ok_host(dir.path(), &ws, &fs_root, &journal, &disp);
    assert_eq!(rep1.adopted.len(), 1);
    assert_eq!(rep1.adopted[0].entry, e);
    assert_eq!(rep1.adopted[0].run_id, run_id);

    let (rep2, ok_host) = run_contended_lock_pass(dir.path(), &ws, &fs_root, &disp);
    assert!(rep2.adopted.is_empty());
    let host_r = host_of(&ok_host, &ws);
    let req_r = PortPassRequest::new(
        None,
        std::env::var_os("PATH").unwrap_or_default(),
        Some(&host_r),
    );
    assert_item10_lock_error_propagates(&fs_root, &disp, &req_r);

    let _ = append_ev(
        &journal,
        run_id,
        EventType::RunCompleted,
        json!({"ending": "clean"}),
        Some(&s1.event_id),
        None,
        "2026-12-06T00:00:04Z",
    );
    let rep3 = run_pass_with_ok_host(dir.path(), &ws, &fs_root, &journal, &disp);
    assert!(rep3.adopted.is_empty());
}

#[test]
fn item11_projection_lag_on_seq1_adopts_without_duplicate_launch() {
    let (dir, ws, bundle) = setup_adm_ws();
    let (fs_root, journal, disp) = open_host_dir(dir.path());
    let host_file = write_ok_host_file(dir.path());

    let payload = mk_adm_payload(&ws, &bundle, &fs_root);
    let e = enqueue_at(&journal, &payload, 10, "2026-12-06T00:00:01Z");

    let fail_on_seq = Arc::new(AtomicUsize::new(1));
    let tripped = Arc::new(AtomicBool::new(false));
    let host = host_of(&host_file, &ws);
    let req = pass_req(Some(fs_root.clone()), Some(&host));
    let mut noop = |_: &str| {};
    let rep = port_pass_held(
        &journal,
        &disp,
        &req,
        || Ok(open_lagging_at(&fs_root, &fail_on_seq, &tripped)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert!(tripped.load(Ordering::SeqCst));
    assert!(rep.started.is_empty());
    assert!(rep.reclaimed.is_empty());
    assert_eq!(rep.adopted.len(), 1);
    let run_a = rep.adopted[0].run_id.clone();
    assert!(matches!(
        journal.coordination().queue_entry(e).unwrap().state,
        EntryState::Claimed { ref run, .. } if run == &run_a
    ));

    let (rep2, _) = run_contended_lock_pass(dir.path(), &ws, &fs_root, &disp);
    assert!(rep2.started.is_empty());
    assert!(rep2.adopted.is_empty());
    assert_eq!(
        journal.event_log().list_run_ids().unwrap(),
        vec![run_a.clone()]
    );

    assert_item11_adopt_without_host(&fs_root, &journal, &disp, &payload);
}

#[test]
fn item12_foreign_run_with_mismatched_or_missing_claim_not_adopted() {
    let (dir, ws, bundle) = setup_adm_ws();
    let (fs_root, journal, disp) = open_host_dir(dir.path());

    let payload = mk_adm_payload(&ws, &bundle, &fs_root);
    let e = enqueue_at(&journal, &payload, 10, "2026-12-06T00:00:01Z");
    let claim = claim_admit(&journal, "w-dead", disp.generation, "2026-12-06T00:00:02Z");
    drop(disp);
    let disp2 = take_port_dispatch(&journal, Some(&fs_root))
        .unwrap()
        .unwrap();

    let m1 =
        json!({"schema": "run-manifest/v14", "queue_entry": {"entry": e.0, "claim": claim.0 + 99}});
    let s1 = start_ev(
        &journal,
        "run-foreign-gen",
        &m1,
        "fg",
        "2026-12-06T00:00:03Z",
    );
    let _ = append_ev(
        &journal,
        "run-foreign-gen",
        EventType::RunCompleted,
        json!({"ending": "clean"}),
        Some(&s1.event_id),
        None,
        "2026-12-06T00:00:04Z",
    );

    let m2 = json!({"schema": "run-manifest/v14", "queue_entry": {"entry": e.0}});
    let s2 = start_ev(
        &journal,
        "run-foreign-noclaim",
        &m2,
        "fn",
        "2026-12-06T00:00:05Z",
    );
    let _ = append_ev(
        &journal,
        "run-foreign-noclaim",
        EventType::RunCompleted,
        json!({"ending": "clean"}),
        Some(&s2.event_id),
        None,
        "2026-12-06T00:00:06Z",
    );

    let rep = run_pass_with_ok_host(dir.path(), &ws, &fs_root, &journal, &disp2);
    assert!(rep.adopted.is_empty());
    assert_eq!(rep.reconciled_reclaimed, vec![e]);
    assert_eq!(rep.started.len(), 1);
    assert_ne!(rep.started[0].run_id, "run-foreign-gen");
    assert_ne!(rep.started[0].run_id, "run-foreign-noclaim");

    assert_item12_missing_claim_gen_reclaimed(dir.path(), &ws, &fs_root, &journal, disp2, &payload);
}

#[test]
fn item13_symlinked_db_conclude_refuses_driven() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    fs::create_dir_all(&ws).unwrap();
    let bundle = write_parity_bundle(&ws, &dir.path().join("b-sym"), "s2b-sym", None);
    let real_db = dir.path().join("real.db");
    let link_db = dir.path().join("link.db");

    let req = launch_req(&ws, &bundle, real_db.clone());
    let mut noop = |_: &str| {};
    let engine = launch::start(req, new_run("sym-feat"), &mut noop).unwrap();
    let run_id = engine.run_id.clone();

    std::os::unix::fs::symlink(&real_db, &link_db).unwrap();
    let mut store_via_link = Store::open(&link_db).unwrap();
    let cited = Store::open(&link_db).unwrap();
    let named = Named {
        cause: Cause {
            ending: Ending::Withdrawn,
            by_run: None,
            by_realm: None,
            by_ref: None,
        },
        reason: "cancelled",
        operator: "op",
    };
    let err = conclude(&mut store_via_link, &cited, &run_id, &named).unwrap_err();
    assert!(matches!(
        err,
        EngineError::ConcludeRefused {
            run_id: ref r,
            why: ConcludeRefusal::Driven { .. },
        } if r == &run_id
    ));

    drop(engine);
    let mut store_after = Store::open(&link_db).unwrap();
    let cited_after = Store::open(&link_db).unwrap();
    conclude(&mut store_after, &cited_after, &run_id, &named).unwrap();
}

#[test]
fn item14_delta_only_cooldown_sync_skips_non_wait_suffix() {
    own_home!();
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    fs::create_dir_all(&ws).unwrap();
    let bundle = write_parity_bundle(&ws, &dir.path().join("b-delta"), "s2b-delta", None);
    let fs_root = dir.path().join("fs-delta");
    fs::create_dir_all(&fs_root).unwrap();

    // Start a run, then append an earlier wait-bearing event (seq 2..4) and a wait-free
    // recovery + phase completion so the run history contains an earlier wait!
    let seed_journal = open_fs_journal(&fs_root);
    let req = launch_req(&ws, &bundle, fs_root.clone());
    let mut noop = |_: &str| {};
    let engine = launch::start_in_journal(
        req.clone(),
        new_run("delta-feat"),
        seed_journal,
        Some(fs_root.clone()),
        &mut noop,
    )
    .unwrap();
    let run_id = engine.run_id.clone();
    drop(engine);

    let j = open_fs_journal(&fs_root);
    let e1 = j.load_verified(&run_id).unwrap().pop().unwrap();
    let e2 = append_ev(
        &j,
        &run_id,
        EventType::PhaseEntered,
        json!({"phase": "intake"}),
        Some(&e1.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let e2b = append_ev(
        &j,
        &run_id,
        EventType::EffectRequested,
        json!({"effect_id": "eff-1", "phase": "intake", "seat": "intake"}),
        Some(&e2.event_id),
        None,
        "2026-12-06T00:00:02Z",
    );
    let e3 = append_ev(
        &j,
        &run_id,
        EventType::EffectStarted,
        json!({"effect_id": "eff-1", "attempt_id": "att-1"}),
        Some(&e2b.event_id),
        Some("att-1"),
        "2026-12-06T00:00:03Z",
    );
    let _e4 = append_ev(
        &j,
        &run_id,
        EventType::EffectFailed,
        json!({
            "effect_id": "eff-1",
            "attempt_id": "att-1",
            "error": "429",
            "waits": [{
                "provider": "openai",
                "route": "responses",
                "until": "2026-12-05T00:00:00Z",
                "words": "expired earlier wait",
                "seconds": 60,
                "retry_after_seconds": 60,
                "rounds": 1
            }]
        }),
        Some(&e3.event_id),
        Some("att-1"),
        "2026-12-06T00:00:04Z",
    );
    drop(j);

    // Resume with an instrumented coordination store counting `apply_cooldowns` calls.
    // The initial full catch-up sees the earlier wait (1 sync call), then driving forward
    // appends ONLY wait-free events (retry/effect/completed) -> MUST NOT re-sync cooldowns!
    let apply_calls = Arc::new(AtomicUsize::new(0));
    let journal = open_with_coord(&fs_root, |c| c.with_apply_calls(Arc::clone(&apply_calls)));
    let mut resumed =
        launch::resume_in_journal(req, &run_id, journal, Some(fs_root.clone())).unwrap();
    // Initial replay catches up past the earlier wait once (<= 1), then drive appends a
    // wait-free suffix: if `caught_up` scanned `&self.events[..]` instead of
    // `&self.events[delta_start..]`, every subsequent turn would re-trigger `apply_cooldowns`!
    resumed.drive().unwrap();
    assert_eq!(
        apply_calls.load(Ordering::SeqCst),
        1,
        "only the initial catch-up containing the earlier wait may call apply_cooldowns; wait-free suffix turns must not re-sync it"
    );
}

#[test]
fn item9_port_lift_handles_probe_round_and_answered_grant() {
    let dir = tempfile::tempdir().unwrap();
    let (fs_root, journal, _disp) = open_host_dir(dir.path());
    let run_id = "run-lift-r2";
    let m = minimal_manifest();
    seed_held_wait_for_lift(
        &journal,
        run_id,
        &m,
        "lift-r2",
        "eff-r2",
        "att-r2",
        Some("intake"),
    );

    assert_probe_round2_and_answered_lift(&fs_root, &journal, run_id);
}

fn assert_probe_round2_and_answered_lift(fs_root: &Path, journal: &DynJournal, run_id: &str) {
    let now = time::OffsetDateTime::now_utc();
    let until_r2 = now + time::Duration::hours(2);
    let _ = journal
        .coordination()
        .append_round(
            brokkr_store::CooldownRound {
                run_id,
                event_seq: 5,
                site: "intake",
                provider: "s2b-adm",
                route: "s2b-adm",
                until_at: until_r2,
                reason: "429 round 2",
                retry_after_seconds: Some(7200),
                rounds: 2,
                seconds: 7200,
                ends: None,
            },
            Some(brokkr_core::Held { max_seconds: 60 }),
        )
        .unwrap();

    let out = operator_command_in_journal(
        journal,
        Some(fs_root),
        run_id,
        OperatorCommand::Lift,
        "op",
        "lift r2",
    )
    .unwrap();
    assert!(matches!(out, FencedCommandOutcome::Accepted { .. }));
    let lifts = journal
        .coordination()
        .effect_lifts(run_id, "eff-r2")
        .unwrap();
    assert_eq!(lifts.unconsumed.len(), 1);
    assert_eq!(lifts.unconsumed[0].rounds, 2);

    let grant = lifts.unconsumed[0].clone();
    let probe = brokkr_store::ProbeHold {
        run_id,
        effect_id: "eff-r2",
        site: "intake",
        rounds: 2,
        provider: "s2b-adm",
        route: "s2b-adm",
        attempt_id: &grant.probe,
        deadline: until_r2,
    };
    let held_probe = journal
        .coordination()
        .hold_probe(&probe, Some(&grant), now)
        .unwrap();
    journal
        .coordination()
        .end_probe(Some(held_probe), true, now)
        .unwrap();

    let s_sib = start_ev(
        journal,
        "run-sib-route",
        &minimal_manifest(),
        "sib",
        "2026-12-06T00:00:06Z",
    );
    let future_sib = (now + time::Duration::hours(2))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let ef_sib = append_ev(
        journal,
        "run-sib-route",
        EventType::EffectFailed,
        json!({
            "effect_id": "eff-sib",
            "attempt_id": "att-sib",
            "error": "429",
            "waits": [
                {"provider": "s2b-adm", "route": "other-route", "words": "429", "retry_after_seconds": 7200, "seconds": 7200, "until": future_sib, "rounds": 1},
                {"provider": "other-provider", "route": "other-route", "words": "429", "retry_after_seconds": 7200, "seconds": 7200, "until": future_sib, "rounds": 2}
            ]
        }),
        Some(&s_sib.event_id),
        Some("att-sib"),
        "2026-12-06T00:00:07Z",
    );
    journal.apply_cooldowns("run-sib-route", &[ef_sib]).unwrap();

    let out2 = operator_command_in_journal(
        journal,
        Some(fs_root),
        run_id,
        OperatorCommand::Lift,
        "op",
        "lift after answer",
    )
    .unwrap();
    assert!(matches!(out2, FencedCommandOutcome::Accepted { .. }));
}

#[test]
fn item16_sqlite_projection_and_cooldown_trigger_abort_rolls_back_events() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("atomic.db");
    let mut store = Store::open(&db).unwrap();
    let run_id = "r-trig-atomic";
    let m = minimal_manifest();
    store
        .create_run(run_id, "trig", "2026-12-06T00:00:01Z", &m)
        .unwrap();
    let e1 = store
        .append_next(
            run_id,
            EventType::RunStarted,
            json!({"feature": "trig", "manifest": m}),
            None,
            None,
        )
        .unwrap();

    let raw = rusqlite::Connection::open(&db).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER abort_ev_idx BEFORE UPDATE OF folded_seq ON run_summary
         WHEN NEW.folded_seq IS NOT NULL
         BEGIN SELECT RAISE(ABORT, 'injected summary abort'); END;",
    )
    .unwrap();
    let idx_err = store
        .append_next_if_head(
            run_id,
            e1.seq,
            &e1.event_hash,
            EventType::PhaseEntered,
            json!({"phase": "intake"}),
            Some(e1.event_id.clone()),
            None,
        )
        .unwrap_err();
    assert!(matches!(idx_err, StoreError::Sqlite(_)));
    assert_eq!(store.load(run_id).unwrap().len(), 1);
    raw.execute_batch("DROP TRIGGER abort_ev_idx;").unwrap();

    raw.execute_batch(
        "CREATE TRIGGER abort_cd_tbl BEFORE INSERT ON provider_cooldowns
         BEGIN SELECT RAISE(ABORT, 'injected cooldown abort'); END;",
    )
    .unwrap();
    let now = time::OffsetDateTime::now_utc();
    let cooling = [brokkr_store::Cooling {
        site: String::new(),
        provider: "anthropic".into(),
        route: "sonnet".into(),
        until_at: now + time::Duration::minutes(5),
        reason: "429".into(),
        retry_after_seconds: None,
        rounds: 1,
        held: None,
    }];
    let cd_err = store
        .append_with_cooldowns(
            brokkr_store::CooldownAppend {
                run_id,
                fenced: Some((e1.seq, &e1.event_hash)),
                event_type: EventType::EffectFailed,
                payload: json!({"effect_id": "eff-1", "attempt_id": "att-1", "error": "429"}),
                causation_id: Some(e1.event_id.clone()),
                attempt_id: Some("att-1".into()),
            },
            &cooling,
        )
        .unwrap_err();
    assert!(matches!(cd_err, StoreError::Sqlite(_)));
    assert_eq!(store.load(run_id).unwrap().len(), 1);
    raw.execute_batch("DROP TRIGGER abort_cd_tbl;").unwrap();
}

fn assert_item10_lock_error_propagates(
    fs_root: &Path,
    disp: &brokkr_runtime::dispatch::PortDispatcher,
    req_r: &PortPassRequest<'_>,
) {
    let err_j = open_with_coord(fs_root, |c| c.with_run_lock(LockBehavior::Error));
    let mut noop_r = |_: &str| {};
    let err_lock = port_pass_held(
        &err_j,
        disp,
        req_r,
        || Ok(open_fs_journal(fs_root)),
        |_, _| Ok(()),
        &mut noop_r,
    )
    .unwrap_err();
    assert!(matches!(err_lock, launch::LaunchError::Engine(_)));
}

fn assert_item11_adopt_without_host(
    fs_root: &Path,
    journal: &DynJournal,
    disp: &brokkr_runtime::dispatch::PortDispatcher,
    payload: &str,
) {
    let e2 = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload,
                priority: 5,
                waits: &[],
            },
            "2026-12-06T00:00:05Z",
        )
        .unwrap();
    let fail2 = Arc::new(AtomicUsize::new(1));
    let tripped2 = Arc::new(AtomicBool::new(false));
    let req_no_host = PortPassRequest::new(
        Some(fs_root.to_path_buf()),
        std::env::var_os("PATH").unwrap_or_default(),
        None,
    );
    let mut noop = |_: &str| {};
    let rep_nh = port_pass_held(
        journal,
        disp,
        &req_no_host,
        || Ok(open_lagging_at(fs_root, &fail2, &tripped2)),
        |_, _| Ok(()),
        &mut noop,
    )
    .unwrap();
    assert!(tripped2.load(Ordering::SeqCst));
    assert!(rep_nh.adopted.iter().any(|a| a.entry == e2));
}

fn assert_item12_missing_claim_gen_reclaimed(
    dir: &Path,
    ws: &Path,
    fs_root: &Path,
    journal: &DynJournal,
    disp2: brokkr_runtime::dispatch::PortDispatcher,
    payload: &str,
) {
    let e_none = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload,
                priority: 5,
                waits: &[],
            },
            "2026-12-06T00:00:07Z",
        )
        .unwrap();
    let ask_n = ClaimRequest {
        worker: "w-none",
        generation: disp2.generation,
        now: "2026-12-06T00:00:08Z",
    };
    let ClaimOutcome::Claimed(_) = journal
        .coordination()
        .claim_next(&ask_n, &mut |_| Judgement::Admit)
        .unwrap()
    else {
        panic!("expected claim");
    };
    drop(disp2);
    let disp3 = take_port_dispatch(journal, Some(fs_root)).unwrap().unwrap();
    let hide_j = open_with_coord(fs_root, |c| {
        c.with_run_lock(LockBehavior::Contended)
            .with_hide_claim_gen()
    });
    let rep_n = run_pass_with_ok_host(dir, ws, fs_root, &hide_j, &disp3);
    assert_eq!(rep_n.reconciled_reclaimed, vec![e_none]);
}

#[test]
fn judge_within_is_public_and_preserves_listing_order() {
    use brokkr_runtime::admission::{judge, judge_within, judge_within_reporting};
    use brokkr_store::Attribution;
    use brokkr_store::{EntryId, QueueCommand};

    let (dir, ws, bundle) = setup_adm_ws();
    let db = dir.path().join("journal.db");
    let mut store = Store::open(&db).unwrap();
    let by = Attribution {
        operator: "tester",
        reason: "judge_within public api and order",
    };
    let payload = mk_adm_payload(&ws, &bundle, &db);
    let entry = NewEntry {
        payload: &payload,
        priority: 0,
        waits: &[],
    };
    let first = store.queue_add(entry, by).unwrap();
    let second = store.queue_add(entry, by).unwrap();
    store.queue_command(first, QueueCommand::Hold, by).unwrap();

    let host_file = write_ok_host_file(dir.path());
    let host = Host {
        file: &host_file,
        temp: &ws,
        free: &free_ok_bytes,
        machine: None,
    };
    let ids = |entries: Vec<brokkr_runtime::admission::Judged>| -> Vec<EntryId> {
        entries.into_iter().map(|j| j.entry.id).collect()
    };
    assert_eq!(ids(judge(&mut store, by).unwrap()), [first, second]);
    assert_eq!(
        ids(judge_within_reporting(&mut store, &host, by, |_| {})
            .unwrap()
            .0),
        [first, second]
    );
    assert_eq!(
        ids(judge_within(&mut store, &host, by).unwrap().0),
        [first, second]
    );
}

#[test]
fn empty_queue_skips_live_run_census() {
    let dir = tempfile::tempdir().unwrap();
    let list_calls = Arc::new(AtomicUsize::new(0));
    let journal = DynJournal::new(
        Box::new(CountingLog {
            inner: FsEventLog::open(dir.path().join("log")).unwrap(),
            list_calls: Arc::clone(&list_calls),
        }),
        Box::new(SqliteProjectionStore::open(dir.path().join("proj.db")).unwrap()),
        Box::new(SqliteCoordinationStore::open(dir.path().join("queue.db")).unwrap()),
    )
    .unwrap();
    journal
        .event_log()
        .create_run(
            "existing-run",
            &json!({"engine": env!("CARGO_PKG_VERSION"), "files": {}}),
        )
        .unwrap();
    let host_file = write_ok_host_file(dir.path());
    let host = host_of(&host_file, dir.path());
    let req = pass_req(Some(dir.path().to_path_buf()), Some(&host));
    let dispatcher = take_port_dispatch(&journal, Some(dir.path()))
        .unwrap()
        .unwrap();
    let report = port_pass_held(
        &journal,
        &dispatcher,
        &req,
        || unreachable!("empty queue never opens a run journal"),
        |_, _| unreachable!("empty queue never starts a run"),
        &mut |_| {},
    )
    .unwrap();
    assert!(report.started.is_empty());
    assert_eq!(report.deferred, 0);
    assert_eq!(
        list_calls.load(Ordering::SeqCst),
        0,
        "empty queue must skip port_live_runs census"
    );
}
