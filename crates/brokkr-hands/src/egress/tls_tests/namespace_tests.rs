use super::*;
use crate::hands_data::egress::{EgressCounts, EgressMatch, EgressRecord};

const POLICY: &str = r#"{"rules":[{
    "host":"api.example.test", "methods":["POST"], "path_prefixes":["/v1", "/v1/chat"],
    "credential":{"header_name":"Authorization", "scheme":"Bearer", "secret_name":"OPENAI_API_KEY"}
}]}"#;

#[cfg(target_os = "linux")]
const REQUESTS: &str = r#"
python3 - <<'PYTEST'
import os
import socket
import sys

print(os.environ["OPENAI_API_KEY"])
print(open("/proc/self/environ", "rb").read().hex())
print(open("/proc/self/cmdline", "rb").read().hex())
for host in ["api.example.test", "unlisted.example.test", "10.0.0.1", "169.254.169.254"]:
    with socket.socket(socket.AF_UNIX) as s:
        s.connect(os.environ["EGRESS_PROXY_SOCKET"])
        request = (
            f"POST /v1/chat/completions HTTP/1.1\r\nHost: {host}:443\r\n"
            f"Authorization: Bearer {os.environ['OPENAI_API_KEY']}\r\n"
            "Content-Length: 4\r\n\r\nping"
        )
        s.sendall(request.encode())
        print(s.makefile("rb").read().decode())
PYTEST
"#;

fn spec() -> HandsSpec {
    HandsSpec {
        egress: Some(EgressPolicy::parse_json(POLICY).unwrap()),
        ..HandsSpec::default()
    }
}

#[cfg(target_os = "linux")]
fn enter_test_namespace(bwrap: &std::path::Path) {
    use crate::hands::{git_facts, run_boxed_in, seal};
    let root = tempfile::tempdir().unwrap();
    let [work, artifacts, session, home] =
        ["work", "artifacts", "session", "home"].map(|name| root.path().join(name));
    for path in [&work, &artifacts, &session, &home] {
        fs::create_dir(path).unwrap();
    }
    let spec = spec();
    let reach = seal(&spec, &home, &work, &git_facts(&work), None);
    let command = ["/bin/bash".into(), "-c".into(), REQUESTS.into()];
    assert_eq!(
        run_boxed_in(
            bwrap,
            &spec,
            &work,
            &artifacts,
            &reach,
            &session,
            &[],
            None,
            &command
        )
        .unwrap(),
        0
    );
}

#[cfg(target_os = "linux")]
fn test_bwrap() -> Option<PathBuf> {
    let bwrap = crate::hands::require_bwrap().ok()?;
    std::process::Command::new(&bwrap)
        .args(["--unshare-net", "--ro-bind", "/", "/", "--", "/bin/true"])
        .output()
        .ok()?
        .status
        .success()
        .then_some(bwrap)
}

fn send_via_unix(proxy: &EgressProxy, host: &str, placeholder: &str) -> String {
    let ProxyEndpoint::UnixSocket(path) = proxy.endpoint() else {
        panic!("Unix proxy expected")
    };
    let mut stream = UnixStream::connect(path).unwrap();
    write!(stream, "POST /v1/chat/completions HTTP/1.1\r\nHost: {host}:443\r\nAuthorization: Bearer {placeholder}\r\nContent-Length: 4\r\n\r\nping").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

#[cfg(target_os = "linux")]
const CHILD: &str = "TEST_EGRESS_NAMESPACE";

#[cfg(target_os = "linux")]
fn namespace_transcript(bwrap: PathBuf, config: &SeatEgressConfig, spec: &HandsSpec) -> String {
    let (key, value) = config.namespace_handoff(spec).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "unix_namespace_proxy_authenticates_tls_and_records_redacted_decisions",
            "--nocapture",
        ])
        .env(CHILD, bwrap)
        .env(key, value)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn unix_namespace_proxy_authenticates_tls_and_records_redacted_decisions() {
    #[cfg(target_os = "linux")]
    if let Some(bwrap) = std::env::var_os(CHILD) {
        return enter_test_namespace(std::path::Path::new(&bwrap));
    }
    let spec = spec();
    let upstream = MockTlsUpstream::start(
        API_CERT_DER,
        API_KEY_DER,
        b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\ntls-ok",
    );
    let proxy = EgressProxy::start_for_test_tls(
        spec.egress.clone().unwrap(),
        vec![bound_for_test("OPENAI_API_KEY", REAL_SECRET.as_bytes())],
        ProxyListen::Unix,
        ProxyConfig {
            max_decision_records: 3,
            ..ProxyConfig::default()
        },
        routes_to("api.example.test", 443, upstream.addr),
        test_tls_client_config(&[TEST_CA_CERT_DER]),
    )
    .unwrap();
    let config = proxy.seat_config();
    let placeholder = config.placeholder_for("OPENAI_API_KEY").unwrap();
    #[cfg(not(target_os = "linux"))]
    let transcript = None;
    #[cfg(target_os = "linux")]
    let transcript = test_bwrap().map(|bwrap| namespace_transcript(bwrap, &config, &spec));
    let transcript = transcript.unwrap_or_else(|| {
        crate::hands::skip_boundary_proof(
            crate::hands::boundary_evidence_required(),
            "bubblewrap could not open the egress test namespace",
        );
        [
            "api.example.test",
            "unlisted.example.test",
            "10.0.0.1",
            "169.254.169.254",
        ]
        .map(|host| send_via_unix(&proxy, host, placeholder))
        .join("\n")
    });
    let encoded = REAL_SECRET
        .bytes()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert!(transcript.contains("tls-ok"), "{transcript}");
    assert_eq!(transcript.matches("403 Forbidden").count(), 3);
    assert!(!transcript.contains(REAL_SECRET) && !transcript.contains(&encoded));
    let (_, captured) = upstream.join();
    assert!(captured[0].contains(&format!("Authorization: Bearer {REAL_SECRET}")));
    let ProxyEndpoint::UnixSocket(path) = proxy.endpoint().clone() else {
        panic!("Unix proxy expected")
    };
    let evidence = proxy.shutdown_evidence();
    assert!(!path.exists());
    assert_eq!(
        evidence.decisions[0],
        EgressRecord {
            decision: EgressDecision::Allowed {
                target: EgressTarget {
                    host: "api.example.test".into(),
                    port: 443
                },
                method: HttpMethod::Post,
                status: 200
            },
            denied_method: None,
            matched: Some(EgressMatch {
                rule_index: 0,
                path_prefix: Some("/v1/chat".into())
            }),
        }
    );
    assert!(matches!(
        evidence.decisions[1].decision,
        EgressDecision::Denied {
            reason: EgressDenyReason::HostNotAllowed,
            ..
        }
    ));
    assert!(matches!(
        evidence.decisions[2].decision,
        EgressDecision::Denied {
            reason: EgressDenyReason::BlockedIpLiteral,
            ..
        }
    ));
    assert_eq!(
        evidence.dropped,
        EgressCounts {
            denied: 1,
            ..EgressCounts::default()
        }
    );
    assert!(!serde_json::to_string(&evidence)
        .unwrap()
        .contains(REAL_SECRET));
}
