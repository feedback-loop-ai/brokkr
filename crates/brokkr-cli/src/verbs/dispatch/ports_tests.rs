use std::collections::BTreeMap;
use std::process::{Command, Stdio};

use brokkr_runtime::dispatch::{
    take_port_dispatch, PortPassReport, PortReclaimed, PortStarted, SpawnFailed,
};
use brokkr_store::{EntryId, Generation, NewEntry};
use brokkr_store_pg::PgConfig;

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::{
    configure_driver_target, drive, once, once_with, reap_port_drivers, spawn_port_driver,
    standing_with, write_tick_report, Stop,
};
use crate::store_target::journal::{open_port_journal, PortTarget};

fn cmd_env_map(cmd: &Command) -> BTreeMap<String, Option<String>> {
    cmd.get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(|v| v.to_string_lossy().into_owned()),
            )
        })
        .collect()
}

fn spawn_sh(script: &str) -> std::process::Child {
    Command::new("sh")
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
fn configure_driver_target_handles_fs_and_postgres_with_and_without_password() {
    let dir = tempfile::tempdir().unwrap();
    let fs_target = PortTarget::Fs(dir.path().to_path_buf());
    let mut cmd_fs = Command::new("brokkr");
    configure_driver_target(&mut cmd_fs, &fs_target);
    let args: Vec<String> = cmd_fs
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(args.iter().any(|a| a.starts_with("--store=fs:")));

    let pg_pw = PortTarget::Postgres(
        PgConfig::parse("postgres://alice:secret@127.0.0.1:5432/brokkr").unwrap(),
    );
    let mut cmd_pw = Command::new("brokkr");
    configure_driver_target(&mut cmd_pw, &pg_pw);
    let envs_pw = cmd_env_map(&cmd_pw);
    assert_eq!(
        envs_pw.get("BROKKR_STORE_URL").and_then(Option::as_deref),
        Some("postgres://alice@127.0.0.1:5432/brokkr")
    );
    assert_eq!(
        envs_pw.get("PGPASSWORD").and_then(Option::as_deref),
        Some("secret")
    );

    let pg_no_pw =
        PortTarget::Postgres(PgConfig::parse("postgres://alice@127.0.0.1:5432/brokkr").unwrap());
    let mut cmd_no_pw = Command::new("brokkr");
    configure_driver_target(&mut cmd_no_pw, &pg_no_pw);
    let envs_no_pw = cmd_env_map(&cmd_no_pw);
    assert!(!envs_no_pw.contains_key("PGPASSWORD"));
}

#[test]
fn write_tick_report_formats_adopted_started_reclaimed_held_spawn_errors_and_deferred() {
    let mut buf = Vec::new();
    let report = PortPassReport {
        generation: Generation(4),
        adopted: vec![PortStarted {
            entry: EntryId(1),
            run_id: "run-adopt".into(),
            generation: Generation(4),
        }],
        started: vec![PortStarted {
            entry: EntryId(2),
            run_id: "run-start".into(),
            generation: Generation(4),
        }],
        reconciled_reclaimed: Vec::new(),
        reclaimed: vec![
            PortReclaimed {
                entry: EntryId(3),
                reason: "transient".into(),
                held: false,
            },
            PortReclaimed {
                entry: EntryId(4),
                reason: "bad recipe".into(),
                held: true,
            },
        ],
        deferred: 0,
    };
    let spawn_errors = vec![(
        PortStarted {
            entry: EntryId(2),
            run_id: "run-start".into(),
            generation: Generation(4),
        },
        SpawnFailed::Refused("exec failed".into()),
    )];
    write_tick_report(&report, &spawn_errors, &mut buf).unwrap();
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("adopted entry 1 as run-adopt (generation 4)"));
    assert!(text.contains("started entry 2 as run-start (generation 4)"));
    assert!(text.contains("reclaimed entry 3: transient"));
    assert!(text.contains("held entry 4: bad recipe"));
    assert!(text.contains("spawn failed for entry 2 (run-start)"));

    let mut empty_buf = Vec::new();
    let empty_report = PortPassReport {
        generation: Generation(5),
        adopted: Vec::new(),
        started: Vec::new(),
        reconciled_reclaimed: Vec::new(),
        reclaimed: Vec::new(),
        deferred: 2,
    };
    write_tick_report(&empty_report, &[], &mut empty_buf).unwrap();
    let empty_text = String::from_utf8(empty_buf).unwrap();
    assert!(empty_text.contains("dispatch pass (generation 5): 2 deferred"));
    let mut before_spawn = vec![0; text.find("spawn failed for entry").unwrap()];
    let err =
        write_tick_report(&report, &spawn_errors, &mut before_spawn.as_mut_slice()).unwrap_err();
    assert_eq!(
        err.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::WriteZero
    );
}

