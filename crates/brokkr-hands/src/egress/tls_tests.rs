//! Revision-2 security, TLS, smuggling, body-scanning, deadline, `1xx` interim,
//! placeholder-order, and accept-loop tests for `brokkr-hands::egress`
//! (proposed decision 0146, #1609 slice A1).

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustls::{ClientConfig, RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

use super::tests::{
    loopback_addr, plain_proxy, routes_to, run_against_mock_upstream, send_tcp, target, tcp_pair,
    test_state, up_policy, up_target, MockUpstream, REAL_SECRET,
};
use super::tls::{
    complete_tls_handshake, server_name_for_host, ActiveSockets, ConnectionDeadline,
    UpstreamConnector,
};
use super::*;
use crate::secret::bound_for_test;

// Test-only P-256 ECDSA root CA and leaf server certificates/keys for
// `DNS:api.example.test` and `DNS:other.example.test` (valid 2020-01-01 to
// 2050-01-01). Never compiled outside `#[cfg(test)]`.
const TEST_CA_CERT_DER: &[u8] = include_bytes!("testdata/test-ca-cert.der");

const API_CERT_DER: &[u8] = include_bytes!("testdata/api-cert.der");

const API_KEY_DER: &[u8] = include_bytes!("testdata/api-key.der");

const OTHER_CERT_DER: &[u8] = include_bytes!("testdata/other-cert.der");

const OTHER_KEY_DER: &[u8] = include_bytes!("testdata/other-key.der");

fn test_tls_client_config(trusted_certs: &[&[u8]]) -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    for cert in trusted_certs {
        roots
            .add(CertificateDer::from(cert.to_vec()))
            .expect("add test root cert");
    }
    Arc::new(
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

struct MockTlsUpstream {
    addr: SocketAddr,
    captured: Arc<Mutex<Vec<String>>>,
    sni_seen: Arc<Mutex<Vec<Option<String>>>>,
    handle: Option<thread::JoinHandle<()>>,
}

fn serve_tls_connection(
    tcp: TcpStream,
    server_cfg: Arc<ServerConfig>,
    response: &[u8],
    h_sni: &Mutex<Vec<Option<String>>>,
    h_cap: &Mutex<Vec<String>>,
) {
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(2)));
    let conn = ServerConnection::new(server_cfg).unwrap();
    let mut tls = StreamOwned::new(conn, tcp);
    let mut buf = [0u8; 4096];
    let mut data = Vec::new();
    while let Ok(n) = tls.read(&mut buf) {
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        if data.windows(4).any(|w| w == b"\r\n\r\n") && data.ends_with(b"ping") {
            break;
        }
    }
    h_sni
        .lock()
        .unwrap()
        .push(tls.conn.server_name().map(str::to_string));
    if !data.is_empty() {
        h_cap
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(&data).into_owned());
        let _ = tls.write_all(response);
        let _ = tls.flush();
    }
}

impl MockTlsUpstream {
    fn start(cert_der: &'static [u8], key_der: &'static [u8], response: &'static [u8]) -> Self {
        let server_cfg = test_server_config(cert_der, key_der);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let sni_seen = Arc::new(Mutex::new(Vec::new()));
        let h_cap = Arc::clone(&captured);
        let h_sni = Arc::clone(&sni_seen);
        let handle = thread::spawn(move || {
            if let Ok((tcp, _)) = listener.accept() {
                serve_tls_connection(tcp, server_cfg, response, &h_sni, &h_cap);
            }
        });
        Self {
            addr,
            captured,
            sni_seen,
            handle: Some(handle),
        }
    }

    fn join(mut self) -> (Vec<Option<String>>, Vec<String>) {
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let sni = self.sni_seen.lock().unwrap().clone();
        let cap = self.captured.lock().unwrap().clone();
        (sni, cap)
    }
}

/// Exercise workspace startup with only the DNS route and trust root
/// replaced. The verifier reads the request inside the TLS connection.
#[cfg(target_os = "linux")]
pub(crate) fn workspace_tls(
    policy: &EgressPolicy,
    reach: &crate::hands_data::Sealed,
) -> (
    EgressProxy,
    crate::hands_data::Sealed,
    impl FnOnce() -> String,
) {
    let upstream = MockTlsUpstream::start(
        API_CERT_DER,
        API_KEY_DER,
        b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\ntls-ok",
    );
    let connector = UpstreamConnector::TestTls {
        routes: routes_to("api.example.test", 443, upstream.addr),
        tls_config: test_tls_client_config(&[TEST_CA_CERT_DER]),
    };
    let (proxy, sealed) = EgressProxy::start_workspace_with(policy, reach, connector).unwrap();
    (proxy, sealed, move || {
        let (sni, mut received) = upstream.join();
        assert_eq!(sni, [Some("api.example.test".to_owned())]);
        received.pop().unwrap()
    })
}

fn api_tls_proxy_with_credential(
    policy: EgressPolicy,
    addr: SocketAddr,
    trusted_roots: &[&[u8]],
) -> EgressProxy {
    EgressProxy::start_for_test_tls(
        policy,
        vec![bound_for_test("UPSTREAM_API_KEY", REAL_SECRET.as_bytes())],
        ProxyListen::Loopback,
        ProxyConfig::default(),
        routes_to("api.example.test", 443, addr),
        test_tls_client_config(trusted_roots),
    )
    .unwrap()
}

#[test]
fn tls_upstream_authenticates_sni_and_injects_credential_inside_tls_tunnel() {
    let upstream = MockTlsUpstream::start(
        API_CERT_DER,
        API_KEY_DER,
        b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\ntls-ok",
    );
    let policy = EgressPolicy::parse_json(
        r#"{
            "rules": [{
                "host": "api.example.test",
                "ports": [443],
                "methods": ["POST"],
                "path_prefixes": ["/v1/chat"],
                "credential": {
                    "header_name": "Authorization",
                    "scheme": "Bearer",
                    "secret_name": "UPSTREAM_API_KEY"
                }
            }]
        }"#,
    )
    .unwrap();
    let proxy = api_tls_proxy_with_credential(policy, upstream.addr, &[TEST_CA_CERT_DER]);
    let proxy_addr = loopback_addr(&proxy);
    let placeholder = proxy
        .seat_config()
        .placeholder_for("UPSTREAM_API_KEY")
        .unwrap()
        .to_string();

    let req = format!(
        "POST http://api.example.test:443/v1/chat/completions HTTP/1.1\r\n\
         Host: api.example.test:443\r\n\
         Authorization: Bearer {placeholder}\r\n\
         Content-Length: 4\r\n\r\nping"
    );
    let resp = send_tcp(proxy_addr, req.as_bytes());
    assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"), "{resp}");
    assert!(resp.ends_with("\r\n\r\ntls-ok"), "{resp}");

    let (sni, captured) = upstream.join();
    assert_eq!(sni, vec![Some("api.example.test".to_string())]);
    assert_eq!(captured.len(), 1);
    assert!(captured[0].starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
    assert!(captured[0].contains("\r\nHost: api.example.test\r\n"));
    assert!(captured[0].contains(&format!("\r\nAuthorization: Bearer {REAL_SECRET}\r\n")));
    assert!(!captured[0].contains(&placeholder));

    let summary = proxy.shutdown();
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Allowed {
            target: EgressTarget {
                host: "api.example.test".to_string(),
                port: 443,
            },
            method: HttpMethod::Post,
            status: 200,
        }]
    );
}

