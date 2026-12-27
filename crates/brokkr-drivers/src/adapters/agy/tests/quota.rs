//! Antigravity CLI's quota refusal (#1657; decisions 0053 and 0103): a
//! `RESOURCE_EXHAUSTED` / HTTP 429 `AGY_ERROR:` line or a quota `result.error`
//! on exit 3 is classified as [`RefusalClass::RateLimit`] with its parsed
//! `retry_after_seconds` and masked reset time, never as `print_timeout`.

use super::judged::{bound, driven, stream};
use super::resolved::turn_rows;
use super::*;
use fold::quota::{from_stderr, parse_reset_seconds};
use fold::{Failed, Failure, Seen};

/// The live-reported quota refusal shape from #1657: `result.status == ERROR`,
/// `finished_reason == error`, quota message with `Resets in 57h22m16s.`, and
/// `AGY_ERROR:` naming `RESOURCE_EXHAUSTED` / HTTP `429`, exiting 3.
const QUOTA_ERROR: &str = "Individual quota reached. Please upgrade your subscription to increase \
                           your limits. Resets in 57h22m16s.";
const QUOTA_STDERR: &str = r#"error: Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 57h22m16s.
AGY_ERROR: {"short_error":"RESOURCE_EXHAUSTED (code 429): Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 57h22m16s.","status":"RESOURCE_EXHAUSTED","error_code":429,"code_kind":"http","retryable":true}"#;

const QUOTA_SECONDS: u64 = 57 * 3600 + 22 * 60 + 16;

fn error_result(status: &str, error: &str) -> String {
    json!({
        "event": "result",
        "result": {
            "conversation_id": "d5df0a68-31e1-4192-baab-8ba562a47f7a",
            "status": status,
            "response": "",
            "error": error,
            "duration_seconds": 0,
            "num_turns": 0,
            "usage": {"input_tokens": 0, "output_tokens": 0, "thinking_tokens": 0, "cache_read_tokens": 0},
            "finished_reason": "error"
        }
    })
    .to_string()
}

fn quota_result() -> String {
    error_result("ERROR", QUOTA_ERROR)
}

fn fold_with(stdout: &str, stderr: &str, exit: i32, bindings: &[secret::BoundSecret]) -> Verdict {
    let mut fold = AgyFold::new(FLASH, None, &[], bindings);
    let mut hold = cold_hold();
    for line in stdout.lines() {
        let _ = fold.read(line.as_bytes(), &mut Map::new(), &mut hold, &mut |_| {});
    }
    let observed = Observed::of(stderr.as_bytes());
    let signed_out = fold.signed_out() || observed.said(fold::SIGNED_OUT);
    let stderr_quota = (exit != 0)
        .then(|| from_stderr(&observed, bindings))
        .flatten();
    fold.verdict_with(exit, signed_out, stderr_quota)
}

#[test]
fn live_quota_refusal_on_exit_3_is_rate_limit_with_reset_not_print_timeout() {
    let stdout = quota_result();
    let expected = "rate_limit (HTTP 429): agy's result had status ERROR; agy's quota was \
                    reached; resets in 57h22m16s";
    let invocation = driven((&stdout, QUOTA_STDERR, 3), FLASH, &[]).turn.unwrap();
    let refusal = invocation.refusal.expect("pre-session quota refusal");
    assert_eq!(refusal.class(), RefusalClass::RateLimit);
    assert_eq!(refusal.status(), Some(429));
    assert_eq!(refusal.retry_after_seconds(), Some(QUOTA_SECONDS));
    assert_eq!(refusal.words(), expected);
    assert!(!refusal.words().contains("print_timeout"));
    assert!(!refusal.words().contains("upgrade your subscription"));

    // Through the full driver framing, the refusal is attributed to provider "agy".
    let mut world = World::new();
    let bin = fake_agy(&world.seat(), &stdout, QUOTA_STDERR, false, 3);
    let messages = world.run(&bin, &["--model", FLASH], world.input(None), None);
    let (status, refusal) = messages
        .iter()
        .find_map(|body| match body {
            crate::Body::Result {
                status, refusal, ..
            } => Some((*status, refusal.clone())),
            _ => None,
        })
        .expect("result message");
    assert_eq!(status, crate::ResultStatus::Failed);
    let refusal = refusal.expect("attributed refusal");
    assert_eq!(refusal.class(), RefusalClass::RateLimit);
    assert_eq!(refusal.provider(), "agy");
    assert_eq!(refusal.status(), Some(429));
    assert_eq!(refusal.retry_after_seconds(), Some(QUOTA_SECONDS));
    assert_eq!(refusal.words(), expected);
}