#[test]
fn reap_port_drivers_keeps_running_reports_exited_and_reports_already_reaped_error() {
    let running = spawn_sh("sleep 30");
    let mut done = spawn_sh("exit 0");
    done.wait().unwrap();
    let gone = spawn_sh("exit 0");
    let gone_pid = gone.id();
    let raw = rustix::process::Pid::from_raw(gone_pid as i32);
    rustix::process::waitpid(raw, rustix::process::WaitOptions::empty()).unwrap();

    let run_pid = running.id();
    let done_pid = done.id();
    let mut drivers = BTreeMap::new();
    drivers.insert(run_pid, ("run-live".into(), running));
    drivers.insert(done_pid, ("run-done".into(), done));
    drivers.insert(gone_pid, ("run-gone".into(), gone));

    let mut out = Vec::new();
    reap_port_drivers(&mut drivers, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains(&format!("driver pid {done_pid} for run-done exited:")));
    assert!(text.contains(&format!("driver pid {gone_pid} for run-gone exited:")));
    assert!(drivers.contains_key(&run_pid));
    if let Some((_, mut child)) = drivers.remove(&run_pid) {
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[test]
fn port_dispatch_once_refuses_contended_lock_and_drive_refuses_unclaimed_entry() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-disp");
    let target = PortTarget::Fs(fs_root.clone());
    let (journal, local_path) = open_port_journal(&target).unwrap();
    let e = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: "{}",
                priority: 1,
                waits: &[],
            },
            "2026-12-06T00:00:01Z",
        )
        .unwrap();

    let err = drive(&target, e.0, 1).unwrap_err();
    assert!(err.to_string().contains("is not claimed"));

    let _held = take_port_dispatch(&journal, local_path.as_deref())
        .unwrap()
        .unwrap();
    let mut out = Vec::new();
    let err = once(&target, &mut out).unwrap_err();
    assert!(
        err.to_string().contains("dispatcher"),
        "expected dispatcher lock error, got: {err:#}"
    );

    let bin =
        brokkr_runtime::dispatch::Binary::started(&brokkr_runtime::argv::Executable::current())
            .unwrap();
    let spawn_err = spawn_port_driver(
        &bin,
        &target,
        local_path.as_deref(),
        &journal,
        &PortStarted {
            entry: EntryId(9999),
            run_id: "missing".into(),
            generation: Generation(1),
        },
    )
    .unwrap_err();
    assert!(matches!(spawn_err, SpawnFailed::Refused(_)));
}

fn seed_adopted_run(
    journal: &brokkr_store::ports::DynJournal,
    run_id: &str,
    gen_opt: Option<Generation>,
    now: &str,
) -> brokkr_store::EntryId {
    let e = journal
        .coordination()
        .enqueue(
            &NewEntry {
                payload: "{}",
                priority: 1,
                waits: &[],
            },
            now,
        )
        .unwrap();
    let g = gen_opt.unwrap_or_else(|| {
        journal
            .coordination()
            .dispatch_hold(std::process::id())
            .unwrap()
    });
    let outcome = journal
        .coordination()
        .claim_next(
            &brokkr_store::ports::ClaimRequest {
                worker: "test",
                generation: g,
                now,
            },
            &mut |_| brokkr_store::ports::Judgement::Admit,
        )
        .unwrap();
    assert!(matches!(
        outcome,
        brokkr_store::ports::ClaimOutcome::Claimed(_)
    ));
    let manifest = serde_json::json!({
        "schema_version": "run-manifest/v14",
        "feature": "seam",
        "queue_entry": {"entry": e.0, "claim": g.0, "position": 1}
    });
    journal
        .start_run_fenced(
            run_id,
            &manifest,
            brokkr_store::ports::NewEvent {
                event_type: brokkr_core::envelope::EventType::RunStarted,
                payload: serde_json::json!({"feature": "seam", "manifest": manifest}),
                causation_id: None,
                attempt_id: None,
                ts: now,
            },
            brokkr_store::ports::ClaimLease {
                entry: e,
                worker: "test",
                generation: g,
            },
        )
        .unwrap();
    e
}