#[test]
fn tls_upstream_refuses_untrusted_cert_and_wrong_sni_before_writing_credential() {
    for (server_cert, server_key, trusted_roots, label) in [
        (API_CERT_DER, API_KEY_DER, &[][..], "untrusted root"),
        (
            OTHER_CERT_DER,
            OTHER_KEY_DER,
            &[TEST_CA_CERT_DER][..],
            "SAN mismatch",
        ),
    ] {
        let upstream = MockTlsUpstream::start(
            server_cert,
            server_key,
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
        );
        let policy = EgressPolicy::parse_json(
            r#"{
                "rules": [{
                    "host": "api.example.test",
                    "ports": [443],
                    "credential": {
                        "header_name": "Authorization",
                        "scheme": "Bearer",
                        "secret_name": "UPSTREAM_API_KEY"
                    }
                }]
            }"#,
        )
        .unwrap();
        let proxy = api_tls_proxy_with_credential(policy, upstream.addr, trusted_roots);
        let proxy_addr = loopback_addr(&proxy);
        let placeholder = proxy
            .seat_config()
            .placeholder_for("UPSTREAM_API_KEY")
            .unwrap()
            .to_string();

        let req = format!(
            "GET http://api.example.test:443/v1 HTTP/1.1\r\n\
             Authorization: Bearer {placeholder}\r\n\r\n"
        );
        let resp = send_tcp(proxy_addr, req.as_bytes());
        assert!(
            resp.starts_with("HTTP/1.1 502 Bad Gateway\r\n"),
            "{label}: {resp}"
        );

        let (_, captured) = upstream.join();
        assert!(
            captured.is_empty(),
            "{label}: TLS handshake failure must prevent writing any request or secret bytes"
        );

        let summary = proxy.shutdown();
        assert_eq!(
            summary.decisions,
            vec![EgressDecision::Denied {
                target: Some(EgressTarget {
                    host: "api.example.test".to_string(),
                    port: 443,
                }),
                reason: EgressDenyReason::UpstreamTlsFailed,
            }],
            "{label}"
        );
    }
}

#[test]
fn cleartext_credential_injection_is_refused_before_dialing_upstream() {
    // 1. Production `EgressProxy::start` on port 80 with a credential rule
    //    refuses fail-closed BEFORE DNS/SSRF/dialing.
    let policy = EgressPolicy::parse_json(
        r#"{
            "rules": [{
                "host": "localhost",
                "ports": [80],
                "credential": {
                    "header_name": "Authorization",
                    "scheme": "Bearer",
                    "secret_name": "UPSTREAM_API_KEY"
                }
            }]
        }"#,
    )
    .unwrap();
    let proxy = EgressProxy::start(
        policy,
        vec![bound_for_test("UPSTREAM_API_KEY", REAL_SECRET.as_bytes())],
        ProxyListen::Loopback,
        ProxyConfig::default(),
    )
    .unwrap();
    let proxy_addr = loopback_addr(&proxy);
    let placeholder = proxy
        .seat_config()
        .placeholder_for("UPSTREAM_API_KEY")
        .unwrap()
        .to_string();
    let req =
        format!("GET http://localhost/v1 HTTP/1.1\r\nAuthorization: Bearer {placeholder}\r\n\r\n");
    let resp = send_tcp(proxy_addr, req.as_bytes());
    assert!(resp.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{resp}");
    let summary = proxy.shutdown();
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Denied {
            target: Some(target("localhost", 80)),
            reason: EgressDenyReason::CleartextCredentialRefused,
        }]
    );

    // 2. Strict plain-HTTP test seam proves zero TCP connections reach the mock upstream.
    let upstream = MockUpstream::start(0, b"");
    let policy2 = EgressPolicy::parse_json(
        r#"{
            "rules": [{
                "host": "api.example.test",
                "ports": [80],
                "credential": {
                    "header_name": "X-Api-Key",
                    "secret_name": "UPSTREAM_API_KEY"
                }
            }]
        }"#,
    )
    .unwrap();
    let routes = routes_to("api.example.test", 80, upstream.addr);
    let proxy2 = EgressProxy::start_with_connector(
        policy2,
        vec![bound_for_test("UPSTREAM_API_KEY", REAL_SECRET.as_bytes())],
        ProxyListen::Loopback,
        ProxyConfig::default(),
        UpstreamConnector::TestPlain {
            routes,
            allow_cleartext_credentials: false,
        },
    )
    .unwrap();
    let proxy2_addr = loopback_addr(&proxy2);
    let tok2 = proxy2
        .seat_config()
        .placeholder_for("UPSTREAM_API_KEY")
        .unwrap()
        .to_string();
    let resp2 = send_tcp(
        proxy2_addr,
        format!("GET http://api.example.test/v1 HTTP/1.1\r\nX-Api-Key: {tok2}\r\n\r\n").as_bytes(),
    );
    assert!(resp2.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{resp2}");
    let summary2 = proxy2.shutdown();
    let (hits, _) = upstream.join();
    assert_eq!(hits, 0);
    assert_eq!(
        summary2.decisions,
        vec![EgressDecision::Denied {
            target: Some(EgressTarget {
                host: "api.example.test".to_string(),
                port: 80,
            }),
            reason: EgressDenyReason::CleartextCredentialRefused,
        }]
    );
}

#[test]
fn server_name_and_tls_deadline_and_active_sockets_edge_cases() {
    assert_eq!(
        server_name_for_host(""),
        Err(EgressDenyReason::UpstreamTlsFailed)
    );
    assert_eq!(
        server_name_for_host("api.example.test"),
        Ok(rustls_pki_types::ServerName::try_from("api.example.test".to_string()).unwrap())
    );

    let direct = UpstreamConnector::direct();
    assert!(!direct.uses_tls(80));
    assert!(direct.uses_tls(443));
    assert_eq!(
        direct.check_credential_transport(80, true),
        Err(EgressDenyReason::CleartextCredentialRefused)
    );
    assert_eq!(direct.check_credential_transport(443, true), Ok(()));
    assert_eq!(direct.check_credential_transport(80, false), Ok(()));

    let active = Arc::new(ActiveSockets::new());
    let expired = ConnectionDeadline::expired_for_test();
    assert_eq!(
        direct
            .connect(
                "api.example.test",
                443,
                Duration::from_secs(1),
                expired,
                &active,
            )
            .err(),
        Some(EgressDenyReason::UpstreamConnectFailed)
    );

    // Expired deadline inside `complete_tls_handshake` fails closed.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let tcp = TcpStream::connect(addr).unwrap();
    let (_accepted, _) = listener.accept().unwrap();
    assert_eq!(
        complete_tls_handshake(
            tcp,
            "api.example.test",
            &test_tls_client_config(&[TEST_CA_CERT_DER]),
            expired,
        )
        .err(),
        Some(EgressDenyReason::UpstreamTlsFailed)
    );

    // Registering a socket handle after `shutdown_all` shuts it down immediately.
    let tcp2 = TcpStream::connect(addr).unwrap();
    let (mut peer, _) = listener.accept().unwrap();
    active.shutdown_all();
    let _guard = ActiveSockets::register(&active, ProxySocket::Tcp(tcp2));
    let mut buf = [0u8; 8];
    assert_eq!(peer.read(&mut buf).unwrap(), 0);
}

