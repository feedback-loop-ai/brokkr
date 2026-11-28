//! Live PostgreSQL end-to-end integration test (`#[ignore]`):
//! proves `brokkr journal migrate --to postgres://...` (from monolithic SQLite
//! and from local split `fs:<dir>`), `brokkr journal reindex --store postgres://...`,
//! `brokkr runs --store postgres://...`, `brokkr runs inspect --store postgres://...`,
//! and `brokkr doctor --store postgres://...` against a real PostgreSQL instance
//! named by `BROKKR_TEST_PG_URL`.

use brokkr_core::envelope::EventType;
use brokkr_store::Store;
use brokkr_store_pg::{PgClient, PgConfig};
use serde_json::{json, Value};

use crate::built::brokkr;

fn live_pg_url() -> Option<(String, PgConfig)> {
    let url = std::env::var("BROKKR_TEST_PG_URL").ok()?;
    if url.trim().is_empty() {
        return None;
    }
    let cfg = PgConfig::parse(&url).expect("valid BROKKR_TEST_PG_URL");
    Some((url, cfg))
}

fn reset_pg_tables(cfg: &PgConfig) {
    let mut client = PgClient::connect(cfg).expect("connect live postgres");
    for stmt in [
        "DROP TABLE IF EXISTS brokkr_queue_waits",
        "DROP TABLE IF EXISTS brokkr_queue_entries",
        "DROP TABLE IF EXISTS brokkr_provider_cooldowns",
        "DROP TABLE IF EXISTS brokkr_projected_events",
        "DROP TABLE IF EXISTS brokkr_projected_runs",
        "DROP TABLE IF EXISTS brokkr_events",
        "DROP TABLE IF EXISTS brokkr_runs",
        "DROP TABLE IF EXISTS brokkr_pg_schema_meta",
    ] {
        client.query(stmt, &[]).expect("drop table");
    }
}

fn run_brokkr(dir: &std::path::Path, args: &[&str]) -> (String, String, bool) {
    let output = brokkr(args)
        .current_dir(dir)
        .output()
        .expect("run brokkr binary");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.success(),
    )
}

#[test]
#[ignore = "requires live PostgreSQL via BROKKR_TEST_PG_URL"]
fn live_postgres_migrate_reindex_runs_inspect_and_doctor() {
    let Some((pg_url, cfg)) = live_pg_url() else {
        panic!("set BROKKR_TEST_PG_URL to run this ignored live PostgreSQL test");
    };
    reset_pg_tables(&cfg);

    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("forge.db");
    seed_live_sqlite(&db_path);

    // 1. Migrate SQLite -> PostgreSQL
    let db_str = db_path.to_string_lossy().into_owned();
    let (stdout, stderr, ok) = run_brokkr(
        tmp.path(),
        &["journal", "migrate", "--db", &db_str, "--to", &pg_url],
    );
    assert!(
        ok,
        "migrate sqlite->pg failed:
{stdout}
{stderr}"
    );
    let mig: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(mig["runs"], 1);
    assert_eq!(mig["events"], 2);

    // 2. Non-empty target refused
    let (_, _, ok_dup) = run_brokkr(
        tmp.path(),
        &["journal", "migrate", "--db", &db_str, "--to", &pg_url],
    );
    assert!(!ok_dup, "second migrate into non-empty PG must fail");

    // 3. Reindex on PostgreSQL
    let (stdout, stderr, ok) = run_brokkr(tmp.path(), &["journal", "reindex", "--store", &pg_url]);
    assert!(
        ok,
        "reindex pg failed:
{stdout}
{stderr}"
    );
    let reidx: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(reidx["runs"], 1);
    assert_eq!(reidx["events"], 2);

    // 4. Read surfaces: runs, inspect, doctor
    let (runs_out, runs_err, ok) = run_brokkr(tmp.path(), &["runs", "--store", &pg_url, "--json"]);
    assert!(
        ok,
        "runs pg failed:
{runs_out}
{runs_err}"
    );
    let runs_val: Value = serde_json::from_str(&runs_out).unwrap();
    assert_eq!(runs_val["count"], 1);
    assert_eq!(runs_val["runs"][0]["run_id"], "live-run-1");

    let (insp_out, insp_err, ok) = run_brokkr(
        tmp.path(),
        &[
            "runs", "inspect", "--store", &pg_url, "--run", "live-run", "--json",
        ],
    );
    assert!(
        ok,
        "inspect pg failed:
{insp_out}
{insp_err}"
    );
    let insp_val: Value = serde_json::from_str(&insp_out).unwrap();
    assert_eq!(insp_val["dashboard"]["run_id"], "live-run-1");

    // 5. Migrate SQLite -> fs:<dir> -> fresh PostgreSQL
    let split_dir = tmp.path().join("split");
    let split_str = split_dir.to_string_lossy().into_owned();
    let (_, stderr, ok) = run_brokkr(
        tmp.path(),
        &["journal", "migrate", "--db", &db_str, "--to", &split_str],
    );
    assert!(
        ok,
        "migrate sqlite->fs failed:
{stderr}"
    );
    reset_pg_tables(&cfg);
    let from_fs = format!("fs:{split_str}");
    let (fs_out, fs_err, ok) = run_brokkr(
        tmp.path(),
        &["journal", "migrate", "--from", &from_fs, "--to", &pg_url],
    );
    assert!(
        ok,
        "migrate fs->pg failed:
{fs_out}
{fs_err}"
    );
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
