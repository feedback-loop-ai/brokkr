use std::fs;
use std::io;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use brokkr_core::envelope::EventType;
use brokkr_hands::tree::{Counted, TreeError};
use brokkr_store::Store;
use rustix::fs::{flock, openat, FlockOperation, Mode, OFlags, CWD};
use serde_json::{json, Value};

use super::tombstone::{write_tombstone, REAPED_SESSION_FORMAT};
use super::{
    read_tombstone, reap, reap_with, tombstone_for_reference, JournalSource, KeptKind, KeptReason,
    ReapError, ReapOptions, ReapedRecord, RemovalReason, AGY_CONVERSATIONS_DIR, DSH_HOMES_DIR,
    REAPED_SESSIONS_DIR,
};

const UUID_1: &str = "11111111-1111-4111-8111-111111111111";
const UUID_2: &str = "22222222-2222-4222-8222-222222222222";
const UUID_3: &str = "33333333-3333-4333-8333-333333333333";
const UUID_4: &str = "44444444-4444-4444-8444-444444444444";
const UUID_5: &str = "55555555-5555-4555-8555-555555555555";
const NOW: &str = "2026-12-25T21:00:00Z";

fn state_dir(home: &Path) -> PathBuf {
    home.join(".local/state/brokkr")
}

fn make_dsh_home(home: &Path, name: &str) -> PathBuf {
    let dir = state_dir(home).join(DSH_HOMES_DIR).join(name);
    let session = dir.join("sessions/brokkr/seat-1/proj/sess");
    fs::create_dir_all(&session).unwrap();
    fs::write(
        session.join("session.jsonl"),
        "{\"type\":\"session\",\"version\":3}\n",
    )
    .unwrap();
    dir
}

fn make_agy_conv(home: &Path, uuid: &str) -> PathBuf {
    let dir = state_dir(home).join(AGY_CONVERSATIONS_DIR).join(uuid);
    let brain = dir.join("rejoin/brain");
    fs::create_dir_all(&brain).unwrap();
    fs::write(dir.join("transcript.jsonl"), "{\"role\":\"user\"}\n").unwrap();
    fs::write(dir.join("rejoin/conversation.db"), "sqlite-bytes").unwrap();
    fs::write(brain.join("note.md"), "brain-bytes").unwrap();
    dir
}

enum RunEnding {
    Running,
    Parked,
    Completed,
    Stopped,
}

fn append_run(
    store: &mut Store,
    run_id: &str,
    checkpoints: &[Value],
    result_transcript: Option<Value>,
    ending: RunEnding,
) {
    let manifest = json!({"engine": env!("CARGO_PKG_VERSION"), "files": {}});
    store.create_run(run_id, "feat", "self", &manifest).unwrap();
    let mut events = Vec::new();
    events.push((
        EventType::RunStarted,
        json!({"feature": "feat", "manifest": manifest}),
    ));
    events.push((EventType::PhaseEntered, json!({"phase": "implement"})));
    events.push((
        EventType::EffectRequested,
        json!({"effect_id": "eff1", "seat": "implement", "phase": "implement"}),
    ));
    events.push((
        EventType::EffectStarted,
        json!({"effect_id": "eff1", "attempt_id": "att1"}),
    ));
    for checkpoint in checkpoints {
        events.push((
            EventType::EffectCheckpointed,
            json!({"effect_id": "eff1", "attempt_id": "att1", "checkpoint": checkpoint}),
        ));
    }
    if let Some(transcript) = result_transcript {
        events.push((
            EventType::EffectSucceeded,
            json!({
                "effect_id": "eff1",
                "attempt_id": "att1",
                "result": {"result": "complete", "transcript": transcript}
            }),
        ));
    }
    match ending {
        RunEnding::Running => {}
        RunEnding::Parked => {
            events.push((
                EventType::EffectFailed,
                json!({"effect_id": "eff1", "attempt_id": "att1", "reason": "exhausted"}),
            ));
            events.push((
                EventType::RunParked,
                json!({"reason": "waiting", "phase": "implement"}),
            ));
        }
        RunEnding::Completed => {
            events.push((EventType::RunCompleted, json!({"outcome": "shipped"})));
        }
        RunEnding::Stopped => {
            events.push((EventType::RunStopped, json!({"reason": "operator stop"})));
        }
    }
    for (event_type, payload) in events {
        store
            .append_next(run_id, event_type, payload, None, None)
            .unwrap();
    }
}

