use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::ssrf::{
    connect_pinned, is_blocked_ip, resolve_system, resolve_with, validate_resolved_addrs,
};
use super::*;
use crate::hands_data::HandsSpec;
use crate::secret::bound_for_test;

pub(super) const REAL_SECRET: &str = "sk-live-super-secret-value-9999";

pub(super) fn loopback_addr(proxy: &EgressProxy) -> SocketAddr {
    let ProxyEndpoint::LoopbackTcp(addr) = *proxy.endpoint() else {
        panic!("expected loopback");
    };
    addr
}

pub(super) fn routes_to(
    host: &str,
    port: u16,
    addr: SocketAddr,
) -> BTreeMap<(String, u16), Vec<SocketAddr>> {
    BTreeMap::from([((host.to_string(), port), vec![addr])])
}

pub(super) fn up_policy() -> EgressPolicy {
    EgressPolicy::parse_json(r#"{"rules":[{"host":"up.example.test","ports":[80]}]}"#).unwrap()
}

pub(super) fn up_target() -> EgressTarget {
    target("up.example.test", 80)
}

pub(super) fn target(host: &str, port: u16) -> EgressTarget {
    EgressTarget {
        host: host.to_string(),
        port,
    }
}

pub(super) fn plain_proxy(
    policy: EgressPolicy,
    secrets: Vec<BoundSecret>,
    config: ProxyConfig,
    routes: BTreeMap<(String, u16), Vec<SocketAddr>>,
) -> EgressProxy {
    EgressProxy::start_for_test(policy, secrets, ProxyListen::Loopback, config, routes).unwrap()
}

pub(super) fn test_state(
    policy: EgressPolicy,
    secrets: Vec<BoundSecret>,
    connector: UpstreamConnector,
) -> ProxyState {
    ProxyState::new(policy, secrets, ProxyConfig::default(), connector)
        .unwrap()
        .0
}

pub(super) fn tcp_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    (client, server)
}

pub(super) struct MockUpstream {
    pub(super) addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    captured: Arc<Mutex<Vec<String>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockUpstream {
    pub(super) fn start(expected_requests: usize, response: &[u8]) -> Self {
        let response = response.to_vec();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let captured = Arc::new(Mutex::new(Vec::new()));
        let h_hits = Arc::clone(&hits);
        let h_cap = Arc::clone(&captured);
        let handle = thread::spawn(move || {
            for _ in 0..expected_requests {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                h_hits.fetch_add(1, Ordering::SeqCst);
                let req = read_http_request(&mut stream);
                h_cap.lock().unwrap().push(req);
                let _ = stream.write_all(&response);
                let _ = stream.flush();
            }
        });
        Self {
            addr,
            hits,
            captured,
            handle: Some(handle),
        }
    }

    pub(super) fn join(mut self) -> (usize, Vec<String>) {
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let hits = self.hits.load(Ordering::SeqCst);
        let cap = self.captured.lock().unwrap().clone();
        (hits, cap)
    }
}

fn parse_expected_total(data: &[u8]) -> Option<usize> {
    let pos = data.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&data[..pos]);
    let cl = head.lines().find_map(extract_content_length).unwrap_or(0);
    Some(pos + 4 + cl)
}

fn extract_content_length(line: &str) -> Option<usize> {
    let (k, v) = line.split_once(':')?;
    k.eq_ignore_ascii_case("content-length")
        .then(|| v.trim().parse::<usize>().ok())
        .flatten()
}

fn read_http_request(stream: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    let mut expected_total: Option<usize> = None;
    while let Ok(n) = stream.read(&mut buf) {
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        if expected_total.is_none() {
            expected_total = parse_expected_total(&data);
        }
        if expected_total.is_some_and(|tot| data.len() >= tot) {
            break;
        }
    }
    String::from_utf8_lossy(&data).into_owned()
}

pub(super) fn send_tcp(addr: SocketAddr, raw: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream.write_all(raw).unwrap();
    stream.flush().unwrap();
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn send_unix(path: &std::path::Path, raw: &[u8]) -> String {
    let mut stream = UnixStream::connect(path).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream.write_all(raw).unwrap();
    stream.flush().unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn assert_no_secret_in_summary(summary: &ProxySummary) {
    let json = serde_json::to_string(&summary.decisions).unwrap();
    assert!(
        !json.contains(REAL_SECRET),
        "raw secret leaked into decision summary: {json}"
    );
}

#[test]
fn ssrf_ip_classifier_blocks_all_private_local_metadata_and_mapped_ranges() {
    let blocked: &[IpAddr] = &[
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(127, 255, 255, 254)),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 127, 255, 254)),
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)),
        IpAddr::V4(Ipv4Addr::new(0, 1, 2, 3)),
        IpAddr::V4(Ipv4Addr::new(255, 255, 255, 255)),
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)),
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(198, 19, 255, 254)),
        IpAddr::V4(Ipv4Addr::new(240, 0, 0, 1)),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        IpAddr::V6("fc00::1".parse().unwrap()),
        IpAddr::V6("fd12:3456::1".parse().unwrap()),
        IpAddr::V6("fe80::1".parse().unwrap()),
        IpAddr::V6("ff02::1".parse().unwrap()),
        IpAddr::V6("2001:db8::1".parse().unwrap()),
        IpAddr::V6("fec0::1".parse().unwrap()),
        IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
        IpAddr::V6("::ffff:169.254.169.254".parse().unwrap()),
        IpAddr::V6("::ffff:10.0.0.1".parse().unwrap()),
        IpAddr::V6("::ffff:0.0.0.0".parse().unwrap()),
        IpAddr::V6("64:ff9b::127.0.0.1".parse().unwrap()),
        IpAddr::V6("64:ff9b::169.254.169.254".parse().unwrap()),
        IpAddr::V6("2002:7f00:0001::1".parse().unwrap()),
        IpAddr::V6("::127.0.0.1".parse().unwrap()),
        IpAddr::V6("::169.254.169.254".parse().unwrap()),
    ];
    for &ip in blocked {
        assert!(is_blocked_ip(ip), "must block {ip}");
    }

    let allowed: &[IpAddr] = &[
        IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
        IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 63, 255, 254)),
        IpAddr::V4(Ipv4Addr::new(100, 128, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 0, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 1, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(198, 20, 0, 1)),
        IpAddr::V6("2606:2800:220:1:248:1893:25c8:1946".parse().unwrap()),
        IpAddr::V6("2001:4860:4860::8888".parse().unwrap()),
        IpAddr::V6("::ffff:93.184.216.34".parse().unwrap()),
    ];
    for &ip in allowed {
        assert!(!is_blocked_ip(ip), "must allow public {ip}");
    }
}

#[test]
fn ssrf_resolver_and_direct_connector_refuse_non_public_and_localhost() {
    // Resolver validation: empty, single private, mixed public+private, all public, DNS error.
    let public_addr: SocketAddr = "93.184.216.34:443".parse().unwrap();
    let private_addr: SocketAddr = "10.0.0.1:443".parse().unwrap();
    assert_eq!(
        validate_resolved_addrs(&[]),
        Err(EgressDenyReason::DnsResolutionFailed)
    );
    assert_eq!(
        validate_resolved_addrs(&[public_addr, private_addr]),
        Err(EgressDenyReason::BlockedResolvedIp)
    );
    assert_eq!(validate_resolved_addrs(&[public_addr]), Ok(()));
    assert_eq!(
        resolve_with("api.example.com", 443, |_, _| Err(io::Error::other("dns"))),
        Err(EgressDenyReason::DnsResolutionFailed)
    );
    assert_eq!(
        resolve_with("api.example.com", 443, |_, _| Ok(vec![private_addr])),
        Err(EgressDenyReason::BlockedResolvedIp)
    );
    assert_eq!(
        resolve_with("api.example.com", 443, |_, _| Ok(vec![public_addr])),
        Ok(vec![public_addr])
    );
    let localhost_addrs = resolve_system("localhost", 80).unwrap();
    assert!(
        !localhost_addrs.is_empty() && localhost_addrs.iter().all(|a| a.ip().is_loopback()),
        "expected loopback addresses for localhost, got {localhost_addrs:?}"
    );
    let bad_err = resolve_system("bad\0host", 80).unwrap_err();
    assert_eq!(bad_err.kind(), io::ErrorKind::InvalidInput);

    // Direct connector without test seam blocks localhost DNS resolution to 127.0.0.1.
    let policy =
        EgressPolicy::parse_json(r#"{"rules":[{"host":"localhost","ports":[80]}]}"#).unwrap();
    let proxy = EgressProxy::start(
        policy,
        vec![],
        ProxyListen::Loopback,
        ProxyConfig::default(),
    )
    .unwrap();
    let proxy_addr = loopback_addr(&proxy);
    let resp = send_tcp(
        proxy_addr,
        b"GET http://localhost/ HTTP/1.1\r\nHost: localhost\r\n\r\n",
    );
    assert!(resp.starts_with("HTTP/1.1 403 Forbidden"));
    let summary = proxy.shutdown();
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Denied {
            target: Some(target("localhost", 80)),
            reason: EgressDenyReason::BlockedResolvedIp,
        }]
    );
}

