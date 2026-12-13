use std::collections::BTreeSet;

use super::validate::{
    normalize_request_host, sanitize_decision_host, MAX_HOST_LEN, MAX_PLACEHOLDER_LEN,
    MIN_PLACEHOLDER_LEN,
};
use super::*;

fn basic_rule(host: &str) -> EgressRule {
    EgressRule {
        host: host.to_string(),
        ports: vec![443],
        methods: None,
        path_prefixes: None,
        credential: None,
    }
}

fn req<'a>(host: &'a str, port: u16, method: HttpMethod, path: &'a str) -> EgressRequest<'a> {
    EgressRequest {
        host,
        port,
        method,
        path,
    }
}

#[test]
fn parse_json_defaults_port_to_443_and_refuses_unknown_and_duplicate_keys() {
    let policy = EgressPolicy::parse_json(r#"{"rules":[{"host":"api.example.com"}]}"#).unwrap();
    assert_eq!(policy.rules.len(), 1);
    assert_eq!(policy.rules[0].ports, vec![443]);
    assert!(policy.rules[0].methods.is_none());
    assert!(policy.rules[0].path_prefixes.is_none());
    assert!(policy.rules[0].credential.is_none());

    for bad_json in [
        r#"{"rules":[],"extra":true}"#,
        r#"{"rules":[{"host":"api.example.com","wildcard":true}]}"#,
        r#"{"rules":[{"host":"api.example.com","credential":{"header_name":"Authorization","secret_name":"API_KEY","extra":"nope"}}]}"#,
        r#"{"rules":[{"host":"a.example.com","host":"b.example.com"}]}"#,
    ] {
        assert!(
            matches!(
                EgressPolicy::parse_json(bad_json),
                Err(EgressPolicyError::InvalidJson(_))
            ),
            "must refuse {bad_json}"
        );
    }
}

#[test]
fn http_method_roundtrips_all_variants_and_refuses_tunnel_and_lowercase() {
    let all = [
        (HttpMethod::Get, "GET"),
        (HttpMethod::Head, "HEAD"),
        (HttpMethod::Post, "POST"),
        (HttpMethod::Put, "PUT"),
        (HttpMethod::Patch, "PATCH"),
        (HttpMethod::Delete, "DELETE"),
        (HttpMethod::Options, "OPTIONS"),
    ];
    for (method, wire) in all {
        assert_eq!(method.as_str(), wire);
        assert_eq!(HttpMethod::parse(wire), Some(method));
    }
    for rejected in ["CONNECT", "TRACE", "get", "Post", "", "GET "] {
        assert_eq!(
            HttpMethod::parse(rejected),
            None,
            "must reject {rejected:?}"
        );
    }
}

#[test]
fn rule_host_and_request_host_refuse_empty_and_trailing_dot_labels() {
    for bad in [
        "",
        ".",
        "api.example.com.",
        ".api.example.com",
        "api..example.com",
        "-api.example.com",
        "api-.example.com",
        "api_1.example.com",
        "api example.com",
        "api\t.example.com",
        "api\n.example.com",
        "api.ex\x7f.com",
        "bücher.example.com",
    ] {
        let mut p = EgressPolicy {
            rules: vec![basic_rule(bad)],
        };
        assert!(
            matches!(p.validate(), Err(EgressPolicyError::InvalidHost)),
            "rule must reject {bad:?}"
        );
        assert_eq!(
            normalize_request_host(bad),
            Err(EgressDenyReason::InvalidHost),
            "request must reject {bad:?}"
        );
        p.rules[0].host = "api.example.com".to_string();
        assert_eq!(
            p.evaluate(&req(bad, 443, HttpMethod::Get, "/")),
            Err(EgressDenyReason::InvalidHost)
        );
    }
}

#[test]
fn rule_host_enforces_lowercase_no_wildcards_length_and_ip_refusal() {
    let upper = EgressPolicy {
        rules: vec![basic_rule("Api.Example.COM")],
    };
    assert!(matches!(
        upper.validate(),
        Err(EgressPolicyError::NonCanonicalHost)
    ));
    assert_eq!(
        normalize_request_host("Api.Example.COM"),
        Ok("api.example.com".to_string())
    );

    let wild = EgressPolicy {
        rules: vec![basic_rule("*.example.com")],
    };
    assert!(matches!(
        wild.validate(),
        Err(EgressPolicyError::WildcardNotAllowed)
    ));
    assert_eq!(
        normalize_request_host("*.example.com"),
        Err(EgressDenyReason::InvalidHost)
    );

    for ip_like in [
        "127.0.0.1",
        "169.254.169.254",
        "10.0.0.1",
        "127.1",
        "127.0.1",
        "2130706433",
        "0177.0.0.1",
        "0x7f000001",
        "0x7f.0.0.1",
        "::1",
        "[::1]",
        "::ffff:127.0.0.1",
        "[::ffff:127.0.0.1]",
        "fe80::1%eth0",
        "host:443",
        "host%20name",
        "[host]",
    ] {
        let p = EgressPolicy {
            rules: vec![basic_rule(ip_like)],
        };
        assert!(
            matches!(p.validate(), Err(EgressPolicyError::IpLiteralNotAllowed)),
            "rule must reject IP/delimiter host {ip_like:?}"
        );
        assert_eq!(
            normalize_request_host(ip_like),
            Err(EgressDenyReason::BlockedIpLiteral),
            "request must reject IP/delimiter host {ip_like:?}"
        );
    }

    assert_eq!(
        normalize_request_host("0X7f.0.0.1"),
        Err(EgressDenyReason::BlockedIpLiteral)
    );
    assert_eq!(
        normalize_request_host("0x.example.com"),
        Ok("0x.example.com".to_string())
    );
    assert_eq!(
        normalize_request_host("1.2.3.4.5"),
        Ok("1.2.3.4.5".to_string())
    );
}

#[test]
fn rule_host_enforces_label_and_total_length_boundaries() {
    let label_63 = "a".repeat(63);
    let label_64 = "a".repeat(64);
    assert!(EgressPolicy {
        rules: vec![basic_rule(&format!("{label_63}.com"))]
    }
    .validate()
    .is_ok());
    assert!(matches!(
        EgressPolicy {
            rules: vec![basic_rule(&format!("{label_64}.com"))]
        }
        .validate(),
        Err(EgressPolicyError::InvalidHost)
    ));

    let host_253 = format!(
        "{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(61)
    );
    assert_eq!(host_253.len(), MAX_HOST_LEN);
    assert!(EgressPolicy {
        rules: vec![basic_rule(&host_253)]
    }
    .validate()
    .is_ok());
    let host_254 = format!("{host_253}e");
    assert_eq!(host_254.len(), MAX_HOST_LEN + 1);
    assert!(matches!(
        EgressPolicy {
            rules: vec![basic_rule(&host_254)]
        }
        .validate(),
        Err(EgressPolicyError::InvalidHost)
    ));
    assert_eq!(
        normalize_request_host(&host_254),
        Err(EgressDenyReason::InvalidHost)
    );
    assert!(EgressPolicy {
        rules: vec![basic_rule("a-1.0-z.x")]
    }
    .validate()
    .is_ok());
}

#[test]
fn rule_ports_methods_and_path_prefixes_enforce_all_invariants() {
    let mut r = basic_rule("api.example.com");
    r.ports = vec![];
    assert!(matches!(
        EgressPolicy { rules: vec![r] }.validate(),
        Err(EgressPolicyError::EmptyPorts)
    ));

    let mut r = basic_rule("api.example.com");
    r.ports = vec![0];
    assert!(matches!(
        EgressPolicy { rules: vec![r] }.validate(),
        Err(EgressPolicyError::ZeroPort)
    ));

    let mut r = basic_rule("api.example.com");
    r.ports = vec![443, 80, 443];
    assert!(matches!(
        EgressPolicy { rules: vec![r] }.validate(),
        Err(EgressPolicyError::DuplicatePort { port: 443 })
    ));

    let mut r = basic_rule("api.example.com");
    r.methods = Some(BTreeSet::new());
    assert!(matches!(
        EgressPolicy { rules: vec![r] }.validate(),
        Err(EgressPolicyError::EmptyMethods)
    ));

    let mut r = basic_rule("api.example.com");
    r.path_prefixes = Some(vec![]);
    assert!(matches!(
        EgressPolicy { rules: vec![r] }.validate(),
        Err(EgressPolicyError::EmptyPathPrefixes)
    ));

    let mut r = basic_rule("api.example.com");
    r.path_prefixes = Some(vec!["/v1".to_string(), "/v1".to_string()]);
    assert!(matches!(
        EgressPolicy { rules: vec![r] }.validate(),
        Err(EgressPolicyError::DuplicatePathPrefix)
    ));

    for bad in [
        "",
        "v1/chat",
        "/v1?a=1",
        "/v1#frag",
        "/v1\\admin",
        "/v1/../admin",
        "/v1/./chat",
        "/v1/%2e%2e/admin",
        "/v1/%2E/admin",
        "/v1/%2e",
        "/v1/%2fadmin",
        "/v1/%5Cadmin",
        "/v1 bad",
        "/v1\x00",
    ] {
        let mut r = basic_rule("api.example.com");
        r.path_prefixes = Some(vec![bad.to_string()]);
        assert!(
            matches!(
                EgressPolicy { rules: vec![r] }.validate(),
                Err(EgressPolicyError::InvalidPathPrefix)
            ),
            "must reject path prefix {bad:?}"
        );
    }

    let mut r = basic_rule("api.example.com");
    r.path_prefixes = Some(vec!["/v1/%20ok".to_string(), "/v2/%".to_string()]);
    assert!(EgressPolicy { rules: vec![r] }.validate().is_ok());
}

#[test]
fn credential_binding_validation_enforces_header_scheme_secret_and_placeholder() {
    let base_cred = || CredentialBinding {
        header_name: "Authorization".to_string(),
        scheme: Some("Bearer".to_string()),
        secret_name: "OPENAI_API_KEY".to_string(),
        placeholder_token: Some("brokkr-tok-123456".to_string()),
    };
    let validate = |credential| {
        let mut rule = basic_rule("api.example.com");
        rule.credential = Some(credential);
        EgressPolicy { rules: vec![rule] }.validate()
    };

    let mut ok = base_cred();
    ok.header_name = "X-Api_Key.v1!#$%&'*+^`|~".to_string();
    ok.scheme = Some("Token_1.0".to_string());
    ok.placeholder_token = Some("p".repeat(MIN_PLACEHOLDER_LEN));
    assert!(validate(ok).is_ok());

    let mut ok_max = base_cred();
    ok_max.header_name = "x".repeat(128);
    ok_max.scheme = Some("s".repeat(64));
    ok_max.placeholder_token = Some("t".repeat(MAX_PLACEHOLDER_LEN));
    assert!(validate(ok_max).is_ok());

    for bad in ["", "Bad Header", "Bad:Header", &"x".repeat(129)] {
        let mut c = base_cred();
        c.header_name = bad.to_string();
        assert!(matches!(
            validate(c),
            Err(EgressPolicyError::InvalidHeaderName)
        ));
    }

    for forbidden in [
        "Host",
        "Content-Length",
        "eXpEcT",
        "Transfer-Encoding",
        "Connection",
        "Keep-Alive",
        "Proxy-Authenticate",
        "Proxy-Authorization",
        "Proxy-Connection",
        "TE",
        "Trailer",
        "Upgrade",
    ] {
        let mut c = base_cred();
        c.header_name = forbidden.to_string();
        assert!(
            matches!(validate(c), Err(EgressPolicyError::ForbiddenHeaderName)),
            "must forbid header {forbidden}"
        );
    }

    for bad in ["", "Bad Scheme", "Bad:Scheme", &"s".repeat(65)] {
        let mut c = base_cred();
        c.scheme = Some(bad.to_string());
        assert!(matches!(
            validate(c),
            Err(EgressPolicyError::InvalidCredentialScheme)
        ));
    }

    for bad in ["", "1ABC", "lower", "API-KEY", "API KEY"] {
        let mut c = base_cred();
        c.secret_name = bad.to_string();
        assert!(matches!(
            validate(c),
            Err(EgressPolicyError::InvalidSecretName)
        ));
    }

    for bad in [
        "short77",
        &"x".repeat(MAX_PLACEHOLDER_LEN + 1),
        "has space in token",
        "has\x7fcontrol",
        "has\nnewline123",
    ] {
        let mut c = base_cred();
        c.placeholder_token = Some(bad.to_string());
        assert!(matches!(
            validate(c),
            Err(EgressPolicyError::InvalidPlaceholderToken)
        ));
    }
}

#[test]
fn canonical_json_and_digest_are_order_independent_for_sets_and_sensitive_to_changes() {
    let p1 = EgressPolicy::parse_json(
        r#"{
            "rules": [{
                "host": "api.example.com",
                "ports": [8443, 443],
                "methods": ["POST", "GET"],
                "path_prefixes": ["/v2", "/v1"],
                "credential": {
                    "secret_name": "OPENAI_API_KEY",
                    "header_name": "Authorization",
                    "scheme": "Bearer",
                    "placeholder_token": "tok-aaaaaaaa"
                }
            }]
        }"#,
    )
    .unwrap();
    let p2 = EgressPolicy::parse_json(
        r#"{
            "rules": [{
                "credential": {
                    "placeholder_token": "tok-aaaaaaaa",
                    "scheme": "Bearer",
                    "header_name": "Authorization",
                    "secret_name": "OPENAI_API_KEY"
                },
                "path_prefixes": ["/v1", "/v2"],
                "methods": ["GET", "POST"],
                "ports": [443, 8443],
                "host": "api.example.com"
            }]
        }"#,
    )
    .unwrap();

    let expected_json = r#"{"rules":[{"credential":{"header_name":"Authorization","placeholder_token":"tok-aaaaaaaa","scheme":"Bearer","secret_name":"OPENAI_API_KEY"},"host":"api.example.com","methods":["GET","POST"],"path_prefixes":["/v1","/v2"],"ports":[443,8443]}]}"#;
    let expected_digest = "0a09e102e5f6baa2522733a74a0ae9bc5a48c7a3901968bc93c30c50745e9bf2";
    assert_eq!(p1.canonical_json().unwrap(), expected_json);
    assert_eq!(p2.canonical_json().unwrap(), expected_json);
    let d1 = p1.canonical_digest().unwrap();
    let d2 = p2.canonical_digest().unwrap();
    assert_eq!(d1, expected_digest);
    assert_eq!(d2, expected_digest);
    assert!(canonical::is_sha256_hex(&d1));

    let minimal = EgressPolicy::parse_json(
        r#"{"rules":[{"host":"api.example.com","credential":{"header_name":"X-Key","secret_name":"KEY_1"}}]}"#,
    )
    .unwrap();
    let min_json = minimal.canonical_json().unwrap();
    assert!(!min_json.contains("scheme"));
    assert!(!min_json.contains("placeholder_token"));
    assert!(!min_json.contains("methods"));
    assert!(!min_json.contains("path_prefixes"));
    assert_ne!(minimal.canonical_digest().unwrap(), d1);

    let no_cred = EgressPolicy::parse_json(r#"{"rules":[{"host":"api.example.com"}]}"#).unwrap();
    let no_cred_json = no_cred.canonical_json().unwrap();
    assert!(!no_cred_json.contains("credential"));
    assert!(canonical::is_sha256_hex(
        &no_cred.canonical_digest().unwrap()
    ));

    let bad = EgressPolicy {
        rules: vec![basic_rule("BAD.HOST")],
    };
    assert!(matches!(
        bad.canonical_json(),
        Err(EgressPolicyError::NonCanonicalHost)
    ));
    assert!(matches!(
        bad.canonical_digest(),
        Err(EgressPolicyError::NonCanonicalHost)
    ));
}