fn dsh_ref(home: &Path, entry: &str) -> Value {
    let dsh_home = state_dir(home).join(DSH_HOMES_DIR).join(entry);
    json!({
        "kind": "dsh-session",
        "locator": "sessions/brokkr/seat-1",
        "home": dsh_home.to_str().unwrap()
    })
}

fn agy_ref(home: &Path, uuid: &str) -> Value {
    let agy_root = state_dir(home).join(AGY_CONVERSATIONS_DIR);
    json!({
        "kind": "agy-conversation",
        "locator": uuid,
        "home": agy_root.to_str().unwrap()
    })
}

struct CrossJournalFixture {
    real_home: PathBuf,
    link_home: PathBuf,
    empty_home: PathBuf,
    kept_paths: [PathBuf; 4],
    done_paths: [PathBuf; 4],
    journals: [JournalSource; 2],
}

fn seed_cross_journal_fixture(root: &Path) -> CrossJournalFixture {
    let real_home = root.join("real-home");
    let link_home = root.join("link-home");
    let foreign_dsh = root.join("foreign-dsh");
    let empty_home = root.join("empty-home");
    fs::create_dir_all(&real_home).unwrap();
    fs::create_dir_all(&foreign_dsh).unwrap();
    fs::create_dir_all(&empty_home).unwrap();
    symlink(&real_home, &link_home).unwrap();

    let kept_paths = [
        make_dsh_home(&real_home, "engine-home-live"),
        make_dsh_home(&real_home, "engine-home-parked"),
        make_dsh_home(&real_home, "engine-home-shared"),
        make_agy_conv(&real_home, UUID_1),
    ];
    let done_paths = [
        make_dsh_home(&real_home, "engine-home-done"),
        make_agy_conv(&real_home, UUID_2),
        make_agy_conv(&real_home, UUID_3),
        make_agy_conv(&real_home, UUID_4),
    ];

    let db_a = root.join("a.db");
    let db_b = root.join("b.db");
    let mut store_a = Store::open(&db_a).unwrap();
    let mut store_b = Store::open(&db_b).unwrap();

    append_run(
        &mut store_a,
        "run-live",
        &[
            json!({"step": "seat-turn", "transcript": dsh_ref(&real_home, "engine-home-live")}),
            json!({"step": "seat-turn", "root_session": {"kind": "agy-conversation", "id": UUID_1, "harness_version": "0.1.0", "persistent": true}}),
            json!({"step": "seat-turn", "root_session": {"kind": "agy-conversation", "id": "not-a-uuid", "harness_version": "0.1.0", "persistent": true}}),
            json!({"step": "seat-turn", "root_session": {"kind": "claude-session", "id": "abc123", "harness_version": "1.0.0", "persistent": true}}),
            json!({"step": "seat-turn", "transcript": {"kind": "claude-session", "locator": "abc", "home": "/tmp/claude"}}),
            json!({"step": "seat-turn", "transcript": {"kind": "dsh-session", "locator": "s", "home": "/tmp/other-dsh/engine-home-x"}}),
            json!({"step": "seat-turn", "transcript": {"kind": "dsh-session", "locator": "s", "home": foreign_dsh.join("engine-home-foreign").to_str().unwrap()}}),
            json!({"step": "seat-turn", "transcript": {"kind": "agy-conversation", "locator": UUID_5, "home": "/tmp/other-agy"}}),
        ],
        None,
        RunEnding::Running,
    );
    append_run(
        &mut store_a,
        "run-parked",
        &[json!({"step": "seat-turn", "transcript": dsh_ref(&real_home, "engine-home-parked")})],
        None,
        RunEnding::Parked,
    );
    append_run(
        &mut store_a,
        "run-done",
        &[
            json!({"step": "seat-turn", "transcript": dsh_ref(&link_home, "engine-home-done")}),
            json!({"step": "seat-turn", "transcript": dsh_ref(&real_home, "engine-home-shared")}),
            json!({"step": "seat-turn", "result": {"transcript": agy_ref(&real_home, UUID_3)}}),
        ],
        None,
        RunEnding::Completed,
    );
    append_run(
        &mut store_a,
        "run-stopped",
        &[json!({"step": "seat-turn", "transcript": agy_ref(&link_home, UUID_2)})],
        Some(agy_ref(&real_home, UUID_4)),
        RunEnding::Stopped,
    );
    append_run(
        &mut store_b,
        "run-b-live",
        &[json!({"step": "seat-turn", "transcript": dsh_ref(&real_home, "engine-home-shared")})],
        None,
        RunEnding::Running,
    );
    CrossJournalFixture {
        real_home,
        link_home,
        empty_home,
        kept_paths,
        done_paths,
        journals: [
            JournalSource {
                path: db_a,
                required: true,
            },
            JournalSource {
                path: db_b,
                required: true,
            },
        ],
    }
}

