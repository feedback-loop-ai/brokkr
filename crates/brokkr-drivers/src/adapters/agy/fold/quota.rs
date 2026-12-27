//! Antigravity CLI's quota refusal (#1657; decisions 0053 and 0103): an
//! `AGY_ERROR:` JSON line on stderr naming `RESOURCE_EXHAUSTED` or HTTP `429`,
//! or a non-success `result` whose `error` states a quota refusal. Agy exits 3
//! on it — the same exit code as its print timeout — so this module classifies
//! it as [`crate::RefusalClass::RateLimit`], parses any stated reset duration
//! into `retry_after_seconds`, and quotes only the reset time masked whole
//! before bounding (`#1200` Z1, K3).

use serde::Deserialize;

use super::super::super::refusal::refusal_reason;
use super::super::super::secret;
use super::super::super::stream_turn::Observed;
use super::wire::{Ending, Status};
use super::{named, Seen};
use crate::{object, PreSessionRefusal};

const AGY_ERROR_PREFIX: &str = "AGY_ERROR:";
const RESOURCE_EXHAUSTED: &str = "RESOURCE_EXHAUSTED";
const TOO_MANY_REQUESTS: i64 = 429;
const RESETS_IN: &str = "resets in ";

/// The fields this module reads from agy's `AGY_ERROR: {...}` stderr line.
#[derive(Deserialize)]
struct AgyError {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    error_code: Option<i64>,
    #[serde(default)]
    short_error: Option<String>,
}

/// A reset time extracted from agy's error text, already masked whole and
/// bounded for the refusal's words, with its parsed positive seconds when it
/// was a compact duration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reset {
    text: String,
    seconds: Option<u64>,
}

/// What a turn's `result.error` or stderr `AGY_ERROR:` stated of a quota
/// refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::adapters::agy) struct QuotaRefusal {
    status: Option<i64>,
    reset: Option<Reset>,
}

/// What the first typed `result` row's `error` carried for quota resolution.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum ResultQuota {
    #[default]
    None,
    /// A reset time from a non-quota error, kept as fallback if stderr's
    /// `AGY_ERROR:` confirms quota without repeating the reset.
    ResetOnly(Reset),
    /// The `result.error` itself stated a quota refusal.
    Quota(QuotaRefusal),
}

/// Read quota and reset facts from the first typed `result` row. A `SUCCESS`
/// result never states a quota refusal.
pub(super) fn from_result(ending: &Ending, bindings: &[secret::BoundSecret]) -> ResultQuota {
    if matches!(ending.status, Status::Success) {
        return ResultQuota::None;
    }
    let Some(error) = ending.error.as_deref() else {
        return ResultQuota::None;
    };
    let reset = extract_reset_masked(error, bindings);
    if is_quota_message(error) {
        return ResultQuota::Quota(QuotaRefusal {
            status: None,
            reset,
        });
    }
    match reset {
        Some(reset) => ResultQuota::ResetOnly(reset),
        None => ResultQuota::None,
    }
}

/// Read a quota refusal from agy's stderr `AGY_ERROR:` JSON line, checking
/// both raw and ANSI-stripped text.
pub(in crate::adapters::agy) fn from_stderr(
    observed: &Observed,
    bindings: &[secret::BoundSecret],
) -> Option<QuotaRefusal> {
    observed.find(|text| {
        text.lines()
            .find_map(|line| read_agy_error_line(line, bindings))
    })
}

fn read_agy_error_line(line: &str, bindings: &[secret::BoundSecret]) -> Option<QuotaRefusal> {
    let payload = line.trim().strip_prefix(AGY_ERROR_PREFIX)?.trim();
    let error: AgyError = object::json(payload, |reader| object::one(reader)).ok()?;
    let status = (error.error_code == Some(TOO_MANY_REQUESTS)).then_some(TOO_MANY_REQUESTS);
    let is_quota = status.is_some() || error.status.as_deref() == Some(RESOURCE_EXHAUSTED);
    if !is_quota {
        return None;
    }
    let reset = error
        .short_error
        .as_deref()
        .and_then(|short| extract_reset_masked(short, bindings));
    Some(QuotaRefusal { status, reset })
}

