use std::{
    collections::BTreeMap,
    fs,
    io::{BufReader, Cursor},
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::*;
use crate::{
    adapters::{self, step::Step, tests::binding},
    drivers::{
        grok::{
            fold::Fold,
            launch::{Error as LaunchError, Pin, Plan},
        },
        tests::helpers::{launch_ctx, strings},
        Driver, SeatArgv,
    },
};

const MODEL: &str = "grok-4.7";
const SERVED: &str = "grok-4.7-build";
const ID: &str = "01a269e8-ccd3-7001-b2e8-8df58a0f78e7";
const HISTORY: &str = "session-store-l2-colour/chat_history.jsonl";

fn record(name: &str) -> Vec<u8> {
    let evidence =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/evidence/adapters/grok-build-1-0");
    fs::read(evidence.join(name)).unwrap()
}

fn assistant_history_line(model: &str) -> String {
    format!(
        r#"{{"type":"assistant","content":"pong","model_id":"{model}","model_fingerprint":"fp","reasoning_effort":"high"}}"#
    )
}

fn recorded_result_json(name: &str) -> Value {
    let bytes = record(name);
    let line = String::from_utf8(bytes)
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .to_owned();
    serde_json::from_str(&line).unwrap()
}

fn default_pin() -> Pin {
    Pin::read(MODEL, "high").unwrap()
}

fn fold_with(
    pin: Pin,
    feed: impl FnOnce(&mut Fold, &mut dyn FnMut(&crate::adapters::step::Emitted)),
) -> (Fold, Vec<(Step, Value)>) {
    let mut fold = Fold::new(pin);
    let mut emitted = Vec::new();
    let mut collect = |row: &crate::adapters::step::Emitted| {
        emitted.push((row.step, row.row.clone()));
    };
    feed(&mut fold, &mut collect);
    (fold, emitted)
}

fn fold_lines_for(lines: &[&[u8]], pin: Pin) -> (Fold, Vec<(Step, Value)>) {
    fold_with(pin, |fold, collect| {
        for line in lines {
            fold.read(line, collect);
        }
    })
}

fn fold_record_for(name: &str, pin: Pin) -> (Fold, Vec<(Step, Value)>) {
    let bytes = record(name);
    if name.ends_with(".json") {
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        let line = serde_json::to_vec(&json).unwrap();
        fold_lines_for(&[&line], pin)
    } else {
        fold_with(pin, |fold, collect| {
            crate::adapters::stream_turn::read_lines(Cursor::new(&bytes), |line| {
                fold.read(line, collect)
            });
        })
    }
}

fn split_record(name: &str) -> (Vec<Vec<u8>>, Vec<u8>) {
    let raw = record(name);
    let mut lines: Vec<Vec<u8>> = raw
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    let last = lines.pop().unwrap();
    (lines, last)
}

fn fold_str_lines(lines: &[&str], pin: Pin) -> Fold {
    let mut fold = Fold::new(pin);
    for line in lines {
        fold.read(line.as_bytes(), &mut |_| {});
    }
    fold
}

fn assert_malformed_bytes(row: &[u8], last: &[u8], expected_kind: &str) {
    let (fold, _) = fold_lines_for(&[row, last], default_pin());
    assert!(
        matches!(
            fold.finish(0, b"", &[]),
            Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == expected_kind
        ),
        "expected MalformedRow({expected_kind})"
    );
}

fn fold_record(name: &str) -> Fold {
    fold_record_for(name, default_pin()).0
}

fn assert_non_pre_session_exit(label: &str, stderr: &str) {
    let err = Fold::new(default_pin())
        .finish(1, stderr.as_bytes(), &[])
        .err()
        .unwrap();
    assert!(!err.is_pre_session(), "{label}: {err:?}");
    assert!(
        matches!(err, fold::Error::Exit { code: 1, .. }),
        "{label}: {err:?}"
    );
}

#[test]
fn grok_recorded_cold_streams_answer_with_reported_usage() {
    for (name, input, output, cached, thinking) in [
        ("t1.ndjson", 14842, 31, 8832, 30),
        ("l1-cold-toolless.ndjson", 14401, 32, 10112, 31),
    ] {
        let finish = fold_record(name).finish(0, b"", &[]).unwrap();
        assert_eq!(finish.answer, "pong", "{name}");
        let expected = json!({
            "model": SERVED, "transcript": crate::transcript::Transcript::none().value(),
            "input_tokens":input, "output_tokens":output, "cache_read_tokens":cached,
            "reasoning_output_tokens":thinking
        });
        assert_eq!(Value::Object(finish.telemetry(SERVED)), expected, "{name}");
    }
}

#[test]
fn grok_omits_reasoning_above_output() {
    let (prefix, last) = split_record("t1.ndjson");
    let mut result: Value = serde_json::from_slice(&last).unwrap();
    result["usage"]["outputTokens"] = json!(19);
    result["usage"]["reasoningTokens"] = json!(20);
    let changed = serde_json::to_vec(&result).unwrap();
    let mut lines: Vec<&[u8]> = prefix.iter().map(Vec::as_slice).collect();
    lines.push(&changed);
    let finish = fold_lines_for(&lines, default_pin())
        .0
        .finish(0, b"", &[])
        .unwrap();
    let meta = finish.telemetry(SERVED);
    assert_eq!(meta["output_tokens"], 19);
    assert_eq!(meta.get("reasoning_output_tokens"), None);
}

#[test]
fn grok_served_recordings_answer_and_check_model_usage_and_cost() {
    let msg_pin = Pin::read("grok-4.6", "low").unwrap();
    assert!(matches!(
        fold_record_for("l1-served-4.6-messages.ndjson", msg_pin)
            .0
            .finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "system"
    ));

    let (t1_prefix, t1_last) = split_record("t1.ndjson");
    let t1_init: Value = serde_json::from_slice(&t1_prefix[0]).unwrap();
    let t1_res: Value = serde_json::from_slice(&t1_last).unwrap();
    for (name, model, cost) in [
        ("l1-served-default.json", MODEL, 0.018244),
        ("l1-served-4.6.json", "grok-4.6", 0.018248),
        (
            "l1-served-4.7-build-fast.json",
            "grok-4.7-build-fast",
            0.0365,
        ),
        ("l1-served-4.5.json", "grok-4.5", 0.0161876),
    ] {
        let pin = Pin::read(model, "low").unwrap();
        assert!(
            matches!(
                fold_record_for(name, pin).0.finish(0, b"", &[]),
                Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "result"
            ),
            "{name}"
        );
        let recorded: Value = serde_json::from_slice(&record(name)).unwrap();
        let served_keys: Vec<&str> = recorded["modelUsage"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(served_keys, [pin.served], "{name}");
        assert_eq!(recorded["total_cost_usd"], json!(cost), "{name}");

        let mut init = t1_init.clone();
        init["model"] = json!(pin.request);
        init["session_id"] = recorded["session_id"].clone();
        let mut res = t1_res.clone();
        res["session_id"] = recorded["session_id"].clone();
        let init_bytes = serde_json::to_vec(&init).unwrap();
        let res_bytes = serde_json::to_vec(&res).unwrap();
        let finish = fold_lines_for(&[&init_bytes, &res_bytes], pin)
            .0
            .finish(0, b"", &[])
            .unwrap();
        assert_eq!(finish.answer, "pong", "{name}");

        let root = tempfile::tempdir().unwrap();
        let location = history_path(root.path(), &finish.session);
        fs::write(
            location,
            format!("{}\n", assistant_history_line(pin.served)),
        )
        .unwrap();
        finish.verify(root.path(), pin).unwrap();
        let other = Pin::read(
            if pin.served == SERVED {
                "grok-4.5"
            } else {
                MODEL
            },
            "low",
        )
        .unwrap();
        assert!(
            matches!(
                fold_lines_for(&[&init_bytes, &res_bytes], other)
                    .0
                    .finish(0, b"", &[]),
                Err(fold::Error::Session(session::Error::Model { observed, expected }))
                    if observed == pin.request && expected == other.served
            ),
            "{name}"
        );
        assert!(
            matches!(
                finish.verify(root.path(), other),
                Err(fold::Error::Session(session::Error::Model { observed, expected }))
                    if observed == pin.served && expected == other.served
            ),
            "{name}"
        );
    }
}

#[test]
fn grok_tool_and_hook_streams_fold_calls_and_answer_past_denials() {
    for (name, expected_tools, ending) in [
        ("l1-tools-stream-json.ndjson", 4, "hello.txt\n\x60\x60\x60"),
        ("seat-hook-gate.ndjson", 10, "KIWI"),
    ] {
        let (fold, mut tools) = fold_record_for(name, default_pin());
        let finish = fold.finish(0, b"", &[]).unwrap();
        assert!(finish.answer.ends_with(ending), "{name}: {}", finish.answer);
        let answer = finish.emit(&[], &mut |row| tools.push((row.step, row.row.clone())));
        assert!(answer.as_str().unwrap().ends_with(ending));
        assert_eq!(tools.len(), expected_tools + 1);
        assert_eq!(tools.last().unwrap().0, Step::TurnCompleted);
        for (step, row) in &tools {
            if matches!(step, Step::ItemStarted | Step::ItemCompleted) {
                assert_eq!(row["turn"], 1, "{name}: {row}");
                assert_eq!(row.get("tool_use_id"), None, "{name}: {row}");
                assert_eq!(row.get("is_error"), None, "{name}: {row}");
            }
        }
        assert!(
            tools
                .iter()
                .any(|(step, row)| *step == Step::ItemStarted
                    && row["tool"] == "run_terminal_command")
        );
    }
    let (fold, emitted) = fold_record_for("seat-read-edit.ndjson", default_pin());
    let _finish = fold.finish(0, b"", &[]).unwrap();
    let tools: Vec<Value> = emitted
        .into_iter()
        .filter_map(|(step, row)| (step == Step::ItemCompleted).then(|| row["tool"].clone()))
        .collect();
    assert_eq!(
        tools,
        [
            json!("read_file"),
            json!("search_replace"),
            json!("read_file")
        ]
    );
    // Both recordings page their read with `limit`, and the second one's read
    // ends in the error of a deny rule (decision 0172 addendum).
    for name in ["l1-read-outside-default", "l1-read-outside-deny"] {
        let (fold, emitted) = fold_record_for(&format!("{name}.ndjson"), default_pin());
        fold.finish(0, b"", &[])
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(emitted.len(), 2, "{name}");
        assert_eq!(emitted[1].1["tool"], "read_file", "{name}");
    }
}

#[test]
fn grok_incomplete_recorded_turns_are_refused_even_on_exit_zero() {
    let fold = fold_record("l1-perm-default.ndjson");
    assert!(
        matches!(fold.finish(0, b"", &[]), Err(fold::Error::Unfinished(last)) if last == "tool_call/completed")
    );
    let stopped_at_max_turns = |fold: Fold| {
        assert!(fold.worked());
        matches!(
            fold.finish(1, &record("l1-max-turns-1.stderr"), &[]),
            Err(fold::Error::Exit { code: 1, last, first_line })
                if last == "tool_call/completed" && first_line == "Error: max turns reached"
        )
    };
    // l1-max-turns-1 omits stdout on its empty ls, which is a completed call.
    assert!(stopped_at_max_turns(fold_record("l1-max-turns-1.ndjson")));
    // P4: a seat-shaped turn cut right after a completed shell call exits post-session with stderr.
    let seat_cut = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let seat_prefix: Vec<&[u8]> = seat_cut.lines().take(12).map(str::as_bytes).collect();
    let (cut_fold, _) = fold_lines_for(&seat_prefix, default_pin());
    assert!(stopped_at_max_turns(cut_fold));
    let fold = fold_record("l1-perm-default-json.json");
    assert!(
        matches!(fold.finish(0, b"", &[]), Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "result")
    );
    let mut err_res = recorded_result_json("t1.ndjson");
    err_res["subtype"] = json!("error");
    err_res["is_error"] = json!(true);
    let err_bytes = serde_json::to_vec(&err_res).unwrap();
    let (fold, _) = fold_lines_for(&[&err_bytes], default_pin());
    assert!(
        matches!(fold.finish(0, b"", &[]), Err(fold::Error::Unfinished(last)) if last == "result/error")
    );
}

#[test]
fn grok_success_requires_the_last_machine_row_and_a_false_error_flag() {
    let base = recorded_result_json("t1.ndjson");
    for (field, val) in [("subtype", json!("error")), ("is_error", json!(true))] {
        let mut row = base.clone();
        row[field] = val;
        let mut fold = fold_record("t1.ndjson");
        fold.read(&serde_json::to_vec(&row).unwrap(), &mut |_| {});
        assert!(
            matches!(fold.finish(0, b"", &[]), Err(fold::Error::Unfinished(_))),
            "{row}"
        );
    }
    for missing in ["is_error", "subtype", "result"] {
        let mut row = base.clone();
        row.as_object_mut().unwrap().remove(missing);
        let mut fold = Fold::new(default_pin());
        fold.read(&serde_json::to_vec(&row).unwrap(), &mut |_| {});
        assert!(
            matches!(fold.finish(0, b"", &[]), Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "result"),
            "missing {missing}"
        );
    }
    assert!(matches!(
        Fold::new(default_pin()).finish(0, b"", &[]),
        Err(fold::Error::Unfinished(last)) if last == "no row"
    ));
}

const PROVIDER_STATUS_CASES: [(i64, crate::RefusalClass); 4] = [
    (403, crate::RefusalClass::Other),
    (429, crate::RefusalClass::RateLimit),
    (500, crate::RefusalClass::Other),
    (401, crate::RefusalClass::Other),
];

#[test]
fn grok_recorded_launch_errors_and_provider_403_are_refused() {
    for (label, code, excerpt) in [
        ("l1-err-bad-flag", 2, "unexpected argument"),
        ("l1-err-bad-format", 2, "invalid value"),
        ("l1-err-corrupt-credential", 1, "Not signed in"),
        ("l1-err-no-credential", 1, "Not signed in"),
        ("l1-err-unknown-model", 1, "unknown model id"),
    ] {
        let fold = fold_record(&format!("{label}.ndjson"));
        let stderr = record(&format!("{label}.stderr"));
        let err = fold.finish(code, &stderr, &[]).err().unwrap();
        assert!(err.is_pre_session(), "{label}: {err:?}");
        assert!(
            matches!(err,
            fold::Error::LaunchRefusal { code: actual, first_line, .. }
                if actual == code && first_line.contains(excerpt) && !first_line.contains("{not json")),
            "{label}"
        );
    }
    let json_err = fold_record("l1-err-unknown-model-json.ndjson")
        .finish(1, &record("l1-err-unknown-model-json.stderr"), &[])
        .err()
        .unwrap();
    assert!(json_err.is_pre_session(), "{json_err:?}");
    assert!(matches!(
        json_err,
        fold::Error::Provider { status: None, first_line, .. } if first_line.contains("unknown model id")
    ));
    let bare = Fold::new(default_pin()).finish(2, b"", &[]).err().unwrap();
    assert!(!bare.is_pre_session());
    assert!(matches!(bare, fold::Error::Exit { first_line, .. } if first_line == "no stderr"));
    let label = "ctx-extraction-prompt-refused-403";
    let recorded_ndjson = String::from_utf8(record(&format!("{label}.ndjson"))).unwrap();
    let recorded_stderr = String::from_utf8(record(&format!("{label}.stderr"))).unwrap();
    for (status, expected_class) in PROVIDER_STATUS_CASES {
        let code = status.to_string();
        let ndjson = recorded_ndjson.replace("403", &code);
        let stderr = recorded_stderr.replace("403", &code);
        let mut fold = Fold::new(default_pin());
        for line in ndjson.lines() {
            fold.read(line.as_bytes(), &mut |_| {});
        }
        let error = fold.finish(1, stderr.as_bytes(), &[]).err().unwrap();
        assert!(
            matches!(error, fold::Error::Provider { status: Some(actual), .. } if actual == status),
            "{status}: {error:?}"
        );
        let refusal = refused(error, 1, &[]).refusal.unwrap();
        assert_eq!(refusal.class(), expected_class, "{status}");
        assert_eq!(refusal.status(), Some(status), "{status}");
        assert!(
            refusal
                .words()
                .contains("grok provider refusal (last row: error):")
                && refusal.words().contains(&format!("status {status}")),
            "{}",
            refusal.words()
        );
    }
}

#[test]
fn grok_stderr_provider_status_matches_only_recorded_envelope() {
    let recorded_stderr =
        String::from_utf8(record("ctx-extraction-prompt-refused-403.stderr")).unwrap();
    for (status, expected_class) in PROVIDER_STATUS_CASES {
        let stderr_only = recorded_stderr.replace("403", &status.to_string());
        let err = Fold::new(default_pin())
            .finish(1, stderr_only.as_bytes(), &[])
            .err()
            .unwrap();
        let r = refused(err, 1, &[]).refusal.unwrap();
        assert_eq!((r.class(), r.status()), (expected_class, Some(status)));
    }

    let plain_internal = fold_str_lines(
        &[r#"{"type":"error","message":"Internal error: plain text","cwd":"/tmp"}"#],
        default_pin(),
    )
    .finish(1, b"", &[])
    .err()
    .unwrap();
    assert!(matches!(
        plain_internal,
        fold::Error::Provider { status: None, .. }
    ));

    let later_line_envelope = format!("warning: preamble\n{recorded_stderr}");
    for (label, raw) in [
        ("panic status 500", "thread 'main' panicked at 'status 500'\n"),
        ("warning http_status", "warning: config: retry {\"http_status\": 503}\n"),
        ("warning API error", "warning: help mentions API error (status 429)\n"),
        ("bare json", "{\"http_status\": 503, \"message\": \"oops\"}\n"),
        ("one-line envelope", "Error: Internal error: {\"http_status\": 503, \"message\": \"oops\"}\n"),
        ("blank message", "Error: Internal error: {\n  \"http_status\": 503,\n  \"message\": \"   \"\n}\n"),
        ("status 200", "Error: Internal error: {\n  \"http_status\": 200,\n  \"message\": \"ok\"\n}\n"),
        ("trailing text", "Error: Internal error: {\n  \"http_status\": 503,\n  \"message\": \"oops\"\n}\nextra\n"),
        ("malformed json", "Error: Internal error: {\n  \"http_status\": 503\n"),
        ("later line envelope", later_line_envelope.as_str()),
    ] {
        assert_non_pre_session_exit(label, raw);
    }
}

#[test]
fn grok_result_error_rows_yield_no_status_and_answered_rows_mark_work() {
    let mut stream_zero = recorded_result_json("t1.ndjson");
    stream_zero["usage"]["outputTokens"] = json!(0);

    let mut success_empty = stream_zero.clone();
    success_empty["result"] = json!("");

    let mut err_with_text = stream_zero.clone();
    err_with_text["subtype"] = json!("error");
    err_with_text["is_error"] = json!(true);
    err_with_text["result"] = json!("API error (status 429): rate limit exceeded");

    let mut err_with_tokens = stream_zero.clone();
    err_with_tokens["subtype"] = json!("error");
    err_with_tokens["is_error"] = json!(true);
    err_with_tokens["result"] = json!("");
    err_with_tokens["usage"]["outputTokens"] = json!(4);

    let mut err_unworked = stream_zero.clone();
    err_unworked["subtype"] = json!("error");
    err_unworked["is_error"] = json!(true);
    err_unworked["result"] = json!("");

    for (row, expected_worked) in [
        (success_empty, true),
        (err_with_text, true),
        (err_with_tokens, true),
        (err_unworked, false),
    ] {
        let encoded = serde_json::to_string(&row).unwrap();
        let mut fold = Fold::new(default_pin());
        fold.read(encoded.as_bytes(), &mut |_| {});
        assert_eq!(fold.worked(), expected_worked, "{encoded}");
        if row["subtype"] == "error" {
            assert!(matches!(
                fold.finish(0, b"", &[]),
                Err(fold::Error::Unfinished(last)) if last == "result/error"
            ));
        }
    }

    let (t1_prefix, _) = split_record("t1.ndjson");
    let mut late_fold = Fold::new(default_pin());
    late_fold.read(&t1_prefix[0], &mut |_| {});
    late_fold.read(
        br#"{"type":"error","message":"","cwd":"/tmp"}"#,
        &mut |_| {},
    );
    late_fold.read(&t1_prefix[2], &mut |_| {});
    let mut stopped = stream_zero;
    stopped["subtype"] = json!("error");
    stopped["is_error"] = json!(true);
    stopped["result"] = json!("stopped");
    late_fold.read(&serde_json::to_vec(&stopped).unwrap(), &mut |_| {});
    assert!(matches!(
        late_fold.finish(0, b"", &[]),
        Err(fold::Error::Unfinished(last)) if last == "result/error"
    ));
}

#[test]
fn grok_refusal_masks_bound_bytes_and_strips_ansi_before_truncating() {
    let store = tempfile::NamedTempFile::new().unwrap();
    fs::write(store.path(), "TEST_CREDENTIAL=live-example-secret\n").unwrap();
    let bindings = secret::resolve_bindings(store.path(), &["TEST_CREDENTIAL".into()]).unwrap();
    let stderr = b"\x1b[31mlive-example-secret\x1b[0m\nsecond line";
    let error = Fold::new(default_pin())
        .finish(2, stderr, &bindings)
        .err()
        .unwrap();
    let invocation = refused(error, 2, &bindings);
    assert_eq!(invocation.exit_code, 2);
    assert_eq!(invocation.answer, None);
    assert_eq!(
        invocation.refusal.unwrap().words(),
        "grok launch exited 2 (last row: no row): [secret:TEST_CREDENTIAL]"
    );
}

fn history_path(home: &Path, id: &str) -> PathBuf {
    let path = home.join(".grok/sessions/encoded-workspace").join(id);
    fs::create_dir_all(&path).unwrap();
    path.join("chat_history.jsonl")
}

#[test]
fn grok_session_history_must_name_the_served_model_on_every_assistant_item() {
    // F5: level 3 history carrying search_tool/use_tool without matching stream calls refuses.
    let tools_history = record("session-store-iso-08-09-10/chat_history.jsonl");
    assert!(matches!(
        session::check_history(Cursor::new(&tools_history), SERVED, &BTreeMap::new()),
        Err(session::Error::History(_))
    ));
    let bytes = record(HISTORY);
    assert!(matches!(
        session::check_history(Cursor::new(&bytes), SERVED, &BTreeMap::new()),
        Ok(())
    ));
    assert!(matches!(
        session::check_history(Cursor::new(&bytes), "grok-4.5-build", &BTreeMap::new()),
        Err(session::Error::Model { observed, expected: "grok-4.5-build" }) if observed == SERVED
    ));
    let dir = tempfile::tempdir().unwrap();
    let pin = Pin::read(MODEL, "high").unwrap();
    let parsed = fold_record("t1.ndjson").finish(0, b"", &[]).unwrap();
    let path = history_path(dir.path(), &parsed.session);
    fs::write(&path, &bytes).unwrap();
    parsed.verify(dir.path(), pin).unwrap();
    let alias = dir.path().join("home-alias");
    std::os::unix::fs::symlink(dir.path(), &alias).unwrap();
    parsed.verify(&alias, pin).unwrap();
    fs::write(dir.path().join(".grok/sessions/session_search.sqlite"), "").unwrap();
    parsed.verify(dir.path(), pin).unwrap();
    let mut mixed = bytes;
    mixed.extend(format!("{}\n", assistant_history_line("substitute")).as_bytes());
    fs::write(&path, mixed).unwrap();
    assert!(matches!(parsed.verify(dir.path(), pin),
        Err(fold::Error::Session(session::Error::Model { observed, expected })) if observed == "substitute" && expected == SERVED));
    fs::remove_file(&path).unwrap();
    assert!(matches!(parsed.verify(dir.path(), pin),
        Err(fold::Error::Session(session::Error::History(error))) if error.kind() == io::ErrorKind::NotFound));
}

#[test]
fn grok_session_history_refuses_unreadable_missing_and_redirected_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let path = history_path(dir.path(), ID);
    fs::write(&path, "{\"type\":\"assistant\"}\n").unwrap();
    assert!(
        matches!(session::verify(dir.path(), ID, SERVED, &BTreeMap::new()), Err(session::Error::History(error)) if error.kind() == io::ErrorKind::Other)
    );
    fs::write(
        &path,
        r#"{"type":"user","content":[{"type":"text","text":"ping"}]}"#.to_owned() + "\n",
    )
    .unwrap();
    assert!(matches!(
        session::verify(dir.path(), ID, SERVED, &BTreeMap::new()),
        Err(session::Error::MissingModel)
    ));
    assert!(matches!(
        session::verify(dir.path(), "../other", SERVED, &BTreeMap::new()),
        Err(session::Error::Session)
    ));
    assert!(
        matches!(session::check_history(Cursor::new(b"\xff\n"), SERVED, &BTreeMap::new()),
        Err(session::Error::History(error)) if error.kind() == io::ErrorKind::InvalidData)
    );
    for row in [
        br#"["assistant","grok-4.7-build"]"#.as_slice(),
        br#"{"type":"assistant","model_id":"grok-4.7-build","unexpected":true}"#,
        br#"{"type":"unknown","content":"ignored"}"#,
    ] {
        let lines = [
            row,
            b"\n",
            br#"{"type":"assistant","model_id":"grok-4.7-build"}"#,
        ]
        .concat();
        assert!(matches!(
            session::check_history(Cursor::new(&lines), SERVED, &BTreeMap::new()),
            Err(session::Error::History(error)) if error.kind() == io::ErrorKind::Other
        ));
    }
    let fake = dir.path().join("elsewhere");
    fs::rename(&path, &fake).unwrap();
    std::os::unix::fs::symlink(&fake, path).unwrap();
    assert!(
        matches!(session::verify(dir.path(), ID, SERVED, &BTreeMap::new()), Err(session::Error::History(error)) if error.kind() == io::ErrorKind::Other)
    );
    assert!(matches!(
        session::check_history(
            BufReader::new(fs::File::open(fake).unwrap()),
            SERVED,
            &BTreeMap::new()
        ),
        Err(session::Error::MissingModel)
    ));
}

struct LaunchFixture {
    root: tempfile::TempDir,
    workdir: PathBuf,
    operator: PathBuf,
}

impl LaunchFixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let workdir = root.path().join("workdir");
        let operator = root.path().join("operator");
        fs::create_dir(&workdir).unwrap();
        fs::create_dir_all(operator.join(".grok")).unwrap();
        fs::write(operator.join(".grok/auth.json"), "{}").unwrap();
        Self {
            root,
            workdir,
            operator,
        }
    }

    fn pin_seat() -> SeatArgv {
        SeatArgv::parse_for(
            AdapterKind::Grok,
            &strings(&["-m", MODEL, "--reasoning-effort", "high"]),
        )
    }

    fn stage(&self, args: &[&str], executable: &Path) -> Result<Plan, LaunchError> {
        let args = SeatArgv::parse_for(AdapterKind::Grok, &strings(args));
        let input = json!({"scratch_dir": self.root.path().join("scratch")});
        let ctx = launch_ctx("fake-grok", &args, self.workdir.to_str().unwrap(), &input);
        Plan::stage(&ctx, Some(self.operator.as_os_str()), executable)
    }
}

