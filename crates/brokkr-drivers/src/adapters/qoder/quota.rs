//! Qoder's exhausted allowance (decision 0179): `error_code` 112, or HTTP
//! 403 beside a `pricingUrl`. Qoder then exits 1, so the driver names it.
//!
//! Which surface carries the two was not recorded, so each the harness
//! itself writes is read: a row's own machine fields, the error text of a
//! row that states an error, and stderr. A model's or a tool's text is never
//! read for them. They are only matched: no byte of the error, its URL
//! included, enters the refusal's words.

use super::Observed;
use crate::adapters::refusal::claude_refusal;
use crate::adapters::row::Row;
use crate::{PreSessionRefusal, RefusalClass};

/// The fixed words an exhausted allowance is named by.
pub(super) const EXHAUSTED: &str =
    "quota_exhausted: Qoder refused the turn because the account's credit allowance is exhausted";

const CODE: &str = "112";
const FORBIDDEN: i64 = 403;

/// The typed refusal, in the class that holds a provider at its limit.
pub(super) fn refusal(status: Option<i64>) -> PreSessionRefusal {
    PreSessionRefusal::from_parts(RefusalClass::RateLimit, EXHAUSTED.to_string(), status, None)
}

/// The refusal `row` states, if it states that the allowance is exhausted.
pub(crate) fn exhausted(row: &Row<'_>) -> Option<PreSessionRefusal> {
    let status = status(row);
    let stated = fields_state(row, status) || text_states(row, status);
    stated.then(|| refusal(status))
}

/// The HTTP status `row` or its error object names.
fn status(row: &Row<'_>) -> Option<i64> {
    let paths = [
        "/apiErrorStatus",
        "/status",
        "/statusCode",
        "/error/status",
        "/error/statusCode",
    ];
    paths.iter().find_map(|path| row.count(path))
}

fn fields_state(row: &Row<'_>, status: Option<i64>) -> bool {
    let coded = ["/error_code", "/error/error_code"]
        .iter()
        .any(|path| row.is(path, CODE) || row.count(path) == CODE.parse().ok());
    let priced = row.has("/pricingUrl") || row.has("/error/pricingUrl");
    coded || (priced && status == Some(FORBIDDEN))
}

/// Whether a row that states an error quotes the provider's body in its
/// text. A row that states none is a turn's, and its text is the model's.
fn text_states(row: &Row<'_>, status: Option<i64>) -> bool {
    if claude_refusal(row).is_none() {
        return false;
    }
    let texts = [
        "/error",
        "/error/message",
        "/message",
        "/result",
        "/message/content/0/text",
    ];
    texts
        .iter()
        .filter_map(|path| row.wire_text(path))
        .any(|text| says(text) || (status == Some(FORBIDDEN) && text.contains("pricingUrl")))
}

/// Whether Qoder's stderr says the allowance is exhausted.
pub(super) fn reported(observed: &Observed) -> bool {
    observed.any(says)
}

/// Whether `text` holds the code at its key, however the two are quoted and
/// spaced, or the status beside the URL. The status is a whole token: an id
/// that merely contains its digits states nothing.
fn says(text: &str) -> bool {
    let coded = text.split("error_code").skip(1).any(|rest| {
        let value = rest.trim_start_matches(|c: char| c.is_whitespace() || "\\\"':=".contains(c));
        value
            .strip_prefix(CODE)
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
    });
    let forbidden = || {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| token == "403")
    };
    coded || (text.contains("pricingUrl") && forbidden())
}
