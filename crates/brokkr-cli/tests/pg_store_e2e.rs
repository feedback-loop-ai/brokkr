//! Live PostgreSQL end-to-end integration test (`#[ignore]`):
//! proves `brokkr journal migrate --to postgres://...` (from monolithic SQLite
//! and from local split `fs:<dir>`), `brokkr journal reindex --store postgres://...`,
//! `brokkr runs --store postgres://...`, `brokkr runs inspect --store postgres://...`,
//! `brokkr doctor --store postgres://...`, and `PGPASSWORD` fallback against a
//! real empty scratch PostgreSQL database named by `BROKKR_TEST_PG_URL`.

use brokkr_core::envelope::EventType;
use brokkr_store::Store;
use brokkr_store_pg::{PgClient, PgConfig};
use serde_json::{json, Value};

use crate::built::brokkr;

const BROKKR_PG_TABLES: [&str; 8] = [
    "brokkr_queue_waits",
    "brokkr_queue_entries",
    "brokkr_provider_cooldowns",
    "brokkr_projected_events",
    "brokkr_projected_runs",
    "brokkr_events",
    "brokkr_runs",
    "brokkr_pg_schema_meta",
];

fn live_pg_url() -> Option<(String, PgConfig)> {
    let url = std::env::var("BROKKR_TEST_PG_URL").ok()?;
    if url.trim().is_empty() {
        return None;
    }
    let cfg = PgConfig::parse(&url).expect("valid BROKKR_TEST_PG_URL");
    Some((url, cfg))
}

/// Refuse to touch a database that already contains any Brokkr tables so this
/// test can never drop an existing journal or coordination queue.
fn assert_empty_scratch_db(cfg: &PgConfig) {
    let mut client = PgClient::connect(cfg).expect("connect live postgres");
    let res = client
        .query(
            "SELECT table_name FROM information_schema.tables \
             WHERE table_schema = current_schema() \
               AND table_name IN ( \
                 'brokkr_runs', 'brokkr_events', \
                 'brokkr_projected_runs', 'brokkr_projected_events', \
                 'brokkr_queue_entries', 'brokkr_queue_waits', \
                 'brokkr_provider_cooldowns', 'brokkr_pg_schema_meta' \
               )",
            &[],
        )
        .expect("check existing brokkr tables");
    assert!(
        res.rows.is_empty(),
        "refusing to run live PostgreSQL test against non-empty schema with existing Brokkr tables; \
         point BROKKR_TEST_PG_URL at an empty scratch database"
    );
}

fn drop_test_created_tables(cfg: &PgConfig) {
    let mut client = PgClient::connect(cfg).expect("connect live postgres for cleanup");
    for table in BROKKR_PG_TABLES {
        let stmt = format!("DROP TABLE IF EXISTS {table}");
        client.query(&stmt, &[]).expect("drop test-created table");
    }
}

struct ScratchDbGuard(PgConfig);

impl Drop for ScratchDbGuard {
    fn drop(&mut self) {
        let _ = std::panic::catch_unwind(|| drop_test_created_tables(&self.0));
    }
}

fn run_brokkr_pg(dir: &std::path::Path, cfg: &PgConfig, args: &[&str]) -> (String, String, bool) {
    let mut cmd = brokkr(args);
    cmd.current_dir(dir);
    if let Some(pw) = cfg.password.as_deref() {
        cmd.env("PGPASSWORD", pw);
    }
    let output = cmd.output().expect("run brokkr binary");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.success(),
    )
}

#[test]
#[ignore = "requires live empty scratch PostgreSQL via BROKKR_TEST_PG_URL"]
fn live_postgres_migrate_reindex_runs_inspect_and_doctor() {
    let Some((_raw_url, cfg)) = live_pg_url() else {
        panic!("set BROKKR_TEST_PG_URL to run this ignored live PostgreSQL test");
    };
    assert_empty_scratch_db(&cfg);
    let _guard = ScratchDbGuard(cfg.clone());
    // Strip embedded password from URL and rely on the CLI's PGPASSWORD fallback.
    let pg_hint_url = cfg.hint_url();

    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("forge.db");
    seed_live_sqlite(&db_path);

    // 1. Migrate SQLite -> PostgreSQL via PGPASSWORD fallback.
    let db_str = db_path.to_string_lossy().into_owned();
    let (stdout, stderr, ok) = run_brokkr_pg(
        tmp.path(),
        &cfg,
        &["journal", "migrate", "--db", &db_str, "--to", &pg_hint_url],
    );
    assert!(ok, "migrate sqlite->pg failed:\n{stdout}\n{stderr}");
    let mig: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(mig["runs"], 1);
    assert_eq!(mig["events"], 2);

    // 2. Non-empty target refused with exact error and zero secret leak.
    let (_, dup_err, ok_dup) = run_brokkr_pg(
        tmp.path(),
        &cfg,
        &["journal", "migrate", "--db", &db_str, "--to", &pg_hint_url],
    );
    assert!(!ok_dup, "second migrate into non-empty PG must fail");
    assert!(
        dup_err.contains("is not empty"),
        "expected PgTargetNotEmpty refusal, got: {dup_err}"
    );
    if let Some(pw) = cfg.password.as_deref() {
        assert!(!dup_err.contains(pw), "stderr leaked PGPASSWORD");
    }

    verify_live_reindex_reads_and_fs_migrate(tmp.path(), &cfg, &db_str, &pg_hint_url);
}

