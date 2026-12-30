//! The server's HTTP/1.1, as thin as the contract needs: one POST per
//! connection, its head bounded, its body exactly `Content-Length` bytes
//! up to the configured bound, and every answer closing the connection
//! (decision 0156 ruling 5).

use std::fmt;
use std::io::{self, Read, Write};

use uuid::Uuid;

use crate::body::{BODY_MAX_HEADER, LOCK_HEADER};

/// The largest request head read, in bytes.
const HEAD_MAX: usize = 16 * 1024;

/// The most headers a request may carry.
const HEADERS_MAX: usize = 32;

/// The statuses the server answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Ok,
    BadRequest,
    Unauthorized,
    Forbidden,
    NotFound,
    MethodNotAllowed,
    LengthRequired,
    Conflict,
    PayloadTooLarge,
    HeadTooLarge,
    Busy,
}

impl Status {
    /// Its code and reason phrase.
    pub(crate) fn line(self) -> (u16, &'static str) {
        match self {
            Status::Ok => (200, "OK"),
            Status::BadRequest => (400, "Bad Request"),
            Status::Unauthorized => (401, "Unauthorized"),
            Status::Forbidden => (403, "Forbidden"),
            Status::NotFound => (404, "Not Found"),
            Status::MethodNotAllowed => (405, "Method Not Allowed"),
            Status::LengthRequired => (411, "Length Required"),
            Status::Conflict => (409, "Conflict"),
            Status::PayloadTooLarge => (413, "Payload Too Large"),
            Status::HeadTooLarge => (431, "Request Header Fields Too Large"),
            Status::Busy => (503, "Service Unavailable"),
        }
    }
}

/// Why a request was refused before it was read whole.
#[derive(Debug)]
pub(crate) enum Unread {
    /// Its bytes are not an HTTP/1.1 request head.
    Malformed,
    /// The connection failed, timed out or closed before the request was
    /// whole.
    Cut,
    /// Its head is past [`HEAD_MAX`].
    HeadTooLarge,
    /// It is not a POST.
    Method,
    /// It names no `Content-Length`.
    NoLength,
    /// Its body is past the server's bound; carries whether its bearer token
    /// authenticated against the server's configured digests.
    TooLarge { authenticated: bool },
    /// It is chunked, or names a header the contract reads twice.
    Ambiguous,
}

impl Unread {
    /// The status and text this refusal is answered with.
    pub(crate) fn answer(&self) -> (Status, &'static str) {
        match self {
            Unread::Malformed | Unread::Cut => (Status::BadRequest, "not an HTTP/1.1 request"),
            Unread::HeadTooLarge => (Status::HeadTooLarge, "the request head is too large"),
            Unread::Method => (Status::MethodNotAllowed, "every operation is a POST"),
            Unread::NoLength => (Status::LengthRequired, "a request names its Content-Length"),
            Unread::TooLarge { .. } => (Status::PayloadTooLarge, "the request body is too large"),
            Unread::Ambiguous => (
                Status::BadRequest,
                "a request is not chunked and names Content-Length and Authorization once each",
            ),
        }
    }
}

/// Defer cursor refusals until after authentication, like body errors.
#[derive(Clone, Copy, Default)]
pub(crate) enum LastId {
    #[default]
    Absent,
    After(u64),
    Invalid,
}

impl LastId {
    fn record(&mut self, value: &[u8]) {
        let seq = std::str::from_utf8(value)
            .ok()
            .filter(|text| text.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|text| text.parse().ok());
        *self = match (*self, seq) {
            (Self::Absent, Some(seq)) => Self::After(seq),
            (Self::Absent, None) | (Self::After(_) | Self::Invalid, _) => Self::Invalid,
        };
    }
}

