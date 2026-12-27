//! The live 1.0.106 additions of decision 0172's addenda: a paged read, a
//! tool that failed, a command that printed nothing, a `grep`, a `list_dir`,
//! and a binary installed outside the child's own PATH.

use std::{collections::BTreeSet, ffi::OsStr, os::unix::fs::PermissionsExt};

use super::*;

/// The live 1.0.106 `tool_call` rows of decision 0172's addenda. They reached
/// this record as rows alone, without the `.cmd` a whole recording has.
pub(super) const LIVE_TOOL_ROWS: &str = "live-tool-rows";

/// The recorded `list_dir` call. Its turn ran outside the seat's argv, so only
/// these two rows of it are read.
pub(super) fn list_dir_rows() -> Vec<Value> {
    let text = String::from_utf8(record("l1-perm-acceptedits.ndjson")).unwrap();
    let rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &Value| row["tool_call"]["function"]["name"] == "list_dir")
        .collect();
    assert_eq!(rows.len(), 2);
    rows
}

/// Three `grep` argument sets built from Grok's own recorded tool definition:
/// every parameter holding a value, every nullable parameter null, and the
/// required parameter alone.
fn defined_grep_arguments() -> [Value; 3] {
    let defs: Vec<Value> =
        serde_json::from_slice(&record("session-store-l2-colour/tool_definitions.json")).unwrap();
    let grep = defs.iter().find(|def| def["function"]["name"] == "grep");
    let parameters = &grep.unwrap()["function"]["parameters"];
    assert_eq!(parameters["required"], json!(["pattern"]));
    let mut filled = json!({});
    let mut nulled = json!({});
    for (name, spec) in parameters["properties"].as_object().unwrap() {
        let nullable = spec["type"] == json!(["string", "null"]);
        let value = match spec["type"].as_str() {
            Some("integer") => json!(2),
            Some("boolean") => json!(true),
            Some("string") => json!("a"),
            _ if nullable => json!("a"),
            other => panic!("{name}: {other:?}"),
        };
        nulled[name] = if nullable { json!(null) } else { value.clone() };
        filled[name] = value;
    }
    let required = json!({"pattern": filled["pattern"]});
    [filled, nulled, required]
}

/// The shapes decision 0172's addenda admit by ruling, each laid over a
/// recorded row: the parameters of `grep` its one live call left out, the
/// error of every admitted tool in its three spellings, a shell success with
/// `stderr` and `exitCode`, and a `grep` success with `stderr` bytes. Of these
/// the live rows hold only `read_file`'s `errorMessage`, and
/// `l1-perm-acceptedits.ndjson` a `search_replace` ended by error blocks; the
/// rest wait for a capture.
pub(super) fn ruled_tool_rows(row: &Value) -> Vec<Value> {
    let mut ruled = Vec::new();
    if row["tool_call"]["function"]["name"] == "grep" {
        for arguments in defined_grep_arguments() {
            let mut row = row.clone();
            row["tool_call"]["function"]["arguments"] = json!(arguments.to_string());
            ruled.push(row);
        }
    }
    if row["tool_call"]["function"]["name"] == "todo_write" {
        for arguments in [
            json!({"todos": [{"id": "1"}]}),
            json!({"todos": [{"id": "1", "content": null, "status": null}], "merge": false}),
        ] {
            let mut row = row.clone();
            row["tool_call"]["function"]["arguments"] = json!(arguments.to_string());
            ruled.push(row);
        }
        if row["subtype"] == "completed" {
            let mut without_priority = row.clone();
            let updated =
                &mut without_priority["tool_call"]["function"]["result"]["success"]["TodosUpdated"];
            updated["todos"][0]
                .as_object_mut()
                .unwrap()
                .remove("priority");
            updated["state"]["todos"]["1"]
                .as_object_mut()
                .unwrap()
                .remove("priority");
            ruled.push(without_priority);
        }
    }
    if row["type"] == "tool_call" && row["subtype"] == "completed" {
        ruled.extend(ruled_results(row));
    }
    ruled
}

/// The `error` of a hook-denied `function` call, as live 1.0.106 reviews
/// reported it on 2026-12-23.
fn hook_denied_error() -> Value {
    let text = "Hook denied: brokkr gate: unreadable hook event";
    json!([{"type": "content", "content": {"type": "text", "text": text}}])
}

