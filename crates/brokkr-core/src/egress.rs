//! Typed host-side egress allowlist and credential-injection policy model
//! (proposed decision 0146, #1609 slice A).
//!
//! Pure, deterministic, closed schema (`deny_unknown_fields`) with canonical
//! digest support for opt-in manifest pinning. Non-adopting bundles omit
//! egress policy and remain byte-identical.

mod ip;
mod validate;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::canonical;

pub use self::ip::{
    is_blocked_egress_ipv4_octets, is_blocked_egress_ipv6_segments, is_numeric_ipv4_spelling,
    is_private_or_local_ipv4_octets, is_private_or_local_ipv6_segments,
};
pub use self::validate::{displaces_harness_config, is_http_token, is_valid_secret_name};

/// Bounded harness-home path environment variable names a container profile
/// may explicitly opt into forwarding. Values must resolve to clean absolute
/// paths without parent-directory traversal.
pub const HARNESS_HOME_ENV_NAMES: [&str; 5] = [
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "DSH_HOME",
    "QODER_HOME",
    "AGY_HOME",
];

/// Pi reads its operator credentials here. Reserve this name separately
/// because container profiles cannot opt into forwarding it.
pub const PI_AGENT_DIR_ENV: &str = "PI_CODING_AGENT_DIR";

/// The walk joins actual path components, so no disk file can supply the
/// leading `./`, even in a legacy bundle with a real `@egress` directory.
pub const MANIFEST_PREFIX: &str = "./@egress/";

/// A site's canonical policy digest in the existing manifest files map.
pub fn manifest_key(site: &str) -> String {
    format!("{MANIFEST_PREFIX}{site}")
}

/// Closed vocabulary of HTTP methods admissible by an egress allowlist rule
/// (decision 0071 rulings 2 and 3). `CONNECT` and `TRACE` are excluded so
/// opaque tunneling and reflection remain refused fail-closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
}

impl HttpMethod {
    /// Parse an exact uppercase HTTP method token.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "GET" => Some(Self::Get),
            "HEAD" => Some(Self::Head),
            "POST" => Some(Self::Post),
            "PUT" => Some(Self::Put),
            "PATCH" => Some(Self::Patch),
            "DELETE" => Some(Self::Delete),
            "OPTIONS" => Some(Self::Options),
            _ => None,
        }
    }

    /// Canonical uppercase wire spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Options => "OPTIONS",
        }
    }
}

/// Optional credential-injection binding on an [`EgressRule`].
///
/// The host-side proxy verifies that an inbound request carries the exact
/// per-run opaque placeholder token in `header_name` (prefixed by `scheme`
/// when set) before stripping it and injecting the real sealed secret named
/// by `secret_name`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialBinding {
    pub header_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    pub secret_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder_token: Option<String>,
}

/// One allowlist rule permitting egress to a pinned canonical hostname and
/// explicit port set, optionally narrowed by HTTP methods and path prefixes
/// and optionally bound to host-side credential injection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressRule {
    pub host: String,
    #[serde(default = "default_ports")]
    pub ports: Vec<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub methods: Option<BTreeSet<HttpMethod>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_prefixes: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<CredentialBinding>,
}

fn default_ports() -> Vec<u16> {
    vec![443]
}

/// Closed host-side egress allowlist policy.
///
/// An empty rule list is valid and fails closed (denies all egress).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressPolicy {
    pub rules: Vec<EgressRule>,
}

/// Inbound HTTP request coordinates evaluated against an [`EgressPolicy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EgressRequest<'a> {
    pub host: &'a str,
    pub port: u16,
    pub method: HttpMethod,
    pub path: &'a str,
}

/// Successful match of an inbound request against a rule in [`EgressPolicy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleMatch<'a> {
    pub rule_index: usize,
    pub rule: &'a EgressRule,
    pub normalized_host: String,
}

/// Closed refusal taxonomy emitted by [`EgressPolicy::evaluate`] and the
/// host-side egress proxy. Variants carry zero secret or placeholder bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EgressDenyReason {
    MalformedRequest,
    HeadersTooLarge,
    BodyTooLarge,
    ResponseTooLarge,
    InvalidHost,
    BlockedIpLiteral,
    HostNotAllowed,
    PortNotAllowed,
    MethodNotAllowed,
    PathNotAllowed,
    RawCredentialRejected,
    InvalidPlaceholder,
    UnexpectedPlaceholder,
    CleartextCredentialRefused,
    DnsResolutionFailed,
    BlockedResolvedIp,
    UpstreamConnectFailed,
    UpstreamTlsFailed,
    UpstreamProtocolError,
    ConcurrencyLimitReached,
}