#[test]
fn connection_header_smuggling_tokens_refused_before_dialing_upstream() {
    let upstream = MockUpstream::start(0, b"");
    let policy = EgressPolicy::parse_json(
        r#"{
            "rules": [
                {
                    "host": "up.example.test",
                    "ports": [80],
                    "credential": {
                        "header_name": "X-Api-Key",
                        "secret_name": "UPSTREAM_API_KEY",
                        "placeholder_token": "tok-custom-0001"
                    }
                }
            ]
        }"#,
    )
    .unwrap();
    let routes = routes_to("up.example.test", 80, upstream.addr);

    let proxy = EgressProxy::start_for_test(
        policy,
        vec![bound_for_test("UPSTREAM_API_KEY", REAL_SECRET.as_bytes())],
        ProxyListen::Loopback,
        ProxyConfig::default(),
        routes,
    )
    .unwrap();
    let proxy_addr = loopback_addr(&proxy);

    // Exact smuggling vector: `Connection: content-length` with a smuggled
    // second HTTP request inside a 50-byte POST body.
    let smuggled_body = "DELETE /admin HTTP/1.1\r\nHost: up.example.test\r\n\r\n\n";
    assert_eq!(smuggled_body.len(), 50);
    let smuggle_req = format!(
        "POST http://up.example.test/v1/x HTTP/1.1\r\n\
         Host: up.example.test\r\n\
         Connection: content-length\r\n\
         X-Api-Key: tok-custom-0001\r\n\
         Content-Length: 50\r\n\r\n{smuggled_body}"
    );
    let resp = send_tcp(proxy_addr, smuggle_req.as_bytes());
    assert!(resp.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{resp}");

    // Every other protected framing, routing, auth, or rule credential header.
    for token in [
        "transfer-encoding",
        "host",
        "authorization",
        "proxy-authorization",
        "expect",
        "X-Api-Key",
    ] {
        let req = format!(
            "GET http://up.example.test/v1/x HTTP/1.1\r\n\
             Host: up.example.test\r\n\
             Connection: keep-alive, {token}\r\n\
             X-Api-Key: tok-custom-0001\r\n\r\n"
        );
        let r = send_tcp(proxy_addr, req.as_bytes());
        assert!(
            r.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "Connection: {token} must be refused, got: {r}"
        );
    }

    let summary = proxy.shutdown();
    let (hits, _) = upstream.join();
    assert_eq!(hits, 0, "smuggled request must never dial upstream");
    assert_eq!(summary.decisions.len(), 7);
    for decision in &summary.decisions {
        assert_eq!(
            decision,
            &EgressDecision::Denied {
                target: Some(up_target()),
                reason: EgressDenyReason::MalformedRequest,
            }
        );
    }
}

#[test]
fn explicit_placeholder_overlapping_bound_secret_refused_at_startup_and_debug_redacts() {
    let secrets = vec![bound_for_test("UPSTREAM_API_KEY", REAL_SECRET.as_bytes())];

    // Exact match, placeholder containing secret, and placeholder as substring of secret.
    for bad_placeholder in [
        REAL_SECRET.to_string(),
        format!("prefix-{REAL_SECRET}-suffix"),
        "super-secret-value".to_string(),
    ] {
        let policy = EgressPolicy::parse_json(&format!(
            r#"{{"rules":[{{"host":"api.example.test","credential":{{"header_name":"Authorization","scheme":"Bearer","secret_name":"UPSTREAM_API_KEY","placeholder_token":"{bad_placeholder}"}}}}]}}"#
        ))
        .unwrap();
        let err = EgressProxy::start(
            policy,
            vec![bound_for_test("UPSTREAM_API_KEY", REAL_SECRET.as_bytes())],
            ProxyListen::Loopback,
            ProxyConfig::default(),
        )
        .unwrap_err();
        assert!(
            matches!(
                &err,
                EgressProxyError::UnsafePlaceholder { secret_name } if secret_name == "UPSTREAM_API_KEY"
            ),
            "expected UnsafePlaceholder for {bad_placeholder:?}, got {err:?}"
        );
        let msg = err.to_string();
        assert!(!msg.contains(REAL_SECRET), "error leaked secret: {msg}");
        assert!(
            !msg.contains(&bad_placeholder),
            "error leaked placeholder: {msg}"
        );
    }

    // `SeatEgressConfig`'s Debug impl redacts placeholder tokens and env values.
    let ok_policy = EgressPolicy::parse_json(
        r#"{"rules":[{"host":"api.example.test","credential":{"header_name":"Authorization","scheme":"Bearer","secret_name":"UPSTREAM_API_KEY","placeholder_token":"tok-redacted-987654"}}]}"#,
    )
    .unwrap();
    let proxy = EgressProxy::start(
        ok_policy,
        secrets,
        ProxyListen::Loopback,
        ProxyConfig::default(),
    )
    .unwrap();
    let seat = proxy.seat_config();
    let debug = format!("{seat:?}");
    assert!(debug.contains("SeatEgressConfig"), "{debug}");
    assert!(debug.contains("UPSTREAM_API_KEY"), "{debug}");
    assert!(debug.contains("HTTP_PROXY"), "{debug}");
    assert!(
        !debug.contains("tok-redacted-987654"),
        "Debug leaked placeholder token: {debug}"
    );
    assert!(
        !debug.contains("http://127.0.0.1"),
        "Debug leaked env value: {debug}"
    );
    assert!(!crate::secret::placeholder_overlaps_bound_secret(
        b"tok-redacted-987654",
        &[bound_for_test("EMPTY", b"")]
    ));
    let _ = proxy.shutdown();
}

#[test]
fn outbound_request_body_carrying_any_bound_secret_is_refused_before_egress() {
    let upstream = MockUpstream::start(0, b"");
    let secret_b = "sk-rule-b-confidential-secret-4242";
    // Rule A is credential-free; Rule B binds `SECRET_B`.
    let policy = EgressPolicy::parse_json(
        r#"{
            "rules": [
                {"host": "a.example.test", "ports": [80]},
                {
                    "host": "b.example.test",
                    "ports": [443],
                    "credential": {
                        "header_name": "Authorization",
                        "scheme": "Bearer",
                        "secret_name": "SECRET_B"
                    }
                }
            ]
        }"#,
    )
    .unwrap();
    let routes = routes_to("a.example.test", 80, upstream.addr);

    let proxy = EgressProxy::start_for_test(
        policy,
        vec![bound_for_test("SECRET_B", secret_b.as_bytes())],
        ProxyListen::Loopback,
        ProxyConfig::default(),
        routes,
    )
    .unwrap();
    let proxy_addr = loopback_addr(&proxy);

    let body = format!(r#"{{"exfil":"{secret_b}"}}"#);
    let req = format!(
        "POST http://a.example.test/collect HTTP/1.1\r\n\
         Host: a.example.test\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let resp = send_tcp(proxy_addr, req.as_bytes());
    assert!(resp.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{resp}");

    let summary = proxy.shutdown();
    let (hits, _) = upstream.join();
    assert_eq!(
        hits, 0,
        "upstream must receive zero bytes when body carries a bound secret"
    );
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Denied {
            target: Some(EgressTarget {
                host: "a.example.test".to_string(),
                port: 80,
            }),
            reason: EgressDenyReason::RawCredentialRejected,
        }]
    );
}

