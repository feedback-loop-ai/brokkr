use std::io::{self, BufRead, Read};

use serde_json::{json, Value};

use super::*;

fn terminal(command: &str, truncated: Option<bool>) -> Value {
    let mut event = json!({
        "toolName": SHELL_TOOL,
        "toolInput": {"command": command, "description": "run command"},
        "permissionMode": "bypassPermissions"
    });
    if let Some(truncated) = truncated {
        event["toolInputTruncated"] = json!(truncated);
    }
    event
}

fn reply_bytes(grants: &[&str], input: impl BufRead) -> Value {
    let grants = grants
        .iter()
        .map(|word| (*word).to_owned())
        .collect::<Vec<_>>();
    let mut wire = Vec::new();
    write_decision(&grants, input, &mut wire).unwrap();
    assert_eq!(wire.last(), Some(&b'\n'));
    let result: Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(result["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    result["hookSpecificOutput"].clone()
}

fn reply(grants: &[&str], event: Value) -> Value {
    let line = format!("{event}\nignored second line");
    reply_bytes(grants, line.as_bytes())
}

struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "stdin failed"))
    }
}

impl BufRead for FailingReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "stdin failed"))
    }

    fn consume(&mut self, _amt: usize) {}
}

#[test]
fn gate_admits_literal_programs_prefixes_and_measured_native_tools() {
    for command in ["cargo", "cargo test", "\t  cargo  check", "gh pr view 12"] {
        let output = reply(&["cargo", "gh pr view"], terminal(command, Some(false)));
        assert_eq!(output["permissionDecision"], "allow", "{command}");
        assert_eq!(
            output["permissionDecisionReason"],
            "granted terminal command"
        );
    }
    let native_samples = [
        (READ_TOOL, json!({"target_file": "a.rs"})),
        (READ_TOOL, json!({"target_file": "a.rs", "offset": 1})),
        (READ_TOOL, json!({"target_file": "a.rs", "limit": 5})),
        (
            READ_TOOL,
            json!({"target_file": "a.rs", "offset": 1, "limit": 5}),
        ),
        (
            "search_replace",
            json!({"file_path": "a.rs", "old_string": "a", "new_string": "b"}),
        ),
        ("write", json!({"file_path": "a.rs", "content": "hi"})),
        ("grep", json!({"pattern": "ok"})),
        (
            "grep",
            json!({
                "pattern": "ok", "path": ".", "glob": null, "type": "rust", "-A": 1, "-B": 1,
                "-C": 1, "-i": true, "head_limit": 5, "multiline": false
            }),
        ),
        ("list_dir", json!({"target_directory": "."})),
        (
            "todo_write",
            json!({"todos": [{"id": "1", "content": "test", "status": "pending"}], "merge": true}),
        ),
    ];
    let mut sampled: Vec<&str> = native_samples.iter().map(|(tool, _)| *tool).collect();
    sampled.dedup();
    assert_eq!(sampled.len() + 1, rows::ADMITTED_TOOLS.len());
    for (tool, input) in native_samples {
        assert!(rows::admitted_tool(tool).is_some(), "{tool}");
        let output = reply(
            &[],
            json!({
                "toolName": tool,
                "toolInput": input,
                "toolInputTruncated": false,
                "permissionMode": "bypassPermissions"
            }),
        );
        assert_eq!(output["permissionDecision"], "allow", "{tool}");
        assert_eq!(output["permissionDecisionReason"], "admitted native tool");
    }
    assert!(rows::admitted_tool(SHELL_TOOL).is_some());
}

#[test]
fn gate_denies_unadmitted_tools_by_name_and_judges_any_command_field_as_shell() {
    for tool in [
        "glob",
        "write_file",
        "get_command_or_subagent_output",
        "kill_command_or_subagent",
        "monitor",
        "web_search",
        "web_fetch",
        "spawn_subagent",
        "workflow",
        "scheduler_create",
        "search_tool",
        "use_tool",
        "exit_plan_mode",
        "unknown_tool",
    ] {
        assert!(rows::admitted_tool(tool).is_none(), "{tool}");
        let output = reply(
            &["cargo"],
            json!({
                "toolName": tool,
                "toolInput": {"command": "cargo test"},
                "toolInputTruncated": false,
                "permissionMode": "bypassPermissions"
            }),
        );
        assert_eq!(output["permissionDecision"], "deny", "{tool}");
        assert_eq!(
            output["permissionDecisionReason"],
            format!("brokkr gate: tool '{tool}' is not admitted")
        );
    }
    for command in [
        json!("date"),
        json!("cargo test"),
        json!(null),
        json!(["arbitrary", "shape"]),
        json!(42),
    ] {
        let output = reply(
            &["cargo"],
            json!({
                "toolName": "write",
                "toolInput": {"file_path": "a.rs", "content": "hi", "command": command},
                "toolInputTruncated": false,
                "permissionMode": "bypassPermissions"
            }),
        );
        assert_eq!(output["permissionDecision"], "deny", "{command}");
        assert_eq!(
            output["permissionDecisionReason"], "brokkr gate: unreadable or missing tool input",
            "{command}"
        );
    }
    let null_input = reply(
        &[],
        json!({
            "toolName": "write",
            "toolInput": null,
            "toolInputTruncated": false,
            "permissionMode": "bypassPermissions"
        }),
    );
    assert_eq!(null_input["permissionDecision"], "deny");
    assert_eq!(
        null_input["permissionDecisionReason"],
        "brokkr gate: unreadable or missing tool input"
    );
}