pub(super) fn ruled_results(row: &Value) -> Vec<Value> {
    let mut results = vec![
        json!({"error": {"errorMessage": "Error: no"}}),
        json!({"error": "Error: no"}),
        json!({"error": hook_denied_error()}),
    ];
    let shell = &row["tool_call"]["shellToolCall"]["result"];
    if shell["success"].is_object() {
        let mut success = shell.clone();
        success["success"]["stderr"] = json!("warning");
        success["success"]["exitCode"] = json!(0);
        results.push(success);
    }
    let function = &row["tool_call"]["function"];
    if function["name"] == "grep" {
        let mut success = function["result"].clone();
        success["success"]["stderr"] = json!([119]);
        results.push(success);
    }
    let laid_over = |result: Value| {
        let mut row = row.clone();
        let bodies = row["tool_call"].as_object_mut().unwrap().values_mut();
        for body in bodies.filter(|body| body.is_object()) {
            body["result"] = result.clone();
        }
        row
    };
    results.into_iter().map(laid_over).collect()
}

/// The controller's live rows, ended by a recorded result.
fn live_turn() -> Vec<Value> {
    let text = String::from_utf8(record(&format!("{LIVE_TOOL_ROWS}.ndjson"))).unwrap();
    let mut rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let mut result = recorded_result_json("t1.ndjson");
    result["session_id"] = rows[0]["session_id"].clone();
    rows.push(result);
    rows
}

fn fold_rows(rows: &[Value]) -> (Fold, Vec<(Step, Value)>) {
    let lines: Vec<Vec<u8>> = rows
        .iter()
        .map(|row| serde_json::to_vec(row).unwrap())
        .collect();
    let lines: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
    fold_lines_for(&lines, default_pin())
}

#[test]
fn grok_live_tool_rows_answer_and_page_arguments_bind_the_history() {
    let (fold, emitted) = fold_rows(&live_turn());
    let finished = fold.finish(0, b"", &[]).unwrap();
    assert_eq!(finished.answer, "pong");
    let steps: Vec<(Step, &str)> = emitted
        .iter()
        .map(|(step, row)| (*step, row["tool"].as_str().unwrap()))
        .collect();
    assert_eq!(
        steps,
        [
            (Step::ItemStarted, "read_file"),
            (Step::ItemCompleted, "read_file"),
            (Step::ItemCompleted, "read_file"),
            (Step::ItemCompleted, "run_terminal_command"),
            (Step::ItemStarted, "grep"),
            (Step::ItemCompleted, "grep"),
            (Step::ItemStarted, "todo_write"),
            (Step::ItemCompleted, "todo_write"),
            (Step::ItemCompleted, "list_dir"),
            (Step::ItemCompleted, "search_replace"),
            (Step::ItemCompleted, "search_replace"),
            (Step::ItemCompleted, "write"),
        ]
    );

    let id = "call-c597fbce-91f4-4a29-ae75-d7f5a3b05678-0";
    let mut calls = finished.calls;
    let read_call = std::collections::BTreeMap::from([(id.to_owned(), calls.remove(id).unwrap())]);
    let check = |args: Value| {
        let mut row: Value = serde_json::from_str(&assistant_history_line(SERVED)).unwrap();
        row["tool_calls"] = json!([{"id": id, "name": "read_file", "arguments": args.to_string()}]);
        let line = format!("{row}\n");
        session::check_history(line.as_bytes(), SERVED, &read_call)
    };
    let page = json!({"target_file": "/work/sample.txt", "offset": 1, "limit": 2});
    check(page.clone()).unwrap();
    for (key, other) in [
        ("offset", Some(json!(2))),
        ("limit", Some(json!(3))),
        ("offset", None),
        ("limit", None),
    ] {
        let mut changed = page.clone();
        changed.as_object_mut().unwrap().remove(key);
        if let Some(other) = other {
            changed[key] = other;
        }
        assert!(
            matches!(
                check(changed.clone()),
                Err(session::Error::ToolCallMismatch { id: observed, tool })
                    if observed == id && tool == "read_file"
            ),
            "{changed}"
        );
    }
}

#[test]
fn grok_page_arguments_are_unsigned_integers() {
    for (key, bad) in [
        ("offset", json!("1")),
        ("offset", json!(-1)),
        ("offset", json!(null)),
        ("limit", json!("2")),
        ("limit", json!(1.5)),
        ("limit", json!(null)),
    ] {
        let mut rows = live_turn();
        rows[0]["tool_call"]["readToolCall"]["args"][key] = bad;
        let raw = serde_json::to_vec(&rows[0]).unwrap();
        let last = serde_json::to_vec(rows.last().unwrap()).unwrap();
        assert_malformed_bytes(&raw, &last, "tool_call");
    }
}