#[test]
fn evaluate_enforces_host_port_method_path_and_specificity_ranking() {
    let policy = multi_rule_policy();

    let m0 = policy
        .evaluate(&req(
            "API.Example.COM",
            443,
            HttpMethod::Get,
            "/v1/models?limit=5",
        ))
        .unwrap();
    assert_eq!(m0.rule_index, 0);
    assert_eq!(m0.normalized_host, "api.example.com");

    let m1 = policy
        .evaluate(&req(
            "api.example.com",
            443,
            HttpMethod::Post,
            "/v1/chat/completions",
        ))
        .unwrap();
    assert_eq!(m1.rule_index, 1);

    assert_eq!(
        policy
            .evaluate(&req("api.example.com", 8080, HttpMethod::Post, "/health"))
            .unwrap()
            .rule_index,
        1
    );
    assert_eq!(
        policy
            .evaluate(&req(
                "api.example.com",
                8080,
                HttpMethod::Post,
                "/health/live"
            ))
            .unwrap()
            .rule_index,
        1
    );
    assert_eq!(
        policy.evaluate(&req("api.example.com", 8080, HttpMethod::Post, "/healthz")),
        Err(EgressDenyReason::PathNotAllowed)
    );
    assert_eq!(
        policy.evaluate(&req("api.example.com", 8080, HttpMethod::Post, "/v1/chat")),
        Err(EgressDenyReason::PathNotAllowed)
    );
    assert_eq!(
        policy
            .evaluate(&req(
                "open.example.com",
                80,
                HttpMethod::Delete,
                "/anything/here"
            ))
            .unwrap()
            .rule_index,
        2
    );
}

