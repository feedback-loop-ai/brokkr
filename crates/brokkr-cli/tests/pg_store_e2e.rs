//! Live PostgreSQL end-to-end integration test (`#[ignore]`):
//! proves `brokkr journal migrate --to postgres://...` (from monolithic SQLite
//! and from local split `fs:<dir>`), `brokkr journal reindex --store postgres://...`,
//! `brokkr runs --store postgres://...`, `brokkr runs inspect --store postgres://...`,
//! `brokkr doctor --store postgres://...` (via the isolated PID-namespace doctor
//! harness), and `PGPASSWORD` fallback inside dedicated test-owned schemas
//! against a live PostgreSQL instance named by `BROKKR_TEST_PG_URL`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use brokkr_core::envelope::EventType;
use brokkr_store::Store;
use brokkr_store_pg::{PgClient, PgConfig};
use serde_json::{json, Value};

use crate::built::brokkr;
use crate::isolated::Alone;

static SCHEMA_COUNTER: AtomicU64 = AtomicU64::new(0);

fn live_pg_config() -> Option<PgConfig> {
    let url = std::env::var("BROKKR_TEST_PG_URL").ok()?;
    if url.trim().is_empty() {
        return None;
    }
    let mut cfg = PgConfig::parse(&url).expect("valid BROKKR_TEST_PG_URL");
    if cfg.password.is_none() {
        let env_pw = std::env::var("PGPASSWORD").ok().filter(|v| !v.is_empty());
        cfg = cfg.with_password(env_pw).expect("valid PGPASSWORD");
    }
    Some(cfg)
}

fn unique_schema_name(suffix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after UNIX_EPOCH")
        .as_nanos();
    let seq = SCHEMA_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    format!("brokkr_e2e_{pid:x}_{seq:x}_{nanos:x}_{suffix}")
}

fn config_in_schema(base: &PgConfig, schema: &str) -> PgConfig {
    let hint = base.hint_url();
    let sep = if hint.contains('?') { '&' } else { '?' };
    let scoped_url = format!("{hint}{sep}search_path={schema}");
    PgConfig::parse(&scoped_url)
        .expect("valid schema-scoped URL")
        .with_password(base.password.clone())
        .expect("preserve password")
}

struct ScratchSchemaGuard {
    base_cfg: PgConfig,
    schema: String,
}

impl ScratchSchemaGuard {
    fn create(base_cfg: &PgConfig, suffix: &str) -> (Self, PgConfig) {
        let schema = unique_schema_name(suffix);
        let mut client =
            PgClient::connect(base_cfg).expect("connect live postgres to create schema");
        let stmt = format!("CREATE SCHEMA {schema}");
        client.query(&stmt, &[]).expect("create test-owned schema");
        let scoped = config_in_schema(base_cfg, &schema);
        (
            Self {
                base_cfg: base_cfg.clone(),
                schema,
            },
            scoped,
        )
    }

    fn drop_schema(&self) {
        let mut client =
            PgClient::connect(&self.base_cfg).expect("connect live postgres for schema cleanup");
        let stmt = format!("DROP SCHEMA IF EXISTS {} CASCADE", self.schema);
        client
            .query(&stmt, &[])
            .expect("drop test-owned schema cascade");
    }
}

impl Drop for ScratchSchemaGuard {
    fn drop(&mut self) {
        let _ = std::panic::catch_unwind(|| self.drop_schema());
    }
}

fn run_brokkr_pg(
    dir: &std::path::Path,
    cfg: &PgConfig,
    args: &[&str],
) -> (String, String, Option<i32>) {
    let mut cmd = brokkr(args);
    cmd.current_dir(dir);
    if let Some(pw) = cfg.password.as_deref() {
        cmd.env("PGPASSWORD", pw);
    } else {
        cmd.env_remove("PGPASSWORD");
    }
    let output = cmd.output().expect("run brokkr binary");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code(),
    )
}

fn run_brokkr_doctor_pg(
    alone: Alone,
    dir: &std::path::Path,
    cfg: &PgConfig,
    pg_hint_url: &str,
) -> (String, String, Option<i32>) {
    let mut cmd = alone.brokkr(["doctor", "--store", pg_hint_url]);
    cmd.current_dir(dir);
    if let Some(pw) = cfg.password.as_deref() {
        cmd.env("PGPASSWORD", pw);
    } else {
        cmd.env_remove("PGPASSWORD");
    }
    let output = cmd.output().expect("run isolated brokkr doctor");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code(),
    )
}