#[test]
fn once_with_and_standing_with_report_spawn_errors_and_still_driving_drivers() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-disp-seams");
    let target = PortTarget::Fs(fs_root.clone());
    let (journal, _) = open_port_journal(&target).unwrap();
    let now = "2026-12-06T00:00:01Z";

    // 1. once_with records a spawn error and returns Exit::Failed (code 1).
    let _e1 = seed_adopted_run(&journal, "run-once-spawn-err", None, now);
    let mut out1 = Vec::new();
    let mut fail_spawn =
        |_local: Option<&std::path::Path>,
         _j: &brokkr_store::ports::DynJournal,
         _item: &PortStarted| { Err(SpawnFailed::Refused("synthetic spawn fail".into())) };
    let code1 = once_with(&target, &mut out1, &mut fail_spawn).unwrap();
    assert_eq!(code1, crate::Exit::Failed.into());
    let text1 = String::from_utf8(out1).unwrap();
    assert!(text1.contains("spawn failed for entry"), "got: {text1}");

    // 2. standing_with with every=Duration::ZERO exercises spawn Ok (live driver still driving),
    //    spawn Err on tick 2, and elapsed >= every (checked_sub == None).
    let _e2 = seed_adopted_run(&journal, "run-stand-live", None, now);
    let (stop, _waker) = Stop::unasked().unwrap();
    let stop_flag = stop.asked.clone();
    let mut out2 = Vec::new();
    let mut calls = 0usize;
    let mut live_pids: Vec<u32> = Vec::new();
    let mut mixed_spawn = |_local: Option<&std::path::Path>,
                           _j: &brokkr_store::ports::DynJournal,
                           item: &PortStarted| {
        calls += 1;
        if item.run_id == "run-stand-live" {
            let child = spawn_sh("sleep 30");
            live_pids.push(child.id());
            // Now that e2 has been linked to `claimed`, seed a second stranded launching entry
            // for tick 2 to adopt and fail spawn on.
            let cur = journal.coordination().dispatch_holder().unwrap().unwrap().0;
            let _e3 = seed_adopted_run(&journal, "run-stand-err", Some(cur), now);
            Ok(child)
        } else {
            stop_flag.store(true, Ordering::SeqCst);
            Err(SpawnFailed::Refused("standing spawn fail".into()))
        }
    };
    let code2 = standing_with(Duration::ZERO, &target, &mut out2, &stop, &mut mixed_spawn).unwrap();
    assert_eq!(code2, crate::Exit::Completed.into());
    assert_eq!(calls, 2);
    let text2 = String::from_utf8(out2).unwrap();
    assert!(text2.contains("spawn failed for entry"), "got: {text2}");
    assert!(
        text2.contains("still driving run-stand-live"),
        "got: {text2}"
    );
    assert!(text2.contains("dispatcher stopped"), "got: {text2}");
    // Terminate the detached test child so it does not linger.
    for pid in live_pids {
        if let Some(raw) = rustix::process::Pid::from_raw(pid as i32) {
            let _ = rustix::process::kill_process(raw, rustix::process::Signal::KILL);
        }
    }
}

#[test]
fn drive_refuses_stale_or_mismatched_claim_generation() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-stale-claim");
    let target = PortTarget::Fs(fs_root.clone());
    let (journal, _local) = open_port_journal(&target).unwrap();
    let now = "2026-12-06T00:00:00Z";
    let g = journal
        .coordination()
        .dispatch_hold(std::process::id())
        .unwrap();
    let entry = seed_adopted_run(&journal, "run-stale-claim", Some(g), now);
    journal
        .coordination()
        .queue_link_port(entry, "test", g, "run-stale-claim", "linked")
        .unwrap();
    let err = drive(&target, entry.0, g.0 + 42).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains(&format!("does not match active claim ({})", g.0))
            && !msg.contains("Some(")
            && !msg.contains("Generation("),
        "expected cleanly formatted claim generation mismatch error, got: {msg}"
    );
    // Matching generation passes the claim check and proceeds to payload decode.
    let decode_err = drive(&target, entry.0, g.0).unwrap_err();
    assert!(
        !decode_err.to_string().contains("claim generation"),
        "matching claim should pass generation check, got: {decode_err}"
    );
}