impl EgressDenyReason {
    /// Canonical HTTP/1.1 status code and reason phrase for this refusal.
    pub fn http_status(self) -> &'static str {
        match self {
            Self::MalformedRequest => "400 Bad Request",
            Self::HeadersTooLarge => "431 Request Header Fields Too Large",
            Self::BodyTooLarge => "413 Payload Too Large",
            Self::MethodNotAllowed => "405 Method Not Allowed",
            Self::InvalidHost
            | Self::BlockedIpLiteral
            | Self::HostNotAllowed
            | Self::PortNotAllowed
            | Self::PathNotAllowed
            | Self::RawCredentialRejected
            | Self::InvalidPlaceholder
            | Self::UnexpectedPlaceholder
            | Self::CleartextCredentialRefused
            | Self::BlockedResolvedIp => "403 Forbidden",
            Self::DnsResolutionFailed
            | Self::UpstreamConnectFailed
            | Self::UpstreamTlsFailed
            | Self::UpstreamProtocolError
            | Self::ResponseTooLarge => "502 Bad Gateway",
            Self::ConcurrencyLimitReached => "503 Service Unavailable",
        }
    }
}

/// Sanitized destination host and non-zero port associated with an
/// [`EgressDecision`] when a target was parsed and safe to record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressTarget {
    pub host: String,
    pub port: u16,
}

impl EgressTarget {
    /// Construct a printable, bounded target from an untrusted host string
    /// and parsed port. Callers with bound secrets must check the result.
    pub fn sanitized(raw_host: &str, port: u16) -> Self {
        Self {
            host: validate::sanitize_decision_host(raw_host),
            port,
        }
    }
}

/// Bounded, secret-redacted decision record emitted by the host-side egress
/// proxy for journal evidence.
///
/// Pre-egress refusals emit [`Self::Denied`] (no request bytes left the host);
/// failures after request bytes began leaving the host emit
/// [`Self::UpstreamFailedAfterEgress`] so journals never conflate pre-egress
/// denials with post-egress transport or response failures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum EgressDecision {
    Allowed {
        target: EgressTarget,
        method: HttpMethod,
        status: u16,
    },
    Denied {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<EgressTarget>,
        reason: EgressDenyReason,
    },
    UpstreamFailedAfterEgress {
        target: EgressTarget,
        method: HttpMethod,
        reason: EgressDenyReason,
    },
}

/// Typed validation errors for [`EgressPolicy`] (decision 0071 ruling 8).
#[derive(Debug, Error)]
pub enum EgressPolicyError {
    #[error("invalid egress policy JSON: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("egress rule host must be a valid canonical lowercase ASCII DNS hostname")]
    InvalidHost,
    #[error("egress rule host must be lowercase ASCII")]
    NonCanonicalHost,
    #[error("egress rule host must not contain wildcards")]
    WildcardNotAllowed,
    #[error("egress rule host must not be an IP literal or numeric IPv4 spelling")]
    IpLiteralNotAllowed,
    #[error("egress rule ports must not be empty")]
    EmptyPorts,
    #[error("egress rule port must be non-zero")]
    ZeroPort,
    #[error("egress rule contains duplicate port {port}")]
    DuplicatePort { port: u16 },
    #[error("egress rule methods must not be empty when specified")]
    EmptyMethods,
    #[error("egress rule path_prefixes must not be empty when specified")]
    EmptyPathPrefixes,
    #[error("egress rule path prefix must start with '/' and contain no traversal or control characters")]
    InvalidPathPrefix,
    #[error("egress rule contains duplicate path prefix")]
    DuplicatePathPrefix,
    #[error("credential header_name must be a valid non-empty HTTP header token")]
    InvalidHeaderName,
    #[error("credential header_name must not target a framing, routing, or hop-by-hop header")]
    ForbiddenHeaderName,
    #[error("credential scheme must be a valid non-empty HTTP token")]
    InvalidCredentialScheme,
    #[error("credential secret_name must not collide with reserved proxy environment variables")]
    ReservedSecretName,
    #[error("credential secret_name must match [A-Z][A-Z0-9_]*")]
    InvalidSecretName,
    #[error(
        "credential placeholder_token must be 8-256 printable non-whitespace ASCII characters"
    )]
    InvalidPlaceholderToken,
}

impl EgressPolicy {
    /// Parse a closed JSON [`EgressPolicy`], refusing duplicate keys at every
    /// depth (decision 0065), unknown fields, and invalid rules.
    pub fn parse_json(raw: &str) -> Result<Self, EgressPolicyError> {
        Self::from_value(canonical::parse_strict(raw)?)
    }