#[test]
fn grok_launch_goldens_pin_argv_environment_and_hook() {
    let fixture = LaunchFixture::new();
    let binary = Path::new("/engine/brokkr");
    for (grants, rules) in [
        (true, Some("# rules\nKeep this text.\n")),
        (false, Some("- markdown list rule\n")),
        (false, None),
    ] {
        let mut args = vec!["-m", MODEL, "--reasoning-effort", "high"];
        match rules {
            Some(text) => fs::write(fixture.workdir.join("AGENTS.md"), text).unwrap(),
            None => fs::remove_file(fixture.workdir.join("AGENTS.md")).unwrap(),
        }
        if grants {
            args.extend(["--allow-bash", "cargo,gh pr view"]);
        }
        let plan = fixture.stage(&args, binary).unwrap();
        assert_launch(&plan, rules, grants, &fixture);
    }
}

fn assert_launch(plan: &Plan, rules: Option<&str>, grants: bool, fixture: &LaunchFixture) {
    let home = &plan.home;
    let prompt = home.with_file_name("prompt");
    let mut expected = strings(&[
        "fake-grok",
        "--prompt-file",
        prompt.to_str().unwrap(),
        "--output-format",
        "stream-json",
        "--cwd",
        plan.directory.to_str().unwrap(),
        "-m",
        MODEL,
        "--reasoning-effort",
        "high",
        "--always-approve",
        "--no-memory",
        "--no-subagents",
        "--disable-web-search",
    ]);
    if let Some(text) = rules {
        expected.push(format!("--rules={text}"));
    }
    assert_eq!(plan.argv, expected);
    assert_eq!(fs::read_to_string(prompt).unwrap(), "hi");
    assert_eq!(
        fs::read_link(home.join(".grok/auth.json")).unwrap(),
        fixture
            .operator
            .join(".grok/auth.json")
            .canonicalize()
            .unwrap()
    );
    let tail = if grants { " 'cargo' 'gh pr view'" } else { "" };
    assert_eq!(fs::read_to_string(home.join(".grok/config.toml")).unwrap(), format!(
        "[[hooks.PreToolUse]]\nhooks = [{{type = \"command\", command = \"'/engine/brokkr' 'driver' 'grok' '--' '--gate'{tail}\", timeout = 10, failClosed = true}}]\n"
    ));
    assert_environment(plan);
}

