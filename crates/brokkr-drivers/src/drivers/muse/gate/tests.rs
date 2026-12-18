use super::*;

#[test]
fn plain_program_and_literal_prefix_are_granted() {
    let grants = [
        Grant::parse("ls").unwrap(),
        Grant::parse("gh pr view *").unwrap(),
    ];
    for command in ["ls", " ls -1\t./src ", "gh pr view 1682"] {
        assert!(allowed(command, &grants), "{command}");
    }
    for command in [
        "date",
        "/bin/ls",
        "lsfoo",
        "gh pr",
        "gh run view",
        "ls -1 && date",
        "ls; date",
        "ls & date",
        "ls | date",
        "ls `date`",
        "ls $HOME",
        "ls <x",
        "ls >x",
        "ls (x)",
        "ls\ndate",
        "ls\\ x",
        "ls *",
        "ls 'x'",
        "",
        " ",
    ] {
        assert!(!allowed(command, &grants), "{command}");
    }
    assert!(!allowed("ls", &[]));
    assert!(Grant::parse("").is_none());
    assert!(Grant::parse("ls  -l").is_none());
    assert!(Grant::parse("ls ;").is_none());
}

#[test]
fn each_hook_call_logs_its_decision_and_echoes_updated_input_on_allow() {
    let temp = tempfile::NamedTempFile::new().unwrap();
    let grants = vec!["ls".into()];
    let hooks = super::super::tests::recording("seat-hook-gate-updated.gate.txt");
    let decisions = [
        Decision::Allow,
        Decision::Deny,
        Decision::Deny,
        Decision::Allow,
        Decision::Deny,
        Decision::Allow,
    ];
    let mut replies = Vec::new();
    for (row, decision) in hooks.lines().zip(decisions) {
        let mut reply = Vec::new();
        run(temp.path(), &grants, &mut row.as_bytes(), &mut reply).unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&reply).unwrap();
        let raw: serde_json::Value = serde_json::from_str(row).unwrap();
        let hook: Hook = serde_json::from_str(row).unwrap();
        let parsed: ShellInput = serde_json::from_str(hook.tool_input.get()).unwrap();
        let specific = &reply["hookSpecificOutput"];
        assert_eq!(specific["hookEventName"], "PreToolUse");
        assert_eq!(specific["permissionDecision"], json!(decision));
        if decision == Decision::Allow {
            assert_eq!(specific["updatedInput"], raw["tool_input"]);
        } else {
            assert!(specific.get("updatedInput").is_none());
        }
        replies.push((hook, parsed, decision));
    }
    let log = std::fs::read_to_string(temp.path()).unwrap();
    assert_eq!(log.lines().count(), decisions.len());
    for (row, (hook, parsed, decision)) in log.lines().zip(replies) {
        let entry: Entry = serde_json::from_str(row).unwrap();
        assert_eq!(entry.decision, decision);
        assert_eq!(entry.tool, hook.tool_name);
        assert_eq!(entry.command.as_deref(), parsed.command.as_str());
        assert_eq!(entry.workdir, parsed.workdir);
        assert_eq!(entry.session, hook.session_id);
        assert_eq!(entry.call, hook.tool_use_id);
    }
}

#[test]
fn shell_modes_that_can_execute_more_than_the_granted_program_are_denied() {
    let source = super::super::tests::recording("seat-hook-gate-updated.gate.txt");
    let row = source.lines().next().unwrap();
    let grants = [Grant::parse("ls").unwrap()];
    for (name, value) in [
        ("tty", json!(true)),
        ("login", json!(true)),
        ("shell", json!("zsh")),
    ] {
        let mut hook: serde_json::Value = serde_json::from_str(row).unwrap();
        hook["tool_input"][name] = value;
        let (keys, parsed) = parse_tool_input(&hook["tool_input"].to_string()).unwrap();
        assert_eq!(decide("bash", &keys, &parsed, &grants).0, Decision::Deny);
    }
}

