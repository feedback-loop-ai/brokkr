//! Pure validation and matching helpers for egress allowlist rules and inbound
//! HTTP requests (proposed decision 0146).

use super::ip::is_numeric_ipv4_spelling;
use super::{CredentialBinding, EgressDenyReason, EgressPolicyError, EgressRule};

/// Maximum DNS hostname length per RFC 1035.
pub(crate) const MAX_HOST_LEN: usize = 253;
/// Maximum single DNS label length per RFC 1035.
const MAX_LABEL_LEN: usize = 63;
/// Maximum HTTP credential header name length.
const MAX_HEADER_NAME_LEN: usize = 128;
/// Maximum HTTP credential scheme length.
const MAX_SCHEME_LEN: usize = 64;
/// Minimum opaque placeholder token length.
pub(crate) const MIN_PLACEHOLDER_LEN: usize = 8;
/// Maximum opaque placeholder token length.
pub(crate) const MAX_PLACEHOLDER_LEN: usize = 256;

/// Framing, routing, and hop-by-hop headers that a credential binding may
/// never target, including the proxy-managed Expect header.
const FORBIDDEN_CREDENTIAL_HEADERS: [&str; 13] = [
    "accept-encoding",
    "connection",
    "content-length",
    "expect",
    "host",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// Validate a single [`EgressRule`] against every structural invariant.
pub(crate) fn validate_rule(rule: &EgressRule) -> Result<(), EgressPolicyError> {
    validate_rule_host(&rule.host)?;
    validate_ports(&rule.ports)?;
    if let Some(methods) = &rule.methods {
        if methods.is_empty() {
            return Err(EgressPolicyError::EmptyMethods);
        }
    }
    if let Some(prefixes) = &rule.path_prefixes {
        validate_path_prefixes(prefixes)?;
    }
    if let Some(credential) = &rule.credential {
        validate_credential(credential)?;
    }
    Ok(())
}

/// Validate a policy rule's canonical lowercase ASCII hostname.
///
/// Refuses empty/overlong hosts, uppercase ASCII, wildcards, IPv4/IPv6
/// literals, non-canonical `inet_aton` numeric IPv4 spellings, trailing dots,
/// empty labels, control characters, whitespace, and malformed DNS labels.
pub(crate) fn validate_rule_host(host: &str) -> Result<(), EgressPolicyError> {
    if host.is_empty() || host.len() > MAX_HOST_LEN || !is_clean_ascii(host) {
        return Err(EgressPolicyError::InvalidHost);
    }
    if host.contains('*') {
        return Err(EgressPolicyError::WildcardNotAllowed);
    }
    if has_ip_delimiter(host) {
        return Err(EgressPolicyError::IpLiteralNotAllowed);
    }
    if host.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(EgressPolicyError::NonCanonicalHost);
    }
    if host.split('.').any(str::is_empty) {
        return Err(EgressPolicyError::InvalidHost);
    }
    if is_numeric_ipv4_spelling(host) {
        return Err(EgressPolicyError::IpLiteralNotAllowed);
    }
    if !host.split('.').all(is_valid_dns_label) {
        return Err(EgressPolicyError::InvalidHost);
    }
    Ok(())
}

/// Normalize and validate an inbound HTTP request host before rule matching.
///
/// Rejects IP literals, `inet_aton` numeric IPv4 spellings, trailing dots,
/// empty labels, wildcards, control characters, whitespace, and invalid DNS
/// labels. Valid ASCII hostnames are lowercased for matching.
pub(super) fn normalize_request_host(raw: &str) -> Result<String, EgressDenyReason> {
    if raw.is_empty() || raw.len() > MAX_HOST_LEN || !is_clean_ascii(raw) {
        return Err(EgressDenyReason::InvalidHost);
    }
    if has_ip_delimiter(raw) {
        return Err(EgressDenyReason::BlockedIpLiteral);
    }
    if raw.split('.').any(str::is_empty) {
        return Err(EgressDenyReason::InvalidHost);
    }
    if is_numeric_ipv4_spelling(raw) {
        return Err(EgressDenyReason::BlockedIpLiteral);
    }
    let lower = raw.to_ascii_lowercase();
    if !lower.split('.').all(is_valid_dns_label) {
        return Err(EgressDenyReason::InvalidHost);
    }
    Ok(lower)
}

