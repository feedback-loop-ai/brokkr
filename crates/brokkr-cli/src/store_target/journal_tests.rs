use brokkr_core::envelope::EventType;
use brokkr_store::ports::NewEvent;
use brokkr_store_pg::test_support::MockPgServer;
use serde_json::json;

use super::{
    open_port_journal, open_port_journal_store, resolve_run_backend, resolve_run_in_journal,
    PortTarget, RunBackend,
};

fn sample_manifest(feature: &str) -> serde_json::Value {
    json!({
        "engine": env!("CARGO_PKG_VERSION"),
        "feature": feature,
        "recipe": "test",
        "bundle_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
    })
}

#[test]
fn resolve_run_backend_routes_none_sqlite_fs_and_postgres() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("a.db");
    let fs_dir = dir.path().join("fs-root");
    let fs_spec = format!("fs:{}", fs_dir.display());
    let sql_spec = format!("sqlite:{}", db.display());

    assert!(matches!(
        resolve_run_backend(dir.path(), None, None, false, None).unwrap(),
        RunBackend::Sqlite(None)
    ));
    assert!(matches!(
        resolve_run_backend(dir.path(), Some(&sql_spec), None, false, None).unwrap(),
        RunBackend::Sqlite(Some(ref p)) if p == &db
    ));
    assert!(matches!(
        resolve_run_backend(dir.path(), Some(&fs_spec), None, false, None).unwrap(),
        RunBackend::Port(PortTarget::Fs(ref p)) if p == &fs_dir
    ));
    assert!(matches!(
        resolve_run_backend(
            dir.path(),
            Some("postgres://user@127.0.0.1:5432/brokkr"),
            None,
            false,
            None,
        )
        .unwrap(),
        RunBackend::Port(PortTarget::Postgres(_))
    ));
    assert!(resolve_run_backend(dir.path(), Some(&fs_spec), Some(db), false, None).is_err());
}

#[test]
fn open_port_journal_and_store_cover_fs_postgres_and_selectors() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-store");
    let target = PortTarget::Fs(fs_root.clone());

    let (journal, local) = open_port_journal(&target).unwrap();
    let canonical = std::fs::canonicalize(&fs_root).unwrap();
    assert_eq!(local.as_deref(), Some(canonical.as_path()));
    let mut slashed = fs_root.as_os_str().to_os_string();
    slashed.push("/");
    let (_, local_slashed) = open_port_journal(&PortTarget::Fs(slashed.into())).unwrap();
    assert_eq!(local_slashed.as_deref(), Some(canonical.as_path()));
    let _ = open_port_journal_store(&target).unwrap();

    // Selector resolution against empty, exact, unique prefix, ambiguous, missing, and latest.
    assert_eq!(
        crate::selector::refusal_kind(&resolve_run_in_journal(&journal, "").unwrap_err()),
        Some(crate::selector::Refusal::Blank)
    );
    assert_eq!(
        crate::selector::refusal_kind(&resolve_run_in_journal(&journal, "latest").unwrap_err()),
        Some(crate::selector::Refusal::Empty)
    );
    assert_eq!(
        crate::selector::refusal_kind(&resolve_run_in_journal(&journal, "missing").unwrap_err()),
        Some(crate::selector::Refusal::Missing)
    );

    for (id, ts) in [
        ("run-alpha-1", "2026-12-06T00:00:01Z"),
        ("run-alpha-2", "2026-12-06T00:00:02Z"),
    ] {
        let m = sample_manifest(id);
        journal
            .start_run(
                id,
                &m,
                NewEvent {
                    event_type: EventType::RunStarted,
                    payload: json!({"feature": id, "manifest": m}),
                    causation_id: None,
                    attempt_id: None,
                    ts,
                },
            )
            .unwrap();
    }
    assert_eq!(
        resolve_run_in_journal(&journal, "latest").unwrap(),
        "run-alpha-2"
    );
    assert_eq!(
        resolve_run_in_journal(&journal, "run-alpha-1").unwrap(),
        "run-alpha-1"
    );
    assert_eq!(
        resolve_run_in_journal(&journal, "run-alpha-2").unwrap(),
        "run-alpha-2"
    );
    assert!(resolve_run_in_journal(&journal, "run-alpha-").is_err());

    // Add a uniquely prefixed run id.
    let m3 = sample_manifest("beta");
    journal
        .start_run(
            "beta-unique-9",
            &m3,
            NewEvent {
                event_type: EventType::RunStarted,
                payload: json!({"feature": "beta", "manifest": m3}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:03Z",
            },
        )
        .unwrap();
    assert_eq!(
        resolve_run_in_journal(&journal, "beta-").unwrap(),
        "beta-unique-9"
    );

    // Postgres open_port_journal & open_port_journal_store via MockPgServer + error mapping.
    let srv = MockPgServer::start();
    let pg_target = PortTarget::Postgres(srv.config());
    let (_pg_j, pg_local) = open_port_journal(&pg_target).unwrap();
    assert_eq!(pg_local, None);
    let _pg_j2 = open_port_journal_store(&pg_target).unwrap();

    let dead_cfg = brokkr_store_pg::PgConfig::parse("postgres://u@127.0.0.1:1/db").unwrap();
    assert!(open_port_journal_store(&PortTarget::Postgres(dead_cfg)).is_err());
}

#[test]
fn port_target_display_flag_falls_back_when_root_does_not_exist() {
    let missing = std::path::PathBuf::from("/tmp/brokkr-nonexistent-display-flag-test");
    let flag = PortTarget::Fs(missing.clone()).display_flag();
    assert!(flag.starts_with("fs:"), "got {flag}");
    assert!(
        flag.contains("brokkr-nonexistent-display-flag-test"),
        "got {flag}"
    );
}

#[test]
fn port_target_postgres_display_flag_strips_password_without_placeholder() {
    let cfg =
        brokkr_store_pg::PgConfig::parse("postgres://alice:s3cr3t@db.example:5432/brokkr").unwrap();
    let flag = PortTarget::Postgres(cfg).display_flag();
    assert!(!flag.contains("s3cr3t"), "password leaked: {flag}");
    assert!(!flag.contains("***"), "placeholder leaked: {flag}");
    assert_eq!(flag, "postgres://alice@db.example:5432/brokkr");
}
