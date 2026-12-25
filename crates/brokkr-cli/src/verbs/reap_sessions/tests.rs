use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use brokkr_core::envelope::EventType;
use brokkr_runtime::reap_sessions::{AGY_CONVERSATIONS_DIR, DSH_HOMES_DIR};
use brokkr_store::Store;
use brokkr_view::transcript::{LegacyProvenance, Unavailable};
use clap::Parser;
use serde_json::{json, Value};

use super::{run, run_in, ReapSessionsArgs};
use crate::tests::env_guard::EnvGuard;
use crate::{local_transcript, tui, ui, Cli, Cmd, Exit, GroupedCmd};

const AGY_UUID: &str = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
const NOW: &str = "2026-12-25T21:00:00Z";

fn state_dir(home: &Path) -> PathBuf {
    home.join(".local/state/brokkr")
}

fn create_dsh_session(home: &Path, entry: &str) -> (PathBuf, brokkr_view::Transcript) {
    let dsh_home = state_dir(home).join(DSH_HOMES_DIR).join(entry);
    let session = dsh_home.join("sessions/brokkr/seat-1/proj/sess");
    fs::create_dir_all(&session).unwrap();
    fs::write(
        session.join("session.jsonl"),
        concat!(
            "{\"type\":\"session\",\"version\":3,\"timestamp\":\"2026-12-25T20:00:00Z\"}\n",
            "{\"type\":\"message\",\"role\":\"assistant\",\"timestamp\":\"2026-12-25T20:00:01Z\",\"content\":[{\"type\":\"text\",\"text\":\"hello from dsh\"}]}\n"
        ),
    )
    .unwrap();
    let reference = brokkr_view::Transcript {
        kind: "dsh-session".to_string(),
        locator: "sessions/brokkr/seat-1".to_string(),
        home: dsh_home.to_str().unwrap().to_string(),
    };
    (dsh_home, reference)
}

fn create_agy_session(home: &Path, uuid: &str) -> (PathBuf, brokkr_view::Transcript) {
    let agy_root = state_dir(home).join(AGY_CONVERSATIONS_DIR);
    let conv_dir = agy_root.join(uuid);
    fs::create_dir_all(conv_dir.join("rejoin/brain")).unwrap();
    fs::write(
        conv_dir.join("transcript.jsonl"),
        "{\"type\":\"assistant\",\"timestamp\":\"2026-12-25T20:00:01Z\",\"content\":\"hello from agy\"}\n",
    )
    .unwrap();
    fs::write(conv_dir.join("rejoin/conversation.db"), "db").unwrap();
    let reference = brokkr_view::Transcript {
        kind: "agy-conversation".to_string(),
        locator: uuid.to_string(),
        home: agy_root.to_str().unwrap().to_string(),
    };
    (conv_dir, reference)
}

fn write_terminal_run(db: &Path, run_id: &str, reference: &brokkr_view::Transcript) {
    let mut store = Store::open(db).unwrap();
    let manifest = json!({"engine": env!("CARGO_PKG_VERSION"), "files": {}});
    store.create_run(run_id, "feat", "self", &manifest).unwrap();
    for (event_type, payload) in [
        (
            EventType::RunStarted,
            json!({"feature": "feat", "manifest": manifest}),
        ),
        (EventType::PhaseEntered, json!({"phase": "implement"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "implement", "phase": "implement"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
        ),
        (
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "eff1",
                "attempt_id": "att1",
                "checkpoint": {"step": "session-finished", "transcript": reference}
            }),
        ),
        (EventType::RunCompleted, json!({"outcome": "shipped"})),
    ] {
        store
            .append_next(run_id, event_type, payload, None, None)
            .unwrap();
    }
}