/// A request read whole.
pub(crate) struct Request {
    pub(crate) path: String,
    pub(crate) last_event_id: LastId,
    /// The bearer token, when the request presents one.
    pub(crate) token: Option<Vec<u8>>,
    pub(crate) body: Vec<u8>,
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let token = self.token.as_ref().map_or("None", |_| "Some(<redacted>)");
        f.debug_struct("Request")
            .field("path", &self.path)
            .field("token", &format_args!("{token}"))
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// What the head says of the body and the caller.
struct Head {
    last_event_id: LastId,
    path: String,
    length: Option<usize>,
    token: Option<Vec<u8>>,
}

fn cut(_: io::Error) -> Unread {
    Unread::Cut
}

/// Read one request from `stream`, its body bounded by `body_max`.
pub(crate) fn read_request(
    stream: &mut impl Read,
    body_max: usize,
    authenticated: impl FnOnce(&[u8]) -> bool,
) -> Result<Request, Unread> {
    let (head, rest) = read_head(stream)?;
    let head = parse_head(&head)?;
    let length = head.length.ok_or(Unread::NoLength)?;
    if length > body_max {
        let authenticated = head.token.as_deref().is_some_and(authenticated);
        return Err(Unread::TooLarge { authenticated });
    }
    Ok(Request {
        path: head.path,
        last_event_id: head.last_event_id,
        token: head.token,
        body: read_body(stream, rest, length)?,
    })
}

/// The head through its blank line, and whatever of the body came with it.
fn read_head(stream: &mut impl Read) -> Result<(Vec<u8>, Vec<u8>), Unread> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            let length = end + 4;
            if length > HEAD_MAX {
                return Err(Unread::HeadTooLarge);
            }
            let rest = bytes.split_off(length);
            return Ok((bytes, rest));
        }
        if bytes.len() > HEAD_MAX {
            return Err(Unread::HeadTooLarge);
        }
        let read = stream.read(&mut chunk).map_err(cut)?;
        if read == 0 {
            return Err(Unread::Malformed);
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
}

fn parse_head(bytes: &[u8]) -> Result<Head, Unread> {
    let mut headers = [httparse::EMPTY_HEADER; HEADERS_MAX];
    let mut request = httparse::Request::new(&mut headers);
    let _complete = request.parse(bytes).map_err(|_| Unread::Malformed)?;
    if request.method != Some("POST") {
        return Err(Unread::Method);
    }
    let path = request.path.ok_or(Unread::Malformed)?.to_string();
    let mut head = Head {
        last_event_id: LastId::Absent,
        path,
        length: None,
        token: None,
    };
    for header in request.headers.iter() {
        read_header(&mut head, header.name, header.value)?;
    }
    Ok(head)
}

/// Take one header into `head`, refusing what would make it ambiguous.
fn read_header(head: &mut Head, name: &str, value: &[u8]) -> Result<(), Unread> {
    if name.eq_ignore_ascii_case("transfer-encoding") {
        return Err(Unread::Ambiguous);
    }
    if name.eq_ignore_ascii_case("last-event-id") {
        head.last_event_id.record(value);
    }
    if name.eq_ignore_ascii_case("content-length") {
        let length = std::str::from_utf8(value)
            .ok()
            .and_then(|text| text.parse().ok())
            .ok_or(Unread::Malformed)?;
        return once(&mut head.length, length);
    }
    if name.eq_ignore_ascii_case("authorization") {
        let token = value.strip_prefix(b"Bearer ").unwrap_or_default().to_vec();
        return once(&mut head.token, token);
    }
    Ok(())
}

/// Set `slot` to `value` unless a value already stands there.
fn once<T>(slot: &mut Option<T>, value: T) -> Result<(), Unread> {
    match slot.replace(value) {
        Some(_) => Err(Unread::Ambiguous),
        None => Ok(()),
    }
}

/// The body: what came with the head, and the rest of its length read.
fn read_body(stream: &mut impl Read, mut body: Vec<u8>, length: usize) -> Result<Vec<u8>, Unread> {
    if body.len() > length {
        return Err(Unread::Ambiguous);
    }
    let have = body.len();
    body.resize(length, 0);
    stream.read_exact(&mut body[have..]).map_err(cut)?;
    Ok(body)
}

/// Write a whole answer and close it, advertising `body_max` when provided.
pub(crate) fn write_answer(
    stream: &mut impl Write,
    status: Status,
    body: &[u8],
    body_max: Option<usize>,
) -> io::Result<()> {
    let (code, reason) = status.line();
    let head = match body_max {
        Some(limit) => format!(
            "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             {BODY_MAX_HEADER}: {limit}\r\nConnection: close\r\n\r\n",
            body.len()
        ),
        None => format!(
            "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n",
            body.len()
        ),
    };
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

/// Write a held answer's head and its first line, as one chunk of a body
/// that ends when the connection closes.
pub(crate) fn write_held(stream: &mut impl Write, line: &[u8], proof: Uuid) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\
         {LOCK_HEADER}: {proof}\r\nConnection: close\r\n\r\n{:x}\r\n",
        line.len() + 1
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(line)?;
    stream.write_all(b"\n\r\n")?;
    stream.flush()
}
