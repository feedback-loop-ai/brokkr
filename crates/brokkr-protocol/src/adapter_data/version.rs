//! Harness version token reading and semantic major-version comparison
//! (#1240; decision 0071 ruling 5).
//!
//! One token reader, one pairwise comparator and one set-aggregation rule live
//! here in pure adapter data so `brokkr-drivers` and `brokkr-cli`'s `brokkr
//! doctor` read the same version token and reach the same verdict without a
//! second copy.

use std::cmp::Ordering;
use std::collections::BTreeSet;

/// Whether `byte` is allowed in a version token: ASCII alphanumeric, `.`, `_`,
/// `+`, or `-`.
fn is_version_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-')
}

/// A harness version as v5 records it: 1–80 ASCII characters,
/// alphanumeric first, then alphanumerics, dots, underscores, plus and
/// hyphen. A version string that does not fit is not recorded, which
/// disables resume rather than recording a version nobody can compare.
pub fn recordable_version(version: &str) -> bool {
    let bytes = version.as_bytes();
    matches!(bytes.first(), Some(first) if first.is_ascii_alphanumeric())
        && bytes.len() <= 80
        && bytes.iter().copied().all(is_version_byte)
}

/// Incremental UTF-8 validator and version-token reader over raw `--version`
/// stdout chunks (#1240; decision 0071 ruling 5).
///
/// Streams arbitrarily long output in bounded memory while producing the exact
/// same result as [`parse_observed_version`] on the complete byte stream:
/// validates UTF-8 across every byte and takes the first version token on
/// the first non-empty line. The OpenCode banner prefix is handled before
/// testing for an ASCII leading digit and matching [`recordable_version`].
#[derive(Debug, Default)]
pub struct ObservedVersionReader {
    /// Trailing incomplete UTF-8 sequence carried across chunk boundaries
    /// (at most 3 bytes; a 4-byte buffer holds any single completed code point).
    carry: [u8; 4],
    carry_len: usize,
    utf8_invalid: bool,
    state: ScanState,
    token_buf: String,
    token_too_long: bool,
    prefix: PrefixState,
    found: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ScanState {
    #[default]
    BeforeLine,
    OnFirstLine,
    Done,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum PrefixState {
    #[default]
    FirstToken,
    AfterOpencode,
    Other,
}

impl ObservedVersionReader {
    /// Create a streaming reader positioned before the first byte of stdout.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the next raw stdout `chunk` into the reader.
    pub fn push(&mut self, mut chunk: &[u8]) {
        if self.utf8_invalid || chunk.is_empty() {
            return;
        }
        self.push_carry(&mut chunk);
        if self.utf8_invalid || chunk.is_empty() {
            return;
        }
        if let Err(err) = std::str::from_utf8(chunk) {
            if err.error_len().is_some() {
                self.utf8_invalid = true;
                return;
            }
        }
        for part in chunk.utf8_chunks() {
            self.scan_str(part.valid());
            let tail = part.invalid();
            if !tail.is_empty() {
                self.carry[..tail.len()].copy_from_slice(tail);
                self.carry_len = tail.len();
            }
        }
    }

    /// Complete the stream and return the observed version token if the entire
    /// stream was valid UTF-8 and its first non-empty line carried a recordable
    /// digit-leading version token.
    pub fn finish(mut self) -> Option<String> {
        if self.utf8_invalid || self.carry_len > 0 {
            return None;
        }
        if self.state == ScanState::OnFirstLine {
            self.commit_token();
        }
        self.found
    }

    fn push_carry(&mut self, chunk: &mut &[u8]) {
        while self.carry_len > 0 && !chunk.is_empty() {
            self.carry[self.carry_len] = chunk[0];
            self.carry_len += 1;
            *chunk = &chunk[1..];
            let buf = self.carry;
            match std::str::from_utf8(&buf[..self.carry_len]) {
                Ok(text) => {
                    self.carry_len = 0;
                    self.scan_str(text);
                }
                Err(err) if err.error_len().is_some() => {
                    self.utf8_invalid = true;
                    return;
                }
                Err(_) => {}
            }
        }
    }

    // The version token, not the banner around it. The installed CLIs put
    // the number in a different place on the line, and the shapes are
    // measured rather than guessed:
    //
    //   codex  --version  →  "codex-cli 0.153.4"
    //   claude --version  →  "2.1.266 (Claude Code)"
    //   dsh    --version  →  "0.1.2-rc.1"
    //   agy    --version  →  "1.5.14"
    //
    // So the rule is the first token of the first non-empty line that
    // BEGINS WITH A DIGIT and fits the record's own grammar. That skips
    // a product name and stops before a parenthesised suffix, and a line
    // with no such token is read as no version at all — which disables
    // resume with `unverified-harness` rather than recording a banner.
    fn scan_str(&mut self, text: &str) {
        for ch in text.chars() {
            match self.state {
                ScanState::Done => return,
                ScanState::BeforeLine if ch.is_whitespace() => {}
                ScanState::BeforeLine => {
                    self.state = ScanState::OnFirstLine;
                    self.push_token_char(ch);
                }
                ScanState::OnFirstLine if ch == '\n' => {
                    self.commit_token();
                    self.state = ScanState::Done;
                    return;
                }
                ScanState::OnFirstLine if ch.is_whitespace() && !self.token_buf.is_empty() => {
                    self.commit_token();
                }
                ScanState::OnFirstLine if ch.is_whitespace() => {}
                ScanState::OnFirstLine => self.push_token_char(ch),
            }
        }
    }

    fn push_token_char(&mut self, ch: char) {
        // Hold one extra byte for OpenCode's display-only `v` prefix so
        // `recordable_version` applies the 80-byte cap after stripping it.
        if self.token_too_long || self.token_buf.len() + ch.len_utf8() > 81 {
            self.token_too_long = true;
        } else {
            self.token_buf.push(ch);
        }
    }

    fn commit_token(&mut self) {
        // OpenCode 2.5.1 prints "opencode v2.5.1": strip a display `v` only
        // from the token that directly follows a leading `opencode` token.
        let token = if self.prefix == PrefixState::AfterOpencode {
            self.token_buf.strip_prefix('v').unwrap_or(&self.token_buf)
        } else {
            &self.token_buf
        };
        if !self.token_too_long
            && token.starts_with(|c: char| c.is_ascii_digit())
            && recordable_version(token)
        {
            self.found = Some(token.to_owned());
            self.state = ScanState::Done;
        }
        self.prefix = match self.prefix {
            PrefixState::FirstToken if self.token_buf == "opencode" => PrefixState::AfterOpencode,
            _ => PrefixState::Other,
        };
        self.token_buf.clear();
        self.token_too_long = false;
    }
}

/// Strictly decode `stdout` from a harness's `--version` probe and read
/// the first version token on the first non-empty line. Shared by every driver
/// and by `brokkr doctor` (decision 0071 ruling 5).
pub fn parse_observed_version(stdout: &[u8]) -> Option<String> {
    let mut reader = ObservedVersionReader::new();
    reader.push(stdout);
    reader.finish()
}

/// How an observed harness version compares with one version an adapter's
/// shape was measured on (#1240).
///
/// Ordered from best to worst (`Same < Compatible < CannotCompare < Incompatible`),
/// so taking the maximum over an adapter's distinct measured versions yields
/// the worst answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum VersionCompatibility {
    /// Equal non-empty version tokens, suffix included.
    Same,
    /// Both tokens are comparable `major.minor.patch` versions with the same
    /// major version (including major `0`), and different full tokens.
    Compatible,
    /// Tokens differ (or are empty) and at least one is not a comparable
    /// `major.minor.patch` version.
    CannotCompare,
    /// Both tokens are comparable `major.minor.patch` versions with different
    /// major versions.
    Incompatible,
}

/// Compare an observed harness version token with one `measured_on.version`
/// from an adapter's declared shape (#1240).
///
/// A version is comparable when it is `major.minor.patch` in ASCII digits,
/// optionally followed by a non-empty `-…` pre-release or `+…` build suffix
/// composed of ASCII alphanumerics, `.`, `_`, `+`, or `-`. The observed side
/// is additionally gated by [`recordable_version`] (80-byte bound, matching
/// [`parse_observed_version`]); the measured side is judged by the comparable
/// grammar alone so well-formed measured versions longer than 80 bytes still
/// compare. Major versions compare as normalized digit strings with no
/// integer-width ceiling, and major `0` follows the same rule as every other
/// major (`0.164.0` and `0.166.0` are [`VersionCompatibility::Compatible`]).
/// Equality is of the whole non-empty token, suffix included. An empty side
/// (`""`, including `compare_harness_version("", "")`) is never comparable
/// and always answers [`VersionCompatibility::CannotCompare`].
pub fn compare_harness_version(observed: &str, measured: &str) -> VersionCompatibility {
    if !observed.is_empty() && observed == measured {
        return VersionCompatibility::Same;
    }
    let observed_major = recordable_version(observed)
        .then(|| comparable_major(observed))
        .flatten();
    match (observed_major, comparable_major(measured)) {
        (Some(observed_major), Some(measured_major)) if observed_major == measured_major => {
            VersionCompatibility::Compatible
        }
        (Some(_), Some(_)) => VersionCompatibility::Incompatible,
        _ => VersionCompatibility::CannotCompare,
    }
}

struct ComparableVersion<'a> {
    major: &'a str,
    minor: &'a str,
    patch: &'a str,
    suffix: &'a str,
}