#[test]
#[ignore = "requires live PostgreSQL via BROKKR_TEST_PG_URL (creates and drops its own unique schema)"]
fn live_postgres_migrate_reindex_runs_inspect_and_doctor() {
    let Some(base_cfg) = live_pg_config() else {
        panic!("set BROKKR_TEST_PG_URL to run this ignored live PostgreSQL test");
    };
    let alone = crate::isolated::alone();
    let (_guard, scoped_cfg) = ScratchSchemaGuard::create(&base_cfg, "main");
    // Strip embedded password from URL and rely on the CLI's PGPASSWORD fallback.
    let pg_hint_url = scoped_cfg.hint_url();

    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("forge.db");
    seed_live_sqlite(&db_path);

    // 1. Migrate SQLite -> PostgreSQL via PGPASSWORD fallback inside the dedicated schema.
    let db_str = db_path.to_string_lossy().into_owned();
    let (stdout, stderr, code) = run_brokkr_pg(
        tmp.path(),
        &scoped_cfg,
        &["journal", "migrate", "--db", &db_str, "--to", &pg_hint_url],
    );
    assert_eq!(
        code,
        Some(0),
        "migrate sqlite->pg failed:
{stdout}
{stderr}"
    );
    let mig: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(mig["runs"], 1);
    assert_eq!(mig["events"], 2);

    // 2. Non-empty target refused with exact exit code, exact diagnostic, and zero secret leak.
    let (dup_out, dup_err, dup_code) = run_brokkr_pg(
        tmp.path(),
        &scoped_cfg,
        &["journal", "migrate", "--db", &db_str, "--to", &pg_hint_url],
    );
    assert_eq!(
        dup_code,
        Some(1),
        "second migrate into non-empty PG must exit 1 (stdout={dup_out:?}, stderr={dup_err:?})"
    );
    assert!(
        dup_out.is_empty(),
        "expected empty stdout on refusal, got: {dup_out}"
    );
    assert_eq!(
        dup_err,
        format!(
            "error: migration destination PostgreSQL database '{}' is not empty
",
            scoped_cfg.redacted_url()
        ),
        "expected exact PgTargetNotEmpty diagnostic"
    );
    if let Some(pw) = scoped_cfg.password.as_deref() {
        assert!(!dup_err.contains(pw), "stderr leaked PGPASSWORD");
    }

    verify_live_reindex_reads_and_fs_migrate(
        alone,
        tmp.path(),
        &base_cfg,
        &scoped_cfg,
        &db_str,
        &pg_hint_url,
    );
}

