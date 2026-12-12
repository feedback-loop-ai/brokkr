//! Composition refusals as the Claude driver's command builder states them
//! (rebuild units 12-fix-c to 12-fix-e): every one bounded, naming no
//! payload.

use super::*;

/// A plan's selection under Claude's three list flags, allowing `allow` and
/// denying `deny`.
fn claude_selection(allow: Value, deny: Value) -> Value {
    json!({"include": [], "allow": allow, "deny": deny, "flags": {
        "include": {"flag": "--tools", "separator": ","},
        "allow": {"flag": "--allowedTools", "separator": ","},
        "deny": {"flag": "--disallowedTools", "separator": ","}
    }})
}

/// A Claude plan with an empty selection, switching `on` and `off` and
/// admitting `admits` beside its own `argv`.
fn claude_plan(on: Value, off: Value, admits: Value, argv: Value) -> Value {
    json!({
        "inventory": "known", "provider": "claude", "harness": "claude",
        "on": on, "off": off, "admits": admits, "argv": argv,
        "selection": claude_selection(json!([]), json!([])),
        "guards": []
    })
}

/// Rebuild unit 12-fix-c, the returned review's finding (design D6: a
/// diagnostic never echoes a raw value and bounds its cause to 512 scalar
/// values): a carried allowance no typed contribution made is refused
/// naming its tool alone, never its permission payload, and a name that is
/// not plain is refused by a fixed label, never cut short and spelled. The
/// longest grammar-valid pattern — a 128-byte name and a 249-byte specifier
/// — was spelled whole before this fix. The same refusal reaches
/// the driver's command builder in the words the launch boundary uses.
#[test]
fn a_carried_refusal_names_its_tool_and_never_its_permission_payload() {
    const SENTINEL: &str = "REVIEW_SENTINEL";
    let longest = format!("B{}", "a".repeat(127));
    let rows = [
        (
            format!("Bash(/secret/{SENTINEL}:*)"),
            "tool 'Bash'".to_string(),
        ),
        // Cut to what the cause's bound leaves it (rebuild unit 12-fix-d).
        (
            format!("{longest}(/{}/{SENTINEL}:*)", "s".repeat(230)),
            format!("tool 'B{}…'", "a".repeat(112)),
        ),
        (format!("/secret/{SENTINEL}"), UNPLAIN_TOOL.to_string()),
        (format!("{longest}a{SENTINEL}"), UNPLAIN_TOOL.to_string()),
    ];
    let controls = ready("claude", &[], &["web-search", "web-fetch"]);
    let plan = json!({
        "inventory": "known", "provider": "claude", "harness": "claude",
        "on": [], "off": ["web-search", "web-fetch"], "admits": {}, "argv": [],
        "selection": claude_selection(json!([]), json!([])),
        "guards": []
    });
    for (pattern, named) in rows {
        let authored = argv(&["--allowedTools", &pattern]);
        let refusal = compose_for_provider("claude", &authored, &[], &controls)
            .expect_err("an untyped carried allowance");
        assert_eq!(
            refusal,
            carried_named("claude", "the adapter template's", &named),
            "{pattern}"
        );
        let cause = &refusal.cause;
        let input = json!({"seat": "work", "native_controls": plan,
                           "launch_arguments": {"authored": authored, "managed": []}});
        let launched = crate::adapters::claude_command("claude", &authored, None, &input);
        assert_eq!(
            launched,
            Err(format!("refusing to invoke the agent CLI: {cause}")),
            "{pattern}"
        );
        // Both renderings, with no site: the portion D6 bounds, with room
        // for the longest owner (the managed fragment's, 19 scalar values
        // longer than the template's).
        for rendered in [unsited(&refusal), launched.unwrap_err()] {
            let scalars = rendered.chars().count();
            assert!(!rendered.contains(SENTINEL), "{rendered}");
            assert!(scalars + 19 <= 512, "{scalars}: {rendered}");
        }
    }
}

