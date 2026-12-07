//! Harness version token reading and semantic major-version comparison
//! (#1240; decision 0071 ruling 5).
//!
//! One token reader and one comparison rule live here in pure adapter data so
//! `brokkr-drivers`, `brokkr-runtime` and `brokkr-cli`'s `brokkr doctor` read
//! the same version token and reach the same verdict without a second copy.

/// A harness version as v5 records it: 1–80 ASCII characters,
/// alphanumeric first, then alphanumerics, dots, underscores, plus and
/// hyphen. A version string that does not fit is not recorded, which
/// disables resume rather than recording a version nobody can compare.
pub fn recordable_version(version: &str) -> bool {
    let mut characters = version.chars();
    matches!(characters.next(), Some(first) if first.is_ascii_alphanumeric())
        && version.len() <= 80
        && characters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// Strictly decode `stdout` from a harness's `--version` probe and pick the
/// first token of the first non-empty line that begins with an ASCII digit and
/// fits [`recordable_version`]. Shared by every driver and by `brokkr doctor`
/// (decision 0071 ruling 5).
pub fn parse_observed_version(stdout: &[u8]) -> Option<String> {
    // Strictly decoded: output that is not valid UTF-8 is unreadable, and
    // an unreadable answer observes no version even where the bytes also
    // carry one (tasks 5302–5306). A lossy read would substitute and
    // qualify the matching number beside the garbage.
    let text = std::str::from_utf8(stdout).ok()?;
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
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .split_whitespace()
        .find(|token| token.starts_with(|c: char| c.is_ascii_digit()) && recordable_version(token))
        .map(str::to_string)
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
/// optionally followed by a `-…` pre-release or `+…` build suffix fitting
/// [`recordable_version`]. Major `0` follows the same rule as every other
/// major (`0.164.0` and `0.166.0` are [`VersionCompatibility::Compatible`]).
/// Equality is of the whole non-empty token, suffix included; empty strings
/// are never comparable and answer [`VersionCompatibility::CannotCompare`].
pub fn compare_harness_version(observed: &str, measured: &str) -> VersionCompatibility {
    if !observed.is_empty() && observed == measured {
        return VersionCompatibility::Same;
    }
    match (comparable_major(observed), comparable_major(measured)) {
        (Some(observed_major), Some(measured_major)) if observed_major == measured_major => {
            VersionCompatibility::Compatible
        }
        (Some(_), Some(_)) => VersionCompatibility::Incompatible,
        _ => VersionCompatibility::CannotCompare,
    }
}

/// Major version of `version` when it is `major.minor.patch` in ASCII digits,
/// optionally followed by a non-empty `-` or `+` suffix and fitting
/// [`recordable_version`].
fn comparable_major(version: &str) -> Option<u64> {
    if !recordable_version(version) {
        return None;
    }
    let (major, rest) = version.split_once('.')?;
    let (minor, rest) = rest.split_once('.')?;
    let patch_end = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (patch, suffix) = rest.split_at(patch_end);
    if !ascii_digits(major) || !ascii_digits(minor) || !ascii_digits(patch) {
        return None;
    }
    if !suffix.is_empty() && !(suffix.starts_with(['-', '+']) && suffix.len() > 1) {
        return None;
    }
    major.parse::<u64>().ok()
}

fn ascii_digits(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests;