#[test]
fn live_terminal_and_cross_journal_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = seed_cross_journal_fixture(tmp.path());
    let (real_home, link_home, empty_home, journals) =
        (&fx.real_home, &fx.link_home, &fx.empty_home, &fx.journals);
    let [dsh_live, dsh_parked, dsh_shared, agy_live] = &fx.kept_paths;
    let [dsh_done, agy_done, agy_nested, agy_result] = &fx.done_paths;

    // Scanning against a home whose kept roots do not yet exist yields an empty report.
    let absent_home_dry = reap(&ReapOptions {
        home: empty_home,
        journals,
        dry_run: true,
        include_orphans: false,
        now: NOW,
    })
    .unwrap();
    assert!(absent_home_dry.removed.is_empty() && absent_home_dry.kept.is_empty());

    // Symlinked $HOME matches both raw and canonical journal paths identically.
    let link_dry = reap(&ReapOptions {
        home: link_home,
        journals,
        dry_run: true,
        include_orphans: false,
        now: NOW,
    })
    .unwrap();
    assert_eq!(link_dry.removed.len(), 4);
    assert_eq!(link_dry.kept.len(), 4);

    let dry = reap(&ReapOptions {
        home: real_home,
        journals,
        dry_run: true,
        include_orphans: false,
        now: NOW,
    })
    .unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.journals_scanned, 2);
    assert!(dry.failed.is_empty());
    assert_eq!(dry.removed.len(), 4);
    assert_eq!(dry.kept.len(), 4);
    assert!(dry.freed_bytes() > 0);
    assert!(dsh_done.exists() && agy_done.exists() && agy_nested.exists() && agy_result.exists());
    assert_eq!(
        read_tombstone(
            &state_dir(real_home),
            KeptKind::DshSession,
            "engine-home-done"
        ),
        None
    );

    let real = reap(&ReapOptions {
        home: real_home,
        journals,
        dry_run: false,
        include_orphans: false,
        now: NOW,
    })
    .unwrap();
    assert!(!real.dry_run);
    assert!(real.failed.is_empty());
    assert_eq!(real.removed.len(), 4);
    assert_eq!(real.kept.len(), 4);

    assert!(dsh_live.exists() && dsh_parked.exists() && dsh_shared.exists() && agy_live.exists());
    assert!(
        !dsh_done.exists() && !agy_done.exists() && !agy_nested.exists() && !agy_result.exists()
    );

    let shared_kept = real
        .kept
        .iter()
        .find(|k| k.entry == "engine-home-shared")
        .unwrap();
    assert_eq!(
        shared_kept.reason,
        KeptReason::LiveRuns(vec!["run-b-live".to_string()])
    );
    assert_eq!(
        shared_kept.reason.to_string(),
        "referenced by live run(s): run-b-live"
    );

    let done_removed = real
        .removed
        .iter()
        .find(|r| r.entry == "engine-home-done")
        .unwrap();
    assert_eq!(
        done_removed.reason,
        RemovalReason::TerminalRuns(vec!["run-done".to_string()])
    );
    assert_reaped_tombstones(real_home, dsh_done);
}

