//! The one place a test says which PostgreSQL queries a read may not send.
//! brokkr-store-pg's tests and the CLI's both hold their read surfaces to
//! it. Each test binary includes this file once through `#[path]`; it is
//! test code by its path, so it stays outside the coverage denominator.

/// Fail, naming `read`, on any of `queries` that creates, writes, drops or
/// locks.
pub(crate) fn assert_no_mutating_queries(queries: &[String], read: &str) {
    for q in queries {
        assert!(
            !q.starts_with("CREATE")
                && !q.starts_with("INSERT")
                && !q.starts_with("UPDATE")
                && !q.starts_with("DELETE")
                && !q.starts_with("LOCK")
                && !q.starts_with("DROP")
                && !q.contains("pg_advisory_xact_lock"),
            "{read} issued a mutating query: {q}"
        );
    }
}