/// Rebuild unit 12-fix-c, the second returned review's finding R1 (design
/// D6): a limit a typed contribution conflicts with is named by bounded
/// identities, never its patterns' payloads. A specified pattern is its
/// plain tool name and a fixed `(…)`; names are listed while they fit 48
/// scalar values and the rest are counted; a name that is not plain is a
/// fixed label; the conflicting tool is named as a carried allowance is.
/// `Read(/private/REVIEW_SENTINEL)` was spelled
/// whole before this fix, and three 128-byte names beside a 128-byte local
/// tool rendered a 693-scalar cause. The same refusal reaches the driver's
/// command builder in the words the launch boundary uses.
#[test]
fn a_limit_refusal_names_bounded_identities_and_never_a_payload() {
    const SENTINEL: &str = "REVIEW_SENTINEL";
    let long = |c: char| format!("{c}{}", "a".repeat(127));
    let local_bash = "the local permissions of the site's typed 'tools.allow' admit";
    let rows = [
        (
            format!("Read(/private/{SENTINEL})"),
            "Bash(ls:*)".to_string(),
            "Read(…)".to_string(),
            "tool 'Bash'".to_string(),
        ),
        (
            format!("Read,Grep(/{SENTINEL}/**),Glob,WebFetch,NotebookEdit,TodoWrite"),
            "Bash(ls:*)".to_string(),
            "Read, Grep(…), Glob, WebFetch, NotebookEdit and 1 more".to_string(),
            "tool 'Bash'".to_string(),
        ),
        (
            [long('A'), long('B'), long('C')].join(","),
            format!("{}(ls:*)", long('D')),
            "3 tools".to_string(),
            format!("tool '{}'", long('D')),
        ),
        (
            long('A'),
            "Bash(ls:*)".to_string(),
            "1 tool".to_string(),
            "tool 'Bash'".to_string(),
        ),
        (
            format!("{}a(/{SENTINEL}),Read", long('B')),
            format!("{}a{SENTINEL}(ls:*)", long('D')),
            "a name that is not plain, Read".to_string(),
            UNPLAIN_TOOL.to_string(),
        ),
        (
            format!("{}a{SENTINEL}", long('A')),
            "Bash(ls:*)".to_string(),
            "a name that is not plain".to_string(),
            "tool 'Bash'".to_string(),
        ),
    ];
    for (limit, local, naming, tool) in rows {
        let plan = json!({
            "inventory": "known", "provider": "claude", "harness": "claude",
            "on": [], "off": ["web-search", "web-fetch"], "admits": {}, "argv": [],
            "selection": {"include": [], "allow": [], "deny": [], "flags": {
                "include": {"flag": "--tools", "separator": ","},
                "allow": {"flag": "--allowedTools", "separator": ","},
                "deny": {"flag": "--disallowedTools", "separator": ","}
            }},
            "guards": [], "local": [local]
        });
        let controls = Controls {
            provenance: typed(0, &[local.as_str()]),
            ..ready("claude", &[], &["web-search", "web-fetch"])
        };
        let authored = argv(&["--tools", &limit, "--allowedTools", &local]);
        let refusal = compose_for_provider("claude", &authored, &[], &controls)
            .expect_err("a limit that does not name the local tool");
        assert_eq!(
            refusal,
            Refusal {
                authored: false,
                cause: format!(
                    "the adapter template's explicit '--tools' restriction for provider \
                     'claude' (naming {naming}) does not name {tool}, which {local_bash}; an \
                     explicit tool list is a hard limit that nothing widens, so the conflict is \
                     refused whole rather than unioned (design D6)"
                ),
            },
            "{limit}"
        );
        let cause = &refusal.cause;
        let input = json!({"seat": "work", "native_controls": plan,
                           "launch_arguments": {"authored": authored, "managed": []}});
        let launched = crate::adapters::claude_command("claude", &authored, None, &input);
        assert_eq!(
            launched,
            Err(format!("refusing to invoke the agent CLI: {cause}")),
            "{limit}"
        );
        // Both renderings, with no site: the portion D6 bounds, with room
        // for the longest owner (the managed fragment's, 19 scalar values
        // longer than the template's).
        for rendered in [unsited(&refusal), launched.unwrap_err()] {
            let scalars = rendered.chars().count();
            assert!(!rendered.contains(SENTINEL), "{rendered}");
            assert!(scalars + 19 <= 512, "{scalars}: {rendered}");
        }
    }
}