/// Parse `version` as `major.minor.patch` in ASCII digits, optionally followed
/// by a non-empty `-` or `+` suffix of version characters.
fn parse_comparable(version: &str) -> Option<ComparableVersion<'_>> {
    let (major, rest) = version.split_once('.')?;
    let (minor, rest) = rest.split_once('.')?;
    let patch_end = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (patch, suffix) = rest.split_at(patch_end);
    if !ascii_digits(major) || !ascii_digits(minor) || !ascii_digits(patch) {
        return None;
    }
    if !suffix.is_empty() && !comparable_suffix(suffix) {
        return None;
    }
    Some(ComparableVersion {
        major,
        minor,
        patch,
        suffix,
    })
}

/// Normalized major version digit string of `version` when it is
/// `major.minor.patch` in ASCII digits, optionally followed by a non-empty `-`
/// or `+` suffix of version characters. Leading zeros are stripped (keeping
/// `"0"` for all-zero majors) so any two well-formed versions compare without
/// an integer-width ceiling.
fn comparable_major(version: &str) -> Option<&str> {
    let parsed = parse_comparable(version)?;
    let trimmed = parsed.major.trim_start_matches('0');
    Some(match trimmed.is_empty() {
        true => "0",
        false => trimmed,
    })
}

fn canonical_digits(part: &str) -> bool {
    part == "0" || !part.starts_with('0')
}

