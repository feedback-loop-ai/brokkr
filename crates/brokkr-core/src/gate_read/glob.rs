//! Closed repository-relative path glob grammar for `gate_read.delta_touches`
//! (base grammar from decision 0109 ruling 10; `[...]` character classes
//! added by proposed decision 0154).
//!
//! Grammar:
//! - Path segments are separated by `/`. Backslashes, NUL bytes, leading `/`,
//!   trailing `/`, empty segments (`//`), and `..` segments are refused.
//! - `**` matches zero or more whole path segments and must occupy an entire
//!   segment (`a**b` and `***` are refused).
//! - `*` matches zero or more characters within one segment (never `/`).
//! - `?` matches any single character within one segment (never `/`).
//! - `[...]` matches one character in the class (or negated with `!` / `^`),
//!   supporting literal characters and `a-z` ranges. Unclosed `[`, empty `[]`,
//!   and reversed ranges (`[z-a]`) are refused.
//! - Matching is case-sensitive and uses linear/polynomial DP (no exponential
//!   backtracking).

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Why a glob pattern in `delta_touches` was refused at compile time.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GlobError {
    #[error("glob pattern must not be empty")]
    Empty,
    #[error("glob pattern must be repository-relative, not absolute")]
    Absolute,
    #[error("glob pattern must not contain '..' path segments")]
    ParentTraversal,
    #[error("glob pattern must use '/' separators without backslashes, NUL bytes, or empty/trailing slashes")]
    InvalidSeparator,
    #[error("'**' must occupy an entire path segment")]
    InvalidGlobstar,
    #[error("unclosed '[' character class in glob pattern")]
    UnclosedClass,
    #[error("empty character class '[]' in glob pattern")]
    EmptyClass,
    #[error("invalid character range '{start}-{end}' in glob pattern")]
    InvalidRange { start: char, end: char },
}

