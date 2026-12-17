//! The store URL a client may reach, and the token it never prints.

use std::time::Duration;

use crate::endpoint::Endpoint;
use crate::token::TokenDigests;
use crate::{HttpStore, HttpStoreError, Scope, Server, ServerConfig, Token};

use super::{token, Local};

#[test]
fn https_and_loopback_http_are_reached_and_their_paths_kept() {
    for (url, path) in [
        ("https://store.example/", "https://store.example/v1/x"),
        (
            "https://store.example/base/",
            "https://store.example/base/v1/x",
        ),
        ("http://127.0.0.1:7000", "http://127.0.0.1:7000/v1/x"),
        ("http://127.3.4.5", "http://127.3.4.5/v1/x"),
        ("http://[::1]:7000/", "http://[::1]:7000/v1/x"),
        ("http://LocalHost:7000", "http://localhost:7000/v1/x"),
    ] {
        assert_eq!(Endpoint::parse(url).unwrap().url("/v1/x"), path, "{url}");
    }
}

#[test]
fn cleartext_beyond_loopback_and_urls_that_carry_more_are_refused() {
    let refused = |url: &str| Endpoint::parse(url).unwrap_err().to_string();
    assert_eq!(
        refused("http://203.0.113.5:7000"),
        HttpStoreError::Cleartext("203.0.113.5".into()).to_string()
    );
    assert!(matches!(
        Endpoint::parse("http://store.example"),
        Err(HttpStoreError::Cleartext(host)) if host == "store.example"
    ));
    assert!(matches!(
        Endpoint::parse("http://[::2]"),
        Err(HttpStoreError::Cleartext(_))
    ));
    assert!(matches!(
        Endpoint::parse("ftp://store.example"),
        Err(HttpStoreError::Scheme(scheme)) if scheme == "ftp"
    ));
    for url in ["not a url", "unix:/run/store.sock"] {
        assert!(
            matches!(Endpoint::parse(url), Err(HttpStoreError::NotAUrl)),
            "{url}"
        );
    }
    for url in [
        "https://user@store.example",
        "https://@store.example",
        "https://:secret@store.example",
        "https://store.example/?token=secret",
        "https://store.example/#secret",
    ] {
        let err = Endpoint::parse(url).unwrap_err();
        assert!(matches!(err, HttpStoreError::UrlExtras), "{url}");
        assert!(!err.to_string().contains("secret"));
    }
    let err = HttpStore::connect("http://203.0.113.5", token(Scope::Read)).unwrap_err();
    assert!(matches!(err, HttpStoreError::Cleartext(_)));
}

#[test]
fn a_token_is_visible_ascii_and_never_printed() {
    for secret in [
        String::new(),
        "has space".into(),
        "é".into(),
        "x".repeat(4097),
    ] {
        assert!(matches!(
            Token::new(secret),
            Err(HttpStoreError::TokenShape)
        ));
    }
    let token = Token::new("s3cret-value".into()).unwrap();
    assert_eq!(format!("{token:?}"), "Token(<redacted>)");
    let store = HttpStore::connect("https://store.example", token).unwrap();
    let shown = format!("{store:?}");
    assert!(
        shown.contains("store.example") && !shown.contains("s3cret"),
        "{shown}"
    );
    assert_eq!(
        HttpStoreError::TokenShape.to_string(),
        "a store token is 1 to 4096 visible ASCII characters"
    );
}

#[test]
fn a_token_holds_the_widest_scope_it_was_configured_with() {
    let tokens = TokenDigests::new(&[
        (Scope::Read, token(Scope::Read)),
        (Scope::Admin, token(Scope::Read)),
        (Scope::Worker, token(Scope::Worker)),
    ])
    .unwrap();
    assert_eq!(
        tokens.scope_of(super::secret(Scope::Read).as_bytes()),
        Some(Scope::Admin)
    );
    assert_eq!(
        tokens.scope_of(super::secret(Scope::Worker).as_bytes()),
        Some(Scope::Worker)
    );
    assert_eq!(tokens.scope_of(b"other"), None);
    assert!(Scope::Admin.covers(Scope::Worker) && !Scope::Read.covers(Scope::Worker));

    let line = token(Scope::Read).digest_line(Scope::Read);
    assert!(TokenDigests::parse(&format!("\n{line}\n")).is_ok());
    for malformed in [format!("{line} extra"), "read not-a-digest".into()] {
        assert!(matches!(
            TokenDigests::parse(&format!("{line}\n{malformed}")),
            Err(HttpStoreError::TokenLine(2))
        ));
    }
}

#[test]
fn a_server_without_tokens_is_refused_and_one_with_them_bounded_by_default() {
    let refused = Server::new(Local::new().ports, ServerConfig::new(Vec::new()));
    assert!(matches!(refused, Err(HttpStoreError::NoTokens)));
    let config = ServerConfig::new(vec![(Scope::Read, token(Scope::Read))]);
    assert_eq!(
        (config.body_max(), config.connections_max, config.read_wait),
        (64 << 20, 64, Duration::from_secs(30))
    );
    let zero = config.clone().with_body_max(0).unwrap_err();
    assert!(matches!(zero, HttpStoreError::ZeroBodyMax), "{zero:?}");
    assert_eq!(
        zero.to_string(),
        "the store server's body_max must be at least 1 byte"
    );
    assert_eq!(config.with_body_max(64).unwrap().body_max(), 64);
}
