//! End-to-end runtime regression tests for `#1455` Slice 2B Revision 7 (`1455b7`).

use brokkr_core::envelope::EventType;
use brokkr_core::fold::OperatorCommand;
use brokkr_runtime::dispatch::{port_pass_held, take_port_dispatch, PortPassRequest};
use brokkr_runtime::{operator_command_in_journal, EngineError};
use brokkr_store::ports::{
    ClaimLease, ClaimOutcome, ClaimRequest, CoordinationStore, DynJournal, Judgement, NewEvent,
    OffsetDateTime, SqliteCoordinationStore,
};
use brokkr_store::{CooldownRound, NewEntry, RoundAppend};
use serde_json::json;
use std::ffi::OsString;
use std::fs;
use std::path::Path;

use super::open_fs_journal;
use super::slice2b_b5::{
    answer_grant_and_peer_recool, append_accepted_lift, drive_rate_limited_run,
    minimal_run_manifest, open_rate_limited_run, rate_limit_bundle_in, resume_fs_run,
};
use super::slice2b_edges::{append_ev, mk_adm_payload, setup_adm_ws, RemoteLockCoord};

fn run_adopt_pass(
    j: &DynJournal,
    root: &Path,
    disp: &brokkr_runtime::dispatch::PortDispatcher,
) -> brokkr_runtime::dispatch::PortPassReport {
    let req = PortPassRequest::new(Some(root.to_path_buf()), OsString::new(), None);
    let r = root.to_path_buf();
    port_pass_held(
        j,
        disp,
        &req,
        move || Ok(open_fs_journal(&r)),
        |_info, eng| {
            drop(eng);
            Ok(())
        },
        &mut |_| {},
    )
    .unwrap()
}