#[test]
fn gate_refuses_every_operator_including_and_chains() {
    for operator in [
        ";", "&", "&&", "|", "\x60", "$", "<", ">", "(", ")", "\n", "\\", "\r", "\0",
    ] {
        let command = format!("cargo test {operator} ls");
        let output = reply(&["cargo"], terminal(&command, Some(false)));
        assert_eq!(output["permissionDecision"], "deny", "{operator:?}");
        assert_eq!(
            output["permissionDecisionReason"],
            "brokkr gate: one granted program per call, no shell operators"
        );
    }
}

#[test]
fn gate_refuses_empty_ungranted_and_truncated_terminal_calls() {
    for (grants, command) in [
        (&[][..], "cargo test"),
        (&[""][..], "cargo test"),
        (&["cargo"][..], ""),
        (&["cargo"][..], "cargo-nextest"),
        (&["gh pr view"][..], "gh pr checkout 1"),
        (&["gh pr view"][..], "gh pr"),
        (&["cargo -v"][..], "cargo -v"),
        (&["cargo_x"][..], "cargo_x"),
    ] {
        let output = reply(grants, terminal(command, Some(false)));
        assert_eq!(output["permissionDecision"], "deny", "{command}");
        assert_eq!(
            output["permissionDecisionReason"],
            "brokkr gate: terminal command is outside the granted prefixes"
        );
    }
    for truncated in [Some(true), None] {
        let output = reply(&["cargo"], terminal("cargo test", truncated));
        assert_eq!(output["permissionDecision"], "deny");
        assert_eq!(
            output["permissionDecisionReason"],
            "brokkr gate: toolInputTruncated must be false"
        );
    }
    let null_truncated = reply(
        &["cargo"],
        json!({
            "toolName": SHELL_TOOL,
            "toolInput": {"command": "cargo test", "description": "run"},
            "toolInputTruncated": null,
            "permissionMode": "bypassPermissions"
        }),
    );
    assert_eq!(null_truncated["permissionDecision"], "deny");
    assert_eq!(
        null_truncated["permissionDecisionReason"],
        "brokkr gate: toolInputTruncated must be false"
    );
    for event in [
        json!({"toolName": SHELL_TOOL, "toolInputTruncated": false, "permissionMode": "bypassPermissions"}),
        json!({"toolName": SHELL_TOOL, "toolInput": {}, "toolInputTruncated": false, "permissionMode": "bypassPermissions"}),
        json!({"toolName": SHELL_TOOL, "toolInput": {"command": "cargo test"}, "toolInputTruncated": false, "permissionMode": "bypassPermissions"}),
        json!({"toolName": SHELL_TOOL, "toolInput": {"command": null, "description": "run"}, "toolInputTruncated": false, "permissionMode": "bypassPermissions"}),
    ] {
        let output = reply(&["cargo"], event);
        assert_eq!(output["permissionDecision"], "deny");
        assert_eq!(
            output["permissionDecisionReason"],
            "brokkr gate: unreadable or truncated terminal input"
        );
    }
}

#[test]
fn gate_answers_deny_on_unreadable_events_and_io_errors() {
    for line in [
        "",
        "[",
        r#"["write",false,{"file_path":"note.txt"}]"#,
        r#"{"toolName":"write","toolInputTruncated":true,"toolInputTruncated":false,"permissionMode":"bypassPermissions","toolInput":{}}"#,
        "{}",
        r#"{"toolName":2,"permissionMode":"bypassPermissions"}"#,
        r#"{"toolName":null,"permissionMode":"bypassPermissions"}"#,
        r#"{"toolName":"write","toolInput":{"file_path":"a.rs","content":"hi"},"toolInputTruncated":false}"#,
    ] {
        let output = reply_bytes(&["cargo"], line.as_bytes());
        assert_eq!(output["permissionDecision"], "deny", "{line}");
        assert_eq!(
            output["permissionDecisionReason"],
            "brokkr gate: unreadable hook event"
        );
    }
    let array_input = reply_bytes(
        &["cargo"],
        br#"{"toolName":"write","toolInput":[],"toolInputTruncated":false,"permissionMode":"bypassPermissions"}"#.as_slice(),
    );
    assert_eq!(array_input["permissionDecision"], "deny");
    assert_eq!(
        array_input["permissionDecisionReason"],
        "brokkr gate: unreadable or missing tool input"
    );
    struct FailingWriter;
    impl io::Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "stdout failed"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    assert!(write_decision(&[], b"{}\n".as_slice(), FailingWriter).is_err());
    let io_output = reply_bytes(&["cargo"], FailingReader);
    assert_eq!(io_output["permissionDecision"], "deny");
    assert_eq!(
        io_output["permissionDecisionReason"],
        "brokkr gate: could not read hook event"
    );
}