#[test]
fn grok_every_admitted_tool_may_end_in_an_error_and_the_turn_goes_on() {
    let last = serde_json::to_vec(&recorded_result_json("t1.ndjson")).unwrap();
    let mut tools = BTreeSet::new();
    for (name, line, wrapper) in [
        ("seat-read-edit.ndjson", 7, "readToolCall"),
        ("seat-read-edit.ndjson", 9, "function"),
        ("seat-hook-gate.ndjson", 11, "shellToolCall"),
        ("seat-hook-gate.ndjson", 31, "function"),
        ("live-tool-rows.ndjson", 5, "function"),
        ("live-tool-rows.ndjson", 7, "function"),
        ("l1-perm-acceptedits.ndjson", 11, "function"),
    ] {
        let text = String::from_utf8(record(name)).unwrap();
        let mut row: Value = serde_json::from_str(text.lines().nth(line).unwrap()).unwrap();
        assert_eq!(row["subtype"], "completed", "{name}:{line}");
        row["session_id"] = json!(ID);
        let mut with_result = |result: Value| {
            row["tool_call"][wrapper]["result"] = result;
            serde_json::to_vec(&row).unwrap()
        };
        for error in [
            json!({"errorMessage": "Error: no"}),
            json!("Error: no"),
            hook_denied_error(),
        ] {
            let raw = with_result(json!({ "error": error }));
            let (fold, emitted) = fold_lines_for(&[&raw, &last], default_pin());
            assert_eq!(fold.finish(0, b"", &[]).unwrap().answer, "pong");
            assert_eq!(emitted.len(), 1);
            assert_eq!(emitted[0].0, Step::ItemCompleted);
            tools.insert(emitted[0].1["tool"].as_str().unwrap().to_owned());
        }
        for bad in [
            json!({"error": {}}),
            json!({"error": {"errorMessage": 1}}),
            json!({"error": {"errorMessage": "no", "extra": 1}}),
            json!({"error": ["no"]}),
            json!({"error": [{"type": "text", "text": "no"}]}),
            json!({"error": [{"type": "content"}]}),
            json!({"error": [{"type": "content", "content": "no"}]}),
            json!({"error": [{"type": "content", "content": {"type": "image", "text": "no"}}]}),
            json!({"error": [{"type": "content", "content": {"type": "text", "text": 1}}]}),
            json!({"error": [{"type": "content", "content": {"type": "text", "text": "no"}, "extra": 1}]}),
            json!({"error": hook_denied_error()[0]}),
            json!({"error": 1}),
            json!({"error": "no", "success": null}),
        ] {
            assert_malformed_bytes(&with_result(bad), &last, "tool_call");
        }
    }
    let admitted = rows::ADMITTED_TOOLS.iter().map(|tool| tool.name.to_owned());
    assert_eq!(tools, admitted.collect());
}

#[test]
fn grok_shell_success_may_omit_its_stdout_and_no_other_recorded_key() {
    // Over seat-hook-gate.ndjson:12's ls success.
    let seat_text = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let lines: Vec<&str> = seat_text.lines().collect();
    let without = |key: &str| {
        let mut ls_done: Value = serde_json::from_str(lines[11]).unwrap();
        let success = &mut ls_done["tool_call"]["shellToolCall"]["result"]["success"];
        assert!(success.as_object_mut().unwrap().remove(key).is_some());
        let ls_done = ls_done.to_string();
        let mut turn = lines.clone();
        turn[11] = &ls_done;
        fold_str_lines(&turn, default_pin()).finish(0, b"", &[])
    };
    assert!(without("stdout").unwrap().answer.contains("KIWI"));
    for key in ["command", "outputTruncated", "outputTotalBytes"] {
        assert!(
            matches!(
                without(key),
                Err(fold::Error::MalformedRow { line: 12, kind, .. }) if kind == "tool_call"
            ),
            "{key}"
        );
    }
}

/// One `function` turn: both rows of a call, ended by a recorded result.
fn function_turn(rows: &[Value]) -> Vec<Value> {
    let mut turn = rows.to_vec();
    let mut result = recorded_result_json("t1.ndjson");
    result["session_id"] = rows[0]["session_id"].clone();
    turn.push(result);
    turn
}

fn live_grep_rows() -> Vec<Value> {
    live_turn()
        .into_iter()
        .filter(|row| row["tool_call"]["function"]["name"] == "grep")
        .collect()
}