/// Combine what the `result` row and stderr `AGY_ERROR:` stated: prefers the
/// `result.error`'s reset time (which is un-ellipsized in live output) while
/// carrying HTTP `429` from `AGY_ERROR:`.
pub(super) fn resolve(
    from_result: &ResultQuota,
    from_stderr: Option<QuotaRefusal>,
) -> Option<QuotaRefusal> {
    match (from_result, from_stderr) {
        (ResultQuota::Quota(out), Some(err)) => Some(QuotaRefusal {
            status: err.status,
            reset: out.reset.clone().or(err.reset),
        }),
        (ResultQuota::Quota(out), None) => Some(out.clone()),
        (ResultQuota::ResetOnly(reset), Some(err)) => Some(QuotaRefusal {
            status: err.status,
            reset: err.reset.or_else(|| Some(reset.clone())),
        }),
        (ResultQuota::None, Some(err)) => Some(err),
        (ResultQuota::ResetOnly(_) | ResultQuota::None, None) => None,
    }
}

impl QuotaRefusal {
    /// Build the typed [`PreSessionRefusal`] in [`crate::RefusalClass::RateLimit`],
    /// placing the result's status first and quoting only the masked reset time.
    pub(in crate::adapters::agy) fn into_refusal(self, seen: &Seen) -> PreSessionRefusal {
        let words = match &self.reset {
            Some(reset) => format!("agy's quota was reached; resets in {}", reset.text),
            None => "agy's quota was reached".to_string(),
        };
        let retry_after = self.reset.as_ref().and_then(|reset| reset.seconds);
        refusal_reason("rate_limit", self.status, Some(&seen.around(words)))
            .with_retry_after_seconds(retry_after)
    }
}

fn is_quota_message(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.contains(RESOURCE_EXHAUSTED)
        || lower.contains("quota reached")
        || lower.contains("quota exceeded")
}

/// Mask `raw` whole through `bindings` before extracting the reset clause so a
/// bound secret inside or spanning the clause can never leak in any form, then
/// parse positive whole seconds and bound the quoted text through [`named`].
fn extract_reset_masked(raw: &str, bindings: &[secret::BoundSecret]) -> Option<Reset> {
    let masked = secret::mask_text(raw.as_bytes(), bindings);
    let reset = extract_reset(&masked)?;
    let seconds = parse_reset_seconds(reset);
    let text = named(reset, bindings);
    Some(Reset { text, seconds })
}

fn extract_reset(text: &str) -> Option<&str> {
    let offset = text.to_ascii_lowercase().find(RESETS_IN)?;
    let tail = text[offset + RESETS_IN.len()..].trim_start();
    let end = clause_end(tail);
    let reset = tail[..end].trim();
    (!reset.is_empty()).then_some(reset)
}

fn clause_end(tail: &str) -> usize {
    let bytes = tail.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        let stop = match byte {
            b',' | b';' | b')' | b'\n' | b'\r' => true,
            b'.' => !bytes.get(index + 1).is_some_and(u8::is_ascii_digit),
            _ => false,
        };
        if stop {
            return index;
        }
    }
    tail.len()
}

/// Parse a compact duration such as `57h22m16s`, `15m`, or `45s` into positive
/// whole seconds representable by [`PreSessionRefusal`] (`1..=i64::MAX`).
/// Anything malformed, zero, or out of range yields `None` rather than a guess
/// (decision 0103 ruling 3).
pub(in crate::adapters::agy) fn parse_reset_seconds(text: &str) -> Option<u64> {
    let mut rest = text.trim();
    if rest.is_empty() {
        return None;
    }
    let mut total: u64 = 0;
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let value: u64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let unit_len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        let multiplier = match &rest[..unit_len] {
            "d" => 86_400,
            "h" => 3_600,
            "m" => 60,
            "s" => 1,
            _ => return None,
        };
        total = total.checked_add(value.checked_mul(multiplier)?)?;
        rest = rest[unit_len..].trim_start();
    }
    (1..=i64::MAX as u64).contains(&total).then_some(total)
}
