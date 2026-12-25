//! Native `web-search` grant on the agy gate and plan-widening refusals
//! (#1269, S1/S2/S3).

use super::boxed::{boxed_input, recorded_box};
use super::*;
use crate::adapters::spawn::{ConcludeError, Unstarted};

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
    let web25_search_on = recorded_box("web25-03-on-prior-search.ndjson");
    let web25_search_off = recorded_box("web25-01-off-search.ndjson");
    let web25_box_search = recorded_box("web25-10-box-search-and-hands.ndjson");

    // Confirm the query and arguments are present in the recorded streams.
    assert!(web25_search_on.contains("IANA example.com reserved domain"));
    assert!(web25_search_off.contains("IANA example.com reserved domain"));
    assert!(web25_search_off.contains("tool call denied by pre-tool hook"));
    assert!(web25_box_search.contains("IANA example.com reserved domain"));
    assert!(web25_box_search.contains("workspace.json"));
    assert!(web25_box_search.contains("cat seed.txt"));

    // web25-03: search_web ran -> one tool row carrying its (cid, step_index).
    let on = read_admitted(&web25_search_on, HYDROGEN_LOW, NATIVE_WITH_SEARCH);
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
    let off = read_admitted(&web25_search_off, HYDROGEN_LOW, NATIVE_WITHOUT_SEARCH);
    assert_eq!(
        off.rows,
        [turn_row(1, HYDROGEN_LOW), turn_row(2, HYDROGEN_LOW)]
    );

    // web25-10: boxed with search_web admitted -> denied read_file emits no row,
    // search_web DONE emits one row, call_mcp_tool DONE is excluded.
    let boxed = read_admitted(&web25_box_search, HYDROGEN_LOW, BOXED_WITH_SEARCH);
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
        drive(&web25_search_on, |w| w.input(None), held_plan.clone()),
        on.rows
    );
    assert_eq!(
        drive(&web25_search_off, |w| w.input(None), denied_plan),
        off.rows
    );
    assert_eq!(drive(&web25_box_search, boxed_input, held_plan), boxed.rows);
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
    let l2c_perm_cold = recorded_box("l2c-19-perm-cold.ndjson");
    let l2c_perm_rejoin = recorded_box("l2c-22-perm-rejoin-allowed.ndjson");
    let l2c_perm_rejoin_gated = recorded_box("l2c-20-perm-rejoin-gated.ndjson");
    let cold = read_admitted(&l2c_perm_cold, FLASH, NATIVE_WITHOUT_SEARCH);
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
        let mut fold = AgyFold::new(FLASH, None, admitted, &[]);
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
        fold_rejoin(&l2c_perm_rejoin, NATIVE_WITHOUT_SEARCH),
        expected_step_7
    );
    // Rejoin with ERROR on run_command: observed when admitted, absent when not.
    assert_eq!(
        fold_rejoin(&l2c_perm_rejoin_gated, NATIVE_WITHOUT_SEARCH),
        expected_step_7
    );
    let gated_unadmitted = fold_rejoin(&l2c_perm_rejoin_gated, BOXED_WITH_SEARCH);
    assert_eq!(gated_unadmitted, [turn_row(1, FLASH), turn_row(2, FLASH)]);
}