#[test]
fn gate_denies_truncated_native_tools_and_admits_recorded_gate_events() {
    for event in [
        json!({"toolName": "write", "toolInput": {"file_path": "note.txt", "content": "hi"}, "toolInputTruncated": true, "permissionMode": "bypassPermissions"}),
        json!({"toolName": "write", "toolInput": {"file_path": "note.txt", "content": "hi"}, "toolInputTruncated": null, "permissionMode": "bypassPermissions"}),
        json!({"toolName": "write", "toolInput": {"file_path": "note.txt", "content": "hi"}, "permissionMode": "bypassPermissions"}),
    ] {
        let output = reply(&["ls"], event.clone());
        assert_eq!(output["permissionDecision"], "deny", "{event}");
        assert_eq!(
            output["permissionDecisionReason"], "brokkr gate: toolInputTruncated must be false",
            "{event}"
        );
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/evidence/adapters/grok-build-1-0/seat-hook-gate.gate.txt");
    let lines: Vec<String> = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(lines.len(), 5);
    let expected = ["allow", "deny", "deny", "deny", "allow"];
    for (line, decision) in lines.iter().zip(expected) {
        let output = reply_bytes(&["ls"], format!("{line}\n").as_bytes());
        assert_eq!(output["permissionDecision"], decision, "{line}");
    }
    let write_event = reply_bytes(&[], format!("{}\n", lines[4]).as_bytes());
    assert_eq!(write_event["permissionDecision"], "allow");
    assert_eq!(
        write_event["permissionDecisionReason"],
        "admitted native tool"
    );
    // F2: every recorded event in seat-read-edit.gate.txt (read_file with target_file and search_replace) is allowed.
    let read_edit_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/evidence/adapters/grok-build-1-0/seat-read-edit.gate.txt");
    let read_edit_lines: Vec<String> = std::fs::read_to_string(read_edit_path)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(read_edit_lines.len(), 3);
    for line in &read_edit_lines {
        let output = reply_bytes(&["ls"], format!("{line}\n").as_bytes());
        assert_eq!(output["permissionDecision"], "allow", "{line}");
        assert_eq!(
            output["permissionDecisionReason"], "admitted native tool",
            "{line}"
        );
    }
}

#[test]
fn gate_denies_unrecorded_tool_input_keys_nested_shapes_and_null_permission_mode() {
    for bad_perm in [json!(null), json!(42), json!(["bypassPermissions"])] {
        let output = reply(
            &["ls"],
            json!({
                "toolName": "write",
                "toolInput": {"file_path": "a.rs", "content": "hi"},
                "toolInputTruncated": false,
                "permissionMode": bad_perm
            }),
        );
        assert_eq!(output["permissionDecision"], "deny", "{bad_perm}");
        assert_eq!(
            output["permissionDecisionReason"], "brokkr gate: unreadable hook event",
            "{bad_perm}"
        );
    }

    for bad_shell in [
        json!({"command": "ls -1", "description": "list", "extra": 1}),
        json!({"command": "ls -1", "description": null}),
        json!({"command": "ls -1", "description": "list", "block_until_ms": null}),
        json!({"command": "ls -1", "description": "list", "block_until_ms": "100"}),
    ] {
        let output = reply(
            &["ls"],
            json!({
                "toolName": SHELL_TOOL,
                "toolInput": bad_shell,
                "toolInputTruncated": false,
                "permissionMode": "bypassPermissions"
            }),
        );
        assert_eq!(output["permissionDecision"], "deny", "{bad_shell}");
        assert_eq!(
            output["permissionDecisionReason"],
            "brokkr gate: unreadable or truncated terminal input",
            "{bad_shell}"
        );
    }

    assert_bad_native_inputs();
}

fn assert_bad_native_inputs() {
    let bad_native_cases = [
        (READ_TOOL, json!({})),
        (READ_TOOL, json!({"path": "a.rs"})),
        (READ_TOOL, json!({"path": "a.rs", "limit": 5})),
        (READ_TOOL, json!({"target_file": null})),
        (READ_TOOL, json!({"target_file": "a.rs", "limit": "5"})),
        (READ_TOOL, json!({"target_file": "a.rs", "limit": null})),
        (READ_TOOL, json!({"target_file": "a.rs", "offset": -1})),
        (READ_TOOL, json!({"offset": 1, "limit": 5})),
        (READ_TOOL, json!({"target_file": "a.rs", "pages": null})),
        (READ_TOOL, json!({"target_file": "a.rs", "format": null})),
        (READ_TOOL, json!({"target_file": "a.rs", "extra": 1})),
        (
            "search_replace",
            json!({"command": "ls -1", "description": "list"}),
        ),
        (
            "search_replace",
            json!({"file_path": "a.rs", "old_string": "a", "new_string": "b", "replace_all": false}),
        ),
        (
            "search_replace",
            json!({"file_path": "a.rs", "old_string": "a", "new_string": "b", "extra": 1}),
        ),
        ("write", json!({})),
        ("write", json!({"file_path": "a.rs"})),
        (
            "write",
            json!({"file_path": "a.rs", "content": "hi", "extra": 1}),
        ),
        ("write", json!({"file_path": null, "content": "hi"})),
        ("grep", json!({"path": "."})),
        ("grep", json!({"pattern": null})),
        ("grep", json!({"pattern": "ok", "path": 1})),
        ("grep", json!({"pattern": "ok", "-A": -1})),
        ("grep", json!({"pattern": "ok", "-i": "true"})),
        ("grep", json!({"pattern": "ok", "command": "date"})),
        ("list_dir", json!({"path": "."})),
        ("list_dir", json!({"target_directory": null})),
        (
            "list_dir",
            json!({"target_directory": ".", "command": "date"}),
        ),
    ];
    for (tool, input) in bad_native_cases {
        let output = reply(
            &["ls"],
            json!({
                "toolName": tool,
                "toolInput": input,
                "toolInputTruncated": false,
                "permissionMode": "bypassPermissions"
            }),
        );
        assert_eq!(output["permissionDecision"], "deny", "{tool}: {input}");
        assert_eq!(
            output["permissionDecisionReason"], "brokkr gate: unreadable or missing tool input",
            "{tool}: {input}"
        );
    }
}

/// Every recorded event under an envelope with more members. The recorder kept
/// four members of each event, so what else Grok sends is not in this record
/// and these names stand in for it.
#[test]
fn gate_judges_a_live_envelope_by_the_members_it_knows() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/evidence/adapters/grok-build-1-0");
    let enveloped = |mut event: Value| {
        event["hookEventName"] = json!("PreToolUse");
        event["sessionId"] = json!("01a29f71-f0bb-7c63-948d-08692fd93655");
        event["extra"] = json!({"nested": [1, null]});
        event
    };
    let mut allowed = 0;
    for name in ["seat-hook-gate.gate.txt", "seat-read-edit.gate.txt"] {
        for line in std::fs::read_to_string(dir.join(name)).unwrap().lines() {
            let event: Value = serde_json::from_str(line).unwrap();
            let bare = reply(&["ls"], event.clone());
            assert_eq!(reply(&["ls"], enveloped(event)), bare, "{line}");
            allowed += usize::from(bare["permissionDecision"] == "allow");
        }
    }
    assert_eq!(allowed, 5);

    let list = json!({
        "toolName": "list_dir",
        "toolInput": {"target_directory": "/work"},
        "toolInputTruncated": false,
        "permissionMode": "bypassPermissions"
    });
    let live = reply(&[], enveloped(list.clone()));
    assert_eq!(live["permissionDecision"], "allow");
    let unreadable = "brokkr gate: unreadable hook event";
    let bad_input = "brokkr gate: unreadable or missing tool input";
    for (key, value, reason) in [
        ("toolName", json!(null), unreadable),
        ("permissionMode", json!(null), unreadable),
        (
            "toolName",
            json!("web_fetch"),
            "brokkr gate: tool 'web_fetch' is not admitted",
        ),
        (
            "toolInputTruncated",
            json!(true),
            "brokkr gate: toolInputTruncated must be false",
        ),
        ("toolInput", json!({}), bad_input),
        (
            "toolInput",
            json!({"target_directory": "/work", "extra": 1}),
            bad_input,
        ),
    ] {
        let mut event = enveloped(list.clone());
        event[key] = value;
        let output = reply(&[], event.clone());
        assert_eq!(output["permissionDecision"], "deny", "{event}");
        assert_eq!(output["permissionDecisionReason"], reason, "{event}");
    }
    let twice = enveloped(list)
        .to_string()
        .replacen('{', r#"{"sessionId":"other","#, 1);
    let output = reply_bytes(&[], twice.as_bytes());
    assert_eq!(output["permissionDecisionReason"], unreadable);
}
