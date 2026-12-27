use super::*;

fn last_line(name: &str) -> String {
    String::from_utf8(record(name))
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .to_owned()
}

fn result_matching_session(base_result: &str, row: &str) -> String {
    let parsed: Value = serde_json::from_str(row).unwrap();
    let mut res: Value = serde_json::from_str(base_result).unwrap();
    if let Some(sid) = parsed.get("session_id").cloned() {
        res["session_id"] = sid;
    }
    res.to_string()
}

#[test]
fn grok_backstop_exempts_only_recorded_gate_denials_and_refuses_ordinary_errors() {
    let pin = default_pin();
    let gate_done = fold_record("seat-hook-gate.ndjson")
        .finish(0, b"", &[])
        .unwrap();
    assert!(gate_done.answer.contains("KIWI"), "{}", gate_done.answer);

    let t1_result = last_line("t1.ndjson");
    let recorded_use_tool_err =
        String::from_utf8(record("l3-native-via-use-tool-always-approve.ndjson"))
            .unwrap()
            .lines()
            .find(|line| line.contains("\"use_tool\"") && line.contains("\"completed\""))
            .unwrap()
            .to_owned();
    let recorded_use_tool_cancel = String::from_utf8(record("l3-native-via-use-tool.ndjson"))
        .unwrap()
        .lines()
        .find(|line| line.contains("\"use_tool\"") && line.contains("\"completed\""))
        .unwrap()
        .to_owned();

    // Even when a recorded unadmitted tool's error carries the gate marker text, it refuses (N2, C2).
    let mut marker_in_err_msg: Value = serde_json::from_str(&recorded_use_tool_err).unwrap();
    marker_in_err_msg["tool_call"]["function"]["result"]["error"]["message"] =
        json!("Hook denied: brokkr gate: tool 'use_tool' is not admitted");
    let marker_in_err_msg = marker_in_err_msg.to_string();

    let mut marker_in_content: Value = serde_json::from_str(&recorded_use_tool_cancel).unwrap();
    marker_in_content["tool_call"]["function"]["result"]["error"][0]["content"]["text"] =
        json!("Hook denied: brokkr gate: tool 'use_tool' is not admitted");
    let marker_in_content = marker_in_content.to_string();

    for row in [
        recorded_use_tool_err.as_str(),
        recorded_use_tool_cancel.as_str(),
        marker_in_err_msg.as_str(),
        marker_in_content.as_str(),
    ] {
        let mut fold = Fold::new(pin);
        fold.read(row.as_bytes(), &mut |_| {});
        fold.read(
            result_matching_session(&t1_result, row).as_bytes(),
            &mut |_| {},
        );
        assert!(
            matches!(fold.finish(0, b"", &[]), Err(fold::Error::UnadmittedTool(tool)) if tool == "use_tool"),
            "{row}"
        );
    }

    // C2: spawnError is never admitted under function (even with valid shell spawnError payload).
    let mut fn_spawn = find_seat_row("\"write\"", "\"EditsApplied\"");
    let recorded_spawn = find_seat_row("\"shellToolCall\"", "\"spawnError\"")["tool_call"]
        ["shellToolCall"]["result"]["spawnError"]
        .clone();
    fn_spawn["tool_call"]["function"]["result"] = json!({"spawnError": recorded_spawn});
    let fn_spawn = fn_spawn.to_string();
    assert_malformed_row(
        &fn_spawn,
        last_line("seat-hook-gate.ndjson").as_bytes(),
        "tool_call",
    );

    // R2 on the real shellToolCall spawnError shape: extra sibling keys, null siblings, extra
    // inner keys, or missing/null command each refuse.
    let shell_denial = find_seat_row("\"shellToolCall\"", "\"spawnError\"").to_string();
    let seat_last = last_line("seat-hook-gate.ndjson");
    for bad in [
        shell_denial.replacen(
            "\"result\":{\"spawnError\":",
            "\"result\":{\"error\":null,\"spawnError\":",
            1,
        ),
        shell_denial.replacen(
            "\"result\":{\"spawnError\":",
            "\"result\":{\"success\":null,\"spawnError\":",
            1,
        ),
        shell_denial.replacen("\"spawnError\":{", "\"spawnError\":{\"extra\":1,", 1),
        shell_denial.replacen("\"spawnError\":{", "\"spawnError\":{\"extra\":null,", 1),
        shell_denial.replacen("\"spawnError\":{\"command\":\"date\",", "\"spawnError\":{", 1),
        shell_denial.replacen(
            "\"spawnError\":{\"command\":\"date\",",
            "\"spawnError\":{\"command\":null,",
            1,
        ),
        r#"{"type":"tool_call","subtype":"completed","call_id":"n1","session_id":"01a269e8-ccd3-7001-b2e8-8df58a0f78e7","timestamp_ms":1,"tool_call":{"startedAtMs":"1","completedAtMs":"2","readToolCall":{"args":{"path":"a"},"result":{"error":null}}}}"#.to_owned(),
    ] {
        assert_malformed_row(&bad, seat_last.as_bytes(), "tool_call");
    }
}

#[test]
fn grok_tool_object_must_name_exactly_one_recorded_wrapper() {
    let pin = default_pin();
    let ok_result = String::from_utf8(record("t1.ndjson"))
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .to_owned();
    let recorded_shell = String::from_utf8(record("seat-hook-gate.ndjson"))
        .unwrap()
        .lines()
        .find(|line| line.contains("\"shellToolCall\"") && line.contains("\"completed\""))
        .unwrap()
        .to_owned();
    let with_unknown = recorded_shell.replacen(
        "\"shellToolCall\":",
        "\"webSearchToolCall\":{\"result\":\"ok\"},\"shellToolCall\":",
        1,
    );
    let with_two_known = recorded_shell.replacen(
        "\"shellToolCall\":",
        "\"readToolCall\":{\"result\":null},\"shellToolCall\":",
        1,
    );
    let with_func_and_shell = recorded_shell.replacen(
        "\"shellToolCall\":",
        "\"function\":{\"name\":\"write\"},\"shellToolCall\":",
        1,
    );
    let with_extra_key = r#"{"type":"tool_call","subtype":"completed","call_id":"r1","session_id":"01a269e8-ccd3-7001-b2e8-8df58a0f78e7","timestamp_ms":1,"tool_call":{"startedAtMs":"1","completedAtMs":"2","readToolCall":{"result":null},"unexpected":1}}"#;

    for (row, expected_keys) in [
        (
            with_unknown.as_str(),
            ["shellToolCall", "webSearchToolCall"].as_slice(),
        ),
        (
            with_two_known.as_str(),
            ["shellToolCall", "readToolCall"].as_slice(),
        ),
        (
            with_func_and_shell.as_str(),
            ["function", "shellToolCall"].as_slice(),
        ),
        (with_extra_key, ["readToolCall", "unexpected"].as_slice()),
    ] {
        let mut fold = Fold::new(pin);
        assert!(matches!(
            fold.read(row.as_bytes(), &mut |_| {}),
            crate::adapters::stream_turn::Line::Unsettled
        ));
        fold.read(ok_result.as_bytes(), &mut |_| {});
        let err = fold.finish(0, b"", &[]).err().unwrap();
        assert!(
            matches!(
                &err,
                fold::Error::InvalidToolObject {
                    line: 1,
                    keys: fold::ToolObjectError::UnexpectedKeys(keys),
                } if expected_keys.iter().all(|k| keys.iter().any(|actual| actual == k))
            ),
            "{row}: {err:?}"
        );
        assert!(err.to_string().contains("unexpected tool keys"), "{err}");
    }

    for malformed_row in [
        r#"{"type":"tool_call","subtype":"completed","tool_call":{"function":{"name":"write","result":[]}}}"#,
        r#"{"type":"tool_call","subtype":"completed","tool_call":{"function":{"name":"write","unknown":1}}}"#,
        r#"{"type":"tool_call","subtype":"completed","call_id":"c10","tool_call":123}"#,
        r#"{"type":"tool_call","subtype":"completed","call_id":"m1","tool_call":{"shellToolCall":42}}"#,
        r#"{"type":"tool_call","subtype":"completed","call_id":"m2","tool_call":{"readToolCall":42}}"#,
        r#"{"type":"tool_call","subtype":"completed","call_id":"m3","tool_call":{"function":{"name":42}}}"#,
    ] {
        let mut fold = Fold::new(pin);
        assert!(matches!(
            fold.read(malformed_row.as_bytes(), &mut |_| {}),
            crate::adapters::stream_turn::Line::Unsettled
        ));
        assert!(matches!(
            fold.finish(0, b"", &[]),
            Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "tool_call"
        ));
    }
}

#[test]
fn grok_first_provider_status_is_preserved_across_later_error_rows() {
    let rec_429 = String::from_utf8(record("ctx-extraction-prompt-refused-403.ndjson"))
        .unwrap()
        .replace("403", "429");
    let plain_err = r#"{"type":"error","message":"stream closed","cwd":"/tmp"}"#;
    let blank_err = r#"{"type":"error","message":"   ","cwd":"/tmp"}"#;

    for lines in [
        [rec_429.trim(), plain_err, blank_err].as_slice(),
        [plain_err, rec_429.trim()].as_slice(),
    ] {
        let err = fold_str_lines(lines, default_pin())
            .finish(1, b"", &[])
            .err()
            .unwrap();
        assert_eq!(
            (err.class(), err.status()),
            (crate::RefusalClass::RateLimit, Some(429)),
            "{err:?}"
        );
        let refusal = refused(err, 1, LaunchTerminal::Cold, &[]).refusal.unwrap();
        assert_eq!(
            (refusal.class(), refusal.status()),
            (crate::RefusalClass::RateLimit, Some(429))
        );
    }
}