fn assert_loopback_seat_config(proxy: &EgressProxy) -> (SocketAddr, String) {
    // Verify Debug and seat_config never expose raw secret.
    let debug_str = format!("{proxy:?}");
    assert!(!debug_str.contains(REAL_SECRET));
    let seat = proxy.seat_config();
    let placeholder = seat
        .placeholder_for("UPSTREAM_API_KEY")
        .unwrap()
        .to_string();
    assert!(placeholder.starts_with("brokkr-egress-tok-"));
    assert_ne!(placeholder, REAL_SECRET);
    assert!(seat.env.iter().all(|(_, v)| !v.contains(REAL_SECRET)));

    let proxy_addr = loopback_addr(proxy);
    assert_eq!(
        seat.substitute_placeholders(
            "proxy={{egress:HTTP_PROXY}} tok={{egress_placeholder:UPSTREAM_API_KEY}}"
        ),
        format!("proxy=http://{proxy_addr} tok={placeholder}")
    );
    let mut env = vec![
        ("HTTP_PROXY".to_string(), "old".to_string()),
        ("KEEP_ME".to_string(), "stays".to_string()),
    ];
    seat.apply_to_env(&mut env);
    assert!(
        !env.iter().any(|(k, v)| k == "HTTP_PROXY" && v == "old"),
        "apply_to_env must remove stale HTTP_PROXY entry"
    );
    let proxy_url = format!("http://{proxy_addr}");
    assert_eq!(
        env,
        vec![
            ("KEEP_ME".to_string(), "stays".to_string()),
            ("HTTP_PROXY".to_string(), proxy_url.clone()),
            ("http_proxy".to_string(), proxy_url),
            ("NO_PROXY".to_string(), String::new()),
            ("no_proxy".to_string(), String::new()),
            ("UPSTREAM_API_KEY".to_string(), placeholder.clone()),
        ]
    );

    (proxy_addr, placeholder)
}

#[test]
fn allowed_request_injects_real_secret_strips_hop_by_hop_and_hides_secret_from_seat() {
    let upstream = MockUpstream::start(
        2,
        b"HTTP/1.1 200 OK\r\nConnection: keep-alive, X-Upstream-Hop\r\nX-Upstream-Hop: drop\r\nX-App: ok\r\nContent-Length: 5\r\n\r\nhello",
    );
    let policy = EgressPolicy::parse_json(
        r#"{
            "rules": [
                {
                    "host": "api.example.test",
                    "ports": [8080, 80],
                    "methods": ["POST", "GET"],
                    "path_prefixes": ["/v1/chat"],
                    "credential": {
                        "header_name": "Authorization",
                        "scheme": "Bearer",
                        "secret_name": "UPSTREAM_API_KEY"
                    }
                }
            ]
        }"#,
    )
    .unwrap();
    let mut routes = BTreeMap::new();
    routes.insert(("api.example.test".to_string(), 8080), vec![upstream.addr]);
    routes.insert(("api.example.test".to_string(), 80), vec![upstream.addr]);

    let proxy = EgressProxy::start_for_test(
        policy,
        vec![bound_for_test("UPSTREAM_API_KEY", REAL_SECRET.as_bytes())],
        ProxyListen::Loopback,
        ProxyConfig::default(),
        routes,
    )
    .unwrap();

    let (proxy_addr, placeholder) = assert_loopback_seat_config(&proxy);

    // Request 1: absolute-form POST with hop-by-hop headers and opaque placeholder.
    let req1 = format!(
        "POST http://api.example.test:8080/v1/chat/completions HTTP/1.1\r\n\
         Host: api.example.test:8080\r\n\
         Authorization: Bearer {placeholder}\r\n\
         Connection: keep-alive, , X-Custom-Hop\r\n\
         X-Custom-Hop: strip-me\r\n\
         Proxy-Authorization: strip-proxy-auth\r\n\
         X-Client: kept\r\n\
         Content-Length: 4\r\n\r\nping"
    );
    let resp1 = send_tcp(proxy_addr, req1.as_bytes());
    assert!(resp1.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(resp1.contains("X-App: ok\r\n"));
    assert!(resp1.contains("Connection: close\r\n"));
    assert!(!resp1.contains("X-Upstream-Hop"));
    assert!(resp1.ends_with("\r\n\r\nhello"));

    // Request 2: origin-form on port 80 (omits :80 in Host header).
    let req2 = format!(
        "GET /v1/chat HTTP/1.1\r\nHost: api.example.test\r\nAuthorization: Bearer {placeholder}\r\n\r\n"
    );
    let resp2 = send_tcp(proxy_addr, req2.as_bytes());
    assert!(resp2.starts_with("HTTP/1.1 200 OK\r\n"));

    let (hits, captured) = upstream.join();
    assert_eq!(hits, 2);
    assert!(captured[0].starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
    assert!(captured[0].contains("Host: api.example.test:8080\r\n"));
    assert!(captured[0].contains(&format!("Authorization: Bearer {REAL_SECRET}\r\n")));
    assert!(!captured[0].contains(&placeholder));
    assert!(!captured[0].contains("X-Custom-Hop"));
    assert!(!captured[0].contains("Proxy-Authorization"));
    assert!(captured[0].contains("X-Client: kept\r\n"));
    assert!(captured[0].ends_with("\r\n\r\nping"));
    assert!(captured[1].contains("Host: api.example.test\r\n"));

    let summary = proxy.shutdown();
    assert_no_secret_in_summary(&summary);
    assert_eq!(summary.dropped_decisions, 0);
    assert_eq!(
        summary.decisions,
        vec![
            EgressDecision::Allowed {
                target: EgressTarget {
                    host: "api.example.test".to_string(),
                    port: 8080,
                },
                method: HttpMethod::Post,
                status: 200,
            },
            EgressDecision::Allowed {
                target: EgressTarget {
                    host: "api.example.test".to_string(),
                    port: 80,
                },
                method: HttpMethod::Get,
                status: 200,
            },
        ]
    );
}

#[test]
fn unix_socket_0600_namespace_mount_schemeless_credential_and_drop_cleanup() {
    let upstream = MockUpstream::start(1, b"HTTP/1.1 204 No Content\r\nX-Ok: 1\r\n\r\n");
    let policy = EgressPolicy::parse_json(
        r#"{
            "rules": [{
                "host": "svc.example.test",
                "ports": [8080],
                "credential": {
                    "header_name": "X-Api-Key",
                    "secret_name": "SVC_KEY",
                    "placeholder_token": "tok-unix-explicit"
                }
            }]
        }"#,
    )
    .unwrap();
    let routes = routes_to("svc.example.test", 8080, upstream.addr);

    let sock_path = {
        let proxy = EgressProxy::start_for_test(
            policy,
            vec![bound_for_test("SVC_KEY", REAL_SECRET.as_bytes())],
            ProxyListen::Unix,
            ProxyConfig::default(),
            routes,
        )
        .unwrap();
        let ProxyEndpoint::UnixSocket(path) = proxy.endpoint().clone() else {
            panic!("expected unix endpoint");
        };
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let sock_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(sock_mode, 0o600);

        let seat = proxy.seat_config();
        assert_eq!(
            seat.env,
            vec![
                (
                    "EGRESS_PROXY_SOCKET".to_string(),
                    SANDBOX_EGRESS_SOCKET.to_string()
                ),
                ("SVC_KEY".to_string(), "tok-unix-explicit".to_string()),
            ]
        );
        assert_eq!(
            seat.substitute_placeholders(
                "sock={{egress:SOCKET}} key={{egress_placeholder:SVC_KEY}}"
            ),
            format!("sock={SANDBOX_EGRESS_SOCKET} key=tok-unix-explicit")
        );
        let isolated = HandsSpec {
            network: false,
            ..HandsSpec::default()
        };
        let mount_args = seat.bwrap_mount_args(&isolated).unwrap();
        assert_eq!(
            mount_args,
            vec![
                "--bind".to_string(),
                path.to_string_lossy().into_owned(),
                SANDBOX_EGRESS_SOCKET.to_string()
            ]
        );
        let networked = HandsSpec {
            network: true,
            ..HandsSpec::default()
        };
        assert!(matches!(
            seat.bwrap_mount_args(&networked),
            Err(EgressProxyError::DirectNetworkEnabled)
        ));

        let resp = send_unix(
            &path,
            b"HEAD http://svc.example.test:8080/ping HTTP/1.1\r\nX-Api-Key: tok-unix-explicit\r\n\r\n",
        );
        assert!(resp.starts_with("HTTP/1.1 204 No Content\r\n"));
        assert_eq!(proxy.decisions().decisions.len(), 1);
        // Drop without explicit shutdown(): must join threads and delete socket/dir.
        path
    };
    assert!(!sock_path.exists(), "unix socket must be removed on drop");
    let (hits, cap) = upstream.join();
    assert_eq!(hits, 1);
    assert!(cap[0].contains(&format!("X-Api-Key: {REAL_SECRET}\r\n")));
}

