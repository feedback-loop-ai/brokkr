//! Bounded single-hop HTTP/1.1 forwarding, placeholder verification,
//! request-smuggling defense, outbound body secret scanning, credential
//! injection, `1xx` interim handling, hop-by-hop stripping, and secret-redacted
//! decision recording for the host-side egress proxy (proposed decision 0146).

use std::io::{self, BufRead, BufReader, Read, Write};

use zeroize::Zeroizing;

use crate::hands_data::egress::{
    is_http_token, EgressDecision, EgressDenyReason, EgressMatch, EgressRecord, EgressRequest,
    EgressTarget, HttpMethod,
};
use crate::secret;

use super::response::{relay_response, RelayError};
use super::tls::{ConnectionDeadline, UpstreamStream};
use super::{DeadlinedClient, ProxyConfig, ProxyState, ResolvedCredential};

/// Fixed stack buffer size for bounded streaming.
pub(super) const COPY_BUF_BYTES: usize = 8192;

/// RFC 9110 Section 7.6.1 hop-by-hop headers always stripped in both
/// directions.
const FIXED_HOP_BY_HOP: [&str; 9] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// Framing, routing, and authentication headers that a client `Connection`
/// header may never nominate for hop-by-hop removal (request-smuggling
/// defense).
const PROTECTED_CONNECTION_TOKENS: [&str; 6] = [
    "content-length",
    "transfer-encoding",
    "host",
    "authorization",
    "proxy-authorization",
    "expect",
];

pub(super) type HeaderList = Vec<(String, String)>;

struct ParseFailure {
    method: Option<HttpMethod>,
    target: Option<EgressTarget>,
    reason: EgressDenyReason,
}

impl ParseFailure {
    fn malformed(target: Option<EgressTarget>) -> Self {
        Self {
            method: None,
            target,
            reason: EgressDenyReason::MalformedRequest,
        }
    }
}

pub(super) enum HeadReadError {
    TooLarge,
    Truncated,
    Io,
}

pub(super) struct ParsedRequest {
    pub(super) method: HttpMethod,
    pub(super) raw_host: String,
    pub(super) port: u16,
    pub(super) path: String,
    pub(super) headers: HeaderList,
    pub(super) content_length: usize,
    pub(super) expect_continue: bool,
}

pub(super) struct OutboundRequest {
    pub(super) target: EgressTarget,
    pub(super) method: HttpMethod,
    pub(super) matched: Option<EgressMatch>,
    pub(super) head: Zeroizing<Vec<u8>>,
    pub(super) body: Zeroizing<Vec<u8>>,
}

/// Handle one client connection to completion (single HTTP request/response
/// with `Connection: close`, zero automatic redirects, bounded memory and
/// wall-clock deadline).
pub(crate) fn handle_client(
    mut stream: DeadlinedClient,
    deadline: ConnectionDeadline,
    state: &ProxyState,
) {
    let mut reader = BufReader::with_capacity(COPY_BUF_BYTES, &mut stream);
    let head = match read_head_bounded(&mut reader, state.config.max_header_bytes) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return,
        Err(HeadReadError::TooLarge) => {
            deny_and_reply(
                reader.into_inner(),
                state,
                None,
                EgressDenyReason::HeadersTooLarge,
            );
            return;
        }
        Err(HeadReadError::Truncated | HeadReadError::Io) => {
            deny_and_reply(
                reader.into_inner(),
                state,
                None,
                EgressDenyReason::MalformedRequest,
            );
            return;
        }
    };

    if secret::contains_bound_secret(&head, &state.secrets) {
        deny_and_reply(
            reader.into_inner(),
            state,
            None,
            EgressDenyReason::RawCredentialRejected,
        );
        return;
    }

    let parsed = match parse_request(&head, &state.config, &state.credential_header_names) {
        Ok(req) => req,
        Err(ParseFailure {
            method,
            target,
            reason,
        }) => {
            deny_request(reader.into_inner(), state, target, method, None, reason);
            return;
        }
    };

    let matched = match state.policy.evaluate(&EgressRequest {
        host: &parsed.raw_host,
        port: parsed.port,
        method: parsed.method,
        path: &parsed.path,
    }) {
        Ok(m) => m,
        Err(reason) => {
            let target = EgressTarget::sanitized(&parsed.raw_host, parsed.port);
            deny_request(
                reader.into_inner(),
                state,
                Some(target),
                Some(parsed.method),
                None,
                reason,
            );
            return;
        }
    };

    let target = EgressTarget {
        host: matched.normalized_host,
        port: parsed.port,
    };
    let cred = state.resolved_credentials[matched.rule_index].as_ref();
    let evidence = EgressMatch {
        rule_index: matched.rule_index,
        path_prefix: matched
            .path_prefix
            .filter(|prefix| !secret::contains_bound_secret(prefix.as_bytes(), &state.secrets))
            .map(str::to_string),
    };
    let mut outbound = match prepare_outbound(&mut reader, &parsed, target.clone(), cred, state) {
        Ok(out) => out,
        Err(reason) => {
            deny_request(
                reader.into_inner(),
                state,
                Some(target),
                Some(parsed.method),
                Some(evidence),
                reason,
            );
            return;
        }
    };
    outbound.matched = Some(evidence);

    forward_to_upstream(reader.into_inner(), deadline, state, outbound);
}