/// Rebuild unit 12-fix-d, the second return's adversarial finding (design
/// D6): a tool the plan both admits and denies is refused through the same
/// bounded renderer, by its tool name alone. A held
/// `Bash(/private/…:*)` that the selection allows and denies spelled its
/// private path, and the longest grammar-valid pattern gave a 612-scalar
/// cause, on Claude and LaneTally alike.
#[test]
fn a_tool_both_admitted_and_denied_is_refused_by_its_bounded_identity() {
    const SENTINEL: &str = "REVIEW_SENTINEL";
    let tool = format!("T{}", "a".repeat(127));
    for (pattern, named) in [
        (
            format!("Bash(/private/{SENTINEL}:*)"),
            "tool 'Bash'".to_string(),
        ),
        (
            format!("{tool}(/{}/{SENTINEL}:*)", "s".repeat(230)),
            format!("tool '{tool}'"),
        ),
    ] {
        for provider in ["claude", "lanetally"] {
            let plan = json!({
                "inventory": "known", "provider": provider, "harness": provider,
                "on": ["web-fetch"], "off": ["web-search"],
                "admits": {"web-fetch": [crate::native_controls::grammar::tool_name(&pattern),
                                         pattern]},
                "argv": [],
                "selection": claude_selection(json!([pattern]), json!([pattern])),
                "guards": []
            });
            let controls = managed(&json!({"native_controls": plan})).unwrap().unwrap();
            let refusal = compose_for_provider(provider, &[], &[], &controls)
                .expect_err("a tool both admitted and denied");
            let expected = form_refusal(provider, &format!("{named} both admitted and denied"));
            assert_eq!(refusal, expected, "{provider}: {plan}");
            let input = json!({"seat": "work", "native_controls": plan,
                               "launch_arguments": {"authored": [], "managed": []}});
            let said = format!("refusing to invoke the agent CLI: {}", expected.cause);
            assert_eq!(refusal.at_launch(&input), said, "{provider}");
            if provider == "claude" {
                assert_eq!(
                    crate::adapters::claude_command("claude", &[], None, &input),
                    Err(said.clone())
                );
            }
            assert!(!said.contains(SENTINEL), "{said}");
            assert!(said.chars().count() <= 512, "{said}");
        }
    }
}

/// Rebuild unit 12-fix-e, the chief's S1 (design D6): an adapter's
/// selection mapping onto a flag the harness does not read as that list is
/// refused naming the flag only where it is a plain option, cut to 64
/// scalar values; a 957-scalar reproduction whose flag carried a private
/// path and a newline is refused with a fixed label, through the driver's
/// command builder.
#[test]
fn a_selection_mapping_is_refused_by_its_bounded_option() {
    let mapped = |flag: &str| {
        let plan = json!({
            "inventory": "known", "provider": "claude", "harness": "claude",
            "on": ["web-search", "web-fetch"], "off": [],
            "admits": {"web-search": ["WebSearch"], "web-fetch": ["WebFetch"]},
            "argv": [],
            "selection": {"include": [], "allow": [], "deny": ["WebSearch"], "flags": {
                "include": {"flag": "--tools", "separator": ","},
                "allow": {"flag": "--allowedTools", "separator": ","},
                "deny": {"flag": flag, "separator": ","}
            }},
            "guards": []
        });
        let input = json!({"seat": "work", "native_controls": plan,
                           "launch_arguments": {"authored": [], "managed": []}});
        crate::adapters::claude_command("claude", &[], None, &input)
    };
    let said = |named: &str| {
        Err(format!(
            "refusing to invoke the agent CLI: the capability plan carries a selection mapped \
             onto {named}, which its grammar does not read as that tool list, for provider \
             'claude', which its launch does not consume; a control that cannot reach the final \
             command is refused rather than recorded and dropped (decision 0066 ruling 3)"
        ))
    };
    assert_eq!(mapped("--deny"), said("'--deny'"));
    assert_eq!(
        mapped(&format!("--{}", "d".repeat(998))),
        said(&format!("'--{}…'", "d".repeat(61)))
    );
    let reproduction = format!("--deny{PRIVATE}\n{}", "x".repeat(900));
    assert_eq!(
        mapped(&reproduction),
        said("an option whose spelling is not plain")
    );
    assert_eq!(mapped("-"), said("an option whose spelling is not plain"));
}

