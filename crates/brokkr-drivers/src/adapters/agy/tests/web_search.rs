//! Native `web-search` grant on the agy gate and plan-widening refusals
//! (#1269, S1/S2/S3).

use super::boxed::boxed_input;
use super::*;

fn agy_plan(on: &[&str], off: &[&str], admits: Value) -> Value {
    json!({
        "inventory": "known",
        "provider": "agy",
        "harness": "agy",
        "on": on,
        "off": off,
        "admits": admits,
        "argv": [],
        "guards": [],
    })
}

fn with_plan(mut input: Value, extra: &[&str], plan: Value) -> Value {
    input["native_controls"] = plan;
    input["launch_arguments"] = json!({"authored": extra, "managed": []});
    input[crate::native_controls::ROLE_TEXT] = json!("charter");
    input
}

fn run_plan_turn(
    stdout: &str,
    extra: &[&str],
    base: impl FnOnce(&World) -> Value,
    plan: Value,
) -> (World, Vec<crate::Body>) {
    let mut world = World::new();
    let bin = fake_agy(&world.seat(), stdout, "", true, 0);
    let input = with_plan(base(&world), extra, plan);
    let messages = world.run(&bin, extra, input, None);
    let (status, error, _) = ended(&messages).unwrap();
    assert_eq!(status, crate::ResultStatus::Succeeded, "{error:?}");
    (world, messages)
}

fn run_with_plan(base: impl FnOnce(&World) -> Value, plan: Value) -> (Vec<String>, String) {
    let (world, _) = run_plan_turn(
        TOOL_LESS,
        &["--model", FLASH, "--effort", "low"],
        base,
        plan,
    );
    let argv = world.recorded("argv").lines().map(str::to_string).collect();
    (argv, world.recorded("hooks"))
}