fn strand_run(
    j: &DynJournal,
    disp: &brokkr_runtime::dispatch::PortDispatcher,
    payload: &str,
    run: &str,
) -> brokkr_store::EntryId {
    let entry = j
        .coordination()
        .enqueue(
            &NewEntry {
                payload,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let ask = ClaimRequest {
        worker: &disp.worker,
        generation: disp.generation,
        now: "2026-12-06T00:00:01Z",
    };
    let ClaimOutcome::Claimed(claimed) = j
        .coordination()
        .claim_next(&ask, &mut |_| Judgement::Admit)
        .unwrap()
    else {
        panic!("expected claim");
    };
    assert_eq!(claimed.id, entry);
    let manifest = minimal_run_manifest("b7-pre", Some((entry.0, disp.generation.0)));
    j.start_run_fenced(
        run,
        &manifest,
        NewEvent {
            event_type: EventType::RunStarted,
            payload: json!({"feature": "b7-pre", "recipe": "test", "manifest": manifest}),
            causation_id: None,
            attempt_id: None,
            ts: "2026-12-06T00:00:01Z",
        },
        ClaimLease {
            entry,
            worker: &disp.worker,
            generation: disp.generation,
        },
    )
    .unwrap();
    entry
}

#[test]
fn b7_item1_port_pass_prelink_reconcile_hands_adopting_generation_and_stamps() {
    let (tmp, ws, bundle) = setup_adm_ws();
    let root = tmp.path().join("fs-pre");
    fs::create_dir_all(&root).unwrap();
    let j = open_fs_journal(&root);
    let payload = mk_adm_payload(&ws, &bundle, &root);
    let disp1 = take_port_dispatch(&j, Some(&root)).unwrap().unwrap();
    let prior = strand_run(&j, &disp1, &payload, "run-a");
    let coord = j.coordination();
    coord
        .queue_link_port(prior, &disp1.worker, disp1.generation, "run-a", "linked")
        .unwrap();
    coord
        .queue_spawn_port(prior, &disp1.worker, disp1.generation, "spawned")
        .unwrap();
    let run1 = "run-b7-pre-1".to_string();
    let e1 = strand_run(&j, &disp1, &payload, &run1);
    drop(disp1);

    let disp2 = take_port_dispatch(&j, Some(&root)).unwrap().unwrap();
    assert!(disp2.generation.0 > 1);
    let rep = run_adopt_pass(&j, &root, &disp2);
    assert_eq!(rep.adopted.len(), 1);
    assert_eq!((rep.adopted[0].entry, &rep.adopted[0].run_id), (e1, &run1));
    assert_eq!(rep.adopted[0].generation, disp2.generation);
    assert_eq!(
        j.coordination().queue_entry_claim_generation(e1).unwrap(),
        Some(disp2.generation)
    );
    j.coordination()
        .queue_spawn_port(e1, &disp2.worker, disp2.generation, "spawned by D2")
        .unwrap();
    assert!(j.coordination().queue_entry_spawned(e1).unwrap());
    drop(disp2);
}

#[test]
fn b7_item1_port_pass_postlink_adopt_transfers_lease_and_stamps() {
    let (tmp, ws, bundle) = setup_adm_ws();
    let root = tmp.path().join("fs-post");
    fs::create_dir_all(&root).unwrap();
    let j = open_fs_journal(&root);
    let payload = mk_adm_payload(&ws, &bundle, &root);
    let e2 = j
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload,
                priority: 10,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let d1 = take_port_dispatch(&j, Some(&root)).unwrap().unwrap();
    let rep_link = run_adopt_pass(&j, &root, &d1);
    assert_eq!(rep_link.started.len(), 1);
    let run2 = rep_link.started[0].run_id.clone();
    assert!(!j.coordination().queue_entry_spawned(e2).unwrap());
    drop(d1);

    let d2 = take_port_dispatch(&j, Some(&root)).unwrap().unwrap();
    assert!(d2.generation.0 > 1);
    let rep_adopt = run_adopt_pass(&j, &root, &d2);
    assert_eq!(rep_adopt.adopted.len(), 1);
    assert_eq!(
        (rep_adopt.adopted[0].entry, &rep_adopt.adopted[0].run_id),
        (e2, &run2)
    );
    assert_eq!(rep_adopt.adopted[0].generation, d2.generation);
    assert_eq!(
        j.coordination().queue_entry_claim_generation(e2).unwrap(),
        Some(d2.generation)
    );
    j.coordination()
        .queue_spawn_port(e2, &d2.worker, d2.generation, "spawned by D2")
        .unwrap();
    assert!(j.coordination().queue_entry_spawned(e2).unwrap());
    drop(d2);
}

fn pause_rate_limit_run(
    tmp: &Path,
    feature: &str,
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    String,
    String,
    u64,
) {
    let (ws, bundle) = rate_limit_bundle_in(tmp);
    let root = tmp.join(feature);
    let run_id = drive_rate_limited_run(&root, &ws, &bundle, feature);
    let (_, evs, eff_id) = open_rate_limited_run(&root, &run_id);
    let waiting_seq = evs
        .iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .unwrap()
        .seq;
    (ws, bundle, root, run_id, eff_id, waiting_seq)
}

#[test]
fn b7_item3_crashed_zero_grant_l2_before_mark_handled_never_mints_after_l1_recool() {
    if !crate::own_home::in_own_home(
        "journal_ports_parity::slice2b_b7::b7_item3_crashed_zero_grant_l2_before_mark_handled_never_mints_after_l1_recool",
    ) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (ws, bundle, root, run_id, eff_id, waiting_seq) =
        pause_rate_limit_run(tmp.path(), "b7-item3-l2");
    let j = open_fs_journal(&root);

    let _ = operator_command_in_journal(
        &j,
        Some(&root),
        &run_id,
        OperatorCommand::Lift,
        "op",
        "lift 1",
    )
    .unwrap();
    let l1_grant = j
        .coordination()
        .effect_lifts(&run_id, &eff_id)
        .unwrap()
        .unconsumed
        .remove(0);

    operator_command_in_journal(
        &j,
        Some(&root),
        &run_id,
        OperatorCommand::Lift,
        "op",
        "covered",
    )
    .unwrap();
    let events = j.load_verified(&run_id).unwrap();
    let commanded = events
        .iter()
        .rfind(|event| event.event_type == EventType::OperatorCommanded)
        .unwrap();
    assert_eq!(
        commanded.payload["args"],
        json!({"waiting_seq": waiting_seq, "rounds": {"": 1}, "planned_sites": []})
    );
    append_accepted_lift(
        &j,
        &run_id,
        &events.last().unwrap().event_id,
        "cmd-l2-zero-crash",
        commanded.payload["args"].clone(),
        "2026-12-06T00:05:01Z",
    );
    assert!(!j
        .coordination()
        .is_lift_handled(&run_id, "cmd-l2-zero-crash")
        .unwrap());
    answer_grant_and_peer_recool(&j, &run_id, &eff_id, &l1_grant);

    let mut resumed = resume_fs_run(&root, &ws, &bundle, &run_id);
    let res = resumed.drive();
    drop(resumed);
    assert!(j
        .coordination()
        .effect_lifts(&run_id, &eff_id)
        .unwrap()
        .unconsumed
        .is_empty());
    assert!(j
        .coordination()
        .is_lift_handled(&run_id, "cmd-l2-zero-crash")
        .unwrap());
    let end = res.expect("resumed drive should park cleanly on cooldown without probing");
    assert!(
        matches!(
            end.state.run,
            brokkr_core::fold::Run::AwaitingOperator {
                reason: brokkr_core::fold::ParkReason::Stated(ref detail),
                ..
            } if !detail.contains("probe")
        ),
        "crashed zero-grant L2 must never mint a grant or trigger a probe; got {:?}",
        end.state.run
    );
}

#[test]
fn b7_item3_round_advancing_between_scope_and_planning_never_grants_round2() {
    if !crate::own_home::in_own_home(
        "journal_ports_parity::slice2b_b7::b7_item3_round_advancing_between_scope_and_planning_never_grants_round2",
    ) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (_ws, _bundle, root, run_id, eff_id, waiting_seq) =
        pause_rate_limit_run(tmp.path(), "b7-item3-race");

    let hook_coord = SqliteCoordinationStore::open(root.join("queue.db")).unwrap();
    let hook_run = run_id.clone();
    let coord =
        RemoteLockCoord::local(SqliteCoordinationStore::open(root.join("queue.db")).unwrap())
            .with_after_cooldown_rounds(move || {
                let now = OffsetDateTime::now_utc();
                let res = hook_coord
                    .append_round(
                        CooldownRound {
                            run_id: &hook_run,
                            event_seq: waiting_seq,
                            site: "",
                            provider: "s2b-rl",
                            route: "s2b-rl",
                            until_at: now + time::Duration::hours(2),
                            reason: "probe-round-2",
                            retry_after_seconds: None,
                            rounds: 2,
                            seconds: 7200,
                            ends: None,
                        },
                        None,
                    )
                    .unwrap();
                assert_eq!(res, RoundAppend::Written);
            });
    let wrapped = super::fs_journal_over(&root, Box::new(coord));

    let _ = operator_command_in_journal(
        &wrapped,
        Some(&root),
        &run_id,
        OperatorCommand::Lift,
        "op",
        "lift round 1",
    )
    .unwrap();

    let evs = wrapped.load_verified(&run_id).unwrap();
    let commanded = evs
        .iter()
        .rev()
        .find(|e| e.event_type == EventType::OperatorCommanded)
        .unwrap();
    assert_eq!(commanded.payload["args"]["rounds"][""], 1);
    assert_eq!(commanded.payload["args"]["planned_sites"], json!([""]));
    let lifts = wrapped
        .coordination()
        .effect_lifts(&run_id, &eff_id)
        .unwrap();
    assert_eq!(lifts.unconsumed.len(), 1);
    assert_eq!(
        lifts.unconsumed[0].rounds, 1,
        "intervening round 2 must not widen a round-1 lift grant"
    );
}

#[test]
fn b7_item3_legacy_non_scope_and_extra_field_lift_args_parse_without_parking() {
    if !crate::own_home::in_own_home(
        "journal_ports_parity::slice2b_b7::b7_item3_legacy_non_scope_and_extra_field_lift_args_parse_without_parking",
    ) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (ws, bundle, root, run_id, eff_id, waiting_seq) =
        pause_rate_limit_run(tmp.path(), "b7-item3-legacy");
    let j = open_fs_journal(&root);
    let tail = j.load_verified(&run_id).unwrap().pop().unwrap();
    let c1 = append_ev(
        &j,
        &run_id,
        EventType::OperatorCommanded,
        json!({
            "command_id": "cmd-legacy-monolith",
            "command": "lift",
            "operator": "op",
            "args": {"legacy_note": "monolith-style"}
        }),
        Some(&tail.event_id),
        None,
        "2026-12-06T00:05:00Z",
    );
    let a1 = append_ev(
        &j,
        &run_id,
        EventType::OperatorAccepted,
        json!({
            "command_id": "cmd-legacy-monolith",
            "operator": "op",
            "reason": "legacy lift"
        }),
        Some(&c1.event_id),
        None,
        "2026-12-06T00:05:01Z",
    );
    let c2 = append_ev(
        &j,
        &run_id,
        EventType::OperatorCommanded,
        json!({
            "command_id": "cmd-forward-extra",
            "command": "lift",
            "operator": "op",
            "args": {
                "waiting_seq": waiting_seq,
                "rounds": {"": 1},
                "planned_sites": [""],
                "future_field": "ignored"
            }
        }),
        Some(&a1.event_id),
        None,
        "2026-12-06T00:05:02Z",
    );
    let _ = append_ev(
        &j,
        &run_id,
        EventType::OperatorAccepted,
        json!({
            "command_id": "cmd-forward-extra",
            "operator": "op",
            "reason": "forward-compat lift"
        }),
        Some(&c2.event_id),
        None,
        "2026-12-06T00:05:03Z",
    );

    let mut resumed = resume_fs_run(&root, &ws, &bundle, &run_id);
    let end = resumed.drive().unwrap();
    drop(resumed);
    assert!(
        matches!(
            end.state.run,
            brokkr_core::fold::Run::AwaitingOperator {
                reason: brokkr_core::fold::ParkReason::Stated(ref detail),
                ..
            } if detail.contains("driver does not advertise the probe")
        ),
        "legacy and extra-field lift args must mint a round-1 grant and reach probe execution (not park malformed); eff={eff_id}, end={:?}",
        end.state.run
    );
    assert!(j
        .coordination()
        .is_lift_handled(&run_id, "cmd-legacy-monolith")
        .unwrap());
    assert!(j
        .coordination()
        .is_lift_handled(&run_id, "cmd-forward-extra")
        .unwrap());
}

#[test]
fn replay_planned_sites_without_wait_rounds_keeps_the_empty_disposition() {
    if !crate::own_home::in_own_home(
        "journal_ports_parity::slice2b_b7::replay_planned_sites_without_wait_rounds_keeps_the_empty_disposition",
    ) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (ws, bundle, root, run_id, effect, _) = pause_rate_limit_run(tmp.path(), "empty-replay");
    let journal = open_fs_journal(&root);
    let last = journal.load_verified(&run_id).unwrap().pop().unwrap();
    let command = "planned-empty";
    append_accepted_lift(
        &journal,
        &run_id,
        &last.event_id,
        command,
        json!({"planned_sites": []}),
        "2026-12-06T00:05:01Z",
    );

    let mut engine = resume_fs_run(&root, &ws, &bundle, &run_id);
    assert!(matches!(engine.drive(), Err(EngineError::HeldWait(_))));
    let coord = journal.coordination();
    assert!(coord.is_lift_handled(&run_id, command).unwrap());
    assert_eq!(
        coord
            .effect_lifts(&run_id, &effect)
            .unwrap()
            .unconsumed
            .len(),
        0
    );
}

#[test]
fn port_lift_surfaces_persist_error_after_append() {
    if !crate::own_home::in_own_home(
        "journal_ports_parity::slice2b_b7::port_lift_surfaces_persist_error_after_append",
    ) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (_ws, _bundle, root, run_id, _effect, _) = pause_rate_limit_run(tmp.path(), "persist-err");
    let journal = open_fs_journal(&root);
    let conn = rusqlite::Connection::open(root.join("queue.db")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_lift_insert BEFORE INSERT ON provider_lifts \
         BEGIN SELECT RAISE(ABORT, 'injected lift persist failure'); END;",
    )
    .unwrap();
    drop(conn);
    assert!(operator_command_in_journal(
        &journal,
        Some(&root),
        &run_id,
        OperatorCommand::Lift,
        "op",
        "lift fail",
    )
    .is_err());
}

#[test]
fn port_pass_surfaces_reconcile_launching_entry_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("fs-store");
    let journal = open_fs_journal(&root);
    let payload =
        json!({"workspace": tmp.path().display().to_string(), "feature": "f"}).to_string();
    let _entry = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: &payload,
                priority: 0,
                waits: &[],
            },
            "2026-12-06T00:00:00Z",
        )
        .unwrap();
    let disp = take_port_dispatch(&journal, Some(&root)).unwrap().unwrap();
    let ask = ClaimRequest {
        worker: &disp.worker,
        generation: disp.generation,
        now: "2026-12-06T00:00:01Z",
    };
    let claimed = journal
        .coordination()
        .claim_next(&ask, &mut |_| Judgement::Admit)
        .unwrap();
    assert!(matches!(claimed, ClaimOutcome::Claimed(_)));

    let conn = rusqlite::Connection::open(root.join("queue.db")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_reconcile_update BEFORE UPDATE ON queue_entries \
         BEGIN SELECT RAISE(ABORT, 'injected reconcile failure'); END;",
    )
    .unwrap();
    drop(conn);

    let req = PortPassRequest::new(
        Some(root.clone()),
        std::env::var_os("PATH").unwrap_or_default(),
        None,
    );
    let err = port_pass_held(
        &journal,
        &disp,
        &req,
        || Ok(open_fs_journal(&root)),
        |_, _| Ok(()),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(err, brokkr_runtime::launch::LaunchError::Store(_)));
}