fn multi_rule_policy() -> EgressPolicy {
    EgressPolicy::parse_json(
        r#"{
            "rules": [
                {
                    "host": "api.example.com",
                    "ports": [443],
                    "methods": ["GET"],
                    "path_prefixes": ["/v1/models"]
                },
                {
                    "host": "api.example.com",
                    "ports": [443, 8080],
                    "methods": ["POST"],
                    "path_prefixes": ["/v1/chat/", "/health"]
                },
                {
                    "host": "open.example.com",
                    "ports": [80],
                    "path_prefixes": ["/"]
                }
            ]
        }"#,
    )
    .unwrap()
}

#[test]
fn evaluate_denies_with_most_specific_reason_and_blocks_traversal() {
    let policy = multi_rule_policy();
    assert_eq!(
        policy.evaluate(&req("evil.example.com", 443, HttpMethod::Get, "/")),
        Err(EgressDenyReason::HostNotAllowed)
    );
    assert_eq!(
        policy.evaluate(&req("api.example.com", 8443, HttpMethod::Get, "/v1/models")),
        Err(EgressDenyReason::PortNotAllowed)
    );
    assert_eq!(
        policy.evaluate(&req("api.example.com", 0, HttpMethod::Get, "/v1/models")),
        Err(EgressDenyReason::PortNotAllowed)
    );
    assert_eq!(
        policy.evaluate(&req(
            "api.example.com",
            443,
            HttpMethod::Delete,
            "/v1/models"
        )),
        Err(EgressDenyReason::MethodNotAllowed)
    );
    assert_eq!(
        policy.evaluate(&req("api.example.com", 443, HttpMethod::Get, "/v1/secrets")),
        Err(EgressDenyReason::PathNotAllowed)
    );

    for bad_path in [
        "no-leading-slash",
        "/v1/models/../admin",
        "/v1/models/%2e%2e/admin",
        "/v1/models#frag",
        "/v1/models\\admin",
        "/v1/models\r\n",
    ] {
        assert_eq!(
            policy.evaluate(&req("api.example.com", 443, HttpMethod::Get, bad_path)),
            Err(EgressDenyReason::PathNotAllowed),
            "must refuse path {bad_path:?}"
        );
    }

    // Rule with `path_prefixes: None` allows any validated path.
    let open_paths = EgressPolicy::parse_json(r#"{"rules":[{"host":"any.example.com"}]}"#).unwrap();
    assert_eq!(
        open_paths
            .evaluate(&req("any.example.com", 443, HttpMethod::Get, "/any/path"))
            .unwrap()
            .rule_index,
        0
    );
    // `parse_json` propagates validation errors.
    assert!(matches!(
        EgressPolicy::parse_json(r#"{"rules":[{"host":"BAD.HOST"}]}"#),
        Err(EgressPolicyError::NonCanonicalHost)
    ));

    let empty = EgressPolicy { rules: vec![] };
    assert!(empty.validate().is_ok());
    assert_eq!(
        empty.evaluate(&req("api.example.com", 443, HttpMethod::Get, "/")),
        Err(EgressDenyReason::HostNotAllowed)
    );
}

#[test]
fn sanitize_decision_host_bounds_length_and_replaces_non_printable_bytes() {
    assert_eq!(sanitize_decision_host("api.example.com"), "api.example.com");
    assert_eq!(
        sanitize_decision_host("bad host\r\n\x00\x7f!~"),
        "bad?host????!~"
    );
    let long = "a".repeat(MAX_HOST_LEN + 50);
    assert_eq!(sanitize_decision_host(&long).len(), MAX_HOST_LEN);
}

#[test]
fn decision_serde_roundtrips_http_statuses_and_error_display_texts_are_pinned() {
    let allowed = EgressDecision::Allowed {
        target: EgressTarget::sanitized("api.example.com", 443),
        method: HttpMethod::Post,
        status: 200,
    };
    let denied_with_target = EgressDecision::Denied {
        target: Some(EgressTarget::sanitized("169.254.169.254", 80)),
        reason: EgressDenyReason::BlockedIpLiteral,
    };
    let denied_without_target = EgressDecision::Denied {
        target: None,
        reason: EgressDenyReason::MalformedRequest,
    };
    let after_egress = EgressDecision::UpstreamFailedAfterEgress {
        target: EgressTarget::sanitized("api.example.com", 443),
        method: HttpMethod::Get,
        reason: EgressDenyReason::UpstreamProtocolError,
    };
    for decision in [
        &allowed,
        &denied_with_target,
        &denied_without_target,
        &after_egress,
    ] {
        let json = serde_json::to_string(decision).unwrap();
        assert_eq!(
            &serde_json::from_str::<EgressDecision>(&json).unwrap(),
            decision
        );
    }
    let no_target_json = serde_json::to_string(&denied_without_target).unwrap();
    assert!(!no_target_json.contains("target"), "{no_target_json}");

    assert_eq!(
        EgressDenyReason::MalformedRequest.http_status(),
        "400 Bad Request"
    );
    assert_eq!(
        EgressDenyReason::HeadersTooLarge.http_status(),
        "431 Request Header Fields Too Large"
    );
    assert_eq!(
        EgressDenyReason::BodyTooLarge.http_status(),
        "413 Payload Too Large"
    );
    assert_eq!(
        EgressDenyReason::MethodNotAllowed.http_status(),
        "405 Method Not Allowed"
    );
    for forbidden in [
        EgressDenyReason::InvalidHost,
        EgressDenyReason::BlockedIpLiteral,
        EgressDenyReason::HostNotAllowed,
        EgressDenyReason::PortNotAllowed,
        EgressDenyReason::PathNotAllowed,
        EgressDenyReason::RawCredentialRejected,
        EgressDenyReason::InvalidPlaceholder,
        EgressDenyReason::UnexpectedPlaceholder,
        EgressDenyReason::CleartextCredentialRefused,
        EgressDenyReason::BlockedResolvedIp,
    ] {
        assert_eq!(forbidden.http_status(), "403 Forbidden");
    }
    for bad_gateway in [
        EgressDenyReason::DnsResolutionFailed,
        EgressDenyReason::UpstreamConnectFailed,
        EgressDenyReason::UpstreamTlsFailed,
        EgressDenyReason::UpstreamProtocolError,
        EgressDenyReason::ResponseTooLarge,
    ] {
        assert_eq!(bad_gateway.http_status(), "502 Bad Gateway");
    }
    assert_eq!(
        EgressDenyReason::ConcurrencyLimitReached.http_status(),
        "503 Service Unavailable"
    );

    assert_eq!(
        EgressPolicyError::WildcardNotAllowed.to_string(),
        "egress rule host must not contain wildcards"
    );
    assert_eq!(
        EgressPolicyError::DuplicatePort { port: 80 }.to_string(),
        "egress rule contains duplicate port 80"
    );
}

#[test]
fn ip_classifiers_share_private_local_ranges_and_block_translation_and_reserved_ranges() {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    let is_private = |ip: IpAddr| match ip {
        IpAddr::V4(v4) => is_private_or_local_ipv4_octets(v4.octets()),
        IpAddr::V6(v6) => is_private_or_local_ipv6_segments(v6.segments()),
    };
    let is_blocked = |ip: IpAddr| match ip {
        IpAddr::V4(v4) => is_blocked_egress_ipv4_octets(v4.octets()),
        IpAddr::V6(v6) => is_blocked_egress_ipv6_segments(v6.segments()),
    };

    for private in [
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6("fc00::1".parse().unwrap()),
        IpAddr::V6("fe80::1".parse().unwrap()),
        IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
        IpAddr::V6("::ffff:100.64.0.1".parse().unwrap()),
    ] {
        assert!(is_private(private), "private {private}");
        assert!(is_blocked(private), "blocked {private}");
    }

    for extra_blocked in [
        IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)),
        IpAddr::V4(Ipv4Addr::new(0, 1, 2, 3)),
        IpAddr::V4(Ipv4Addr::new(255, 255, 255, 255)),
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 88, 99, 0)),
        IpAddr::V4(Ipv4Addr::new(192, 88, 99, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 88, 99, 255)),
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1)),
        IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(198, 19, 255, 254)),
        IpAddr::V4(Ipv4Addr::new(240, 0, 0, 1)),
        IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        IpAddr::V6("ff02::1".parse().unwrap()),
        IpAddr::V6("2001:db8::1".parse().unwrap()),
        IpAddr::V6("3fff::1".parse().unwrap()),
        IpAddr::V6("3fff:0fff:ffff:ffff:ffff:ffff:ffff:ffff".parse().unwrap()),
        IpAddr::V6("2001:2::1".parse().unwrap()),
        IpAddr::V6("2001:2:0:ffff::1".parse().unwrap()),
        IpAddr::V6("100::1".parse().unwrap()),
        IpAddr::V6("100::ffff:ffff:ffff:ffff".parse().unwrap()),
        IpAddr::V6("fec0::1".parse().unwrap()),
        IpAddr::V6("64:ff9b::127.0.0.1".parse().unwrap()),
        IpAddr::V6("64:ff9b::169.254.169.254".parse().unwrap()),
        IpAddr::V6("64:ff9b::8.8.8.8".parse().unwrap()),
        IpAddr::V6("64:ff9b:1::1".parse().unwrap()),
        IpAddr::V6("64:ff9b:1:ffff::127.0.0.1".parse().unwrap()),
        IpAddr::V6("2001::1".parse().unwrap()),
        IpAddr::V6("2001:0:4136:e378:8000:63bf:3fff:fdd2".parse().unwrap()),
        IpAddr::V6("2002:7f00:0001::1".parse().unwrap()),
        IpAddr::V6("2002:0808:0808::1".parse().unwrap()),
        IpAddr::V6("::127.0.0.1".parse().unwrap()),
        IpAddr::V6("::169.254.169.254".parse().unwrap()),
        IpAddr::V6("::8.8.8.8".parse().unwrap()),
        IpAddr::V6("::ffff:0.0.0.0".parse().unwrap()),
        IpAddr::V6("::ffff:192.88.99.1".parse().unwrap()),
    ] {
        assert!(!is_private(extra_blocked), "not private {extra_blocked}");
        assert!(is_blocked(extra_blocked), "must block {extra_blocked}");
    }

    for public in [
        IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
        IpAddr::V4(Ipv4Addr::new(100, 63, 255, 254)),
        IpAddr::V4(Ipv4Addr::new(100, 128, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(169, 253, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 15, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 32, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 0, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 1, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 88, 98, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 88, 100, 1)),
        IpAddr::V4(Ipv4Addr::new(198, 20, 0, 1)),
        IpAddr::V6("2606:2800:220:1:248:1893:25c8:1946".parse().unwrap()),
        IpAddr::V6("2001:4860:4860::8888".parse().unwrap()),
        IpAddr::V6("2001:1::1".parse().unwrap()),
        IpAddr::V6("3ffe:ffff:ffff:ffff:ffff:ffff:ffff:ffff".parse().unwrap()),
        IpAddr::V6("3fff:1000::1".parse().unwrap()),
        IpAddr::V6("2001:2:1::1".parse().unwrap()),
        IpAddr::V6("100:0:0:1::1".parse().unwrap()),
        IpAddr::V6("64:ff9b:2::1".parse().unwrap()),
        IpAddr::V6("::ffff:93.184.216.34".parse().unwrap()),
    ] {
        assert!(!is_private(public), "public {public}");
        assert!(!is_blocked(public), "must allow {public}");
    }
}

