//! Qoder's exhausted allowance named on each surface the harness writes it
//! to, and never read from a turn's own text (decision 0179).

use super::*;

const URL: &str = "https://qoder.invalid/pricing?account=acct-9";
const WORDS: &str =
    "quota_exhausted: Qoder refused the turn because the account's credit allowance is exhausted";

/// What a row of `kind` holding `fields` states of the allowance: nothing,
/// or the status it names.
fn stated(kind: &str, fields: &Value) -> Option<Option<i64>> {
    let mut row = fields.clone();
    row["type"] = json!(kind);
    quota::exhausted(&super::super::Row::new(&row, &[])).map(|refusal| {
        assert_eq!(refusal.class(), RefusalClass::RateLimit, "{row}");
        assert_eq!(refusal.words(), WORDS, "{row}");
        assert_eq!(refusal.retry_after_seconds(), None);
        refusal.status()
    })
}

#[test]
fn an_exhausted_allowance_is_named_from_each_surface_that_states_it() {
    let body = format!(r#"API Error: 403 {{"error_code":"112","pricingUrl":"{URL}"}}"#);
    let priced = format!(r#"Forbidden {{"pricingUrl":"{URL}"}}"#);
    let text = json!({"content": [{"type": "text", "text": body}]});
    for (kind, fields, status) in [
        ("error", json!({"error_code": "112"}), None),
        (
            "error",
            json!({"error_code": 112, "statusCode": 403}),
            Some(403),
        ),
        (
            "result",
            json!({"error": {"error_code": "112", "status": 403}}),
            Some(403),
        ),
        (
            "error",
            json!({"status": 403, "pricingUrl": URL}),
            Some(403),
        ),
        (
            "error",
            json!({"error": {"statusCode": 403, "pricingUrl": URL}}),
            Some(403),
        ),
        ("result", json!({"is_error": true, "result": body}), None),
        ("result", json!({"error": body}), None),
        (
            "result",
            json!({"is_error": true, "error": {"message": body}}),
            None,
        ),
        (
            "result",
            json!({"is_error": true, "apiErrorStatus": 403, "result": priced}),
            Some(403),
        ),
        (
            "assistant",
            json!({"isApiErrorMessage": true, "message": text}),
            None,
        ),
    ] {
        assert_eq!(stated(kind, &fields), Some(status), "{fields}");
    }
}

/// Another code, another status, or the marks in text the model or a tool
/// wrote, is no exhausted allowance.
#[test]
fn nothing_else_is_an_exhausted_allowance() {
    let body = r#"{"error_code":"112","pricingUrl":"u"} 403"#;
    let text = json!({"content": [{"type": "text", "text": body}]});
    let answer = json!({"content": [{"type": "tool_result", "content": body}]});
    for (kind, fields) in [
        ("error", json!({"error_code": "1120"})),
        ("error", json!({"error_code": 113, "status": 403})),
        ("error", json!({"status": 429, "pricingUrl": URL})),
        ("error", json!({"pricingUrl": URL})),
        (
            "result",
            json!({"is_error": true, "apiErrorStatus": 403, "result": "no"}),
        ),
        (
            "result",
            json!({"is_error": true, "apiErrorStatus": 429, "result": "pricingUrl"}),
        ),
        ("result", json!({"is_error": false, "result": body})),
        ("assistant", json!({"message": text})),
        ("user", json!({"message": answer})),
    ] {
        assert_eq!(stated(kind, &fields), None, "{fields}");
    }
}

#[test]
fn stderr_states_it_however_the_code_is_quoted() {
    for said in [
        "error_code: \"112\"",
        "{\\\"error_code\\\": \\\"112\\\"}",
        "error_code=112\n",
        "HTTP 403 pricingUrl",
        "\u{1b}[31merror\u{1b}[0m_code: 112",
    ] {
        let refused = QoderFold::failed(&seen(said), 1).unwrap();
        assert_eq!((refused.words(), refused.status()), (WORDS, None), "{said}");
        assert_eq!(QoderFold::failed(&seen(said), 0), None, "{said}");
    }
    for said in [
        "error_code: 1121",
        "error_code: 12 112",
        "HTTP 403",
        "pricingUrl",
    ] {
        assert_eq!(QoderFold::failed(&seen(said), 1), None, "{said}");
    }
    // Signing in comes first, and a crash that states it is not a bad option.
    for (marker, words) in [(SIGNED_OUT, SIGNED_OUT_WORDS), (CRASHED, WORDS)] {
        let both = format!("{marker} error_code: 112");
        assert_eq!(QoderFold::failed(&seen(&both), 1).unwrap().words(), words);
    }
}

/// The status beside the URL is a whole token, wherever it stands: digits
/// inside a longer number or an id are not a status.
#[test]
fn stderr_states_the_status_only_as_a_whole_token() {
    for (said, exhausted) in [
        ("403 pricingUrl", true),
        ("{\"status\":403,\"pricingUrl\":\"u\"}", true),
        ("request id 8403f failed, then pricingUrl: 403", true),
        ("request id 8403f pricingUrl", false),
        ("request id 8403 pricingUrl", false),
        ("request id 403f pricingUrl", false),
    ] {
        let refused = QoderFold::failed(&seen(said), 1);
        let words = refused.as_ref().map(|refused| refused.words());
        assert_eq!(words, exhausted.then_some(WORDS), "{said}");
    }
}

/// The result row a turn refused for its allowance ends with.
fn refused_row() -> String {
    let body = format!(r#"{{"error_code":"112","pricingUrl":"{URL}"}}"#);
    let row = json!({"type": "result", "is_error": true, "apiErrorStatus": 403, "result": body});
    format!("{row}\n")
}

#[cfg(unix)]
fn run_failing_fast(stdout: &str, stderr: &str) -> Vec<crate::Body> {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_qoder(dir.path(), stdout, stderr, None, 1);
    run(dir.path(), &bin, &["-m", "Fast"])
}

/// Driven: an allowance spent before any work is a typed refusal to start,
/// at init or before it, by a row or by stderr alone, and no byte of the
/// provider's URL leaves the driver in a message.
#[cfg(unix)]
#[test]
fn an_allowance_spent_before_work_refuses_the_start_in_the_limit_class() {
    let stderr = format!("403 {{\"error_code\":\"112\",\"pricingUrl\":\"{URL}\"}}\n");
    let nested = json!({"type": "result", "is_error": true, "error": {"message": stderr}});
    for (stdout, stderr, status) in [
        (format!("{}{}", init(), refused_row()), "", Some(403)),
        (refused_row(), "", Some(403)),
        (format!("{}{nested}\n", init()), "", None),
        (init(), stderr.as_str(), None),
    ] {
        let messages = run_failing_fast(&stdout, stderr);
        let (sent, refusal) = result_of(&messages).unwrap();
        assert_eq!(sent, &crate::ResultStatus::Failed);
        let refusal = refusal.unwrap();
        assert_eq!(refusal.class(), RefusalClass::RateLimit);
        assert_eq!((refusal.words(), refusal.status()), (WORDS, status));
        assert!(!format!("{messages:?}").contains("acct-9"), "{messages:?}");
    }
}

/// Driven: an allowance spent behind a turn already folded names the exit,
/// and what the turn was billed until then is kept.
#[cfg(unix)]
#[test]
fn an_allowance_spent_behind_work_names_the_exit() {
    let work = format!("{}{}", init(), row_of(TOOL_LESS, "assistant"));
    for (stdout, stderr) in [
        (format!("{work}{}", refused_row()), ""),
        (work.clone(), "error_code: \"112\"\n"),
    ] {
        let messages = run_failing_fast(&stdout, stderr);
        let named = format!("agent CLI exited 1: {WORDS}");
        let failed = (&crate::ResultStatus::Failed, Some(named));
        assert_eq!(error_of(&messages), Some(failed));
        let spent = messages.iter().find_map(|body| match body {
            crate::Body::Checkpoint { data, .. } => data.get("total_credits"),
            _ => None,
        });
        assert_eq!(spent, Some(&json!(0.018466066114285713)));
    }
}