#[test]
fn redirect_to_unlisted_host_is_not_followed_and_leaks_zero_credentials() {
    let evil = MockUpstream::start(0, b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let api = MockUpstream::start(
        1,
        b"HTTP/1.1 302 Found\r\nLocation: http://evil.example.test:9000/steal\r\nContent-Length: 0\r\n\r\n",
    );
    let policy = EgressPolicy::parse_json(
        r#"{
            "rules": [{
                "host": "api.example.test",
                "ports": [8080],
                "credential": {
                    "header_name": "Authorization",
                    "scheme": "Bearer",
                    "secret_name": "API_TOKEN",
                    "placeholder_token": "tok-redir-0001"
                }
            }]
        }"#,
    )
    .unwrap();
    let mut routes = BTreeMap::new();
    routes.insert(("api.example.test".to_string(), 8080), vec![api.addr]);
    routes.insert(("evil.example.test".to_string(), 9000), vec![evil.addr]);

    let proxy = EgressProxy::start_for_test(
        policy,
        vec![bound_for_test("API_TOKEN", REAL_SECRET.as_bytes())],
        ProxyListen::Loopback,
        ProxyConfig::default(),
        routes,
    )
    .unwrap();
    let proxy_addr = loopback_addr(&proxy);

    let resp = send_tcp(
        proxy_addr,
        b"GET http://api.example.test:8080/start HTTP/1.1\r\nAuthorization: Bearer tok-redir-0001\r\n\r\n",
    );
    assert!(resp.starts_with("HTTP/1.1 302 Found\r\n"));
    assert!(resp.contains("Location: http://evil.example.test:9000/steal\r\n"));

    // Following Location through proxy is refused fail-closed with zero secret sent.
    let follow = send_tcp(
        proxy_addr,
        b"GET http://evil.example.test:9000/steal HTTP/1.1\r\nAuthorization: Bearer tok-redir-0001\r\n\r\n",
    );
    assert!(follow.starts_with("HTTP/1.1 403 Forbidden\r\n"));

    let summary = proxy.shutdown();
    assert_no_secret_in_summary(&summary);
    assert_eq!(evil.hits.load(Ordering::SeqCst), 0);
    let (api_hits, _) = api.join();
    assert_eq!(api_hits, 1);
    assert_eq!(
        summary.decisions[1],
        EgressDecision::Denied {
            target: Some(EgressTarget {
                host: "evil.example.test".to_string(),
                port: 9000,
            }),
            reason: EgressDenyReason::HostNotAllowed,
        }
    );
}

fn denial_suite_proxy() -> (EgressProxy, SocketAddr) {
    let policy = EgressPolicy::parse_json(
        r#"{
            "rules": [
                {
                    "host": "api.example.test",
                    "ports": [8080],
                    "methods": ["POST"],
                    "path_prefixes": ["/v1/chat"],
                    "credential": {
                        "header_name": "Authorization",
                        "scheme": "Bearer",
                        "secret_name": "API_TOKEN",
                        "placeholder_token": "tok-valid-1234"
                    }
                },
                {
                    "host": "public.example.test",
                    "ports": [80]
                }
            ]
        }"#,
    )
    .unwrap();
    let cfg = ProxyConfig {
        max_header_bytes: 512,
        max_header_count: 6,
        max_request_body_bytes: 16,
        ..ProxyConfig::default()
    };
    let proxy = EgressProxy::start_for_test(
        policy,
        vec![bound_for_test("API_TOKEN", REAL_SECRET.as_bytes())],
        ProxyListen::Loopback,
        cfg,
        BTreeMap::new(),
    )
    .unwrap();
    let addr = loopback_addr(&proxy);
    (proxy, addr)
}

const ALLOWLIST_DENIAL_CASES: &[(&str, &[u8], &str, EgressDenyReason)] = &[(
            "unlisted host",
            b"GET http://evil.example.test:8080/ HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::HostNotAllowed,
        ),
        (
            "disallowed port",
            b"POST http://api.example.test:9999/v1/chat HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::PortNotAllowed,
        ),
        (
            "disallowed method",
            b"GET http://api.example.test:8080/v1/chat HTTP/1.1\r\n\r\n",
            "405",
            EgressDenyReason::MethodNotAllowed,
        ),
        (
            "CONNECT tunnel refused",
            b"CONNECT api.example.test:443 HTTP/1.1\r\n\r\n",
            "405",
            EgressDenyReason::MethodNotAllowed,
        ),
        (
            "TRACE method refused",
            b"TRACE http://api.example.test:8080/v1/chat HTTP/1.1\r\n\r\n",
            "405",
            EgressDenyReason::MethodNotAllowed,
        ),
        (
            "CONNECT malformed target",
            b"CONNECT @bad HTTP/1.1\r\n\r\n",
            "405",
            EgressDenyReason::MethodNotAllowed,
        ),
        (
            "disallowed path",
            b"POST http://api.example.test:8080/v2/admin HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::PathNotAllowed,
        ),
        (
            "trailing dot host",
            b"POST http://api.example.test.:8080/v1/chat HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::InvalidHost,
        ),
        (
            "metadata IP 169.254.169.254",
            b"GET http://169.254.169.254/latest/meta-data/ HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::BlockedIpLiteral,
        ),
        (
            "loopback IP 127.0.0.1",
            b"GET http://127.0.0.1:8080/ HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::BlockedIpLiteral,
        ),
        (
            "private IP 10.0.0.1",
            b"GET http://10.0.0.1/ HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::BlockedIpLiteral,
        ),
        (
            "IPv6 loopback [::1]",
            b"GET http://[::1]:8080/ HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::BlockedIpLiteral,
        ),
        (
            "IPv4-mapped IPv6 [::ffff:127.0.0.1]",
            b"GET http://[::ffff:127.0.0.1]/ HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::BlockedIpLiteral,
        ),
        (
            "missing placeholder",
            b"POST http://api.example.test:8080/v1/chat HTTP/1.1\r\n\r\n",
            "403",
            EgressDenyReason::InvalidPlaceholder,
        ),
        (
            "wrong placeholder same length",
            b"POST http://api.example.test:8080/v1/chat HTTP/1.1\r\nAuthorization: Bearer tok-wrong-9999\r\n\r\n",
            "403",
            EgressDenyReason::InvalidPlaceholder,
        ),
        (
            "wrong placeholder diff length",
            b"POST http://api.example.test:8080/v1/chat HTTP/1.1\r\nAuthorization: Bearer short\r\n\r\n",
            "403",
            EgressDenyReason::InvalidPlaceholder,
        ),
        (
            "duplicate placeholder header",
            b"POST http://api.example.test:8080/v1/chat HTTP/1.1\r\nAuthorization: Bearer tok-valid-1234\r\nAuthorization: Bearer tok-valid-1234\r\n\r\n",
            "403",
            EgressDenyReason::InvalidPlaceholder,
        ),
        (
            "placeholder leaked to unauthenticated rule",
            b"GET http://public.example.test/ HTTP/1.1\r\nX-Leak: tok-valid-1234\r\n\r\n",
            "403",
            EgressDenyReason::UnexpectedPlaceholder,
        ),
        (
            "missing route DNS failure",
            b"GET http://public.example.test HTTP/1.1\r\n\r\n",
            "502",
            EgressDenyReason::DnsResolutionFailed,
        ),
        (
            "oversized body",
            b"POST http://api.example.test:8080/v1/chat HTTP/1.1\r\nContent-Length: 999\r\n\r\n",
            "413",
            EgressDenyReason::BodyTooLarge,
        ),
        (
            "content length at u64 maximum",
            b"POST http://api.example.test:8080/v1/chat HTTP/1.1\r\nContent-Length: 18446744073709551615\r\n\r\n",
            "413",
            EgressDenyReason::BodyTooLarge,
        ),
        (
            "invalid header name",
            b"GET http://public.example.test/ HTTP/1.1\r\nBad(Name: value\r\n\r\n",
            "400",
            EgressDenyReason::MalformedRequest,
        ),
        (
            "too many headers",
            b"GET http://public.example.test/ HTTP/1.1\r\nA: 1\r\nB: 2\r\nC: 3\r\nD: 4\r\nE: 5\r\nF: 6\r\nG: 7\r\n\r\n",
            "431",
            EgressDenyReason::HeadersTooLarge,
        ),
    ];