fn verify_live_reindex_reads_and_fs_migrate(
    dir: &std::path::Path,
    cfg: &PgConfig,
    db_str: &str,
    pg_hint_url: &str,
) {
    // 3. Clear projections, verify doctor reports lag with password-free hint, then reindex.
    {
        let mut client = PgClient::connect(cfg).unwrap();
        client
            .query("DELETE FROM brokkr_projected_events", &[])
            .unwrap();
        client
            .query("DELETE FROM brokkr_projected_runs", &[])
            .unwrap();
    }
    let (lag_doc_out, lag_doc_err, lag_doc_ok) =
        run_brokkr_pg(dir, cfg, &["doctor", "--store", pg_hint_url]);
    assert!(
        lag_doc_ok,
        "doctor lag check failed:\n{lag_doc_out}\n{lag_doc_err}"
    );
    assert!(
        lag_doc_out.contains("0 projected runs vs 1 event-log runs"),
        "expected projection lag warning, got:\n{lag_doc_out}"
    );
    assert!(
        lag_doc_out.contains(&format!("brokkr journal reindex --store {pg_hint_url}")),
        "expected password-free reindex hint, got:\n{lag_doc_out}"
    );
    assert!(
        !lag_doc_out.contains(":***@")
            || !lag_doc_out.contains(&format!("--store {}", cfg.redacted_url()))
    );

    let (stdout, stderr, ok) =
        run_brokkr_pg(dir, cfg, &["journal", "reindex", "--store", pg_hint_url]);
    assert!(ok, "reindex pg failed:\n{stdout}\n{stderr}");
    let reidx: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(reidx["runs"], 1);
    assert_eq!(reidx["events"], 2);

    verify_live_read_surfaces_and_fs_migrate(dir, cfg, db_str, pg_hint_url);
}

fn verify_live_read_surfaces_and_fs_migrate(
    dir: &std::path::Path,
    cfg: &PgConfig,
    db_str: &str,
    pg_hint_url: &str,
) {
    // 4. Read surfaces: doctor (healthy), runs, inspect.
    let (doc_out, doc_err, doc_ok) = run_brokkr_pg(dir, cfg, &["doctor", "--store", pg_hint_url]);
    assert!(doc_ok, "doctor pg failed:\n{doc_out}\n{doc_err}");
    assert!(
        doc_out.contains("opens (postgres, 1 runs, 2 events)"),
        "expected verified postgres doctor line, got:\n{doc_out}"
    );
    assert!(
        !doc_out.contains("projected runs vs"),
        "unexpected lag warning after reindex:\n{doc_out}"
    );

    let (runs_out, runs_err, ok) =
        run_brokkr_pg(dir, cfg, &["runs", "--store", pg_hint_url, "--json"]);
    assert!(ok, "runs pg failed:\n{runs_out}\n{runs_err}");
    let runs_val: Value = serde_json::from_str(&runs_out).unwrap();
    assert_eq!(runs_val["count"], 1);
    assert_eq!(runs_val["runs"][0]["run_id"], "live-run-1");

    let (insp_out, insp_err, ok) = run_brokkr_pg(
        dir,
        cfg,
        &[
            "runs",
            "inspect",
            "--store",
            pg_hint_url,
            "--run",
            "live-run",
            "--json",
        ],
    );
    assert!(ok, "inspect pg failed:\n{insp_out}\n{insp_err}");
    let insp_val: Value = serde_json::from_str(&insp_out).unwrap();
    assert_eq!(insp_val["dashboard"]["run_id"], "live-run-1");

    // 5. Migrate SQLite -> fs:<dir> -> fresh PostgreSQL (dropping only tables created by this test).
    let split_dir = dir.join("split");
    let split_str = split_dir.to_string_lossy().into_owned();
    let (_, stderr, ok) = run_brokkr_pg(
        dir,
        cfg,
        &["journal", "migrate", "--db", db_str, "--to", &split_str],
    );
    assert!(ok, "migrate sqlite->fs failed:\n{stderr}");
    drop_test_created_tables(cfg);
    let from_fs = format!("fs:{split_str}");
    let (fs_out, fs_err, ok) = run_brokkr_pg(
        dir,
        cfg,
        &[
            "journal",
            "migrate",
            "--from",
            &from_fs,
            "--to",
            pg_hint_url,
        ],
    );
    assert!(ok, "migrate fs->pg failed:\n{fs_out}\n{fs_err}");
    let fs_mig: Value = serde_json::from_str(&fs_out).unwrap();
    assert_eq!(fs_mig["runs"], 1);
    assert_eq!(fs_mig["events"], 2);
}

fn seed_live_sqlite(db_path: &std::path::Path) {
    let mut store = Store::open(db_path).unwrap();
    let manifest = json!({
        "engine": "0.16.1",
        "feature": "live-pg-e2e",
        "bundle_name": "fast"
    });
    store
        .create_run("live-run-1", "live-pg-e2e", "fast", &manifest)
        .unwrap();
    store
        .append_next(
            "live-run-1",
            EventType::RunStarted,
            json!({
                "feature": "live-pg-e2e",
                "bundle_name": "fast",
                "bundle_digest": "sha256:0000",
                "initial_phase": "implement",
                "manifest": manifest
            }),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            "live-run-1",
            EventType::RunCompleted,
            json!({ "final_phase": "done" }),
            None,
            None,
        )
        .unwrap();
}