#[test]
fn parses_system_reap_sessions_cli_args() {
    let parsed = Cli::try_parse_from([
        "brokkr",
        "system",
        "reap-sessions",
        "--dry-run",
        "--orphans",
        "--json",
        "--db",
        "/tmp/a.db",
        "--db",
        "/tmp/b.db",
    ])
    .unwrap();
    let Cmd::Grouped(GroupedCmd::ReapSessions(args)) = parsed.command else {
        panic!("expected GroupedCmd::ReapSessions");
    };
    assert!(args.dry);
    assert!(args.orphans);
    assert!(args.json);
    assert_eq!(
        args.db,
        vec![PathBuf::from("/tmp/a.db"), PathBuf::from("/tmp/b.db")]
    );
}

#[test]
fn dry_run_and_reap_report_json_and_text() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let db = tmp.path().join("forge.db");
    let (dsh_dir, dsh_ref) = create_dsh_session(&home, "engine-home-cli1");
    write_terminal_run(&db, "run-cli-1", &dsh_ref);

    // Dry-run JSON with duplicate --db entries deduplicated.
    let mut out = Vec::new();
    let code = run_in(
        tmp.path(),
        ReapSessionsArgs {
            dry: true,
            orphans: false,
            json: true,
            realms: None,
            db: vec![db.clone(), db.clone()],
        },
        &home,
        NOW,
        &mut out,
    )
    .unwrap();
    assert_eq!(code, ExitCode::from(Exit::Completed));
    let doc: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(doc["dry_run"], json!(true));
    assert_eq!(doc["journals_scanned"], json!(1));
    assert_eq!(doc["removed"].as_array().unwrap().len(), 1);
    assert!(dsh_dir.exists());

    // Real reap text output.
    let mut text = Vec::new();
    let code = run_in(
        tmp.path(),
        ReapSessionsArgs {
            dry: false,
            orphans: false,
            json: false,
            realms: None,
            db: vec![db],
        },
        &home,
        NOW,
        &mut text,
    )
    .unwrap();
    assert_eq!(code, ExitCode::from(Exit::Completed));
    let rendered = String::from_utf8(text).unwrap();
    assert!(rendered.contains("reap-sessions: removed "));
    assert!(rendered.contains("referenced only by ended run(s): run-cli-1"));
    assert!(!dsh_dir.exists());
}

#[test]
fn reaped_sessions_show_typed_reaped_notice_across_surfaces() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let db = tmp.path().join("forge.db");

    let (_dsh_dir, dsh_ref) = create_dsh_session(&home, "engine-home-surf");
    let (_agy_dir, agy_ref) = create_agy_session(&home, AGY_UUID);
    write_terminal_run(&db, "run-dsh", &dsh_ref);
    write_terminal_run(&db, "run-agy", &agy_ref);

    // Non-reaped missing session must remain NotFound.
    let missing_ref = brokkr_view::Transcript {
        kind: "dsh-session".to_string(),
        locator: "sessions/brokkr/seat-1".to_string(),
        home: state_dir(&home)
            .join(DSH_HOMES_DIR)
            .join("engine-home-never")
            .to_str()
            .unwrap()
            .to_string(),
    };
    let missing_subject = brokkr_view::Subject {
        run: "run-missing".to_string(),
        key: "eff1".to_string(),
        reference: Some(missing_ref),
        provenance: LegacyProvenance::Absent,
        legacy_id: None,
        tab: 0,
        realm: None,
        working: false,
    };
    let missing_read = local_transcript::read_local(&missing_subject, None);
    assert_eq!(missing_read.unavailable, Some(Unavailable::NotFound));

    // Reap both sessions.
    let mut out = Vec::new();
    let code = run_in(
        tmp.path(),
        ReapSessionsArgs {
            dry: false,
            orphans: false,
            json: false,
            realms: None,
            db: vec![db.clone()],
        },
        &home,
        NOW,
        &mut out,
    )
    .unwrap();
    assert_eq!(code, ExitCode::from(Exit::Completed));

    let expected_notice =
        format!("the kept session files for this transcript were reaped at {NOW}");

    for (run_id, reference) in [("run-dsh", dsh_ref), ("run-agy", agy_ref)] {
        let subject = brokkr_view::Subject {
            run: run_id.to_string(),
            key: "eff1".to_string(),
            reference: Some(reference),
            provenance: LegacyProvenance::Absent,
            legacy_id: None,
            tab: 0,
            realm: None,
            working: false,
        };
        let read = local_transcript::read_local(&subject, None);
        assert_eq!(read.unavailable, Some(Unavailable::Reaped));
        assert_eq!(read.explanation.as_deref(), Some(expected_notice.as_str()));
        assert_eq!(read.notices, vec![expected_notice.clone()]);
        assert_eq!(local_transcript::further_notices(&read).count(), 0);

        // TUI participant refused_lines uses typed `status     reaped`.
        let tui_lines = tui::refused_lines(&read, Unavailable::Reaped);
        let joined: String = tui_lines
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("status     reaped"), "{joined}");
        assert!(joined.contains(&expected_notice), "{joined}");

        // Browser UI presentation & transcript routes.
        let pres = ui::handle(&db, &format!("/api/presentation/{run_id}/eff1"));
        assert_eq!(pres.status, "200 OK");
        let pres_doc: Value = serde_json::from_str(&pres.body).unwrap();
        assert_eq!(pres_doc["admitted"], json!(false));
        assert_eq!(pres_doc["reason"], json!("reaped"));
        assert_eq!(pres_doc["explanation"], json!(expected_notice));

        let tr = ui::handle(&db, &format!("/api/transcript/{run_id}/eff1"));
        assert_eq!(tr.status, "404 Not Found");
        let tr_doc: Value = serde_json::from_str(&tr.body).unwrap();
        assert_eq!(tr_doc["unavailable"], json!("reaped"));
        assert_eq!(tr_doc["notices"], json!([expected_notice]));
    }
}