#[test]
fn fail_closed_denials_for_allowlist_ip_literals_and_placeholders() {
    let (proxy, addr) = denial_suite_proxy();
    assert!(matches!(
        proxy.seat_config().bwrap_mount_args(&HandsSpec::default()),
        Err(EgressProxyError::NotUnixEndpoint)
    ));

    // Empty EOF (idle close) emits no decision.
    {
        let _s = TcpStream::connect(addr).unwrap();
    }

    for &(label, raw, want_code, want_reason) in ALLOWLIST_DENIAL_CASES {
        let before = proxy.decisions().decisions.len();
        let resp = send_tcp(addr, raw);
        assert!(
            resp.starts_with(&format!("HTTP/1.1 {want_code}")),
            "case {label}: expected {want_code}, got {resp:?}"
        );
        let summary = proxy.decisions();
        assert_eq!(summary.decisions.len(), before + 1, "case {label}");
        assert!(
            matches!(
                summary.decisions.last(),
                Some(EgressDecision::Denied { reason, .. }) if *reason == want_reason
            ),
            "case {label}: got {:?}",
            summary.decisions.last()
        );
    }

    let summary = proxy.shutdown();
    assert_no_secret_in_summary(&summary);
}

#[test]
fn fail_closed_denials_for_raw_secrets_oversized_headers_and_malformed_requests() {
    let (proxy, addr) = denial_suite_proxy();
    // Raw secret in inbound header is refused with RawCredentialRejected (never logged).
    let raw_secret_req = format!(
        "POST http://api.example.test:8080/v1/chat HTTP/1.1\r\nAuthorization: Bearer {REAL_SECRET}\r\n\r\n"
    );
    let resp = send_tcp(addr, raw_secret_req.as_bytes());
    assert!(resp.starts_with("HTTP/1.1 403"));
    assert_eq!(
        proxy.decisions().decisions.last(),
        Some(&EgressDecision::Denied {
            target: None,
            reason: EgressDenyReason::RawCredentialRejected,
        })
    );

    // Oversized header bytes (> 512 bytes).
    let huge_hdr = format!(
        "GET http://public.example.test/ HTTP/1.1\r\nX-Pad: {}\r\n\r\n",
        "a".repeat(600)
    );
    let resp = send_tcp(addr, huge_hdr.as_bytes());
    assert!(resp.starts_with("HTTP/1.1 431"));
    assert_eq!(
        proxy.decisions().decisions.last(),
        Some(&EgressDecision::Denied {
            target: None,
            reason: EgressDenyReason::HeadersTooLarge,
        })
    );

    // Malformed requests (truncated, invalid UTF-8, bad version, bad headers, smuggling).
    let malformed: &[&[u8]] = &[
        b"GET http://public.example.test/ HTTP/1.1\r\n",
        b"GET \xff/ HTTP/1.1\r\n\r\n",
        b"GET http://public.example.test/\n HTTP/1.1\r\n\r\n",
        b"GET http://public.example.test/ HTTP/2.0\r\n\r\n",
        b"GET http://public.example.test/ HTTP/1.1\r\nBadHeaderNoColon\r\n\r\n",
        b"GET http://public.example.test/ HTTP/1.1\r\nBad Name: 1\r\n\r\n",
        b"GET http://public.example.test/ HTTP/1.1\r\nX-Ctl: a\nb\r\n\r\n",
        b"GET /no-host HTTP/1.1\r\n\r\n",
        b"GET /dup-host HTTP/1.1\r\nHost: a.test\r\nHost: a.test\r\n\r\n",
        b"GET http://a.test/ HTTP/1.1\r\nHost: b.test\r\n\r\n",
        b"GET https://public.example.test/ HTTP/1.1\r\n\r\n",
        b"GET http://user:pass@public.example.test/ HTTP/1.1\r\n\r\n",
        b"GET http://public.example.test:0/ HTTP/1.1\r\n\r\n",
        b"GET http://[::1]:bad/ HTTP/1.1\r\n\r\n",
        b"GET http://public.example.test/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
        b"POST http://public.example.test/ HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\n",
        b"POST http://public.example.test/ HTTP/1.1\r\nContent-Length: abc\r\n\r\n",
        b"POST http://public.example.test/ HTTP/1.1\r\nContent-Length: \r\n\r\n",
        b"BADLINE\r\n\r\n",
        b"GET http://public.example.test/\r HTTP/1.1\r\n\r\n",
        b"GET http://public.example.test/\0 HTTP/1.1\r\n\r\n",
        b"GET http://public.example.test/ HTTP/1.1\r\n: empty-name\r\n\r\n",
        b"GET http://a.test:8080/ HTTP/1.1\r\nHost: a.test:9090\r\n\r\n",
        b"GET http:///path HTTP/1.1\r\n\r\n",
    ];
    for raw in malformed {
        let resp = send_tcp(addr, raw);
        assert!(
            resp.starts_with("HTTP/1.1 400"),
            "malformed {:?} got {resp:?}",
            String::from_utf8_lossy(raw)
        );
    }

    let summary = proxy.shutdown();
    assert_no_secret_in_summary(&summary);
}

#[test]
fn startup_validation_concurrency_limit_and_decision_log_bounds() {
    let policy_json = r#"{
        "rules": [{
            "host": "api.example.test",
            "ports": [80],
            "credential": {
                "header_name": "Authorization",
                "scheme": "Bearer",
                "secret_name": "MY_KEY"
            }
        }]
    }"#;
    let policy = EgressPolicy::parse_json(policy_json).unwrap();

    // Missing secret refused.
    assert!(matches!(
        EgressProxy::start(policy.clone(), vec![], ProxyListen::Loopback, ProxyConfig::default()),
        Err(EgressProxyError::MissingSecret { secret_name }) if secret_name == "MY_KEY"
    ));

    // Secret containing CR/LF/NUL or empty refused.
    for bad_secret in [b"".as_slice(), b"abc\r\ndef", b"abc\0def"] {
        assert!(matches!(
            EgressProxy::start(
                policy.clone(),
                vec![bound_for_test("MY_KEY", bad_secret)],
                ProxyListen::Loopback,
                ProxyConfig::default()
            ),
            Err(EgressProxyError::InvalidSecretValue { secret_name }) if secret_name == "MY_KEY"
        ));
    }

    // Two rules sharing one secret with conflicting explicit placeholders refused.
    let conflict = EgressPolicy::parse_json(
        r#"{
            "rules": [
                {"host":"a.example.test","credential":{"header_name":"X-K","secret_name":"K","placeholder_token":"tok-aaaaaaaa"}},
                {"host":"b.example.test","credential":{"header_name":"X-K","secret_name":"K","placeholder_token":"tok-bbbbbbbb"}}
            ]
        }"#,
    )
    .unwrap();
    assert!(matches!(
        EgressProxy::start(
            conflict,
            vec![bound_for_test("K", b"real-val")],
            ProxyListen::Loopback,
            ProxyConfig::default()
        ),
        Err(EgressProxyError::ConflictingPlaceholders { secret_name }) if secret_name == "K"
    ));

    // Two rules sharing one secret with matching/omitted placeholder succeed and share one placeholder.
    let shared = EgressPolicy::parse_json(
        r#"{
            "rules": [
                {"host":"a.example.test","credential":{"header_name":"X-K","secret_name":"K","placeholder_token":"tok-same-1111"}},
                {"host":"b.example.test","credential":{"header_name":"X-K","secret_name":"K"}},
                {"host":"c.example.test","credential":{"header_name":"X-K","secret_name":"K","placeholder_token":"tok-same-1111"}}
            ]
        }"#,
    )
    .unwrap();
    let p = EgressProxy::start(
        shared,
        vec![bound_for_test("K", b"real-val")],
        ProxyListen::Loopback,
        ProxyConfig::default(),
    )
    .unwrap();
    assert_eq!(p.seat_config().placeholder_for("K"), Some("tok-same-1111"));
    assert!(!crate::secret::contains_bound_secret(
        b"abc",
        &[bound_for_test("EMPTY", b"")]
    ));
    p.shutdown();

    // Concurrency limit (0 allows immediate 503) + decision log cap (1 keeps 1 and drops 2).
    let limited = EgressProxy::start(
        EgressPolicy { rules: vec![] },
        vec![],
        ProxyListen::Loopback,
        ProxyConfig {
            max_concurrent_connections: 0,
            max_decision_records: 1,
            ..ProxyConfig::default()
        },
    )
    .unwrap();
    let addr = loopback_addr(&limited);
    for _ in 0..3 {
        let resp = send_tcp(addr, b"GET http://a.test/ HTTP/1.1\r\n\r\n");
        assert!(resp.starts_with("HTTP/1.1 503 Service Unavailable"));
    }
    let summary = limited.shutdown();
    assert_eq!(summary.decisions.len(), 1);
    assert_eq!(summary.dropped_decisions, 2);
    assert_eq!(
        summary.denials,
        BTreeMap::from([(EgressDenyReason::ConcurrencyLimitReached, 3)])
    );
    assert_eq!(
        summary.decisions[0],
        EgressDecision::Denied {
            target: None,
            reason: EgressDenyReason::ConcurrencyLimitReached,
        }
    );
}