fn assert_reaped_tombstones(real_home: &Path, dsh_done: &Path) {
    assert_eq!(
        tombstone_for_reference(
            KeptKind::DshSession,
            dsh_done.to_str().unwrap(),
            "sessions/brokkr/seat-1"
        ),
        Some(ReapedRecord {
            format: REAPED_SESSION_FORMAT.to_string(),
            kind: KeptKind::DshSession,
            entry: "engine-home-done".to_string(),
            reaped_at: NOW.to_string(),
        })
    );
    assert_eq!(
        tombstone_for_reference(
            KeptKind::AgyConversation,
            state_dir(real_home)
                .join(AGY_CONVERSATIONS_DIR)
                .to_str()
                .unwrap(),
            UUID_2
        ),
        Some(ReapedRecord {
            format: REAPED_SESSION_FORMAT.to_string(),
            kind: KeptKind::AgyConversation,
            entry: UUID_2.to_string(),
            reaped_at: NOW.to_string(),
        })
    );
}

#[test]
fn orphans_require_explicit_flag_and_unexpected_entries_stay() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let dsh_orphan = make_dsh_home(&home, "engine-home-orphan1");
    let agy_orphan = make_agy_conv(&home, UUID_1);

    let dsh_root = state_dir(&home).join(DSH_HOMES_DIR);
    let agy_root = state_dir(&home).join(AGY_CONVERSATIONS_DIR);
    let dsh_other_dir = dsh_root.join("other-dir");
    let dsh_empty_suffix = dsh_root.join("engine-home-");
    let dsh_file = dsh_root.join("engine-home-file");
    let dsh_link = dsh_root.join("engine-home-link");
    fs::create_dir_all(&dsh_other_dir).unwrap();
    fs::create_dir_all(&dsh_empty_suffix).unwrap();
    fs::write(&dsh_file, "not a dir").unwrap();
    symlink(&dsh_other_dir, &dsh_link).unwrap();

    let agy_bad_name = agy_root.join("not-a-uuid");
    let agy_file = agy_root.join(UUID_2);
    let agy_link = agy_root.join(UUID_3);
    fs::create_dir_all(&agy_bad_name).unwrap();
    fs::write(&agy_file, "not a dir").unwrap();
    symlink(&agy_bad_name, &agy_link).unwrap();

    let db = tmp.path().join("empty.db");
    Store::open(&db).unwrap();
    let journals = [JournalSource {
        path: db,
        required: true,
    }];

    let without = reap(&ReapOptions {
        home: &home,
        journals: &journals,
        dry_run: false,
        include_orphans: false,
        now: NOW,
    })
    .unwrap();
    assert!(without.removed.is_empty());
    assert!(without.failed.is_empty());
    assert!(dsh_orphan.exists() && agy_orphan.exists());
    let orphan_entries: Vec<&str> = without
        .kept
        .iter()
        .filter(|k| k.reason == KeptReason::Orphan)
        .map(|k| k.entry.as_str())
        .collect();
    assert_eq!(orphan_entries, vec!["engine-home-orphan1", UUID_1]);

    let with_orphans = reap(&ReapOptions {
        home: &home,
        journals: &journals,
        dry_run: false,
        include_orphans: true,
        now: NOW,
    })
    .unwrap();
    assert!(with_orphans.failed.is_empty());
    assert_eq!(with_orphans.removed.len(), 2);
    assert!(with_orphans
        .removed
        .iter()
        .all(|r| r.reason == RemovalReason::Orphan));
    assert!(!dsh_orphan.exists());
    assert!(!agy_orphan.exists());
    assert_eq!(with_orphans.kept.len(), 7);
    assert!(with_orphans
        .kept
        .iter()
        .all(|k| k.reason == KeptReason::UnexpectedEntry));
    assert!(dsh_other_dir.exists() && dsh_empty_suffix.exists() && dsh_file.exists());
    assert!(dsh_link.symlink_metadata().is_ok());
    assert!(agy_bad_name.exists() && agy_file.exists() && agy_link.symlink_metadata().is_ok());
}