fn assert_environment(plan: &Plan) {
    let home = &plan.home;
    let expected = [
        ("DISABLE_ERROR_REPORTING", "1"),
        ("DISABLE_TELEMETRY", "1"),
        ("GROK_CLAUDE_AGENTS_ENABLED", "0"),
        ("GROK_CLAUDE_HOOKS_ENABLED", "0"),
        ("GROK_CLAUDE_MCPS_ENABLED", "0"),
        ("GROK_CLAUDE_RULES_ENABLED", "0"),
        ("GROK_CLAUDE_SESSIONS_ENABLED", "0"),
        ("GROK_CLAUDE_SKILLS_ENABLED", "0"),
        ("GROK_CODEX_AGENTS_ENABLED", "0"),
        ("GROK_CODEX_HOOKS_ENABLED", "0"),
        ("GROK_CODEX_MCPS_ENABLED", "0"),
        ("GROK_CODEX_RULES_ENABLED", "0"),
        ("GROK_CODEX_SESSIONS_ENABLED", "0"),
        ("GROK_CODEX_SKILLS_ENABLED", "0"),
        ("GROK_CURSOR_AGENTS_ENABLED", "0"),
        ("GROK_CURSOR_HOOKS_ENABLED", "0"),
        ("GROK_CURSOR_MCPS_ENABLED", "0"),
        ("GROK_CURSOR_RULES_ENABLED", "0"),
        ("GROK_CURSOR_SESSIONS_ENABLED", "0"),
        ("GROK_CURSOR_SKILLS_ENABLED", "0"),
        ("GROK_DISABLE_AUTOUPDATER", "1"),
        ("GROK_TELEMETRY_ENABLED", "0"),
        ("GROK_TELEMETRY_TRACE_UPLOAD", "0"),
        ("HOME", home.to_str().unwrap()),
        ("LANG", "C.UTF-8"),
        ("PATH", "/usr/bin:/bin"),
    ];
    assert_eq!(plan.env.len(), expected.len() + 1);
    for (name, expected) in expected {
        assert_eq!(plan.env[name], expected, "{name}");
    }
    assert_eq!(plan.env["TMPDIR"], home.with_file_name("tmp").as_os_str());
}