#[test]
fn grok_provider_refusal_before_success_result_never_answers() {
    let rec_403 = String::from_utf8(record("ctx-extraction-prompt-refused-403.ndjson")).unwrap();
    let ok_result = String::from_utf8(record("t1.ndjson"))
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .to_owned();
    for (error_line, expected_status, expected_class) in [
        (
            rec_403.trim().to_owned(),
            Some(403),
            crate::RefusalClass::Other,
        ),
        (
            rec_403.trim().replace("403", "429"),
            Some(429),
            crate::RefusalClass::RateLimit,
        ),
        (
            r#"{"type":"error","message":"provider aborted","cwd":"/tmp"}"#.to_owned(),
            None,
            crate::RefusalClass::Other,
        ),
    ] {
        let err = fold_str_lines(&[&error_line, &ok_result], default_pin())
            .finish(0, b"", &[])
            .err()
            .unwrap();
        assert_eq!(
            (err.class(), err.status()),
            (expected_class, expected_status),
            "{error_line}: {err:?}"
        );
    }
}

fn fold_prefix_row(prefix: &[Vec<u8>], row: &[u8], last: &[u8], pin: Pin) -> fold::Error {
    let mut fold = Fold::new(pin);
    for line in prefix {
        fold.read(line, &mut |_| {});
    }
    fold.read(row, &mut |_| {});
    fold.read(last, &mut |_| {});
    fold.finish(0, b"", &[]).err().unwrap()
}