pub(super) fn run_against_mock_upstream(
    response: &'static [u8],
    cfg: ProxyConfig,
    req_bytes: &[u8],
) -> (String, ProxySummary) {
    let policy = up_policy();
    let upstream = MockUpstream::start(1, response);
    let routes = routes_to("up.example.test", 80, upstream.addr);
    let proxy = plain_proxy(policy, vec![], cfg, routes);
    let addr = loopback_addr(&proxy);
    let resp = send_tcp(addr, req_bytes);
    let summary = proxy.shutdown();
    let _ = upstream.join();
    (resp, summary)
}

#[test]
fn upstream_response_eof_streaming_and_size_bounds() {
    // EOF-delimited response without Content-Length succeeds within cap.
    let (resp, summary) = run_against_mock_upstream(
        b"HTTP/1.0 200 OK\r\n\r\neof-body",
        ProxyConfig::default(),
        b"GET http://up.example.test/ HTTP/1.1\r\n\r\n",
    );
    assert!(resp.ends_with("\r\n\r\neof-body"));
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Allowed {
            target: up_target(),
            method: HttpMethod::Get,
            status: 200,
        }]
    );

    let small_body = ProxyConfig {
        max_response_body_bytes: 8,
        ..ProxyConfig::default()
    };
    // Oversized headers and content-length are both refused before a head is sent.
    for (response, config) in [
        (
            b"HTTP/1.1 200 OK\r\nX-Very-Long-Header: 01234567890123456789\r\n\r\n".as_slice(),
            ProxyConfig {
                max_response_header_bytes: 32,
                ..small_body.clone()
            },
        ),
        (
            b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\n",
            small_body.clone(),
        ),
    ] {
        let (resp, summary) = run_against_mock_upstream(
            response,
            config,
            b"GET http://up.example.test/ HTTP/1.1\r\n\r\n",
        );
        assert!(resp.starts_with("HTTP/1.1 502 Bad Gateway\r\n"), "{resp}");
        assert_eq!(
            summary.decisions,
            vec![EgressDecision::UpstreamFailedAfterEgress {
                target: up_target(),
                method: HttpMethod::Get,
                reason: EgressDenyReason::ResponseTooLarge,
            }]
        );
    }

    // Oversized EOF-delimited response body -> UpstreamFailedAfterEgress(ResponseTooLarge), NO 502 appended.
    let (resp, s) = run_against_mock_upstream(
        b"HTTP/1.1 200 OK\r\n\r\n0123456789abcdef",
        small_body,
        b"GET http://up.example.test/ HTTP/1.1\r\n\r\n",
    );
    assert_eq!(resp, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
    assert!(!resp.contains("HTTP/1.1 502"), "{resp:?}");
    assert_eq!(
        s.decisions,
        vec![EgressDecision::UpstreamFailedAfterEgress {
            target: up_target(),
            method: HttpMethod::Get,
            reason: EgressDenyReason::ResponseTooLarge,
        }]
    );
}

#[test]
fn upstream_protocol_and_connect_errors_fail_closed() {
    // Protocol errors before response head is written -> 502 Bad Gateway + UpstreamFailedAfterEgress.
    for bad_upstream in [
        b"".as_slice(),
        b"HTTP/2.0 200 OK\r\n\r\n",
        b"HTTP/1.1 999 Bad\r\n\r\n",
        b"HTTP/1.1 20 OK\r\n\r\n",
        b"HTTP/1.1 \xff\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nMalformedHeader\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\n",
    ] {
        let (resp, s) = run_against_mock_upstream(
            bad_upstream,
            ProxyConfig::default(),
            b"GET http://up.example.test/ HTTP/1.1\r\n\r\n",
        );
        assert!(
            resp.starts_with("HTTP/1.1 502 Bad Gateway\r\n"),
            "bad upstream {:?} gave {resp:?}",
            String::from_utf8_lossy(bad_upstream)
        );
        assert_eq!(
            s.decisions,
            vec![EgressDecision::UpstreamFailedAfterEgress {
                target: up_target(),
                method: HttpMethod::Get,
                reason: EgressDenyReason::UpstreamProtocolError,
            }],
            "bad upstream {:?} gave {:?}",
            String::from_utf8_lossy(bad_upstream),
            s.decisions
        );
    }

    // Truncated Content-Length body after head written -> partial body only, ZERO appended HTTP/1.1 502!
    let (trunc_resp, trunc_summary) = run_against_mock_upstream(
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhi",
        ProxyConfig::default(),
        b"GET http://up.example.test/ HTTP/1.1\r\n\r\n",
    );
    assert_eq!(
        trunc_resp,
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 5\r\n\r\nhi"
    );
    assert!(!trunc_resp.contains("HTTP/1.1 502"), "{trunc_resp:?}");
    assert_eq!(
        trunc_summary.decisions,
        vec![EgressDecision::UpstreamFailedAfterEgress {
            target: up_target(),
            method: HttpMethod::Get,
            reason: EgressDenyReason::UpstreamProtocolError,
        }]
    );

    // Truncated request body is caught BEFORE dialing upstream -> 400 Bad Request + Denied(MalformedRequest).
    let upstream_none = MockUpstream::start(0, b"");
    let policy = up_policy();
    let routes = routes_to("up.example.test", 80, upstream_none.addr);
    let proxy = plain_proxy(policy, vec![], ProxyConfig::default(), routes);
    let addr = loopback_addr(&proxy);
    let resp = send_tcp(
        addr,
        b"POST http://up.example.test/ HTTP/1.1\r\nContent-Length: 10\r\n\r\nhi",
    );
    assert!(resp.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{resp}");
    let s = proxy.shutdown();
    let (hits, _) = upstream_none.join();
    assert_eq!(hits, 0);
    assert_eq!(
        s.decisions,
        vec![EgressDecision::Denied {
            target: Some(up_target()),
            reason: EgressDenyReason::MalformedRequest,
        }]
    );
}

#[test]
fn connect_pinned_closed_port_returns_connect_failed() {
    let closed_addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let fresh = super::tls::ConnectionDeadline::start(&ProxyConfig::default());
    assert!(matches!(
        connect_pinned(&[closed_addr], Duration::from_millis(200), fresh, || false),
        Err(EgressDenyReason::UpstreamConnectFailed)
    ));
}

#[test]
fn slow_client_hits_io_timeout_and_is_denied_cleanly() {
    let proxy = EgressProxy::start(
        EgressPolicy { rules: vec![] },
        vec![],
        ProxyListen::Loopback,
        ProxyConfig {
            io_timeout: Duration::from_millis(40),
            ..ProxyConfig::default()
        },
    )
    .unwrap();
    let addr = loopback_addr(&proxy);
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    // Hold open without sending headers so the proxy's read timeout fires.
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    let resp = String::from_utf8_lossy(&out);
    assert!(resp.starts_with("HTTP/1.1 400 Bad Request"));
    let summary = proxy.shutdown();
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Denied {
            target: None,
            reason: EgressDenyReason::MalformedRequest,
        }]
    );
}

#[test]
fn serialized_header_canonical_whitespace_secret_reconstruction_is_rejected() {
    let upstream = MockUpstream::start(0, b"");
    let policy = up_policy();
    let routes = routes_to("up.example.test", 80, upstream.addr);

    // Bound secret includes canonical ": " spacing that is absent on the raw
    // wire (`X-Test:marker`), so only scanning the final serialized ordinary
    // headers catches the reconstructed secret before dialing upstream.
    let proxy = EgressProxy::start_for_test(
        policy,
        vec![bound_for_test("LEAK_KEY", b"X-Test: marker")],
        ProxyListen::Loopback,
        ProxyConfig::default(),
        routes,
    )
    .unwrap();
    let addr = loopback_addr(&proxy);
    let resp = send_tcp(
        addr,
        b"GET http://up.example.test/ HTTP/1.1\r\nHost: up.example.test\r\nX-Test:marker\r\n\r\n",
    );
    assert!(resp.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{resp}");
    let summary = proxy.shutdown();
    let (hits, _) = upstream.join();
    assert_eq!(hits, 0, "zero bytes may leave upstream");
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Denied {
            target: Some(up_target()),
            reason: EgressDenyReason::RawCredentialRejected,
        }]
    );
}