    /// Read a policy nested in a document already parsed with duplicate keys refused.
    pub fn from_value(value: Value) -> Result<Self, EgressPolicyError> {
        // Derived struct deserializers also accept positional sequences.
        // Require field names at every object boundary before decoding.
        if !value.is_object()
            || value["rules"].as_array().is_some_and(|rules| {
                rules.iter().any(|rule| {
                    !rule.is_object()
                        || !matches!(rule["credential"], Value::Null | Value::Object(_))
                })
            })
        {
            return Err(EgressPolicyError::InvalidJson(serde::de::Error::custom(
                "egress policy, rules and credentials require named fields",
            )));
        }
        let policy: Self = serde_json::from_value(value)?;
        policy.validate()?;
        Ok(policy)
    }

    /// Distinct host-store names requested by the policy, in stable order.
    pub fn credential_names(&self) -> BTreeSet<&str> {
        self.rules
            .iter()
            .filter_map(|rule| rule.credential.as_ref())
            .map(|credential| credential.secret_name.as_str())
            .collect()
    }

    /// Validate every rule in the policy.
    pub fn validate(&self) -> Result<(), EgressPolicyError> {
        for rule in &self.rules {
            validate::validate_rule(rule)?;
        }
        Ok(())
    }

    /// Canonical compact JSON bytes (sorted keys, sorted rule port/prefix sets,
    /// omitted `None` optionals) for deterministic manifest pinning.
    pub fn canonical_json(&self) -> Result<String, EgressPolicyError> {
        self.validate()?;
        Ok(self.canonical_value().to_string())
    }

    /// SHA-256 hex digest of [`Self::canonical_json`] so an opting-in run
    /// manifest can pin the exact egress policy.
    pub fn canonical_digest(&self) -> Result<String, EgressPolicyError> {
        self.validate()?;
        Ok(canonical::sha256_hex(&self.canonical_value()))
    }

    /// Evaluate an inbound HTTP request against all rules, returning the first
    /// matching rule or the most specific fail-closed [`EgressDenyReason`].
    pub fn evaluate(&self, request: &EgressRequest<'_>) -> Result<RuleMatch<'_>, EgressDenyReason> {
        let normalized_host = validate::normalize_request_host(request.host)?;
        let path_only = validate::validate_request_path(request.path)?;
        if request.port == 0 {
            return Err(EgressDenyReason::PortNotAllowed);
        }
        let mut deepest = MatchDepth::Host;
        for (rule_index, rule) in self.rules.iter().enumerate() {
            match match_rule(
                rule,
                &normalized_host,
                request.port,
                request.method,
                path_only,
            ) {
                Ok(()) => {
                    return Ok(RuleMatch {
                        rule_index,
                        rule,
                        normalized_host,
                    });
                }
                Err(depth) => deepest = deepest.max(depth),
            }
        }
        Err(deepest.deny_reason())
    }

    fn normalized(&self) -> Self {
        let rules = self
            .rules
            .iter()
            .map(|rule| {
                let mut ports = rule.ports.clone();
                ports.sort_unstable();
                let path_prefixes = rule.path_prefixes.as_ref().map(|prefixes| {
                    let mut sorted = prefixes.clone();
                    sorted.sort();
                    sorted
                });
                EgressRule {
                    host: rule.host.clone(),
                    ports,
                    methods: rule.methods.clone(),
                    path_prefixes,
                    credential: rule.credential.clone(),
                }
            })
            .collect();
        Self { rules }
    }

    fn canonical_value(&self) -> Value {
        serde_json::to_value(self.normalized()).expect("EgressPolicy serialization cannot fail")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MatchDepth {
    Host,
    Port,
    Method,
    Path,
}

impl MatchDepth {
    fn deny_reason(self) -> EgressDenyReason {
        match self {
            Self::Host => EgressDenyReason::HostNotAllowed,
            Self::Port => EgressDenyReason::PortNotAllowed,
            Self::Method => EgressDenyReason::MethodNotAllowed,
            Self::Path => EgressDenyReason::PathNotAllowed,
        }
    }
}

fn match_rule(
    rule: &EgressRule,
    normalized_host: &str,
    port: u16,
    method: HttpMethod,
    path_only: &str,
) -> Result<(), MatchDepth> {
    if rule.host != normalized_host {
        return Err(MatchDepth::Host);
    }
    if !rule.ports.contains(&port) {
        return Err(MatchDepth::Port);
    }
    if let Some(methods) = &rule.methods {
        if !methods.contains(&method) {
            return Err(MatchDepth::Method);
        }
    }
    if let Some(prefixes) = &rule.path_prefixes {
        let matched = prefixes
            .iter()
            .any(|prefix| validate::path_matches_prefix(path_only, prefix));
        if !matched {
            return Err(MatchDepth::Path);
        }
    }
    Ok(())
}
