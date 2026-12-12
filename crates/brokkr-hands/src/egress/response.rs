//! Upstream HTTP/1.1 response parsing, `1xx` interim handling, RFC 9110
//! bodyless response semantics (`HEAD`, `204`, `304`), bounded response body
//! streaming, and client-disconnect separation for the host-side egress proxy
//! (proposed decision 0146).

use std::io::{BufReader, Read, Write};

use zeroize::Zeroizing;

use crate::hands_data::egress::{EgressDenyReason, HttpMethod};
use crate::secret::{contains_bound_secret, BoundSecret};

use super::http::{
    collect_connection_tokens, has_bare_ctl, is_hop_by_hop, parse_content_length_value,
    parse_header_line, read_head_bounded, HeadReadError, HeaderList, COPY_BUF_BYTES,
};
use super::tls::UpstreamStream;
use super::{DeadlinedClient, ProxyConfig};

/// Maximum number of interim `1xx` responses skipped before a final `>= 200`
/// response must arrive.
mod scrub;

const MAX_INTERIM_RESPONSES: usize = 8;

struct ParsedResponse {
    status: u16,
    status_line: String,
    headers: HeaderList,
    content_length: Option<u64>,
}

pub(super) struct RelayError {
    pub(super) reason: EgressDenyReason,
    pub(super) response_head_written: bool,
}

enum BodyCopyOutcome {
    Complete,
    ClientWriteFailed,
}

/// Whether an HTTP/1.1 response carries no message body per RFC 9110 Section
/// 6.4.1 (`HEAD` requests, `1xx` interim responses, `204 No Content`, and
/// `304 Not Modified`), even if a `Content-Length` header is present.
fn is_bodyless_response(request_method: HttpMethod, status: u16) -> bool {
    request_method == HttpMethod::Head || matches!(status, 100..=199 | 204 | 304)
}

/// Relay one upstream HTTP/1.1 response back to `client`.
///
/// Once the upstream has delivered a valid final response head with status
/// `status`, a subsequent client-write disconnect closes the client socket and
/// still returns `Ok(status)` so the decision log preserves the real upstream
/// status instead of misreporting a client disconnect as an upstream error.
pub(super) fn relay_response(
    upstream: &mut UpstreamStream,
    client: &mut DeadlinedClient,
    request_method: HttpMethod,
    config: &ProxyConfig,
    secrets: &[BoundSecret],
) -> Result<u16, RelayError> {
    let mut reader = BufReader::with_capacity(COPY_BUF_BYTES, upstream);
    let parsed = read_final_response_head(&mut reader, request_method, config, secrets).map_err(
        |reason| RelayError {
            reason,
            response_head_written: false,
        },
    )?;
    let out = Zeroizing::new(serialize_response_head(&parsed));
    check_response_bytes(&out, secrets).map_err(|reason| RelayError {
        reason,
        response_head_written: false,
    })?;
    if client.write_all(&out).is_err() {
        client.shutdown();
        return Ok(parsed.status);
    }

    if !is_bodyless_response(request_method, parsed.status) {
        let mut writer = scrub::BodyWriter::new(client, secrets);
        let copied = match parsed.content_length {
            Some(cl) => copy_exact_bounded(&mut reader, &mut writer, cl),
            None => copy_eof_bounded(&mut reader, &mut writer, config.max_response_body_bytes),
        };
        let body_res = writer.finish(copied);
        match body_res {
            Ok(BodyCopyOutcome::Complete) => {}
            Ok(BodyCopyOutcome::ClientWriteFailed) => {
                client.shutdown();
                return Ok(parsed.status);
            }
            Err(reason) => {
                return Err(RelayError {
                    reason,
                    response_head_written: true,
                });
            }
        }
    }
    let _ = client.flush();
    Ok(parsed.status)
}

fn read_final_response_head<R: Read>(
    reader: &mut BufReader<R>,
    request_method: HttpMethod,
    config: &ProxyConfig,
    secrets: &[BoundSecret],
) -> Result<ParsedResponse, EgressDenyReason> {
    let mut interim_count = 0usize;
    loop {
        let head = match read_head_bounded(reader, config.max_response_header_bytes) {
            Ok(Some(bytes)) => Zeroizing::new(bytes),
            Ok(None) | Err(HeadReadError::Truncated | HeadReadError::Io) => {
                return Err(EgressDenyReason::UpstreamProtocolError);
            }
            Err(HeadReadError::TooLarge) => return Err(EgressDenyReason::ResponseTooLarge),
        };
        check_response_bytes(&head, secrets)?;
        let parsed = parse_response(&head, request_method, config.max_response_body_bytes)?;
        if parsed.status == 101 {
            return Err(EgressDenyReason::UpstreamProtocolError);
        }
        if (100..=199).contains(&parsed.status) {
            interim_count += 1;
            if interim_count > MAX_INTERIM_RESPONSES {
                return Err(EgressDenyReason::UpstreamProtocolError);
            }
            continue;
        }
        return Ok(parsed);
    }
}