#[test]
fn unadmitted_tools_are_denied_and_command_bearing_tools_are_judged_as_shell() {
    let grants = [Grant::parse("ls").unwrap()];
    let cases = [
        (
            "monitor",
            json!({"command": "ls -1"}),
            Decision::Deny,
            "monitor",
        ),
        (
            "monitor",
            json!({"command": "date"}),
            Decision::Deny,
            "monitor",
        ),
        (
            "workflow",
            json!({"prompt": "hi"}),
            Decision::Deny,
            "workflow",
        ),
        ("search", json!({"query": "foo"}), Decision::Deny, "search"),
        (
            "muse.search",
            json!({"query": "foo"}),
            Decision::Deny,
            "muse.search",
        ),
        (
            "edit_file",
            json!({"path": "a"}),
            Decision::Deny,
            "edit_file",
        ),
        (
            "muse.edit_file",
            json!({"path": "a"}),
            Decision::Deny,
            "muse.edit_file",
        ),
        (
            "muse.read_file",
            json!({"path": "a"}),
            Decision::Deny,
            "muse.read_file",
        ),
        (
            "muse.write_file",
            json!({"path": "a"}),
            Decision::Deny,
            "muse.write_file",
        ),
        ("unknown_tool", json!({}), Decision::Deny, "unknown_tool"),
        (
            "bash",
            json!({}),
            Decision::Deny,
            "missing required argument",
        ),
        (
            "write_file",
            json!({"path": "a", "command": "date"}),
            Decision::Deny,
            "granted program",
        ),
        (
            "write_file",
            json!({"path": "a", "command": "ls -1 && date"}),
            Decision::Deny,
            "granted program",
        ),
        (
            "write_file",
            json!({"path": "a", "command": null}),
            Decision::Deny,
            "granted program",
        ),
        (
            "write_file",
            json!({"path": "a", "command": ["ls"]}),
            Decision::Deny,
            "granted program",
        ),
        (
            "muse.bash",
            json!({"command": "ls -1", "description": "list"}),
            Decision::Allow,
            "granted command",
        ),
    ];
    assert_gate_cases(&cases, &grants);
}

#[test]
fn admitted_file_tools_are_allowed_with_required_arguments() {
    let grants = [Grant::parse("ls").unwrap()];
    assert_gate_cases(
        &[
            (
                "read_file",
                json!({"path": "a"}),
                Decision::Allow,
                "admitted",
            ),
            (
                "write_file",
                json!({"path": "a", "content": "x"}),
                Decision::Allow,
                "admitted",
            ),
        ],
        &grants,
    );
}

fn assert_gate_cases(cases: &[(&str, serde_json::Value, Decision, &str)], grants: &[Grant]) {
    for (tool, input, expected, needle) in cases {
        let (keys, parsed) = parse_tool_input(&input.to_string()).unwrap();
        let (decision, reason) = decide(tool, &keys, &parsed, grants);
        assert_eq!(decision, *expected, "{tool}: {reason}");
        assert!(reason.contains(needle), "{tool}: {reason}");
    }
}

#[test]
fn gate_admits_recorded_bash_workdir_and_denies_unknown_arguments() {
    let grants = [Grant::parse("ls").unwrap()];
    assert_gate_cases(
        &[
            (
                "bash",
                json!({"command": "ls -1", "description": "list", "workdir": "/tmp/ws"}),
                Decision::Allow,
                "granted command",
            ),
            (
                "bash",
                json!({"command": "ls -1", "bogus": true}),
                Decision::Deny,
                "argument 'bogus' is not admitted for tool 'bash'",
            ),
            (
                "write_file",
                json!({"path": "a", "workdir": "/tmp/ws"}),
                Decision::Deny,
                "argument 'workdir' is not admitted for tool 'write_file'",
            ),
            (
                "write_file",
                json!({"path": "a", "command": "ls -1"}),
                Decision::Deny,
                "not admitted for tool 'write_file'",
            ),
        ],
        &grants,
    );
}

