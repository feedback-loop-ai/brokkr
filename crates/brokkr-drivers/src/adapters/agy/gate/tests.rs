//! The gate mode and the hook that runs it (#1200, G8).

use serde_json::{json, Value};

use super::*;
use crate::native_controls::SealedBoundary;

fn names(listed: &[&str]) -> Vec<String> {
    listed.iter().map(|name| name.to_string()).collect()
}

/// What the gate handed `listed` prints for `input`, parsed.
fn answered(listed: &[&str], input: &str) -> Value {
    let mut printed = Vec::new();
    gate(&names(listed), input.as_bytes(), &mut printed).unwrap();
    let printed = String::from_utf8(printed).unwrap();
    assert_eq!(printed.matches('\n').count(), 1, "{printed}");
    serde_json::from_str(&printed).unwrap()
}

/// Only an agy driver handed `--gate` first is the gate.
#[test]
fn the_gate_is_an_agy_driver_handed_its_word_first() {
    let handed = names(&["--gate", "read_file", "run_command"]);
    assert_eq!(gate_listed(AdapterKind::Agy, &handed), Some(&handed[1..]));
    assert_eq!(gate_listed(AdapterKind::Agy, &handed[..1]), Some(&[][..]));
    assert_eq!(gate_listed(AdapterKind::Qoder, &handed), None);
    let seat = names(&["--model", "gemini-4-neon", "--gate"]);
    assert_eq!(gate_listed(AdapterKind::Agy, &seat), None);
    assert_eq!(gate_listed(AdapterKind::Agy, &[]), None);
}

/// A listed tool is left to agy's own permission check; any other is
/// denied, by its name and nothing else (`gate-prior-grant`).
#[test]
fn a_listed_tool_is_left_to_its_rules_and_another_is_denied_by_name() {
    let listed = ["read_file", "run_command"];
    let call = |name: &str| json!({"hookEventName": "PreToolUse", "toolCall": {"name": name}});
    assert_eq!(
        answered(&listed, &call("run_command").to_string()),
        json!({"decision": "deny_unless_prior_grant"})
    );
    assert_eq!(
        answered(&listed, &call("search_web").to_string()),
        json!({"decision": "deny", "reason": "the engine's gate does not offer the tool search_web"})
    );
}