/// F1 through the fold: every odd `tool_info` shape on a `search_web` `DONE`
/// step yields the exact same seat-turn rows and answer as the clean recording.
#[test]
fn odd_tool_info_shapes_on_search_web_done_step_fold_identically_to_clean_recording() {
    let clean_stream = recorded_box("web25-03-on-prior-search.ndjson");
    let clean = read_admitted(&clean_stream, HYDROGEN_LOW, NATIVE_WITH_SEARCH);
    let clean_answer = answer(clean.fold.verdict(0, false));
    let needle = r#","tool_info":{"name":"search_web","parameters":{"query":"IANA example.com reserved domain"}}"#;
    assert!(clean_stream.contains(needle));

    let shapes = [
        ("absent", ""),
        ("null", r#","tool_info":null"#),
        ("array", r#","tool_info":["bad"]"#),
        ("object", r#","tool_info":{}"#),
        ("repeated", r#","tool_info":{},"tool_info":{}"#),
        ("repeated-error", r#","tool_info":{"error":{},"error":{}}"#),
    ];
    for (label, replacement) in shapes {
        let mutated = clean_stream.replace(needle, replacement);
        let folded = read_admitted(&mutated, HYDROGEN_LOW, NATIVE_WITH_SEARCH);
        assert_eq!(folded.rows, clean.rows, "{label} rows");
        assert_eq!(
            answer(folded.fold.verdict(0, false)),
            clean_answer,
            "{label} answer"
        );
    }
}

/// Fake `agy` binary for F3 driver tests: answers `--version`, plants a
/// transcript and conversation db in its engine HOME so keep-for-rejoin can
/// publish when `refused_to_start` is false, prints `stdout`/`stderr`, and
/// exits `code`.
fn fake_agy_with_rejoin_state(
    dir: &Path,
    cid: &str,
    (stdout, stderr, code): (&str, &str, i32),
) -> std::path::PathBuf {
    for (name, body) in [("stdout", stdout), ("stderr", stderr)] {
        std::fs::write(dir.join(name), body).unwrap();
    }
    let d = dir.display();
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then\n\
           printf '1.5.25\\n'; exit 0\n\
         fi\n\
         cat > /dev/null\n\
         logs=\"$HOME/.gemini/antigravity-cli/brain/{cid}/.system_generated/logs\"\n\
         convs=\"$HOME/.gemini/antigravity-cli/conversations\"\n\
         mkdir -p \"$logs\" \"$convs\"\n\
         printf '{{\"step_index\":0,\"role\":\"USER\",\"text\":\"hi\",\"created_at\":\"2026-12-08T00:00:00Z\"}}\\n' > \"$logs/transcript.jsonl\"\n\
         printf 'db' > \"$convs/{cid}.db\"\n\
         cat '{d}/stderr' >&2\n\
         cat '{d}/stdout'\n\
         exit {code}\n"
    );
    crate::adapters::tests::executable(dir, "agy", &script)
}

fn turn_prompt(
    world: &mut World,
    bin: &Path,
    prompt: &str,
    input: &Value,
) -> (Result<Invocation, Ended>, Vec<Value>) {
    world.set(bin);
    let (binary, extra) = (bin.to_string_lossy(), argv(&["--model", FLASH]));
    let pinned = crate::adapters::Pinned {
        binary: &binary,
        extra: &extra,
        idempotency_key: None,
    };
    let mut emitted = Vec::new();
    let outcome = turn(
        pinned,
        StartMode::default(),
        (prompt, input, &[]),
        &mut |row: &crate::adapters::Emitted| emitted.push(row.row.clone()),
    );
    (outcome, emitted)
}

fn work_boundary_lines(cid: &str) -> (String, &'static str, String, String) {
    let init =
        format!(r#"{{"event":"init","conversation_id":"{cid}","init":{{"model":"{FLASH}"}}}}"#);
    let answer =
        r#"{"event":"step_update","step_update":{"step_type":"agent_response","state":"DONE"}}"#;
    let ran_tool = format!(
        r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"DONE","conversation_id":"{cid}","step_index":1,"tool_name":"write_file"}}}}"#
    );
    let denied_tool = format!(
        r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"ERROR","conversation_id":"{cid}","step_index":1,"tool_name":"search_web"}}}}"#
    );
    (init, answer, ran_tool, denied_tool)
}

fn drive_declared(
    cid: &str,
    stream: &str,
    stderr: &str,
    code: i32,
) -> (Result<Invocation, Ended>, bool, bool) {
    let mut world = World::new();
    let bin = fake_agy_with_rejoin_state(&world.seat(), cid, (stream, stderr, code));
    let input = super::rejoin::declared_work_input(&world);
    let (outcome, emitted) = turn_prompt(&mut world, &bin, "prompt", &input);
    let kept_started = emitted.iter().any(|row| row["step"] == "harness-started");
    let kept_rejoin = super::keep::kept_parent(&world.operator_home())
        .join(cid)
        .join(crate::adapters::agy::rejoin::REJOIN_DIR)
        .exists();
    (outcome, kept_started, kept_rejoin)
}

fn run_declared(cid: &str, stream: &str, stderr: &str, code: i32) -> (Vec<crate::Body>, bool) {
    let mut world = World::new();
    let bin = fake_agy_with_rejoin_state(&world.seat(), cid, (stream, stderr, code));
    let input = super::rejoin::declared_work_input(&world);
    let messages = world.run(&bin, &["--model", FLASH], input, None);
    let kept_rejoin = super::keep::kept_parent(&world.operator_home())
        .join(cid)
        .join(crate::adapters::agy::rejoin::REJOIN_DIR)
        .exists();
    (messages, kept_rejoin)
}

