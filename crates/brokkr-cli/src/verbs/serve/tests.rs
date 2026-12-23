//! `brokkr serve` argument refusals, token-file and TLS reading, and its
//! typed `--secrets-file` refusal.

use std::net::SocketAddr;

use clap::Parser;

use super::*;

fn args(store: Option<&str>, tokens: Option<&Path>, listen: &str) -> ServeArgs {
    ServeArgs {
        store: store.map(str::to_owned),
        secrets_file: None,
        listen: listen.parse::<SocketAddr>().unwrap(),
        tokens: tokens.map(Path::to_path_buf),
        tls_cert: None,
        tls_key: None,
        command: None,
    }
}

#[test]
fn serve_refuses_missing_store_or_tokens_before_opening_anything() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = dir.path().join("tokens");
    for (store, tokens) in [
        (None, Some(tokens.as_path())),
        (Some("sqlite:/tmp/never.db"), None),
    ] {
        let err = serve(args(store, tokens, "127.0.0.1:0")).unwrap_err();
        let refused = err.downcast_ref::<ServeError>().expect("typed serve error");
        assert!(
            matches!(refused, ServeError::MissingArguments),
            "{refused:?}"
        );
        assert_eq!(refused.to_string(), "serve requires --store and --tokens");
    }
}

#[test]
fn serve_refuses_cleartext_off_loopback_and_reports_unreadable_pem() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = dir.path().join("tokens");
    std::fs::write(&tokens, "").unwrap();
    let err = serve(args(
        Some("sqlite:/tmp/never.db"),
        Some(&tokens),
        "0.0.0.0:8431",
    ))
    .unwrap_err();
    let refused = err.downcast_ref::<ServeError>().expect("typed serve error");
    assert!(
        matches!(refused, ServeError::Cleartext(addr) if addr.to_string() == "0.0.0.0:8431"),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        "cannot listen on 0.0.0.0:8431 without TLS"
    );

    let missing_cert = dir.path().join("missing-cert.pem");
    let missing_key = dir.path().join("missing-key.pem");
    let mut with_tls = args(Some("sqlite:/tmp/never.db"), Some(&tokens), "0.0.0.0:8431");
    with_tls.tls_cert = Some(missing_cert.clone());
    with_tls.tls_key = Some(missing_key);
    let err = serve(with_tls).unwrap_err();
    let refused = err.downcast_ref::<ServeError>().expect("typed serve error");
    assert!(
        matches!(&refused, ServeError::Pem { path, .. } if path == &missing_cert),
        "{refused:?}"
    );
    assert!(
        refused.to_string().starts_with(&format!(
            "could not read TLS PEM from '{}'",
            missing_cert.display()
        )),
        "{refused}"
    );
}

#[test]
fn serve_reports_an_unreadable_token_file_by_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("tokens");
    let err = serve(args(
        Some("sqlite:/tmp/never.db"),
        Some(&missing),
        "127.0.0.1:0",
    ))
    .unwrap_err();
    let refused = err.downcast_ref::<ServeError>().expect("typed serve error");
    match refused {
        ServeError::TokenFile { path, source } => {
            assert_eq!(path, &missing);
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        other => panic!("expected TokenFile, got {other:?}"),
    }
    let expected_source = std::fs::read_to_string(&missing).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "could not read token digests from '{}': {expected_source}",
            missing.display()
        )
    );
}

#[test]
fn serve_refuses_secrets_file_at_parse() {
    let refused = crate::Cli::try_parse_from([
        "brokkr",
        "serve",
        "--store",
        "sqlite:/tmp/never.db",
        "--tokens",
        "/tmp/never.tokens",
        "--secrets-file",
        "/tmp/never.secrets.env",
    ])
    .err()
    .expect("clap refuses --secrets-file");
    assert_eq!(refused.kind(), clap::error::ErrorKind::ValueValidation);
    let text = refused.to_string();
    assert!(
        text.contains("serve does not accept --secrets-file"),
        "unexpected clap refusal: {text}"
    );
}

#[test]
fn served_journal_builds_a_topology_consistent_server() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("forge.db");
    let target = StoreTarget::parse(&format!("sqlite:{}", store.display()), None).unwrap();
    let (journal, guard) = ServedJournal::take(target).unwrap();
    let token = Token::new("serve-token-0123456789".into()).unwrap();
    let digests = TokenDigests::parse(&token.digest_line(Scope::Read)).unwrap();
    let server = Server::for_journal(
        journal,
        ServedJournal::ports,
        digests,
        guard,
        ServedJournal::try_lock_run,
    )
    .expect("one served journal builds a topology-consistent server");
    drop(server);
}

#[test]
fn serve_refuses_a_remote_http_store_backend() {
    let dir = tempfile::tempdir().unwrap();
    let token = Token::new("serve-token-0123456789".into()).unwrap();
    let tokens = dir.path().join("tokens");
    std::fs::write(&tokens, token.digest_line(Scope::Read)).unwrap();
    let err = serve(args(
        Some("https://journal.example.net/"),
        Some(&tokens),
        "127.0.0.1:0",
    ))
    .unwrap_err();
    let refused = err.downcast_ref::<ServeError>().expect("typed serve error");
    assert!(matches!(refused, ServeError::RemoteBackend), "{refused:?}");
    assert_eq!(
        refused.to_string(),
        "serve requires a journal on this host or PostgreSQL"
    );
}

#[test]
fn read_pem_reports_its_path_and_source() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.pem");
    std::fs::write(
        &bad,
        "-----BEGIN CERTIFICATE-----\nnot base64!!\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    let err = read_pem(&bad, || {
        CertificateDer::pem_file_iter(&bad)?.collect::<Result<Vec<_>, _>>()
    })
    .unwrap_err();
    assert!(
        matches!(&err, ServeError::Pem { path, .. } if path == &bad),
        "{err:?}"
    );
    assert!(
        err.to_string()
            .starts_with(&format!("could not read TLS PEM from '{}'", bad.display())),
        "{err}"
    );
}