#[test]
fn workspace_hearths_and_env_home_and_failed_exit_code() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    // Unwritable/non-regular .rejoin.lock triggers Exit::Failed.
    let (agy_dir, _) = create_agy_session(&home, AGY_UUID);
    fs::create_dir(agy_dir.join(".rejoin.lock")).unwrap();

    // Outside any workspace (no `.brokkr/` and no `--db`/`--realms`), the verb
    // fails closed under decision 0083 instead of scanning zero journals.
    let mut err_out = Vec::new();
    let uninit = run_in(
        tmp.path(),
        ReapSessionsArgs {
            dry: true,
            orphans: false,
            json: false,
            realms: None,
            db: Vec::new(),
        },
        &home,
        NOW,
        &mut err_out,
    );
    assert!(
        uninit.unwrap_err().to_string().contains("brokkr init"),
        "expected decision 0083 workspace refusal"
    );

    fs::create_dir_all(tmp.path().join(".brokkr")).unwrap();

    let mut out = Vec::new();
    let code = run_in(
        tmp.path(),
        ReapSessionsArgs {
            dry: false,
            orphans: true,
            json: false,
            realms: None,
            db: Vec::new(),
        },
        &home,
        NOW,
        &mut out,
    )
    .unwrap();
    assert_eq!(code, ExitCode::from(Exit::Failed));

    // Test `run()` with HOME set and HOME unset under EnvGuard.
    let mut env = EnvGuard::lock();
    env.set("HOME", &home);
    let mut out2 = Vec::new();
    let res_set = run(
        tmp.path(),
        ReapSessionsArgs {
            dry: true,
            orphans: false,
            json: false,
            realms: None,
            db: Vec::new(),
        },
        &mut out2,
    );
    env.remove("HOME");
    let mut out3 = Vec::new();
    let res_unset = run(
        tmp.path(),
        ReapSessionsArgs {
            dry: true,
            orphans: false,
            json: false,
            realms: None,
            db: Vec::new(),
        },
        &mut out3,
    );
    drop(env);
    assert_eq!(res_set.unwrap(), ExitCode::from(Exit::Completed));
    assert!(res_unset.unwrap_err().to_string().contains("HOME"));
}