fn prepare_outbound(
    reader: &mut BufReader<&mut DeadlinedClient>,
    parsed: &ParsedRequest,
    target: EgressTarget,
    cred: Option<&ResolvedCredential>,
    state: &ProxyState,
) -> Result<OutboundRequest, EgressDenyReason> {
    verify_placeholders(parsed, cred, state)?;
    state
        .connector
        .check_credential_transport(parsed.port, cred.is_some())?;
    if parsed.expect_continue && parsed.content_length > 0 {
        reader
            .get_mut()
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .map_err(|_| EgressDenyReason::MalformedRequest)?;
    }
    let body = read_exact_zeroizing(reader, parsed.content_length)
        .map_err(|_| EgressDenyReason::MalformedRequest)?;
    if secret::contains_bound_secret(&body, &state.secrets) {
        return Err(EgressDenyReason::RawCredentialRejected);
    }
    let uses_tls = state.connector.uses_tls(parsed.port);
    let head = build_outbound_head(parsed, &target.host, uses_tls, cred, state)?;
    Ok(OutboundRequest {
        target,
        method: parsed.method,
        matched: None,
        head,
        body,
    })
}

fn forward_to_upstream(
    client: &mut DeadlinedClient,
    deadline: ConnectionDeadline,
    state: &ProxyState,
    outbound: OutboundRequest,
) {
    let (mut upstream, _upstream_socket_guard) = match state.connector.connect(
        &outbound.target.host,
        outbound.target.port,
        state.config.connect_timeout,
        deadline,
        &state.active_sockets,
    ) {
        Ok(pair) => pair,
        Err(reason) => {
            let target = outbound.target;
            drop(outbound.head);
            drop(outbound.body);
            deny_request(
                client,
                state,
                Some(target),
                Some(outbound.method),
                outbound.matched,
                reason,
            );
            return;
        }
    };
    forward_connected_upstream(client, &mut upstream, state, outbound);
}

pub(super) fn forward_connected_upstream(
    client: &mut DeadlinedClient,
    upstream: &mut UpstreamStream,
    state: &ProxyState,
    outbound: OutboundRequest,
) {
    let OutboundRequest {
        target,
        method,
        matched,
        head,
        body,
    } = outbound;
    let send_res = write_upstream_request(upstream, &head, &body);
    drop(head);
    drop(body);
    if send_res.is_err() {
        if !upstream.wrote_upstream_bytes() {
            deny_request(
                client,
                state,
                Some(target),
                Some(method),
                matched,
                EgressDenyReason::UpstreamProtocolError,
            );
        } else {
            fail_after_egress(
                client,
                state,
                target,
                method,
                matched,
                RelayError {
                    reason: EgressDenyReason::UpstreamProtocolError,
                    response_head_written: false,
                },
            );
        }
        return;
    }

    match relay_response(upstream, client, method, &state.config, &state.secrets) {
        Ok(status) => {
            state.record(EgressRecord {
                decision: EgressDecision::Allowed {
                    target,
                    method,
                    status,
                },
                denied_method: None,
                matched,
            });
        }
        Err(err) => fail_after_egress(client, state, target, method, matched, err),
    }
}

pub(crate) fn deny_and_reply(
    client: &mut DeadlinedClient,
    state: &ProxyState,
    target: Option<EgressTarget>,
    reason: EgressDenyReason,
) {
    deny_request(client, state, target, None, None, reason);
}

fn deny_request(
    client: &mut DeadlinedClient,
    state: &ProxyState,
    target: Option<EgressTarget>,
    denied_method: Option<HttpMethod>,
    matched: Option<EgressMatch>,
    reason: EgressDenyReason,
) {
    // Sanitizing or case-normalizing a host can produce bytes absent from the raw head.
    let target = target
        .filter(|target| !secret::contains_bound_secret(target.host.as_bytes(), &state.secrets));
    state.record(EgressRecord {
        decision: EgressDecision::Denied { target, reason },
        denied_method,
        matched,
    });
    write_error_response(client, reason);
}