fn hook_command(hooks_json: &str) -> String {
    let doc: Value = serde_json::from_str(hooks_json).unwrap();
    doc["brokkr-gate"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_string()
}

/// S1: a launch through the adapter's harness with a plan holding `web-search`
/// writes `search_web` into the engine HOME's hook document (native and boxed),
/// writes no permission rule for `search_web` into `--settings`, and a launch
/// whose plan denies `web-search` omits `search_web` byte for byte.
#[test]
fn launch_puts_search_web_on_gate_only_when_plan_holds_web_search() {
    let held = agy_plan(
        &["web-search"],
        &["web-fetch"],
        json!({"web-search": ["search_web"]}),
    );
    let denied = agy_plan(&[], &["web-fetch", "web-search"], json!({}));

    let (native_on_argv, native_on_hooks) = run_with_plan(|w| w.input(None), held.clone());
    let (native_off_argv, native_off_hooks) = run_with_plan(|w| w.input(None), denied.clone());
    assert_eq!(native_on_argv, native_off_argv);
    assert_eq!(
        native_on_argv.last().map(String::as_str),
        Some(r#"{"permissions":{"allow":[]}}"#)
    );
    assert_eq!(
        hook_command(&native_on_hooks),
        format!("{} 'search_web'", hook_command(&native_off_hooks))
    );
    assert!(hook_command(&native_off_hooks)
        .ends_with("'--gate' 'read_file' 'write_file' 'edit_file' 'run_command' 'manage_task'"));

    let (boxed_on_argv, boxed_on_hooks) = run_with_plan(boxed_input, held);
    let (boxed_off_argv, boxed_off_hooks) = run_with_plan(boxed_input, denied);
    assert_eq!(boxed_on_argv, boxed_off_argv);
    assert_eq!(
        boxed_on_argv.last().map(String::as_str),
        Some(r#"{"permissions":{"allow":["mcp(brokkr/workspace)"]}}"#)
    );
    assert_eq!(
        hook_command(&boxed_on_hooks),
        format!("{} 'search_web'", hook_command(&boxed_off_hooks))
    );
    assert!(hook_command(&boxed_off_hooks).ends_with("'--gate' 'call_mcp_tool'"));
}

/// S2: a plan that admits any tool other than `search_web` (on native or boxed
/// hands) is refused with the typed `LaunchError::UnadmittedTool` naming the
/// tool, before anything is written to the engine's HOME.
#[test]
fn plan_admitting_another_tool_is_refused_before_writing_any_hook_document() {
    let world = World::new();
    let homes = Homes {
        temp: Path::new("/nonexistent-agy-homes"),
        operator: None,
    };
    let seat = argv(&["--model", FLASH]);
    let extra = ["--model", FLASH];
    let never = |_: Homes<'_>, _: Written<'_>| -> Result<Home, LaunchError> {
        panic!("a refused launch writes no hook document and makes no HOME")
    };

    for (label, base, tool) in [
        ("native", world.input(None), "run_command"),
        ("boxed", boxed_input(&world), "read_file"),
    ] {
        let plan = agy_plan(
            &["web-search"],
            &["web-fetch"],
            json!({"web-search": [tool]}),
        );
        let input = with_plan(base, &extra, plan);
        let (_, controls) =
            crate::adapters::composed_launch_with_controls("agy", &seat, &input).unwrap();
        let refused = prepared_with(
            "agy",
            &seat,
            &input,
            false,
            controls.as_ref(),
            (homes, Path::new("/b")),
            never,
        )
        .err()
        .unwrap();
        assert!(
            matches!(refused, LaunchError::UnadmittedTool(ref name) if name == tool),
            "{label}: {refused:?}"
        );
    }
}

/// S3: `plan_turn_in` refuses invalid `native_controls`, unanswered
/// `web-search` (floor), and unconsumed plan `argv` before `prepared` runs,
/// pinning each exact refusal message.
#[test]
fn plan_turn_refuses_invalid_native_controls_before_preparing() {
    let world = World::new();
    let seat = argv(&["--model", FLASH]);
    let extra = ["--model", FLASH];
    let roots = (PathBuf::from("/nonexistent-tmp"), None);

    // Invalid (null) native_controls refuses before prepared runs.
    let mut null_plan = world.input(None);
    null_plan["native_controls"] = Value::Null;
    let err = plan_turn_in("agy", &seat, &null_plan, false, &[], roots.clone())
        .err()
        .unwrap()
        .to_string();
    assert_eq!(
        err,
        "refusing to invoke the agent CLI: the engine computed no capability authority for \
         this site, and a harness is never launched on its own defaults — everything is off \
         until the realm lists it (decision 0065 ruling 4)"
    );

    // Floor: unanswered web-search refuses before prepared runs.
    let unanswered = with_plan(
        world.input(None),
        &extra,
        agy_plan(&[], &["web-fetch"], json!({})),
    );
    let err = plan_turn_in("agy", &seat, &unanswered, false, &[], roots.clone())
        .err()
        .unwrap()
        .to_string();
    assert_eq!(
        err,
        "refusing to invoke the agent CLI: provider 'agy' is known to carry native capability \
         'web-search', and the capability plan neither holds it nor switches it off; a known native power \
         is launched only with a delivered control for it, never on what absence implies \
         (decision 0066 ruling 1)"
    );

    // Unconsumed plan argv refuses before prepared runs.
    let mut argv_plan = agy_plan(&[], &["web-search"], json!({}));
    argv_plan["argv"] = json!(["--extra"]);
    let with_argv = with_plan(world.input(None), &extra, argv_plan);
    let err = plan_turn_in("agy", &seat, &with_argv, false, &[], roots)
        .err()
        .unwrap()
        .to_string();
    assert_eq!(
        err,
        "refusing to invoke the agent CLI: the capability plan carries managed arguments for \
         provider 'agy', which its launch does not consume; a control that cannot reach the \
         final command is refused rather than recorded and dropped (decision 0066 ruling 3)"
    );
}

const HYDROGEN_LOW: &str = "gemini-4-hydrogen-low";
const WEB25_SEARCH_ON: &str = include_str!(
    "../../../../../../docs/evidence/adapters/agy-cli-1-5/web25-03-on-prior-search.ndjson"
);
const WEB25_SEARCH_OFF: &str =
    include_str!("../../../../../../docs/evidence/adapters/agy-cli-1-5/web25-01-off-search.ndjson");
const WEB25_BOX_SEARCH: &str = include_str!(
    "../../../../../../docs/evidence/adapters/agy-cli-1-5/web25-10-box-search-and-hands.ndjson"
);
const L2C_PERM_COLD: &str =
    include_str!("../../../../../../docs/evidence/adapters/agy-cli-1-5/l2c-19-perm-cold.ndjson");
const L2C_PERM_REJOIN: &str = include_str!(
    "../../../../../../docs/evidence/adapters/agy-cli-1-5/l2c-22-perm-rejoin-allowed.ndjson"
);
const L2C_PERM_REJOIN_GATED: &str = include_str!(
    "../../../../../../docs/evidence/adapters/agy-cli-1-5/l2c-20-perm-rejoin-gated.ndjson"
);

const NATIVE_WITH_SEARCH: &[&str] = &[
    "read_file",
    "write_file",
    "edit_file",
    "run_command",
    "manage_task",
    "search_web",
];
const NATIVE_WITHOUT_SEARCH: &[&str] = &[
    "read_file",
    "write_file",
    "edit_file",
    "run_command",
    "manage_task",
];
const BOXED_WITH_SEARCH: &[&str] = &["call_mcp_tool", "search_web"];

fn seat_turn_checkpoints(messages: &[crate::Body]) -> Vec<Value> {
    messages
        .iter()
        .filter_map(|body| match body {
            crate::Body::Checkpoint { data, .. } if data["step"] == "seat-turn" => {
                Some(data.clone())
            }
            _ => None,
        })
        .collect()
}

/// J2, J3, J4: the recorded `web25-03` (ran), `web25-01` (denied) and
/// `web25-10` (boxed: denied `read_file`, ran `search_web`, ran
/// `call_mcp_tool`) streams emit the exact whole rows through the fold and
/// through the driver wire, and no search query, path, command or error text
/// reaches any emitted row.
#[test]
fn recorded_web25_turns_emit_exact_tool_observations_and_leak_no_arguments() {
    // Confirm the query and arguments are present in the recorded streams.
    assert!(WEB25_SEARCH_ON.contains("IANA example.com reserved domain"));
    assert!(WEB25_SEARCH_OFF.contains("IANA example.com reserved domain"));
    assert!(WEB25_SEARCH_OFF.contains("tool call denied by pre-tool hook"));
    assert!(WEB25_BOX_SEARCH.contains("IANA example.com reserved domain"));
    assert!(WEB25_BOX_SEARCH.contains("workspace.json"));
    assert!(WEB25_BOX_SEARCH.contains("cat seed.txt"));

    // web25-03: search_web ran -> one tool row carrying its (cid, step_index).
    let on = read_admitted(WEB25_SEARCH_ON, HYDROGEN_LOW, NATIVE_WITH_SEARCH);
    assert_eq!(
        on.rows,
        [
            turn_row(1, HYDROGEN_LOW),
            tool_row(
                1,
                HYDROGEN_LOW,
                "search_web",
                Some("748dd25c-0bb4-4139-8382-5ca1f2c1991c:2"),
            ),
            turn_row(2, HYDROGEN_LOW),
        ]
    );

    // web25-01: search_web denied by gate -> ERROR of unadmitted tool emits no row.
    let off = read_admitted(WEB25_SEARCH_OFF, HYDROGEN_LOW, NATIVE_WITHOUT_SEARCH);
    assert_eq!(
        off.rows,
        [turn_row(1, HYDROGEN_LOW), turn_row(2, HYDROGEN_LOW)]
    );

    // web25-10: boxed with search_web admitted -> denied read_file emits no row,
    // search_web DONE emits one row, call_mcp_tool DONE is excluded.
    let boxed = read_admitted(WEB25_BOX_SEARCH, HYDROGEN_LOW, BOXED_WITH_SEARCH);
    assert_eq!(
        boxed.rows,
        [
            turn_row(1, HYDROGEN_LOW),
            tool_row(
                1,
                HYDROGEN_LOW,
                "search_web",
                Some("c4597826-ec42-426a-a787-7d8efc1c4471:3"),
            ),
            turn_row(2, HYDROGEN_LOW),
            turn_row(3, HYDROGEN_LOW),
        ]
    );

    // No query, file path, command, or hook error text reaches any emitted row.
    let forbidden = [
        "IANA",
        "example.com",
        "reserved domain",
        "workspace.json",
        "cat seed.txt",
        "pre-tool hook",
        "parameters",
    ];
    for (label, rows) in [
        ("web25-03", &on.rows),
        ("web25-01", &off.rows),
        ("web25-10", &boxed.rows),
    ] {
        let serialized = serde_json::to_string(rows).unwrap();
        for needle in forbidden {
            assert!(
                !serialized.contains(needle),
                "{label} leaked {needle}: {serialized}"
            );
        }
    }

    // End-to-end through the driver wire (`prepared_with` -> `gate::listed` -> `AgyFold`).
    let held_plan = agy_plan(
        &["web-search"],
        &["web-fetch"],
        json!({"web-search": ["search_web"]}),
    );
    let denied_plan = agy_plan(&[], &["web-fetch", "web-search"], json!({}));
    let drive = |stdout: &str, base: fn(&World) -> Value, plan: Value| -> Vec<Value> {
        let (_, messages) = run_plan_turn(stdout, &["--model", HYDROGEN_LOW], base, plan);
        seat_turn_checkpoints(&messages)
    };
    assert_eq!(
        drive(WEB25_SEARCH_ON, |w| w.input(None), held_plan.clone()),
        on.rows
    );
    assert_eq!(
        drive(WEB25_SEARCH_OFF, |w| w.input(None), denied_plan),
        off.rows
    );
    assert_eq!(drive(WEB25_BOX_SEARCH, boxed_input, held_plan), boxed.rows);
}

fn agy_tool_step(
    state: &str,
    name: Option<&str>,
    id_part: &str,
    idx_part: &str,
    info: &str,
) -> String {
    let name_part = name
        .map(|n| format!(r#","tool_name":"{n}""#))
        .unwrap_or_default();
    format!(
        r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"{state}"{id_part}{idx_part}{name_part}{info}}}}}"#
    )
}

/// J2 & J3: every arm of the tool-step rule and call-identifier edge cases.
#[test]
fn every_j2_tool_step_arm_and_call_id_edge_case_binds() {
    let cid = "748dd25c-0bb4-4139-8382-5ca1f2c1991c";
    let init = format!(
        r#"{{"event":"init","conversation_id":"{cid}","init":{{"model":"{HYDROGEN_LOW}"}}}}"#
    );
    let resp =
        r#"{"event":"step_update","step_update":{"step_type":"agent_response","state":"DONE"}}"#;
    let end = r#"{"event":"result","result":{"status":"SUCCESS","response":"OK"}}"#;
    let long_tool = "t".repeat(95);

    let c = format!(r#","conversation_id":"{cid}""#);
    let q = r#","tool_info":{"parameters":{"query":"secret-q"}}"#;
    let err_ok = r#","tool_info":{"error":{"message":"command exited 1"}}"#;
    let err_no = r#","tool_info":{"error":{"message":"denied"}}"#;
    let lines = [
        init,
        agy_tool_step("DONE", Some("search_web"), &c, r#","step_index":1"#, q),
        resp.to_string(),
        agy_tool_step("ACTIVE", Some("run_command"), &c, r#","step_index":2"#, ""),
        agy_tool_step("ACTIVE", Some("search_web"), &c, r#","step_index":3"#, ""),
        agy_tool_step(
            "ERROR",
            Some("run_command"),
            &c,
            r#","step_index":2"#,
            err_ok,
        ),
        agy_tool_step(
            "ERROR",
            Some("search_web"),
            &c,
            r#","step_index":3"#,
            err_no,
        ),
        agy_tool_step("DONE", Some("call_mcp_tool"), &c, r#","step_index":4"#, ""),
        agy_tool_step("ERROR", Some("call_mcp_tool"), &c, r#","step_index":5"#, ""),
        agy_tool_step("DONE", None, &c, r#","step_index":6"#, ""),
        agy_tool_step("DONE", Some(""), &c, r#","step_index":7"#, ""),
        agy_tool_step("DONE", Some("search_web"), "", r#","step_index":8"#, ""),
        agy_tool_step(
            "DONE",
            Some("search_web"),
            r#","conversation_id":"not-a-uuid""#,
            r#","step_index":9"#,
            "",
        ),
        agy_tool_step(
            "DONE",
            Some("search_web"),
            r#","conversation_id":123"#,
            r#","step_index":10"#,
            "",
        ),
        agy_tool_step("DONE", Some("search_web"), &c, "", ""),
        agy_tool_step("DONE", Some("search_web"), &c, r#","step_index":-1"#, ""),
        agy_tool_step("DONE", Some(&long_tool), &c, r#","step_index":11"#, ""),
        end.to_string(),
    ];
    let stdout = lines.join("\n") + "\n";
    let read = read_admitted(&stdout, HYDROGEN_LOW, &["run_command", "call_mcp_tool"]);
    assert_eq!(answer(read.fold.verdict(0, false)), "OK");
    let mut expected = vec![
        tool_row(1, HYDROGEN_LOW, "search_web", Some(&format!("{cid}:1"))),
        turn_row(1, HYDROGEN_LOW),
        tool_row(1, HYDROGEN_LOW, "run_command", Some(&format!("{cid}:2"))),
    ];
    expected.resize(8, tool_row(1, HYDROGEN_LOW, "search_web", None));
    expected.push(tool_row(
        1,
        HYDROGEN_LOW,
        &long_tool,
        Some(&format!("{cid}:11")),
    ));
    assert_eq!(read.rows, expected);
    let serialized = serde_json::to_string(&read.rows).unwrap();
    assert!(!serialized.contains("secret-q"));
    assert!(!serialized.contains("command exited 1"));
    assert!(!serialized.contains("call_mcp_tool"));
}

/// J3: a rejoined turn's stream (`l2c-22-perm-rejoin-allowed.ndjson` following
/// `l2c-19-perm-cold.ndjson`) starts at its new `step_index` without replaying
/// the cold turn's steps, and `l2c-20-perm-rejoin-gated.ndjson` reflects
/// admitted vs unadmitted `ERROR` handling on a rejoin.
#[test]
fn rejoined_recording_continues_step_index_without_replaying_prior_calls() {
    const CID: &str = "0c4e0aed-f160-4a2c-8bcd-988719249840";
    let cold = read_admitted(L2C_PERM_COLD, FLASH, NATIVE_WITHOUT_SEARCH);
    assert_eq!(
        cold.rows,
        [
            turn_row(1, FLASH),
            tool_row(1, FLASH, "run_command", Some(&format!("{CID}:2"))),
            turn_row(2, FLASH),
        ]
    );

    // Fold the rejoined recording with a rejoin hold (offering CID).
    let fold_rejoin = |stdout: &str, admitted: &'static [&'static str]| -> Vec<Value> {
        let mut fold = AgyFold::new(FLASH, admitted, &[]);
        let mut plan = crate::adapters::LaunchPlan::cold(Vec::new(), "agy-conversation", None);
        plan.rejoining = Some(CID.to_string());
        plan.harness_version = Some("1.5.18".to_string());
        let mut hold = LaunchHold::new("agy", plan);
        let (mut rows, mut record) = (Vec::new(), Map::new());
        for line in stdout.lines() {
            let mut emitted = |row: &crate::adapters::Emitted| rows.push(row.row.clone());
            let step = fold.read(line.as_bytes(), &mut record, &mut hold, &mut emitted);
            assert!(matches!(step, crate::adapters::stream_turn::Line::Read));
        }
        rows
    };

    let expected_step_7 = [
        turn_row(1, FLASH),
        tool_row(1, FLASH, "run_command", Some(&format!("{CID}:7"))),
        turn_row(2, FLASH),
    ];
    // Rejoin emits only step 7 (never replays step 2 from l2c-19).
    assert_eq!(
        fold_rejoin(L2C_PERM_REJOIN, NATIVE_WITHOUT_SEARCH),
        expected_step_7
    );
    // Rejoin with ERROR on run_command: observed when admitted, absent when not.
    assert_eq!(
        fold_rejoin(L2C_PERM_REJOIN_GATED, NATIVE_WITHOUT_SEARCH),
        expected_step_7
    );
    let gated_unadmitted = fold_rejoin(L2C_PERM_REJOIN_GATED, BOXED_WITH_SEARCH);
    assert_eq!(gated_unadmitted, [turn_row(1, FLASH), turn_row(2, FLASH)]);
}