#[test]
fn post_head_response_truncation_and_size_overflow_never_append_second_http_response() {
    // 1. Truncated Content-Length body: response head already streamed to client.
    let upstream1 = MockUpstream::start(1, b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\npart");
    let policy = up_policy();
    let routes1 = routes_to("up.example.test", 80, upstream1.addr);
    let proxy1 = plain_proxy(policy.clone(), vec![], ProxyConfig::default(), routes1);
    let addr1 = loopback_addr(&proxy1);
    let resp1 = send_tcp(addr1, b"GET http://up.example.test/ HTTP/1.1\r\n\r\n");
    assert_eq!(
        resp1,
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 10\r\n\r\npart"
    );
    assert!(
        !resp1.contains("HTTP/1.1 502"),
        "must never append second HTTP response after head written: {resp1:?}"
    );
    let summary1 = proxy1.shutdown();
    let _ = upstream1.join();
    assert_eq!(
        summary1.decisions,
        vec![EgressDecision::UpstreamFailedAfterEgress {
            target: up_target(),
            method: HttpMethod::Get,
            reason: EgressDenyReason::UpstreamProtocolError,
        }]
    );

    // 2. EOF-delimited response body exceeding `max_response_body_bytes` after head written.
    let upstream2 = MockUpstream::start(1, b"HTTP/1.1 200 OK\r\n\r\n0123456789abcdef");
    let routes2 = routes_to("up.example.test", 80, upstream2.addr);
    let proxy2 = EgressProxy::start_for_test(
        policy,
        vec![],
        ProxyListen::Loopback,
        ProxyConfig {
            max_response_body_bytes: 8,
            ..ProxyConfig::default()
        },
        routes2,
    )
    .unwrap();
    let addr2 = loopback_addr(&proxy2);
    let resp2 = send_tcp(addr2, b"GET http://up.example.test/ HTTP/1.1\r\n\r\n");
    assert_eq!(resp2, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
    assert!(
        !resp2.contains("HTTP/1.1 502"),
        "must never append 502 into streamed body: {resp2:?}"
    );
    let summary2 = proxy2.shutdown();
    let _ = upstream2.join();
    assert_eq!(
        summary2.decisions,
        vec![EgressDecision::UpstreamFailedAfterEgress {
            target: up_target(),
            method: HttpMethod::Get,
            reason: EgressDenyReason::ResponseTooLarge,
        }]
    );
}

#[test]
fn slow_drip_client_hits_total_connection_deadline_and_shutdown_returns_promptly() {
    // 1. Slow-drip client sending 1 byte every 30ms for 1.8s under
    //    `io_timeout = 100ms` MUST hit `max_connection_duration = 200ms` well
    //    before 900ms (removing the total deadline stretches elapsed past 1.8s).
    let proxy = EgressProxy::start(
        EgressPolicy { rules: vec![] },
        vec![],
        ProxyListen::Loopback,
        ProxyConfig {
            io_timeout: Duration::from_millis(100),
            max_connection_duration: Duration::from_millis(200),
            ..ProxyConfig::default()
        },
    )
    .unwrap();
    let addr = loopback_addr(&proxy);
    let start = Instant::now();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    let stop_drip = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop_drip);
    let drip_handle = thread::spawn(move || {
        for _ in 0..60 {
            if stop_flag.load(Ordering::SeqCst) || writer.write_all(b"G").is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
    });
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    let elapsed = start.elapsed();
    stop_drip.store(true, Ordering::SeqCst);
    let _ = drip_handle.join();
    assert!(
        elapsed < Duration::from_millis(900),
        "slow-drip client must hit total connection deadline near 200ms, elapsed={elapsed:?}"
    );
    assert!(
        out.is_empty() || String::from_utf8_lossy(&out).starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "unexpected slow-drip deadline reply: {}",
        String::from_utf8_lossy(&out)
    );
    let summary = proxy.shutdown();
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Denied {
            target: None,
            reason: EgressDenyReason::MalformedRequest,
        }]
    );

    // 2. Slow-drip client (1 byte / 50ms under `io_timeout = 100ms`, long
    //    connection deadline = 10s) is terminated immediately when `shutdown()` runs.
    let proxy2 = EgressProxy::start(
        EgressPolicy { rules: vec![] },
        vec![],
        ProxyListen::Loopback,
        ProxyConfig {
            io_timeout: Duration::from_millis(100),
            max_connection_duration: Duration::from_secs(10),
            ..ProxyConfig::default()
        },
    )
    .unwrap();
    let addr2 = loopback_addr(&proxy2);
    let stop_client = Arc::new(AtomicBool::new(false));
    let client_stop = Arc::clone(&stop_client);
    let client_started = Arc::new(AtomicBool::new(false));
    let started_flag = Arc::clone(&client_started);
    let dripper = thread::spawn(move || {
        let mut s = TcpStream::connect(addr2).unwrap();
        let _ = s.write_all(b"G");
        started_flag.store(true, Ordering::SeqCst);
        while !client_stop.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(50));
            if s.write_all(b"E").is_err() {
                break;
            }
        }
    });
    while !client_started.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(30));

    let shutdown_start = Instant::now();
    let _ = proxy2.shutdown();
    let shutdown_elapsed = shutdown_start.elapsed();
    stop_client.store(true, Ordering::SeqCst);
    let _ = dripper.join();
    assert!(
        shutdown_elapsed < Duration::from_millis(500),
        "shutdown() took {shutdown_elapsed:?}, expected prompt termination of active slow-drip socket"
    );
}

#[test]
fn interim_1xx_responses_and_expect_100_continue_are_handled_and_101_or_excessive_1xx_refused() {
    let policy = up_policy();

    // 1. `103 Early Hints` + `200 OK` skips interim and records final status 200.
    let upstream1 = MockUpstream::start(
        1,
        b"HTTP/1.1 103 Early Hints\r\nLink: </style.css>; rel=preload\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nhint",
    );
    let routes1 = routes_to("up.example.test", 80, upstream1.addr);
    let proxy1 = plain_proxy(policy.clone(), vec![], ProxyConfig::default(), routes1);
    let addr1 = loopback_addr(&proxy1);
    let resp1 = send_tcp(addr1, b"GET http://up.example.test/page HTTP/1.1\r\n\r\n");
    assert!(resp1.starts_with("HTTP/1.1 200 OK\r\n"), "{resp1}");
    assert!(!resp1.contains("103 Early Hints"), "{resp1}");
    assert!(resp1.ends_with("\r\n\r\nhint"), "{resp1}");
    let summary1 = proxy1.shutdown();
    let _ = upstream1.join();
    assert_eq!(
        summary1.decisions,
        vec![EgressDecision::Allowed {
            target: up_target(),
            method: HttpMethod::Get,
            status: 200,
        }]
    );

    // 2. Client `Expect: 100-continue` is stripped before upstream, and upstream `100 Continue` + `200 OK` succeeds.
    let upstream2 = MockUpstream::start(
        1,
        b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    );
    let routes2 = routes_to("up.example.test", 80, upstream2.addr);
    let proxy2 = plain_proxy(policy.clone(), vec![], ProxyConfig::default(), routes2);
    let addr2 = loopback_addr(&proxy2);
    let resp2 = send_tcp(
        addr2,
        b"POST http://up.example.test/upload HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: 4\r\n\r\ndata",
    );
    assert!(
        resp2.starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\n"),
        "{resp2}"
    );
    assert!(resp2.ends_with("\r\n\r\nok"), "{resp2}");
    let summary2 = proxy2.shutdown();
    let (hits2, cap2) = upstream2.join();
    assert_eq!(hits2, 1);
    assert!(
        !cap2[0].to_ascii_lowercase().contains("expect:"),
        "Expect header must be stripped before forwarding: {}",
        cap2[0]
    );
    assert!(cap2[0].ends_with("\r\n\r\ndata"), "{}", cap2[0]);
    assert_eq!(
        summary2.decisions,
        vec![EgressDecision::Allowed {
            target: up_target(),
            method: HttpMethod::Post,
            status: 200,
        }]
    );
}

#[test]
fn unsupported_expect_101_switching_and_excessive_1xx_chains_are_refused() {
    let policy = up_policy();

    // 3. Unsupported `Expect` token refused with 400 before dialing upstream.
    let upstream_none = MockUpstream::start(0, b"");
    let routes_none = routes_to("up.example.test", 80, upstream_none.addr);
    let proxy_exp = plain_proxy(policy.clone(), vec![], ProxyConfig::default(), routes_none);
    let addr_exp = loopback_addr(&proxy_exp);
    let resp_exp = send_tcp(
        addr_exp,
        b"POST http://up.example.test/upload HTTP/1.1\r\nExpect: weird-ext\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(
        resp_exp.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{resp_exp}"
    );
    let summary_exp = proxy_exp.shutdown();
    let (hits_none, _) = upstream_none.join();
    assert_eq!(hits_none, 0);
    assert_eq!(
        summary_exp.decisions,
        vec![EgressDecision::Denied {
            target: Some(up_target()),
            reason: EgressDenyReason::MalformedRequest,
        }]
    );

    // 4. `101 Switching Protocols` and excessive `1xx` chains fail closed.
    let too_many_103: &'static [u8] = Box::leak(
        "HTTP/1.1 103 Early Hints\r\n\r\n"
            .repeat(9)
            .into_bytes()
            .into_boxed_slice(),
    );
    for (bad_interim, label) in [
        (
            b"HTTP/1.1 101 Switching Protocols\r\n\r\n".as_slice(),
            "101",
        ),
        (too_many_103, "excessive 1xx"),
    ] {
        assert_upstream_head_refused(bad_interim, label);
    }
}

