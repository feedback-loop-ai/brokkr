//! Token-bounded path and evidence citation matcher shared across adapter
//! declaration unit and integration tests (#226).

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b'~')
}

/// True when `needle` appears in `text` bounded on both sides by start/end of
/// string or a non-token delimiter. Path and backup suffixes such as `.bak` or
/// `~` and path prefixes such as `old/` are token characters and therefore
/// rejected.
pub(crate) fn contains_token(text: &str, needle: &str) -> bool {
    let bytes = text.as_bytes();
    text.match_indices(needle).any(|(start, _)| {
        let end = start + needle.len();
        let left_ok = start == 0 || !is_token_char(bytes[start - 1]);
        let right_ok = end == bytes.len() || !is_token_char(bytes[end]);
        left_ok && right_ok
    })
}