fn assert_refused_ending_work_boundary(
    cid: &str,
    label: &str,
    streams: (&str, &str, &str),
    (stderr, code, want_refusal): (&str, i32, &str),
) {
    let (answered_stream, tool_stream, denied_stream) = streams;
    let (ans_drive, ans_started, ans_kept) = drive_declared(cid, answered_stream, stderr, code);
    let (tool_drive, tool_started, tool_kept) = drive_declared(cid, tool_stream, stderr, code);
    let (den_drive, den_started, den_kept) = drive_declared(cid, denied_stream, stderr, code);

    let want_typed = crate::PreSessionRefusal::from_parts(
        crate::RefusalClass::Other,
        want_refusal.to_string(),
        None,
        None,
    );
    let ans_drive = ans_drive.map(drop);
    let Err(Ended::Late(ans_late)) = ans_drive else {
        panic!("{label} answered drive: expected Ended::Late, got {ans_drive:?}");
    };
    assert_eq!(ans_late, want_typed, "{label} answered refusal");
    let tool_drive = tool_drive.map(drop);
    let Err(Ended::Late(tool_late)) = tool_drive else {
        panic!("{label} tool drive: expected Ended::Late, got {tool_drive:?}");
    };
    assert_eq!(tool_late, ans_late, "{label} tool refusal matches answered");
    assert!(ans_started && ans_kept, "{label} answered kept rejoin");
    assert_eq!(tool_started, ans_started, "{label} tool harness-started");
    assert_eq!(tool_kept, ans_kept, "{label} tool kept rejoin");

    let den_inv = den_drive.expect("denied-only stays before-start Ok(Invocation)");
    assert_eq!(
        den_inv.refusal.as_ref(),
        Some(&ans_late),
        "{label} denied refusal matches typed refusal"
    );
    assert!(
        !den_started && !den_kept,
        "{label} denied must not keep rejoin"
    );

    let (ans_msgs, ans_full_kept) = run_declared(cid, answered_stream, stderr, code);
    let (tool_msgs, tool_full_kept) = run_declared(cid, tool_stream, stderr, code);
    let (den_msgs, den_full_kept) = run_declared(cid, denied_stream, stderr, code);

    assert_eq!(ended(&ans_msgs), None, "{label} answered run_seat");
    assert_eq!(ended(&tool_msgs), None, "{label} tool run_seat");
    assert!(
        super::rejoin::harness_started(&ans_msgs).is_some() && ans_full_kept,
        "{label} answered full keep"
    );
    assert!(
        super::rejoin::harness_started(&tool_msgs).is_some() && tool_full_kept,
        "{label} tool full keep"
    );

    let (den_status, den_err, den_refusal) = den_msgs
        .iter()
        .find_map(|body| match body {
            crate::Body::Result {
                status,
                error,
                refusal,
                ..
            } => Some((*status, error.as_deref(), refusal.as_ref())),
            _ => None,
        })
        .expect("denied-only emits before-start failure result");
    assert_eq!(
        den_status,
        crate::ResultStatus::Failed,
        "{label} denied status"
    );
    let want_attributed = want_typed
        .attributed("agy", None)
        .expect("agy refusal attribution is valid");
    assert_eq!(
        den_refusal,
        Some(&want_attributed),
        "{label} denied typed refusal"
    );
    assert!(
        den_err.is_some_and(|e| e.contains(want_refusal)),
        "{label} denied error: {den_err:?}"
    );
    assert!(
        super::rejoin::harness_started(&den_msgs).is_none() && !den_full_kept,
        "{label} denied full no keep"
    );
}

const WORK_BOUNDARY_CHILD: &str = "BROKKR_TEST_AGY_WORK_BOUNDARY_CHILD";

fn run_refused_ending_work_boundary_cases(refused_endings: &[(&str, &str, &str, i32, String)]) {
    const CID: &str = "748dd25c-0bb4-4139-8382-5ca1f2c1991c";
    let (init, answer_step, ran_tool, denied_tool) = work_boundary_lines(CID);
    for (label, end_row, stderr, code, want_refusal) in refused_endings {
        let build = |step: &str| match end_row.is_empty() {
            true => format!("{init}\n{step}\n"),
            false => format!("{init}\n{step}\n{end_row}\n"),
        };
        let (answered_stream, tool_stream, denied_stream) =
            (build(answer_step), build(&ran_tool), build(&denied_tool));
        assert_refused_ending_work_boundary(
            CID,
            label,
            (&answered_stream, &tool_stream, &denied_stream),
            (stderr, *code, want_refusal),
        );
    }
}