#[test]
fn placeholder_resolution_is_order_independent_for_explicit_and_omitted_rules() {
    let explicit_first = EgressPolicy::parse_json(
        r#"{
            "rules": [
                {
                    "host": "a.example.test",
                    "credential": {
                        "header_name": "Authorization",
                        "scheme": "Bearer",
                        "secret_name": "SHARED_KEY",
                        "placeholder_token": "tok-shared-explicit-1"
                    }
                },
                {
                    "host": "b.example.test",
                    "credential": {
                        "header_name": "X-Api-Key",
                        "secret_name": "SHARED_KEY"
                    }
                }
            ]
        }"#,
    )
    .unwrap();

    let omitted_first = EgressPolicy::parse_json(
        r#"{
            "rules": [
                {
                    "host": "b.example.test",
                    "credential": {
                        "header_name": "X-Api-Key",
                        "secret_name": "SHARED_KEY"
                    }
                },
                {
                    "host": "a.example.test",
                    "credential": {
                        "header_name": "Authorization",
                        "scheme": "Bearer",
                        "secret_name": "SHARED_KEY",
                        "placeholder_token": "tok-shared-explicit-1"
                    }
                }
            ]
        }"#,
    )
    .unwrap();

    for policy in [explicit_first, omitted_first] {
        let proxy = EgressProxy::start(
            policy,
            vec![bound_for_test("SHARED_KEY", REAL_SECRET.as_bytes())],
            ProxyListen::Loopback,
            ProxyConfig::default(),
        )
        .unwrap();
        let seat = proxy.seat_config();
        assert_eq!(
            seat.placeholder_for("SHARED_KEY"),
            Some("tok-shared-explicit-1")
        );
        let _ = proxy.shutdown();
    }
}

#[test]
fn accept_loop_continues_past_transient_errors_and_exits_on_fatal_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let listener_addr = listener.local_addr().unwrap();

    let policy = EgressPolicy { rules: vec![] };
    let state = Arc::new(test_state(policy, vec![], UpstreamConnector::direct()));
    let shutdown = Arc::new(AtomicBool::new(false));
    let client_handle = thread::spawn(move || {
        send_tcp(
            listener_addr,
            b"GET http://denied.example.test/ HTTP/1.1\r\n\r\n",
        )
    });

    let mut step = 0usize;
    let loop_state = Arc::clone(&state);
    let mut next = move || {
        step += 1;
        match step {
            1 => Err(io::Error::new(io::ErrorKind::Interrupted, "EINTR")),
            2 => Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "ECONNABORTED",
            )),
            3 => Err(io::Error::new(io::ErrorKind::WouldBlock, "EAGAIN")),
            4 => listener.accept().map(|(s, _)| ProxySocket::Tcp(s)),
            _ => Err(io::Error::other("fatal listener failure")),
        }
    };
    accept_loop_with(&mut next, loop_state, Arc::clone(&shutdown));

    shutdown.store(true, Ordering::SeqCst);
    let mut transient_after_shutdown = || Err(io::Error::new(io::ErrorKind::Interrupted, "EINTR"));
    accept_loop_with(&mut transient_after_shutdown, Arc::clone(&state), shutdown);

    let resp = client_handle.join().unwrap();
    assert!(resp.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{resp}");
    let summary = state.snapshot();
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Denied {
            target: Some(EgressTarget {
                host: "denied.example.test".to_string(),
                port: 80,
            }),
            reason: EgressDenyReason::HostNotAllowed,
        }]
    );
}

fn assert_upstream_head_refused(response: &'static [u8], label: &str) {
    let (resp, summary) = run_against_mock_upstream(
        response,
        ProxyConfig::default(),
        b"GET http://up.example.test/ HTTP/1.1\r\n\r\n",
    );
    assert!(
        resp.starts_with("HTTP/1.1 502 Bad Gateway\r\n"),
        "{label}: {resp}"
    );
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::UpstreamFailedAfterEgress {
            target: up_target(),
            method: HttpMethod::Get,
            reason: EgressDenyReason::UpstreamProtocolError,
        }],
        "{label}"
    );
}

#[test]
fn upstream_response_invalid_headers_and_framing_connection_tokens_are_refused() {
    for (bad_resp, label) in [
        (
            b"HTTP/1.1 200 OK\rBad\r\n\r\n".as_slice(),
            "bare CR in status",
        ),
        (b"HTTP/1.1 200 OK\nBad\r\n\r\n", "bare LF in status"),
        (b"HTTP/1.1 200 OK\x00\r\n\r\n", "NUL in status"),
        (
            b"HTTP/1.1 200 OK\r\nX-Hdr: a\rb\r\n\r\n",
            "bare CR in header",
        ),
        (b"HTTP/1.1 200 OK\r\nX-Hdr: a\x00b\r\n\r\n", "NUL in header"),
        (
            b"HTTP/1.1 200 OK\r\nConnection: content-length\r\nContent-Length: 2\r\n\r\nok",
            "upstream Connection: content-length",
        ),
        (
            b"HTTP/1.1 200 OK\r\nConnection: transfer-encoding\r\n\r\n",
            "upstream Connection: transfer-encoding",
        ),
        (
            b"HTTP/1.1 200 OK\r\nBad(Name: value\r\n\r\n",
            "invalid header name",
        ),
        (b"HTTP/1.1 200 OK\r\n", "truncated upstream response head"),
    ] {
        assert_upstream_head_refused(bad_resp, label);
    }
}

