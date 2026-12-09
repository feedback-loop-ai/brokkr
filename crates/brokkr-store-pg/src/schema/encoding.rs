//! Lossless PostgreSQL `TEXT` NUL escaping and `JSONB` NUL filtering.

use std::borrow::Cow;

use serde_json::Value;

use crate::PgError;

/// Losslessly escape `\` and NUL (`\0`) bytes before binding arbitrary
/// JSON-derived strings to PostgreSQL `TEXT` parameters (PostgreSQL rejects
/// raw `0x00` with SQLSTATE `22P05`).
pub(crate) fn encode_pg_text(raw: &str) -> Cow<'_, str> {
    if !raw.contains(['\0', '\\']) {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len() + 4);
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\0' => out.push_str("\\0"),
            other => out.push(other),
        }
    }
    Cow::Owned(out)
}

/// Inverse of [`encode_pg_text`] for PostgreSQL `TEXT` columns read back from
/// the database.
pub(crate) fn decode_pg_text(encoded: &str) -> Result<String, PgError> {
    if !encoded.contains('\\') {
        return Ok(encoded.to_string());
    }
    let mut out = String::with_capacity(encoded.len());
    let mut chars = encoded.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('0') => out.push('\0'),
                _ => {
                    return Err(PgError::Protocol(
                        "malformed NUL-escape sequence in PostgreSQL text column".into(),
                    ));
                }
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

/// Return `Some(raw_json)` for PostgreSQL `JSONB` columns when `value` contains
/// no `\u0000` (which PostgreSQL `JSONB` refuses with SQLSTATE 22P05), or `None`
/// so the `JSONB` column stays `NULL` while the canonical `*_json TEXT` column
/// preserves the exact bytes.
pub(crate) fn jsonb_param<'a>(value: &Value, raw_json: &'a str) -> Option<&'a str> {
    (!value_contains_nul(value)).then_some(raw_json)
}

fn value_contains_nul(value: &Value) -> bool {
    match value {
        Value::String(s) => s.contains('\0'),
        Value::Array(items) => items.iter().any(value_contains_nul),
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| k.contains('\0') || value_contains_nul(v)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}