/// Validate an inbound HTTP request path (with optional `?query`) and return
/// the query-stripped path slice for prefix matching.
pub(super) fn validate_request_path(raw: &str) -> Result<&str, EgressDenyReason> {
    if !is_clean_ascii(raw) || raw.contains('#') || raw.contains('\\') {
        return Err(EgressDenyReason::PathNotAllowed);
    }
    let path_only = raw.split_once('?').map_or(raw, |(p, _)| p);
    if !is_safe_path(path_only) {
        return Err(EgressDenyReason::PathNotAllowed);
    }
    Ok(path_only)
}

/// Whether a validated query-stripped `path` matches a validated `prefix`
/// on a clean segment boundary.
pub(crate) fn path_matches_prefix(path: &str, prefix: &str) -> bool {
    if prefix == "/" {
        return true;
    }
    if prefix.ends_with('/') {
        return path.starts_with(prefix);
    }
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Sanitize an untrusted host string for secret-free, bounded decision logs.
pub(super) fn sanitize_decision_host(raw: &str) -> String {
    raw.bytes()
        .take(MAX_HOST_LEN)
        .map(|b| {
            if (0x21..=0x7e).contains(&b) {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

fn validate_ports(ports: &[u16]) -> Result<(), EgressPolicyError> {
    if ports.is_empty() {
        return Err(EgressPolicyError::EmptyPorts);
    }
    let mut seen = std::collections::BTreeSet::new();
    for &port in ports {
        if port == 0 {
            return Err(EgressPolicyError::ZeroPort);
        }
        if !seen.insert(port) {
            return Err(EgressPolicyError::DuplicatePort { port });
        }
    }
    Ok(())
}

fn validate_path_prefixes(prefixes: &[String]) -> Result<(), EgressPolicyError> {
    if prefixes.is_empty() {
        return Err(EgressPolicyError::EmptyPathPrefixes);
    }
    let mut seen = std::collections::BTreeSet::new();
    for prefix in prefixes {
        if !is_clean_ascii(prefix)
            || prefix.contains('?')
            || prefix.contains('#')
            || prefix.contains('\\')
            || !is_safe_path(prefix)
        {
            return Err(EgressPolicyError::InvalidPathPrefix);
        }
        if !seen.insert(prefix.as_str()) {
            return Err(EgressPolicyError::DuplicatePathPrefix);
        }
    }
    Ok(())
}

/// Measured harness credential and configuration variable names a clean spawn
/// must never accept from a seat declaration: each would displace the
/// harness's linked login or provider configuration (decision 0012 layer 3;
/// decision 0071 ruling 5). Muse Code 1.4.28 measured `META_API_KEY` (which
/// wins over the linked login), `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and
/// `OTEL_EXPORTER_OTLP_ENDPOINT`; Grok Build 1.0.106 measured `XAI_API_KEY`;
/// Mistral Vibe 3.2.7 measured `MISTRAL_API_KEY` beside its staged OIDC tokens.
const DISPLACING_CONFIG_NAMES: [&str; 6] = [
    "META_API_KEY",
    "XAI_API_KEY",
    "MISTRAL_API_KEY",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "OTEL_EXPORTER_OTLP_ENDPOINT",
];

/// Measured provider credential prefixes with the same force: Muse Code
/// 1.4.28's record names `ANTHROPIC_*`, `OPENAI_*` and `OPENROUTER_*` keys and
/// base URLs.
const DISPLACING_CONFIG_PREFIXES: [&str; 3] = ["ANTHROPIC_", "OPENAI_", "OPENROUTER_"];

/// Whether declaring `name` would displace a harness credential or
/// configuration variable measured in its record.
pub fn displaces_harness_config(name: &str) -> bool {
    DISPLACING_CONFIG_NAMES.contains(&name)
        || DISPLACING_CONFIG_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

// Additional to the store's denylist, enforced at proxy startup and mount.
const RESERVED_PROXY_ENV_NAMES: &[&str] = &[
    super::PI_AGENT_DIR_ENV,
    "HOME",
    "TMPDIR",
    "TEMP",
    "TMP",
    "USER",
    "LOGNAME",
    "SHELL",
    "PWD",
    "LANG",
    "CI",
    "DISABLE_AUTOUPDATER",
    "DISABLE_TELEMETRY",
    "PYTEST_XDIST_AUTO_NUM_WORKERS",
    "ALL_PROXY",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "EGRESS_PROXY_SOCKET",
    "NODE_PATH",
    "VOLTA_HOME",
    "NODE_EXTRA_CA_CERTS",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "PERL5OPT",
    "PERL5LIB",
    "RUBYOPT",
    "RUBYLIB",
];

fn validate_credential(credential: &CredentialBinding) -> Result<(), EgressPolicyError> {
    validate_header_name(&credential.header_name)?;
    if let Some(scheme) = &credential.scheme {
        validate_scheme(scheme)?;
    }
    if is_reserved_proxy_env_name(&credential.secret_name) {
        return Err(EgressPolicyError::ReservedSecretName);
    }
    if !is_valid_secret_name(&credential.secret_name) {
        return Err(EgressPolicyError::InvalidSecretName);
    }
    if let Some(token) = &credential.placeholder_token {
        validate_placeholder_token(token)?;
    }
    Ok(())
}

fn is_reserved_proxy_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    RESERVED_PROXY_ENV_NAMES.contains(&upper.as_str())
        || displaces_harness_config(&upper)
        || super::HARNESS_HOME_ENV_NAMES.contains(&upper.as_str())
        || [
            "GIT_",
            "XDG_",
            "RUST",
            "CARGO_",
            "FORGE_",
            "LC_",
            "NPM_CONFIG_",
            "VIBE_",
            "MUSE_",
            "TBH_",
            "GROK_",
            "OPENCODE_",
            "DSH_",
            "CLAUDE_",
            "CODEX_",
            "AGY_",
            "QODER_",
            "GEMINI_",
        ]
        .iter()
        .any(|prefix| upper.starts_with(prefix))
}

fn validate_header_name(name: &str) -> Result<(), EgressPolicyError> {
    if name.len() > MAX_HEADER_NAME_LEN || !is_http_token(name) {
        return Err(EgressPolicyError::InvalidHeaderName);
    }
    let lower = name.to_ascii_lowercase();
    if FORBIDDEN_CREDENTIAL_HEADERS.contains(&lower.as_str()) {
        return Err(EgressPolicyError::ForbiddenHeaderName);
    }
    Ok(())
}

fn validate_scheme(scheme: &str) -> Result<(), EgressPolicyError> {
    if scheme.len() > MAX_SCHEME_LEN || !is_http_token(scheme) {
        return Err(EgressPolicyError::InvalidCredentialScheme);
    }
    Ok(())
}

fn validate_placeholder_token(token: &str) -> Result<(), EgressPolicyError> {
    let valid_len = (MIN_PLACEHOLDER_LEN..=MAX_PLACEHOLDER_LEN).contains(&token.len());
    let printable = token.bytes().all(|b| (0x21..=0x7e).contains(&b));
    if !valid_len || !printable {
        return Err(EgressPolicyError::InvalidPlaceholderToken);
    }
    Ok(())
}

fn is_clean_ascii(text: &str) -> bool {
    text.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

fn has_ip_delimiter(host: &str) -> bool {
    host.bytes().any(|b| matches!(b, b':' | b'[' | b']' | b'%'))
}

// Callers reject empty dot-separated labels first (pinned by
// `rule_host_and_request_host_refuse_empty_and_trailing_dot_labels`), so
// `label` is non-empty here.
fn is_valid_dns_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    let len_ok = bytes.len() <= MAX_LABEL_LEN;
    let first = bytes[0];
    let last = bytes[bytes.len() - 1];
    let ends_ok = is_lower_alnum(first) && is_lower_alnum(last);
    let all_ok = bytes.iter().all(|&b| is_lower_alnum(b) || b == b'-');
    len_ok && ends_ok && all_ok
}

fn is_lower_alnum(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit()
}

/// Check that a path starts with `/`, has no `.` or `..` traversal segments,
/// and carries no percent-encoded dot (`%2e`), slash (`%2f`), or backslash
/// (`%5c`).
fn is_safe_path(path: &str) -> bool {
    if !path.starts_with('/') {
        return false;
    }
    if path.split('/').any(|seg| seg == "." || seg == "..") {
        return false;
    }
    !contains_encoded_traversal(path)
}

fn contains_encoded_traversal(path: &str) -> bool {
    path.as_bytes().windows(3).any(|w| {
        w[0] == b'%'
            && matches!(
                &[w[1].to_ascii_lowercase(), w[2].to_ascii_lowercase()],
                b"2e" | b"2f" | b"5c"
            )
    })
}

/// The name grammar of a bound secret (decision 0012).
pub fn is_valid_secret_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_uppercase() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Whether a string is a nonempty HTTP token per RFC 9110 Section 5.6.2.
pub fn is_http_token(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(is_http_tchar)
}

/// RFC 9110 Section 5.6.2 HTTP token character (`tchar`).
fn is_http_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}
