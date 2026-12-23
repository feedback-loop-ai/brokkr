//! Unit tests for `StoreTarget` parsing, credential hygiene, `BROKKR_STORE_URL`
//! / `PGPASSWORD` resolution, `--realms` precedence, and CLI routing across
//! `sqlite:<path>`, `fs:<dir>`, and `postgres://...`.

use std::path::{Path, PathBuf};

use super::{StoreTarget, StoreTargetError};

#[test]
fn parse_and_resolve_store_targets_and_redact_credentials() {
    assert_eq!(
        StoreTarget::parse("sqlite:/tmp/forge.db", None).unwrap(),
        StoreTarget::Sqlite(PathBuf::from("/tmp/forge.db"))
    );
    assert_eq!(
        StoreTarget::parse("fs:/tmp/split", None).unwrap(),
        StoreTarget::Fs(PathBuf::from("/tmp/split"))
    );
    assert!(matches!(
        StoreTarget::parse("sqlite:", None),
        Err(StoreTargetError::EmptyPath("sqlite:"))
    ));
    assert!(matches!(
        StoreTarget::parse("fs:", None),
        Err(StoreTargetError::EmptyPath("fs:"))
    ));

    // Unknown scheme must never echo embedded credentials.
    let err = StoreTarget::parse("mysql://admin:TOPSECRET@db/prod", None).unwrap_err();
    assert!(matches!(err, StoreTargetError::UnsupportedScheme));
    assert!(!err.to_string().contains("TOPSECRET"));

    // postgres:// with embedded password vs PGPASSWORD fallback vs postgresql://
    let pg = StoreTarget::parse(
        "postgres://u:inline_secret@host:5433/brokkr",
        Some("env_pw"),
    )
    .unwrap();
    let StoreTarget::Postgres(cfg) = &pg else {
        panic!("expected postgres");
    };
    assert_eq!(cfg.password.as_deref(), Some("inline_secret"));
    assert_eq!(cfg.redacted_url(), "postgres://u:***@host:5433/brokkr");
    assert_eq!(cfg.hint_url(), "postgres://u@host:5433/brokkr");
    assert!(!cfg.redacted_url().contains("inline_secret"));
    assert!(!cfg.hint_url().contains("inline_secret"));

    let pg_env = StoreTarget::parse("postgresql://u@host/brokkr", Some("from_env")).unwrap();
    let StoreTarget::Postgres(cfg_env) = &pg_env else {
        panic!("expected postgres");
    };
    assert_eq!(cfg_env.password.as_deref(), Some("from_env"));
    assert_eq!(cfg_env.redacted_url(), "postgres://u:***@host:5432/brokkr");
    assert_eq!(cfg_env.hint_url(), "postgres://u@host:5432/brokkr");
    assert!(!cfg_env.redacted_url().contains("from_env"));

    // Invalid postgres URL error never leaks secret.
    let bad = StoreTarget::parse("postgres://u:TOPSECRET@host", None).unwrap_err();
    assert!(matches!(bad, StoreTargetError::PostgresUrl(_)));
    assert!(!bad.to_string().contains("TOPSECRET"));

    // Resolution precedence and conflict.
    let conflict =
        StoreTarget::explicit_with(Some("fs:/a"), Some(Path::new("/b")), false, None, None)
            .unwrap()
            .unwrap_err();
    assert!(matches!(conflict, StoreTargetError::ConflictingFlags));

    let via_env = StoreTarget::explicit_with(None, None, false, Some("fs:/from-env"), None);
    assert_eq!(
        via_env.unwrap().unwrap(),
        StoreTarget::Fs(PathBuf::from("/from-env"))
    );

    let db_beats_env = StoreTarget::explicit_with(
        None,
        Some(Path::new("/cli.db")),
        false,
        Some("fs:/from-env"),
        None,
    );
    assert_eq!(
        db_beats_env.unwrap().unwrap(),
        StoreTarget::Sqlite(PathBuf::from("/cli.db"))
    );

    // Explicit --realms beats ambient BROKKR_STORE_URL (finding store-realm-precedence):
    // no backend is named, so the world's journal is the read's.
    assert!(StoreTarget::explicit_with(None, None, true, Some("fs:/from-env"), None).is_none());
    // A blank URL names nothing either.
    assert!(StoreTarget::explicit_with(None, None, false, Some("   "), None).is_none());
}

