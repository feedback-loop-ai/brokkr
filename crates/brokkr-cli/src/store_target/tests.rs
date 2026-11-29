//! Unit tests for `StoreTarget` parsing, credential hygiene, `BROKKR_STORE_URL`
//! / `PGPASSWORD` resolution, `--realms` precedence, and CLI routing across
//! `sqlite:<path>`, `fs:<dir>`, and `postgres://...`.

use std::path::PathBuf;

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
    let conflict = StoreTarget::resolve_with(
        Some("fs:/a"),
        Some(PathBuf::from("/b")),
        false,
        None,
        None,
        &mut || unreachable!(),
    )
    .unwrap_err();
    assert!(conflict
        .downcast_ref::<StoreTargetError>()
        .is_some_and(|e| matches!(e, StoreTargetError::ConflictingFlags)));

    let via_env = StoreTarget::resolve_with(
        None,
        None,
        false,
        Some("fs:/from-env"),
        None,
        &mut || unreachable!(),
    )
    .unwrap();
    assert_eq!(via_env, StoreTarget::Fs(PathBuf::from("/from-env")));

    let db_beats_env = StoreTarget::resolve_with(
        None,
        Some(PathBuf::from("/cli.db")),
        false,
        Some("fs:/from-env"),
        None,
        &mut || unreachable!(),
    )
    .unwrap();
    assert_eq!(db_beats_env, StoreTarget::Sqlite(PathBuf::from("/cli.db")));

    // Explicit --realms beats ambient BROKKR_STORE_URL (finding store-realm-precedence).
    let realms_beats_env =
        StoreTarget::resolve_with(None, None, true, Some("fs:/from-env"), None, &mut || {
            Ok(PathBuf::from("/realm.db"))
        })
        .unwrap();
    assert_eq!(
        realms_beats_env,
        StoreTarget::Sqlite(PathBuf::from("/realm.db"))
    );

    let fallback = StoreTarget::resolve_with(None, None, false, Some("   "), None, &mut || {
        Ok(PathBuf::from("/default.db"))
    })
    .unwrap();
    assert_eq!(fallback, StoreTarget::Sqlite(PathBuf::from("/default.db")));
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

    // resolve_from_env default fallback when store, db, and realms are absent.
    let resolved = StoreTarget::resolve_from_env(None, None, false, &mut || {
        Ok(PathBuf::from("/fallback/forge.db"))
    })
    .unwrap();
    assert_eq!(
        resolved,
        StoreTarget::Sqlite(PathBuf::from("/fallback/forge.db"))
    );
}