fn fail_after_egress(
    client: &mut DeadlinedClient,
    state: &ProxyState,
    target: EgressTarget,
    method: HttpMethod,
    matched: Option<EgressMatch>,
    err: RelayError,
) {
    state.record(EgressRecord {
        decision: EgressDecision::UpstreamFailedAfterEgress {
            target,
            method,
            reason: err.reason,
        },
        denied_method: None,
        matched,
    });
    if err.response_head_written {
        client.shutdown();
    } else {
        write_error_response(client, err.reason);
    }
}

fn write_error_response(client: &mut DeadlinedClient, reason: EgressDenyReason) {
    let body = "egress denied\n";
    let resp = format!(
        "HTTP/1.1 {}\r\nConnection: close\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
        reason.http_status(),
        body.len()
    );
    let _ = client.write_all(resp.as_bytes());
    let _ = client.flush();
}

pub(super) fn read_head_bounded<R: Read>(
    reader: &mut BufReader<R>,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, HeadReadError> {
    let mut head = Vec::new();
    loop {
        let chunk = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(_) => return Err(HeadReadError::Io),
        };
        if chunk.is_empty() {
            return if head.is_empty() {
                Ok(None)
            } else {
                Err(HeadReadError::Truncated)
            };
        }
        let scan_limit = chunk
            .len()
            .min(max_bytes.saturating_sub(head.len()).saturating_add(1));
        for (idx, &byte) in chunk[..scan_limit].iter().enumerate() {
            if head.len() >= max_bytes {
                reader.consume(idx);
                return Err(HeadReadError::TooLarge);
            }
            head.push(byte);
            if head.ends_with(b"\r\n\r\n") {
                reader.consume(idx + 1);
                return Ok(Some(head));
            }
        }
        reader.consume(scan_limit);
    }
}

fn read_exact_zeroizing<R: Read>(
    reader: &mut R,
    mut remaining: usize,
) -> io::Result<Zeroizing<Vec<u8>>> {
    // The parser caps this length before allocation. Reserve once so rejected
    // raw credentials cannot be left in an old buffer by reallocation.
    let mut body = Zeroizing::new(Vec::with_capacity(remaining));
    let mut buf = Zeroizing::new([0u8; COPY_BUF_BYTES]);
    while remaining > 0 {
        let want = remaining.min(COPY_BUF_BYTES);
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated request body",
            ));
        }
        body.extend_from_slice(&buf[..n]);
        remaining -= n;
    }
    Ok(body)
}

fn parse_request(
    head: &[u8],
    config: &ProxyConfig,
    credential_header_names: &[String],
) -> Result<ParsedRequest, ParseFailure> {
    let text =
        std::str::from_utf8(&head[..head.len() - 4]).map_err(|_| ParseFailure::malformed(None))?;
    let (request_line, header_block) = match text.split_once("\r\n") {
        Some((first, rest)) => (first, Some(rest)),
        None => (text, None),
    };
    if has_bare_ctl(request_line) {
        return Err(ParseFailure::malformed(None));
    }
    let parts: Vec<&str> = request_line.split(' ').collect();
    if parts.len() != 3 || !matches!(parts[2], "HTTP/1.1" | "HTTP/1.0") {
        return Err(ParseFailure::malformed(None));
    }
    let method = HttpMethod::parse(parts[0]);
    let headers = match header_block {
        Some(block) => {
            parse_headers(block.split("\r\n"), config.max_header_count).map_err(|mut failure| {
                failure.method = method;
                failure
            })?
        }
        None => Vec::new(),
    };
    let Some(method) = method else {
        return Err(ParseFailure {
            method: None,
            target: best_effort_target(parts[1], &headers),
            reason: EgressDenyReason::MethodNotAllowed,
        });
    };
    let with_method = |mut failure: ParseFailure| {
        failure.method = Some(method);
        failure
    };
    let (raw_host, port, path) = resolve_target_and_host(parts[1], &headers)
        .ok_or_else(|| with_method(ParseFailure::malformed(None)))?;
    let target = EgressTarget::sanitized(&raw_host, port);
    validate_connection_tokens(&headers, credential_header_names, &target).map_err(with_method)?;
    let expect_continue = validate_expect_headers(&headers, &target).map_err(with_method)?;
    let content_length =
        parse_request_content_length(&headers, config.max_request_body_bytes, &target)
            .map_err(with_method)?;
    Ok(ParsedRequest {
        method,
        raw_host,
        port,
        path,
        headers,
        content_length,
        expect_continue,
    })
}