#[test]
fn once_with_records_spawn_fact_only_after_successful_spawn() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-spawn-fact");
    let target = PortTarget::Fs(fs_root.clone());
    let (journal, _) = open_port_journal(&target).unwrap();
    let now = "2026-12-06T00:00:01Z";
    let entry = seed_adopted_run(&journal, "run-spawn-fact", None, now);

    // Failed spawn leaves spawned_at unset so the next tick retries adoption.
    let mut out_fail = Vec::new();
    let mut fail_spawn =
        |_: Option<&std::path::Path>, _: &brokkr_store::ports::DynJournal, _: &PortStarted| {
            Err(SpawnFailed::Refused("transient".into()))
        };
    let code_fail = once_with(&target, &mut out_fail, &mut fail_spawn).unwrap();
    assert_eq!(code_fail, crate::Exit::Failed.into());
    assert!(!journal.coordination().queue_entry_spawned(entry).unwrap());

    // Successful spawn records spawned_at; a subsequent tick must not re-adopt.
    let mut out_ok = Vec::new();
    let spawned_count = std::sync::atomic::AtomicUsize::new(0);
    let mut ok_spawn =
        |_: Option<&std::path::Path>, _: &brokkr_store::ports::DynJournal, _: &PortStarted| {
            spawned_count.fetch_add(1, Ordering::SeqCst);
            Ok(spawn_sh("true"))
        };
    let code_ok = once_with(&target, &mut out_ok, &mut ok_spawn).unwrap();
    assert_eq!(code_ok, crate::Exit::Completed.into());
    assert_eq!(spawned_count.load(Ordering::SeqCst), 1);
    assert!(journal.coordination().queue_entry_spawned(entry).unwrap());

    let mut out_again = Vec::new();
    let code_again = once_with(&target, &mut out_again, &mut ok_spawn).unwrap();
    assert_eq!(code_again, crate::Exit::Completed.into());
    assert_eq!(
        spawned_count.load(Ordering::SeqCst),
        1,
        "already-spawned run must not be re-adopted on a subsequent tick"
    );
}

#[test]
fn detached_spawn_fact_refuses_after_dispatch_sidecars_are_removed() {
    let dir = tempfile::tempdir().unwrap();
    let target = PortTarget::Fs(dir.path().join("store"));
    let (journal, _) = open_port_journal(&target).unwrap();
    let entry = seed_adopted_run(&journal, "run-spawn-lost", None, "2026-12-06T00:00:01Z");
    let mut spawn =
        |_: Option<&std::path::Path>, _: &brokkr_store::ports::DynJournal, item: &PortStarted| {
            assert_eq!(item.entry, entry);
            let sidecars: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|file| file.unwrap().path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "lock"))
                .collect();
            assert_eq!(sidecars.len(), 2);
            for sidecar in sidecars {
                std::fs::remove_file(sidecar).unwrap();
            }
            Ok(spawn_sh("true"))
        };
    let err = once_with(&target, &mut Vec::new(), &mut spawn).unwrap_err();
    assert!(matches!(
        err.downcast_ref::<brokkr_store::StoreError>(),
        Some(brokkr_store::StoreError::LockLost)
    ));
    assert!(!journal.coordination().queue_entry_spawned(entry).unwrap());
}

#[test]
fn a_dispatch_pass_refuses_a_corrupt_linked_run_without_spawning() {
    use brokkr_runtime::{launch::LaunchError, EngineError};
    use brokkr_store::StoreError;

    let dir = tempfile::tempdir().unwrap();
    let target = PortTarget::Fs(dir.path().to_path_buf());
    let (journal, local_path) = open_port_journal(&target).unwrap();
    let g = journal
        .coordination()
        .dispatch_hold(std::process::id())
        .unwrap();
    let run_id = "damaged-run";
    let entry = seed_adopted_run(&journal, run_id, Some(g), "2026-12-06T00:00:01Z");
    journal
        .coordination()
        .queue_link_port(entry, "test", g, run_id, "linked")
        .unwrap();
    let events_path = local_path
        .unwrap()
        .join("runs")
        .join(run_id)
        .join("events.ndjson");
    std::fs::write(&events_path, b"damaged record\n").unwrap();

    let mut out = Vec::new();
    let mut spawn =
        |_: Option<&std::path::Path>, _: &brokkr_store::ports::DynJournal, _: &PortStarted| {
            panic!("dispatch must stop before spawning a damaged run")
        };
    let failed = once_with(&target, &mut out, &mut spawn).unwrap_err();
    assert!(
        matches!(
            failed.downcast_ref::<LaunchError>(),
            Some(LaunchError::Engine(EngineError::Store(StoreError::Damaged { journal, .. })))
                if *journal == events_path
        ),
        "{failed}"
    );
    assert_eq!(out, b"");
    assert!(!journal.coordination().queue_entry_spawned(entry).unwrap());
}

#[test]
fn resolve_dispatch_port_leaves_unset_sqlite_db_none() {
    let mut journal = crate::cli_args::JournalArgs::default();
    let port =
        super::super::resolve_dispatch_port(std::path::Path::new("."), None, None, &mut journal)
            .unwrap();
    assert!(port.is_none());
    assert!(journal.db.is_none());
}
