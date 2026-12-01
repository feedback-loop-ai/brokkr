//! The one place a test reads which live PostgreSQL it runs against.
//! brokkr-store-pg's live suite and the CLI's live end-to-end test both ask
//! here. Each test binary includes this file once through `#[path]`; it is
//! test code by its path, so it stays outside the coverage denominator.

use brokkr_store_pg::PgConfig;

/// The server `BROKKR_TEST_PG_URL` names, `PGPASSWORD` supplying a password
/// the URL leaves out; `None` where no URL is set.
pub(crate) fn live_pg_config() -> Option<PgConfig> {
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