/// Rebuild unit 12-fix-e, the chief's SC-D2 (design D6): an unmeasured
/// inventory's reason is said only where it is plain words, cut to what
/// the cause leaves it; a reason carrying a private path and a newline, the
/// 925-scalar reproduction, is a fixed label. A harness the plan was
/// resolved for, and a 250-scalar held capability (the 540-scalar
/// reproduction) or one that is not plain, are bounded identities too.
#[test]
fn an_unready_or_unanswered_plan_is_refused_in_bounded_identities() {
    let launched = |controls: Value| {
        let input = json!({"seat": "work", "native_controls": controls,
                           "launch_arguments": {"authored": [], "managed": []}});
        crate::adapters::claude_command("claude", &[], None, &input)
    };
    let unmeasured = |reason: &str| {
        launched(
            json!({"inventory": "unmeasured", "provider": "claude", "harness": "claude",
                        "reason": reason}),
        )
    };
    let unready = |problem: &str| {
        Err(format!(
            "refusing to invoke the agent CLI: provider 'claude' is known to carry native \
             capability 'web-search', and the capability plan {problem}; a known native power is \
             launched only with a delivered control for it, never on what absence implies \
             (decision 0066 ruling 1)"
        ))
    };
    assert_eq!(
        unmeasured("the adapter declares none"),
        unready("declares the provider's inventory unmeasured (the adapter declares none)")
    );
    assert_eq!(
        unmeasured(&format!("see {PRIVATE}\n{}", "r".repeat(800))),
        unready("declares the provider's inventory unmeasured (a reason that is not plain)")
    );
    assert_eq!(
        unmeasured(""),
        unready("declares the provider's inventory unmeasured (a reason that is not plain)")
    );
    assert_eq!(
        unmeasured(&"r".repeat(1000)),
        unready(&format!(
            "declares the provider's inventory unmeasured ({}…)",
            "r".repeat(127)
        ))
    );
    let resolved = |harness: &str| {
        launched(
            json!({"inventory": "known", "provider": "claude", "harness": harness,
                        "on": [], "off": [], "argv": [], "guards": []}),
        )
    };
    assert_eq!(
        resolved(&format!("x{PRIVATE}")),
        unready("was resolved for a harness whose name is not plain")
    );
    assert_eq!(
        resolved(&"h".repeat(300)),
        unready(&format!("was resolved for harness '{}…'", "h".repeat(63)))
    );
    let holding = |capability: &str| {
        launched(
            json!({"inventory": "known", "provider": "claude", "harness": "claude",
                        "on": ["web-search", "web-fetch", capability], "off": [],
                        "admits": {"web-search": ["WebSearch"], "web-fetch": ["WebFetch"]},
                        "argv": [], "guards": []}),
        )
    };
    let unanswered = |named: &str| {
        Err(format!(
            "refusing to invoke the agent CLI: the capability plan for provider 'claude' holds \
             {named} but admits no tool for it; what a plan holds and what each holding admits \
             answer for each other exactly, so the launch is refused rather than composed on an \
             inferred admission (design D6)"
        ))
    };
    assert_eq!(
        holding(&"c".repeat(250)),
        unanswered(&format!("native capability '{}…'", "c".repeat(127)))
    );
    assert_eq!(
        holding(&format!("c{PRIVATE}\n")),
        unanswered("a native capability whose name is not plain")
    );
}

