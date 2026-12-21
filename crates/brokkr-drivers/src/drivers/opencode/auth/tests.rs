use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

use rusqlite::{params, Connection};

use super::*;
use crate::drivers::opencode::launch::Store;

pub(crate) const REFRESH_SECRET: &str = "refresh-secret-token-value-1234";
pub(crate) const ACCESS_SECRET: &str = "access-secret-token-value-5678";
const NONCE_SECRET: &str = "dpop-nonce-secret-value-9012";
const DPOP_X: &str = "dpop-public-x-coord-value-3456";
const DPOP_Y: &str = "dpop-public-y-coord-value-7890";
const DPOP_D: &str = "dpop-private-d-key-value-abcd";
const EMAIL_SECRET: &str = "operator-ultra@example.test";
const SUB_SECRET: &str = "google-subject-identifier-9999";

pub(crate) fn sample_credential_json() -> String {
    serde_json::json!({
        "type": "oauth",
        "methodID": "google",
        "refresh": REFRESH_SECRET,
        "access": ACCESS_SECRET,
        "expires": 1_797_098_967_420_u64,
        "metadata": {
            "email": EMAIL_SECRET,
            "sub": SUB_SECRET,
            "dpopKey": {
                "kty": "EC",
                "crv": "P-256",
                "x": DPOP_X,
                "y": DPOP_Y,
                "d": DPOP_D,
                "ext": true
            },
            "dpopNonce": NONCE_SECRET
        }
    })
    .to_string()
}

pub(crate) fn create_single_credential_db(path: &Path, credential_json: &str) {
    create_operator_db(path, credential_json);
    let conn = Connection::open(path).unwrap();
    conn.execute(
        "DELETE FROM credential WHERE id != 'cred-google-active'",
        [],
    )
    .unwrap();
    drop(conn);
    wire_history(path);
}

pub(crate) fn wire_history(path: &Path) {
    let conn = Connection::open(path).unwrap();
    let columns = table_columns(&conn, "credential").unwrap();
    create_history(&conn, &columns).unwrap();
    let label = if has_column(&columns, "label") {
        "\"label\""
    } else {
        "NULL"
    };
    let sql = format!(
        "INSERT INTO \"{HISTORY_TABLE}\" (\"value\", \"label\") \
         SELECT \"value\", {label} FROM \"credential\""
    );
    conn.execute(&sql, []).unwrap();
}

pub(crate) fn create_operator_db(path: &Path, credential_json: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE "__drizzle_migrations" (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            hash TEXT NOT NULL,
            created_at NUMERIC
        );
        CREATE TABLE "credential" (
            id TEXT PRIMARY KEY,
            integration_id TEXT NOT NULL,
            label TEXT,
            value TEXT NOT NULL,
            connector_id TEXT,
            method_id TEXT,
            active INTEGER NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL
        );
        CREATE INDEX "credential_integration_idx" ON "credential" ("integration_id");
        CREATE TABLE "session_v2" (id TEXT PRIMARY KEY, title TEXT NOT NULL);
        CREATE TABLE "kv" (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        "#,
    )
    .unwrap();
    conn.execute(
        r#"INSERT INTO "__drizzle_migrations" (hash, created_at) VALUES (?1, ?2)"#,
        params!["mig-hash-001", 1_797_095_000_000_i64],
    )
    .unwrap();
    conn.execute(
        r#"INSERT INTO "credential"
           (id, integration_id, label, value, connector_id, method_id, active, time_created, time_updated)
           VALUES (?1, ?2, ?3, ?4, NULL, 'google', ?5, 1, 2)"#,
        params![
            "cred-google-active",
            OPENCODE_ULTRA_ROUTE,
            "Google AI Ultra label-secret@example.test",
            credential_json,
            1_i64
        ],
    )
    .unwrap();
    conn.execute(
        r#"INSERT INTO "credential"
           (id, integration_id, label, value, connector_id, method_id, active, time_created, time_updated)
           VALUES ('cred-google-inactive', 'google-ai-plan', 'old', '{"refresh":"inactive-token-value"}', NULL, 'google', 0, 1, 2)"#,
        [],
    )
    .unwrap();
    conn.execute(
        r#"INSERT INTO "credential"
           (id, integration_id, label, value, connector_id, method_id, active, time_created, time_updated)
           VALUES ('cred-other', 'other-provider', 'other', '{"refresh":"other-provider-secret-value"}', NULL, 'api', 1, 1, 2)"#,
        [],
    )
    .unwrap();
    conn.execute(
        r#"INSERT INTO "session_v2" (id, title) VALUES ('ses_operator', 'private operator session')"#,
        [],
    )
    .unwrap();
    conn.execute(
        r#"INSERT INTO "kv" (key, value) VALUES ('operator-kv', 'do-not-copy')"#,
        [],
    )
    .unwrap();
}

