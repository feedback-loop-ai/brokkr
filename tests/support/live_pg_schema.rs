//! A private PostgreSQL schema for one CLI test, including cleanup on unwind.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use brokkr_store_pg::{PgClient, PgConfig};

static SCHEMA_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_schema_name(suffix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after UNIX_EPOCH")
        .as_nanos();
    let seq = SCHEMA_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    format!("brokkr_test_{pid:x}_{seq:x}_{nanos:x}_{suffix}")
}

fn config_in_schema(base: &PgConfig, schema: &str) -> PgConfig {
    let hint = base.hint_url();
    let hint = hint
        .split_once("search_path=")
        .map_or(hint.as_str(), |(prefix, _)| {
            prefix.trim_end_matches(['&', '?'])
        });
    let sep = if hint.contains('?') { '&' } else { '?' };
    let scoped_url = format!("{hint}{sep}search_path={schema}");
    PgConfig::parse(&scoped_url)
        .expect("valid schema-scoped URL")
        .with_password(base.password.clone())
        .expect("preserve password")
}

pub(crate) struct ScratchSchemaGuard {
    base_cfg: PgConfig,
    schema: String,
}

impl ScratchSchemaGuard {
    pub(crate) fn create(base_cfg: &PgConfig, suffix: &str) -> (Self, PgConfig) {
        let schema = unique_schema_name(suffix);
        let scoped = config_in_schema(base_cfg, &schema);
        let mut client =
            PgClient::connect(base_cfg).expect("connect live postgres to create schema");
        let stmt = format!("CREATE SCHEMA {schema}");
        client.query(&stmt, &[]).expect("create test-owned schema");
        (
            Self {
                base_cfg: base_cfg.clone(),
                schema,
            },
            scoped,
        )
    }
}

impl Drop for ScratchSchemaGuard {
    fn drop(&mut self) {
        let stmt = format!("DROP SCHEMA IF EXISTS {} CASCADE", self.schema);
        let result =
            PgClient::connect(&self.base_cfg).and_then(|mut client| client.query(&stmt, &[]));
        if let Err(error) = result {
            if std::thread::panicking() {
                eprintln!("cleanup of {} failed: {error}", self.schema);
            } else {
                panic!("cleanup of {} failed: {error}", self.schema);
            }
        }
    }
}