#[test]
fn env_helpers_and_empty_pgpassword_fallback() {
    let pg = StoreTarget::parse("postgres://u@host/brokkr", Some("")).unwrap();
    let StoreTarget::Postgres(cfg) = pg else {
        panic!("expected postgres");
    };
    assert_eq!(cfg.password, None);

    // env_non_empty exercises both present (PATH) and absent env vars without mutating env.
    assert!(super::env_non_empty("PATH").is_some());
    assert!(super::env_non_empty("BROKKR_DEFINITELY_UNSET_ENV_VAR_1455").is_none());

    // explicit_from_env names nothing when a realms map is typed, whatever
    // the ambient environment holds.
    assert!(StoreTarget::explicit_from_env(None, None, true).is_none());
}

/// An `fs:` store's label is safe for a terminal; the target a hint quotes
/// keeps the operator's bytes.
#[test]
fn an_fs_store_is_labelled_safely_and_targeted_verbatim() {
    let paths = super::FsStorePaths::of(Path::new("/stores/a\u{1b}[2J"));
    assert_eq!(paths.label(), "fs:/stores/a[2J");
    assert_eq!(paths.target(), "fs:/stores/a\u{1b}[2J");
}

#[test]
fn http_targets_are_validated_before_the_token_is_resolved() {
    use brokkr_store_http::HttpStoreError;

    for url in [
        "https://journal.example.net/",
        "http://127.9.8.7/",
        "http://[::1]:8431/",
        "http://localhost/",
    ] {
        let StoreTarget::Http(endpoint) = StoreTarget::parse(url, None).unwrap() else {
            panic!("expected an HTTP target")
        };
        assert_eq!(endpoint.base(), url.trim_end_matches('/'));
    }
    assert!(matches!(
        StoreTarget::parse("http://journal.example.net/", None),
        Err(StoreTargetError::HttpUrl(HttpStoreError::Cleartext(host))) if host == "journal.example.net"
    ));
    assert!(matches!(
        StoreTarget::parse("https://", None),
        Err(StoreTargetError::HttpUrl(HttpStoreError::NotAUrl))
    ));
    for url in [
        "https://name:secret@journal.example.net/",
        "https://@journal.example.net/",
        "https://journal.example.net/?secret=value",
        "https://journal.example.net/#secret",
    ] {
        assert!(matches!(
            StoreTarget::parse(url, None),
            Err(StoreTargetError::HttpUrl(HttpStoreError::UrlExtras))
        ));
    }
}

#[test]
fn http_connect_refuses_bad_or_empty_ca_and_unresolvable_secrets() {
    use crate::store_target::http::{self, ClientError};
    use crate::tests::env_guard::EnvGuard;
    use brokkr_hands::secret::{store_set, STORE_TOKEN_NAME};
    use brokkr_store_http::Endpoint;

    let dir = tempfile::tempdir().unwrap();
    let secrets = dir.path().join("secrets.env");
    assert_eq!(
        store_set(&secrets, STORE_TOKEN_NAME, "token-0123456789").unwrap(),
        None
    );
    let endpoint = Endpoint::parse("https://journal.example.net/").unwrap();
    let bad = dir.path().join("bad.pem");
    std::fs::write(
        &bad,
        "-----BEGIN CERTIFICATE-----\nnot base64!!\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    let empty = dir.path().join("empty.pem");
    std::fs::write(&empty, "").unwrap();

    let mut env = EnvGuard::lock();
    env.set("BROKKR_STORE_CA", &bad);
    let err = http::connect(dir.path(), &endpoint, Some(&secrets)).unwrap_err();
    assert!(
        matches!(&err, ClientError::Ca { path, .. } if path == &bad),
        "expected Ca naming the bad bundle, got {err:?}"
    );
    env.set("BROKKR_STORE_CA", &empty);
    let err = http::connect(dir.path(), &endpoint, Some(&secrets)).unwrap_err();
    assert!(
        matches!(&err, ClientError::EmptyCa(path) if path == &empty),
        "expected EmptyCa naming the empty bundle, got {err:?}"
    );
    env.remove("BROKKR_STORE_CA");

    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join(".brokkr/state/secrets.env")).unwrap();
    let err = http::connect(workspace.path(), &endpoint, None).unwrap_err();
    assert!(
        matches!(err, ClientError::Placement(_)),
        "expected Placement refusal for a directory at the workspace store, got {err:?}"
    );
}