fn stage_into(root: &Path, op_db: &Path) -> (Store, Vec<(&'static str, Vec<u8>)>) {
    let stage_root = root.join("stage");
    fs::create_dir(&stage_root).unwrap();
    let store = Store::cold(None, &stage_root).unwrap();
    let secrets = stage_from(op_db, &store, &stage_root).unwrap();
    (store, secrets)
}

fn stage_credential(
    dir: &Path,
    name: &str,
    sql_setup: &str,
) -> Result<Vec<(&'static str, Vec<u8>)>, StageError> {
    let sub = dir.join(name);
    fs::create_dir(&sub).unwrap();
    let db = sub.join("opencode.db");
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(sql_setup).unwrap();
    drop(conn);
    let sroot = sub.join("stage");
    fs::create_dir(&sroot).unwrap();
    let st = Store::cold(None, &sroot).unwrap();
    stage_from(&db, &st, &sroot)
}

fn secret_strings(secrets: &[(&'static str, Vec<u8>)]) -> Vec<String> {
    secrets
        .iter()
        .map(|(_, bytes)| String::from_utf8(bytes.clone()).unwrap())
        .collect()
}

const REFRESHED_ACCESS: &str = "refreshed-access-token-value-zzzz";
const REFRESHED_NONCE: &str = "refreshed-dpop-nonce-value-yyyy";

fn refreshed_session_db(dir: &Path) -> PathBuf {
    let db = dir.join("sessions.db");
    create_single_credential_db(&db, &sample_credential_json());
    let updated = serde_json::json!({
        "type": "oauth",
        "methodID": "google",
        "refresh": REFRESH_SECRET,
        "access": REFRESHED_ACCESS,
        "expires": 1_797_102_567_420_u64,
        "metadata": {
            "dpopKey": {"kty": "EC", "crv": "P-256", "x": DPOP_X, "y": DPOP_Y, "d": DPOP_D},
            "dpopNonce": REFRESHED_NONCE
        }
    })
    .to_string();
    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "UPDATE credential SET value = ?1 WHERE id = 'cred-google-active'",
        params![updated],
    )
    .unwrap();
    db
}

fn open_wal_db(path: &Path, ddl: &str) -> Connection {
    let conn = Connection::open(path).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    conn.pragma_update(None, "wal_autocheckpoint", 0_i64)
        .unwrap();
    conn.execute_batch(ddl).unwrap();
    conn
}

fn wal_operator_db(dir: &Path) -> (PathBuf, Connection) {
    let op_db = dir.join("opencode.db");
    let conn = open_wal_db(
        &op_db,
        "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);",
    );
    conn.execute(
        "INSERT INTO credential VALUES (?1, ?2, 1)",
        params![OPENCODE_ULTRA_ROUTE, sample_credential_json()],
    )
    .unwrap();
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    (op_db, conn)
}

fn nonempty_wal(db: &Path) -> PathBuf {
    let wal = sidecar_path(db, "-wal");
    assert!(fs::metadata(&wal).unwrap().len() > 0);
    wal
}

#[test]
fn operator_db_path_prefers_xdg_data_home_and_falls_back_to_home() {
    let xdg = operator_db_from(|name| match name {
        "XDG_DATA_HOME" => Some(OsString::from("/custom/data")),
        "HOME" => Some(OsString::from("/ignored/home")),
        _ => None,
    })
    .unwrap();
    assert_eq!(xdg, PathBuf::from("/custom/data/opencode/opencode.db"));

    let home = operator_db_from(|name| match name {
        "XDG_DATA_HOME" => Some(OsString::from("")),
        "HOME" => Some(OsString::from("/user/home")),
        _ => None,
    })
    .unwrap();
    assert_eq!(
        home,
        PathBuf::from("/user/home/.local/share/opencode/opencode.db")
    );

    let missing = operator_db_from(|_| None).unwrap_err();
    assert!(matches!(missing, StageError::SignIn));
}

#[test]
fn stage_copies_only_active_google_ai_plan_row_with_mode_0600_without_touching_operator_db() {
    let dir = tempfile::tempdir().unwrap();
    let op_dir = dir.path().join("operator");
    let op_db = op_dir.join("opencode.db");
    create_operator_db(&op_db, &sample_credential_json());
    let before_bytes = fs::read(&op_db).unwrap();

    let (store, secrets) = stage_into(dir.path(), &op_db);

    // Operator database and directory are completely untouched (no -wal/-shm sidecars).
    assert_eq!(fs::read(&op_db).unwrap(), before_bytes);
    let op_entries: Vec<_> = fs::read_dir(&op_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(op_entries, [OsString::from("opencode.db")]);

    // Staged DB is mode 0600 inside a mode 0700 directory.
    let db_path = store.database();
    assert_eq!(
        fs::metadata(&db_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&store.home).unwrap().permissions().mode() & 0o777,
        0o700
    );

    // Staged DB holds ONLY the single active google-ai-plan credential row + migrations, no sessions/kv.
    let conn = Connection::open(&db_path).unwrap();
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM credential")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(ids, ["cred-google-active"]);
    let sessions: i64 = conn
        .query_row("SELECT COUNT(*) FROM session_v2", [], |row| row.get(0))
        .unwrap();
    let kvs: i64 = conn
        .query_row("SELECT COUNT(*) FROM kv", [], |row| row.get(0))
        .unwrap();
    let migrations: i64 = conn
        .query_row("SELECT COUNT(*) FROM __drizzle_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!((sessions, kvs, migrations), (0, 0, 1));

    // All secrets collected; recorded metadata skipped.
    let values = secret_strings(&secrets);
    for expected in [
        REFRESH_SECRET,
        ACCESS_SECRET,
        NONCE_SECRET,
        DPOP_X,
        DPOP_Y,
        DPOP_D,
        EMAIL_SECRET,
        SUB_SECRET,
        "Google AI Ultra label-secret@example.test",
    ] {
        assert!(values.iter().any(|s| s == expected), "missing {expected}");
    }
    for metadata in ["oauth", "google", "EC", "P-256"] {
        assert!(
            !values.iter().any(|s| s == metadata),
            "metadata leaked: {metadata}"
        );
    }
}

#[test]
fn stage_skips_operator_triggers_and_views_so_an_audit_trigger_adds_no_row() {
    let dir = tempfile::tempdir().unwrap();
    let op_db = dir.path().join("operator/opencode.db");
    create_operator_db(&op_db, &sample_credential_json());
    let conn = Connection::open(&op_db).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE "audit_log" (id INTEGER PRIMARY KEY AUTOINCREMENT, integration_id TEXT);
        CREATE TRIGGER "credential_audit" AFTER INSERT ON "credential"
        BEGIN
            INSERT INTO "audit_log" (integration_id) VALUES (NEW.integration_id);
        END;
        CREATE VIEW "credential_audit_view" AS SELECT id FROM "credential";
        "#,
    )
    .unwrap();
    drop(conn);

    let (store, _) = stage_into(dir.path(), &op_db);
    let staged = Connection::open(store.database()).unwrap();
    let count = |kind: &str| -> i64 {
        staged
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = ?1",
                [kind],
                |row| row.get(0),
            )
            .unwrap()
    };
    let triggers: Vec<String> = staged
        .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut expected = HISTORY_TRIGGERS.to_vec();
    expected.sort_unstable();
    assert_eq!(triggers, expected);
    assert_eq!((count("trigger"), count("view")), (3, 0));
    let audit_rows: i64 = staged
        .query_row("SELECT COUNT(*) FROM audit_log", [], |row| row.get(0))
        .unwrap();
    let credential_rows: i64 = staged
        .query_row("SELECT COUNT(*) FROM credential", [], |row| row.get(0))
        .unwrap();
    assert_eq!((audit_rows, credential_rows), (0, 1));
}

#[test]
fn database_generation_stamps_high_bit_words_as_nonzero_signed_pragmas() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("stamped.db");
    let mut nonce = [0_u8; 16];
    nonce[..4].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
    nonce[4..8].copy_from_slice(&0xffff_ffff_u32.to_le_bytes());
    let conn = Connection::open(&db).unwrap();
    stamp_database_generation_with(&conn, &nonce).unwrap();
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
            .unwrap(),
        i32::MIN
    );
    assert_eq!(
        conn.pragma_query_value(None, "application_id", |row| row.get::<_, i32>(0))
            .unwrap(),
        -1
    );
    drop(conn);

    let reopened = Connection::open(&db).unwrap();
    assert_eq!(
        reopened
            .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
            .unwrap(),
        i32::MIN
    );
    assert_eq!(
        reopened
            .pragma_query_value(None, "application_id", |row| row.get::<_, i32>(0))
            .unwrap(),
        -1
    );
    assert_ne!(
        reopened
            .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
            .unwrap(),
        0
    );
    assert_ne!(
        reopened
            .pragma_query_value(None, "application_id", |row| row.get::<_, i32>(0))
            .unwrap(),
        0
    );

    let zero_db = dir.path().join("zero.db");
    let zero_conn = Connection::open(&zero_db).unwrap();
    stamp_database_generation_with(&zero_conn, &[0_u8; 16]).unwrap();
    assert_eq!(
        zero_conn
            .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        zero_conn
            .pragma_query_value(None, "application_id", |row| row.get::<_, i32>(0))
            .unwrap(),
        1
    );
}