#[test]
fn reserved_proxy_env_names_are_rejected() {
    for reserved in [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "NO_PROXY",
        "no_proxy",
        "EGRESS_PROXY_SOCKET",
    ] {
        let json = format!(
            r#"{{"rules":[{{"host":"api.example.test","credential":{{"header_name":"Authorization","scheme":"Bearer","secret_name":"{reserved}"}}}}]}}"#
        );
        let err = EgressPolicy::parse_json(&json).unwrap_err();
        assert!(
            matches!(err, EgressPolicyError::ReservedSecretName),
            "expected ReservedSecretName for {reserved}, got {err:?}"
        );
        assert_eq!(
            err.to_string(),
            "credential secret_name must not collide with reserved proxy environment variables"
        );
    }
}

#[test]
fn boundary_host_length_hex_prefix_and_query_characters_are_enforced() {
    // Bare "0x"/"0X" or non-hex "0xzz" are not numeric IPv4 spellings.
    for non_numeric in ["0x", "0X", "0xzz", "0x.example"] {
        assert!(
            !is_numeric_ipv4_spelling(non_numeric),
            "must not classify {non_numeric:?} as numeric IPv4"
        );
    }

    // Exact MAX_HOST_LEN (253) hostname is accepted by evaluate.
    let max_host = format!(
        "{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(61)
    );
    assert_eq!(max_host.len(), MAX_HOST_LEN);
    let max_policy =
        EgressPolicy::parse_json(&format!(r#"{{"rules":[{{"host":"{max_host}"}}]}}"#)).unwrap();
    assert_eq!(
        max_policy
            .evaluate(&req(&max_host, 443, HttpMethod::Get, "/ok"))
            .unwrap()
            .normalized_host,
        max_host
    );

    // Control chars, '#', and '\' in the query string alone must still be denied.
    let policy = multi_rule_policy();
    for bad_query in [
        "/v1/models?q=a\x01b",
        "/v1/models?q=a#frag",
        "/v1/models?q=a\\b",
    ] {
        assert_eq!(
            policy.evaluate(&req("api.example.com", 443, HttpMethod::Get, bad_query)),
            Err(EgressDenyReason::PathNotAllowed),
            "must refuse query {bad_query:?}"
        );
    }
}

fn parse_test_rule(body: &str) -> EgressRule {
    EgressPolicy::parse_json(&format!(r#"{{"rules":[{body}]}}"#))
        .unwrap()
        .rules
        .pop()
        .unwrap()
}

#[test]
fn shadowed_credential_by_covers_single_rule_selectors() {
    let cred_a = r#""credential":{"header_name":"X-Key","scheme":"Bearer","secret_name":"KEY_A"}"#;
    let cred_a_lower =
        r#""credential":{"header_name":"x-key","scheme":"Bearer","secret_name":"KEY_A"}"#;
    let cred_b = r#""credential":{"header_name":"X-Key","scheme":"Bearer","secret_name":"KEY_B"}"#;
    let cred_other_hdr =
        r#""credential":{"header_name":"X-Alt","scheme":"Bearer","secret_name":"KEY_A"}"#;
    let cred_no_scheme = r#""credential":{"header_name":"X-Key","secret_name":"KEY_A"}"#;

    let bare = parse_test_rule(r#"{"host":"api.example.com","ports":[443]}"#);
    assert_eq!(
        bare.shadowed_credential_by(std::slice::from_ref(&bare)),
        None
    );

    let broad = parse_test_rule(r#"{"host":"api.example.com","ports":[443,8443]}"#);
    let all_methods = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443,8443],"methods":["GET","HEAD","POST","PUT","PATCH","DELETE","OPTIONS"],"path_prefixes":["/","/v1"],{cred_a}}}"#
    ));
    let post_v1 = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],"methods":["POST"],"path_prefixes":["/v1"],{cred_a}}}"#
    ));
    let post_v1_redundant = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],"methods":["POST"],"path_prefixes":["/v1","/v1/chat","/v1/"],{cred_b}}}"#
    ));
    let post_v1_slash = parse_test_rule(
        r#"{"host":"api.example.com","ports":[443],"methods":["POST"],"path_prefixes":["/v1/"]}"#,
    );
    let post_v1_chat = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],"methods":["POST"],"path_prefixes":["/v1/chat"],{cred_a}}}"#
    ));
    let post_v10 = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],"methods":["POST"],"path_prefixes":["/v10"],{cred_a}}}"#
    ));
    let get_v1 = parse_test_rule(
        r#"{"host":"api.example.com","ports":[443],"methods":["GET"],"path_prefixes":["/v1"]}"#,
    );
    let other_host = parse_test_rule(r#"{"host":"other.example.com","ports":[443,8443]}"#);
    assert_eq!(
        all_methods.shadowed_credential_by(std::slice::from_ref(&broad)),
        Some(0)
    );
    assert_eq!(
        post_v1.shadowed_credential_by(std::slice::from_ref(&broad)),
        Some(0)
    );
    assert_eq!(
        post_v1_redundant.shadowed_credential_by(std::slice::from_ref(&post_v1)),
        Some(0)
    );
    assert_eq!(
        post_v1_chat.shadowed_credential_by(std::slice::from_ref(&post_v1_slash)),
        Some(0)
    );
    assert_eq!(
        all_methods.shadowed_credential_by(std::slice::from_ref(&other_host)),
        None
    );
    assert_eq!(
        post_v1.shadowed_credential_by(std::slice::from_ref(&get_v1)),
        None
    );
    assert_eq!(
        post_v1.shadowed_credential_by(std::slice::from_ref(&post_v1_slash)),
        None
    );
    assert_eq!(
        post_v10.shadowed_credential_by(std::slice::from_ref(&post_v1)),
        None
    );

    let same_case = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],"methods":["POST"],"path_prefixes":["/v1"],{cred_a_lower}}}"#
    ));
    let diff_hdr = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],"methods":["POST"],"path_prefixes":["/v1"],{cred_other_hdr}}}"#
    ));
    let diff_scheme = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],"methods":["POST"],"path_prefixes":["/v1"],{cred_no_scheme}}}"#
    ));
    assert_eq!(
        same_case.shadowed_credential_by(std::slice::from_ref(&post_v1)),
        None
    );
    assert_eq!(
        diff_hdr.shadowed_credential_by(std::slice::from_ref(&post_v1)),
        Some(0)
    );
    assert_eq!(
        diff_scheme.shadowed_credential_by(std::slice::from_ref(&post_v1)),
        Some(0)
    );
}

