//! Iterative strict RFC 8259 / ECMA-404 + lone-UTF-16-surrogate scanner used
//! as a fallback when `serde_json` rejects a Claude transcript JSONL line.
//!
//! `serde_json` rejects valid JS `JSON.parse` objects that contain lone UTF-16
//! surrogate escapes (`\uD800`..`\uDFFF`), nesting deeper than 128 levels, or
//! floating-point exponents that overflow `f64` (`1e9999`). When a newer
//! non-`cost-state` line in `<session>.jsonl` carries one of those shapes,
//! skipping it preserves the older valid `cost-state` baseline; any syntax
//! error, truncation, non-object root, or top-level `"type": "cost-state"`
//! (including `\uXXXX` escapes and duplicate `"type"` keys) fails closed.

#[derive(Clone, Copy)]
enum Container {
    Object,
    Array,
}

/// RFC 8259 / ECMA-404 JSON whitespace (` `, `\t`, `\r`, `\n`), excluding
/// Unicode whitespace (`U+00A0`, `U+FEFF`, `U+2003`) and form feed (`\x0c`).
pub(super) fn is_json_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while bytes.get(i).copied().is_some_and(is_json_ws) {
        i += 1;
    }
    i
}

fn feed_target(pos: &mut Option<usize>, target: Option<&[u8]>, byte: u8) {
    if let (Some(idx), Some(expected)) = (*pos, target) {
        *pos = (expected.get(idx) == Some(&byte)).then_some(idx + 1);
    }
}

fn scan_hex4(bytes: &[u8], i: &mut usize) -> Option<u16> {
    let slice = bytes.get(*i..*i + 4)?;
    let mut value = 0u16;
    for &b in slice {
        let digit = (b as char).to_digit(16)? as u16;
        value = (value << 4) | digit;
    }
    *i += 4;
    Some(value)
}

/// Scan a strict RFC 8259 JSON string (accepting lone UTF-16 surrogate
/// `\uD800`..`\uDFFF` escapes as JS `JSON.parse` does). When `target` is
/// `Some(ascii)` (whose bytes never include `\"\\/bfnrt`), returns
/// `Some(true)` iff the decoded string equals `target`.
fn scan_string(bytes: &[u8], i: &mut usize, target: Option<&[u8]>) -> Option<bool> {
    if bytes.get(*i) != Some(&b'"') {
        return None;
    }
    *i += 1;
    let mut pos = target.map(|_| 0usize);
    while let Some(&b) = bytes.get(*i) {
        *i += 1;
        if b == b'"' {
            return Some(pos.zip(target).is_some_and(|(n, exp)| n == exp.len()));
        }
        if b < 0x20 {
            return None;
        }
        if b == b'\\' {
            let esc = *bytes.get(*i)?;
            *i += 1;
            if esc == b'u' {
                let code = scan_hex4(bytes, i)?;
                if code < 0x80 {
                    feed_target(&mut pos, target, code as u8);
                } else {
                    pos = None;
                }
            } else if b"\"\\/bfnrt".contains(&esc) {
                pos = None;
            } else {
                return None;
            }
        } else {
            feed_target(&mut pos, target, b);
        }
    }
    None
}

fn scan_digits(bytes: &[u8], i: &mut usize) -> bool {
    let start = *i;
    while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
        *i += 1;
    }
    *i > start
}

fn scan_number(bytes: &[u8], i: &mut usize) -> bool {
    if bytes.get(*i) == Some(&b'-') {
        *i += 1;
    }
    match bytes.get(*i) {
        Some(b'0') => *i += 1,
        Some(b'1'..=b'9') => {
            *i += 1;
            while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
                *i += 1;
            }
        }
        _ => return false,
    }
    if bytes.get(*i) == Some(&b'.') {
        *i += 1;
        if !scan_digits(bytes, i) {
            return false;
        }
    }
    if bytes.get(*i).is_some_and(|b| b"eE".contains(b)) {
        *i += 1;
        if bytes.get(*i).is_some_and(|b| b"+-".contains(b)) {
            *i += 1;
        }
        if !scan_digits(bytes, i) {
            return false;
        }
    }
    true
}

fn scan_literal(bytes: &[u8], i: &mut usize, lit: &[u8]) -> bool {
    if bytes.get(*i..*i + lit.len()) == Some(lit) {
        *i += lit.len();
        true
    } else {
        false
    }
}

fn scan_value(
    bytes: &[u8],
    i: &mut usize,
    stack: &mut Vec<Container>,
    check_cost_state: bool,
    first: &mut bool,
) -> bool {
    let Some(&b) = bytes.get(*i) else {
        return false;
    };
    match b {
        b'{' => {
            *i += 1;
            stack.push(Container::Object);
            *first = true;
            true
        }
        b'[' => {
            *i += 1;
            stack.push(Container::Array);
            *first = true;
            true
        }
        b'"' => {
            let target = check_cost_state.then_some(b"cost-state".as_slice());
            *first = false;
            scan_string(bytes, i, target).is_some_and(|matched| !matched)
        }
        b't' => {
            *first = false;
            scan_literal(bytes, i, b"true")
        }
        b'f' => {
            *first = false;
            scan_literal(bytes, i, b"false")
        }
        b'n' => {
            *first = false;
            scan_literal(bytes, i, b"null")
        }
        b'-' | b'0'..=b'9' => {
            *first = false;
            scan_number(bytes, i)
        }
        _ => false,
    }
}

/// Returns `true` iff `line` is a complete, syntactically valid JS `JSON.parse`
/// object (strict RFC 8259 plus lone UTF-16 surrogates, arbitrary nesting
/// depth, and arbitrary-magnitude numbers) with no top-level `"type"` member
/// whose string value decodes to `"cost-state"`.
pub(super) fn is_valid_js_non_cost_state_object(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return false;
    }
    i += 1;
    let mut stack = vec![Container::Object];
    let mut first = true;
    while let Some(&top) = stack.last() {
        i = skip_ws(bytes, i);
        let close = match top {
            Container::Object => b'}',
            Container::Array => b']',
        };
        if bytes.get(i) == Some(&close) {
            i += 1;
            stack.pop();
            first = false;
            continue;
        }
        if !first {
            if bytes.get(i) != Some(&b',') {
                return false;
            }
            i = skip_ws(bytes, i + 1);
        }
        let check_cost_state = match top {
            Container::Object => {
                let target = (stack.len() == 1).then_some(b"type".as_slice());
                let Some(is_type_key) = scan_string(bytes, &mut i, target) else {
                    return false;
                };
                i = skip_ws(bytes, i);
                if bytes.get(i) != Some(&b':') {
                    return false;
                }
                i = skip_ws(bytes, i + 1);
                is_type_key
            }
            Container::Array => false,
        };
        if !scan_value(bytes, &mut i, &mut stack, check_cost_state, &mut first) {
            return false;
        }
    }
    skip_ws(bytes, i) == bytes.len()
}