#[test]
fn stage_reads_uncheckpointed_wal_frames_without_modifying_operator_dir() {
    let dir = tempfile::tempdir().unwrap();
    let op_dir = dir.path().join("operator");
    let op_db = op_dir.join("opencode.db");
    fs::create_dir(&op_dir).unwrap();
    let conn = open_wal_db(
        &op_db,
        "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);",
    );
    conn.execute(
        "INSERT INTO credential (integration_id, value, active) VALUES (?1, ?2, 1)",
        params![OPENCODE_ULTRA_ROUTE, sample_credential_json()],
    )
    .unwrap();
    let _wal = nonempty_wal(&op_db);

    let stage_root = dir.path().join("stage");
    let (_store, secrets) = stage_into(dir.path(), &op_db);
    drop(conn);

    assert!(secret_strings(&secrets).iter().any(|s| s == REFRESH_SECRET));
    let stage_entries: Vec<_> = fs::read_dir(&stage_root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(stage_entries, [OsString::from("store")]);
}

#[test]
fn stage_refuses_missing_malformed_and_duplicate_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let stage_root = dir.path().join("stage");
    fs::create_dir(&stage_root).unwrap();
    let store = Store::cold(None, &stage_root).unwrap();
    assert!(matches!(
        stage_from(&dir.path().join("missing.db"), &store, &stage_root),
        Err(StageError::SignIn)
    ));
    assert!(matches!(
        stage_from(dir.path(), &store, &stage_root),
        Err(StageError::SignIn)
    ));

    for (name, sql_setup) in [
        ("no_table", "CREATE TABLE kv (k TEXT);"),
        ("no_integ", "CREATE TABLE credential (value TEXT);"),
        (
            "no_val_col",
            "CREATE TABLE credential (integration_id TEXT);",
        ),
        (
            "no_rows",
            "CREATE TABLE credential (integration_id TEXT, value TEXT, active INT);\
             INSERT INTO credential VALUES ('google-ai-plan', '{}', 0);",
        ),
        (
            "null_val",
            "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);\
             INSERT INTO credential VALUES ('google-ai-plan', NULL, 1);",
        ),
        (
            "bad_json",
            "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);\
             INSERT INTO credential VALUES ('google-ai-plan', 'not-json', 1);",
        ),
        (
            "array_root",
            "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);\
             INSERT INTO credential VALUES ('google-ai-plan', '[]', 1);",
        ),
        (
            "no_secrets",
            r#"CREATE TABLE credential (integration_id TEXT, value TEXT);
               INSERT INTO credential VALUES ('google-ai-plan', '{"type":"oauth","expires":123}');"#,
        ),
    ] {
        assert!(
            matches!(
                stage_credential(dir.path(), name, sql_setup),
                Err(StageError::SignIn)
            ),
            "{name}"
        );
    }

    let valid = sample_credential_json().replace('\'', "''");
    assert!(matches!(
        stage_credential(
            dir.path(),
            "dup_rows",
            &format!(
                "CREATE TABLE credential (id TEXT, integration_id TEXT, value TEXT, active INT);\
                 INSERT INTO credential VALUES ('a','google-ai-plan','{valid}',1);\
                 INSERT INTO credential VALUES ('b','google-ai-plan','{valid}',1);"
            ),
        ),
        Err(StageError::DuplicateCredential)
    ));
    for (name, sql_setup) in [
        (
            "dup_top",
            r#"CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);
               INSERT INTO credential VALUES ('google-ai-plan', '{"refresh":"token-one-1234","refresh":"token-two-5678"}', 1);"#,
        ),
        (
            "dup_meta",
            r#"CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);
               INSERT INTO credential VALUES ('google-ai-plan', '{"refresh":"token-one-1234","metadata":{"sub":"subject-12345","sub":"subject-67890"}}', 1);"#,
        ),
    ] {
        assert!(
            matches!(
                stage_credential(dir.path(), name, sql_setup),
                Err(StageError::Walk(SecretWalkError::DuplicateMember { .. }))
            ),
            "{name}"
        );
    }
}

#[test]
fn stage_refuses_active_rows_without_oauth_credentials() {
    let dir = tempfile::tempdir().unwrap();
    for (name, sql_setup) in [
        (
            "metadata_only",
            r#"CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);
               INSERT INTO credential VALUES ('google-ai-plan', '{"metadata":{"email":"person@example.test"}}', 1);"#,
        ),
        (
            "refresh_only",
            r#"CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);
               INSERT INTO credential VALUES ('google-ai-plan', '{"refresh":"valid-refresh-token"}', 1);"#,
        ),
        (
            "refresh_array",
            r#"CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);
               INSERT INTO credential VALUES ('google-ai-plan', '{"refresh":["valid-refresh-token"],"access":"valid-access-token"}', 1);"#,
        ),
    ] {
        assert!(
            matches!(
                stage_credential(dir.path(), name, sql_setup),
                Err(StageError::SignIn)
            ),
            "{name}"
        );
    }
}

#[test]
fn stage_refuses_short_and_non_string_credentials_and_accepts_a_short_label() {
    let dir = tempfile::tempdir().unwrap();
    let valid = sample_credential_json().replace('\'', "''");

    let Err(StageError::Walk(SecretWalkError::ShortSecret { field, .. })) = stage_credential(
        dir.path(),
        "short_known",
        r#"CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);
           INSERT INTO credential VALUES ('google-ai-plan', '{"refresh":"short"}', 1);"#,
    ) else {
        panic!("expected ShortSecret");
    };
    assert_eq!(field, "refresh");

    let Err(StageError::Walk(SecretWalkError::ShortSecret { field, .. })) = stage_credential(
        dir.path(),
        "short_unknown",
        r#"CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);
           INSERT INTO credential VALUES ('google-ai-plan', '{"refresh":"valid-refresh-token","secretKeyName":"tiny"}', 1);"#,
    ) else {
        panic!("expected ShortSecret");
    };
    assert_eq!(field, "<redacted>");

    let Err(StageError::Walk(SecretWalkError::NonStringSecret { field, .. })) = stage_credential(
        dir.path(),
        "non_str_meta",
        r#"CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);
           INSERT INTO credential VALUES ('google-ai-plan', '{"refresh":"valid-refresh-token","metadata":42}', 1);"#,
    ) else {
        panic!("expected NonStringSecret");
    };
    assert_eq!(field, "metadata");

    let ok = stage_credential(
        dir.path(),
        "empty_mig",
        &format!(
            "CREATE TABLE __drizzle_migrations (id INT, hash TEXT);\
             CREATE TABLE credential (integration_id TEXT, label TEXT, value TEXT, active INTEGER);\
             INSERT INTO credential VALUES ('google-ai-plan', 'short', '{valid}', 1);"
        ),
    )
    .unwrap();
    assert!(secret_strings(&ok).iter().any(|s| s == REFRESH_SECRET));
    assert!(!secret_strings(&ok).iter().any(|s| s == "short"));

    let excl_dir = dir.path().join("excl");
    fs::create_dir(&excl_dir).unwrap();
    let op_db = excl_dir.join("opencode.db");
    create_operator_db(&op_db, &sample_credential_json());
    let sroot = excl_dir.join("stage");
    fs::create_dir(&sroot).unwrap();
    let st = Store::cold(None, &sroot).unwrap();
    fs::write(st.database(), b"preexisting").unwrap();
    assert!(matches!(
        stage_from(&op_db, &st, &sroot),
        Err(StageError::Write(_))
    ));
}
#[test]
fn read_refreshed_secrets_learns_updated_tokens_and_label_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let db = refreshed_session_db(dir.path());
    let refreshed_access = REFRESHED_ACCESS;
    let refreshed_nonce = REFRESHED_NONCE;

    let StagedRead::Valid(values) = read_refreshed_secrets(&db) else {
        panic!("refreshed credential must read valid");
    };
    let values = secret_strings(&values);
    assert!(values.iter().any(|s| s == refreshed_access));
    assert!(values.iter().any(|s| s == refreshed_nonce));
    assert!(values
        .iter()
        .any(|s| s == "Google AI Ultra label-secret@example.test"));

    let conn = Connection::open(&db).unwrap();
    conn.execute("UPDATE credential SET label = 'short'", [])
        .unwrap();
    drop(conn);
    let StagedRead::Valid(values) = read_refreshed_secrets(&db) else {
        panic!("short label must not invalidate the row");
    };
    let values = secret_strings(&values);
    assert!(values.iter().any(|s| s == refreshed_access));
    assert!(!values.iter().any(|s| s == "short"));

    let conn = Connection::open(&db).unwrap();
    conn.execute("UPDATE credential SET label = NULL", [])
        .unwrap();
    drop(conn);
    let StagedRead::Valid(values) = read_refreshed_secrets(&db) else {
        panic!("NULL label must not invalidate the row");
    };
    assert!(secret_strings(&values)
        .iter()
        .any(|s| s == refreshed_access));
}