#[test]
fn grok_non_init_system_and_top_level_result_model_are_checked() {
    let pin = default_pin();
    let (prefix, last) = split_record("t1.ndjson");
    let ok_result = String::from_utf8(last.clone()).unwrap();
    let bad_result = ok_result.replacen(
        "\"type\":\"result\"",
        "\"type\":\"result\",\"model\":\"grok-4.6-build\"",
        1,
    );
    let alias_result = ok_result.replacen(
        "\"type\":\"result\"",
        "\"type\":\"result\",\"model\":\"grok-4.7\"",
        1,
    );
    let good_result = ok_result.replacen(
        "\"type\":\"result\"",
        "\"type\":\"result\",\"model\":\"grok-4.7-build\"",
        1,
    );

    // E2: a non-init system row carrying the request alias refuses; the mapped served id passes.
    let init_text = String::from_utf8(prefix[0].clone()).unwrap();
    let non_init_alias = init_text.replacen(r#""subtype":"init""#, r#""subtype":"status""#, 1);
    let non_init_served =
        non_init_alias.replacen(r#""model":"grok-4.7""#, r#""model":"grok-4.7-build""#, 1);
    {
        let mut fold = Fold::new(pin);
        fold.read(&prefix[0], &mut |_| {});
        fold.read(non_init_alias.as_bytes(), &mut |_| {});
        fold.read(&last, &mut |_| {});
        assert!(matches!(
            fold.finish(0, b"", &[]),
            Err(fold::Error::Session(session::Error::Model { observed, expected }))
                if observed == "grok-4.7" && expected == SERVED
        ));
    }
    {
        let mut fold = Fold::new(pin);
        fold.read(&prefix[0], &mut |_| {});
        fold.read(non_init_served.as_bytes(), &mut |_| {});
        fold.read(&last, &mut |_| {});
        fold.finish(0, b"", &[]).unwrap();
    }

    // E4 (and C1/C4): off-record model keys refuse as MalformedRow naming 'model', observed, and expected.
    for (row, expected_kind, expected_obs) in [
        (
            r#"{"type":"assistant","model":"grok-4.7"}"#,
            "assistant",
            r#""grok-4.7""#,
        ),
        (
            r#"{"type":"user","message":{"model":"grok-4.6-build"}}"#,
            "user",
            r#""grok-4.6-build""#,
        ),
        (alias_result.as_str(), "result", r#""grok-4.7""#),
        (bad_result.as_str(), "result", r#""grok-4.6-build""#),
        (good_result.as_str(), "result", r#""grok-4.7-build""#),
    ] {
        let err = fold_prefix_row(&prefix, row.as_bytes(), &last, pin);
        assert_unexpected_model_key(&err, expected_kind, expected_obs, row);
    }

    assert_non_model_and_history_checks(pin, &prefix, &last, &ok_result);
}

fn assert_unexpected_model_key(
    err: &fold::Error,
    expected_kind: &str,
    expected_obs: &str,
    ctx: &str,
) {
    assert!(
        matches!(
            err,
            fold::Error::MalformedRow {
                kind,
                detail: fold::MalformedDetail::UnexpectedModelKey { key, observed, expected },
                ..
            } if kind == expected_kind
                && key == "model"
                && observed == expected_obs
                && *expected == SERVED
        ),
        "{ctx}: {err:?}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains("'model'") && msg.contains(expected_obs) && msg.contains(SERVED),
        "{msg}"
    );
}

fn assert_non_model_and_history_checks(pin: Pin, prefix: &[Vec<u8>], last: &[u8], ok_result: &str) {
    // F4: off-record model keys preserve JSON type (number 42 != string "42", null != "null").
    let mut rendered = Vec::new();
    for raw_val in ["42", r#""42""#, "null", r#""null""#, r#"{"a":1}"#] {
        let row = ok_result.replacen(
            r#""type":"result""#,
            &format!(r#""type":"result","model":{raw_val}"#),
            1,
        );
        let (f, _) = fold_lines_for(&[row.as_bytes()], pin);
        let err = f.finish(0, b"", &[]).err().unwrap();
        assert_unexpected_model_key(&err, "result", raw_val, &row);
        rendered.push(err.to_string());
    }
    assert_ne!(rendered[0], rendered[1], "42 and \"42\" must stay distinct");
    assert_ne!(
        rendered[2], rendered[3],
        "null and \"null\" must stay distinct"
    );
    // E4: non-model off-record key names the key.
    let thought_result =
        ok_result.replacen(r#""type":"result""#, r#""type":"result","thought":"x""#, 1);
    let (f, _) = fold_lines_for(&[thought_result.as_bytes()], pin);
    let err = f.finish(0, b"", &[]).err().unwrap();
    assert!(
        matches!(
            &err,
            fold::Error::MalformedRow {
                kind,
                detail: fold::MalformedDetail::UnexpectedKey { key },
                ..
            } if kind == "result" && key == "thought"
        ),
        "{thought_result}: {err:?}"
    );
    assert!(err.to_string().contains("'thought'"), "{err}");

    assert_f3_one_of_key_errors(pin);

    // C4: object message on error refuses as MalformedRow.
    for row in [
        r#"{"type":"error","message":{}}"#,
        r#"{"type":"error","message":{"model":"grok-4.7"}}"#,
    ] {
        let err = fold_prefix_row(prefix, row.as_bytes(), last, pin);
        assert!(
            matches!(err, fold::Error::MalformedRow { ref kind, .. } if kind == "error"),
            "{row}: {err:?}"
        );
    }

    // D1/R4: messages-format result rows (carrying modelUsage) are refused as MalformedRow;
    // session history requires the mapped id and refuses the request alias.
    let smj = String::from_utf8(record("l1-served-4.6-messages.ndjson")).unwrap();
    let msg_res = smj.lines().last().unwrap();
    assert!(matches!(
        fold_str_lines(&[msg_res], pin).finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "result"
    ));
    let alias_hist = "{\"type\":\"assistant\",\"content\":\"ok\",\"model_id\":\"grok-4.7\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\"}\n";
    assert!(matches!(
        session::check_history(alias_hist.as_bytes(), SERVED, &BTreeMap::new()),
        Err(session::Error::Model { observed, expected })
            if observed == "grok-4.7" && expected == SERVED
    ));
    let served_hist = format!(
        "{{\"type\":\"assistant\",\"content\":\"ok\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\"}}\n"
    );
    session::check_history(served_hist.as_bytes(), SERVED, &BTreeMap::new()).unwrap();
}

#[test]
fn grok_launch_refusal_matches_only_recorded_first_line_shape() {
    let leading_blank = Fold::new(default_pin())
        .finish(1, b"\n  \nError: Not signed in.\n", &[])
        .err()
        .unwrap();
    assert!(leading_blank.is_pre_session(), "{leading_blank:?}");
    assert!(matches!(
        leading_blank,
        fold::Error::LaunchRefusal { first_line, .. } if first_line == "Error: Not signed in."
    ));

    let blank_only = Fold::new(default_pin())
        .finish(1, b"\n  \n", &[])
        .err()
        .unwrap();
    assert!(!blank_only.is_pre_session(), "{blank_only:?}");
    assert!(matches!(
        blank_only,
        fold::Error::Exit { first_line, .. } if first_line == "no stderr"
    ));

    for (label, stderr) in [
        (
            "marker on later line",
            "warning: starting\nError: Not signed in.\n",
        ),
        (
            "flag marker on later line",
            "notice: startup\nerror: unexpected argument '--foo'\n",
        ),
        ("no prefix Not signed in", "Not signed in.\n"),
        (
            "no prefix unexpected argument",
            "unexpected argument '--foo'\n",
        ),
        ("no prefix invalid value", "invalid value 'bogus'\n"),
        (
            "no prefix unknown model",
            "Couldn't set model 'x': Invalid params: \"unknown model id\"\n",
        ),
        ("wrong case prefix lower", "error: Not signed in.\n"),
        ("wrong case prefix upper", "Error: invalid value 'bogus'\n"),
        (
            "extra words after error:",
            "error: something unexpected argument '--foo'\n",
        ),
        (
            "extra words after Error:",
            "Error: failed because unknown model id\n",
        ),
        (
            "unclosed model quote",
            "Error: Couldn't set model 'unclosed\n",
        ),
        (
            "different model error tail",
            "Error: Couldn't set model 'x': timeout\n",
        ),
    ] {
        assert_non_pre_session_exit(label, stderr);
    }

    let fixture = LaunchFixture::new();
    for (name, stderr_cmd, expected) in [
        (
            "fake-later-line-marker",
            "printf 'warning: starting\\nError: Not signed in.\\n' >&2",
            "warning: starting",
        ),
        (
            "fake-no-prefix-marker",
            "printf 'Not signed in.\\n' >&2",
            "Not signed in.",
        ),
    ] {
        let script = format!("#!/bin/sh\n{stderr_cmd}\nexit 1\n");
        assert_lost_script(&fixture, name, &script, expected);
    }
}

#[test]
fn grok_counterless_success_result_marks_work_and_parks_as_lost() {
    let t1 = String::from_utf8(record("t1.ndjson")).unwrap();
    let init = t1.lines().next().unwrap();
    let mut result_val: Value = serde_json::from_str(t1.lines().last().unwrap()).unwrap();
    result_val["usage"]["outputTokens"] = json!(0);
    let counterless = serde_json::to_string(&result_val).unwrap();
    let err_row = String::from_utf8(record("ctx-extraction-prompt-refused-403.ndjson")).unwrap();
    let err_row = err_row.trim();

    let fold = fold_str_lines(&[init, &counterless, err_row], default_pin());
    assert!(fold.worked());

    let fixture = LaunchFixture::new();
    let script = format!("#!/bin/sh\ncat <<'EOF'\n{init}\n{counterless}\n{err_row}\nEOF\nexit 1\n");
    assert_lost_script(&fixture, "fake-counterless-result-then-err", &script, "403");
}

#[test]
fn grok_classifies_raw_stderr_before_masking_carried_text() {
    let store = tempfile::NamedTempFile::new().unwrap();
    fs::write(
        store.path(),
        "GROK_MARKER_SECRET=Not signed in.\nGROK_PROVIDER_SECRET=permission-denied\n",
    )
    .unwrap();
    let bindings = secret::resolve_bindings(
        store.path(),
        &["GROK_MARKER_SECRET".into(), "GROK_PROVIDER_SECRET".into()],
    )
    .unwrap();

    let no_cred = record("l1-err-no-credential.stderr");
    let err = Fold::new(default_pin())
        .finish(1, &no_cred, &bindings)
        .err()
        .unwrap();
    assert!(err.is_pre_session(), "{err:?}");
    assert!(
        matches!(&err, fold::Error::LaunchRefusal { first_line, .. }
            if first_line.contains("[secret:GROK_MARKER_SECRET]") && !first_line.contains("Not signed in.")),
        "{err:?}"
    );
    let words = refused(err, 1, LaunchTerminal::Cold, &bindings)
        .refusal
        .unwrap()
        .words()
        .to_owned();
    assert!(
        words.contains("[secret:GROK_MARKER_SECRET]") && !words.contains("Not signed in."),
        "{words}"
    );

    let err_403 = record("ctx-extraction-prompt-refused-403.stderr");
    let perr = Fold::new(default_pin())
        .finish(1, &err_403, &bindings)
        .err()
        .unwrap();
    assert!(
        matches!(&perr, fold::Error::Provider { status: Some(403), first_line, .. }
            if first_line.contains("[secret:GROK_PROVIDER_SECRET]") && !first_line.contains("permission-denied")),
        "{perr:?}"
    );
}

#[test]
fn grok_invalid_utf8_in_provider_stderr_parks_as_lost_and_masks_evidence() {
    let store = tempfile::NamedTempFile::new().unwrap();
    fs::write(store.path(), "GROK_TEST_SECRET=Internal error\n").unwrap();
    let bindings = secret::resolve_bindings(store.path(), &["GROK_TEST_SECRET".into()]).unwrap();
    let mut stderr = record("ctx-extraction-prompt-refused-403.stderr");
    let message = b"permission-denied";
    let offset = stderr
        .windows(message.len())
        .position(|part| part == message)
        .unwrap();
    stderr[offset] = 0xff;

    let err = Fold::new(default_pin())
        .finish(1, &stderr, &bindings)
        .err()
        .unwrap();
    assert!(!err.is_pre_session(), "{err:?}");
    assert!(matches!(&err, fold::Error::Exit { code: 1, first_line, .. }
        if first_line == "Error: [secret:GROK_TEST_SECRET]: {"));
    assert!(!err.to_string().contains("Internal error"));

    let fixture = LaunchFixture::new();
    fs::write(fixture.workdir.join("stderr"), stderr).unwrap();
    assert_lost_script(
        &fixture,
        "fake-invalid-utf8-provider",
        "#!/bin/sh\ncat stderr >&2\nexit 1\n",
        "grok launch exited 1",
    );
}

#[test]
fn grok_positional_spawn_error_is_refused() {
    let (_, last) = split_record("seat-hook-gate.ndjson");
    let mut row = find_seat_row("\"shellToolCall\"", "\"spawnError\"");
    let denial = &mut row["tool_call"]["shellToolCall"]["result"]["spawnError"];
    *denial = json!([denial["command"], denial["error"]]);
    assert_malformed_row(&row.to_string(), &last, "tool_call");
}

#[test]
fn grok_positional_rows_and_nested_messages_are_refused() {
    let (_, last) = split_record("t1.ndjson");
    for (row, expected_kind) in [
        (br#"["user"]"#.as_slice(), None),
        (br#"{}"#.as_slice(), None),
        (
            br#"{"type":"user","model":"different","model":"grok-4.7-build"}"#.as_slice(),
            None,
        ),
        (
            br#"{"type":"assistant","message":["grok-4.7"]}"#.as_slice(),
            Some("assistant"),
        ),
        (
            br#"{"type":"assistant","message":{"model":"grok-4.7","unexpected":true}}"#.as_slice(),
            Some("assistant"),
        ),
        (
            br#"{"type":"assistant","unexpected":true}"#.as_slice(),
            Some("assistant"),
        ),
        (br#"{"type":"assistant","model":null}"#.as_slice(), Some("assistant")),
        (br#"{"type":"tool_call","subtype":{"completed":null},"tool_call":{"function":{"name":"write"}}}"#.as_slice(), Some("tool_call")),
        (br#"{"type":"tool_call","subtype":"unknown","tool_call":{"function":{"name":"write"}}}"#.as_slice(), Some("tool_call")),
    ] {
        let (fold, _) = fold_lines_for(&[row, &last], default_pin());
        let kind = match fold.finish(0, b"", &[]) {
            Err(fold::Error::UnreadableRow { line: 1 }) => None,
            Err(fold::Error::MalformedRow { line: 1, kind, .. }) => Some(kind),
            _ => panic!(
                "expected a row decoding refusal for {}",
                String::from_utf8_lossy(row)
            ),
        };
        assert_eq!(kind.as_deref(), expected_kind);
    }
}

#[test]
fn grok_thinking_model_mismatch_refuses_with_matching_history() {
    let (prefix, last) = split_record("l1-cold-toolless.ndjson");
    let pin = default_pin();
    let finish = fold_record("l1-cold-toolless.ndjson")
        .finish(0, b"", &[])
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    fs::write(history_path(root.path(), &finish.session), record(HISTORY)).unwrap();
    finish.verify(root.path(), pin).unwrap();

    let mut rows: Vec<Value> = prefix
        .iter()
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect();
    rows.iter_mut()
        .find(|row| row["type"] == "thinking")
        .unwrap()["model"] = json!("grok-4.6-build");
    let encoded = rows
        .into_iter()
        .map(|row| row.to_string())
        .collect::<Vec<_>>();
    let (fold, _) = fold_with(pin, |fold, collect| {
        for row in &encoded {
            fold.read(row.as_bytes(), collect);
        }
        fold.read(&last, collect);
    });
    let err = fold.finish(0, b"", &[]).err().unwrap();
    assert_unexpected_model_key(&err, "thinking", r#""grok-4.6-build""#, "thinking model");
}

fn assert_malformed_row(row: &str, last: &[u8], expected_kind: &str) {
    assert_malformed_bytes(row.as_bytes(), last, expected_kind);
}

fn find_seat_row(needle_a: &str, needle_b: &str) -> Value {
    let seat = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let line = seat
        .lines()
        .find(|line| line.contains(needle_a) && line.contains(needle_b))
        .unwrap();
    serde_json::from_str(line).unwrap()
}

#[test]
fn grok_tool_result_schema_refuses_positional_arrays_and_extra_keys() {
    let (_, last) = split_record("seat-hook-gate.ndjson");
    let shell_ok = find_seat_row("\"shellToolCall\"", "\"success\"");
    let write_ok = find_seat_row("\"write\"", "\"EditsApplied\"");

    let mut shell_cases = vec![
        shell_ok.clone(),
        shell_ok.clone(),
        shell_ok.clone(),
        shell_ok.clone(),
        shell_ok.clone(),
        shell_ok.clone(),
        shell_ok.clone(),
    ];
    shell_cases[0]["tool_call"]["shellToolCall"]["result"]["success"] =
        json!(["ls -1", "out", false, "3"]);
    shell_cases[1]["tool_call"]["shellToolCall"]["result"]["success"]["extra"] = json!(1);
    shell_cases[2]["tool_call"]["shellToolCall"]["result"] =
        json!({"failure": ["cmd", 1, "err", false, "3"]});
    shell_cases[3]["tool_call"]["shellToolCall"]["result"] =
        json!({"failure": {"command": "cmd", "exitCode": 1, "extra": 1}});
    shell_cases[4]["tool_call"]["shellToolCall"]["args"] = json!(["ls -1", "list"]);
    shell_cases[5]["tool_call"]["shellToolCall"]["args"]["description"] = json!(null);
    shell_cases[6]["tool_call"]["startedAtMs"] = json!(12345);
    for case in shell_cases {
        assert_malformed_row(&case.to_string(), &last, "tool_call");
    }

    let mut fn_cases = vec![
        write_ok.clone(),
        write_ok.clone(),
        write_ok.clone(),
        write_ok.clone(),
        write_ok.clone(),
        write_ok.clone(),
        write_ok.clone(),
    ];
    fn_cases[0]["tool_call"]["function"]["result"]["success"] = json!(["SearchReplace", {}]);
    fn_cases[1]["tool_call"]["function"]["result"]["success"]["EditsApplied"]["edits"]["details"]
        [0]["extra"] = json!(1);
    fn_cases[2]["tool_call"]["function"]["result"]["success"]["EditsApplied"]["edits"]["details"]
        [0] = json!(["", 1, "hi", 1, "", "", ""]);
    fn_cases[3]["tool_call"]["function"]["result"]["success"] = json!({
        "type": "ListDir",
        "Content": {"content": "a", "absolute_root_path": "/", "extra": 1}
    });
    fn_cases[4]["tool_call"]["function"]["result"]["success"] = json!({
        "type": "MCP",
        "tool_name": "t",
        "server_name": "s",
        "output": ["ok"]
    });
    fn_cases[5]["tool_call"]["function"]["result"]["error"] = json!([
        {"type": "content", "content": {"type": "text", "text": "err", "extra": 1}}
    ]);
    fn_cases[6]["tool_call"]["function"]["result"]["error"] =
        json!({"error": "e", "message": "m", "extra": 1});
    for case in fn_cases {
        assert_malformed_row(&case.to_string(), &last, "tool_call");
    }

    for bad_read in [
        r#"{"type":"tool_call","subtype":"completed","call_id":"r1","tool_call":{"readToolCall":{"args":{"path":"a","limit":"5"}}}}"#,
        r#"{"type":"tool_call","subtype":"completed","call_id":"r2","tool_call":{"readToolCall":{"result":{"success":["hi","a",1]}}}}"#,
        r#"{"type":"tool_call","subtype":"completed","call_id":"r3","tool_call":{"readToolCall":{"result":{"success":{"content":"hi","extra":1}}}}}"#,
        r#"{"type":"tool_call","subtype":"completed","call_id":"r4","tool_call":{"readToolCall":{"result":{"error":{"errorMessage":"no","extra":1}}}}}"#,
    ] {
        assert_malformed_row(bad_read, &last, "tool_call");
    }

    assert!(matches!(
        fold_record("l1-sandbox-enabled.ndjson").finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { kind, .. }) if kind == "tool_call"
    ));
    for rec in [
        "l1-fmt-streaming-messages-json.ndjson",
        "l1-served-4.6-messages.ndjson",
    ] {
        assert!(
            matches!(
                fold_record(rec).finish(0, b"", &[]),
                Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "system"
            ),
            "{rec}"
        );
    }
    assert!(matches!(
        fold_record("iso-08-engine-agent-call.ndjson").finish(0, b"", &[]),
        Err(fold::Error::UnadmittedTool(tool)) if tool == "search_tool"
    ));
}

#[test]
fn grok_row_schemas_refuse_nested_arrays_extra_keys_and_wrong_types() {
    let (_, last) = split_record("t1.ndjson");
    let cases: [(&str, &str); 18] = [
        (
            r#"{"type":"system","subtype":"init","mcp_servers":[{"name":"s","status":"pending","extra":1}]}"#,
            "system",
        ),
        (
            r#"{"type":"system","subtype":"init","mcp_servers":[["s","pending"]]}"#,
            "system",
        ),
        (
            r#"{"type":"system","subtype":"init","tools":[123]}"#,
            "system",
        ),
        (
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"hi","extra":1}]}}"#,
            "user",
        ),
        (
            r#"{"type":"user","message":{"role":"user","content":[["text","hi"]]}}"#,
            "user",
        ),
        (r#"{"type":"user","parent_tool_use_id":"not-null"}"#, "user"),
        (
            r#"{"type":"thinking","subtype":"delta","timestamp_ms":"not-int"}"#,
            "thinking",
        ),
        (
            r#"{"type":"thinking","subtype":"delta","text":["chunk"]}"#,
            "thinking",
        ),
        (
            r#"{"type":"assistant","message":{"role":"assistant","usage":[1,2,3,4]}}"#,
            "assistant",
        ),
        (
            r#"{"type":"assistant","message":{"role":"assistant","usage":{"input_tokens":1,"extra":1}}}"#,
            "assistant",
        ),
        (
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"1","name":"run_terminal_command","input":{"command":"ls","extra":1}}]}}"#,
            "assistant",
        ),
        (
            r#"{"type":"assistant","message":{"role":"assistant","stop_sequence":"stop"}}"#,
            "assistant",
        ),
        (
            r#"{"type":"result","subtype":"success","is_error":false,"result":"ok","usage":[1,2]}"#,
            "result",
        ),
        (
            r#"{"type":"result","subtype":"success","is_error":false,"result":"ok","usage":{"server_tool_use":{"web_search_requests":0,"extra":1}}}"#,
            "result",
        ),
        (
            r#"{"type":"result","subtype":"success","is_error":false,"result":"ok","modelUsage":[]}"#,
            "result",
        ),
        (
            r#"{"type":"result","subtype":"success","is_error":false,"result":"ok","modelUsage":{"grok-4.7-build":[1]}}"#,
            "result",
        ),
        (
            r#"{"type":"result","subtype":"success","is_error":false,"result":"ok","total_cost_usd":"0.01"}"#,
            "result",
        ),
        (r#"{"type":"error","cwd":123,"message":"err"}"#, "error"),
    ];
    for (row, expected_kind) in cases {
        assert_malformed_row(row, &last, expected_kind);
    }

    for bad_history in [
        r#"{"type":"assistant","model_id":"grok-4.7-build","tool_calls":[{"id":"1","name":"write","arguments":"{}","extra":1}]}"#,
        r#"{"type":"assistant","model_id":"grok-4.7-build","tool_calls":[["1","write","{}"]]}"#,
        r#"{"type":"user","content":[{"type":"text","text":"hi","extra":1}]}"#,
        r#"{"type":"user","content":[["text","hi"]]}"#,
        r#"{"type":"reasoning","summary":[{"type":"summary_text","text":"t","extra":1}]}"#,
        r#"{"type":"tool_result","tool_call_id":123,"content":"ok"}"#,
        r#"{"type":"system","content":["not-str"]}"#,
    ] {
        let history =
            format!("{bad_history}\n{{\"type\":\"assistant\",\"model_id\":\"{SERVED}\"}}\n");
        assert!(
            matches!(
                session::check_history(Cursor::new(history.as_bytes()), SERVED, &BTreeMap::new()),
                Err(session::Error::History(_))
            ),
            "expected History error for {bad_history}"
        );
    }

    let extra_env = b"Error: Internal error: {\n  \"http_status\": 403,\n  \"message\": \"denied\",\n  \"extra\": 1\n}\n";
    let err = Fold::new(default_pin())
        .finish(1, extra_env, &[])
        .err()
        .unwrap();
    assert!(!err.is_pre_session(), "{err:?}");
    assert!(matches!(err, fold::Error::Exit { code: 1, .. }), "{err:?}");
}

#[test]
fn grok_refusal_on_clean_exit_honors_delivered_result_file() {
    let fixture = LaunchFixture::new();
    let plan = fixture
        .stage(
            &["-m", MODEL, "--reasoning-effort", "high"],
            Path::new("/engine/brokkr"),
        )
        .unwrap();
    let rec_403 = String::from_utf8(record("ctx-extraction-prompt-refused-403.ndjson")).unwrap();
    let result_path = fixture.workdir.join("result.json");
    let input = json!({"result_path": result_path});
    let clean_turn = crate::adapters::stream_turn::Turn {
        exit_code: 0,
        clean: true,
        unread: false,
        captured: crate::adapters::stderr::CapturedStderr::for_test(
            crate::adapters::spawn::StderrEnd::Eof,
        ),
    };

    // Without a delivered result file: stays a pre-session refusal and keeps exit_code 0.
    let absent_fold = fold_str_lines(&[rec_403.trim()], default_pin());
    let inv = settle(
        absent_fold,
        &plan,
        &clean_turn,
        &input,
        None,
        &[],
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(inv.exit_code, 0);
    assert_eq!(inv.result_exists, Some(false));
    let refusal = inv
        .refusal
        .expect("pre-session refusal without result file");
    assert_eq!(refusal.status(), Some(403));

    // With a delivered result file on exit 0: the shared wall rejects pre-session fallback (parks as lost).
    fs::write(&result_path, r#"{"result":"complete"}"#).unwrap();
    let delivered_fold = fold_str_lines(&[rec_403.trim()], default_pin());
    let err = settle(
        delivered_fold,
        &plan,
        &clean_turn,
        &input,
        None,
        &[],
        &mut |_| {},
    )
    .err()
    .expect("delivered result behind 403 on exit 0 must not fall back as pre-session");
    assert!(
        matches!(err, DriverError::MaskedGrok(ref msg) if msg.contains("permission-denied")),
        "{err:?}"
    );
}

#[test]
fn grok_stream_must_keep_one_session_id_across_every_row() {
    let pin = default_pin();
    let (prefix, last) = split_record("t1.ndjson");
    let other_session = "01a26aa7-1c00-7da2-81b0-b1cd4d62fe06";

    // Recorded single-session stream answers and records that session id.
    let ok = fold_record("t1.ndjson").finish(0, b"", &[]).unwrap();
    assert_eq!(ok.answer, "pong");
    assert_eq!(ok.session, ID);

    // Init/user/assistant on session A, result on session B -> refused.
    let mut switched: Value = serde_json::from_slice(&last).unwrap();
    switched["session_id"] = json!(other_session);
    let switched_bytes = serde_json::to_vec(&switched).unwrap();
    let (fold, _) = fold_with(pin, |fold, collect| {
        for line in &prefix {
            fold.read(line, collect);
        }
        fold.read(&switched_bytes, collect);
    });
    let err = fold.finish(0, b"", &[]).err().unwrap();
    assert!(
        matches!(
            &err,
            fold::Error::Session(session::Error::SessionMismatch { first, observed })
                if first == ID && observed == other_session
        ),
        "{err:?}"
    );
    assert!(err.to_string().contains(ID) && err.to_string().contains(other_session));

    // --output-format json document with sessionId is refused as MalformedRow (C1).
    let json_row: Value = serde_json::from_slice(&record("l1-served-default.json")).unwrap();
    let mut json_fold = Fold::new(pin);
    json_fold.read(&serde_json::to_vec(&json_row).unwrap(), &mut |_| {});
    assert!(matches!(
        json_fold.finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "result"
    ));

    // Result without required session_id refuses as MalformedRow (C1).
    let mut no_sid: Value = serde_json::from_slice(&last).unwrap();
    no_sid.as_object_mut().unwrap().remove("session_id");
    let no_sid_bytes = serde_json::to_vec(&no_sid).unwrap();
    let (fold, _) = fold_with(pin, |fold, collect| {
        for line in &prefix {
            fold.read(line, collect);
        }
        fold.read(&no_sid_bytes, collect);
    });
    assert!(matches!(
        fold.finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { kind, .. }) if kind == "result"
    ));
}

static F3_INNER_A: wire::Schema = wire::Schema::Object(&[wire::req!("a", &wire::Schema::Str)]);
static F3_INNER_B: wire::Schema = wire::Schema::Object(&[wire::req!("a", &wire::Schema::Uint)]);
static F3_INNER_C: wire::Schema = wire::Schema::Object(&[wire::req!("b", &wire::Schema::Str)]);
static F3_OUTER_A: &[wire::FieldSchema] = &[wire::req!("inner", &F3_INNER_A)];
static F3_OUTER_B: &[wire::FieldSchema] = &[wire::req!("inner", &F3_INNER_B)];
static F3_OUTER_C: &[wire::FieldSchema] = &[wire::req!("inner", &F3_INNER_C)];
static F3_OBJ_A: wire::Schema = wire::Schema::Object(F3_OUTER_A);
static F3_OBJ_B: wire::Schema = wire::Schema::Object(F3_OUTER_B);
static F3_OBJ_C: wire::Schema = wire::Schema::Object(F3_OUTER_C);
static F3_PAIR_AB: wire::Schema = wire::Schema::OneOf(&[&F3_OBJ_A, &F3_OBJ_B]);
static F3_PAIR_AC: wire::Schema = wire::Schema::OneOf(&[&F3_OBJ_A, &F3_OBJ_C]);
static F3_MIXED_STR: wire::Schema = wire::Schema::OneOf(&[&wire::Schema::Str, &F3_OBJ_A]);

fn assert_f3_one_of_key_errors(pin: Pin) {
    // F3: thought added inside seat-hook-gate.ndjson:12's ls success survives OneOf and names 'thought'.
    let seat_text = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let lines: Vec<&str> = seat_text.lines().collect();
    let mut ls_thought: Value = serde_json::from_str(lines[11]).unwrap();
    ls_thought["tool_call"]["shellToolCall"]["result"]["success"]["thought"] = json!("x");
    let raw = serde_json::to_vec(&ls_thought).unwrap();
    let mut f = Fold::new(pin);
    for (idx, line) in lines.iter().enumerate() {
        let bytes = if idx == 11 {
            raw.as_slice()
        } else {
            line.as_bytes()
        };
        f.read(bytes, &mut |_| {});
    }
    let err = f.finish(0, b"", &[]).err().unwrap();
    assert!(
        matches!(
            &err,
            fold::Error::MalformedRow {
                line: 12,
                kind,
                detail: fold::MalformedDetail::UnexpectedKey { key },
            } if kind == "tool_call" && key == "thought"
        ),
        "{err:?}"
    );
    assert!(err.to_string().contains("'thought'"), "{err}");

    // F3 + F4: model inside OneOf success preserves both key and exact JSON value type.
    for (val, expected_json) in [(json!(42), "42"), (json!("42"), r#""42""#)] {
        let mut ls_model: Value = serde_json::from_str(lines[11]).unwrap();
        ls_model["tool_call"]["shellToolCall"]["result"]["success"]["model"] = val;
        let raw_model = serde_json::to_vec(&ls_model).unwrap();
        let (fm, _) = fold_lines_for(&[&raw_model], pin);
        assert!(matches!(
            fm.finish(0, b"", &[]),
            Err(fold::Error::MalformedRow {
                line: 1,
                kind,
                detail: fold::MalformedDetail::UnexpectedModelKey {
                    key,
                    observed,
                    expected
                },
            }) if kind == "tool_call"
                && key == "model"
                && observed == expected_json
                && expected == SERVED
        ));
    }

    // F3: direct OneOf branch coverage (non-object, mixed keys, non-Object arm, shared/divergent nested keys).
    assert!(matches!(F3_PAIR_AB.check("[]"), Err(wire::Error::Value)));
    assert!(matches!(
        F3_MIXED_STR.check(r#"{"thought":"x"}"#),
        Err(wire::Error::Key { ref key, ref value }) if key == "thought" && value == r#""x""#
    ));
    assert!(matches!(
        F3_MIXED_STR.check(r#"{"inner":{"thought":"x"}}"#),
        Err(wire::Error::Key { ref key, ref value }) if key == "thought" && value == r#""x""#
    ));
    assert!(matches!(
        F3_PAIR_AB.check(r#"{"inner":{"a":"ok","thought":"x"}}"#),
        Err(wire::Error::Value)
    ));
    assert!(matches!(
        F3_PAIR_AB.check(r#"{"inner":{"thought":"x"}}"#),
        Err(wire::Error::Key { ref key, ref value }) if key == "thought" && value == r#""x""#
    ));
    assert!(matches!(
        F3_PAIR_AC.check(r#"{"inner":{"a":"ok","b":"ok"}}"#),
        Err(wire::Error::Value)
    ));
    let mut mixed_keys: Value = serde_json::from_str(lines[11]).unwrap();
    mixed_keys["tool_call"]["shellToolCall"]["result"] =
        json!({"isBackground": false, "spawnError": {}});
    let raw_mixed = serde_json::to_vec(&mixed_keys).unwrap();
    let (fx, _) = fold_lines_for(&[&raw_mixed], pin);
    assert!(matches!(
        fx.finish(0, b"", &[]),
        Err(fold::Error::MalformedRow {
            line: 1,
            kind,
            detail: fold::MalformedDetail::Decode,
        }) if kind == "tool_call"
    ));
}

fn finish_stderr_lost(stderr: &[u8], bindings: &[secret::BoundSecret]) -> fold::Error {
    let err = Fold::new(default_pin())
        .finish(1, stderr, bindings)
        .err()
        .unwrap();
    assert!(!err.is_pre_session(), "{err:?}");
    err
}

fn fold_result_with_model(ok_result: &str, raw_model_json: &str) -> fold::Error {
    let row = ok_result.replacen(
        r#""type":"result""#,
        &format!(r#""type":"result","model":{raw_model_json}"#),
        1,
    );
    let (f, _) = fold_lines_for(&[row.as_bytes()], default_pin());
    f.finish(0, b"", &[]).err().unwrap()
}

#[test]
fn grok_j1_ansi_wrapped_envelopes_park_as_lost_while_carried_text_strips_ansi() {
    let store = tempfile::NamedTempFile::new().unwrap();
    fs::write(
        store.path(),
        "GROK_ANSI_SECRET=permission-denied\nGROK_LOGIN_SECRET=Not signed in.\n",
    )
    .unwrap();
    let bindings = secret::resolve_bindings(
        store.path(),
        &["GROK_ANSI_SECRET".into(), "GROK_LOGIN_SECRET".into()],
    )
    .unwrap();

    // J1: recorded 403 stderr wrapped in ANSI colour codes (whole envelope or inside JSON) parks as lost.
    let raw_403 = String::from_utf8(record("ctx-extraction-prompt-refused-403.stderr")).unwrap();
    let whole_coloured = format!("\x1b[31m{raw_403}\x1b[0m");
    let json_coloured = raw_403.replacen(
        "\"http_status\": 403",
        "\x1b[31m\"http_status\": 403\x1b[0m",
        1,
    );
    for coloured in [&whole_coloured, &json_coloured] {
        let err = finish_stderr_lost(coloured.as_bytes(), &bindings);
        assert!(
            matches!(&err, fold::Error::Exit { code: 1, first_line, .. } if !first_line.contains('\x1b')),
            "{err:?}"
        );
        let words = masked_words(&err, &bindings);
        assert!(
            !words.contains('\x1b') && !words.contains("permission-denied"),
            "{words}"
        );
    }

    let fixture = LaunchFixture::new();
    fs::write(fixture.workdir.join("stderr-403-ansi"), &json_coloured).unwrap();
    assert_lost_script(
        &fixture,
        "fake-ansi-403-stderr",
        "#!/bin/sh\ncat stderr-403-ansi >&2\nexit 1\n",
        "grok launch exited 1",
    );

    // J1: ANSI-wrapped launch refusal stderr is not classified as LaunchRefusal, yet carried text strips ANSI.
    let raw_no_cred = String::from_utf8(record("l1-err-no-credential.stderr")).unwrap();
    let coloured_no_cred = format!("\x1b[31m{raw_no_cred}\x1b[0m");
    let err = finish_stderr_lost(coloured_no_cred.as_bytes(), &bindings);
    assert!(
        matches!(
            &err,
            fold::Error::Exit { code: 1, first_line, .. }
                if !first_line.contains('\x1b')
                    && first_line.contains("[secret:GROK_LOGIN_SECRET]")
                    && !first_line.contains("Not signed in.")
        ),
        "{err:?}"
    );

    // J1: colourised JSON inside an error row is not parsed as a provider status,
    // while an uncoloured error row carrying ANSI inside its message field strips ANSI on output.
    let raw_row = String::from_utf8(record("ctx-extraction-prompt-refused-403.ndjson")).unwrap();
    let coloured_row =
        raw_row
            .trim()
            .replacen("Internal error: {", "Internal error: \\u001b[31m{", 1);
    let err = fold_str_lines(&[&coloured_row], default_pin())
        .finish(1, b"", &bindings)
        .err()
        .unwrap();
    assert_eq!(err.status(), None, "{err:?}");
    assert!(!err.to_string().contains('\x1b'), "{err}");

    let ansi_in_msg = raw_row.trim().replacen(
        "permission-denied",
        "\\\\u001b[31mpermission-denied\\\\u001b[0m",
        1,
    );
    let err = fold_str_lines(&[&ansi_in_msg], default_pin())
        .finish(1, b"", &bindings)
        .err()
        .unwrap();
    assert!(
        matches!(
            &err,
            fold::Error::Provider { status: Some(403), first_line, .. }
                if !first_line.contains('\x1b')
                    && first_line.contains("[secret:GROK_ANSI_SECRET]")
                    && !first_line.contains("permission-denied")
        ),
        "{err:?}"
    );
}

#[test]
fn grok_j2_blank_error_row_sets_error_state_and_parks_as_lost() {
    let t1 = String::from_utf8(record("t1.ndjson")).unwrap();
    let t1_lines: Vec<&str> = t1.lines().collect();

    for blank in [
        r#"{"type":"error","message":"","cwd":"/tmp"}"#,
        r#"{"type":"error","message":"   \t\n ","cwd":"/tmp"}"#,
    ] {
        // Blank error row before t1's full success stream refuses and is not pre-session.
        let mut stream = Vec::with_capacity(t1_lines.len() + 1);
        stream.push(blank);
        stream.extend(t1_lines.iter().copied());
        let err = fold_str_lines(&stream, default_pin())
            .finish(0, b"", &[])
            .err()
            .unwrap();
        assert!(matches!(err, fold::Error::Reported), "{blank}: {err:?}");
        assert!(!err.is_pre_session(), "{blank}: {err:?}");
        assert_eq!(
            (err.class(), err.status()),
            (crate::RefusalClass::Other, None)
        );
        assert!(err.to_string().contains("error row"), "{err}");

        // Blank error row alone (exit 0 or exit 1, empty stderr) parks as lost, never pre-session.
        let solo_zero = fold_str_lines(&[blank], default_pin())
            .finish(0, b"", &[])
            .err()
            .unwrap();
        assert!(
            matches!(solo_zero, fold::Error::Unfinished(ref last) if last == "error"),
            "exit 0: {solo_zero:?}"
        );
        assert!(!solo_zero.is_pre_session(), "exit 0: {solo_zero:?}");

        let solo_one = fold_str_lines(&[blank], default_pin())
            .finish(1, b"", &[])
            .err()
            .unwrap();
        assert!(
            matches!(solo_one, fold::Error::Reported),
            "exit 1: {solo_one:?}"
        );
        assert!(!solo_one.is_pre_session(), "exit 1: {solo_one:?}");
    }

    // End-to-end: blank error row before t1's success with matching session history still refuses (parks as lost).
    let fixture = LaunchFixture::new();
    let blank_row = r#"{"type":"error","message":"   ","cwd":"/tmp"}"#;
    fs::write(
        fixture.workdir.join("blank-then-t1.ndjson"),
        format!("{blank_row}\n{t1}"),
    )
    .unwrap();
    let history = String::from_utf8(record(HISTORY)).unwrap();
    let session = fold_record("t1.ndjson")
        .finish(0, b"", &[])
        .unwrap()
        .session;
    let script = format!(
        "#!/bin/sh\nmkdir -p \"$HOME/.grok/sessions/ws/{session}\"\ncat > \"$HOME/.grok/sessions/ws/{session}/chat_history.jsonl\" <<'HIST'\n{history}\nHIST\ncat blank-then-t1.ndjson\nexit 0\n"
    );
    assert_lost_script(&fixture, "fake-blank-error-then-t1", &script, "error row");
}

#[test]
fn grok_j2_blank_error_row_with_nonzero_exit_and_refusal_stderr_parks_as_lost() {
    let t1 = String::from_utf8(record("t1.ndjson")).unwrap();
    let init = t1.lines().next().unwrap();

    for blank in [
        r#"{"type":"error","message":"","cwd":"/tmp"}"#,
        r#"{"type":"error","message":"   \t\n ","cwd":"/tmp"}"#,
    ] {
        // Blank error row on nonzero exit with stderr matching any recorded launch refusal
        // or a stderr-only provider envelope still parks as lost (no row provider status).
        for (label, code) in [
            ("l1-err-no-credential", 1),
            ("l1-err-corrupt-credential", 1),
            ("l1-err-bad-flag", 2),
            ("l1-err-bad-format", 2),
            ("l1-err-unknown-model", 1),
            ("ctx-extraction-prompt-refused-403", 1),
        ] {
            let stderr = record(&format!("{label}.stderr"));
            let combined = fold_str_lines(&[blank], default_pin())
                .finish(code, &stderr, &[])
                .err()
                .unwrap();
            assert!(
                matches!(combined, fold::Error::Reported),
                "{blank} + {label} (exit {code}): {combined:?}"
            );
            assert!(
                !combined.is_pre_session(),
                "{blank} + {label} (exit {code}): {combined:?}"
            );
            assert_eq!(
                (combined.class(), combined.status()),
                (crate::RefusalClass::Other, None),
                "{blank} + {label} (exit {code})"
            );
        }

        // Blank error row on exit 0 with stderr-only 403 also parks as lost.
        let stderr_403 = record("ctx-extraction-prompt-refused-403.stderr");
        let zero_403 = fold_str_lines(&[blank], default_pin())
            .finish(0, &stderr_403, &[])
            .err()
            .unwrap();
        assert!(
            matches!(zero_403, fold::Error::Unfinished(ref last) if last == "error"),
            "{zero_403:?}"
        );
        assert!(!zero_403.is_pre_session(), "{zero_403:?}");

        // Blank error row after init on nonzero exit with unknown-model stderr parks as lost.
        let init_and_blank = fold_str_lines(&[init, blank], default_pin())
            .finish(1, &record("l1-err-unknown-model.stderr"), &[])
            .err()
            .unwrap();
        assert!(
            matches!(init_and_blank, fold::Error::Reported),
            "{init_and_blank:?}"
        );
        assert!(!init_and_blank.is_pre_session(), "{init_and_blank:?}");
    }

    // Blank error row plus a recorded provider-status row still preserves the typed row status.
    let rec_429 = String::from_utf8(record("ctx-extraction-prompt-refused-403.ndjson"))
        .unwrap()
        .replace("403", "429");
    let with_status = fold_str_lines(
        &[
            r#"{"type":"error","message":"   ","cwd":"/tmp"}"#,
            rec_429.trim(),
        ],
        default_pin(),
    )
    .finish(1, &record("l1-err-no-credential.stderr"), &[])
    .err()
    .unwrap();
    assert!(with_status.is_pre_session(), "{with_status:?}");
    assert_eq!(
        (with_status.class(), with_status.status()),
        (crate::RefusalClass::RateLimit, Some(429))
    );

    // Genuine launch refusal without a blank error row stays pre-session.
    let genuine = Fold::new(default_pin())
        .finish(1, &record("l1-err-no-credential.stderr"), &[])
        .err()
        .unwrap();
    assert!(genuine.is_pre_session(), "{genuine:?}");
    assert!(matches!(
        genuine,
        fold::Error::LaunchRefusal { code: 1, .. }
    ));

    // End-to-end: blank error row + nonzero exit + launch-refusal stderr parks as lost.
    let fixture = LaunchFixture::new();
    let no_cred_stderr = String::from_utf8(record("l1-err-no-credential.stderr")).unwrap();
    fs::write(fixture.workdir.join("no-cred.stderr"), &no_cred_stderr).unwrap();
    assert_lost_script(
        &fixture,
        "fake-blank-error-launch-stderr",
        "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"error\",\"message\":\" \\t \",\"cwd\":\"/tmp\"}'\ncat no-cred.stderr >&2\nexit 1\n",
        "error row",
    );
}

#[test]
fn grok_j4_long_observed_model_is_bounded_and_keeps_expected_whole() {
    let ok_result = last_line("t1.ndjson");
    let array_200 = serde_json::to_string(&(0..200).collect::<Vec<u32>>()).unwrap();
    let err = fold_result_with_model(&ok_result, &array_200);
    let words = masked_words(&err, &[]);
    assert!(
        words.chars().count() <= crate::REFUSAL_WORDS_LIMIT,
        "len {}: {words}",
        words.chars().count()
    );
    assert!(words.contains("...(truncated)"), "{words}");
    assert!(words.contains(&format!("expected '{SERVED}'")), "{words}");
    assert!(words.contains("observed [0,1,2,3,"), "{words}");

    // End-to-end driver refusal also keeps expected whole.
    let fixture = LaunchFixture::new();
    let row = ok_result.replacen(
        r#""type":"result""#,
        &format!(r#""type":"result","model":{array_200}"#),
        1,
    );
    fs::write(
        fixture.workdir.join("long-model.ndjson"),
        format!("{row}\n"),
    )
    .unwrap();
    assert_lost_script(
        &fixture,
        "fake-long-model-array",
        "#!/bin/sh\ncat long-model.ndjson\nexit 0\n",
        &format!("expected '{SERVED}'"),
    );

    // session::Error::Model also bounds a long observed id and preserves short ones.
    let long_session = fold::Error::Session(session::Error::Model {
        observed: "x".repeat(200),
        expected: SERVED,
    });
    let long_words = masked_words(&long_session, &[]);
    assert!(
        long_words.chars().count() <= crate::REFUSAL_WORDS_LIMIT,
        "{long_words}"
    );
    assert!(long_words.contains("...(truncated)"), "{long_words}");
    assert!(
        long_words.contains(&format!("expected '{SERVED}'")),
        "{long_words}"
    );

    let short_session = fold::Error::Session(session::Error::Model {
        observed: "grok-4.6-build".into(),
        expected: SERVED,
    });
    let short_words = masked_words(&short_session, &[]);
    assert!(!short_words.contains("...(truncated)"), "{short_words}");
    assert!(
        short_words.contains("grok-4.6-build") && short_words.contains(SERVED),
        "{short_words}"
    );

    // A secret spanning the observed truncation boundary is masked before bounding.
    let store = tempfile::NamedTempFile::new().unwrap();
    fs::write(
        store.path(),
        "BOUNDARY_SECRET=boundary-secret-token-value\n",
    )
    .unwrap();
    let bindings = secret::resolve_bindings(store.path(), &["BOUNDARY_SECRET".into()]).unwrap();
    let boundary_str = format!(
        "{}boundary-secret-token-value{}",
        "a".repeat(70),
        "b".repeat(40)
    );
    let berr = fold_result_with_model(&ok_result, &serde_json::to_string(&boundary_str).unwrap());
    let bwords = masked_words(&berr, &bindings);
    assert!(
        !bwords.contains("boundary-secret") && bwords.contains(&format!("expected '{SERVED}'")),
        "{bwords}"
    );
}

fn test_bindings(entries: &[(&str, &str)]) -> Vec<secret::BoundSecret> {
    let store = tempfile::NamedTempFile::new().unwrap();
    let body: String = entries.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    fs::write(store.path(), body).unwrap();
    let names: Vec<String> = entries.iter().map(|(k, _)| (*k).into()).collect();
    secret::resolve_bindings(store.path(), &names).unwrap()
}

#[test]
fn grok_j5_observed_model_decodes_before_masking_unicode_escapes() {
    let bindings = test_bindings(&[
        ("GROK_MODEL_SECRET", "live-model-secret"),
        ("GROK_QUOTED_SECRET", "sec\"ret\\line"),
    ]);
    let ok_result = last_line("t1.ndjson");

    // Bound secret written with non-canonical \uXXXX escapes in a string, nested object, and with escaped quotes.
    for (raw_json, expected_marker, forbidden) in [
        (
            r#""\u006c\u0069\u0076\u0065-model-secret""#,
            "[secret:GROK_MODEL_SECRET]",
            "live-model-secret",
        ),
        (
            r#"{"\u006b":"\u006c\u0069\u0076\u0065-model-secret"}"#,
            "[secret:GROK_MODEL_SECRET]",
            "live-model-secret",
        ),
        (
            r#""sec\u0022ret\u005cline""#,
            "[secret:GROK_QUOTED_SECRET]",
            "sec\\\"ret",
        ),
    ] {
        let err = fold_result_with_model(&ok_result, raw_json);
        let words = masked_words(&err, &bindings);
        assert!(
            words.contains(expected_marker)
                && words.contains(SERVED)
                && !words.contains(forbidden)
                && !words.contains("\\u006c")
                && !words.contains("\\u0022"),
            "raw={raw_json} words={words}"
        );
    }
}

#[test]
fn grok_unexpected_key_out_of_range_json_preserves_diagnostic() {
    let bindings = test_bindings(&[
        ("GROK_MODEL_SECRET", "live-model-secret"),
        ("GROK_QUOTED_SECRET", "sec\"ret\\line"),
    ]);
    let ok_result = last_line("t1.ndjson");

    // Out-of-range JSON numbers on off-record 'model' keep key, observed number, and expected id (E4/F4/J4).
    for raw_num in ["1e999999", "-1.5E+999999"] {
        let err = fold_result_with_model(&ok_result, raw_num);
        assert_unexpected_model_key(&err, "result", raw_num, raw_num);
        let words = masked_words(&err, &bindings);
        assert!(
            words.contains("'model'")
                && words.contains(raw_num)
                && words.contains(&format!("expected '{SERVED}'")),
            "raw={raw_num} words={words}"
        );
    }

    // Short valid JSON objects and arrays containing out-of-range numbers normalize keys and strings,
    // identify the observed value safely without falling back to a placeholder, and mask secrets (E4/F4/J4/J5).
    for (raw_json, expected_canonical, expected_masked, forbidden) in [
        (
            r#"{"\u006b":"\u006c\u0069\u0076\u0065-model-secret","n":1e999999}"#,
            r#"{"k":"live-model-secret","n":1e999999}"#,
            r#"{"k":"[secret:GROK_MODEL_SECRET]","n":1e999999}"#,
            "live-model-secret",
        ),
        (
            r#"["\u006c\u0069\u0076\u0065-model-secret",1e999999]"#,
            r#"["live-model-secret",1e999999]"#,
            r#"["[secret:GROK_MODEL_SECRET]",1e999999]"#,
            "live-model-secret",
        ),
        (
            r#"{"a":[],"b":{},"c":[true,false,null,42,-1.5E+999999]}"#,
            r#"{"a":[],"b":{},"c":[true,false,null,42,-1.5E+999999]}"#,
            r#"{"a":[],"b":{},"c":[true,false,null,42,-1.5E+999999]}"#,
            "<undecodable",
        ),
        (
            r#"{"\u006c\u0069\u0076\u0065-model-secret":{"\u0078":[1e999999]}}"#,
            r#"{"live-model-secret":{"x":[1e999999]}}"#,
            r#"{"[secret:GROK_MODEL_SECRET]":{"x":[1e999999]}}"#,
            "live-model-secret",
        ),
        (
            r#"{"sec\u0022ret\u005cline":["sec\u0022ret\u005cline",1e999999]}"#,
            r#"{"sec\"ret\\line":["sec\"ret\\line",1e999999]}"#,
            r#"{"[secret:GROK_QUOTED_SECRET]":["[secret:GROK_QUOTED_SECRET]",1e999999]}"#,
            r#"sec\"ret"#,
        ),
    ] {
        let err = fold_result_with_model(&ok_result, raw_json);
        assert_unexpected_model_key(&err, "result", expected_canonical, raw_json);
        let words = masked_words(&err, &bindings);
        assert!(
            words.contains("'model'")
                && words.contains(expected_masked)
                && words.contains(&format!("expected '{SERVED}'"))
                && !words.contains(forbidden)
                && !words.contains("\\u006c")
                && !words.contains("\\u006b")
                && !words.contains("\\u0022")
                && !words.contains("<undecodable JSON value>"),
            "raw={raw_json} words={words}"
        );
    }

    // Non-model off-record key with an out-of-range number still names the key (E4).
    let thought_num = ok_result.replacen(
        r#""type":"result""#,
        r#""type":"result","thought":1e999999"#,
        1,
    );
    let (ft, _) = fold_lines_for(&[thought_num.as_bytes()], default_pin());
    assert!(matches!(
        ft.finish(0, b"", &[]),
        Err(fold::Error::MalformedRow {
            kind,
            detail: fold::MalformedDetail::UnexpectedKey { key },
            ..
        }) if kind == "result" && key == "thought"
    ));
}

#[test]
fn grok_unexpected_key_out_of_range_json_bounds_and_surrogates() {
    let bindings = test_bindings(&[
        ("GROK_MODEL_SECRET", "live-model-secret"),
        ("BOUNDARY_SECRET", "boundary-secret-token-value"),
    ]);
    let ok_result = last_line("t1.ndjson");

    // Long scalar and long array with out-of-range numbers bound observed and keep expected whole (J4).
    let long_num = format!("{}e999999", "9".repeat(120));
    let long_words = masked_words(&fold_result_with_model(&ok_result, &long_num), &bindings);
    assert!(
        long_words.chars().count() <= crate::REFUSAL_WORDS_LIMIT
            && long_words.contains("...(truncated)")
            && long_words.contains(&format!("expected '{SERVED}'")),
        "{long_words}"
    );

    let mut big_items = vec!["1e999999".to_owned()];
    big_items.extend((0..200).map(|n| n.to_string()));
    let big_array = format!("[{}]", big_items.join(","));
    let big_words = masked_words(&fold_result_with_model(&ok_result, &big_array), &bindings);
    assert!(
        big_words.chars().count() <= crate::REFUSAL_WORDS_LIMIT
            && big_words.contains("observed [1e999999,0,1,2,")
            && big_words.contains("...(truncated)")
            && big_words.contains(&format!("expected '{SERVED}'")),
        "{big_words}"
    );

    // Compound object with out-of-range number and a \u-escaped secret spanning the 80-char boundary
    // masks the secret before bounding and keeps the expected served id whole (J4/J5).
    let boundary_obj = format!(
        r#"{{"\u0061":"{}\u0062oundary-secret-token-value{}","n":1e999999}}"#,
        "x".repeat(65),
        "y".repeat(40)
    );
    let boundary_words = masked_words(
        &fold_result_with_model(&ok_result, &boundary_obj),
        &bindings,
    );
    assert!(
        boundary_words.chars().count() <= crate::REFUSAL_WORDS_LIMIT
            && boundary_words.contains("...(truncated)")
            && boundary_words.contains(&format!("expected '{SERVED}'"))
            && !boundary_words.contains("boundary-secret")
            && !boundary_words.contains("\\u0062"),
        "{boundary_words}"
    );

    // Lone surrogates cannot decode to UTF-8 strings: never print raw untrusted JSON, use placeholder.
    for (surrogate_json, expected_obs) in [
        (
            r#""\uD800\u006c\u0069\u0076\u0065-model-secret""#,
            "<undecodable JSON value>",
        ),
        (
            r#"{"\uD800\u006c\u0069\u0076\u0065-model-secret":1e999999}"#,
            "<undecodable JSON value>",
        ),
        (
            r#"["\uD800\u006c\u0069\u0076\u0065-model-secret",1e999999]"#,
            "[<undecodable JSON value>,1e999999]",
        ),
    ] {
        let err = fold_result_with_model(&ok_result, surrogate_json);
        assert_unexpected_model_key(&err, "result", expected_obs, surrogate_json);
        let words = masked_words(&err, &bindings);
        assert!(
            words.contains(expected_obs)
                && words.contains(&format!("expected '{SERVED}'"))
                && !words.contains("live-model-secret")
                && !words.contains("\\u006c")
                && !words.contains("\\uD800"),
            "raw={surrogate_json} words={words}"
        );
    }

    // Nested unexpected model key inside a OneOf shell success object also normalizes and masks.
    let gate = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let ls_line = gate.lines().nth(11).unwrap();
    let nested = ls_line.replacen(
        r#""success":{"#,
        r#""success":{"model":{"\u006b":"\u006c\u0069\u0076\u0065-model-secret","n":1e999999},"#,
        1,
    );
    let (fnest, _) = fold_lines_for(&[nested.as_bytes()], default_pin());
    let nest_err = fnest.finish(0, b"", &[]).err().unwrap();
    assert_unexpected_model_key(
        &nest_err,
        "tool_call",
        r#"{"k":"live-model-secret","n":1e999999}"#,
        "OneOf nested",
    );
    let nest_words = masked_words(&nest_err, &bindings);
    assert!(
        nest_words.contains(r#"{"k":"[secret:GROK_MODEL_SECRET]","n":1e999999}"#)
            && nest_words.contains(&format!("expected '{SERVED}'"))
            && !nest_words.contains("live-model-secret"),
        "{nest_words}"
    );
}

#[test]
fn grok_round16_blank_and_nonblank_error_rows_park_as_lost_in_either_order() {
    let blank = r#"{"type":"error","message":"   ","cwd":"/tmp"}"#;
    let nonblank = r#"{"type":"error","message":"stream closed","cwd":"/tmp"}"#;
    let no_credential = record("l1-err-no-credential.stderr");

    for rows in [[blank, nonblank], [nonblank, blank]] {
        let mut fold = Fold::new(default_pin());
        for row in rows {
            fold.read(row.as_bytes(), &mut |_| {});
        }
        assert!(!fold.worked(), "{rows:?}");

        let exit_zero = fold_str_lines(&rows, default_pin())
            .finish(0, b"", &[])
            .err()
            .unwrap();
        assert!(
            matches!(exit_zero, fold::Error::Unfinished(ref last) if last == "error"),
            "{rows:?}: {exit_zero:?}"
        );
        assert!(!exit_zero.is_pre_session(), "{rows:?}: {exit_zero:?}");

        let exit_one = fold_str_lines(&rows, default_pin())
            .finish(1, b"", &[])
            .err()
            .unwrap();
        assert!(
            matches!(exit_one, fold::Error::Reported),
            "{rows:?}: {exit_one:?}"
        );
        assert!(!exit_one.is_pre_session(), "{rows:?}: {exit_one:?}");
        assert_eq!(
            (exit_one.class(), exit_one.status()),
            (crate::RefusalClass::Other, None),
            "{rows:?}"
        );

        let recorded_stderr = fold_str_lines(&rows, default_pin())
            .finish(1, &no_credential, &[])
            .err()
            .unwrap();
        assert!(
            matches!(recorded_stderr, fold::Error::Reported),
            "{rows:?}: {recorded_stderr:?}"
        );
        assert!(
            !recorded_stderr.is_pre_session(),
            "{rows:?}: {recorded_stderr:?}"
        );
    }

    // A recorded provider-status row still keeps its status beside the statusless rows.
    let rec_403 = String::from_utf8(record("ctx-extraction-prompt-refused-403.ndjson")).unwrap();
    let rec_403 = rec_403.trim();
    for rows in [
        [blank, nonblank, rec_403].as_slice(),
        [nonblank, rec_403, blank].as_slice(),
    ] {
        let err = fold_str_lines(rows, default_pin())
            .finish(1, b"", &[])
            .err()
            .unwrap();
        assert!(err.is_pre_session(), "{rows:?}: {err:?}");
        assert_eq!(
            (err.class(), err.status()),
            (crate::RefusalClass::Other, Some(403)),
            "{rows:?}"
        );
    }
}

#[test]
fn grok_round16_exact_number_tokens_survive_compound_and_scalar_rendering() {
    let ok_result = last_line("t1.ndjson");
    let tokens = ["18446744073709551617", "1e-999999", "1e999999"];
    let array = format!("[{}]", tokens.join(","));
    let object = format!(
        r#"{{"a":{},"b":{},"c":{}}}"#,
        tokens[0], tokens[1], tokens[2]
    );
    for raw in [
        tokens[0].to_owned(),
        tokens[1].to_owned(),
        tokens[2].to_owned(),
        array,
        object,
    ] {
        let err = fold_result_with_model(&ok_result, &raw);
        assert_unexpected_model_key(&err, "result", &raw, &raw);
        let words = masked_words(&err, &[]);
        assert!(
            words.contains(&raw)
                && words.contains(&format!("expected '{SERVED}'"))
                && !words.contains("1.8446744073709552e+19")
                && !words.contains("observed 0.0"),
            "raw={raw} words={words}"
        );
    }
    for valid in ["0", "-0", "42", "-1.5E+999999", "1e-999999"] {
        assert!(wire::is_json_number(valid), "{valid}");
    }
    for invalid in ["", "-", "01", "1.", "1e", "1e+", "1..2", "1x", "\"1\""] {
        assert!(!wire::is_json_number(invalid), "{invalid}");
    }
}

#[test]
fn grok_round16_unexpected_model_keeps_significant_internal_spaces() {
    let ok_result = last_line("t1.ndjson");
    for (raw, expected) in [
        (
            r#"{"a  b":1e999999,"a b":42}"#,
            r#"{"a  b":1e999999,"a b":42}"#,
        ),
        (
            r#"{"part  label":["two  words",1e999999]}"#,
            r#"{"part  label":["two  words",1e999999]}"#,
        ),
        (
            r#"{"n":1e999999,"part  label":"two  words\nnext line"}"#,
            r#"{"n":1e999999,"part  label":"two  words\nnext line"}"#,
        ),
    ] {
        let err = fold_result_with_model(&ok_result, raw);
        assert_unexpected_model_key(&err, "result", expected, raw);
        let words = masked_words(&err, &[]);
        assert!(
            words.contains(expected)
                && words.contains(&format!("expected '{SERVED}'"))
                && !words.contains('\n'),
            "raw={raw} words={words}"
        );
    }
    let control = fold::Error::Session(session::Error::Model {
        observed: "two\nlines\there".into(),
        expected: SERVED,
    });
    let words = masked_words(&control, &[]);
    assert!(
        !words.contains('\n')
            && !words.contains('\t')
            && words.contains("two lines here")
            && words.contains(&format!("expected '{SERVED}'")),
        "{words}"
    );
}

#[test]
fn grok_round16_tool_call_wrapper_model_reports_value_and_expected_id() {
    let gate = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let lines: Vec<&str> = gate.lines().collect();
    let mut row: Value = serde_json::from_str(lines[11]).unwrap();
    row["tool_call"]["model"] = json!({"n": 42});
    let raw = serde_json::to_vec(&row).unwrap();

    let mut fold = Fold::new(default_pin());
    for (idx, line) in lines.iter().enumerate() {
        let bytes = if idx == 11 {
            raw.as_slice()
        } else {
            line.as_bytes()
        };
        fold.read(bytes, &mut |_| {});
    }
    let refused = fold
        .finish(0, b"", &[])
        .err()
        .expect("wrapper model key refuses");
    let fold::Error::MalformedRow { line, kind, detail } = &refused else {
        panic!("expected a malformed row, got {refused:?}");
    };
    assert_eq!((*line, kind.as_str()), (12, "tool_call"));
    assert!(
        matches!(
            detail,
            fold::MalformedDetail::UnexpectedModelKey {
                key,
                observed,
                expected,
            } if key == "model" && observed == r#"{"n":42}"# && *expected == SERVED
        ),
        "{refused:?}"
    );
    let err = refused;
    let words = masked_words(&err, &[]);
    assert!(
        words.contains(r#"observed {"n":42}"#)
            && words.contains(&format!("expected '{SERVED}'"))
            && words.contains("'tool_call'"),
        "{words}"
    );
}

#[test]
fn bounded_quoted_line_trims_leading_whitespace_before_quoted_and_plain_tokens() {
    assert_eq!(
        super::super::bounded_quoted_line("  \"a  b\"  c", 80),
        "\"a  b\" c"
    );
    assert_eq!(
        super::super::bounded_quoted_line("  plain  text", 80),
        "plain text"
    );
}