/// F3 through the driver: a tool call that ran before the first answer counts
/// as work begun, matching an answered turn across `concluded()`,
/// `lost::refusal_to_start`, keep-for-rejoin publication, and `run_seat` —
/// including the rendered late-refusal reason words printed at the shared
/// adapter boundary (`lost::invocation_failed`) — for every refused ending the
/// driver knows (print timeout and signed-out). A denied tool step emits no row
/// and keeps the before-the-start outcome.
#[test]
fn tool_before_answer_matches_answered_turn_on_refused_endings_while_denied_tool_stays_before_start(
) {
    let timeout_result = r#"{"event":"result","result":{"status":"ERROR","response":""}}"#;
    let signed_out_result = r#"{"event":"result","result":{"status":"ERROR","response":"","error":"authentication failed or timed out"}}"#;
    let refused_endings = [
        (
            "print-timeout",
            timeout_result,
            "",
            3,
            status_first(PRINT_TIMEOUT_WORDS, "ERROR"),
        ),
        (
            "signed-out-result",
            signed_out_result,
            "",
            1,
            status_first(SIGNED_OUT_WORDS, "ERROR"),
        ),
        (
            "signed-out-stderr",
            "",
            "authentication failed or timed out\n",
            1,
            SIGNED_OUT_WORDS.to_string(),
        ),
    ];

    if std::env::var_os(WORK_BOUNDARY_CHILD).is_some() {
        run_refused_ending_work_boundary_cases(&refused_endings);
        return;
    }

    let test_name = concat!(
        module_path!(),
        "::tool_before_answer_matches_answered_turn_on_refused_endings_while_denied_tool_stays_before_start"
    )
    .strip_prefix("brokkr_drivers::")
    .unwrap();
    let child = {
        let _env = crate::env_guard::EnvGuard::lock();
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test_name, "--nocapture", "--test-threads=1"])
            .env(WORK_BOUNDARY_CHILD, "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "child failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("1 passed"), "stdout:\n{stdout}");

    // Each refused ending runs `run_seat` for answered, tool-before-answer,
    // then denied-only; answered and tool-before-answer must each print the
    // exact rendered late-refusal reason through `lost::invocation_failed`,
    // while denied-only emits a before-start `Body::Result::Failed`.
    const LOST_SUFFIX: &str = "; the command was spawned, so no result is sent";
    let expected_lost: Vec<String> = refused_endings
        .iter()
        .flat_map(|(_, _, _, _, want_refusal)| {
            let line = format!("{want_refusal}{LOST_SUFFIX}");
            [line.clone(), line]
        })
        .collect();
    let actual_lost: Vec<&str> = stderr
        .lines()
        .filter(|line| line.ends_with(LOST_SUFFIX))
        .collect();
    assert_eq!(actual_lost, expected_lost, "stderr:\n{stderr}");
}

/// F3 through `observed_outcome()`: a tool call that emitted a `seat-turn` row
/// before any answer absorbs a prompt `BrokenPipe` on exit 0 just like a
/// finished answer (surfacing `Failure::Unended` rather than the prompt write
/// error), while a denied tool step that emitted no row leaves `BrokenPipe`
/// unabsorbed.
#[test]
fn tool_before_answer_absorbs_prompt_broken_pipe_while_denied_tool_does_not() {
    const CID: &str = "748dd25c-0bb4-4139-8382-5ca1f2c1991c";
    let (init, answer, ran_tool, denied_tool) = work_boundary_lines(CID);
    let large_prompt = "x".repeat(1 << 20);
    let drive_no_stdin = |stream: &str| {
        let mut world = World::new();
        let dir = world.seat();
        std::fs::write(dir.join("stdout"), stream).unwrap();
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then printf '1.5.25\\n'; exit 0; fi\n\
             cat '{}/stdout'\n\
             exit 0\n",
            dir.display()
        );
        let bin = crate::adapters::tests::executable(&dir, "agy", &script);
        let input = world.input(None);
        turn_prompt(&mut world, &bin, &large_prompt, &input).0
    };

    let want_unended = fold::Failed {
        failure: Failure::Unended,
        seen: fold::Seen::default(),
    };
    match drive_no_stdin(&format!("{init}\n{answer}\n")).map(drop) {
        Err(Ended::Failed(actual)) => {
            assert_eq!(actual, want_unended, "answered turn absorbs BrokenPipe");
        }
        other => panic!("answered turn: expected Ended::Failed(Unended), got {other:?}"),
    }
    match drive_no_stdin(&format!("{init}\n{ran_tool}\n")).map(drop) {
        Err(Ended::Failed(actual)) => {
            assert_eq!(
                actual, want_unended,
                "tool-before-answer absorbs BrokenPipe"
            );
        }
        other => panic!("tool-before-answer: expected Ended::Failed(Unended), got {other:?}"),
    }
    match drive_no_stdin(&format!("{init}\n{denied_tool}\n")).map(drop) {
        Err(Ended::Concluded(ConcludeError::Unstarted(Unstarted::Prompt(err)))) => {
            assert_eq!(
                err.kind(),
                std::io::ErrorKind::BrokenPipe,
                "expected BrokenPipe prompt write error, got: {err:?}"
            );
        }
        other => panic!(
            "denied-only tool must not absorb BrokenPipe: expected Ended::Concluded(Prompt), got {other:?}"
        ),
    }
}