#[test]
fn read_refreshed_secrets_refuses_invalid_rows_and_missing_value_column() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        read_refreshed_secrets(&dir.path().join("absent.db")),
        StagedRead::Unparseable
    ));
    let corrupt = dir.path().join("corrupt.db");
    fs::write(&corrupt, b"not a sqlite file").unwrap();
    assert!(matches!(
        read_refreshed_secrets(&corrupt),
        StagedRead::Unparseable
    ));

    let db = refreshed_session_db(dir.path());

    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "UPDATE credential SET value = '\"scalar-refreshed-secret-1234\"'",
        [],
    )
    .unwrap();
    drop(conn);
    let StagedRead::Invalid { secrets } = read_refreshed_secrets(&db) else {
        panic!("scalar root must be refused as invalid");
    };
    assert!(secret_strings(&secrets)
        .iter()
        .any(|s| s == "scalar-refreshed-secret-1234"));

    let conn = Connection::open(&db).unwrap();
    conn.execute("UPDATE credential SET value = 'not-json'", [])
        .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&db),
        StagedRead::Invalid { .. }
    ));

    let null_db = dir.path().join("null.db");
    let conn = Connection::open(&null_db).unwrap();
    conn.execute_batch("CREATE TABLE credential (value TEXT, label TEXT);")
        .unwrap();
    conn.execute("INSERT INTO credential VALUES (NULL, NULL)", [])
        .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&null_db),
        StagedRead::Invalid { secrets } if secrets.is_empty()
    ));

    let zero = dir.path().join("zero.db");
    let conn = Connection::open(&zero).unwrap();
    conn.execute_batch("CREATE TABLE credential (value TEXT);")
        .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&zero),
        StagedRead::Invalid { secrets } if secrets.is_empty()
    ));

    let bare = dir.path().join("bare.db");
    let conn = Connection::open(&bare).unwrap();
    conn.execute_batch("CREATE TABLE credential (id TEXT);")
        .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&bare),
        StagedRead::Invalid { secrets } if secrets.is_empty()
    ));
}

#[test]
fn snapshot_open_refuses_symlinked_db_wal_and_non_regular_paths() {
    let dir = tempfile::tempdir().unwrap();
    let stage_root = dir.path().join("wal-stage");
    fs::create_dir(&stage_root).unwrap();
    let source = dir.path().join("opencode.db");
    fs::write(&source, b"sqlite").unwrap();

    let missing_stage = dir.path().join("absent-stage");
    assert!(matches!(
        open_wal_snapshot_with(
            Path::new("/nonexistent"),
            Path::new("/nonexistent-wal"),
            &missing_stage,
            &mut || {}
        ),
        Err(StageError::Write(kind)) if kind == std::io::ErrorKind::NotFound.to_string()
    ));
    assert!(matches!(
        open_wal_snapshot_with(
            &dir.path().join("missing.db"),
            &dir.path().join("missing.db-wal"),
            &stage_root,
            &mut || {}
        ),
        Err(StageError::SignIn)
    ));
    assert!(open_wal_snapshot_with(
        &source,
        &dir.path().join("missing.db-wal"),
        &stage_root,
        &mut || {}
    )
    .is_ok());
    let wal_dir = dir.path().join("wal-dir");
    fs::create_dir(&wal_dir).unwrap();
    assert!(matches!(
        open_wal_snapshot_with(&source, &wal_dir, &stage_root, &mut || {}),
        Err(StageError::SignIn)
    ));
    assert!(matches!(
        open_wal_snapshot_with(&wal_dir, &source, &stage_root, &mut || {}),
        Err(StageError::SignIn)
    ));
    let bad_wal = source.join("wal");
    assert!(matches!(
        open_wal_snapshot_with(&source, &bad_wal, &stage_root, &mut || {}),
        Err(StageError::SignIn)
    ));
    let copy_dst = dir.path().join("copy-dst");
    assert_eq!(
        copy_private_file(&wal_dir, &copy_dst).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );

    let op_db = dir.path().join("operator.db");
    create_operator_db(&op_db, &sample_credential_json());
    let link_db = dir.path().join("link.db");
    symlink(&op_db, &link_db).unwrap();
    let stage_a = dir.path().join("stage-a");
    fs::create_dir(&stage_a).unwrap();
    let store_a = Store::cold(None, &stage_a).unwrap();
    assert!(matches!(
        stage_from(&link_db, &store_a, &stage_a),
        Err(StageError::SignIn)
    ));
    let link_wal = sidecar_path(&op_db, "-wal");
    symlink(&source, &link_wal).unwrap();
    let stage_b = dir.path().join("stage-b");
    fs::create_dir(&stage_b).unwrap();
    let store_b = Store::cold(None, &stage_b).unwrap();
    assert!(matches!(
        stage_from(&op_db, &store_b, &stage_b),
        Err(StageError::SignIn)
    ));
}

#[test]
fn snapshot_open_always_pairs_stable_db_and_wal_even_when_wal_is_empty_or_missing() {
    for (name, missing_wal) in [("empty", false), ("missing", true)] {
        let dir = tempfile::tempdir().unwrap();
        let (op_db, conn) = wal_operator_db(dir.path());
        let wal_path = sidecar_path(&op_db, "-wal");
        assert_eq!(fs::metadata(&wal_path).unwrap().len(), 0);
        let _holder = if missing_wal {
            drop(conn);
            let _ = fs::remove_file(&wal_path);
            None
        } else {
            Some(conn)
        };

        let stage_root = dir.path().join("wal-stage");
        fs::create_dir(&stage_root).unwrap();
        let committed = std::cell::Cell::new(false);
        let mut between = || {
            if !committed.get() {
                committed.set(true);
                let writer = Connection::open(&op_db).unwrap();
                writer
                    .execute(
                        "DELETE FROM credential WHERE integration_id = ?1",
                        [OPENCODE_ULTRA_ROUTE],
                    )
                    .unwrap();
            }
        };
        let opened = open_operator_readonly_with(&op_db, &stage_root, &mut between).unwrap();
        assert!(committed.get(), "{name}: commit hook must run");
        assert!(
            matches!(extract_credential(opened.conn()), Err(StageError::SignIn)),
            "{name}: logout committed to the WAL must not be ignored"
        );
    }
}

#[test]
fn wal_snapshot_retries_when_truncate_checkpoint_lands_between_copies() {
    let dir = tempfile::tempdir().unwrap();
    let (op_db, conn) = wal_operator_db(dir.path());
    conn.execute(
        "DELETE FROM credential WHERE integration_id = ?1",
        params![OPENCODE_ULTRA_ROUTE],
    )
    .unwrap();
    let wal_path = nonempty_wal(&op_db);

    let stage_root = dir.path().join("retry-stage");
    fs::create_dir(&stage_root).unwrap();
    let mut first = true;
    let mut between = || {
        if first {
            first = false;
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .unwrap();
        }
    };
    let opened = open_wal_snapshot_with(&op_db, &wal_path, &stage_root, &mut between).unwrap();
    assert!(!first, "the checkpoint hook must run between the copies");
    assert!(matches!(
        extract_credential(opened.conn()),
        Err(StageError::SignIn)
    ));
}

#[test]
fn wal_snapshot_refuses_when_source_keeps_changing() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("opencode.db");
    let wal = sidecar_path(&source, "-wal");
    fs::write(&source, b"db").unwrap();
    fs::write(&wal, b"wal").unwrap();
    let stage_root = dir.path().join("wal-stage");
    fs::create_dir(&stage_root).unwrap();
    let calls = std::cell::Cell::new(0_usize);
    let mut between = || {
        use std::io::Write;
        calls.set(calls.get() + 1);
        let mut file = fs::OpenOptions::new().append(true).open(&wal).unwrap();
        file.write_all(b"x").unwrap();
    };
    assert!(matches!(
        open_wal_snapshot_with(&source, &wal, &stage_root, &mut between),
        Err(StageError::SignIn)
    ));
    assert_eq!(calls.get(), SNAPSHOT_ATTEMPTS);
}