#[test]
fn grok_refuses_unknown_pins_and_efforts_before_launch() {
    let fixture = LaunchFixture::new();
    let exe = Path::new("/engine/brokkr");
    for (model, effort) in [("grok-4.5", "xhigh"), (MODEL, "max")] {
        assert!(matches!(
            fixture.stage(&["-m", model, "--reasoning-effort", effort], exe),
            Err(LaunchError::Effort { model: pin, effort: observed }) if pin == model && observed == effort
        ));
    }
    assert!(
        matches!(fixture.stage(&["-m","other","--reasoning-effort","low"], exe),
        Err(LaunchError::Model(model)) if model == "other")
    );
    assert!(matches!(
        fixture.stage(&["-m", MODEL], exe),
        Err(LaunchError::MissingPins)
    ));
    for effort in ["low", "medium", "high", "xhigh"] {
        assert_eq!(Pin::read(MODEL, effort).unwrap().served, SERVED);
    }
}

#[test]
fn grok_launch_refuses_unapproved_options_and_unsafe_rules_or_missing_auth() {
    let fixture = LaunchFixture::new();
    let exe = Path::new("/engine/brokkr");
    let pins = ["-m", MODEL, "--reasoning-effort", "high"];
    let mut args = pins.to_vec();
    args.push("--trust");
    assert!(matches!(
        fixture.stage(&args, exe),
        Err(LaunchError::Arguments)
    ));
    let mut args = pins.to_vec();
    args.extend(["--allow-bash", "gh pr view,"]);
    assert!(
        matches!(fixture.stage(&args, exe), Err(LaunchError::Grant(grant)) if grant.is_empty())
    );
    assert!(matches!(
        fixture.stage(&pins, Path::new("brokkr")),
        Err(LaunchError::Executable)
    ));
    let rules = fixture.workdir.join("AGENTS.md");
    fs::write(&rules, vec![b'a'; 65_536]).unwrap();
    assert_eq!(
        fixture
            .stage(&pins, exe)
            .unwrap()
            .argv
            .last()
            .unwrap()
            .len(),
        "--rules=".len() + 65_536
    );
    fs::write(&rules, vec![b'a'; 65_537]).unwrap();
    assert!(matches!(
        fixture.stage(&pins, exe),
        Err(LaunchError::RulesTooLong)
    ));
    fs::write(&rules, b"\0").unwrap();
    assert!(matches!(
        fixture.stage(&pins, exe),
        Err(LaunchError::RulesNul)
    ));
    fs::remove_file(&rules).unwrap();
    let auth = fixture.operator.join(".grok/auth.json");
    std::os::unix::fs::symlink(&auth, &rules).unwrap();
    assert!(
        matches!(fixture.stage(&pins, exe), Err(LaunchError::Rules(error)) if error.raw_os_error() == Some(libc::ELOOP))
    );
    fs::remove_file(rules).unwrap();
    fs::remove_file(auth).unwrap();
    assert!(matches!(
        fixture.stage(&pins, exe),
        Err(LaunchError::Credential)
    ));
}

#[test]
fn grok_dispatch_is_cold_only_and_does_not_use_the_generic_argv_rebuilder() {
    let driver = Driver::of(AdapterKind::Grok);
    assert_eq!(driver, Driver::Grok(GrokDriver));
    assert!(serve_grok_gate(AdapterKind::Claude, &["--gate".into()]).is_none());
    let seat = LaunchFixture::pin_seat();
    let input = json!({"hands":"boxed"});
    let mut ctx = launch_ctx("fake-grok", &seat, "", &input);
    assert!(matches!(launch::admit(&ctx), Err(LaunchError::Hands)));
    ctx.session = Some(ID);
    assert!(matches!(launch::admit(&ctx), Err(LaunchError::Resume)));
    assert!(matches!(
        GrokDriver.plan_launch(&ctx, false),
        Err(DriverError::MaskedGrok(_))
    ));
    let fixture = LaunchFixture::new();
    let plan = fixture
        .stage(
            &["-m", MODEL, "--reasoning-effort", "high"],
            Path::new("/engine/brokkr"),
        )
        .unwrap();
    let interrupted = crate::adapters::stream_turn::Turn {
        exit_code: 0,
        clean: true,
        unread: true,
        captured: crate::adapters::stderr::CapturedStderr::for_test(
            crate::adapters::spawn::StderrEnd::Eof,
        ),
    };
    assert!(matches!(
        finish(fold_record("t1.ndjson"), &plan, &interrupted, &[]),
        Err(fold::Error::Unreadable)
    ));
    let composed = crate::native_controls::Composed {
        extra: Vec::new(),
        managed: Vec::new(),
    };
    assert!(matches!(
        adapters::serving_command(
            crate::adapter_data::ServingShape::Grok,
            &Default::default(),
            &composed,
            None
        ),
        Err(crate::native_controls::RebuildRefusal::UnmodelledGrok)
    ));
}