fn parse_headers<'a>(
    lines: impl Iterator<Item = &'a str>,
    max_count: usize,
) -> Result<HeaderList, ParseFailure> {
    let mut headers = Vec::new();
    for line in lines {
        if headers.len() >= max_count {
            return Err(ParseFailure {
                method: None,
                target: None,
                reason: EgressDenyReason::HeadersTooLarge,
            });
        }
        let Some((name, val)) = parse_header_line(line) else {
            return Err(ParseFailure::malformed(None));
        };
        headers.push((name, val));
    }
    Ok(headers)
}

pub(super) fn parse_header_line(line: &str) -> Option<(String, String)> {
    if has_bare_ctl(line) {
        return None;
    }
    let (name, val) = line.split_once(':')?;
    if !is_http_token(name) {
        return None;
    }
    Some((name.to_string(), val.trim().to_string()))
}

fn validate_connection_tokens(
    headers: &[(String, String)],
    credential_header_names: &[String],
    target: &EgressTarget,
) -> Result<(), ParseFailure> {
    for tok in collect_connection_tokens(headers) {
        let protected = PROTECTED_CONNECTION_TOKENS.contains(&tok.as_str())
            || credential_header_names.iter().any(|name| name == &tok);
        if protected {
            return Err(ParseFailure::malformed(Some(target.clone())));
        }
    }
    Ok(())
}

fn validate_expect_headers(
    headers: &[(String, String)],
    target: &EgressTarget,
) -> Result<bool, ParseFailure> {
    let mut expect_continue = false;
    for (name, val) in headers {
        if name.eq_ignore_ascii_case("expect") {
            if !val.eq_ignore_ascii_case("100-continue") {
                return Err(ParseFailure::malformed(Some(target.clone())));
            }
            expect_continue = true;
        }
    }
    Ok(expect_continue)
}

fn parse_request_content_length(
    headers: &[(String, String)],
    max_body: u64,
    target: &EgressTarget,
) -> Result<usize, ParseFailure> {
    let mut cl = None;
    for (name, val) in headers {
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(ParseFailure::malformed(Some(target.clone())));
        }
        if name.eq_ignore_ascii_case("content-length") {
            let parsed = parse_content_length_value(val, cl.is_some())
                .ok_or_else(|| ParseFailure::malformed(Some(target.clone())))?;
            if parsed > max_body {
                return Err(ParseFailure {
                    method: None,
                    target: Some(target.clone()),
                    reason: EgressDenyReason::BodyTooLarge,
                });
            }
            cl = Some(parsed as usize);
        }
    }
    Ok(cl.unwrap_or(0))
}

pub(super) fn parse_content_length_value(val: &str, duplicate: bool) -> Option<u64> {
    if duplicate || val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    val.parse::<u64>().ok()
}

fn resolve_target_and_host(
    target: &str,
    headers: &[(String, String)],
) -> Option<(String, u16, String)> {
    let mut host_header: Option<(String, u16)> = None;
    for (name, val) in headers {
        if name.eq_ignore_ascii_case("host") {
            if host_header.is_some() {
                return None;
            }
            host_header = Some(parse_authority(val)?);
        }
    }
    if target.starts_with('/') {
        let (host, port) = host_header?;
        return Some((host, port, target.to_string()));
    }
    let after = strip_http_scheme(target)?;
    let (authority, path) = match after.find('/') {
        Some(idx) => (&after[..idx], after[idx..].to_string()),
        None => (after, "/".to_string()),
    };
    let (uri_host, uri_port) = parse_authority(authority)?;
    if let Some((hdr_host, hdr_port)) = host_header {
        if !uri_host.eq_ignore_ascii_case(&hdr_host) || uri_port != hdr_port {
            return None;
        }
    }
    Some((uri_host, uri_port, path))
}

fn best_effort_target(target: &str, headers: &[(String, String)]) -> Option<EgressTarget> {
    if let Some((host, port, _)) = resolve_target_and_host(target, headers) {
        return Some(EgressTarget::sanitized(&host, port));
    }
    parse_authority(target).map(|(host, port)| EgressTarget::sanitized(&host, port))
}

fn strip_http_scheme(target: &str) -> Option<&str> {
    let prefix = target.get(..7)?;
    prefix.eq_ignore_ascii_case("http://").then(|| &target[7..])
}