#[test]
fn stage_and_refresh_cover_empty_wal_null_label_corrupt_db_and_nested_duplicates() {
    let dir = tempfile::tempdir().unwrap();

    // Corrupt (non-SQLite) operator file refuses with StageError::SignIn.
    let corrupt = dir.path().join("corrupt.db");
    fs::write(&corrupt, b"not a sqlite file").unwrap();
    let sroot = dir.path().join("s-corrupt");
    fs::create_dir(&sroot).unwrap();
    let st = Store::cold(None, &sroot).unwrap();
    assert!(matches!(
        stage_from(&corrupt, &st, &sroot),
        Err(StageError::SignIn)
    ));

    // An empty 0-byte -wal sidecar snapshots cleanly and a NULL label is skipped;
    // a directory at -wal is not a regular sidecar and refuses.
    let op_dir = dir.path().join("empty-wal");
    fs::create_dir(&op_dir).unwrap();
    let op_db = op_dir.join("opencode.db");
    let conn = Connection::open(&op_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE credential (integration_id TEXT, label TEXT, value TEXT, active INTEGER);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO credential VALUES (?1, NULL, ?2, 1)",
        params![OPENCODE_ULTRA_ROUTE, sample_credential_json()],
    )
    .unwrap();
    drop(conn);
    let wal_path = sidecar_path(&op_db, "-wal");
    fs::create_dir(&wal_path).unwrap();
    let sroot_dir_wal = dir.path().join("s-dir-wal");
    fs::create_dir(&sroot_dir_wal).unwrap();
    let st_dir_wal = Store::cold(None, &sroot_dir_wal).unwrap();
    assert!(matches!(
        stage_from(&op_db, &st_dir_wal, &sroot_dir_wal),
        Err(StageError::SignIn)
    ));
    fs::remove_dir(&wal_path).unwrap();
    fs::write(&wal_path, b"").unwrap();
    let sroot2 = dir.path().join("s-empty-wal");
    fs::create_dir(&sroot2).unwrap();
    let st2 = Store::cold(None, &sroot2).unwrap();
    let secrets = stage_from(&op_db, &st2, &sroot2).unwrap();
    assert!(secret_strings(&secrets).iter().any(|s| s == REFRESH_SECRET));

    // Nested duplicate key inside dpopKey refuses with DuplicateMember.
    let dup_dir = dir.path().join("nested-dup");
    fs::create_dir(&dup_dir).unwrap();
    let dup_db = dup_dir.join("opencode.db");
    let conn = Connection::open(&dup_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO credential VALUES (?1, ?2, 1)",
        params![
            OPENCODE_ULTRA_ROUTE,
            r#"{"refresh":"valid-refresh-token","dpopKey":{"d":"key-one-123456","d":"key-two-789012"}}"#
        ],
    )
    .unwrap();
    drop(conn);
    let sroot3 = dir.path().join("s-dup");
    fs::create_dir(&sroot3).unwrap();
    let st3 = Store::cold(None, &sroot3).unwrap();
    assert!(matches!(
        stage_from(&dup_db, &st3, &sroot3),
        Err(StageError::Walk(SecretWalkError::DuplicateMember { .. }))
    ));
}

#[test]
fn read_refreshed_and_write_errors_cover_missing_columns_and_bad_sql() {
    let dir = tempfile::tempdir().unwrap();

    // read_refreshed_secrets refuses missing value columns, NULL cells, and invalid JSON.
    let bare_db = dir.path().join("bare.db");
    let conn = Connection::open(&bare_db).unwrap();
    conn.execute_batch("CREATE TABLE credential (id TEXT);")
        .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&bare_db),
        StagedRead::Invalid { secrets } if secrets.is_empty()
    ));

    let mixed_db = dir.path().join("mixed.db");
    let conn = Connection::open(&mixed_db).unwrap();
    conn.execute_batch("CREATE TABLE credential (value TEXT, label TEXT);")
        .unwrap();
    conn.execute("INSERT INTO credential VALUES (NULL, NULL)", [])
        .unwrap();
    conn.execute("INSERT INTO credential VALUES ('not-json', 'short')", [])
        .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&mixed_db),
        StagedRead::Invalid { secrets } if secrets.is_empty()
    ));

    // write_db_tx open and credential-insert SQL errors map to StageError::Write.
    let bad_write = write_db_tx(
        dir.path(),
        &ExtractedRow {
            ddl: Vec::new(),
            migrations: None,
            columns: Vec::new(),
            values: Vec::new(),
            secrets: Vec::new(),
        },
    )
    .map_err(write_sql_err);
    assert!(matches!(bad_write, Err(StageError::Write(_))));
    let bad_insert_db = dir.path().join("bad-insert.db");
    let _ = Connection::open(&bad_insert_db).unwrap();
    let bad_insert = write_db_tx(
        &bad_insert_db,
        &ExtractedRow {
            ddl: Vec::new(),
            migrations: None,
            columns: vec!["id".to_string()],
            values: vec![SqlValue::Text("row".into())],
            secrets: Vec::new(),
        },
    )
    .map_err(write_sql_err);
    assert!(matches!(bad_insert, Err(StageError::Write(_))));
    let missing_column_db = dir.path().join("missing-column.db");
    let insert_error = write_db_tx(
        &missing_column_db,
        &ExtractedRow {
            ddl: vec![
                "CREATE TABLE credential (id TEXT, value TEXT, required TEXT NOT NULL)".into(),
            ],
            migrations: None,
            columns: vec!["id".to_string(), "value".to_string()],
            values: vec![SqlValue::Text("row".into()), SqlValue::Text("v".into())],
            secrets: Vec::new(),
        },
    )
    .map_err(write_sql_err);
    assert!(matches!(insert_error, Err(StageError::Write(_))));
}

#[test]
fn stage_refuses_null_non_integer_negative_and_zero_active_rows() {
    let dir = tempfile::tempdir().unwrap();
    let valid = sample_credential_json().replace('\'', "''");
    for (name, active) in [
        ("zero", "0"),
        ("minus-one", "-1"),
        ("text-false", "'false'"),
        ("null", "NULL"),
    ] {
        let sql = format!(
            "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);\
             INSERT INTO credential VALUES ('google-ai-plan', '{valid}', {active});"
        );
        assert!(
            matches!(
                stage_credential(dir.path(), name, &sql),
                Err(StageError::SignIn)
            ),
            "{name}"
        );
    }
}

fn credential_json_with(access: &str) -> String {
    serde_json::json!({
        "type": "oauth",
        "methodID": "google",
        "refresh": REFRESH_SECRET,
        "access": access,
        "expires": 1_797_098_967_420_u64,
        "metadata": {
            "dpopKey": {"kty": "EC", "crv": "P-256", "x": DPOP_X, "y": DPOP_Y, "d": DPOP_D},
            "dpopNonce": NONCE_SECRET
        }
    })
    .to_string()
}

#[test]
fn stage_and_refresh_refuse_non_oauth_type_and_method_discriminators() {
    let dir = tempfile::tempdir().unwrap();
    let mut base: serde_json::Value = serde_json::from_str(&sample_credential_json()).unwrap();
    let mut type_api = base.clone();
    type_api["type"] = serde_json::json!("api");
    let mut method_other = base.clone();
    method_other["methodID"] = serde_json::json!("other");
    let mut type_missing = base.clone();
    type_missing.as_object_mut().unwrap().remove("type");
    let mut method_missing = base.clone();
    method_missing.as_object_mut().unwrap().remove("methodID");
    base["unused"] = serde_json::json!(true);
    for (name, bad) in [
        ("type-api", type_api.to_string()),
        ("method-other", method_other.to_string()),
        ("type-missing", type_missing.to_string()),
        ("method-missing", method_missing.to_string()),
    ] {
        let escaped = bad.replace('\'', "''");
        let sql = format!(
            "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);\
             INSERT INTO credential VALUES ('google-ai-plan', '{escaped}', 1);"
        );
        assert!(
            matches!(
                stage_credential(dir.path(), name, &sql),
                Err(StageError::SignIn)
            ),
            "{name}: staging"
        );
        let db = dir.path().join(format!("{name}.db"));
        create_single_credential_db(&db, &bad);
        assert!(
            matches!(read_refreshed_secrets(&db), StagedRead::Invalid { .. }),
            "{name}: refresh"
        );
    }
}