#[test]
fn mid_run_quota_refusal_behind_work_reports_rate_limit_not_print_timeout() {
    let init = TOOL_LESS.lines().next().unwrap();
    let done_response = TOOL_LESS.lines().nth(3).unwrap();
    let stdout = stream(&[init, done_response, &quota_result()]);
    assert!(read(&stdout, FLASH).fold.worked());
    let ended = driven((&stdout, QUOTA_STDERR, 3), FLASH, &[])
        .turn
        .map(drop)
        .unwrap_err();
    assert_eq!(
        ended,
        "rate_limit (HTTP 429): agy's result had status ERROR; agy's quota was reached; resets in \
         57h22m16s"
    );
    assert!(!ended.contains("print_timeout"));
}

#[test]
fn quota_refusal_reads_each_surface_and_prefers_result_reset() {
    for (msg, expected_words, expected_secs) in [
        (
            QUOTA_ERROR,
            "rate_limit: agy's result had status ERROR; agy's quota was reached; resets in \
             57h22m16s",
            Some(QUOTA_SECONDS),
        ),
        (
            "Quota exceeded for model. Resets in 15m.",
            "rate_limit: agy's result had status ERROR; agy's quota was reached; resets in 15m",
            Some(900),
        ),
        (
            "RESOURCE_EXHAUSTED: no capacity remaining",
            "rate_limit: agy's result had status ERROR; agy's quota was reached",
            None,
        ),
    ] {
        let Verdict::Refused(refusal) = fold_with(&error_result("ERROR", msg), "", 3, &[]) else {
            panic!("expected quota refusal for {msg}");
        };
        assert_eq!(refusal.class(), RefusalClass::RateLimit, "{msg}");
        assert_eq!(refusal.status(), None, "{msg}");
        assert_eq!(refusal.retry_after_seconds(), expected_secs, "{msg}");
        assert_eq!(refusal.words(), expected_words, "{msg}");
    }

    let cases = [
        (
            r#"AGY_ERROR: {"short_error":"RESOURCE_EXHAUSTED (code 429): Resets in 15m, wait","status":"RESOURCE_EXHAUSTED","error_code":429}"#,
            Some(429),
            Some(900),
            "rate_limit (HTTP 429): agy's quota was reached; resets in 15m",
        ),
        (
            "\x1b[31mAGY_ERROR: {\"status\":\"RESOURCE_EXHAUSTED\",\"error_code\":429,\"short_error\":\"Resets in 45s\"}\x1b[0m",
            Some(429),
            Some(45),
            "rate_limit (HTTP 429): agy's quota was reached; resets in 45s",
        ),
        (
            r#"AGY_ERROR: {"status":"RESOURCE_EXHAUSTED"}"#,
            None,
            None,
            "rate_limit: agy's quota was reached",
        ),
        (
            r#"AGY_ERROR: {"error_code":429}"#,
            Some(429),
            None,
            "rate_limit (HTTP 429): agy's quota was reached",
        ),
    ];
    for (stderr, status, secs, expected) in cases {
        let Verdict::Refused(refusal) = fold_with("", stderr, 3, &[]) else {
            panic!("expected quota refusal for {stderr}");
        };
        assert_eq!(refusal.class(), RefusalClass::RateLimit, "{stderr}");
        assert_eq!(refusal.status(), status, "{stderr}");
        assert_eq!(refusal.retry_after_seconds(), secs, "{stderr}");
        assert_eq!(refusal.words(), expected, "{stderr}");
    }

    let no_reset_stdout = error_result("ERROR", "Individual quota reached.");
    let Verdict::Refused(fallback) = fold_with(&no_reset_stdout, QUOTA_STDERR, 3, &[]) else {
        panic!("expected quota refusal");
    };
    assert_eq!(fallback.status(), Some(429));
    assert_eq!(fallback.retry_after_seconds(), Some(QUOTA_SECONDS));
    assert_eq!(
        fallback.words(),
        "rate_limit (HTTP 429): agy's result had status ERROR; agy's quota was reached; resets in \
         57h22m16s"
    );

    let reset_only_stdout = error_result("ERROR", "Rate limited; resets in 2h.");
    let ellipsized_stderr = r#"AGY_ERROR: {"short_error":"RESOURCE_EXHAUSTED (code 429): ...","status":"RESOURCE_EXHAUSTED","error_code":429}"#;
    let Verdict::Refused(combined) = fold_with(&reset_only_stdout, ellipsized_stderr, 3, &[])
    else {
        panic!("expected combined quota refusal");
    };
    assert_eq!(combined.status(), Some(429));
    assert_eq!(combined.retry_after_seconds(), Some(7200));
    assert_eq!(
        combined.words(),
        "rate_limit (HTTP 429): agy's result had status ERROR; agy's quota was reached; resets in \
         2h"
    );
}