#[test]
fn grok_fold_refuses_completed_unadmitted_tool_using_gate_table() {
    let pin = Pin::read(MODEL, "high").unwrap();
    let (fold, emitted) = fold_record_for("seat-hook-gate.ndjson", pin);
    let finished = fold.finish(0, b"", &[]).unwrap();
    assert_eq!(finished.telemetry(SERVED)["model"], json!(SERVED));
    assert_eq!(
        emitted
            .iter()
            .filter(|(step, _)| *step == Step::ItemCompleted)
            .count(),
        5
    );
    assert!(emitted.iter().all(|(step, row)| {
        if matches!(step, Step::ItemStarted | Step::ItemCompleted) {
            row["turn"] == 1 && row.get("is_error").is_none() && row.get("tool_use_id").is_none()
        } else {
            true
        }
    }));

    assert!(matches!(
        fold_record("l1-perm-plan.ndjson").finish(0, b"", &[]),
        Err(fold::Error::UnadmittedTool(tool)) if tool == "exit_plan_mode"
    ));
    let plan = String::from_utf8(record("l1-perm-plan.ndjson")).unwrap();
    let plan_start = plan
        .lines()
        .find(|line| line.contains("\"exit_plan_mode\"") && line.contains("\"started\""))
        .unwrap();
    let plan_completed = plan
        .lines()
        .find(|line| line.contains("\"exit_plan_mode\"") && line.contains("\"completed\""))
        .unwrap();
    let plan_result = plan.lines().last().unwrap();
    for row in [plan_start, plan_completed] {
        assert!(matches!(
            fold_str_lines(&[row, plan_result], pin).finish(0, b"", &[]),
            Err(fold::Error::UnadmittedTool(tool)) if tool == "exit_plan_mode"
        ));
    }

    let (_, last) = split_record("t1.ndjson");
    for (bad, expected_tool) in [
        (
            br#"{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"01a269e8-ccd3-7001-b2e8-8df58a0f78e7","timestamp_ms":1,"tool_call":{"startedAtMs":"1","function":{"name":"web_search","arguments":"{}"}}}"#.as_slice(),
            "web_search",
        ),
        (
            br#"{"type":"tool_call","subtype":"completed","call_id":"c2","session_id":"01a269e8-ccd3-7001-b2e8-8df58a0f78e7","timestamp_ms":1,"tool_call":{"startedAtMs":"1","completedAtMs":"2","function":{"name":"monitor","arguments":"{}","result":{"success":{"ok":true}}}}}"#.as_slice(),
            "monitor",
        ),
    ] {
        let (fold, emitted) = fold_lines_for(&[bad, &last], pin);
        assert!(emitted.is_empty(), "{expected_tool}");
        assert!(matches!(
            fold.finish(0, b"", &[]),
            Err(fold::Error::UnadmittedTool(tool)) if tool == expected_tool
        ));
    }
    assert_malformed_bytes(
        br#"{"type":"tool_call","subtype":"started","call_id":"c3","session_id":"01a269e8-ccd3-7001-b2e8-8df58a0f78e7","timestamp_ms":1,"tool_call":{"startedAtMs":"1","function":{"name":"run_terminal_command","arguments":"{}"}}}"#,
        &last,
        "tool_call",
    );
}

#[test]
fn grok_served_model_check_covers_init_multiple_results_and_refuses_messages_mix() {
    let pin = Pin::read(MODEL, "high").unwrap();
    let (prefix, last) = split_record("t1.ndjson");
    let ok_result = String::from_utf8(last.clone()).unwrap();
    let mut init_bad: Value = serde_json::from_slice(&prefix[0]).unwrap();
    init_bad["model"] = json!("grok-4.6");
    let init_bad = init_bad.to_string();

    let mut init_ok: Value = serde_json::from_slice(&prefix[0]).unwrap();
    init_ok["model"] = json!("grok-4.7-build");
    let init_ok = init_ok.to_string();

    assert!(matches!(
        fold_str_lines(&[&init_bad, &ok_result], pin).finish(0, b"", &[]),
        Err(fold::Error::Session(session::Error::Model { observed, expected }))
            if observed == "grok-4.6" && expected == SERVED
    ));
    assert_eq!(
        fold_str_lines(&[&init_ok, &ok_result], pin)
            .finish(0, b"", &[])
            .unwrap()
            .answer,
        "pong"
    );

    // D1: t1 init mixed with streaming-messages-json assistant and result rows on one session refuses.
    let smj = String::from_utf8(record("l1-served-4.6-messages.ndjson")).unwrap();
    let smj_lines: Vec<&str> = smj.lines().collect();
    let mut smj_asst: Value = serde_json::from_str(smj_lines[1]).unwrap();
    smj_asst["session_id"] = json!(ID);
    smj_asst["message"]["model"] = json!("grok-4.7");
    let mut smj_res: Value = serde_json::from_str(smj_lines[2]).unwrap();
    smj_res["session_id"] = json!(ID);
    let entry = smj_res["modelUsage"]["grok-4.6-build"].clone();
    smj_res["modelUsage"] = json!({"grok-4.7-build": entry});
    let (smj_asst, smj_res) = (smj_asst.to_string(), smj_res.to_string());
    assert!(matches!(
        fold_str_lines(&[&init_ok, &smj_asst, &smj_res], pin).finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 2, kind, .. }) if kind == "assistant"
    ));
    assert!(matches!(
        fold_str_lines(&[&init_ok, &smj_res], pin).finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 2, kind, .. }) if kind == "result"
    ));

    // P1: two stream-json result rows refuse as MultipleResults.
    let mut earlier_same: Value = serde_json::from_slice(&last).unwrap();
    earlier_same["result"] = json!("early");
    let earlier_same = earlier_same.to_string();
    let mut duplicate_results = Fold::new(pin);
    for line in &prefix {
        duplicate_results.read(line, &mut |_| {});
    }
    duplicate_results.read(earlier_same.as_bytes(), &mut |_| {});
    duplicate_results.read(&last, &mut |_| {});
    assert!(matches!(
        duplicate_results.finish(0, b"", &[]),
        Err(fold::Error::MultipleResults)
    ));
}

#[test]
fn grok_launch_refuses_unusable_home_and_links_canonical_credential() {
    let fixture = LaunchFixture::new();
    let exe = Path::new("/engine/brokkr");
    let seat = LaunchFixture::pin_seat();
    let input = json!({"scratch_dir": fixture.root.path().join("scratch")});
    let ctx = launch_ctx(
        "fake-grok",
        &seat,
        fixture.workdir.to_str().unwrap(),
        &input,
    );

    let relative_home = fixture.workdir.join("rel-home");
    fs::create_dir_all(relative_home.join(".grok")).unwrap();
    fs::write(relative_home.join(".grok/auth.json"), "{}").unwrap();
    let not_a_dir = fixture.root.path().join("home-file");
    fs::write(&not_a_dir, "file").unwrap();
    let missing_dir = fixture.root.path().join("no-such-home");

    for (home, expected) in [
        (None, "HOME is unset"),
        (Some(std::ffi::OsStr::new("")), "HOME is empty"),
        (
            Some(std::ffi::OsStr::new("rel-home")),
            "HOME must be an absolute path",
        ),
        (
            Some(not_a_dir.as_os_str()),
            "HOME is not an existing directory",
        ),
        (
            Some(missing_dir.as_os_str()),
            "HOME is not an existing directory",
        ),
    ] {
        assert!(
            matches!(Plan::stage(&ctx, home, exe), Err(LaunchError::Home(reason)) if reason == expected),
            "{expected}"
        );
    }

    let canonical_store = fixture.root.path().join("real-auth.json");
    fs::write(&canonical_store, "{}").unwrap();
    let canonical = canonical_store.canonicalize().unwrap();
    let operator_auth = fixture.operator.join(".grok/auth.json");
    fs::remove_file(&operator_auth).unwrap();
    std::os::unix::fs::symlink(&canonical_store, &operator_auth).unwrap();

    for _ in 0..2 {
        let plan = Plan::stage(&ctx, Some(fixture.operator.as_os_str()), exe).unwrap();
        assert_eq!(
            fs::read_link(plan.home.join(".grok/auth.json")).unwrap(),
            canonical
        );
    }
}

#[test]
fn grok_launch_stages_home_config_and_prompt_inside_scratch_dir() {
    let fixture = LaunchFixture::new();
    let scratch_dir = fixture.root.path().join("scratch");
    let exe = Path::new("/engine/brokkr");
    let plan = fixture
        .stage(&["-m", MODEL, "--reasoning-effort", "high"], exe)
        .unwrap();
    let canonical_scratch = scratch_dir.canonicalize().unwrap();
    let config = plan.home.join(".grok/config.toml");
    let auth = plan.home.join(".grok/auth.json");
    let prompt = PathBuf::from(&plan.argv[2]);
    let tmpdir = PathBuf::from(plan.env.get("TMPDIR").unwrap());
    for staged in [&plan.home, &config, &auth, &prompt, &tmpdir] {
        assert!(
            staged.starts_with(&canonical_scratch),
            "{}",
            staged.display()
        );
        assert!(staged.exists() || staged.symlink_metadata().is_ok());
    }
    let kept_home = plan.home.clone();
    std::mem::forget(plan);
    fs::remove_dir_all(&scratch_dir).unwrap();
    assert!(!kept_home.exists() && !config.exists() && !prompt.exists());

    let seat = LaunchFixture::pin_seat();
    let empty_input = json!({});
    let ctx = launch_ctx(
        "fake-grok",
        &seat,
        fixture.workdir.to_str().unwrap(),
        &empty_input,
    );
    let fallback = Plan::stage(&ctx, Some(fixture.operator.as_os_str()), exe).unwrap();
    assert!(fallback.home.exists());
}

