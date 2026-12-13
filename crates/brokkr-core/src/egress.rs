//! Typed host-side egress allowlist and credential-injection policy model
//! (proposed decision 0146, #1609 slice A).
//!
//! Pure, deterministic, closed schema (`deny_unknown_fields`) with canonical
//! digest support for opt-in manifest pinning. Non-adopting bundles omit
//! egress policy and remain byte-identical.

mod evidence;
mod ip;
mod validate;

pub use evidence::{
    EgressCounts, EgressEvidence, EgressMatch, EgressRecord, EgressTally, EgressTotals,
};

/// Optional per-site policy digest map in a local run manifest.
pub const MANIFEST_FIELD: &str = "egress";

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::canonical;
use crate::shape::Object;

pub use self::ip::{
    is_blocked_egress_ipv4_octets, is_blocked_egress_ipv6_segments, is_numeric_ipv4_spelling,
    is_private_or_local_ipv4_octets, is_private_or_local_ipv6_segments,
};
pub use self::validate::{is_http_token, is_valid_secret_name};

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
    const ALL: [Self; 7] = [
        Self::Get,
        Self::Head,
        Self::Post,
        Self::Put,
        Self::Patch,
        Self::Delete,
        Self::Options,
    ];

    /// Parse an exact uppercase HTTP method token.
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|method| method.as_str() == raw)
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
    #[serde(
        default,
        deserialize_with = "deserialize_credential",
        skip_serializing_if = "Option::is_none"
    )]
    pub credential: Option<CredentialBinding>,
}

fn deserialize_credential<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<CredentialBinding>, D::Error> {
    Option::<Object<CredentialBinding>>::deserialize(deserializer)
        .map(|binding| binding.map(|Object(binding)| binding))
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
    #[serde(deserialize_with = "deserialize_rules")]
    pub rules: Vec<EgressRule>,
}

fn deserialize_rules<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<EgressRule>, D::Error> {
    Vec::<Object<EgressRule>>::deserialize(deserializer)
        .map(|rules| rules.into_iter().map(|Object(rule)| rule).collect())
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
    pub path_prefix: Option<&'a str>,
}

/// Closed refusal taxonomy emitted by [`EgressPolicy::evaluate`] and the
/// host-side egress proxy. Variants carry zero secret or placeholder bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
    UpstreamCredentialRejected,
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
            | Self::UpstreamCredentialRejected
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
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EgressPolicyError {
    #[error("invalid egress policy JSON: {0}")]
    InvalidJson(String),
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
        let value = canonical::parse_strict(raw)
            .map_err(|err| EgressPolicyError::InvalidJson(err.to_string()))?;
        let Object(policy): Object<Self> = serde_json::from_value(value)
            .map_err(|err| EgressPolicyError::InvalidJson(err.to_string()))?;
        policy.validate()?;
        Ok(policy)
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
                Ok(path_prefix) => {
                    return Ok(RuleMatch {
                        rule_index,
                        rule,
                        normalized_host,
                        path_prefix,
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
            .map(|rule| EgressRule {
                host: rule.host.clone(),
                ports: sorted(&rule.ports),
                methods: rule.methods.clone(),
                path_prefixes: rule.path_prefixes.as_deref().map(sorted),
                credential: rule.credential.clone(),
            })
            .collect();
        Self { rules }
    }

    fn canonical_value(&self) -> Value {
        serde_json::to_value(self.normalized()).expect("EgressPolicy serialization cannot fail")
    }
}

impl EgressRule {
    /// If `self` binds a credential and every `(port, method, path_prefix)`
    /// selector atom of `self` is already matched by `earlier`, returns the
    /// lowest index in `earlier` that intercepts an atom with a different
    /// credential binding (or none).
    pub fn shadowed_credential_by(&self, earlier: &[EgressRule]) -> Option<usize> {
        let binding = self.credential.as_ref()?;
        let mut first_diff = None;
        for &port in &self.ports {
            for method in effective_methods(self) {
                if !update_prefix_coverage(self, earlier, binding, port, method, &mut first_diff) {
                    return None;
                }
            }
        }
        first_diff
    }

    fn covers_selector(&self, host: &str, port: u16, method: HttpMethod, prefix: &str) -> bool {
        self.host == host
            && self.ports.contains(&port)
            && self
                .methods
                .as_ref()
                .is_none_or(|set| set.contains(&method))
            && self.path_prefixes.as_deref().is_none_or(|prefixes| {
                prefixes
                    .iter()
                    .any(|broad| validate::path_matches_prefix(prefix, broad))
            })
    }
}

fn effective_methods(rule: &EgressRule) -> impl Iterator<Item = HttpMethod> + '_ {
    HttpMethod::ALL
        .into_iter()
        .filter(|method| rule.methods.as_ref().is_none_or(|set| set.contains(method)))
}

fn update_prefix_coverage(
    later: &EgressRule,
    earlier: &[EgressRule],
    binding: &CredentialBinding,
    port: u16,
    method: HttpMethod,
    first_diff: &mut Option<usize>,
) -> bool {
    let mut cover_one = |prefix: &str| {
        let Some(cover) = earlier
            .iter()
            .position(|rule| rule.covers_selector(&later.host, port, method, prefix))
        else {
            return false;
        };
        if !same_credential(earlier[cover].credential.as_ref(), binding) {
            *first_diff = Some(first_diff.map_or(cover, |prev| prev.min(cover)));
        }
        true
    };
    match later.path_prefixes.as_deref() {
        Some(prefixes) => prefixes.iter().all(|prefix| cover_one(prefix)),
        None => cover_one("/"),
    }
}

fn same_credential(earlier: Option<&CredentialBinding>, later: &CredentialBinding) -> bool {
    earlier.is_some_and(|prior| {
        prior.header_name.eq_ignore_ascii_case(&later.header_name)
            && prior.secret_name == later.secret_name
            && prior.scheme == later.scheme
    })
}

fn sorted<T: Ord + Clone>(values: &[T]) -> Vec<T> {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted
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

fn match_rule<'r>(
    rule: &'r EgressRule,
    normalized_host: &str,
    port: u16,
    method: HttpMethod,
    path_only: &str,
) -> Result<Option<&'r str>, MatchDepth> {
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
    let Some(prefixes) = &rule.path_prefixes else {
        return Ok(None);
    };
    prefixes
        .iter()
        .filter(|prefix| validate::path_matches_prefix(path_only, prefix))
        .max_by_key(|prefix| prefix.len())
        .map(|prefix| Some(prefix.as_str()))
        .ok_or(MatchDepth::Path)
}