#[test]
fn non_quota_errors_success_faults_and_signed_out_keep_their_precedence() {
    for msg in [
        "400 Model gemini-4-nosuch is not supported for per-user quota requests.",
        "temporary glitch. Resets in 5m.",
    ] {
        let Verdict::Refused(refusal) = fold_with(&error_result("ERROR", msg), "", 3, &[]) else {
            panic!("expected print_timeout for {msg}");
        };
        assert_eq!(refusal.class(), RefusalClass::Other, "{msg}");
        assert!(refusal.words().starts_with("print_timeout:"), "{msg}");
    }

    for stderr in [
        "AGY_ERROR: [\"RESOURCE_EXHAUSTED\", 429]",
        "AGY_ERROR: {not json}",
        PRINT_TIMEOUT_STDERR,
    ] {
        let Verdict::Refused(refusal) = fold_with("", stderr, 3, &[]) else {
            panic!("expected print_timeout for {stderr}");
        };
        assert_eq!(refusal.class(), RefusalClass::Other, "{stderr}");
        assert!(refusal.words().starts_with("print_timeout:"), "{stderr}");
    }

    let (init, step, _) = turn_rows();
    let success_with_err = json!({
        "event": "result",
        "result": {
            "status": "SUCCESS",
            "response": "OK",
            "error": QUOTA_ERROR
        }
    })
    .to_string();
    let stdout = stream(&[init, step, &success_with_err]);
    assert_eq!(
        fold_with(&stdout, QUOTA_STDERR, 0, &[]),
        Verdict::Answer("OK".to_string())
    );

    let Verdict::Refused(signed) = fold_with(SIGNED_OUT, QUOTA_STDERR, 3, &[]) else {
        panic!("expected signed-out refusal");
    };
    assert_eq!(signed.class(), RefusalClass::Other);
    assert!(signed.words().starts_with("not_logged_in:"));

    let unread = r#"{"event":"step_update","step_update":{"state":"DONE"}}"#;
    let faulted = stream(&[init, step, unread, &quota_result()]);
    assert_eq!(
        fold_with(&faulted, QUOTA_STDERR, 3, &[]),
        Verdict::Failed(Failed {
            failure: Failure::Unread(fold::Event::StepUpdate),
            seen: Seen {
                status: Some("ERROR".into()),
                timed_out: false,
            },
        })
    );
}