#[test]
fn grok_function_tool_arguments_bind_the_history() {
    let [filled, nulled, required] = defined_grep_arguments();
    for (mut rows, args) in [
        (live_grep_rows(), filled),
        (live_grep_rows(), nulled),
        (live_grep_rows(), required),
        (list_dir_rows(), json!({"target_directory": "/work"})),
    ] {
        let name = rows[0]["tool_call"]["function"]["name"].clone();
        let id = rows[0]["call_id"].clone();
        for row in &mut rows {
            row["tool_call"]["function"]["arguments"] = json!(args.to_string());
        }
        let (fold, _) = fold_rows(&function_turn(&rows));
        let finished = fold.finish(0, b"", &[]).unwrap();
        let check = |args: &Value| {
            let mut row: Value = serde_json::from_str(&assistant_history_line(SERVED)).unwrap();
            row["tool_calls"] = json!([{"id": id, "name": name, "arguments": args.to_string()}]);
            let line = format!("{row}\n");
            session::check_history(line.as_bytes(), SERVED, &finished.calls)
        };
        check(&args).unwrap();
        for (key, value) in args.as_object().unwrap() {
            let mut changed = args.clone();
            changed[key] = match value {
                Value::Bool(_) => json!(false),
                Value::Number(_) => json!(3),
                _ => json!("other"),
            };
            assert!(
                matches!(
                    check(&changed),
                    Err(session::Error::ToolCallMismatch { tool, .. }) if json!(tool) == name
                ),
                "{changed}"
            );
        }
    }
}

#[test]
fn grok_grep_that_matched_answers_and_every_other_result_shape_is_refused() {
    let rows = live_grep_rows();
    let turn = |change: &dyn Fn(&mut Value)| {
        let mut rows = rows.clone();
        change(&mut rows[1]["tool_call"]["function"]["result"]["success"]);
        fold_rows(&function_turn(&rows)).0.finish(0, b"", &[])
    };
    // No capture shows a match entry, so its shape is not read.
    let matched = turn(&|success| {
        success["exit_code"] = json!(0);
        success["match_count"] = json!(2);
        success["file_matches"] = json!([{"path": "a.rs"}, "b.rs"]);
    });
    assert_eq!(matched.unwrap().answer, "pong");
    for (key, bad) in [
        ("stdout", json!("text")),
        ("stdout", json!(["a"])),
        ("stderr", json!([-1])),
        ("exit_code", json!(null)),
        ("match_count", json!("0")),
        ("file_matches", json!({})),
        ("extra", json!(1)),
    ] {
        assert!(
            matches!(
                turn(&|success| success[key] = bad.clone()),
                Err(fold::Error::MalformedRow { line: 2, kind, .. }) if kind == "tool_call"
            ),
            "{key}: {bad}"
        );
    }
}

#[test]
fn grok_unrecorded_function_tools_stay_refused_at_their_start() {
    for name in ["glob", "write_file", "monitor", "web_fetch"] {
        let mut rows = live_grep_rows();
        for row in &mut rows {
            row["tool_call"]["function"]["name"] = json!(name);
        }
        let (fold, emitted) = fold_rows(&function_turn(&rows));
        assert!(emitted.is_empty(), "{name}");
        assert!(matches!(
            fold.finish(0, b"", &[]),
            Err(fold::Error::UnadmittedTool(tool)) if tool == name
        ));
    }
}

fn install(dir: &Path, mode: u32) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let file = dir.join("grok");
    fs::write(&file, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
    file
}

#[test]
fn grok_bare_binary_is_found_on_the_host_path_and_nothing_else_is_rewritten() {
    let root = tempfile::tempdir().unwrap();
    let dir = |name: &str| root.path().join(name);
    install(&dir("plain"), 0o644);
    fs::create_dir_all(dir("nested").join("grok")).unwrap();
    let found = install(&dir("first"), 0o755);
    install(&dir("second"), 0o755);
    // `second` spelled from the current directory: it would win if a relative
    // entry were searched.
    let up = std::env::current_dir()
        .unwrap()
        .components()
        .skip(1)
        .count();
    let relative = Path::new(&"../".repeat(up)).join(dir("second").strip_prefix("/").unwrap());
    assert!(relative.join("grok").is_file());

    let search = std::env::join_paths([
        relative.clone(),
        dir("missing"),
        dir("plain"),
        dir("nested"),
        dir("first"),
        dir("second"),
    ])
    .unwrap();
    let on = |binary: &str, search: Option<&OsStr>| launch::host_binary(binary, search);
    assert_eq!(on("grok", Some(&search)), found.to_str().unwrap());
    assert_eq!(on("other-grok", Some(&search)), "other-grok");
    assert_eq!(on("grok", Some(relative.as_os_str())), "grok");
    assert_eq!(on("grok", None), "grok");
    // `<root>/first/../first/grok` would exist, so a path is not searched for.
    for path in ["../first/grok", "./grok", "/opt/grok"] {
        assert_eq!(on(path, Some(&search)), path);
    }
}