#[test]
fn locked_agy_conversation_is_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let locked_dir = make_agy_conv(&home, UUID_1);
    let unlocked_dir = make_agy_conv(&home, UUID_2);
    let bad_lock_dir = make_agy_conv(&home, UUID_3);
    let symlink_lock_dir = make_agy_conv(&home, UUID_4);

    let lock_path = locked_dir.join(".rejoin.lock");
    fs::write(&lock_path, "").unwrap();
    let held_fd = openat(
        CWD,
        &lock_path,
        OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    flock(&held_fd, FlockOperation::NonBlockingLockExclusive).unwrap();

    fs::write(unlocked_dir.join(".rejoin.lock"), "").unwrap();
    fs::create_dir(bad_lock_dir.join(".rejoin.lock")).unwrap();
    symlink(
        unlocked_dir.join(".rejoin.lock"),
        symlink_lock_dir.join(".rejoin.lock"),
    )
    .unwrap();

    let report = reap(&ReapOptions {
        home: &home,
        journals: &[],
        dry_run: false,
        include_orphans: true,
        now: NOW,
    })
    .unwrap();

    assert!(locked_dir.exists());
    assert!(!unlocked_dir.exists());
    assert!(bad_lock_dir.exists());
    assert!(symlink_lock_dir.exists());
    assert_eq!(report.removed.len(), 1);
    assert_eq!(report.removed[0].entry, UUID_2);
    assert_eq!(report.kept.len(), 1);
    assert_eq!(report.kept[0].entry, UUID_1);
    assert_eq!(report.kept[0].reason, KeptReason::LockHeld);
    assert_eq!(report.failed.len(), 2);

    flock(&held_fd, FlockOperation::Unlock).unwrap();
    drop(held_fd);
    let second = reap(&ReapOptions {
        home: &home,
        journals: &[],
        dry_run: false,
        include_orphans: true,
        now: NOW,
    })
    .unwrap();
    assert!(!locked_dir.exists());
    assert_eq!(second.removed.len(), 1);
    assert_eq!(second.removed[0].entry, UUID_1);
}

fn reap_one(home: &Path, path: PathBuf, required: bool) -> Result<super::ReapReport, ReapError> {
    reap(&ReapOptions {
        home,
        journals: &[JournalSource { path, required }],
        dry_run: false,
        include_orphans: false,
        now: NOW,
    })
}

#[test]
fn fail_closed_journal_and_root_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();

    let ok = reap_one(&home, tmp.path().join("absent.db"), false).unwrap();
    assert_eq!(ok.journals_scanned, 0);
    assert!(ok.removed.is_empty() && ok.kept.is_empty() && ok.failed.is_empty());

    let err = reap_one(&home, tmp.path().join("missing.db"), true).unwrap_err();
    assert!(matches!(err, ReapError::MissingJournal(_)));

    let blocker = tmp.path().join("blocker");
    fs::write(&blocker, "x").unwrap();
    let err = reap_one(&home, blocker.join("forge.db"), false).unwrap_err();
    assert!(matches!(err, ReapError::JournalStat { .. }));

    let corrupt = tmp.path().join("corrupt.db");
    fs::write(&corrupt, "not sqlite").unwrap();
    let err = reap_one(&home, corrupt, true).unwrap_err();
    assert!(matches!(err, ReapError::Journal { .. }));

    let broken_db = tmp.path().join("broken.db");
    {
        let mut store = Store::open(&broken_db).unwrap();
        append_run(&mut store, "r-broken", &[], None, RunEnding::Completed);
        drop(store);
        brokkr_store::test_support::damaged::replace_envelope(
            &broken_db,
            "r-broken",
            1,
            "{\"tampered\":true}",
        );
    }
    assert!(matches!(
        reap_one(&home, broken_db, true).unwrap_err(),
        ReapError::RunLoad { .. }
    ));

    let unfoldable_db = tmp.path().join("unfoldable.db");
    {
        let mut store = Store::open(&unfoldable_db).unwrap();
        store
            .create_run("r-badfold", "feat", "self", &json!({"files": {}}))
            .unwrap();
        store
            .append_next(
                "r-badfold",
                EventType::RunCompleted,
                json!({"outcome": "shipped"}),
                None,
                None,
            )
            .unwrap();
    }
    assert!(matches!(
        reap_one(&home, unfoldable_db, true).unwrap_err(),
        ReapError::RunFold { .. }
    ));

    let real_target = tmp.path().join("target-dir");
    fs::create_dir_all(&real_target).unwrap();
    fs::create_dir_all(state_dir(&home)).unwrap();
    let dsh_root = state_dir(&home).join(DSH_HOMES_DIR);
    symlink(&real_target, &dsh_root).unwrap();
    let opts = ReapOptions {
        home: &home,
        journals: &[],
        dry_run: false,
        include_orphans: false,
        now: NOW,
    };
    assert!(matches!(reap(&opts).unwrap_err(), ReapError::UnsafeRoot(_)));
    fs::remove_file(&dsh_root).unwrap();

    fs::create_dir_all(&dsh_root).unwrap();
    fs::set_permissions(&dsh_root, fs::Permissions::from_mode(0o000)).unwrap();
    let root_io = reap(&opts);
    fs::set_permissions(&dsh_root, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(root_io, Err(ReapError::RootIo { .. })));
}