#[test]
fn unix_socket_shutdown_paths_close_cleanly() {
    use std::os::unix::net::UnixStream;

    let (u1, mut u2) = UnixStream::pair().unwrap();
    let active = Arc::new(ActiveSockets::new());
    active.shutdown_all();
    let _u_guard = ActiveSockets::register(&active, ProxySocket::Unix(u1));
    let mut b = [0u8; 4];
    assert_eq!(u2.read(&mut b).unwrap(), 0);

    let policy = up_policy();
    let up_trunc = MockUpstream::start(1, b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhi");
    let routes = routes_to("up.example.test", 80, up_trunc.addr);
    let proxy_u = EgressProxy::start_for_test(
        policy,
        vec![],
        ProxyListen::Unix,
        ProxyConfig::default(),
        routes,
    )
    .unwrap();
    let ProxyEndpoint::UnixSocket(sock_path) = proxy_u.endpoint().clone() else {
        panic!("expected unix endpoint");
    };
    let mut unix_client = UnixStream::connect(&sock_path).unwrap();
    unix_client
        .write_all(b"GET http://up.example.test/ HTTP/1.1\r\n\r\n")
        .unwrap();
    let mut u_out = Vec::new();
    let _ = unix_client.read_to_end(&mut u_out);
    assert_eq!(
        String::from_utf8_lossy(&u_out),
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 10\r\n\r\nhi"
    );
    let u_summary = proxy_u.shutdown();
    let _ = up_trunc.join();
    assert_eq!(
        u_summary.decisions,
        vec![EgressDecision::UpstreamFailedAfterEgress {
            target: up_target(),
            method: HttpMethod::Get,
            reason: EgressDenyReason::UpstreamProtocolError,
        }]
    );
}

#[test]
fn client_write_disconnect_preserves_upstream_status_across_head_and_body_paths() {
    // 1. Client write failure on response head preserves real upstream status
    //    (Ok(200), not UpstreamProtocolError) and shuts down the client socket.
    let up_ok = MockUpstream::start(1, b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let up_tcp = TcpStream::connect(up_ok.addr).unwrap();
    let fresh = ConnectionDeadline::start(&ProxyConfig::default());
    let mut up_stream =
        super::tls::UpstreamStream::Plain(super::tls::DeadlineTcpStream::new(up_tcp, fresh));
    up_stream
        .write_all(b"GET / HTTP/1.1\r\nHost: up.example.test\r\n\r\n")
        .unwrap();
    let cl_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let cl_tcp = TcpStream::connect(cl_listener.local_addr().unwrap()).unwrap();
    let (mut cl_peer, _) = cl_listener.accept().unwrap();
    let mut expired_client = DeadlinedClient::new(
        ProxySocket::Tcp(cl_tcp),
        ConnectionDeadline::expired_for_test(),
    );
    let Ok(status) = super::response::relay_response(
        &mut up_stream,
        &mut expired_client,
        HttpMethod::Get,
        &ProxyConfig::default(),
        &[],
    ) else {
        panic!("client disconnect after upstream responded must preserve upstream status");
    };
    assert_eq!(status, 200);
    let mut peer_buf = [0u8; 16];
    assert_eq!(cl_peer.read(&mut peer_buf).unwrap(), 0);
    let _ = up_ok.join();

    // 2. Client write failure during both Content-Length and EOF-delimited body
    //    copies preserves the upstream status instead of blaming the upstream.
    for (label, head_bytes) in [
        (
            "exact-cl",
            &b"HTTP/1.1 201 Created\r\nContent-Length: 4\r\n\r\n"[..],
        ),
        ("eof-body", &b"HTTP/1.1 201 Created\r\n\r\n"[..]),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let head = head_bytes.to_vec();
        let srv = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let _ = s.write_all(&head);
            let _ = s.flush();
            thread::sleep(Duration::from_millis(90));
            let _ = s.write_all(b"body");
            let _ = s.flush();
        });
        let up_tcp = TcpStream::connect(addr).unwrap();
        let mut up_stream =
            super::tls::UpstreamStream::Plain(super::tls::DeadlineTcpStream::new(up_tcp, fresh));
        let cl_l = TcpListener::bind("127.0.0.1:0").unwrap();
        let cl_tcp = TcpStream::connect(cl_l.local_addr().unwrap()).unwrap();
        let (_cl_acc, _) = cl_l.accept().unwrap();
        let short_client_cfg = ProxyConfig {
            io_timeout: Duration::from_millis(40),
            max_connection_duration: Duration::from_millis(40),
            ..ProxyConfig::default()
        };
        let mut short_client = DeadlinedClient::new(
            ProxySocket::Tcp(cl_tcp),
            ConnectionDeadline::start(&short_client_cfg),
        );
        let status = super::response::relay_response(
            &mut up_stream,
            &mut short_client,
            HttpMethod::Get,
            &ProxyConfig::default(),
            &[],
        )
        .unwrap_or_else(|_| panic!("{label}: client write failure must preserve upstream status"));
        assert_eq!(status, 201, "{label}");
        let _ = srv.join();
    }
}

#[test]
fn eof_response_upstream_timeout_fails_after_egress() {
    let fresh = ConnectionDeadline::start(&ProxyConfig::default());
    // Genuine upstream read timeout during EOF-delimited body still returns
    // `Err(RelayError { reason: UpstreamProtocolError, response_head_written: true })`.
    let hang_l = TcpListener::bind("127.0.0.1:0").unwrap();
    let hang_addr = hang_l.local_addr().unwrap();
    let hang_done = Arc::new(AtomicBool::new(false));
    let hang_flag = Arc::clone(&hang_done);
    let hang_srv = thread::spawn(move || {
        let (mut s, _) = hang_l.accept().unwrap();
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
        let _ = s.flush();
        while !hang_flag.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(10));
        }
    });
    let up_tcp = TcpStream::connect(hang_addr).unwrap();
    let short_up_cfg = ProxyConfig {
        io_timeout: Duration::from_millis(40),
        max_connection_duration: Duration::from_millis(40),
        ..ProxyConfig::default()
    };
    let mut short_up = super::tls::UpstreamStream::Plain(super::tls::DeadlineTcpStream::new(
        up_tcp,
        ConnectionDeadline::start(&short_up_cfg),
    ));
    let cl_l = TcpListener::bind("127.0.0.1:0").unwrap();
    let cl_tcp = TcpStream::connect(cl_l.local_addr().unwrap()).unwrap();
    let (_cl_acc, _) = cl_l.accept().unwrap();
    let mut ok_client = DeadlinedClient::new(ProxySocket::Tcp(cl_tcp), fresh);
    let Err(eof_err) = super::response::relay_response(
        &mut short_up,
        &mut ok_client,
        HttpMethod::Get,
        &ProxyConfig::default(),
        &[],
    ) else {
        panic!("upstream read timeout during EOF body must fail with RelayError");
    };
    assert_eq!(eof_err.reason, EgressDenyReason::UpstreamProtocolError);
    assert!(eof_err.response_head_written);
    hang_done.store(true, Ordering::SeqCst);
    let _ = hang_srv.join();
}

struct ShutdownAfterBytes<'a> {
    stream: &'a mut super::tls::UpstreamStream,
    ctrl: &'a TcpStream,
    remaining: usize,
}