#[test]
fn explicit_placeholder_substring_overlap_and_generated_containment_are_rejected() {
    // 1. Explicit placeholder sharing a substring (`example-secret`) with
    //    `example-secret-1234` must fail startup without echoing either value.
    let policy_explicit = EgressPolicy::parse_json(
        r#"{
            "rules": [{
                "host": "api.example.test",
                "credential": {
                    "header_name": "Authorization",
                    "scheme": "Bearer",
                    "secret_name": "API_KEY",
                    "placeholder_token": "token-example-secret"
                }
            }]
        }"#,
    )
    .unwrap();
    let err = EgressProxy::start(
        policy_explicit,
        vec![bound_for_test("API_KEY", b"example-secret-1234")],
        ProxyListen::Loopback,
        ProxyConfig::default(),
    )
    .unwrap_err();
    assert!(
        matches!(err, EgressProxyError::UnsafePlaceholder { ref secret_name } if secret_name == "API_KEY"),
        "expected UnsafePlaceholder, got {err:?}"
    );
    let msg = format!("{err} | {err:?}");
    assert!(!msg.contains("example-secret-1234"), "{msg}");
    assert!(!msg.contains("token-example-secret"), "{msg}");

    let boundary = [bound_for_test("BOUNDARY", b"prefix-abcdef-suffix")];
    assert!(!crate::secret::placeholder_overlaps_bound_secret(
        b"tok_abcde_12",
        &boundary,
    ));
    assert!(crate::secret::placeholder_overlaps_bound_secret(
        b"tok_abcdef_12",
        &boundary,
    ));

    // 2. Short secret (< 6 bytes) fully contained in an explicit placeholder
    //    is still caught via `min(6, placeholder.len(), secret.len())`.
    assert!(crate::secret::placeholder_overlaps_bound_secret(
        b"tok-ab-1234",
        &[bound_for_test("SHORT", b"ab")]
    ));

    // 3. Auto-generated placeholder containing a bound secret verbatim fails
    //    closed at startup so it can never trip the raw-secret scanner.
    let policy_gen = EgressPolicy::parse_json(
        r#"{
            "rules": [{
                "host": "api.example.test",
                "credential": {
                    "header_name": "X-Api-Key",
                    "secret_name": "PREFIX_SECRET"
                }
            }]
        }"#,
    )
    .unwrap();
    let gen_err = EgressProxy::start(
        policy_gen,
        vec![bound_for_test("PREFIX_SECRET", b"brokkr-egress-tok-")],
        ProxyListen::Loopback,
        ProxyConfig::default(),
    )
    .unwrap_err();
    assert!(
        matches!(gen_err, EgressProxyError::UnsafePlaceholder { ref secret_name } if secret_name == "PREFIX_SECRET"),
        "expected UnsafePlaceholder for generated collision, got {gen_err:?}"
    );
}

#[test]
fn zero_timeouts_and_reserved_proxy_env_names_are_rejected_at_startup() {
    for (label, cfg) in [
        (
            "zero connect_timeout",
            ProxyConfig {
                connect_timeout: Duration::ZERO,
                ..ProxyConfig::default()
            },
        ),
        (
            "zero io_timeout",
            ProxyConfig {
                io_timeout: Duration::ZERO,
                ..ProxyConfig::default()
            },
        ),
        (
            "zero max_connection_duration",
            ProxyConfig {
                max_connection_duration: Duration::ZERO,
                ..ProxyConfig::default()
            },
        ),
    ] {
        let err = EgressProxy::start(
            EgressPolicy { rules: vec![] },
            vec![],
            ProxyListen::Loopback,
            cfg,
        )
        .unwrap_err();
        assert!(
            matches!(err, EgressProxyError::InvalidConfig { .. }),
            "{label}: expected InvalidConfig, got {err:?}"
        );
        assert_eq!(
            err.to_string(),
            "invalid egress proxy configuration: timeouts and max_connection_duration must be non-zero"
        );
    }

    for reserved in [
        "HTTP_PROXY",
        "EGRESS_PROXY_SOCKET",
        "PATH",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "BROKKR_HOME",
        "TMPDIR",
        "HOME",
        "GIT_CONFIG_PARAMETERS",
    ] {
        let policy = EgressPolicy {
            rules: vec![crate::hands_data::egress::EgressRule {
                host: "api.example.test".to_string(),
                ports: vec![443],
                methods: None,
                path_prefixes: None,
                credential: Some(CredentialBinding {
                    header_name: "Authorization".to_string(),
                    scheme: Some("Bearer".to_string()),
                    secret_name: reserved.to_string(),
                    placeholder_token: None,
                }),
            }],
        };
        let err = EgressProxy::start(
            policy,
            vec![bound_for_test(reserved, b"some-real-secret")],
            ProxyListen::Loopback,
            ProxyConfig::default(),
        )
        .unwrap_err();
        assert!(
            matches!(
                err,
                EgressProxyError::Policy(EgressPolicyError::ReservedSecretName)
            ),
            "{reserved}: expected ReservedSecretName, got {err:?}"
        );
    }
}