fn execute_script(
    fixture: &LaunchFixture,
    name: &str,
    script: &str,
) -> (Result<Invocation, DriverError>, Vec<Step>) {
    execute_script_with_bindings(fixture, name, script, Vec::new())
}

fn execute_script_with_bindings(
    fixture: &LaunchFixture,
    name: &str,
    script: &str,
    bindings: Vec<secret::BoundSecret>,
) -> (Result<Invocation, DriverError>, Vec<Step>) {
    use std::os::unix::fs::PermissionsExt;

    let fake_bin = fixture.root.path().join(name);
    fs::write(&fake_bin, script).unwrap();
    fs::set_permissions(&fake_bin, fs::Permissions::from_mode(0o755)).unwrap();
    let seat = LaunchFixture::pin_seat();
    let input = json!({"scratch_dir": fixture.root.path().join("scratch")});
    let ctx = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(bindings),
        ..launch_ctx(
            fake_bin.to_str().unwrap(),
            &seat,
            fixture.workdir.to_str().unwrap(),
            &input,
        )
    };
    let plan = Plan::stage(
        &ctx,
        Some(fixture.operator.as_os_str()),
        Path::new("/engine/brokkr"),
    )
    .unwrap();
    let mut probe = crate::adapters::probe::ProbeAnswer::new(false);
    let mut events = Vec::new();
    let mut emit = |event: &crate::adapters::step::Emitted| events.push(event.step);
    let mut stage =
        |_prompt: &str| -> Result<tempfile::NamedTempFile, crate::drivers::PromptStageError> {
            unreachable!("grok stages its own prompt file")
        };
    let mut run = crate::drivers::DriverRun::new(&mut probe, &mut emit, &mut stage);
    (GrokDriver.execute(plan, &ctx, &mut run), events)
}

fn recording_exit_script(label: &str) -> String {
    let stream = String::from_utf8(record(&format!("{label}.ndjson"))).unwrap();
    let stderr = String::from_utf8(record(&format!("{label}.stderr"))).unwrap();
    format!("#!/bin/sh\ncat <<'EOF'\n{stream}EOF\ncat <<'EOF' >&2\n{stderr}EOF\nexit 1\n")
}

#[test]
fn grok_execute_delivers_result_text_as_invocation_answer() {
    let fixture = LaunchFixture::new();
    let t1 = String::from_utf8(record("t1.ndjson")).unwrap();
    let script = format!(
        concat!(
            "#!/bin/sh\n",
            "set -eu\n",
            "history=\"$HOME/.grok/sessions/ws/{id}\"\n",
            "mkdir -p \"$history\"\n",
            "printf '{{\"type\":\"assistant\",\"content\":\"pong\",\"model_id\":\"{served}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\"}}' > \"$history/chat_history.jsonl\"\n",
            "printf '\\n' >> \"$history/chat_history.jsonl\"\n",
            "cat <<'GROK_EOF'\n",
            "{t1}",
            "GROK_EOF\n",
        ),
        id = ID,
        served = SERVED,
        t1 = t1,
    );
    let (result, events) = execute_script(&fixture, "fake-grok", &script);
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, 0);
    assert_eq!(invocation.refusal, None);
    assert_eq!(invocation.answer, Some(json!("pong")));
    assert_eq!(invocation.session_meta["model"], json!(SERVED));
    assert_eq!(events, vec![Step::TurnCompleted]);
}

#[test]
fn grok_execute_binds_declared_seat_secret_into_turn_child_env() {
    let fixture = LaunchFixture::new();
    let script = concat!(
        "#!/bin/sh\n",
        "printf '%s' \"${SEAT_TURN_SECRET:-unset}\" > secret-env.txt\n",
        "exit 1\n",
    );
    let (result, events) = execute_script_with_bindings(
        &fixture,
        "fake-grok-secret",
        script,
        vec![binding("SEAT_TURN_SECRET", "grok-secret-value")],
    );
    let err = result.err().expect("an empty failing turn refuses");
    assert!(
        matches!(err, DriverError::MaskedGrok(ref msg)
            if msg == "grok launch exited 1 (last row: no row): no stderr"),
        "{err:?}"
    );
    assert!(events.is_empty());
    assert_eq!(
        fs::read_to_string(fixture.workdir.join("secret-env.txt")).unwrap(),
        "grok-secret-value"
    );
}

#[test]
fn grok_pre_spawn_refuses_seat_secret_bindings_that_replace_engine_configuration() {
    let fixture = LaunchFixture::new();
    let plan = fixture
        .stage(
            &["-m", MODEL, "--reasoning-effort", "high"],
            Path::new("/engine/brokkr"),
        )
        .unwrap();
    let scratch_input = json!({"scratch_dir": fixture.root.path().join("scratch")});
    let pin = LaunchFixture::pin_seat();
    let workdir_str = fixture.workdir.to_str().unwrap();
    let base_ctx = launch_ctx("fake-grok", &pin, workdir_str, &scratch_input);
    // `GROK_HOME` is not staged in `plan.env`, so only the `GROK_` prefix rule
    // refuses it; `XAI_API_KEY` and the measured provider credentials bind the
    // displacing-name table.
    let refused_vars = [
        "GROK_HOME",
        "GROK_CLAUDE_HOOKS_ENABLED",
        "HOME",
        "XDG_CONFIG_HOME",
        "XAI_API_KEY",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "ANTHROPIC_API_KEY",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "OTEL_EXPORTER_OTLP_ENDPOINT",
    ];
    for var in refused_vars {
        let with_refused = LaunchContext {
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(vec![binding(
                var,
                "bound-value",
            )]),
            ..base_ctx.clone()
        };
        let expected_msg = format!("grok cannot bind the configuration variable {var}");
        assert!(
            matches!(
                GrokDriver.pre_spawn_check(&plan, &with_refused),
                Err(DriverError::MaskedGrok(ref words)) if words == &expected_msg
            ),
            "{var}"
        );
    }
    let allowed = LaunchContext {
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(vec![binding(
            "SEAT_TURN_SECRET",
            "grok-secret-value",
        )]),
        ..base_ctx
    };
    GrokDriver.pre_spawn_check(&plan, &allowed).unwrap();
}

#[test]
fn grok_execute_refuses_worked_turn_post_session_and_unworked_pre_session() {
    let fixture = LaunchFixture::new();
    // l1-max-turns-1 (empty-dir ls without stdout) refuses post-session after work.
    let (mt_result, mt_events) = execute_script(
        &fixture,
        "fake-max-turns",
        &recording_exit_script("l1-max-turns-1"),
    );
    assert!(matches!(
        mt_result.err().unwrap(),
        DriverError::MaskedGrok(ref msg) if msg.contains("Error: max turns reached")
    ));
    assert_eq!(mt_events, vec![Step::ItemStarted, Step::ItemCompleted]);

    // P4: a seat-shaped turn cut after a completed shell call refuses post-session with stderr.
    let seat_cut = String::from_utf8(record("seat-hook-gate.ndjson"))
        .unwrap()
        .lines()
        .take(12)
        .collect::<Vec<_>>()
        .join("\n");
    let stderr = String::from_utf8(record("l1-max-turns-1.stderr")).unwrap();
    let cut_script =
        format!("#!/bin/sh\ncat <<'EOF'\n{seat_cut}\nEOF\ncat <<'EOF' >&2\n{stderr}EOF\nexit 1\n");
    let (worked_result, worked_events) = execute_script(&fixture, "fake-seat-cut", &cut_script);
    let err = worked_result.err().unwrap();
    assert!(
        matches!(err, DriverError::MaskedGrok(ref msg) if msg.contains("Error: max turns reached")),
        "{err:?}"
    );
    assert_eq!(worked_events, vec![Step::ItemStarted, Step::ItemCompleted]);

    let (unworked_result, unworked_events) = execute_script(
        &fixture,
        "fake-unknown-model",
        &recording_exit_script("l1-err-unknown-model"),
    );
    let invocation = unworked_result.unwrap();
    assert!(unworked_events.is_empty());
    let refusal = invocation.refusal.expect("pre-session refusal");
    assert!(refusal.words().contains("unknown model id"), "{refusal:?}");
}