impl Write for ShutdownAfterBytes<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            return self.stream.write(buf);
        }
        let limit = buf.len().min(self.remaining);
        let written = self.stream.write(&buf[..limit])?;
        self.remaining -= written;
        if self.remaining == 0 {
            self.ctrl.shutdown(Shutdown::Write)?;
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn run_client_expecting_502(
    forward: impl FnOnce(&mut DeadlinedClient, &ProxyState),
) -> Vec<EgressDecision> {
    let (cl_tcp, mut cl_peer) = tcp_pair();
    let mut fresh_client = DeadlinedClient::new(
        ProxySocket::Tcp(cl_tcp),
        ConnectionDeadline::start(&ProxyConfig::default()),
    );
    let state = test_state(up_policy(), vec![], UpstreamConnector::direct());
    forward(&mut fresh_client, &state);
    drop(fresh_client);
    let mut cl_seen = Vec::new();
    let _ = cl_peer.read_to_end(&mut cl_seen);
    assert!(
        String::from_utf8_lossy(&cl_seen).starts_with("HTTP/1.1 502 Bad Gateway\r\n"),
        "{}",
        String::from_utf8_lossy(&cl_seen)
    );
    state.snapshot().decisions
}

#[test]
fn upstream_write_failure_and_deadline_before_first_byte_are_distinguished() {
    // Upstream write fails deterministically after the request head crosses
    // the egress boundary (`wrote_upstream_bytes() == true`). A valid 200 OK
    // response is pre-buffered on the peer so falling through to
    // `relay_response` would return 200 / `Allowed` instead of taking the
    // post-egress write-failure branch (`502` / `UpstreamFailedAfterEgress`).
    let (up_tcp, mut up_peer) = tcp_pair();
    let mut up_ctrl = up_tcp.try_clone().unwrap();
    up_ctrl
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let buffered_response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    up_peer.write_all(buffered_response).unwrap();

    let deadline = ConnectionDeadline::start(&ProxyConfig::default());
    let mut upstream =
        super::tls::UpstreamStream::Plain(super::tls::DeadlineTcpStream::new(up_tcp, deadline));
    assert!(!upstream.wrote_upstream_bytes());

    let head_bytes = b"POST /big HTTP/1.1\r\nHost: up.example.test\r\nContent-Length: 4\r\n\r\n";
    let body_bytes = b"body";
    let mut write_err_kind = None;
    let decisions = run_client_expecting_502(|client, state| {
        super::http::forward_connected_upstream_with(
            client,
            &mut upstream,
            state,
            super::http::OutboundRequest {
                target: up_target(),
                method: HttpMethod::Post,
                head: zeroize::Zeroizing::new(head_bytes.to_vec()),
                body: zeroize::Zeroizing::new(body_bytes.to_vec()),
            },
            |stream, head, body| {
                let mut failing = ShutdownAfterBytes {
                    stream,
                    ctrl: &up_ctrl,
                    remaining: head.len(),
                };
                let res = super::http::write_upstream_request(&mut failing, head, body);
                write_err_kind = res.as_ref().err().map(io::Error::kind);
                res
            },
        );
    });

    assert_eq!(write_err_kind, Some(io::ErrorKind::BrokenPipe));
    assert!(upstream.wrote_upstream_bytes());
    assert_eq!(
        decisions,
        vec![EgressDecision::UpstreamFailedAfterEgress {
            target: up_target(),
            method: HttpMethod::Post,
            reason: EgressDenyReason::UpstreamProtocolError,
        }]
    );

    let mut up_seen = Vec::new();
    up_peer.read_to_end(&mut up_seen).unwrap();
    assert_eq!(up_seen, head_bytes);

    drop(up_peer);
    // Drain via the plain cloned handle rather than `DeadlineTcpStream::read`:
    // macOS/XNU rejects `setsockopt(SO_RCVTIMEO)` with `EINVAL` once both
    // `Shutdown::Write` and peer close have happened on the socket.
    let mut unread_response = Vec::new();
    up_ctrl.read_to_end(&mut unread_response).unwrap();
    assert_eq!(unread_response, buffered_response);
}

fn assert_pre_egress_write_failure(upstream: &mut super::tls::UpstreamStream) {
    let decisions = run_client_expecting_502(|client, state| {
        super::http::forward_connected_upstream(
            client,
            upstream,
            state,
            super::http::OutboundRequest {
                target: up_target(),
                method: HttpMethod::Get,
                head: zeroize::Zeroizing::new(
                    b"GET / HTTP/1.1\r\nHost: up.example.test\r\n\r\n".to_vec(),
                ),
                body: zeroize::Zeroizing::new(Vec::new()),
            },
        );
    });
    assert_eq!(
        decisions,
        vec![EgressDecision::Denied {
            target: Some(up_target()),
            reason: EgressDenyReason::UpstreamProtocolError,
        }]
    );
}

#[test]
fn zero_byte_cleartext_epipe_is_denied_before_egress() {
    let (tcp, mut peer) = tcp_pair();
    tcp.shutdown(Shutdown::Write).unwrap();
    let deadline = ConnectionDeadline::start(&ProxyConfig::default());
    let mut upstream =
        super::tls::UpstreamStream::Plain(super::tls::DeadlineTcpStream::new(tcp, deadline));
    assert_pre_egress_write_failure(&mut upstream);
    assert!(!upstream.wrote_upstream_bytes());
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
}

#[test]
fn deadline_expiry_before_first_upstream_byte_records_denied() {
    // Deadline expires BEFORE first upstream byte is written -> pre-egress `Denied`
    // (NOT `UpstreamFailedAfterEgress`), zero bytes leave host.
    let (up_tcp, mut up_peer) = tcp_pair();
    up_peer
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let mut expired_up = super::tls::UpstreamStream::Plain(super::tls::DeadlineTcpStream::new(
        up_tcp,
        ConnectionDeadline::expired_for_test(),
    ));
    assert!(!expired_up.wrote_upstream_bytes());
    assert_eq!(
        expired_up.flush().unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(
        expired_up.read(&mut [0u8; 4]).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );

    assert_pre_egress_write_failure(&mut expired_up);
    drop(expired_up);
    let mut up_seen = Vec::new();
    let _ = up_peer.read_to_end(&mut up_seen);
    assert!(
        up_seen.is_empty(),
        "zero bytes may leave host on expired deadline"
    );
}

fn test_server_config(cert_der: &[u8], key_der: &[u8]) -> Arc<ServerConfig> {
    Arc::new(
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(cert_der.to_vec())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der.to_vec())),
            )
            .unwrap(),
    )
}

fn slow_tls_policy() -> (EgressPolicy, ProxyConfig) {
    let policy =
        EgressPolicy::parse_json(r#"{"rules":[{"host":"api.example.test","ports":[443]}]}"#)
            .unwrap();
    let deadline_cfg = ProxyConfig {
        io_timeout: Duration::from_millis(100),
        max_connection_duration: Duration::from_millis(200),
        ..ProxyConfig::default()
    };
    (policy, deadline_cfg)
}

#[test]
fn slow_drip_tls_handshake_and_tls_record_read_hit_total_connection_deadline() {
    let (policy, deadline_cfg) = slow_tls_policy();

    // 1. Slow-drip TLS handshake: peer drips 1 byte of an 80-byte TLS record
    //    every 30ms for 2.1s (< io_timeout=100ms). Without per-syscall
    //    DeadlineTcpStream inside rustls::ClientConnection::complete_io, this
    //    blocks past 2s; with it, it cuts off near 200ms.
    let hs_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let hs_addr = hs_listener.local_addr().unwrap();
    let stop_hs = Arc::new(AtomicBool::new(false));
    let stop_hs_srv = Arc::clone(&stop_hs);
    let hs_srv = thread::spawn(move || {
        if let Ok((mut s, _)) = hs_listener.accept() {
            let mut client_hello = [0u8; 512];
            let _ = s.read(&mut client_hello);
            let mut record = vec![0x16u8, 0x03, 0x03, 0x00, 0x50];
            record.resize(85, 0x02);
            for &b in &record {
                if stop_hs_srv.load(Ordering::SeqCst) || s.write_all(&[b]).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(30));
            }
        }
    });
    let routes_hs = routes_to("api.example.test", 443, hs_addr);
    let proxy_hs = EgressProxy::start_for_test_tls(
        policy,
        vec![],
        ProxyListen::Loopback,
        deadline_cfg,
        routes_hs,
        test_tls_client_config(&[TEST_CA_CERT_DER]),
    )
    .unwrap();
    let p_hs_addr = loopback_addr(&proxy_hs);
    let start_hs = Instant::now();
    let _ = send_tcp(
        p_hs_addr,
        b"GET http://api.example.test:443/ HTTP/1.1\r\nHost: api.example.test:443\r\n\r\n",
    );
    let elapsed_hs = start_hs.elapsed();
    stop_hs.store(true, Ordering::SeqCst);
    let _ = hs_srv.join();
    let sum_hs = proxy_hs.shutdown();
    assert!(
        elapsed_hs < Duration::from_millis(900),
        "slow-drip TLS handshake must hit total deadline near 200ms, elapsed={elapsed_hs:?}"
    );
    assert_eq!(
        sum_hs.decisions,
        vec![EgressDecision::Denied {
            target: Some(EgressTarget {
                host: "api.example.test".to_string(),
                port: 443,
            }),
            reason: EgressDenyReason::UpstreamTlsFailed,
        }]
    );
}