fn parse_authority(authority: &str) -> Option<(String, u16)> {
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    if let Some(after_bracket) = authority.strip_prefix('[') {
        let (inside, rest) = after_bracket.split_once(']')?;
        let port = match rest {
            "" => 80,
            _ => parse_port(rest.strip_prefix(':')?)?,
        };
        return Some((format!("[{inside}]"), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port_str)) => Some((host.to_string(), parse_port(port_str)?)),
        None => Some((authority.to_string(), 80)),
    }
}

fn parse_port(raw: &str) -> Option<u16> {
    let port = raw.parse::<u16>().ok()?;
    (port != 0).then_some(port)
}

pub(super) fn build_outbound_head(
    parsed: &ParsedRequest,
    normalized_host: &str,
    uses_tls: bool,
    cred: Option<&ResolvedCredential>,
    state: &ProxyState,
) -> Result<Zeroizing<Vec<u8>>, EgressDenyReason> {
    let hop_tokens = collect_connection_tokens(&parsed.headers);
    let mut out = Zeroizing::new(Vec::new());
    let default_port = if uses_tls { 443 } else { 80 };
    let host_line = if parsed.port == default_port {
        normalized_host.to_string()
    } else {
        format!("{normalized_host}:{}", parsed.port)
    };
    out.extend_from_slice(
        format!(
            "{} {} HTTP/1.1\r\nHost: {host_line}\r\nConnection: close\r\n",
            parsed.method.as_str(),
            parsed.path
        )
        .as_bytes(),
    );
    for (name, val) in &parsed.headers {
        let skip_cred = cred.is_some_and(|c| name.eq_ignore_ascii_case(&c.header_name));
        let skip_fixed = name.eq_ignore_ascii_case("host") || name.eq_ignore_ascii_case("expect");
        if skip_fixed || is_hop_by_hop(name, &hop_tokens) || skip_cred {
            continue;
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(val.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    if secret::contains_bound_secret(&out, &state.secrets) {
        return Err(EgressDenyReason::RawCredentialRejected);
    }
    let cred_len = cred.map_or(0, |c| {
        secret::egress_header_encoded_len(
            &c.header_name,
            c.scheme.as_deref(),
            &state.secrets[c.secret_index],
        )
    });
    out.reserve_exact(cred_len + 2);
    if let Some(c) = cred {
        secret::append_egress_header(
            &mut out,
            &c.header_name,
            c.scheme.as_deref(),
            &state.secrets[c.secret_index],
        );
    }
    out.extend_from_slice(b"\r\n");
    Ok(out)
}

fn verify_placeholders(
    parsed: &ParsedRequest,
    cred: Option<&ResolvedCredential>,
    state: &ProxyState,
) -> Result<(), EgressDenyReason> {
    if let Some(c) = cred {
        let mut matched_count = 0usize;
        for (name, val) in &parsed.headers {
            if name.eq_ignore_ascii_case(&c.header_name) {
                matched_count += 1;
                if !secret::constant_time_eq(val.as_bytes(), c.expected_header_value.as_bytes()) {
                    return Err(EgressDenyReason::InvalidPlaceholder);
                }
            }
        }
        if matched_count != 1 {
            return Err(EgressDenyReason::InvalidPlaceholder);
        }
        return Ok(());
    }
    for (_, val) in &parsed.headers {
        if state
            .active_placeholders
            .iter()
            .any(|tok| val.contains(tok.as_str()))
        {
            return Err(EgressDenyReason::UnexpectedPlaceholder);
        }
    }
    Ok(())
}

pub(super) fn collect_connection_tokens(headers: &[(String, String)]) -> Vec<String> {
    let mut tokens = Vec::new();
    for (name, val) in headers {
        if name.eq_ignore_ascii_case("connection") {
            for tok in val.split(',') {
                let trimmed = tok.trim();
                if !trimmed.is_empty() {
                    tokens.push(trimmed.to_ascii_lowercase());
                }
            }
        }
    }
    tokens
}

pub(super) fn is_hop_by_hop(name: &str, connection_tokens: &[String]) -> bool {
    let lower = name.to_ascii_lowercase();
    FIXED_HOP_BY_HOP.contains(&lower.as_str()) || connection_tokens.iter().any(|tok| tok == &lower)
}

pub(super) fn has_bare_ctl(line: &str) -> bool {
    line.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
}

fn write_upstream_request(
    upstream: &mut UpstreamStream,
    out_head: &[u8],
    body: &[u8],
) -> io::Result<()> {
    upstream.write_all(out_head)?;
    if !body.is_empty() {
        upstream.write_all(body)?;
    }
    upstream.flush()
}
