//! Upstream HTTP/1.1 response parsing, `1xx` interim handling, RFC 9110
//! bodyless response semantics (`HEAD`, `204`, `304`), bounded response body
//! streaming, and client-disconnect separation for the host-side egress proxy
//! (proposed decision 0146).

use std::io::{self, BufRead, Read, Write};

use zeroize::Zeroizing;

use crate::hands_data::egress::{EgressDenyReason, HttpMethod};

use super::http::{
    collect_connection_tokens, has_bare_ctl, is_hop_by_hop, parse_content_length_value,
    parse_header_line, read_head_bounded, HeadReadError, COPY_BUF_BYTES,
};
use super::tls::UpstreamStream;
use super::{DeadlinedClient, ProxyConfig};

/// Maximum number of interim `1xx` responses skipped before a final `>= 200`
/// response must arrive.
const MAX_INTERIM_RESPONSES: usize = 8;

// Keep read-ahead (including bytes past an interim head) in wiped storage too.
struct ResponseReader<'a> {
    upstream: &'a mut UpstreamStream,
    buffer: Zeroizing<[u8; COPY_BUF_BYTES]>,
    unread: std::ops::Range<usize>,
}

impl BufRead for ResponseReader<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.unread.is_empty() {
            self.unread = 0..self.upstream.read(&mut *self.buffer)?;
        }
        Ok(&self.buffer[self.unread.clone()])
    }

    fn consume(&mut self, amount: usize) {
        self.unread.start += amount;
    }
}

impl Read for ResponseReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.fill_buf()?.read(out)?;
        self.consume(n);
        Ok(n)
    }
}

struct ParsedResponse<'a> {
    status: u16,
    status_line: &'a str,
    headers: Vec<(&'a str, &'a str)>,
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
    secrets: &[crate::secret::BoundSecret],
) -> Result<u16, RelayError> {
    let mut reader = ResponseReader {
        upstream,
        buffer: Zeroizing::new([0; COPY_BUF_BYTES]),
        unread: 0..0,
    };
    let mut head;
    let mut interim_count = 0;
    let parsed = loop {
        head = read_response_head(&mut reader, config.max_response_header_bytes)?;
        let parsed = parse_response(&head, request_method, config.max_response_body_bytes)
            .map_err(RelayError::before_head)?;
        if parsed.status >= 200 {
            break parsed;
        }
        interim_count += 1;
        if parsed.status == 101 || interim_count > MAX_INTERIM_RESPONSES {
            return Err(RelayError::before_head(
                EgressDenyReason::UpstreamProtocolError,
            ));
        }
    };
    let body = !is_bodyless_response(request_method, parsed.status);
    let out = prepare_response(&mut reader, &parsed, body, config, secrets)?;
    if client.write_all(&out).is_err() {
        client.shutdown();
        return Ok(parsed.status);
    }

    if body && secrets.is_empty() {
        match copy_body(&mut reader, client, &parsed, config) {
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

fn prepare_response(
    reader: &mut impl Read,
    parsed: &ParsedResponse,
    body: bool,
    config: &ProxyConfig,
    secrets: &[crate::secret::BoundSecret],
) -> Result<Zeroizing<Vec<u8>>, RelayError> {
    let buffered = if body && !secrets.is_empty() {
        parsed
            .content_length
            .unwrap_or(config.max_response_body_bytes)
    } else {
        0
    };
    let mut out = serialize_response_head(parsed, buffered)?;
    // An allowlisted service may reflect its request headers. Check the
    // complete bounded wire response before releasing even the first byte
    // when credentials are held, including across upstream read boundaries.
    if !secrets.is_empty() {
        if body {
            copy_body(reader, &mut *out, parsed, config).map_err(RelayError::before_head)?;
        }
        if crate::secret::contains_bound_secret(&out, secrets) {
            return Err(RelayError::before_head(
                EgressDenyReason::RawCredentialRejected,
            ));
        }
    }
    Ok(out)
}

fn copy_body(
    reader: &mut impl Read,
    writer: &mut impl Write,
    parsed: &ParsedResponse,
    config: &ProxyConfig,
) -> Result<BodyCopyOutcome, EgressDenyReason> {
    match parsed.content_length {
        Some(cl) => copy_exact_bounded(reader, writer, cl),
        None => copy_eof_bounded(reader, writer, config.max_response_body_bytes),
    }
}

impl RelayError {
    fn before_head(reason: EgressDenyReason) -> Self {
        Self {
            reason,
            response_head_written: false,
        }
    }
}

fn read_response_head(
    reader: &mut impl BufRead,
    limit: usize,
) -> Result<Zeroizing<Vec<u8>>, RelayError> {
    match read_head_bounded(reader, limit) {
        Ok(Some(bytes)) => Ok(bytes),
        Ok(None) | Err(HeadReadError::Truncated | HeadReadError::Io) => Err(
            RelayError::before_head(EgressDenyReason::UpstreamProtocolError),
        ),
        Err(HeadReadError::TooLarge) => {
            Err(RelayError::before_head(EgressDenyReason::ResponseTooLarge))
        }
    }
}

fn serialize_response_head(
    parsed: &ParsedResponse,
    buffered: u64,
) -> Result<Zeroizing<Vec<u8>>, RelayError> {
    let hop_tokens = collect_connection_tokens(&parsed.headers);
    let framing = b"\r\nConnection: close\r\n";
    // Reserve before writing even the status line. Reflections can occur
    // in the head too, and growth would free an unwiped allocation.
    let head = parsed.status_line.len()
        + framing.len()
        + 2
        + parsed
            .headers
            .iter()
            .map(|(name, val)| name.len() + val.len() + 4)
            .sum::<usize>();
    let mut out = Zeroizing::new(Vec::new());
    out.try_reserve_exact(head.saturating_add(usize::try_from(buffered).unwrap_or(usize::MAX)))
        .map_err(|_| RelayError::before_head(EgressDenyReason::ResponseTooLarge))?;
    out.extend_from_slice(parsed.status_line.as_bytes());
    out.extend_from_slice(framing);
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
    Ok(out)
}

fn parse_response(
    head: &[u8],
    request_method: HttpMethod,
    max_body: u64,
) -> Result<ParsedResponse<'_>, EgressDenyReason> {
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
        if tok.eq_ignore_ascii_case("content-length")
            || tok.eq_ignore_ascii_case("transfer-encoding")
        {
            return Err(EgressDenyReason::UpstreamProtocolError);
        }
    }
    Ok(ParsedResponse {
        status,
        status_line,
        headers,
        content_length,
    })
}

type ParsedHeaders<'a> = (Vec<(&'a str, &'a str)>, Option<u64>);

fn parse_response_headers(
    block: &str,
    bodyless: bool,
    max_body: u64,
) -> Result<ParsedHeaders<'_>, EgressDenyReason> {
    let mut headers = Vec::new();
    let mut content_length: Option<u64> = None;
    for line in block.split("\r\n") {
        let (name, val) = parse_header_line(line).ok_or(EgressDenyReason::UpstreamProtocolError)?;
        if name.eq_ignore_ascii_case("content-encoding") && !val.eq_ignore_ascii_case("identity") {
            return Err(EgressDenyReason::RawCredentialRejected);
        }
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(EgressDenyReason::UpstreamProtocolError);
        }
        if name.eq_ignore_ascii_case("content-length") {
            let cl = parse_content_length_value(val, content_length.is_some())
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
    let mut buf = [0u8; COPY_BUF_BYTES];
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
    let mut buf = [0u8; COPY_BUF_BYTES];
    let mut total = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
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