fn shell_word_expected(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-/+=:,@%".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

fn verify_live_reindex_reads_and_fs_migrate(
    alone: Option<Alone>,
    dir: &std::path::Path,
    base_cfg: &PgConfig,
    scoped_cfg: &PgConfig,
    db_str: &str,
    pg_hint_url: &str,
) {
    // 3. Clear projections inside the dedicated schema, verify isolated doctor reports lag
    //    with a shell-quoted password-free hint (when PID isolation is available), then reindex.
    {
        let mut client = PgClient::connect(scoped_cfg).unwrap();
        client
            .query("DELETE FROM brokkr_projected_events", &[])
            .unwrap();
        client
            .query("DELETE FROM brokkr_projected_runs", &[])
            .unwrap();
    }
    if let Some(alone) = alone {
        let (lag_doc_out, lag_doc_err, lag_doc_code) =
            run_brokkr_doctor_pg(alone, dir, scoped_cfg, pg_hint_url);
        assert_eq!(
            lag_doc_code,
            Some(0),
            "doctor lag check failed:
{lag_doc_out}
{lag_doc_err}"
        );
        assert!(
            lag_doc_out.contains("0 projected runs vs 1 event-log runs"),
            "expected projection lag warning, got:
{lag_doc_out}"
        );
        let expected_hint = format!(
            "brokkr journal reindex --store {}",
            shell_word_expected(pg_hint_url)
        );
        assert!(
            lag_doc_out.contains(&expected_hint),
            "expected shell-quoted password-free reindex hint {expected_hint:?}, got:
{lag_doc_out}"
        );
        if scoped_cfg.password.is_some() {
            assert!(
                !lag_doc_out.contains(&format!(
                    "--store {}",
                    shell_word_expected(&scoped_cfg.redacted_url())
                )),
                "doctor hint leaked redacted credentials:
{lag_doc_out}"
            );
        }
        assert!(
            !expected_hint.contains("***"),
            "password-free doctor hint must not contain redacted credentials: {expected_hint}"
        );
        if let Some(pw) = scoped_cfg.password.as_deref() {
            assert!(!lag_doc_out.contains(pw), "doctor output leaked PGPASSWORD");
        }
    }

    let (stdout, stderr, code) = run_brokkr_pg(
        dir,
        scoped_cfg,
        &["journal", "reindex", "--store", pg_hint_url],
    );
    assert_eq!(
        code,
        Some(0),
        "reindex pg failed:
{stdout}
{stderr}"
    );
    let reidx: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(reidx["runs"], 1);
    assert_eq!(reidx["events"], 2);

    verify_live_read_surfaces_and_fs_migrate(alone, dir, base_cfg, scoped_cfg, db_str, pg_hint_url);
}

fn verify_live_read_surfaces_and_fs_migrate(
    alone: Option<Alone>,
    dir: &std::path::Path,
    base_cfg: &PgConfig,
    scoped_cfg: &PgConfig,
    db_str: &str,
    pg_hint_url: &str,
) {
    // 4. Read surfaces: isolated doctor (healthy + coordination check when PID isolation
    //    is available), runs, inspect.
    if let Some(alone) = alone {
        let (doc_out, doc_err, doc_code) =
            run_brokkr_doctor_pg(alone, dir, scoped_cfg, pg_hint_url);
        assert_eq!(
            doc_code,
            Some(0),
            "doctor pg failed:
{doc_out}
{doc_err}"
        );
        assert!(
            doc_out.contains("opens (postgres, 1 runs, 2 events)"),
            "expected verified postgres doctor line, got:
{doc_out}"
        );
        assert!(
            doc_out.contains("opens (postgres, 0 queued, 0 active cooldowns)"),
            "expected verified postgres coordination doctor line, got:
{doc_out}"
        );
        assert!(
            !doc_out.contains("projected runs vs"),
            "unexpected lag warning after reindex:
{doc_out}"
        );
    }

    let (runs_out, runs_err, code) =
        run_brokkr_pg(dir, scoped_cfg, &["runs", "--store", pg_hint_url, "--json"]);
    assert_eq!(
        code,
        Some(0),
        "runs pg failed:
{runs_out}
{runs_err}"
    );
    let runs_val: Value = serde_json::from_str(&runs_out).unwrap();
    assert_eq!(runs_val["count"], 1);
    assert_eq!(runs_val["runs"][0]["run_id"], "live-run-1");

    let (insp_out, insp_err, code) = run_brokkr_pg(
        dir,
        scoped_cfg,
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
    assert_eq!(
        code,
        Some(0),
        "inspect pg failed:
{insp_out}
{insp_err}"
    );
    let insp_val: Value = serde_json::from_str(&insp_out).unwrap();
    assert_eq!(insp_val["dashboard"]["run_id"], "live-run-1");

    // 5. Migrate SQLite -> fs:<dir> -> fresh dedicated PostgreSQL schema.
    let split_dir = dir.join("split");
    let split_str = split_dir.to_string_lossy().into_owned();
    let (_, stderr, code) = run_brokkr_pg(
        dir,
        scoped_cfg,
        &["journal", "migrate", "--db", db_str, "--to", &split_str],
    );
    assert_eq!(
        code,
        Some(0),
        "migrate sqlite->fs failed:
{stderr}"
    );

    let (_fs_guard, fs_scoped_cfg) = ScratchSchemaGuard::create(base_cfg, "fs");
    let fs_hint_url = fs_scoped_cfg.hint_url();
    let from_fs = format!("fs:{split_str}");
    let (fs_out, fs_err, code) = run_brokkr_pg(
        dir,
        &fs_scoped_cfg,
        &[
            "journal",
            "migrate",
            "--from",
            &from_fs,
            "--to",
            &fs_hint_url,
        ],
    );
    assert_eq!(
        code,
        Some(0),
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