#[test]
fn expired_client_read_and_flush_report_timed_out() {
    let (u1, _u2) = UnixStream::pair().unwrap();
    let mut expired_unix = DeadlinedClient::new(
        ProxySocket::Unix(u1),
        super::tls::ConnectionDeadline::expired_for_test(),
    );
    assert_eq!(
        expired_unix.flush().unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(
        expired_unix.read(&mut [0u8; 4]).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    let (t, _peer) = tcp_pair();
    let mut expired_tcp = DeadlinedClient::new(
        ProxySocket::Tcp(t),
        super::tls::ConnectionDeadline::expired_for_test(),
    );
    assert_eq!(
        expired_tcp.flush().unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
}

#[test]
fn expect_100_continue_strict_client_zero_body_and_write_error_paths() {
    let policy = up_policy();
    let upstream = MockUpstream::start(2, b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
    let routes = routes_to("up.example.test", 80, upstream.addr);

    let proxy = plain_proxy(
        policy.clone(),
        vec![],
        ProxyConfig::default(),
        routes.clone(),
    );
    let addr = loopback_addr(&proxy);

    // 1. Strict client sends headers ONLY, waits for exact `100 Continue`, and
    //    only then sends the POST body.
    let mut strict = TcpStream::connect(addr).unwrap();
    strict
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    strict
        .write_all(
            b"POST http://up.example.test/upload HTTP/1.1\r\n\
              Host: up.example.test\r\n\
              Expect: 100-Continue\r\n\
              Content-Length: 11\r\n\r\n",
        )
        .unwrap();
    strict.flush().unwrap();
    let mut interim = [0u8; 25];
    strict.read_exact(&mut interim).unwrap();
    assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
    strict.write_all(b"hello world").unwrap();
    strict.flush().unwrap();
    let mut final_resp = Vec::new();
    strict.read_to_end(&mut final_resp).unwrap();
    let final_str = String::from_utf8_lossy(&final_resp);
    assert!(final_str.starts_with("HTTP/1.1 200 OK\r\n"), "{final_str}");
    assert!(final_str.ends_with("\r\n\r\nok"), "{final_str}");

    // 2. Expect: 100-continue with Content-Length: 0 skips 100 Continue.
    let zero_resp = send_tcp(
        addr,
        b"POST http://up.example.test/empty HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(zero_resp.starts_with("HTTP/1.1 200 OK\r\n"), "{zero_resp}");

    let _ = proxy.shutdown();
    let (hits, captured) = upstream.join();
    assert_eq!(hits, 2);
    assert!(!captured[0].to_ascii_lowercase().contains("expect:"));
    assert!(captured[0].ends_with("\r\n\r\nhello world"));

    // 3. Deterministic EPIPE when writing `100 Continue` to an already-closed
    //    Unix peer records MalformedRequest cleanly.
    let (srv_u, mut cli_u) = UnixStream::pair().unwrap();
    cli_u
        .write_all(
            b"POST http://up.example.test/drop HTTP/1.1\r\n\
              Expect: 100-continue\r\n\
              Content-Length: 5\r\n\r\n",
        )
        .unwrap();
    drop(cli_u);
    let state = test_state(
        policy,
        vec![],
        UpstreamConnector::TestPlain {
            routes,
            allow_cleartext_credentials: false,
        },
    );
    let dl = super::tls::ConnectionDeadline::start(&ProxyConfig::default());
    super::http::handle_client(
        DeadlinedClient::new(ProxySocket::Unix(srv_u), dl),
        dl,
        &state,
    );
    assert_eq!(
        state.snapshot().decisions,
        vec![EgressDecision::Denied {
            target: Some(up_target()),
            reason: EgressDenyReason::MalformedRequest,
        }]
    );
}

#[test]
fn bodyless_head_204_and_304_responses_ignore_content_length_cap() {
    let policy = up_policy();
    let cfg = ProxyConfig {
        max_response_body_bytes: 16,
        ..ProxyConfig::default()
    };

    for (method, req_line, resp_head, expected_status) in [
        (
            HttpMethod::Head,
            "HEAD http://up.example.test/blob HTTP/1.1\r\n\r\n",
            &b"HTTP/1.1 200 OK\r\nContent-Length: 999999\r\n\r\n"[..],
            200u16,
        ),
        (
            HttpMethod::Get,
            "GET http://up.example.test/cached HTTP/1.1\r\n\r\n",
            &b"HTTP/1.1 304 Not Modified\r\nContent-Length: 999999\r\n\r\n"[..],
            304u16,
        ),
        (
            HttpMethod::Get,
            "GET http://up.example.test/empty HTTP/1.1\r\n\r\n",
            &b"HTTP/1.1 204 No Content\r\nContent-Length: 999999\r\n\r\n"[..],
            204u16,
        ),
    ] {
        let upstream = MockUpstream::start(1, resp_head);
        let routes = routes_to("up.example.test", 80, upstream.addr);
        let proxy = plain_proxy(policy.clone(), vec![], cfg.clone(), routes);
        let addr = loopback_addr(&proxy);
        let reply = send_tcp(addr, req_line.as_bytes());
        assert!(
            reply.starts_with(&format!("HTTP/1.1 {expected_status} ")),
            "expected {expected_status}, got {reply}"
        );
        assert!(reply.contains("Content-Length: 999999\r\n"), "{reply}");
        let summary = proxy.shutdown();
        let _ = upstream.join();
        assert_eq!(
            summary.decisions,
            vec![EgressDecision::Allowed {
                target: up_target(),
                method,
                status: expected_status,
            }]
        );
    }
}

#[test]
fn outbound_head_preallocates_exact_capacity_and_large_body_buffers_cleanly() {
    let policy = up_policy();
    let state = test_state(
        policy.clone(),
        vec![bound_for_test("K", "s".repeat(256).as_bytes())],
        UpstreamConnector::direct(),
    );
    let parsed = super::http::ParsedRequest {
        method: HttpMethod::Get,
        raw_host: "up.example.test".to_string(),
        port: 443,
        path: "/v1/data".to_string(),
        headers: vec![("X-Custom".to_string(), "ok".to_string())],
        content_length: 0,
        expect_continue: false,
    };
    for scheme in [Some("Bearer".to_string()), None] {
        let cred = ResolvedCredential {
            header_name: "Authorization".to_string(),
            scheme,
            secret_index: 0,
            expected_header_value: "unused".to_string(),
        };
        let head =
            super::http::build_outbound_head(&parsed, "up.example.test", true, Some(&cred), &state)
                .unwrap();
        assert_eq!(
            head.len(),
            head.capacity(),
            "reserve_exact must avoid reallocation while holding plaintext secret bytes"
        );
    }

    // Body larger than 8 KiB COPY_BUF_BYTES is read into pre-allocated
    // Zeroizing<Vec<u8>> via Zeroizing<[u8; 8192]> and scanned cleanly.
    let upstream = MockUpstream::start(0, b"");
    let routes = routes_to("up.example.test", 80, upstream.addr);
    let proxy = EgressProxy::start_for_test(
        policy,
        vec![bound_for_test("K", REAL_SECRET.as_bytes())],
        ProxyListen::Loopback,
        ProxyConfig::default(),
        routes,
    )
    .unwrap();
    let addr = loopback_addr(&proxy);
    let mut body = "p".repeat(12 * 1024);
    body.push_str(REAL_SECRET);
    let req = format!(
        "POST http://up.example.test/big HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let resp = send_tcp(addr, req.as_bytes());
    assert!(resp.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{resp}");
    let summary = proxy.shutdown();
    let (hits, _) = upstream.join();
    assert_eq!(hits, 0);
    assert_eq!(
        summary.decisions,
        vec![EgressDecision::Denied {
            target: Some(up_target()),
            reason: EgressDenyReason::RawCredentialRejected,
        }]
    );
}

#[test]
fn sanitized_hosts_that_reconstruct_bound_secrets_are_redacted() {
    let proxy = EgressProxy::start(
        up_policy(),
        vec![bound_for_test("KEY", b"sample?token")],
        ProxyListen::Loopback,
        ProxyConfig::default(),
    )
    .unwrap();
    let addr = loopback_addr(&proxy);
    for (method, reason) in [
        ("GET", EgressDenyReason::InvalidHost),
        ("TRACE", EgressDenyReason::MethodNotAllowed),
    ] {
        let request = format!("{method} / HTTP/1.1\r\nHost: sample\ttoken\r\n\r\n");
        let reply = send_tcp(addr, request.as_bytes());
        assert!(reply.starts_with(&format!("HTTP/1.1 {}\r\n", reason.http_status())));
        assert_eq!(
            proxy.decisions().decisions.last(),
            Some(&EgressDecision::Denied {
                target: None,
                reason
            })
        );
    }
}

#[test]
fn extreme_proxy_config_is_rejected_at_startup() {
    for (config, detail) in [
        (
            ProxyConfig {
                max_connection_duration: Duration::MAX,
                ..ProxyConfig::default()
            },
            "max_connection_duration exceeds 24 hours",
        ),
        (
            ProxyConfig {
                max_header_bytes: usize::MAX,
                ..ProxyConfig::default()
            },
            "max_header_bytes exceeds 1 MiB",
        ),
        (
            ProxyConfig {
                max_request_body_bytes: u64::MAX,
                ..ProxyConfig::default()
            },
            "max_request_body_bytes exceeds 16 MiB",
        ),
    ] {
        let error =
            EgressProxy::start(up_policy(), vec![], ProxyListen::Loopback, config).unwrap_err();
        assert!(
            matches!(error, EgressProxyError::InvalidConfig { detail: actual } if actual == detail),
            "{detail}: {error:?}"
        );
    }
}

#[test]
fn seat_proxy_environment_names_are_reserved_for_both_listeners() {
    for listen in [ProxyListen::Loopback, ProxyListen::Unix] {
        let proxy =
            EgressProxy::start(up_policy(), vec![], listen, ProxyConfig::default()).unwrap();
        let config = proxy.seat_config();
        assert!(!config.env.is_empty());
        for (name, _) in config.env {
            let mut policy = up_policy();
            policy.rules[0].credential = Some(CredentialBinding {
                header_name: "Authorization".to_string(),
                scheme: None,
                secret_name: name.clone(),
                placeholder_token: None,
            });
            assert!(
                matches!(
                    policy.validate(),
                    Err(EgressPolicyError::ReservedSecretName)
                ),
                "{listen:?} emits unreserved environment key {name}"
            );
        }
    }
}

#[test]
fn idle_accept_after_fd_exhaustion_shuts_down_without_a_wake_socket() {
    for listen in [ProxyListen::Loopback, ProxyListen::Unix] {
        let (listener, endpoint, unix_dir) = bind_listener(listen).unwrap();
        let state = Arc::new(test_state(up_policy(), vec![], UpstreamConnector::direct()));
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let loop_state = Arc::clone(&state);
        let loop_flag = Arc::clone(&shutdown_flag);
        let (ready, observed) = std::sync::mpsc::channel();
        let accept_thread = thread::spawn(move || {
            let mut first = true;
            accept_loop_with(
                &mut || {
                    if std::mem::take(&mut first) {
                        return Err(io::Error::from_raw_os_error(libc::EMFILE));
                    }
                    let result = accept_client(&listener);
                    if let Err(error) = &result {
                        let _ = ready.send(error.kind());
                    }
                    result
                },
                loop_state,
                loop_flag,
            );
        });
        assert_eq!(
            observed.recv_timeout(Duration::from_secs(2)),
            Ok(io::ErrorKind::WouldBlock),
            "{listen:?} idle accept after EMFILE must return without any incoming connection"
        );
        let proxy = EgressProxy {
            endpoint,
            placeholders: BTreeMap::new(),
            state,
            shutdown_flag,
            accept_thread: Some(accept_thread),
            _unix_dir: unix_dir,
        };
        assert_eq!(
            proxy.shutdown(),
            ProxySummary {
                decisions: vec![],
                dropped_decisions: 0,
                denials: BTreeMap::new(),
            }
        );
    }
}

#[test]
fn worker_spawn_failure_rejects_and_releases_capacity() {
    let (client, mut peer) = UnixStream::pair().unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let state = Arc::new(test_state(up_policy(), vec![], UpstreamConnector::direct()));
    let mut workers = Vec::new();
    dispatch_worker_with(
        ProxySocket::Unix(client),
        &state,
        &mut workers,
        ProxySocket::clone_shutdown_handle,
        |_| Err(io::Error::from_raw_os_error(libc::EAGAIN)),
    );
    let mut response = String::new();
    peer.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 503 Service Unavailable\r\n"));
    assert_eq!(workers.len(), 0);
    assert_eq!(state.active_connections.load(Ordering::SeqCst), 0);
    assert_eq!(
        state.snapshot().decisions,
        vec![EgressDecision::Denied {
            target: None,
            reason: EgressDenyReason::ConcurrencyLimitReached,
        }]
    );
}

#[test]
fn accept_loop_drops_post_shutdown_socket_without_dispatching() {
    let (client, mut peer) = UnixStream::pair().unwrap();
    let state = Arc::new(test_state(up_policy(), vec![], UpstreamConnector::direct()));
    let mut socket = Some(ProxySocket::Unix(client));
    accept_loop_with(
        &mut || {
            Ok(socket
                .take()
                .expect("loop must break after first post-shutdown accept"))
        },
        Arc::clone(&state),
        Arc::new(AtomicBool::new(true)),
    );
    let mut response = Vec::new();
    peer.read_to_end(&mut response).unwrap();
    assert!(response.is_empty());
    assert!(state.snapshot().decisions.is_empty());
}

fn assert_nonblocking_would_block(sock: &ProxySocket, context: &str) {
    let flags = match sock {
        ProxySocket::Tcp(s) => rustix::fs::fcntl_getfl(s).unwrap(),
        ProxySocket::Unix(s) => rustix::fs::fcntl_getfl(s).unwrap(),
    };
    assert!(
        flags.contains(rustix::fs::OFlags::NONBLOCK),
        "{context}: socket must be switched to non-blocking before reading"
    );
    let mut buf = [0u8; 64];
    let err = match sock {
        ProxySocket::Tcp(s) => Read::read(&mut { s }, &mut buf),
        ProxySocket::Unix(s) => Read::read(&mut { s }, &mut buf),
    }
    .unwrap_err();
    assert_eq!(
        err.kind(),
        io::ErrorKind::WouldBlock,
        "{context}: fallback must fail immediately with WouldBlock instead of blocking"
    );
}

#[test]
fn apply_read_timeout_tolerates_peer_closed_errors_and_propagates_others() {
    let dur = Duration::from_secs(5);

    // 1. Success passes the timeout through; non-peer-closed errors propagate.
    let (srv, _cli) = UnixStream::pair().unwrap();
    let sock = ProxySocket::Unix(srv);
    assert!(apply_read_timeout_with(&sock, dur, |_, got| {
        assert_eq!(got, dur);
        Ok(())
    })
    .is_ok());
    let err = apply_read_timeout_with(&sock, dur, |_, _| {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    })
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

    // 2. Peer-closed errors drain already-buffered request bytes without blocking.
    let (srv, mut cli) = UnixStream::pair().unwrap();
    let req = b"POST http://up.example.test/drop HTTP/1.1\r\n\r\n";
    cli.write_all(req).unwrap();
    drop(cli);
    let sock = ProxySocket::Unix(srv);
    apply_read_timeout_with(&sock, dur, |_, _| {
        Err(io::Error::from(io::ErrorKind::InvalidInput))
    })
    .unwrap();
    let ProxySocket::Unix(mut srv) = sock else {
        unreachable!();
    };
    let mut drained = Vec::new();
    srv.read_to_end(&mut drained).unwrap();
    assert_eq!(drained, req);

    // 3. Every tolerated error switches a real open silent socket (Unix and TCP)
    //    to non-blocking so the subsequent read returns WouldBlock immediately.
    for kind in [
        io::ErrorKind::InvalidInput,
        io::ErrorKind::NotConnected,
        io::ErrorKind::ConnectionReset,
        io::ErrorKind::BrokenPipe,
    ] {
        let (srv, _silent_peer) = UnixStream::pair().unwrap();
        let sock = ProxySocket::Unix(srv);
        apply_read_timeout_with(&sock, dur, |_, _| Err(io::Error::from(kind))).unwrap();
        assert_nonblocking_would_block(&sock, &format!("Unix fallback for {kind:?}"));
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let _silent_tcp_peer = TcpStream::connect(addr).unwrap();
    let (srv_tcp, _) = listener.accept().unwrap();
    let tcp_sock = ProxySocket::Tcp(srv_tcp);
    apply_read_timeout_with(&tcp_sock, dur, |_, _| {
        Err(io::Error::from(io::ErrorKind::InvalidInput))
    })
    .unwrap();
    assert_nonblocking_would_block(&tcp_sock, "TCP fallback for InvalidInput");
}

#[test]
fn egress_rejects_reflected_credentials_before_releasing_response_bytes() {
    let reflected = EgressDenyReason::RawCredentialRejected;
    let padded = format!(
        "HTTP/1.1 204 No Content\r\nX-Key: {REAL_SECRET}\r\nX-Pad: {}\r\n\r\n",
        "x".repeat(4096)
    );
    let limit = ProxyConfig::default().max_response_header_bytes;
    let mut reader = std::io::BufReader::with_capacity(31, padded.as_bytes());
    let Ok(Some(head)) = http::read_head_bounded(&mut reader, limit) else {
        panic!("padded response fits the configured limit")
    };
    let head: zeroize::Zeroizing<Vec<u8>> = head;
    assert_eq!(head.capacity(), limit);
    assert_eq!(head.as_slice(), padded.as_bytes());
    assert!(matches!(
        http::read_head_bounded(&mut reader, usize::MAX),
        Err(http::HeadReadError::TooLarge)
    ));
    for (response, reason, status, limit) in [
        (padded.as_bytes(), reflected, 403, 0),
        (
            b"HTTP/1.1 200 OK\r\nContent-Encoding: Identity\r\n\r\nsk-live-super-secret-value-9999",
            reflected,
            403,
            64,
        ),
        (
            b"HTTP/1.1 200 OK\r\n\r\n",
            EgressDenyReason::ResponseTooLarge,
            502,
            u64::MAX,
        ),
        (
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhi",
            EgressDenyReason::UpstreamProtocolError,
            502,
            64,
        ),
    ] {
        let upstream = MockUpstream::start(1, response);
        let proxy = plain_proxy(
            up_policy(),
            vec![bound_for_test("KEY", REAL_SECRET.as_bytes())],
            ProxyConfig {
                max_response_body_bytes: limit,
                ..Default::default()
            },
            routes_to("up.example.test", 80, upstream.addr),
        );
        let answer = send_tcp(
            loopback_addr(&proxy),
            b"GET http://up.example.test/ HTTP/1.1\r\n\r\n",
        );
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status} ")),
            "{answer}"
        );
        assert!(!answer.contains(REAL_SECRET));
        let summary = proxy.shutdown();
        let expected = if reason == reflected {
            BTreeMap::from([(reflected, 1)])
        } else {
            BTreeMap::new()
        };
        assert_eq!(summary.denials, expected);
        assert_eq!(
            summary.decisions,
            [EgressDecision::UpstreamFailedAfterEgress {
                target: up_target(),
                method: HttpMethod::Get,
                reason,
            }]
        );
        upstream.join();
    }
}

#[test]
fn egress_refuses_gzip_reflection_and_requests_identity() {
    // gzip.compress(REAL_SECRET.encode(), mtime=0)
    let upstream = MockUpstream::start(
        1,
        b"HTTP/1.1 200 OK\r\nContent-Encoding: identity\r\ncOntent-Encoding: gzip\r\n\r\n\
        \x1f\x8b\x08\x00\x00\x00\x00\x00\x02\xff\x2b\xce\xd6\xcd\xc9\x2c\x4b\xd5\x2d\x2e\
        \x2d\x48\x2d\xd2\x2d\x4e\x4d\x2e\x4a\x2d\xd1\x2d\x4b\xcc\x29\x4d\xd5\xb5\x04\x02\
        \x00\x18\xd7\xe6\xec\x1f\x00\x00\x00",
    );
    let policy = EgressPolicy::parse_json(
        r#"{"rules":[{"host":"up.example.test","ports":[80],
        "credential":{"header_name":"X-Key","secret_name":"KEY"}}]}"#,
    )
    .unwrap();
    let proxy = plain_proxy(
        policy,
        vec![bound_for_test("KEY", REAL_SECRET.as_bytes())],
        ProxyConfig::default(),
        routes_to("up.example.test", 80, upstream.addr),
    );
    let request = format!(
        "GET http://up.example.test/ HTTP/1.1\r\nAccept-Encoding: gzip\r\nX-Key: {}\r\n\r\n",
        proxy.placeholders["KEY"]
    );
    let answer = send_tcp(loopback_addr(&proxy), request.as_bytes());
    let (_, requests) = upstream.join();
    assert!(requests[0].contains(&format!("X-Key: {REAL_SECRET}\r\n")));
    assert!(answer.starts_with("HTTP/1.1 403 Forbidden"), "{answer}");
    assert!(answer.ends_with("\r\n\r\negress denied\n"));
    let encodings: Vec<_> = requests[0]
        .lines()
        .filter(|line| line.to_ascii_lowercase().starts_with("accept-encoding:"))
        .collect();
    assert_eq!(encodings, ["Accept-Encoding: identity"]);
    assert_eq!(
        proxy.shutdown().denials,
        BTreeMap::from([(EgressDenyReason::RawCredentialRejected, 1)])
    );
}
