//! What a refusal says of the driver bytes it refused (#433): their
//! length, the class of their first byte and a prefix of their SHA-256,
//! enough to correlate a refusal with what the driver sent, and none of
//! its content. A message out of turn is named by its wire type alone. A
//! refusal is journaled, append-only, and a secret a driver printed by
//! accident must not be copied there (decision 0012).

use std::fmt;

use serde_json::error::Category;
use sha2::{Digest, Sha256};

use crate::Body;

/// Hex digits of the SHA-256 a refusal names: 64 bits.
const DIGEST_HEX: usize = 16;

/// Refused bytes, described without their content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    bytes: usize,
    first: FirstByte,
    digest: String,
}

impl Evidence {
    /// The evidence of `bytes`.
    pub fn of(bytes: &[u8]) -> Self {
        let mut digest = hex::encode(Sha256::digest(bytes));
        digest.truncate(DIGEST_HEX);
        Evidence {
            bytes: bytes.len(),
            first: bytes
                .first()
                .map_or(FirstByte::None, |&byte| FirstByte::of(byte)),
            digest,
        }
    }
}

impl fmt::Display for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} bytes (first byte: {}; sha256: {})",
            self.bytes, self.first, self.digest
        )
    }
}

/// How many characters of a driver's stderr the engine tells its own
/// stderr when an attempt fails or is indeterminate.
const TOLD_CHARS: usize = 2000;

/// A driver's retained stderr (`AttemptReport::stderr`). The journal
/// names it only as [`Evidence`], never by a byte of its content
/// (decision 0012, addendum of 2026-11-20, #1199): a harness can print a
/// credential the seat does not bind, which no driver masks. Its masked
/// tail goes to the engine's own stderr, which is never journaled.
#[derive(Debug, Clone, Copy)]
pub struct DriverStderr<'s>(&'s str);

impl<'s> DriverStderr<'s> {
    pub fn of(stderr: &'s str) -> Self {
        DriverStderr(stderr)
    }

    /// `reason` as the journal carries it, this stderr named beside it
    /// by evidence: "{reason}; driver stderr: …". Pure: nothing is told
    /// here, so a reason is made without waiting on any stream.
    pub fn named(&self, reason: &str) -> String {
        format!("{reason}; {self}")
    }

    /// Tell `out` the last [`TOLD_CHARS`] characters, as the driver masked
    /// them, each line prefixed by `attempt_id`. Nothing where the driver
    /// said nothing. The engine tells only after the attempt's terminal
    /// event is appended (#1199), so a stalled stream cannot keep it from
    /// settling; a write `out` refuses is not the attempt's failure, so
    /// it is dropped.
    pub fn tell(&self, attempt_id: &str, out: &mut impl std::io::Write) {
        let skip = self.0.chars().count().saturating_sub(TOLD_CHARS);
        let tail: String = self.0.chars().skip(skip).collect();
        for line in tail.lines() {
            drop(writeln!(out, "{attempt_id}: driver stderr: {line}"));
        }
    }
}

impl fmt::Display for DriverStderr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            f.write_str("driver stderr: empty")
        } else {
            write!(f, "driver stderr: {}", Evidence::of(self.0.as_bytes()))
        }
    }
}

/// The class of the first refused byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FirstByte {
    None,
    Letter,
    Digit,
    Punctuation,
    Whitespace,
    Control,
    NonAscii,
}

impl FirstByte {
    fn of(byte: u8) -> Self {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' => FirstByte::Letter,
            b'0'..=b'9' => FirstByte::Digit,
            0x21..=0x2f | 0x3a..=0x40 | 0x5b..=0x60 | 0x7b..=0x7e => FirstByte::Punctuation,
            b'\t' | b'\n' | 0x0c | b'\r' | b' ' => FirstByte::Whitespace,
            0x00..=0x08 | 0x0b | 0x0e..=0x1f | 0x7f => FirstByte::Control,
            0x80..=0xff => FirstByte::NonAscii,
        }
    }
}

impl fmt::Display for FirstByte {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FirstByte::None => "none",
            FirstByte::Letter => "letter",
            FirstByte::Digit => "digit",
            FirstByte::Punctuation => "punctuation",
            FirstByte::Whitespace => "whitespace",
            FirstByte::Control => "control",
            FirstByte::NonAscii => "non-ASCII",
        })
    }
}

/// Why a stdout line was not a protocol message: the kind and place of
/// the JSON error, and the line as [`Evidence`]. A JSON error's own
/// text can quote the input (an unknown variant, a string of the wrong
/// type), so it is never used.
pub(super) fn unreadable(error: &serde_json::Error, line: &str) -> String {
    let kind = match error.classify() {
        Category::Io => "read",
        Category::Syntax => "syntax",
        Category::Data => "data",
        Category::Eof => "end-of-input",
    };
    format!(
        "unreadable driver message: a JSON {kind} error at line {} column {} of {}",
        error.line(),
        error.column(),
        Evidence::of(line.as_bytes())
    )
}

/// A field the driver chose that is not the one the engine wants, named
/// by its wire name and its bytes as [`Evidence`], never by its content
/// (decision 0079 ruling 5, #667). `want` is the engine's own value, which
/// may be quoted: "{said}: its `{name}` field held 5 bytes (…), want '{want}'".
pub(super) fn mismatch(said: &str, name: &str, held: &str, want: &str) -> String {
    format!(
        "{said}: its `{name}` field held {}, want '{want}'",
        Evidence::of(held.as_bytes())
    )
}

/// A driver's message named by its wire type alone, never by its fields:
/// "message of type `accepted`".
pub(super) fn of_type(body: &Body) -> String {
    format!("message of type `{}`", wire_type(body))
}

/// The `type` tag `body` carries on the wire. The match is exhaustive, so
/// a new message cannot compile without its name.
fn wire_type(body: &Body) -> &'static str {
    match body {
        Body::Hello { .. } => "hello",
        Body::Start { .. } => "start",
        Body::Resume { .. } => "resume",
        Body::Cancel { .. } => "cancel",
        Body::Shutdown => "shutdown",
        Body::Capabilities { .. } => "capabilities",
        Body::Accepted { .. } => "accepted",
        Body::Checkpoint { .. } => "checkpoint",
        Body::Result { .. } => "result",
        Body::Cancelled { .. } => "cancelled",
    }
}

#[cfg(test)]
mod tests;