#[test]
fn shadowed_credential_by_covers_multi_rule_unions() {
    let cred_a = r#""credential":{"header_name":"X-Key","scheme":"Bearer","secret_name":"KEY_A"}"#;
    let cred_a_lower =
        r#""credential":{"header_name":"x-key","scheme":"Bearer","secret_name":"KEY_A"}"#;

    let port_443 = parse_test_rule(r#"{"host":"api.example.com","ports":[443]}"#);
    let port_8443 = parse_test_rule(r#"{"host":"api.example.com","ports":[8443]}"#);
    let both_ports_cred = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443,8443],{cred_a}}}"#
    ));
    assert_eq!(
        both_ports_cred.shadowed_credential_by(&[port_443.clone(), port_8443.clone()]),
        Some(0)
    );
    assert_eq!(
        both_ports_cred.shadowed_credential_by(&[port_8443.clone(), port_443.clone()]),
        Some(0)
    );
    assert_eq!(
        both_ports_cred.shadowed_credential_by(std::slice::from_ref(&port_443)),
        None
    );

    let port_443_cred = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],{cred_a_lower}}}"#
    ));
    let port_8443_cred = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[8443],{cred_a}}}"#
    ));
    assert_eq!(
        both_ports_cred.shadowed_credential_by(&[port_443_cred.clone(), port_8443]),
        Some(1)
    );
    assert_eq!(
        both_ports_cred.shadowed_credential_by(&[port_443_cred, port_8443_cred]),
        None
    );

    let m_first = parse_test_rule(
        r#"{"host":"api.example.com","ports":[443],"methods":["GET","HEAD","POST","PUT"]}"#,
    );
    let m_rest = parse_test_rule(
        r#"{"host":"api.example.com","ports":[443],"methods":["PATCH","DELETE","OPTIONS"]}"#,
    );
    let all_m_443 = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],{cred_a}}}"#
    ));
    assert_eq!(
        all_m_443.shadowed_credential_by(&[m_first, m_rest]),
        Some(0)
    );

    let p_v1 =
        parse_test_rule(r#"{"host":"api.example.com","ports":[443],"path_prefixes":["/v1"]}"#);
    let p_v2 =
        parse_test_rule(r#"{"host":"api.example.com","ports":[443],"path_prefixes":["/v2"]}"#);
    let p_both = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],"path_prefixes":["/v1/a","/v2/b"],{cred_a}}}"#
    ));
    let p_extra = parse_test_rule(&format!(
        r#"{{"host":"api.example.com","ports":[443],"path_prefixes":["/v1/a","/v3"],{cred_a}}}"#
    ));
    assert_eq!(
        p_both.shadowed_credential_by(&[p_v1.clone(), p_v2.clone()]),
        Some(0)
    );
    assert_eq!(p_extra.shadowed_credential_by(&[p_v1, p_v2]), None);
}
