use super::*;

/// [`RECORDED_SCHEMA`], bound with [`DATABASE_SCHEMA_KEY`] by
/// [`recorded_schema`], reads the row the key names. A statement or a
/// binding that names another key reads nothing.
#[test]
fn the_recorded_schema_statement_reads_the_one_key_home() {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection
        .execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
        .unwrap();
    connection
        .execute(
            "INSERT INTO meta (key, value) VALUES (?1, '1')",
            [DATABASE_SCHEMA_KEY],
        )
        .unwrap();
    assert_eq!(recorded_schema(&connection).unwrap(), Some("1".to_string()));
}
