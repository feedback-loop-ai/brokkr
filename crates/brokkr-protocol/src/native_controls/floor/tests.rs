//! Known-power floor and argv-free composition tests for `agy`, beside
//! unchanged `qoder`, `exec` and `<custom>` composition (#1269, S3).

use crate::native_controls::{
    compose_for_provider, dsh, known_powers, Composed, Controls, Inventory, ListFlag, Refusal,
    Selection,
};

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_string()).collect()
}

fn plan(harness: &str, held: &[&str], denied: &[&str]) -> Controls {
    Controls {
        provider: harness.to_string(),
        harness: harness.to_string(),
        inventory: Inventory::Known,
        held: argv(held),
        denied: argv(denied),
        ..Controls::default()
    }
}

fn unconsumed_cause(what: &str, provider: &str) -> Refusal {
    Refusal {
        authored: false,
        cause: format!(
            "the capability plan carries {what} for provider '{provider}', which its launch does not \
             consume; a control that cannot reach the final command is refused rather than \
             recorded and dropped (decision 0066 ruling 3)"
        ),
    }
}

#[test]
fn agy_is_known_to_carry_web_search_alone_and_the_floor_refuses_an_unanswered_plan() {
    assert_eq!(known_powers("agy"), ["web-search"]);
    assert_eq!(known_powers("qoder"), [""; 0]);
    assert_eq!(known_powers("exec"), [""; 0]);
    assert_eq!(known_powers("<custom>"), [""; 0]);

    let unmeasured = Controls {
        provider: "agy".to_string(),
        harness: "agy".to_string(),
        inventory: Inventory::Unmeasured("no assessment".to_string()),
        ..Controls::default()
    };
    let wrong_harness = plan("claude", &[], &["web-search"]);
    let unanswered = plan("agy", &[], &["web-fetch"]);

    for (label, controls, problem) in [
        (
            "unmeasured",
            unmeasured,
            "declares the provider's inventory unmeasured (no assessment)",
        ),
        (
            "wrong-harness",
            wrong_harness,
            "was resolved for harness 'claude'",
        ),
        (
            "unanswered-web-search",
            unanswered,
            "neither holds it nor switches it off",
        ),
    ] {
        assert_eq!(
            compose_for_provider("agy", &[], &[], &controls),
            Err(Refusal {
                authored: false,
                cause: format!(
                    "provider 'agy' is known to carry native capability 'web-search', and the capability \
                     plan {problem}; a known native power is launched only with a delivered \
                     control for it, never on what absence implies (decision 0066 ruling 1)"
                ),
            }),
            "{label}"
        );
    }

    // Both holding web-search and denying web-search pass the floor; web-fetch
    // is not a known power of agy and need not be named for the floor to pass.
    for (label, controls) in [
        ("held", plan("agy", &["web-search"], &[])),
        ("denied", plan("agy", &[], &["web-search"])),
    ] {
        assert_eq!(
            compose_for_provider("agy", &argv(&["--model", "gemini-4-neon"]), &[], &controls),
            Ok(Composed {
                extra: argv(&["--model", "gemini-4-neon"]),
                managed: Vec::new(),
            }),
            "{label}"
        );
    }
}

#[test]
fn agy_refuses_unconsumed_argv_overlay_and_selection_while_qoder_exec_and_custom_are_unchanged() {
    let mut with_argv = plan("agy", &[], &["web-search"]);
    with_argv.argv = argv(&["--unexpected"]);
    assert_eq!(
        compose_for_provider("agy", &[], &[], &with_argv),
        Err(unconsumed_cause("managed arguments", "agy"))
    );

    let mut with_overlay = plan("agy", &[], &["web-search"]);
    with_overlay.overlay = vec![dsh::Overlay::DshWebSearch(true)];
    assert_eq!(
        compose_for_provider("agy", &[], &[], &with_overlay),
        Err(unconsumed_cause("a DSH overlay", "agy"))
    );

    let mut with_selection = plan("agy", &["web-search"], &[]);
    let flag = |name: &str| ListFlag {
        flag: name.to_string(),
        separator: ",".to_string(),
    };
    with_selection.selection = Selection {
        include: argv(&["search_web"]),
        allow: Vec::new(),
        deny: Vec::new(),
        flags: Some([
            flag("--tools"),
            flag("--allowedTools"),
            flag("--disallowedTools"),
        ]),
    };
    assert_eq!(
        compose_for_provider("agy", &[], &[], &with_selection),
        Err(unconsumed_cause("a tool selection", "agy"))
    );

    // Qoder and unknown custom drivers remain Opaque and hand managed argv back;
    // exec remains ArgvFree with no known power.
    for provider in ["qoder", "<custom>"] {
        let mut opaque = plan(provider, &[], &[]);
        opaque.argv = argv(&["--driver-arg"]);
        assert_eq!(
            compose_for_provider(provider, &argv(&["--seat"]), &[], &opaque),
            Ok(Composed {
                extra: argv(&["--seat"]),
                managed: argv(&["--driver-arg"]),
            }),
            "{provider}"
        );
    }
    let mut exec_argv = plan("exec", &[], &[]);
    exec_argv.argv = argv(&["--extra"]);
    assert_eq!(
        compose_for_provider("exec", &[], &[], &exec_argv),
        Err(unconsumed_cause("managed arguments", "exec"))
    );
    assert_eq!(
        compose_for_provider("exec", &argv(&["--ok"]), &[], &plan("exec", &[], &[])),
        Ok(Composed {
            extra: argv(&["--ok"]),
            managed: Vec::new(),
        })
    );
}