/// A validated repository-relative path glob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DeltaGlob {
    raw: String,
    segments: Vec<Segment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    GlobStar,
    Pattern(Vec<SegToken>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SegToken {
    Literal(char),
    AnyChar,
    AnyRun,
    CharClass {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

impl DeltaGlob {
    /// Parse and validate `pattern`, failing closed on any invalid syntax.
    pub fn parse(pattern: &str) -> Result<Self, GlobError> {
        if pattern.is_empty() {
            return Err(GlobError::Empty);
        }
        if pattern.starts_with('/') {
            return Err(GlobError::Absolute);
        }
        if pattern.contains('\\') || pattern.contains('\0') || pattern.ends_with('/') {
            return Err(GlobError::InvalidSeparator);
        }
        let mut segments = Vec::new();
        for seg in pattern.split('/') {
            segments.push(parse_segment(seg)?);
        }
        Ok(Self {
            raw: pattern.to_string(),
            segments,
        })
    }

    /// The original validated glob string.
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Whether repository-relative `path` matches this glob.
    pub fn matches(&self, path: &str) -> bool {
        // An empty path, a leading or trailing `/` and `//` all split into an
        // empty part, so this one check refuses every one of those shapes.
        let parts: Vec<&str> = path.split('/').collect();
        if parts.iter().any(|part| part.is_empty()) {
            return false;
        }
        match_segments(&self.segments, &parts)
    }
}

impl fmt::Display for DeltaGlob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

impl TryFrom<String> for DeltaGlob {
    type Error = GlobError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<DeltaGlob> for String {
    fn from(glob: DeltaGlob) -> Self {
        glob.raw
    }
}

fn parse_segment(seg: &str) -> Result<Segment, GlobError> {
    if seg.is_empty() {
        return Err(GlobError::InvalidSeparator);
    }
    if seg == ".." {
        return Err(GlobError::ParentTraversal);
    }
    if seg == "**" {
        return Ok(Segment::GlobStar);
    }
    if seg.contains("**") {
        return Err(GlobError::InvalidGlobstar);
    }
    parse_segment_tokens(seg).map(Segment::Pattern)
}

fn parse_segment_tokens(seg: &str) -> Result<Vec<SegToken>, GlobError> {
    let chars: Vec<char> = seg.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                tokens.push(SegToken::AnyRun);
                i += 1;
            }
            '?' => {
                tokens.push(SegToken::AnyChar);
                i += 1;
            }
            '[' => {
                let (token, next) = parse_char_class(&chars, i + 1)?;
                tokens.push(token);
                i = next;
            }
            ch => {
                tokens.push(SegToken::Literal(ch));
                i += 1;
            }
        }
    }
    Ok(tokens)
}

fn parse_char_class(chars: &[char], mut i: usize) -> Result<(SegToken, usize), GlobError> {
    let negated = matches!(chars.get(i), Some('!' | '^'));
    if negated {
        i += 1;
    }
    let mut ranges = Vec::new();
    while i < chars.len() && chars[i] != ']' {
        let start = chars[i];
        if i + 2 < chars.len() && chars[i + 1] == '-' && chars[i + 2] != ']' {
            let end = chars[i + 2];
            if start > end {
                return Err(GlobError::InvalidRange { start, end });
            }
            ranges.push((start, end));
            i += 3;
        } else {
            ranges.push((start, start));
            i += 1;
        }
    }
    if i >= chars.len() {
        return Err(GlobError::UnclosedClass);
    }
    if ranges.is_empty() {
        return Err(GlobError::EmptyClass);
    }
    Ok((SegToken::CharClass { negated, ranges }, i + 1))
}

fn match_segments(pattern: &[Segment], path: &[&str]) -> bool {
    let n = path.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;
    let last = pattern.len() - 1;
    for (idx, seg) in pattern.iter().enumerate() {
        let mut next = vec![false; n + 1];
        match seg {
            // A trailing `**` needs at least one segment (`a/**` does not match
            // `a`). For a lone `**` this arm and the next agree on every
            // non-empty path, and `matches` never passes an empty one.
            Segment::GlobStar if idx == last => {
                let mut seen = false;
                for j in 0..n {
                    seen = seen || dp[j];
                    next[j + 1] = seen;
                }
            }
            Segment::GlobStar => {
                let mut seen = false;
                for j in 0..=n {
                    seen = seen || dp[j];
                    next[j] = seen;
                }
            }
            Segment::Pattern(tokens) => {
                for j in 0..n {
                    if dp[j] && match_tokens(tokens, path[j]) {
                        next[j + 1] = true;
                    }
                }
            }
        }
        dp = next;
    }
    dp[n]
}

fn match_tokens(tokens: &[SegToken], text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;
    for tok in tokens {
        let mut next = vec![false; n + 1];
        step_token(tok, &chars, &dp, &mut next);
        dp = next;
    }
    dp[n]
}

fn step_token(tok: &SegToken, chars: &[char], dp: &[bool], next: &mut [bool]) {
    let n = chars.len();
    match tok {
        SegToken::AnyRun => {
            let mut seen = false;
            for j in 0..=n {
                seen = seen || dp[j];
                next[j] = seen;
            }
        }
        SegToken::AnyChar => {
            for j in 0..n {
                if dp[j] {
                    next[j + 1] = true;
                }
            }
        }
        SegToken::Literal(expected) => {
            for j in 0..n {
                if dp[j] && chars[j] == *expected {
                    next[j + 1] = true;
                }
            }
        }
        SegToken::CharClass { negated, ranges } => {
            for j in 0..n {
                if dp[j] && class_matches(chars[j], *negated, ranges) {
                    next[j + 1] = true;
                }
            }
        }
    }
}

fn class_matches(ch: char, negated: bool, ranges: &[(char, char)]) -> bool {
    let in_range = ranges.iter().any(|&(start, end)| ch >= start && ch <= end);
    in_range != negated
}