#[test]
fn quota_reset_time_is_masked_whole_before_bounding_and_status_stands_first() {
    let secret_val = "Zq7W";
    let bindings = [bound("AT", secret_val)];
    let msg = format!("Individual quota reached. Resets in {secret_val}.");
    let Verdict::Refused(refusal) = fold_with(&error_result("ERROR", &msg), "", 3, &bindings)
    else {
        panic!("expected quota refusal");
    };
    assert_eq!(refusal.retry_after_seconds(), None);
    assert_eq!(
        refusal.words(),
        "rate_limit: agy's result had status ERROR; agy's quota was reached; resets in [secret:AT]"
    );
    assert!(!refusal.words().contains(secret_val));

    let filler = "a".repeat(37);
    let tail_msg = format!("Individual quota reached. Resets in {filler}{secret_val}.");
    let Verdict::Refused(tail_refusal) =
        fold_with(&error_result("ERROR", &tail_msg), "", 3, &bindings)
    else {
        panic!("expected quota refusal");
    };
    assert_eq!(
        tail_refusal.words(),
        format!(
            "rate_limit: agy's result had status ERROR; agy's quota was reached; resets in \
             {filler}[se"
        )
    );
    assert!(!tail_refusal.words().contains(&secret_val[..3]));

    let span_secret = "Resets in 57h22m16s";
    let span_bindings = [bound("SPAN", span_secret)];
    let Verdict::Refused(span_refusal) = fold_with(&quota_result(), "", 3, &span_bindings) else {
        panic!("expected quota refusal");
    };
    assert_eq!(span_refusal.retry_after_seconds(), None);
    assert_eq!(
        span_refusal.words(),
        "rate_limit: agy's result had status ERROR; agy's quota was reached"
    );
    assert!(!span_refusal.words().contains("57h22m16s"));

    let long_status = "S".repeat(40);
    let long_reset = "R".repeat(40);
    let msg = format!("Individual quota reached. Resets in {long_reset}.");
    let Verdict::Refused(long_refusal) = fold_with(
        &error_result(&long_status, &msg),
        r#"AGY_ERROR: {"status":"RESOURCE_EXHAUSTED","error_code":429}"#,
        3,
        &[],
    ) else {
        panic!("expected quota refusal");
    };
    let expected = format!(
        "rate_limit (HTTP 429): agy's result had status {long_status}; agy's quota was reached; \
         resets in {long_reset}"
    );
    assert_eq!(long_refusal.words(), expected);
    assert!(long_refusal.words().chars().count() <= crate::REFUSAL_WORDS_LIMIT);
}

#[test]
fn reset_duration_parser_and_clause_delimiters_are_strict() {
    assert_eq!(parse_reset_seconds("57h22m16s"), Some(QUOTA_SECONDS));
    assert_eq!(parse_reset_seconds("1d2h3m4s"), Some(93_784));
    assert_eq!(parse_reset_seconds("1h 30m"), Some(5_400));
    assert_eq!(parse_reset_seconds("45s"), Some(45));

    for invalid in [
        "",
        "   ",
        "0s",
        "0h0m0s",
        "abc",
        "57h22",
        "500ms",
        "2.5s",
        "57h22m16s extra",
        "999999999999999999999s",
        "100000000000000000h",
        "18446744073709551615s 1s",
        "9223372036854775808s",
    ] {
        assert_eq!(parse_reset_seconds(invalid), None, "{invalid:?}");
    }

    for (msg, expected_suffix, expected_secs) in [
        (
            "Individual quota reached. Resets in 2.5s. Try later.",
            "; resets in 2.5s",
            None,
        ),
        (
            "Individual quota reached (resets in 10m)",
            "; resets in 10m",
            Some(600),
        ),
        (
            "Individual quota reached; resets in 30s; upgrade",
            "; resets in 30s",
            Some(30),
        ),
        (
            "Individual quota reached.\nResets in 5m\nextra",
            "; resets in 5m",
            Some(300),
        ),
        ("Individual quota reached. Resets in .", "", None),
    ] {
        let Verdict::Refused(refusal) = fold_with(&error_result("ERROR", msg), "", 3, &[]) else {
            panic!("expected quota refusal for {msg:?}");
        };
        assert_eq!(refusal.retry_after_seconds(), expected_secs, "{msg:?}");
        assert_eq!(
            refusal.words(),
            format!(
                "rate_limit: agy's result had status ERROR; agy's quota was reached{expected_suffix}"
            ),
            "{msg:?}"
        );
    }
}
