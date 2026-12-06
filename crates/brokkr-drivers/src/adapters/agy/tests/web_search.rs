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

fn run_with_plan(base: impl FnOnce(&World) -> Value, plan: Value) -> (Vec<String>, String) {
    let mut world = World::new();
    let bin = fake_agy(&world.seat(), TOOL_LESS, "", true, 0);
    let extra = ["--model", FLASH, "--effort", "low"];
    let input = with_plan(base(&world), &extra, plan);
    let messages = world.run(&bin, &extra, input, None);
    let (status, error, _) = ended(&messages).unwrap();
    assert_eq!(status, crate::ResultStatus::Succeeded, "{error:?}");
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