#[test]
fn closure_seams_and_report_formatting() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    make_dsh_home(&home, "engine-home-a");
    make_dsh_home(&home, "engine-home-b");
    make_dsh_home(&home, "engine-home-c");

    let dry = reap_with(
        &ReapOptions {
            home: &home,
            journals: &[],
            dry_run: true,
            include_orphans: true,
            now: NOW,
        },
        |path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            match name {
                "engine-home-a" => Ok(Some(Counted {
                    bytes: 42,
                    unreadable: Some(path.join("secret")),
                })),
                "engine-home-b" => Ok(None),
                _ => Err(TreeError::Replaced {
                    path: path.to_path_buf(),
                }),
            }
        },
        |_| unreachable!(),
        |_, _, _, _| unreachable!(),
    )
    .unwrap();
    assert_eq!(dry.freed_bytes(), 42);
    let lines = dry.lines_with(|s| s.to_string());
    assert!(lines.contains("would remove"));
    assert!(lines.contains("at least 42 bytes"));
    assert!(lines.contains("it is already gone"));
    assert!(lines.contains("failed"));
    assert!(lines.contains("would free at least 42 bytes"));

    let real = reap_with(
        &ReapOptions {
            home: &home,
            journals: &[],
            dry_run: false,
            include_orphans: true,
            now: NOW,
        },
        |_| unreachable!(),
        |path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            match name {
                "engine-home-a" => Ok(Some(100)),
                "engine-home-b" => Ok(None),
                _ => Err(TreeError::Replaced {
                    path: path.to_path_buf(),
                }),
            }
        },
        |_, _, entry, _| {
            if entry == "engine-home-a" {
                Err(io::Error::other("disk full"))
            } else {
                Ok(())
            }
        },
    )
    .unwrap();
    assert_eq!(real.removed.len(), 2);
    assert_eq!(real.failed.len(), 2);
    let lines = real.lines_with(|s| s.to_string());
    assert!(lines.contains("removed"));
    assert!(lines.contains("100 bytes"));
    assert!(lines.contains("it was already gone"));
    assert!(lines.contains("could not record reaped-session tombstone: disk full"));
    assert!(lines.contains("freed 100 bytes (scanned 0 journal(s))"));

    assert_reason_display_and_kept_lines(&home);
}

fn assert_reason_display_and_kept_lines(home: &Path) {
    assert_eq!(
        RemovalReason::TerminalRuns(vec!["r1".into(), "r2".into()]).to_string(),
        "referenced only by ended run(s): r1, r2"
    );
    assert_eq!(
        KeptReason::Orphan.to_string(),
        "no known journal names this session; pass --orphans to remove"
    );
    assert_eq!(
        KeptReason::LockHeld.to_string(),
        "another turn holds the conversation lock"
    );
    assert_eq!(
        KeptReason::UnexpectedEntry.to_string(),
        "not an engine-owned kept session directory"
    );
    let kept_only = reap(&ReapOptions {
        home,
        journals: &[],
        dry_run: true,
        include_orphans: false,
        now: NOW,
    })
    .unwrap();
    let kept_lines = kept_only.lines_with(|s| s.to_string());
    assert!(kept_lines.contains("reap-sessions: kept "), "{kept_lines}");
    assert!(
        kept_lines.contains("pass --orphans to remove"),
        "{kept_lines}"
    );
}

