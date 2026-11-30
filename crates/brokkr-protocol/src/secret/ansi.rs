//! A harness's escape sequences, ended where ECMA-48 ends them. The mask
//! reads stderr through them, and the drivers' unmasked checks read the
//! same projection, so the primitive lives with the mask and the drivers
//! import it (decision 0129, slice one): `secret` imports nothing of the
//! adapters.

use std::ops::Range;

const ESC: u8 = b'\x1b';
const BEL: u8 = b'\x07';

type Bytes<'a> = std::iter::Peekable<std::iter::Copied<std::slice::Iter<'a, u8>>>;

/// The plain projection used by the driver's unmasked checks.
pub(crate) fn without_ansi(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    strip(text.as_bytes(), |range| kept.push_str(&text[range]));
    kept
}

/// The same projection of lossy UTF-8 stderr, with each output byte's raw
/// origin. All bytes of a replacement character share the replaced span.
pub(super) fn without_ansi_with_offsets(raw: &[u8]) -> (String, Vec<Range<usize>>) {
    let mut kept = String::with_capacity(raw.len());
    let mut origins = Vec::with_capacity(raw.len());
    strip(raw, |range| {
        let mut start = range.start;
        for chunk in raw[range].utf8_chunks() {
            let end = start + chunk.valid().len();
            kept.push_str(chunk.valid());
            origins.extend((start..end).map(|at| at..at + 1));
            start = end + chunk.invalid().len();
            if end != start {
                kept.push('\u{fffd}');
                origins.extend(std::iter::repeat_n(end..start, '\u{fffd}'.len_utf8()));
            }
        }
    });
    (kept, origins)
}

/// Retain the ranges between escapes, each ended where ECMA-48 ends it
/// (V2). A CSI ends at its final byte, an OSC at BEL or ST, and any other
/// ESC followed by 0x40 to 0x5F consumes that byte. A lone ESC goes alone.
/// All cuts are next to ASCII delimiters, preserving UTF-8 decoding of
/// each kept range even when the raw capture is malformed.
fn strip(raw: &[u8], mut keep: impl FnMut(Range<usize>)) {
    let mut bytes = raw.iter().copied().peekable();
    let mut start = 0;
    while let Some(byte) = bytes.next() {
        if byte != ESC {
            continue;
        }
        keep(start..raw.len() - bytes.len() - 1);
        match bytes.next_if(|next| (0x40..=0x5f).contains(next)) {
            Some(b'[') => control_sequence(&mut bytes),
            Some(b']') => operating_system_command(&mut bytes),
            Some(_) | None => {}
        }
        start = raw.len() - bytes.len();
    }
    keep(start..raw.len());
}

/// A CSI after its ESC [: parameter bytes 0x30 to 0x3F, intermediate
/// bytes 0x20 to 0x2F, then one final byte 0x40 to 0x7E, consumed. Any
/// other byte ends a malformed sequence and is not consumed.
fn control_sequence(bytes: &mut Bytes<'_>) {
    while bytes.next_if(|c| (0x30..=0x3f).contains(c)).is_some() {}
    while bytes.next_if(|c| (0x20..=0x2f).contains(c)).is_some() {}
    bytes.next_if(|c| (0x40..=0x7e).contains(c));
}

/// An OSC after its ESC ]: everything up to BEL or ST, consumed with it.
fn operating_system_command(bytes: &mut Bytes<'_>) {
    while let Some(c) = bytes.next() {
        if c == BEL || (c == ESC && bytes.next_if_eq(&b'\\').is_some()) {
            return;
        }
    }
}

#[cfg(test)]
#[test]
fn stripped_offsets_point_into_raw_stderr() {
    let raw = b"a\x1b[31mb\x1b]title\x07c\x1b]url\x1b\\d\x1bMe\xc3\xa9\x1b]unfinished";
    let (stripped, origins) = without_ansi_with_offsets(raw);
    assert_eq!(stripped, "abcdeé");
    assert_eq!(
        origins,
        [0..1, 6..7, 15..16, 23..24, 26..27, 27..28, 28..29]
    );

    let (stripped, origins) = without_ansi_with_offsets(b"\xc3\x1bM\xa9");
    assert_eq!(stripped, "\u{fffd}\u{fffd}");
    assert_eq!(origins, [0..1, 0..1, 0..1, 3..4, 3..4, 3..4]);
}