#[test]
fn grok_composition_keeps_the_verified_argv() {
    use crate::native_controls::{
        SealedAssessment, SealedBoundary, SealedDialect, SealedFence, SealedIsolation,
        SealedServers, SealedServing, SERVING_INPUTS,
    };

    let fixture = LaunchFixture::new();
    let authored = ["-m", MODEL, "--reasoning-effort", "high"];
    let fragment = ["--allow-bash", "cargo"];
    let args = [authored.as_slice(), fragment.as_slice()].concat();
    let raw = strings(&args);
    let seat = SeatArgv::parse_for(AdapterKind::Grok, &raw);
    let mut input = json!({
        "native_controls": {
            "inventory": "known", "provider": "grok", "harness": "grok",
            "on": [], "off": [], "guards": [], "argv": []
        },
        "launch_arguments": {"authored": authored, "managed": fragment},
        "scratch_dir": fixture.root.path().join("scratch")
    });
    let composed = adapters::composed_launch("grok", &raw, &input).unwrap();
    assert_eq!(composed.extra, raw);
    assert!(composed.managed.is_empty());

    input["native_controls"]["argv"] = json!(["--auto"]);
    let ctx = launch_ctx(
        "fake-grok",
        &seat,
        fixture.workdir.to_str().unwrap(),
        &input,
    );
    assert!(matches!(launch::admit(&ctx), Err(LaunchError::Arguments)));

    let bad_input = json!({"native_controls": null});
    let ctx = launch_ctx(
        "fake-grok",
        &seat,
        fixture.workdir.to_str().unwrap(),
        &bad_input,
    );
    assert!(matches!(launch::admit(&ctx), Err(LaunchError::Composed(_))));
    assert!(matches!(
        GrokDriver.plan_launch(&ctx, false),
        Err(DriverError::MaskedGrok(_))
    ));

    for (servers, stands, spec) in [
        (
            SealedServers::Hands,
            Some(SealedBoundary::Namespace),
            Some(crate::hands::HandsSpec::default()),
        ),
        (SealedServers::Empty, Some(SealedBoundary::Namespace), None),
    ] {
        let sealed = SealedServing {
            dialect: SealedDialect {
                stands,
                ..Default::default()
            },
            pins: Vec::new(),
            spec,
            isolation: SealedIsolation {
                servers,
                cold: SealedAssessment::Measured,
                replacement: SealedAssessment::Measured,
                resume: std::collections::BTreeMap::new(),
                fence: SealedFence::Standing,
                measured_versions: Vec::new(),
            },
        };
        let mut sealed_input = json!({"scratch_dir": fixture.root.path().join("scratch")});
        sealed_input[SERVING_INPUTS] = sealed.value();
        let ctx = launch_ctx(
            "fake-grok",
            &seat,
            fixture.workdir.to_str().unwrap(),
            &sealed_input,
        );
        assert!(matches!(launch::admit(&ctx), Err(LaunchError::Hands)));
    }
}

#[test]
fn grok_launch_and_session_cover_remaining_edge_guards() {
    let fixture = LaunchFixture::new();
    let exe = Path::new("/engine/brokkr");
    let pins = ["-m", MODEL, "--reasoning-effort", "high"];

    let seat = LaunchFixture::pin_seat();
    let input = json!({"scratch_dir": fixture.root.path().join("scratch")});
    let ctx = launch_ctx("fake-grok", &seat, "", &input);
    let plan = Plan::stage(&ctx, Some(fixture.operator.as_os_str()), exe).unwrap();
    assert!(plan.directory.is_dir());

    let mut bad_pair = pins.to_vec();
    bad_pair.extend(["--other-flag", "cargo"]);
    assert!(matches!(
        fixture.stage(&bad_pair, exe),
        Err(LaunchError::Arguments)
    ));

    let rules = fixture.workdir.join("AGENTS.md");
    for as_dir in [true, false] {
        if as_dir {
            fs::create_dir(&rules).unwrap();
        } else {
            fs::write(&rules, b"\xff\xfe").unwrap();
        }
        assert!(matches!(
            fixture.stage(&pins, exe),
            Err(LaunchError::Rules(error)) if error.kind() == io::ErrorKind::Other
        ));
        if as_dir {
            fs::remove_dir(&rules).unwrap();
        } else {
            fs::remove_file(&rules).unwrap();
        }
    }

    let auth = fixture.operator.join(".grok/auth.json");
    fs::remove_file(&auth).unwrap();
    fs::create_dir(&auth).unwrap();
    assert!(matches!(
        fixture.stage(&pins, exe),
        Err(LaunchError::Credential)
    ));

    let dir = tempfile::tempdir().unwrap();
    let bad_history = history_path(dir.path(), ID);
    fs::create_dir(&bad_history).unwrap();
    assert!(matches!(
        session::verify(dir.path(), ID, SERVED, &BTreeMap::new()),
        Err(session::Error::History(error)) if error.kind() == io::ErrorKind::Other
    ));
    fs::remove_dir(&bad_history).unwrap();

    let assistant_row = format!("{}\n", assistant_history_line(SERVED));
    let second_ws = dir.path().join(".grok/sessions/second-workspace").join(ID);
    fs::create_dir_all(&second_ws).unwrap();
    for path in [&bad_history, &second_ws.join("chat_history.jsonl")] {
        fs::write(path, &assistant_row).unwrap();
    }
    assert!(matches!(
        session::verify(dir.path(), ID, SERVED, &BTreeMap::new()),
        Err(session::Error::History(error)) if error.kind() == io::ErrorKind::Other
    ));

    let enotdir = tempfile::tempdir().unwrap();
    let ws = enotdir.path().join(".grok/sessions/ws");
    fs::create_dir_all(&ws).unwrap();
    fs::write(ws.join(ID), "not a directory").unwrap();
    assert!(matches!(
        session::verify(enotdir.path(), ID, SERVED, &BTreeMap::new()),
        Err(session::Error::History(error)) if error.kind() != io::ErrorKind::NotFound
    ));
}