/// What the gate cannot read is denied: no JSON, or JSON naming no tool.
/// A listed name inside another tool's arguments, or anywhere but the
/// call's own name, allows nothing.
#[test]
fn an_unread_call_and_a_name_only_in_the_arguments_are_denied() {
    let unread = json!({"decision": "deny", "reason": "the engine's gate could not read the tool call, so it is denied"});
    for (label, input) in [
        ("not-json", "not json"),
        ("empty", ""),
        ("empty-tool-call", r#"{"toolCall": {}}"#),
        ("missing-tool-call", r#"{"name": "run_command"}"#),
        ("hook-call-arr", r#"[{"name": "run_command"}]"#),
        ("tool-call-arr", r#"{"toolCall": ["run_command"]}"#),
        ("tool-call-null", r#"{"toolCall": null}"#),
        ("name-null", r#"{"toolCall": {"name": null}}"#),
        ("name-int", r#"{"toolCall": {"name": 42}}"#),
        (
            "name-one-key-obj",
            r#"{"toolCall": {"name": {"run_command": null}}}"#,
        ),
    ] {
        assert_eq!(
            answered(&["run_command"], input),
            unread,
            "{label}: {input}"
        );
    }
    let smuggled = json!({
        "lastUserInput": "run_command",
        "toolCall": {"name": "invoke_subagent", "args": {"name": "run_command", "tool": "run_command"}},
    });
    assert_eq!(
        answered(&["run_command"], &smuggled.to_string()),
        json!({"decision": "deny", "reason": "the engine's gate does not offer the tool invoke_subagent"})
    );
}

/// The hooks document the record's gate turns ran under
/// (`documents/gate.hooks.json`), its hook named `gate`, read when the
/// test runs: the record lives outside the crate, so no `include_str!`
/// may reach it (packaging's `no_crate_includes_a_file_from_outside_itself`).
fn recorded_hooks() -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/evidence/adapters/agy-cli-1-5/documents/gate.hooks.json"
    );
    std::fs::read_to_string(path).unwrap()
}

/// A `brokkr` path holding a space and a quote.
const BROKKR: &str = "/opt/it's my/brokkr";

/// `document`'s one hook's command, taken out of it.
fn command_of(document: &mut Value) -> String {
    let hook = &mut document["PreToolUse"][0]["hooks"][0];
    let command = hook["command"].as_str().unwrap().to_string();
    hook["command"] = Value::Null;
    command
}

/// `command` split as a shell splits it.
fn split(command: &str) -> Vec<String> {
    let out = std::process::Command::new("sh")
        .args(["-c", &format!("printf '%s\\n' {command}")])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let printed = String::from_utf8(out.stdout).unwrap();
    printed.lines().map(str::to_string).collect()
}

/// The engine HOME's one hook is the record's document under the name
/// `brokkr-gate`: every tool, ten seconds. Its command, as a shell splits
/// it, is the engine's own binary in gate mode handed the level-1 list
/// where the hands are native (J10), and `call_mcp_tool` alone where they
/// are boxed (#1224, `box-engine-workspace-tool`).
#[test]
fn the_hook_runs_the_gate_on_every_tool_with_the_level_one_list_or_the_mcp_tool_alone() {
    let mut recorded: Value = serde_json::from_str(&recorded_hooks()).unwrap();
    let mut golden = recorded["gate"].take();
    command_of(&mut golden);
    let program = [BROKKR, "driver", "agy", "--", "--gate"];
    let level_one = [
        "read_file",
        "write_file",
        "edit_file",
        "run_command",
        "manage_task",
    ];
    let rules = ["mcp(brokkr/workspace)".to_string()];
    let lists: [(Hands<'_>, &[&str]); 2] = [
        (Hands::Native, &level_one),
        (
            Hands::Boxed(SealedBoundary::Namespace, &rules),
            &["call_mcp_tool"],
        ),
    ];
    for (hands, list) in lists {
        let written = hooks(Path::new(BROKKR), &listed(hands, WebSearch::Off)).unwrap();
        let mut document: Value = serde_json::from_str(&written).unwrap();
        let keys: Vec<&String> = document.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["brokkr-gate"]);
        let mut hook = document["brokkr-gate"].take();
        let command = command_of(&mut hook);
        assert_eq!(hook, golden);
        let words = names(&[&program[..], list].concat());
        assert_eq!(split(&command), words, "{command}");
        // Every word quoted, the program's quote closed, escaped, reopened.
        let quoted: Vec<String> = words
            .iter()
            .skip(1)
            .map(|word| format!("'{word}'"))
            .collect();
        let program = r"'/opt/it'\''s my/brokkr'";
        assert_eq!(command, format!("{program} {}", quoted.join(" ")));
    }
    use std::os::unix::ffi::OsStrExt;
    let lossy = Path::new(std::ffi::OsStr::from_bytes(b"/opt/\xfdbrokkr"));
    assert!(matches!(
        hooks(lossy, &listed(Hands::Native, WebSearch::Off)),
        Err(LaunchError::Unnamed)
    ));
}

/// Every tool name the fourth measurement's gates saw, `call_mcp_tool`
/// among them, read from their logs when the test runs.
fn recorded_box_names() -> std::collections::BTreeSet<String> {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/evidence/adapters/agy-cli-1-5"
    );
    let logs = [
        "box-engine-workspace-tool",
        "box-reach",
        "box-other-natives",
    ];
    let notices = ["box-default-notice", "box-default-notice-carbon"];
    let mut seen = std::collections::BTreeSet::new();
    for log in logs.iter().chain(&notices) {
        let text = std::fs::read_to_string(format!("{dir}/{log}.hooklog")).unwrap();
        for line in text.lines() {
            let rest = line.strip_prefix("box3 gate saw tool: ").unwrap();
            seen.insert(rest.split(' ').next().unwrap().to_string());
        }
    }
    seen
}

/// The gate a boxed launch hands its list answers `deny_unless_prior_grant`
/// for `call_mcp_tool` and denies by name each of the thirteen native names
/// the record's gates saw (#1224, `box-other-natives`).
#[test]
fn the_boxed_gate_leaves_the_mcp_tool_and_denies_every_native_the_record_saw() {
    let rules = ["mcp(brokkr/workspace)".to_string()];
    let boxed = names(&listed(
        Hands::Boxed(SealedBoundary::Namespace, &rules),
        WebSearch::Off,
    ));
    let call = |name: &str| json!({"toolCall": {"name": name}}).to_string();
    let answer = |name: &str| {
        let mut printed = Vec::new();
        gate(&boxed, call(name).as_bytes(), &mut printed).unwrap();
        serde_json::from_slice::<Value>(&printed).unwrap()
    };
    let mut seen = recorded_box_names();
    assert!(seen.remove("call_mcp_tool"));
    assert_eq!(seen.len(), 13, "{seen:?}");
    assert_eq!(
        answer("call_mcp_tool"),
        json!({"decision": "deny_unless_prior_grant"})
    );
    for native in &seen {
        let reason = format!("the engine's gate does not offer the tool {native}");
        assert_eq!(
            answer(native),
            json!({"decision": "deny", "reason": reason}),
            "{native}"
        );
    }
}

/// With `WebSearch::On`, the gate command appends `search_web` to today's
/// native or boxed list; with `WebSearch::Off`, both commands stay byte for
/// byte identical to the baseline (#1269, S1).
#[test]
fn hooks_command_adds_search_web_only_when_web_search_is_on_for_both_hands() {
    let rules = ["mcp(brokkr/workspace)".to_string()];
    let boxed = Hands::Boxed(SealedBoundary::Namespace, &rules);
    let command = |hands: Hands<'_>, grant: WebSearch| -> String {
        let written = hooks(Path::new(BROKKR), &listed(hands, grant)).unwrap();
        let mut doc: Value = serde_json::from_str(&written).unwrap();
        command_of(&mut doc["brokkr-gate"])
    };
    let head = r"'/opt/it'\''s my/brokkr' 'driver' 'agy' '--' '--gate'";
    assert_eq!(
        command(Hands::Native, WebSearch::Off),
        format!("{head} 'read_file' 'write_file' 'edit_file' 'run_command' 'manage_task'")
    );
    assert_eq!(
        command(Hands::Native, WebSearch::On),
        format!(
            "{head} 'read_file' 'write_file' 'edit_file' 'run_command' 'manage_task' 'search_web'"
        )
    );
    assert_eq!(
        command(boxed, WebSearch::Off),
        format!("{head} 'call_mcp_tool'")
    );
    assert_eq!(
        command(boxed, WebSearch::On),
        format!("{head} 'call_mcp_tool' 'search_web'")
    );
}

/// `web_search` reads admission strictly from the decoded plan: `Off` when
/// absent or denied, `On` only when `web-search` is held and admits
/// `search_web`, and a typed refusal naming the tool for any other admission
/// or missing admission (#1269, S1/S2).
#[test]
fn gate_web_search_reads_only_search_web_and_refuses_any_other_admission() {
    use std::collections::BTreeMap;

    assert_eq!(web_search(None).unwrap(), WebSearch::Off);

    let denied = Controls {
        provider: "agy".to_string(),
        harness: "agy".to_string(),
        denied: names(&["web-fetch", "web-search"]),
        ..Controls::default()
    };
    assert_eq!(web_search(Some(&denied)).unwrap(), WebSearch::Off);

    let held = Controls {
        provider: "agy".to_string(),
        harness: "agy".to_string(),
        held: names(&["web-search"]),
        denied: names(&["web-fetch"]),
        admits: BTreeMap::from([("web-search".to_string(), names(&["search_web"]))]),
        ..Controls::default()
    };
    assert_eq!(web_search(Some(&held)).unwrap(), WebSearch::On);

    // Admitting any other tool refuses with UnadmittedTool naming the tool.
    let other_tool = Controls {
        admits: BTreeMap::from([(
            "web-search".to_string(),
            names(&["search_web", "run_command"]),
        )]),
        ..held.clone()
    };
    assert!(matches!(
        web_search(Some(&other_tool)),
        Err(LaunchError::UnadmittedTool(ref tool)) if tool == "run_command"
    ));

    // Admitting search_web under another capability refuses with UnheldWebSearchAdmission.
    let other_cap = Controls {
        admits: BTreeMap::from([("web-fetch".to_string(), names(&["search_web"]))]),
        ..held.clone()
    };
    let other_cap_err = web_search(Some(&other_cap)).unwrap_err();
    assert!(
        matches!(
            other_cap_err,
            LaunchError::UnheldWebSearchAdmission { ref capability } if capability == "web-fetch"
        ),
        "{other_cap_err:?}"
    );
    assert_eq!(
        other_cap_err.to_string(),
        "refusing to invoke the agent CLI: the capability plan admits 'search_web' under \
         capability 'web-fetch' for an agy seat, which brokkr driver agy places on its gate only \
         when 'web-search' is held and admits it (#1269)"
    );

    // Admitting search_web while web-search is not held refuses with UnheldWebSearchAdmission.
    let unheld_admit = Controls {
        held: names(&["web-fetch"]),
        ..held.clone()
    };
    let unheld_err = web_search(Some(&unheld_admit)).unwrap_err();
    assert!(
        matches!(
            unheld_err,
            LaunchError::UnheldWebSearchAdmission { ref capability } if capability == "web-search"
        ),
        "{unheld_err:?}"
    );
    assert_eq!(
        unheld_err.to_string(),
        "refusing to invoke the agent CLI: the capability plan admits 'search_web' under \
         capability 'web-search' for an agy seat, which brokkr driver agy places on its gate only \
         when 'web-search' is held and admits it (#1269)"
    );

    // Holding web-search without admitting search_web refuses.
    let empty_admit = Controls {
        admits: BTreeMap::new(),
        ..held
    };
    assert!(matches!(
        web_search(Some(&empty_admit)),
        Err(LaunchError::UnadmittedWebSearch)
    ));

    // Pin exact Display wording of both LaunchError variants (decision 0071 ruling 8).
    assert_eq!(
        LaunchError::UnadmittedTool("run_command".to_string()).to_string(),
        "refusing to invoke the agent CLI: the capability plan admits tool 'run_command' for an \
         agy seat, which brokkr driver agy does not place on its gate; only 'search_web' is \
         admitted through the gate (#1269)"
    );
    assert_eq!(
        LaunchError::UnadmittedWebSearch.to_string(),
        "refusing to invoke the agent CLI: the capability plan holds 'web-search' for an agy \
         seat without admitting 'search_web', which brokkr driver agy refuses rather than \
         dropping (#1269)"
    );
}

/// Against the committed pass-two boxed recordings (`web25-10` and `web25-11`),
/// the boxed gate with `WebSearch::On` leaves `call_mcp_tool` and `search_web`
/// to `deny_unless_prior_grant` while denying `read_file` and `run_command` by
/// name (#1269, S1).
#[test]
fn boxed_gate_with_web_search_matches_recorded_hooklog_decisions() {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/evidence/adapters/agy-cli-1-5"
    );
    let rules = ["mcp(brokkr/workspace)".to_string()];
    let boxed_on = names(&listed(
        Hands::Boxed(SealedBoundary::Namespace, &rules),
        WebSearch::On,
    ));
    let mut seen = Vec::new();
    for file in [
        "web25-10-box-search-and-hands.hooklog",
        "web25-11-box-native-still-off.hooklog",
    ] {
        let text = std::fs::read_to_string(format!("{dir}/{file}")).unwrap();
        for line in text.lines() {
            let entry: Value = serde_json::from_str(line).unwrap();
            let name = entry["toolCall"]["name"].as_str().unwrap().to_string();
            seen.push((name, line.to_string()));
        }
    }
    assert_eq!(
        seen.iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["read_file", "search_web", "call_mcp_tool", "run_command"]
    );
    for (name, raw) in seen {
        let mut printed = Vec::new();
        gate(&boxed_on, raw.as_bytes(), &mut printed).unwrap();
        let decision: Value = serde_json::from_slice(&printed).unwrap();
        if matches!(name.as_str(), "call_mcp_tool" | "search_web") {
            assert_eq!(
                decision,
                json!({"decision": "deny_unless_prior_grant"}),
                "{name}"
            );
        } else {
            assert_eq!(
                decision,
                json!({
                    "decision": "deny",
                    "reason": format!("the engine's gate does not offer the tool {name}")
                }),
                "{name}"
            );
        }
    }
}