/// Rebuild unit 12-fix-d, the chief's SC-1 and SC-2 (design D6): every
/// composition conflict is refused through the one bounded renderer. An
/// unheld plan allowance is named by its tool alone — `Bash(/private/…)`'s
/// path was spelled, and a 128-byte tool with a 249-byte specifier gave a
/// 572-scalar cause. An excluded holding's tool and capability are bounded
/// identities, each cut to 128 scalar values and then, the last first, to
/// what keeps the whole cause within 438: a 200-scalar capability beside a
/// 128-scalar tool gave 612. The carried sibling renders through the same
/// function. The same refusal reaches the driver's command builder in the
/// words the launch boundary uses, and the compiler's whole line, its site
/// cut to what the cause leaves it, stays within 512 (the second return).
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn every_composition_conflict_is_refused_in_bounded_identities() {
    const SENTINEL: &str = "REVIEW_SENTINEL";
    let tool = format!("T{}", "a".repeat(127));
    let capability = format!("c{}", "a".repeat(199));
    let payload = format!("{tool}(/{}/{SENTINEL}:*)", "s".repeat(230));
    let unheld = |named: &str| {
        format!(
            "the capability plan admits {named} for provider 'claude', which no realm holding \
             admits; a tool is admitted only through the one adapter entry a holding binds, \
             narrowed by its grant (design D6)"
        )
    };
    let excluded = |named: &str, native: &str| {
        format!(
            "the adapter template's explicit '--tools' restriction for provider 'claude' (naming \
             Read) does not name {named}, which the plan admits for {native}; an explicit tool \
             list is a hard limit that nothing widens, so the conflict is refused whole rather \
             than unioned (design D6)"
        )
    };
    let fetch = || (json!(["web-fetch"]), json!({"web-fetch": ["WebFetch"]}));
    let held = |capability: &str, tool: &str| (json!([capability]), json!({capability: [tool]}));
    type Row = (Vec<String>, (Value, Value), Vec<String>, String);
    let rows: Vec<Row> = vec![
        // SC-1: the sentinel path, and the longest grammar-valid pattern.
        (
            Vec::new(),
            fetch(),
            argv(&["--allowedTools", &format!("Bash(/private/{SENTINEL}:*)")]),
            unheld("tool 'Bash'"),
        ),
        (
            Vec::new(),
            fetch(),
            argv(&["--allowedTools", &payload]),
            unheld(&format!("tool '{tool}'")),
        ),
        (
            Vec::new(),
            fetch(),
            argv(&["--allowedTools", &format!("/private/{SENTINEL}")]),
            unheld(UNPLAIN_TOOL),
        ),
        // SC-2: the capability is cut to what the whole cause leaves it.
        (
            argv(&["--tools", "Read"]),
            held(&capability, &tool),
            Vec::new(),
            excluded(
                &format!("tool '{tool}'"),
                &format!("native capability 'c{}…'", "a".repeat(24)),
            ),
        ),
        // Alone it fits, and is cut to 128 scalar values.
        (
            argv(&["--tools", "Read"]),
            held(&capability, "WebFetch"),
            Vec::new(),
            excluded(
                "tool 'WebFetch'",
                &format!("native capability 'c{}…'", "a".repeat(126)),
            ),
        ),
        (
            argv(&["--tools", "Read"]),
            held(&format!("{SENTINEL}\n"), "WebFetch"),
            Vec::new(),
            excluded(
                "tool 'WebFetch'",
                "a native capability whose name is not plain",
            ),
        ),
        // The carried sibling, through the same renderer, its tool cut to
        // what the cause's bound leaves it.
        (
            argv(&["--allowedTools", &payload]),
            fetch(),
            Vec::new(),
            carried_named(
                "claude",
                "the adapter template's",
                &format!("tool 'T{}…'", "a".repeat(112)),
            )
            .cause,
        ),
    ];
    for (authored, (on, admits), plan_argv, cause) in rows {
        let off: Vec<&str> = ["web-search", "web-fetch"]
            .into_iter()
            .filter(|power| !on.as_array().unwrap().contains(&json!(power)))
            .collect();
        let plan = claude_plan(on, json!(off), admits, json!(plan_argv));
        let controls = managed(&json!({"native_controls": plan})).unwrap().unwrap();
        let refusal = compose_for_provider("claude", &authored, &[], &controls)
            .expect_err("a conflicting composition");
        assert_eq!(
            refusal,
            Refusal {
                authored: false,
                cause: cause.clone(),
            },
            "{plan}"
        );
        let input = json!({"seat": "work", "native_controls": plan,
                           "launch_arguments": {"authored": authored, "managed": []}});
        let launched = crate::adapters::claude_command("claude", &authored, None, &input);
        let said = format!("refusing to invoke the agent CLI: {cause}");
        assert_eq!(launched, Err(said.clone()), "{plan}");
        assert!(!said.contains(SENTINEL), "{said}");
        assert!(said.chars().count() <= 512, "{said}");
    }
    // SC-2's cause is cut to the bound exactly: 438, which leaves the
    // compiler's `bundle: ` and a site of 64 scalar values within 512.
    let full = excluded(
        &format!("tool '{tool}'"),
        &format!("native capability 'c{}…'", "a".repeat(24)),
    );
    assert_eq!(full.chars().count(), 438);
    // The compiler's whole line keeps 512 however long the site's identity
    // is: the site is cut to what the cause leaves it, never the cause.
    let refusal = Refusal {
        authored: false,
        cause: full.clone(),
    };
    let realm = "r".repeat(300);
    let site = Site {
        realm: &realm,
        ..PLAIN_SITE
    };
    let compiled = format!("bundle: {}", refusal.at_compile(&site));
    assert_eq!(
        compiled,
        format!(
            "bundle: seat 'work' (office 'o') in realm '{}…: {full}",
            "r".repeat(28)
        )
    );
    assert_eq!(compiled.chars().count(), 512);
    // A site that fits is whole; one beside a cause that leaves it less
    // keeps 64 scalar values, and the cause is never cut.
    assert_eq!(
        refusal.at_compile(&PLAIN_SITE),
        format!("seat 'work' (office 'o') in realm 'r': {full}")
    );
    let long = Refusal {
        authored: true,
        cause: "x".repeat(500),
    };
    assert_eq!(
        long.at_compile(&site),
        format!(
            "seat 'work' (office 'o') in realm '{}…: its arguments {}",
            "r".repeat(28),
            "x".repeat(500)
        )
    );
    // The exclusion's clause — the dropped holding's note the seat and the
    // manifest carry — renders its tool through the same function.
    for (held_tool, named) in [
        (
            format!("Bash(/private/{SENTINEL}:*)"),
            "tool 'Bash'".to_string(),
        ),
        (payload.clone(), format!("tool '{tool}'")),
    ] {
        let plan = claude_plan(
            json!(["web-fetch"]),
            json!(["web-search"]),
            json!({"web-fetch": [held_tool]}),
            json!([]),
        );
        let controls = managed(&json!({"native_controls": plan})).unwrap().unwrap();
        let Err(Failure::Excluded(exclusion)) =
            compose_or_exclude("claude", &argv(&["--tools", "Read"]), &[], &controls)
        else {
            panic!("an excluded holding: {plan}");
        };
        assert_eq!(
            exclusion.clause,
            format!(
                "the adapter template's explicit '--tools' restriction for provider 'claude' \
                 (naming Read) does not name its {named}"
            )
        );
        assert_eq!(
            exclusion.refusal.cause,
            excluded(&named, "native capability 'web-fetch'")
        );
    }
}

#[test]
fn codex_final_check_refuses_dsh_only_serving_inputs() {
    let sealed = codex_final(false, true);
    let composed = sealed.composed().unwrap();
    let command = crate::drivers::codex::codex_cold(
        program("codex"),
        &composed.extra,
        "/w",
        None,
        &composed.managed,
    );
    assert!(sealed.check(command.clone(), Serving::default()).is_ok());
    let expected = Err(final_refusal(
        "codex",
        &format!(
            "rebuilds no serving command from its sealed inputs and the engine's serving \
             choices: {}",
            RebuildRefusal::DshOnlyOnStdinHarness
        ),
    ));
    for serving in [
        Serving {
            program: "codex",
            workdir: "/w",
            stream: Some(crate::adapter_data::DshStreamMode::LegacyPlugin),
            ..Serving::default()
        },
        Serving {
            program: "codex",
            workdir: "/w",
            overlay: Some(DSH_OVERLAY),
            ..Serving::default()
        },
        Serving {
            program: "codex",
            workdir: "/w",
            prompt: Some(DSH_PROMPT),
            ..Serving::default()
        },
    ] {
        assert_eq!(sealed.check(command.clone(), serving), expected);
    }
}
