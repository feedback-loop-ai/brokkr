//! Token-bounded path and evidence citation matcher shared across adapter
//! declaration unit and integration tests (#226).

fn is_closing_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';' | ':' | '\'' | '"' | '`')
}

fn is_delimiter(c: char) -> bool {
    matches!(c, '(' | '[' | '{') || is_closing_delimiter(c)
}

/// True when `needle` appears in `text` bounded by whitespace, prose
/// punctuation, or the ends of the string. A following period must itself
/// precede whitespace, closing punctuation, or the end of the string.
pub(crate) fn contains_token(text: &str, needle: &str) -> bool {
    text.match_indices(needle).any(|(start, _)| {
        let left = &text[..start];
        let right = &text[start + needle.len()..];
        let left_ok = left.chars().next_back().is_none_or(is_delimiter);
        let right_ok = if let Some(after_period) = right.strip_prefix('.') {
            after_period.chars().next().is_none_or(is_closing_delimiter)
        } else {
            right.chars().next().is_none_or(is_delimiter)
        };
        left_ok && right_ok
    })
}