#[test]
fn tombstone_validation_and_rejection_edges() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    fs::create_dir_all(&state).unwrap();

    assert!(!KeptKind::DshSession.is_valid_entry("engine-home-a/b"));
    assert!(!KeptKind::DshSession.is_valid_entry("engine-home-a\0b"));

    write_tombstone(&state, KeptKind::DshSession, "engine-home-1", NOW).unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-1").is_some());
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-missing").is_none());

    assert!(
        tombstone_for_reference(KeptKind::DshSession, "/tmp/dsh-homes/not-engine", "s").is_none()
    );
    assert!(
        tombstone_for_reference(KeptKind::DshSession, "/tmp/other/engine-home-1", "s").is_none()
    );
    assert!(
        tombstone_for_reference(KeptKind::AgyConversation, "/tmp/agy-conversations", "bad")
            .is_none()
    );
    assert!(tombstone_for_reference(KeptKind::AgyConversation, "/tmp/other", UUID_1).is_none());

    let kind_dir = state.join(REAPED_SESSIONS_DIR).join(DSH_HOMES_DIR);
    fs::write(kind_dir.join("engine-home-big.json"), vec![b'a'; 5000]).unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-big").is_none());

    fs::write(kind_dir.join("engine-home-bad.json"), "{").unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-bad").is_none());

    fs::write(
        kind_dir.join("engine-home-extra.json"),
        json!({"format": REAPED_SESSION_FORMAT, "kind": "dsh-session", "entry": "engine-home-extra", "reaped_at": NOW, "extra": 1}).to_string(),
    )
    .unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-extra").is_none());

    fs::write(
        kind_dir.join("engine-home-fmt.json"),
        json!({"format": "wrong", "kind": "dsh-session", "entry": "engine-home-fmt", "reaped_at": NOW}).to_string(),
    )
    .unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-fmt").is_none());

    fs::write(
        kind_dir.join("engine-home-kind.json"),
        json!({"format": REAPED_SESSION_FORMAT, "kind": "agy-conversation", "entry": "engine-home-kind", "reaped_at": NOW}).to_string(),
    )
    .unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-kind").is_none());

    fs::write(
        kind_dir.join("engine-home-entry.json"),
        json!({"format": REAPED_SESSION_FORMAT, "kind": "dsh-session", "entry": "engine-home-other", "reaped_at": NOW}).to_string(),
    )
    .unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-entry").is_none());

    fs::write(
        kind_dir.join("engine-home-emptyts.json"),
        json!({"format": REAPED_SESSION_FORMAT, "kind": "dsh-session", "entry": "engine-home-emptyts", "reaped_at": ""}).to_string(),
    )
    .unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-emptyts").is_none());

    fs::create_dir(kind_dir.join("engine-home-dir.json")).unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-dir").is_none());

    symlink(
        kind_dir.join("engine-home-1.json"),
        kind_dir.join("engine-home-link.json"),
    )
    .unwrap();
    assert!(read_tombstone(&state, KeptKind::DshSession, "engine-home-link").is_none());

    assert!(write_tombstone(
        &tmp.path().join("nope"),
        KeptKind::DshSession,
        "engine-home-1",
        NOW
    )
    .is_err());
    let blocked = tmp.path().join("blocked");
    fs::create_dir_all(&blocked).unwrap();
    fs::write(blocked.join(REAPED_SESSIONS_DIR), "file").unwrap();
    assert!(write_tombstone(&blocked, KeptKind::DshSession, "engine-home-1", NOW).is_err());

    let ro_state = tmp.path().join("ro-state");
    fs::create_dir_all(&ro_state).unwrap();
    fs::set_permissions(&ro_state, fs::Permissions::from_mode(0o555)).unwrap();
    let ro_err = write_tombstone(&ro_state, KeptKind::DshSession, "engine-home-1", NOW);
    fs::set_permissions(&ro_state, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(ro_err.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
}