fn check_response_bytes(bytes: &[u8], secrets: &[BoundSecret]) -> Result<(), EgressDenyReason> {
    if contains_bound_secret(bytes, secrets) {
        return Err(EgressDenyReason::UpstreamCredentialRejected);
    }
    Ok(())
}

fn serialize_response_head(parsed: &ParsedResponse) -> Vec<u8> {
    let hop_tokens = collect_connection_tokens(&parsed.headers);
    let mut out = format!("{}\r\nConnection: close\r\n", parsed.status_line).into_bytes();
    for (name, val) in &parsed.headers {
        if is_hop_by_hop(name, &hop_tokens) {
            continue;
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(val.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out
}

fn parse_response(
    head: &[u8],
    request_method: HttpMethod,
    max_body: u64,
) -> Result<ParsedResponse, EgressDenyReason> {
    let text = std::str::from_utf8(&head[..head.len() - 4])
        .map_err(|_| EgressDenyReason::UpstreamProtocolError)?;
    let (status_line, header_block) = match text.split_once("\r\n") {
        Some((first, rest)) => (first, Some(rest)),
        None => (text, None),
    };
    if has_bare_ctl(status_line) {
        return Err(EgressDenyReason::UpstreamProtocolError);
    }
    let status = parse_status_code(status_line).ok_or(EgressDenyReason::UpstreamProtocolError)?;
    let bodyless = is_bodyless_response(request_method, status);
    let (headers, content_length) = match header_block {
        Some(block) => parse_response_headers(block, bodyless, max_body)?,
        None => (Vec::new(), None),
    };
    for tok in collect_connection_tokens(&headers) {
        if tok == "content-length" || tok == "transfer-encoding" {
            return Err(EgressDenyReason::UpstreamProtocolError);
        }
    }
    Ok(ParsedResponse {
        status,
        status_line: status_line.to_string(),
        headers,
        content_length,
    })
}

type ParsedHeaders = (Vec<(String, String)>, Option<u64>);

fn parse_response_headers(
    block: &str,
    bodyless: bool,
    max_body: u64,
) -> Result<ParsedHeaders, EgressDenyReason> {
    let mut headers = Vec::new();
    let mut content_length: Option<u64> = None;
    for line in block.split("\r\n") {
        let (name, val) = parse_header_line(line).ok_or(EgressDenyReason::UpstreamProtocolError)?;
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(EgressDenyReason::UpstreamProtocolError);
        }
        if name.eq_ignore_ascii_case("content-length") {
            let cl = parse_content_length_value(&val, content_length.is_some())
                .ok_or(EgressDenyReason::UpstreamProtocolError)?;
            if !bodyless && cl > max_body {
                return Err(EgressDenyReason::ResponseTooLarge);
            }
            content_length = Some(cl);
        }
        headers.push((name, val));
    }
    Ok((headers, content_length))
}

fn parse_status_code(status_line: &str) -> Option<u16> {
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next()?;
    let code_str = parts.next()?;
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") || code_str.len() != 3 {
        return None;
    }
    let code = code_str.parse::<u16>().ok()?;
    (100..=599).contains(&code).then_some(code)
}

fn copy_exact_bounded<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    mut remaining: u64,
) -> Result<BodyCopyOutcome, EgressDenyReason> {
    let mut buf = Zeroizing::new([0u8; COPY_BUF_BYTES]);
    while remaining > 0 {
        let want = remaining.min(COPY_BUF_BYTES as u64) as usize;
        let n = reader
            .read(&mut buf[..want])
            .map_err(|_| EgressDenyReason::UpstreamProtocolError)?;
        if n == 0 {
            return Err(EgressDenyReason::UpstreamProtocolError);
        }
        if writer.write_all(&buf[..n]).is_err() {
            return Ok(BodyCopyOutcome::ClientWriteFailed);
        }
        remaining -= n as u64;
    }
    Ok(BodyCopyOutcome::Complete)
}

fn copy_eof_bounded<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    max_bytes: u64,
) -> Result<BodyCopyOutcome, EgressDenyReason> {
    let mut buf = Zeroizing::new([0u8; COPY_BUF_BYTES]);
    let mut total = 0u64;
    loop {
        let n = reader
            .read(buf.as_mut())
            .map_err(|_| EgressDenyReason::UpstreamProtocolError)?;
        if n == 0 {
            return Ok(BodyCopyOutcome::Complete);
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            return Err(EgressDenyReason::ResponseTooLarge);
        }
        if writer.write_all(&buf[..n]).is_err() {
            return Ok(BodyCopyOutcome::ClientWriteFailed);
        }
    }
}