#[test]
fn take_dispatch_refuses_alias_retargeted_between_open_and_take() {
    use brokkr_runtime::dispatch::take_dispatch;
    use brokkr_store::{Store, StoreError};

    let tmp = tempfile::tempdir().unwrap();
    let target_a = tmp.path().join("target-a.db");
    let target_b = tmp.path().join("target-b.db");
    let link = tmp.path().join("journal-link.db");

    let mut owner_a = Store::open(&target_a).unwrap();
    let holder_a = take_dispatch(&mut owner_a).unwrap().unwrap();
    let mut owner_b = Store::open(&target_b).unwrap();
    std::os::unix::fs::symlink(&target_a, &link).unwrap();

    // Open through `link -> target_a`, then retarget `link -> target_b` before
    // `take_dispatch`: the open descriptor still writes `target_a`, so locking
    // `target_b` must refuse with JournalIdentityChanged.
    let mut opened_via_link = Store::open(&link).unwrap();
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&target_b, &link).unwrap();

    let err = take_dispatch(&mut opened_via_link).unwrap_err();
    assert!(
        matches!(err, StoreError::JournalIdentityChanged(ref p) if p == &link),
        "expected JournalIdentityChanged for retargeted open store, got: {err:?}"
    );
    assert_eq!(
        owner_a.dispatch_holder().unwrap().map(|(g, _, _)| g),
        Some(holder_a.generation)
    );
    assert!(take_dispatch(&mut owner_b).unwrap().is_ok());
}