#[test]
fn read_refreshed_secrets_requires_one_active_google_row_and_wired_history() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("sessions.db");
    create_single_credential_db(&db, &sample_credential_json());
    assert!(matches!(read_refreshed_secrets(&db), StagedRead::Valid(_)));

    let conn = Connection::open(&db).unwrap();
    for (active, valid) in [("0", false), ("'false'", false), ("-1", false), ("1", true)] {
        conn.execute(&format!("UPDATE credential SET active = {active}"), [])
            .unwrap();
        let read = read_refreshed_secrets(&db);
        assert_eq!(
            matches!(read, StagedRead::Valid(_)),
            valid,
            "active {active}"
        );
    }
    conn.execute("UPDATE credential SET active = 1", [])
        .unwrap();
    conn.execute("UPDATE credential SET integration_id = 'other-plan'", [])
        .unwrap();
    assert!(matches!(
        read_refreshed_secrets(&db),
        StagedRead::Invalid { .. }
    ));
    conn.execute(
        "UPDATE credential SET integration_id = 'google-ai-plan'",
        [],
    )
    .unwrap();
    assert!(matches!(read_refreshed_secrets(&db), StagedRead::Valid(_)));
    conn.execute(
        "INSERT INTO credential (id, integration_id, label, value, connector_id, method_id, active, time_created, time_updated) \
         VALUES ('extra', 'other-plan', 'short', ?1, NULL, 'google', 1, 1, 2)",
        [credential_json_with("extra-provider-token-8888")],
    )
    .unwrap();
    assert!(matches!(
        read_refreshed_secrets(&db),
        StagedRead::Invalid { .. }
    ));
    conn.execute("DELETE FROM credential WHERE id = 'extra'", [])
        .unwrap();
    assert!(matches!(read_refreshed_secrets(&db), StagedRead::Valid(_)));
    conn.execute_batch("DROP TRIGGER \"__brokkr_secret_update\";")
        .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&db),
        StagedRead::Invalid { .. }
    ));

    let no_active = dir.path().join("no-active.db");
    let conn = Connection::open(&no_active).unwrap();
    conn.execute_batch("CREATE TABLE credential (integration_id TEXT, value TEXT);")
        .unwrap();
    conn.execute(
        "INSERT INTO credential VALUES (?1, ?2)",
        params![OPENCODE_ULTRA_ROUTE, sample_credential_json()],
    )
    .unwrap();
    drop(conn);
    wire_history(&no_active);
    assert!(matches!(
        read_refreshed_secrets(&no_active),
        StagedRead::Invalid { .. }
    ));

    // SQLite identifiers are case-insensitive, so an upper-case active column
    // must still be filtered by its integer value rather than dropped.
    for (name, active, valid) in [("upper-inactive", 0, false), ("upper-active", 1, true)] {
        let path = dir.path().join(format!("{name}.db"));
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE credential (integration_id TEXT, value TEXT, ACTIVE INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO credential VALUES (?1, ?2, ?3)",
            params![OPENCODE_ULTRA_ROUTE, sample_credential_json(), active],
        )
        .unwrap();
        drop(conn);
        wire_history(&path);
        assert_eq!(
            matches!(read_refreshed_secrets(&path), StagedRead::Valid(_)),
            valid,
            "{name}"
        );
    }
}

#[test]
fn read_refreshed_secrets_refuses_empty_unlinked_or_invalid_history() {
    let dir = tempfile::tempdir().unwrap();

    let empty = dir.path().join("empty-history.db");
    let conn = Connection::open(&empty).unwrap();
    conn.execute_batch(
        "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO credential VALUES (?1, ?2, 1)",
        params![OPENCODE_ULTRA_ROUTE, sample_credential_json()],
    )
    .unwrap();
    create_history(
        &conn,
        &[
            "integration_id".to_owned(),
            "value".to_owned(),
            "active".to_owned(),
        ],
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&empty),
        StagedRead::Invalid { .. }
    ));

    let unlinked = dir.path().join("unlinked.db");
    create_single_credential_db(&unlinked, &sample_credential_json());
    let conn = Connection::open(&unlinked).unwrap();
    conn.execute_batch("DELETE FROM \"__brokkr_secret_history\";")
        .unwrap();
    conn.execute(
        "INSERT INTO \"__brokkr_secret_history\" (\"value\") VALUES (?1)",
        [credential_json_with("unrelated-history-token-7777")],
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&unlinked),
        StagedRead::Invalid { .. }
    ));

    let null_value = dir.path().join("null-history.db");
    let conn = Connection::open(&null_value).unwrap();
    conn.execute_batch(
        "CREATE TABLE credential (id TEXT, integration_id TEXT, label TEXT, value TEXT, active INTEGER);",
    )
    .unwrap();
    let columns = vec![
        "id".to_owned(),
        "integration_id".to_owned(),
        "label".to_owned(),
        "value".to_owned(),
        "active".to_owned(),
    ];
    create_history(&conn, &columns).unwrap();
    conn.execute(
        "INSERT INTO credential VALUES ('g1', ?1, NULL, ?2, 1)",
        params![OPENCODE_ULTRA_ROUTE, sample_credential_json()],
    )
    .unwrap();
    conn.execute("UPDATE credential SET value = NULL", [])
        .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&null_value),
        StagedRead::Invalid { .. }
    ));
}

#[test]
fn read_refreshed_secrets_learns_every_transient_credential_version() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("transient.db");
    let token_a = "transient-access-token-aaaa";
    let token_b = "transient-access-token-bbbb";
    let token_c = "transient-access-token-cccc";
    create_single_credential_db(&db, &credential_json_with(token_a));
    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "UPDATE credential SET value = ?1 WHERE id = 'cred-google-active'",
        params![credential_json_with(token_b)],
    )
    .unwrap();
    conn.execute(
        "UPDATE credential SET value = ?1 WHERE id = 'cred-google-active'",
        params![credential_json_with(token_c)],
    )
    .unwrap();
    drop(conn);
    let StagedRead::Valid(secrets) = read_refreshed_secrets(&db) else {
        panic!("transient history must read valid");
    };
    let values = secret_strings(&secrets);
    for token in [token_a, token_b, token_c] {
        assert!(values.iter().any(|value| value == token), "missing {token}");
    }
}

#[test]
fn stage_requires_an_integer_active_column_including_uppercase_schemas() {
    let dir = tempfile::tempdir().unwrap();
    let valid = sample_credential_json().replace('\'', "''");
    let missing_active = format!(
        "CREATE TABLE credential (integration_id TEXT, value TEXT);\
         INSERT INTO credential VALUES ('google-ai-plan', '{valid}');"
    );
    assert!(matches!(
        stage_credential(dir.path(), "missing-active", &missing_active),
        Err(StageError::SignIn)
    ));
    let upper_inactive = format!(
        "CREATE TABLE credential (integration_id TEXT, value TEXT, ACTIVE INTEGER);\
         INSERT INTO credential VALUES ('google-ai-plan', '{valid}', 0);"
    );
    assert!(matches!(
        stage_credential(dir.path(), "upper-inactive", &upper_inactive),
        Err(StageError::SignIn)
    ));
    let upper_active = format!(
        "CREATE TABLE credential (integration_id TEXT, value TEXT, ACTIVE INTEGER);\
         INSERT INTO credential VALUES ('google-ai-plan', '{valid}', 1);"
    );
    let secrets = stage_credential(dir.path(), "upper-active", &upper_active).unwrap();
    assert!(secret_strings(&secrets).iter().any(|s| s == REFRESH_SECRET));
}