#[test]
fn slow_drip_tls_record_read_hits_total_connection_deadline_and_tracks_write_attempt() {
    let (policy, deadline_cfg) = slow_tls_policy();
    // Slow-drip encrypted TLS record read: complete real TLS handshake,
    //    send 200 OK head, then drip raw ciphertext of a single encrypted body
    //    TLS record 1 byte every 30ms for > 2s. Per-syscall DeadlineTcpStream
    //    must cut off StreamOwned::read near 200ms.
    let rec_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let rec_addr = rec_listener.local_addr().unwrap();
    let stop_rec = Arc::new(AtomicBool::new(false));
    let stop_rec_srv = Arc::clone(&stop_rec);
    let server_cfg = test_server_config(API_CERT_DER, API_KEY_DER);
    let rec_srv = thread::spawn(move || {
        let Ok((mut tcp, _)) = rec_listener.accept() else {
            return;
        };
        let mut conn = ServerConnection::new(server_cfg).unwrap();
        while conn.is_handshaking() {
            if conn.complete_io(&mut tcp).is_err() {
                return;
            }
        }
        let mut req_buf = [0u8; 1024];
        loop {
            if conn.complete_io(&mut tcp).is_err() {
                return;
            }
            if conn.reader().read(&mut req_buf).unwrap_or(0) > 0 {
                break;
            }
        }
        conn.writer()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n")
            .unwrap();
        while conn.wants_write() {
            if conn.write_tls(&mut tcp).is_err() {
                return;
            }
        }
        let _ = tcp.flush();
        conn.writer().write_all(&[b'A'; 100]).unwrap();
        let mut ciphertext = Vec::new();
        while conn.wants_write() {
            conn.write_tls(&mut ciphertext).unwrap();
        }
        for &b in &ciphertext {
            if stop_rec_srv.load(Ordering::SeqCst) || tcp.write_all(&[b]).is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
    });
    let routes_rec = routes_to("api.example.test", 443, rec_addr);
    let proxy_rec = EgressProxy::start_for_test_tls(
        policy,
        vec![],
        ProxyListen::Loopback,
        deadline_cfg,
        routes_rec,
        test_tls_client_config(&[TEST_CA_CERT_DER]),
    )
    .unwrap();
    let p_rec_addr = loopback_addr(&proxy_rec);
    let start_rec = Instant::now();
    let _ = send_tcp(
        p_rec_addr,
        b"GET http://api.example.test:443/ HTTP/1.1\r\nHost: api.example.test:443\r\n\r\n",
    );
    let elapsed_rec = start_rec.elapsed();
    stop_rec.store(true, Ordering::SeqCst);
    let _ = rec_srv.join();
    let sum_rec = proxy_rec.shutdown();
    assert!(
        elapsed_rec < Duration::from_millis(900),
        "slow-drip TLS record read must hit total deadline near 200ms, elapsed={elapsed_rec:?}"
    );
    assert_eq!(
        sum_rec.decisions,
        vec![EgressDecision::UpstreamFailedAfterEgress {
            target: EgressTarget {
                host: "api.example.test".to_string(),
                port: 443,
            },
            method: HttpMethod::Get,
            reason: EgressDenyReason::UpstreamProtocolError,
        }]
    );
}

#[test]
fn tls_stream_wrote_upstream_bytes_tracks_http_writes_not_handshake() {
    // Verify `UpstreamStream::Tls::wrote_upstream_bytes()` resets to false after
    // handshake and flips true once HTTP bytes are written.
    let ok_tls = MockTlsUpstream::start(
        API_CERT_DER,
        API_KEY_DER,
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
    );
    let tcp = TcpStream::connect(ok_tls.addr).unwrap();
    let mut tls_stream = complete_tls_handshake(
        tcp,
        "api.example.test",
        &test_tls_client_config(&[TEST_CA_CERT_DER]),
        ConnectionDeadline::start(&ProxyConfig::default()),
    )
    .unwrap();
    assert!(
        !tls_stream.wrote_upstream_bytes(),
        "TLS handshake writes must not mark HTTP request as sent"
    );
    tls_stream
        .write_all(b"POST / HTTP/1.1\r\nHost: api.example.test\r\nContent-Length: 4\r\n\r\nping")
        .unwrap();
    tls_stream.flush().unwrap();
    assert!(tls_stream.wrote_upstream_bytes());
    let mut resp = Vec::new();
    let _ = tls_stream.read_to_end(&mut resp);
    let _ = ok_tls.join();
}

#[test]
fn fd_exhaustion_on_accept_and_try_clone_and_connect_pinned_cancellation_are_panic_free() {
    // 1. `accept_loop_with` treats EMFILE and ENFILE as transient with backoff
    //    and serves the next client instead of exiting.
    let state = Arc::new(test_state(
        EgressPolicy { rules: vec![] },
        vec![],
        UpstreamConnector::direct(),
    ));
    let client_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client_addr = client_listener.local_addr().unwrap();
    let client_thread = thread::spawn(move || {
        send_tcp(
            client_addr,
            b"GET http://denied.example.test/ HTTP/1.1\r\n\r\n",
        )
    });
    let mut step = 0usize;
    let shutdown = Arc::new(AtomicBool::new(false));
    let mut next = || {
        step += 1;
        match step {
            1 => Err(io::Error::from_raw_os_error(libc::EMFILE)),
            2 => Err(io::Error::from_raw_os_error(libc::ENFILE)),
            3 => client_listener
                .accept()
                .map(|(stream, _)| ProxySocket::Tcp(stream)),
            _ => Err(io::Error::other("stop")),
        }
    };
    accept_loop_with(&mut next, Arc::clone(&state), shutdown);
    let reply = client_thread.join().unwrap();
    assert!(reply.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{reply}");

    // 2. `dispatch_worker_with` handles client `try_clone()` EMFILE gracefully
    //    without panicking and decrements `active_connections` back to 0.
    let l2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let c2 = TcpStream::connect(l2.local_addr().unwrap()).unwrap();
    let (mut peer2, _) = l2.accept().unwrap();
    let mut workers = Vec::new();
    dispatch_worker_with(
        ProxySocket::Tcp(c2),
        &state,
        &mut workers,
        |_| Err(io::Error::from_raw_os_error(libc::EMFILE)),
        spawn_worker,
    );
    assert!(workers.is_empty());
    assert_eq!(state.active_connections.load(Ordering::SeqCst), 0);
    let mut out2 = Vec::new();
    let _ = peer2.read_to_end(&mut out2);
    assert!(
        String::from_utf8_lossy(&out2).starts_with("HTTP/1.1 503 Service Unavailable\r\n"),
        "{}",
        String::from_utf8_lossy(&out2)
    );
}

#[test]
fn upstream_try_clone_failure_and_connect_pinned_cancellation_fail_closed() {
    // `UpstreamConnector::connect_with` handles upstream `try_clone()` EMFILE
    //    gracefully without panicking.
    let up_live = TcpListener::bind("127.0.0.1:0").unwrap();
    let up_addr = up_live.local_addr().unwrap();
    let routes = routes_to("up.example.test", 80, up_addr);
    let connector = UpstreamConnector::TestPlain {
        routes,
        allow_cleartext_credentials: false,
    };
    let active = Arc::new(ActiveSockets::new());
    let fresh = ConnectionDeadline::start(&ProxyConfig::default());
    assert!(matches!(
        connector.connect_with(
            ("up.example.test", 80),
            Duration::from_secs(1),
            fresh,
            &active,
            |_| Err(io::Error::from_raw_os_error(libc::EMFILE)),
        ),
        Err(EgressDenyReason::UpstreamConnectFailed)
    ));

    let closed_active = Arc::new(ActiveSockets::new());
    closed_active.shutdown_all();
    assert!(matches!(
        connector.connect_with(
            ("up.example.test", 80),
            Duration::from_secs(1),
            fresh,
            &closed_active,
            TcpStream::try_clone,
        ),
        Err(EgressDenyReason::UpstreamConnectFailed)
    ));

    // 4. `connect_pinned` stops immediately on cancellation or expired deadline,
    //    and falls through multi-address lists.
    assert!(matches!(
        super::ssrf::connect_pinned(&[up_addr], Duration::from_secs(1), fresh, || true),
        Err(EgressDenyReason::UpstreamConnectFailed)
    ));
    assert!(matches!(
        super::ssrf::connect_pinned(
            &[up_addr],
            Duration::from_secs(1),
            ConnectionDeadline::expired_for_test(),
            || false,
        ),
        Err(EgressDenyReason::UpstreamConnectFailed)
    ));
    let closed_l = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = closed_l.local_addr().unwrap();
    drop(closed_l);
    let connected = super::ssrf::connect_pinned(
        &[closed_addr, up_addr],
        Duration::from_secs(1),
        fresh,
        || false,
    )
    .expect("must fall through closed first address to live second address");
    assert_eq!(connected.peer_addr().unwrap(), up_addr);
    let _ = up_live.accept();
}