#[test]
fn grok_fold_refuses_undecodable_non_json_and_unrecorded_rows() {
    let pin = default_pin();
    let (prefix, last) = split_record("t1.ndjson");

    // K1: second result row with another model in modelUsage and one mistyped field.
    let bad_result = format!(
        r#"{{"type":"result","subtype":"success","is_error":"false","result":"early-secret","session_id":"{ID}","modelUsage":{{"grok-4.6-build":{{}}}}}}"#
    );
    let mut mistyped = Fold::new(pin);
    for line in &prefix {
        mistyped.read(line, &mut |_| {});
    }
    assert!(matches!(
        mistyped.read(bad_result.as_bytes(), &mut |_| {}),
        crate::adapters::stream_turn::Line::Unsettled
    ));
    mistyped.read(&last, &mut |_| {});
    let err = mistyped.finish(0, b"", &[]).err().unwrap();
    assert!(
        matches!(&err, fold::Error::MalformedRow { line: 4, kind, .. } if kind == "result"),
        "{err:?}"
    );
    let msg = err.to_string();
    assert!(msg.contains("line 4") && msg.contains("'result'"), "{msg}");
    assert!(
        !msg.contains("grok-4.6-build") && !msg.contains("early-secret"),
        "{msg}"
    );

    // K1: line cut in half refuses naming line number and never its bytes.
    let cut = &prefix[2][..prefix[2].len() / 2];
    let mut truncated = Fold::new(pin);
    truncated.read(&prefix[0], &mut |_| {});
    truncated.read(&prefix[1], &mut |_| {});
    assert!(matches!(
        truncated.read(cut, &mut |_| {}),
        crate::adapters::stream_turn::Line::Unsettled
    ));
    truncated.read(&last, &mut |_| {});
    let err = truncated.finish(0, b"", &[]).err().unwrap();
    assert!(
        matches!(&err, fold::Error::UnreadableRow { line: 3 }),
        "{err:?}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains("line 3") && !msg.contains("assistant"),
        "{msg}"
    );

    // K1: row of an unrecorded type refuses naming line number and type, never bytes.
    let mut unknown = Fold::new(pin);
    for line in &prefix {
        unknown.read(line, &mut |_| {});
    }
    assert!(matches!(
        unknown.read(br#"{"type":"mystery","payload":"leak-value"}"#, &mut |_| {}),
        crate::adapters::stream_turn::Line::Unsettled
    ));
    unknown.read(&last, &mut |_| {});
    let err = unknown.finish(0, b"", &[]).err().unwrap();
    assert!(
        matches!(&err, fold::Error::UnknownRow { line: 4, kind } if kind == "mystery"),
        "{err:?}"
    );
    assert!(!err.to_string().contains("leak-value"));

    assert_unrecorded_tool_objects(pin, &last);

    // K1 through execute: malformed row is never a pre-session refusal.
    let fixture = LaunchFixture::new();
    let script = format!("#!/bin/sh\nprintf '%s\\n' '{bad_result}'\n");
    let (res, _) = execute_script(&fixture, "fake-malformed", &script);
    assert!(matches!(
        res,
        Err(DriverError::MaskedGrok(msg)) if msg.contains("line 1") && msg.contains("'result'")
    ));
}

fn assert_unrecorded_tool_objects(pin: Pin, last: &[u8]) {
    let mut other_wrapper = Fold::new(pin);
    assert!(matches!(
        other_wrapper.read(
            br#"{"type":"tool_call","subtype":"completed","call_id":"c8","session_id":"01a269e8-ccd3-7001-b2e8-8df58a0f78e7","timestamp_ms":1,"tool_call":{"startedAtMs":"1","completedAtMs":"2","webSearchToolCall":{"result":"ok"}}}"#,
            &mut |_| {},
        ),
        crate::adapters::stream_turn::Line::Unsettled
    ));
    other_wrapper.read(last, &mut |_| {});
    assert!(other_wrapper.worked());
    let other_err = other_wrapper.finish(0, b"", &[]).err().unwrap();
    assert!(
        matches!(
            &other_err,
            fold::Error::InvalidToolObject {
                line: 1,
                keys: fold::ToolObjectError::UnexpectedKeys(keys),
            } if keys == &["webSearchToolCall"]
        ),
        "{other_err:?}"
    );
    assert_eq!(
        other_err.to_string(),
        "grok stream line 1 tool_call has unexpected tool keys: webSearchToolCall"
    );

    let mut empty_tool = Fold::new(pin);
    assert!(matches!(
        empty_tool.read(
            br#"{"type":"tool_call","subtype":"completed","call_id":"c9","session_id":"01a269e8-ccd3-7001-b2e8-8df58a0f78e7","timestamp_ms":1,"tool_call":{"startedAtMs":"1","completedAtMs":"2"}}"#,
            &mut |_| {},
        ),
        crate::adapters::stream_turn::Line::Unsettled
    ));
    assert!(empty_tool.worked());
    let empty_err = empty_tool.finish(0, b"", &[]).err().unwrap();
    assert!(
        matches!(
            &empty_err,
            fold::Error::InvalidToolObject {
                line: 1,
                keys: fold::ToolObjectError::Empty,
            }
        ),
        "{empty_err:?}"
    );
    assert_eq!(
        empty_err.to_string(),
        "grok stream line 1 tool_call has unexpected tool keys: none"
    );
}

#[test]
fn grok_execute_parks_signalled_child_and_unreadable_output_before_work() {
    let fixture = LaunchFixture::new();
    let stream = String::from_utf8(record("l1-err-unknown-model.ndjson")).unwrap();
    let stderr = String::from_utf8(record("l1-err-unknown-model.stderr")).unwrap();
    let script = format!(
        "#!/bin/sh\ncat <<'EOF'\n{stream}EOF\ncat <<'EOF' >&2\n{stderr}EOF\nkill -KILL $$\n"
    );
    let (result, events) = execute_script(&fixture, "fake-signalled", &script);
    let invocation = result.unwrap();
    assert!(events.is_empty());
    assert_eq!(invocation.exit_code, -1);
    assert_eq!(invocation.refusal, None);
    assert_eq!(invocation.answer, None);

    let plan = fixture
        .stage(
            &["-m", MODEL, "--reasoning-effort", "high"],
            Path::new("/engine/brokkr"),
        )
        .unwrap();
    for (exit_code, clean, unread, end, expected) in [
        (
            1,
            false,
            true,
            crate::adapters::spawn::StderrEnd::Eof,
            "stdout could not be read",
        ),
        (
            1,
            false,
            false,
            crate::adapters::spawn::StderrEnd::Incomplete,
            "stdout could not be read",
        ),
        (
            0,
            true,
            false,
            crate::adapters::spawn::StderrEnd::Eof,
            "no row",
        ),
    ] {
        let turn = crate::adapters::stream_turn::Turn {
            exit_code,
            clean,
            unread,
            captured: crate::adapters::stderr::CapturedStderr::for_test(end),
        };
        assert!(matches!(
            settle(Fold::new(default_pin()), &plan, &turn, &json!({}), &[], &mut |_| {}),
            Err(DriverError::MaskedGrok(msg)) if msg.contains(expected)
        ));
    }
}

#[test]
fn grok_provider_status_is_read_from_recorded_envelopes_on_every_exit() {
    let init = String::from_utf8(record("t1.ndjson"))
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    let mut res = recorded_result_json("t1.ndjson");
    res["subtype"] = json!("error");
    res["is_error"] = json!(true);
    res["result"] = json!("API error (status 429): rate limit exceeded");
    let result_429 = res.to_string();
    let mut fold = Fold::new(default_pin());
    fold.read(init.as_bytes(), &mut |_| {});
    fold.read(result_429.as_bytes(), &mut |_| {});
    let err = fold.finish(1, b"", &[]).err().unwrap();
    assert!(!err.is_pre_session(), "{err:?}");
    assert!(matches!(err, fold::Error::Exit { code: 1, .. }), "{err:?}");

    let rec_403 = String::from_utf8(record("ctx-extraction-prompt-refused-403.ndjson")).unwrap();
    for (status, expected_class) in [
        (403, crate::RefusalClass::Other),
        (429, crate::RefusalClass::RateLimit),
    ] {
        let body = rec_403.replace("403", &status.to_string());
        let mut fold = Fold::new(default_pin());
        for line in body.lines() {
            fold.read(line.as_bytes(), &mut |_| {});
        }
        let err = fold.finish(0, b"", &[]).err().unwrap();
        assert!(
            matches!(&err, fold::Error::Provider { status: Some(actual), .. } if *actual == status),
            "{status}: {err:?}"
        );
        let invocation = refused(err, 0, &[]);
        assert_eq!(invocation.exit_code, 0);
        assert_eq!(invocation.result_exists, None);
        assert_eq!(invocation.answer, None);
        let refusal = invocation.refusal.unwrap();
        assert_eq!(
            (refusal.class(), refusal.status()),
            (expected_class, Some(status))
        );
    }
}

#[test]
fn grok_thinking_row_marks_turn_worked_post_session() {
    let raw = String::from_utf8(record("l1-prompt-stdin-and-arg.ndjson")).unwrap();
    let cut_lines: Vec<&str> = raw
        .lines()
        .take_while(|line| !line.contains(r#""type":"assistant""#))
        .collect();
    assert!(
        cut_lines
            .iter()
            .any(|line| line.contains(r#""type":"thinking""#)),
        "fixture must carry thinking rows"
    );
    let mut fold = Fold::new(default_pin());
    for line in &cut_lines {
        fold.read(line.as_bytes(), &mut |_| {});
    }
    assert!(fold.worked());

    let fixture = LaunchFixture::new();
    let stream = format!("{}\n", cut_lines.join("\n"));
    let script = format!("#!/bin/sh\ncat <<'EOF'\n{stream}EOF\nexit 1\n");
    let (res, _) = execute_script(&fixture, "fake-thinking-cut", &script);
    let err = res.err().unwrap();
    assert!(
        matches!(err, DriverError::MaskedGrok(ref msg) if msg.contains("thinking/completed")),
        "{err:?}"
    );
}

fn assert_lost_script(fixture: &LaunchFixture, name: &str, script: &str, expected: &str) {
    let (res, events) = execute_script(fixture, name, script);
    assert!(events.is_empty(), "{name}");
    let err = res
        .err()
        .unwrap_or_else(|| panic!("{name}: expected lost error"));
    assert!(
        matches!(err, DriverError::MaskedGrok(ref msg) if msg.contains(expected)),
        "{name}: {err:?}"
    );
}

#[test]
fn grok_bare_nonzero_exit_without_error_parks_as_lost_while_l1_err_stay_pre_session() {
    let fixture = LaunchFixture::new();
    let init = String::from_utf8(record("t1.ndjson"))
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    for (name, script, expected) in [
        (
            "fake-bare-empty",
            "#!/bin/sh\nexit 1\n".to_owned(),
            "no stderr",
        ),
        (
            "fake-bare-init",
            format!("#!/bin/sh\nprintf '%s\\n' '{init}'\nexit 1\n"),
            "system/init",
        ),
        (
            "fake-bare-stderr",
            format!("#!/bin/sh\nprintf '%s\\n' '{init}'\necho crash >&2\nexit 1\n"),
            "crash",
        ),
        (
            "fake-panic-status-500",
            "#!/bin/sh\nprintf \"thread 'main' panicked at 'status 500'\\n\" >&2\nexit 1\n".to_owned(),
            "status 500",
        ),
        (
            "fake-warning-http-status",
            "#!/bin/sh\nprintf 'warning: config: retry {\"http_status\": 503}\\n' >&2\nexit 1\n".to_owned(),
            "http_status",
        ),
        (
            "fake-init-with-stderr-status",
            format!("#!/bin/sh\nprintf '%s\\n' '{init}'\nprintf 'warning: help mentions API error (status 429)\\n' >&2\nexit 1\n"),
            "status 429",
        ),
    ] {
        assert_lost_script(&fixture, name, &script, expected);
    }

    for (label, snippet) in [
        ("l1-err-bad-flag", "unexpected argument"),
        ("l1-err-bad-format", "invalid value"),
        ("l1-err-corrupt-credential", "Not signed in"),
        ("l1-err-no-credential", "Not signed in"),
        ("l1-err-unknown-model", "unknown model id"),
        ("l1-err-unknown-model-json", "unknown model id"),
    ] {
        let (res, events) = execute_script(
            &fixture,
            &format!("fake-{label}"),
            &recording_exit_script(label),
        );
        assert!(events.is_empty(), "{label}");
        let invocation = res.unwrap_or_else(|err| panic!("{label}: {err:?}"));
        assert_eq!(invocation.answer, None, "{label}");
        let refusal = invocation.refusal.expect("pre-session refusal");
        assert!(refusal.words().contains(snippet), "{label}: {refusal:?}");
    }
}

mod bound_words;
mod fold_tests;
mod live_wire_tests;
mod schema_tests;
mod shape;