#[test]
fn read_refreshed_secrets_refuses_rewritten_or_extra_history_triggers() {
    let dir = tempfile::tempdir().unwrap();

    let rewritten = dir.path().join("rewritten-trigger.db");
    create_single_credential_db(&rewritten, &sample_credential_json());
    let conn = Connection::open(&rewritten).unwrap();
    conn.execute_batch(
        r#"DROP TRIGGER "__brokkr_secret_update";
CREATE TRIGGER "__brokkr_secret_update" AFTER UPDATE ON "credential" BEGIN
  SELECT 1;
END;"#,
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&rewritten),
        StagedRead::Invalid { .. }
    ));

    let extra = dir.path().join("extra-trigger.db");
    create_single_credential_db(&extra, &sample_credential_json());
    let conn = Connection::open(&extra).unwrap();
    conn.execute_batch(
        r#"CREATE TRIGGER "extra_audit" AFTER UPDATE ON "credential" BEGIN
  DELETE FROM "__brokkr_secret_history" WHERE rowid IN (SELECT rowid FROM "__brokkr_secret_history" ORDER BY rowid DESC LIMIT 1);
END;"#,
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&extra),
        StagedRead::Invalid { .. }
    ));

    let wrong_shape = dir.path().join("wrong-history-shape.db");
    let conn = Connection::open(&wrong_shape).unwrap();
    conn.execute_batch(
        r#"CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);
INSERT INTO credential VALUES ('google-ai-plan', '{"type":"oauth","methodID":"google","refresh":"valid-refresh-token","access":"valid-access-token"}', 1);
CREATE TABLE "__brokkr_secret_history" ("value" TEXT, "other" TEXT);"#,
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&wrong_shape),
        StagedRead::Invalid { .. }
    ));

    let renamed = dir.path().join("renamed-trigger.db");
    create_single_credential_db(&renamed, &sample_credential_json());
    let conn = Connection::open(&renamed).unwrap();
    conn.execute_batch(
        r#"DROP TRIGGER "__brokkr_secret_insert";
CREATE TRIGGER "other_insert" AFTER INSERT ON "credential" BEGIN
  INSERT INTO "__brokkr_secret_history" ("value", "label") VALUES (NEW."value", NEW."label");
END;"#,
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&renamed),
        StagedRead::Invalid { .. }
    ));
}

#[test]
fn stage_refuses_a_hot_rollback_journal_until_it_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let op_db = dir.path().join("operator/opencode.db");
    create_operator_db(&op_db, &sample_credential_json());
    let journal = sidecar_path(&op_db, "-journal");

    // A committed TRUNCATE-mode login can leave an empty -journal: no
    // pending rollback, so it must not refuse staging.
    fs::write(&journal, b"").unwrap();
    let empty_root = dir.path().join("empty-journal-stage");
    fs::create_dir(&empty_root).unwrap();
    let empty_store = Store::cold(None, &empty_root).unwrap();
    let secrets = stage_from(&op_db, &empty_store, &empty_root).unwrap();
    assert!(secret_strings(&secrets).iter().any(|s| s == REFRESH_SECRET));

    // A directory at -journal is not a rolled-back file and refuses.
    fs::remove_file(&journal).unwrap();
    fs::create_dir(&journal).unwrap();
    let dir_root = dir.path().join("dir-journal-stage");
    fs::create_dir(&dir_root).unwrap();
    let dir_store = Store::cold(None, &dir_root).unwrap();
    assert!(matches!(
        stage_from(&op_db, &dir_store, &dir_root),
        Err(StageError::SignIn)
    ));
    fs::remove_dir(&journal).unwrap();

    // A non-empty rollback journal refuses until it is gone.
    fs::write(&journal, b"hot rollback journal").unwrap();
    let sroot = dir.path().join("hot-stage");
    fs::create_dir(&sroot).unwrap();
    let store = Store::cold(None, &sroot).unwrap();
    assert!(matches!(
        stage_from(&op_db, &store, &sroot),
        Err(StageError::SignIn)
    ));
    fs::remove_file(&journal).unwrap();
    let ok_root = dir.path().join("clean-stage");
    fs::create_dir(&ok_root).unwrap();
    let ok_store = Store::cold(None, &ok_root).unwrap();
    let secrets = stage_from(&op_db, &ok_store, &ok_root).unwrap();
    assert!(secret_strings(&secrets).iter().any(|s| s == REFRESH_SECRET));
}

#[test]
fn wal_snapshot_retries_when_the_wal_disappears_between_stamp_and_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (op_db, conn) = wal_operator_db(dir.path());
    conn.execute(
        "INSERT INTO credential VALUES ('other-plan', '{\"refresh\":\"other-secret-value-1234\"}', 1)",
        [],
    )
    .unwrap();
    let wal_path = nonempty_wal(&op_db);

    let stage_root = dir.path().join("wal-gone-stage");
    fs::create_dir(&stage_root).unwrap();
    let mut holder = Some(conn);
    let mut between = || {
        if let Some(conn) = holder.take() {
            conn.close().unwrap();
        }
        let _ = fs::remove_file(&wal_path);
    };
    let opened = open_wal_snapshot_with(&op_db, &wal_path, &stage_root, &mut between).unwrap();
    assert!(holder.is_none(), "the disappearance hook must run");
    assert!(!wal_path.exists());
    let secrets = extract_credential(opened.conn()).unwrap();
    let values = secret_strings(&secrets.secrets);
    assert!(values.iter().any(|s| s == REFRESH_SECRET));
}

fn watch_initial_credential(db: &Path, token: &str) -> crate::drivers::secret_mask::AttemptSecrets {
    use crate::drivers::secret_mask::AttemptSecrets;

    create_single_credential_db(db, &credential_json_with(token));
    let initial = match read_refreshed_secrets(db) {
        StagedRead::Valid(secrets) => secrets,
        _ => panic!("initial staged database must read valid"),
    };
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged_database(db.to_path_buf(), initial, read_refreshed_secrets);
    secrets
}

fn update_credential(db: &Path, token: &str) {
    let conn = Connection::open(db).unwrap();
    conn.execute(
        "UPDATE credential SET value = ?1 WHERE id = 'cred-google-active'",
        params![credential_json_with(token)],
    )
    .unwrap();
}

#[test]
fn staged_database_watch_refuses_replacement_after_a_refresh() {
    use crate::drivers::secret_mask::LiveMaskState;

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("watched.db");
    let token_a = "continuity-access-token-aaaa";
    let token_b = "continuity-access-token-bbbb";
    let token_c = "continuity-access-token-cccc";
    let secrets = watch_initial_credential(&db, token_a);
    assert!(matches!(secrets.live_mask(), LiveMaskState::Ready(_)));

    update_credential(&db, token_b);
    {
        let LiveMaskState::Ready(bindings) = secrets.live_mask() else {
            panic!("refreshed staged database must read valid");
        };
        for token in [token_a, token_b] {
            assert_eq!(
                crate::secret::mask_projected(token, &bindings),
                "[secret:GOOGLE_AI_PLAN_CREDENTIAL]"
            );
        }
    }

    let replacement = dir.path().join("replacement.db");
    create_single_credential_db(&replacement, &credential_json_with(token_c));
    fs::copy(&replacement, &db).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(
        secrets.violation(),
        Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { path: db })
    );
}