fn parse_plain_version(version: &str) -> Option<ComparableVersion<'_>> {
    if !recordable_version(version) {
        return None;
    }
    let parsed = parse_comparable(version)?;
    (parsed.suffix.is_empty()
        && canonical_digits(parsed.major)
        && canonical_digits(parsed.minor)
        && canonical_digits(parsed.patch))
    .then_some(parsed)
}

/// Whether `version` is a plain, canonical `major.minor.patch` version (no
/// leading zeros on multi-digit components, no pre-release or build suffix,
/// within [`recordable_version`]'s 80-byte bound). Used to validate a model's
/// `min_cli_version` floor at adapter load (#1715; proposed decision 0181).
pub fn is_plain_version(version: &str) -> bool {
    parse_plain_version(version).is_some()
}

/// How an observed harness version compares against a model's declared minimum
/// CLI version (`min_cli_version`, #1715).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionFloor {
    /// The observed version meets or exceeds the declared floor.
    Meets,
    /// The observed version is older than the declared floor, including a
    /// pre-release of the floor version itself (`0.177.1-rc.1` < `0.177.1`).
    Older,
    /// Either side is not a comparable version token.
    CannotCompare,
}

fn cmp_digits(left: &str, right: &str) -> Ordering {
    let left = left.trim_start_matches('0');
    let right = right.trim_start_matches('0');
    left.len().cmp(&right.len()).then_with(|| left.cmp(right))
}