#[test]
fn gate_replies_deny_on_unparsable_events_null_fields_and_log_errors() {
    let temp = tempfile::NamedTempFile::new().unwrap();
    let grants = vec!["ls".into()];

    let mut reply = Vec::new();
    run(temp.path(), &grants, &mut (&b"{"[..]), &mut reply).unwrap();
    let bad: serde_json::Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(bad["hookSpecificOutput"]["permissionDecision"], "deny");

    let mut reply = Vec::new();
    run(temp.path(), &["ls ;".into()], &mut (&b"{}"[..]), &mut reply).unwrap();
    let bad_grant: serde_json::Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(
        bad_grant["hookSpecificOutput"]["permissionDecision"],
        "deny"
    );

    let source = super::super::tests::recording("seat-hook-gate-updated.gate.txt");
    let first: serde_json::Value = serde_json::from_str(source.lines().next().unwrap()).unwrap();

    // Wrong field type for `login` gets a deny reply on stdout AND logs the deny (Q7).
    let wrong_log = tempfile::NamedTempFile::new().unwrap();
    let mut wrong_type = first.clone();
    wrong_type["tool_input"]["login"] = json!("yes");
    let mut reply = Vec::new();
    run(
        wrong_log.path(),
        &grants,
        &mut wrong_type.to_string().as_bytes(),
        &mut reply,
    )
    .unwrap();
    let wrong: serde_json::Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(wrong["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(wrong["hookSpecificOutput"].get("updatedInput").is_none());
    let logged_rows = std::fs::read_to_string(wrong_log.path()).unwrap();
    assert_eq!(logged_rows.lines().count(), 1);
    let logged: Entry = serde_json::from_str(logged_rows.lines().next().unwrap()).unwrap();
    assert_eq!(logged.decision, Decision::Deny);
    assert_eq!(logged.session, first["session_id"].as_str().unwrap());
    assert_eq!(logged.call, first["tool_use_id"].as_str().unwrap());
    assert_eq!(logged.tool, first["tool_name"].as_str().unwrap());
    assert_eq!(logged.command, None);

    // `"login": null` on an ungranted command parses cleanly and replies deny.
    let mut null_denied = first.clone();
    null_denied["tool_input"]["command"] = json!("date");
    null_denied["tool_input"]["login"] = serde_json::Value::Null;
    null_denied["tool_input"]["tty"] = serde_json::Value::Null;
    let mut reply = Vec::new();
    run(
        temp.path(),
        &grants,
        &mut null_denied.to_string().as_bytes(),
        &mut reply,
    )
    .unwrap();
    let denied: serde_json::Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(denied["hookSpecificOutput"]["permissionDecision"], "deny");

    // `"login": null` on a granted command is accepted and echoes updatedInput.
    let mut null_allowed = first.clone();
    null_allowed["tool_input"]["login"] = serde_json::Value::Null;
    null_allowed["tool_input"]["tty"] = serde_json::Value::Null;
    let mut reply = Vec::new();
    run(
        temp.path(),
        &grants,
        &mut null_allowed.to_string().as_bytes(),
        &mut reply,
    )
    .unwrap();
    let allowed_reply: serde_json::Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(
        allowed_reply["hookSpecificOutput"]["permissionDecision"],
        "allow"
    );
    assert_eq!(
        allowed_reply["hookSpecificOutput"]["updatedInput"],
        null_allowed["tool_input"]
    );

    // Log append failure turns an allow into a deny reply with no updatedInput.
    let missing = temp
        .path()
        .parent()
        .unwrap()
        .join("missing-dir/decisions.jsonl");
    let mut reply = Vec::new();
    run(
        &missing,
        &grants,
        &mut &mut first.to_string().as_bytes(),
        &mut reply,
    )
    .unwrap();
    let io_denied: serde_json::Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(
        io_denied["hookSpecificOutput"]["permissionDecision"],
        "deny"
    );
    assert!(io_denied["hookSpecificOutput"]
        .get("updatedInput")
        .is_none());
}

#[test]
fn gate_dispatch_handles_non_muse_missing_log_and_granted_call() {
    assert!(dispatch(AdapterKind::Pi, &["--gate".into()]).is_none());
    assert!(dispatch(AdapterKind::Muse, &["--model".into()]).is_none());

    let mut missing_log_reply = Vec::new();
    dispatch_io(
        AdapterKind::Muse,
        &["--gate".into()],
        &mut (&b""[..]),
        &mut missing_log_reply,
    )
    .unwrap()
    .unwrap();
    let missing_log: serde_json::Value = serde_json::from_slice(&missing_log_reply).unwrap();
    assert_eq!(
        missing_log["hookSpecificOutput"]["permissionDecision"],
        "deny"
    );
    assert_eq!(
        missing_log["hookSpecificOutput"]["permissionDecisionReason"],
        "brokkr gate: missing decision log"
    );

    let source = super::super::tests::recording("seat-hook-gate-updated.gate.txt");
    let first = source.lines().next().unwrap();
    let dispatch_log = tempfile::NamedTempFile::new().unwrap();
    let mut dispatch_reply = Vec::new();
    dispatch_io(
        AdapterKind::Muse,
        &[
            "--gate".into(),
            dispatch_log.path().to_str().unwrap().into(),
            "ls".into(),
        ],
        &mut first.as_bytes(),
        &mut dispatch_reply,
    )
    .unwrap()
    .unwrap();
    let ok: serde_json::Value = serde_json::from_slice(&dispatch_reply).unwrap();
    assert_eq!(ok["hookSpecificOutput"]["permissionDecision"], "allow");

    struct FailingWriter;
    impl io::Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let write_err = dispatch_io(
        AdapterKind::Muse,
        &["--gate".into()],
        &mut (&b""[..]),
        &mut FailingWriter,
    )
    .unwrap()
    .unwrap_err();
    assert_eq!(write_err.kind(), io::ErrorKind::BrokenPipe);
}