#[test]
fn staged_database_watch_refuses_a_tampered_template_that_omits_a_refresh() {
    use crate::drivers::secret_mask::LiveMaskState;

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("watched.db");
    let token_a = "tamper-access-token-aaaa";
    let token_b = "tamper-access-token-bbbb";
    let token_c = "tamper-access-token-cccc";
    let secrets = watch_initial_credential(&db, token_a);

    // Actual history records A->B->C with no live observation of B.
    for token in [token_b, token_c] {
        update_credential(&db, token);
    }

    // A separately built tampered template replays [A, A, C], omitting B.
    let tampered = dir.path().join("tampered.db");
    create_single_credential_db(&tampered, &credential_json_with(token_a));
    update_credential(&tampered, token_c);
    fs::copy(&tampered, &db).unwrap();
    assert!(matches!(secrets.live_mask(), LiveMaskState::Violated));
    assert_eq!(
        secrets.violation(),
        Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { path: db.clone() })
    );

    // Replaying an older snapshot of the same staged file is refused by the
    // monotonic change counter even when no credential version was dropped:
    // advance SQLite's counter through another table, observe the still-valid
    // credential, then restore the older snapshot bytes in the same inode.
    let replay = dir.path().join("replay.db");
    let watched = watch_initial_credential(&replay, token_a);
    let snapshot = fs::read(&replay).unwrap();
    let conn = Connection::open(&replay).unwrap();
    conn.execute(
        "UPDATE kv SET value = 'rotated' WHERE key = 'operator-kv'",
        [],
    )
    .unwrap();
    drop(conn);
    assert!(matches!(watched.live_mask(), LiveMaskState::Ready(_)));
    fs::write(&replay, &snapshot).unwrap();
    assert!(matches!(watched.live_mask(), LiveMaskState::Violated));
    assert_eq!(
        watched.violation(),
        Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { path: replay })
    );
}

#[test]
fn uppercase_column_names_keep_labels_history_and_triggers_masked() {
    let dir = tempfile::tempdir().unwrap();
    let valid = sample_credential_json();
    let old_label = "Upper Label Secret@example.test";
    let new_label = "Refreshed Upper Label@example.test";
    let db = dir.path().join("operator/opencode.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(&format!(
        "CREATE TABLE credential (id TEXT PRIMARY KEY, integration_id TEXT, LABEL TEXT, VALUE TEXT, ACTIVE INTEGER);         INSERT INTO credential VALUES ('g1', '{OPENCODE_ULTRA_ROUTE}', '{old_label}', '{valid}', 1);"
    ))
    .unwrap();
    drop(conn);
    let stage_root = dir.path().join("stage");
    fs::create_dir(&stage_root).unwrap();
    let store = Store::cold(None, &stage_root).unwrap();
    let staged_secrets = stage_from(&db, &store, &stage_root).unwrap();
    let staged_values = secret_strings(&staged_secrets);
    for expected in [REFRESH_SECRET, old_label] {
        assert!(
            staged_values.iter().any(|value| value == expected),
            "staging skipped uppercase column value {expected}"
        );
    }

    let conn = Connection::open(store.database()).unwrap();
    conn.execute(
        "UPDATE credential SET VALUE = ?1, LABEL = ?2 WHERE id = 'g1'",
        params![credential_json_with(REFRESHED_ACCESS), new_label],
    )
    .unwrap();
    drop(conn);
    let StagedRead::Valid(values) = read_refreshed_secrets(&store.database()) else {
        panic!("uppercase columns must keep the staged history valid");
    };
    let values = secret_strings(&values);
    for expected in [REFRESH_SECRET, REFRESHED_ACCESS, old_label, new_label] {
        assert!(
            values.iter().any(|value| value == expected),
            "refreshed secrets skipped uppercase column value {expected}"
        );
    }

    // A history table with uppercase column names is wired too.
    let upper_history = dir.path().join("upper-history.db");
    let conn = Connection::open(&upper_history).unwrap();
    conn.execute_batch(&format!(
        "CREATE TABLE credential (integration_id TEXT, LABEL TEXT, VALUE TEXT, ACTIVE INTEGER);\n\
         CREATE TABLE \"__brokkr_secret_history\" (\"VALUE\" TEXT, \"LABEL\" TEXT);\n\
         CREATE TRIGGER \"__brokkr_secret_insert\" AFTER INSERT ON \"credential\" BEGIN\n\
           INSERT INTO \"__brokkr_secret_history\" (\"value\", \"label\") VALUES (NEW.\"value\", NEW.\"label\");\n\
         END;\n\
         CREATE TRIGGER \"__brokkr_secret_update\" AFTER UPDATE ON \"credential\" BEGIN\n\
           INSERT INTO \"__brokkr_secret_history\" (\"value\", \"label\") VALUES (OLD.\"value\", OLD.\"label\");\n\
           INSERT INTO \"__brokkr_secret_history\" (\"value\", \"label\") VALUES (NEW.\"value\", NEW.\"label\");\n\
         END;\n\
         CREATE TRIGGER \"__brokkr_secret_delete\" AFTER DELETE ON \"credential\" BEGIN\n\
           INSERT INTO \"__brokkr_secret_history\" (\"value\", \"label\") VALUES (OLD.\"value\", OLD.\"label\");\n\
         END;\n\
         INSERT INTO credential VALUES ('{OPENCODE_ULTRA_ROUTE}', '{old_label}', '{valid}', 1);"
    ))
    .unwrap();
    drop(conn);
    assert!(matches!(
        read_refreshed_secrets(&upper_history),
        StagedRead::Valid(_)
    ));

    // A wrong-shaped history table refuses even with mixed-case columns when
    // the current credential and all expected triggers are otherwise valid.
    assert_wrong_history_refused(dir.path());
}

/// A history table whose reported columns are not `(value, label)` refuses
/// when the current credential and every expected trigger are otherwise
/// valid. The wrong-first case carries a generated `value` column SQLite
/// resolves by name but omits from `PRAGMA table_info`, so the refusal can
/// only come from the reported column-name check rather than the
/// double-quoted string literal fallback.
fn assert_wrong_history_refused(root: &Path) {
    for (name, columns, seed_column) in [
        (
            "wrong-upper-history.db",
            "(VALUE TEXT, OTHER TEXT)",
            "VALUE",
        ),
        (
            "wrong-first-history.db",
            "(OTHER TEXT, LABEL TEXT, value TEXT AS (OTHER))",
            "OTHER",
        ),
    ] {
        let wrong_shape = root.join(name);
        let conn = Connection::open(&wrong_shape).unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE credential (integration_id TEXT, value TEXT, active INTEGER);\n\
             CREATE TABLE \"__brokkr_secret_history\" {columns};",
        ))
        .unwrap();
        conn.execute(
            "INSERT INTO credential VALUES (?1, ?2, 1)",
            params![OPENCODE_ULTRA_ROUTE, sample_credential_json()],
        )
        .unwrap();
        let credential = sample_credential_json();
        let credential_columns = table_columns(&conn, "credential").unwrap();
        for (_, trigger) in history_triggers(&credential_columns) {
            conn.execute_batch(&trigger).unwrap();
        }
        let seeded = format!(
            "INSERT INTO \"{HISTORY_TABLE}\" ({}) VALUES (?1)",
            quote_ident(seed_column)
        );
        conn.execute(&seeded, [&credential]).unwrap();
        drop(conn);
        assert!(matches!(
            read_refreshed_secrets(&wrong_shape),
            StagedRead::Invalid { .. }
        ));
    }
}

#[test]
fn journal_probe_refuses_a_non_not_found_metadata_error() {
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let source = locked.join("opencode.db");
    assert!(matches!(
        ensure_no_rollback_journal(&source),
        Err(StageError::SignIn)
    ));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
}