/// Compare an observed harness version token against a model's declared
/// `min_cli_version` floor (#1715; proposed decision 0181).
///
/// The observed side is parsed under the same comparable `major.minor.patch`
/// grammar (gated by [`recordable_version`]) as [`compare_harness_version`],
/// and the floor must satisfy [`is_plain_version`]. Numeric components compare
/// as unbounded non-negative integers so `0.174.0 < 0.177.1` and
/// `0.177.1 < 0.1000.0`. When the numeric triple equals the floor, a `-`
/// pre-release suffix is [`VersionFloor::Older`] while a `+` build metadata
/// suffix is [`VersionFloor::Meets`].
pub fn compare_version_floor(observed: &str, floor: &str) -> VersionFloor {
    let Some(obs) = recordable_version(observed)
        .then(|| parse_comparable(observed))
        .flatten()
    else {
        return VersionFloor::CannotCompare;
    };
    let Some(req) = parse_plain_version(floor) else {
        return VersionFloor::CannotCompare;
    };
    match cmp_digits(obs.major, req.major)
        .then_with(|| cmp_digits(obs.minor, req.minor))
        .then_with(|| cmp_digits(obs.patch, req.patch))
    {
        Ordering::Less => VersionFloor::Older,
        Ordering::Greater => VersionFloor::Meets,
        Ordering::Equal if obs.suffix.starts_with('-') => VersionFloor::Older,
        Ordering::Equal => VersionFloor::Meets,
    }
}

fn comparable_suffix(suffix: &str) -> bool {
    suffix.starts_with(['-', '+']) && suffix.len() > 1 && suffix.bytes().all(is_version_byte)
}

fn ascii_digits(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())
}

/// Classify `observed` against every distinct `measured_on.version` in
/// `measured`, taking the worst [`VersionCompatibility`] (#1240; decision 0071
/// ruling 5).
///
/// Returns the aggregated verdict and the distinct measured versions (in sorted
/// `BTreeSet` order) that produced it. When the worst comparison is
/// [`VersionCompatibility::Compatible`] (same semantic major) and `observed`
/// equals at least one measured version, the verdict lowers to
/// [`VersionCompatibility::Same`] with an empty entry list. A different major
/// ([`VersionCompatibility::Incompatible`]) or an incomparable entry
/// ([`VersionCompatibility::CannotCompare`]) anywhere in `measured` is never
/// lowered. An empty `measured` set answers `(VersionCompatibility::Same,
/// Vec::new())`.
pub fn assess_harness_versions<'a>(
    observed: &str,
    measured: impl IntoIterator<Item = &'a str>,
) -> (VersionCompatibility, Vec<&'a str>) {
    let distinct: BTreeSet<&'a str> = measured.into_iter().collect();
    let mut worst = VersionCompatibility::Same;
    let mut any_same = false;
    let mut compared = Vec::with_capacity(distinct.len());
    for version in distinct {
        let outcome = compare_harness_version(observed, version);
        if outcome == VersionCompatibility::Same {
            any_same = true;
        }
        if outcome > worst {
            worst = outcome;
        }
        compared.push((version, outcome));
    }
    if worst == VersionCompatibility::Same
        || (worst == VersionCompatibility::Compatible && any_same)
    {
        return (VersionCompatibility::Same, Vec::new());
    }
    let worst_entries = compared
        .into_iter()
        .filter(|&(_, outcome)| outcome == worst)
        .map(|(version, _)| version)
        .collect();
    (worst, worst_entries)
}

#[cfg(test)]
mod tests;
