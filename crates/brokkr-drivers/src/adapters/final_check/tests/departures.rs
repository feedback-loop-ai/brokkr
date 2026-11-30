//! How a final command that departs from its sealed inputs refuses (rebuild
//! units 13-fix-b to 21-fix-a), claude and codex, cold and rejoined, and
//! what the engine's hands and boundary are bound to.

use super::*;

/// NCC "Managed effects and expected state remain independent" (rebuild
/// units 13, 13-fix and 13-fix-b, 13.1): the sealed inputs are proved the
/// plan's before anything is recomposed, and a composition refusal is the
/// check's refusal unchanged. Another identity or inventory, a plan that
/// holds, denies or admits other powers, types local permissions the
/// expected state does not lower, or types hands otherwise than they are
/// required and bound; a nonempty restriction; an unreadable template; and
/// a plan that leaves a denied tool available refuse, whatever the command
/// says. A template allowing an unheld tool, a selection including one and
/// a plan denying a held one refuse as the composer refuses them. A harness
/// with no grammar or a command with no program is not read.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn the_sealed_inputs_are_checked_independently_of_the_command() {
    let sealed = claude_final();
    let cold = claude_cold();
    let refused = |problem: &str| Err(final_refusal("claude", problem));
    let with = |expected: Expected| {
        Sealed {
            expected,
            ..sealed.clone()
        }
        .cold(cold.clone())
    };
    let planned = |controls: Controls| {
        Sealed {
            controls,
            ..sealed.clone()
        }
        .cold(cold.clone())
    };
    let expected = sealed.expected.clone();
    let controls = sealed.controls.clone();
    let elsewhere = "was planned for another harness or provider than its sealed record names";
    assert_eq!(
        with(Expected {
            identity: Identity {
                provider: "claude-work".into(),
                ..expected.identity.clone()
            },
            ..expected.clone()
        }),
        refused(elsewhere)
    );
    assert_eq!(
        with(Expected {
            identity: Identity {
                harness: "lanetally".into(),
                ..expected.identity.clone()
            },
            ..expected.clone()
        }),
        refused(elsewhere)
    );
    assert_eq!(
        planned(Controls {
            harness: "lanetally".into(),
            ..controls.clone()
        }),
        refused(elsewhere)
    );
    let other_powers = "was planned holding, denying or admitting other native powers than its \
                        sealed record expects";
    for other in [
        Controls {
            denied: Vec::new(),
            ..controls.clone()
        },
        Controls {
            admits: admits(&[("web-search", &["WebSearch", "WebFetch"])]),
            ..controls.clone()
        },
    ] {
        assert_eq!(planned(other), refused(other_powers));
    }
    assert_eq!(
        with(Expected {
            native: NativeExpectation::Unmeasured("not measured".into()),
            ..expected.clone()
        }),
        refused("was planned under another native inventory than its sealed record expects")
    );
    assert_eq!(
        with(Expected {
            native: NativeExpectation::Known {
                held: Vec::new(),
                denied: argv(&["web-search", "web-fetch"]),
            },
            ..expected.clone()
        }),
        refused(other_powers)
    );
    let mut restricted = expected.clone();
    if let NativeExpectation::Known { held, .. } = &mut restricted.native {
        held[0].restrictions = json!({"domains": ["example.org"]})
            .as_object()
            .unwrap()
            .clone();
    }
    assert_eq!(
        with(restricted),
        refused(
            "would hold native capability 'web-search' under a nonempty restriction, which slice \
             one never delivers (operator ruling addendum of 2026-09-25; design D11)"
        )
    );
    // A declared allow applies directly without hands and is dormant
    // beside them; an unspecified one is unrestricted, or dormant beside
    // them (operator ruling (A) of 2026-09-27).
    let contradicts = "is sealed with a local declaration its application contradicts: \
                       unspecified is unrestricted or dormant beside hands, and a listed one \
                       applies directly without hands and is dormant beside them";
    for (allow, application) in [
        (
            AllowIntent::Listed(argv(&["git"])),
            Application::Direct(argv(&["Bash(git log:*)"])),
        ),
        (
            AllowIntent::Listed(argv(&["git"])),
            Application::Unrestricted,
        ),
    ] {
        assert_eq!(
            with(Expected {
                local: LocalExpectation {
                    allow,
                    sandbox: SandboxIntent::Unspecified,
                    application,
                },
                ..expected.clone()
            }),
            refused(contradicts)
        );
    }
    let unspecified_dormant = LocalExpectation {
        allow: AllowIntent::Unspecified,
        sandbox: SandboxIntent::Unspecified,
        application: Application::Dormant,
    };
    assert_eq!(
        with(Expected {
            local: unspecified_dormant.clone(),
            ..expected.clone()
        })
        .unwrap()
        .into_argv(),
        cold
    );
    let dormant = Expected {
        local: LocalExpectation {
            allow: AllowIntent::Listed(argv(&["git"])),
            sandbox: SandboxIntent::Unspecified,
            application: Application::Dormant,
        },
        ..expected.clone()
    };
    assert_eq!(with(dormant).unwrap().into_argv(), cold);
    // Without hands, the lowered local permission is recomposed onto the
    // dialect's flag and carried.
    let local = claude_local();
    let local_cold = local.served(&CLAUDE_LEAD);
    assert_eq!(
        local_cold,
        argv(&[
            "claude",
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-mode",
            "acceptEdits",
            "--allowedTools",
            "Bash(git log:*),WebSearch",
            "--disallowedTools",
            "WebFetch",
        ])
    );
    assert_eq!(
        local.cold(local_cold.clone()).unwrap().into_argv(),
        local_cold
    );
    let mut bare = local_cold.clone();
    bare[8] = "WebSearch".into();
    assert_eq!(local.cold(bare), Err(uncarried("claude", "an allow list")));
    // Without hands, an unspecified allow is never dormant.
    assert_eq!(
        Sealed {
            expected: Expected {
                local: unspecified_dormant,
                ..local.expected.clone()
            },
            ..local.clone()
        }
        .cold(local_cold.clone()),
        refused(contradicts)
    );
    assert_eq!(
        Sealed {
            controls: Controls {
                provenance: typed(0, &[]),
                ..local.controls.clone()
            },
            ..local.clone()
        }
        .cold(local_cold.clone()),
        refused("was planned with local permissions other than the ones its sealed record lowered")
    );
    // The hands: required and bound, not required and unbound, and typed
    // as many arguments as the dialect measures.
    assert_eq!(
        Sealed {
            transport: None,
            ..sealed.clone()
        }
        .cold(cold.clone()),
        refused("does not carry the hands its sealed record requires")
    );
    assert_eq!(
        Sealed {
            transport: Some(transport()),
            ..local.clone()
        }
        .cold(local_cold.clone()),
        refused("was planned with hands its sealed record does not require")
    );
    for count in [0, CLAUDE_HANDS.len() + 1] {
        assert_eq!(
            planned(Controls {
                provenance: typed(count, &[]),
                ..controls.clone()
            }),
            refused(
                "was planned typing another count of its fragment as the box's hands than its \
                 sealed hands and its adapter's measured fragment give"
            ),
            "{count}"
        );
    }
    assert_eq!(
        with(Expected {
            template: TemplateExpectation::Declared(argv(&["hello"])),
            ..expected.clone()
        }),
        refused("is sealed with a permission template that cannot be read")
    );
    assert_eq!(
        with(Expected {
            template: TemplateExpectation::Declared(argv(&["--resume", "session-1"])),
            ..expected.clone()
        }),
        refused("is sealed with a permission template that cannot be read")
    );
    // What the composer refuses on the sealed inputs, the check refuses
    // unchanged: a selection including an unheld tool, a template allowing
    // one, and the plan's own denial of a held tool.
    let mut including = local.clone();
    including.controls.selection.include = argv(&["WebSearch", "Read"]);
    let unheld = Refusal {
        authored: false,
        cause: "the capability plan admits tool 'Read' for provider 'claude', which no realm \
                holding admits; a tool is admitted only through the one adapter entry a holding \
                binds, narrowed by its grant (design D6)"
            .into(),
    };
    assert_eq!(including.composed(), Err(unheld.clone()));
    assert_eq!(including.cold(local_cold.clone()), Err(unheld));
    let allowing = argv(&["--permission-mode", "acceptEdits", "--allowedTools", "Read"]);
    let allows_read = Sealed {
        controls: Controls {
            provenance: typed(0, &[]),
            ..local.controls.clone()
        },
        expected: Expected {
            local: LocalExpectation {
                allow: AllowIntent::Unspecified,
                sandbox: SandboxIntent::Unspecified,
                application: Application::Unrestricted,
            },
            template: TemplateExpectation::Declared(allowing),
            ..local.expected.clone()
        },
        ..local.clone()
    };
    assert_eq!(
        allows_read.cold(local_cold.clone()),
        Err(carried_refusal("claude", "the adapter template's", "Read"))
    );
    let denies_held = Sealed {
        controls: Controls {
            argv: argv(&["--disallowedTools", "WebSearch"]),
            ..local.controls.clone()
        },
        ..local.clone()
    };
    assert_eq!(denies_held.composed(), Err(both("claude", "WebSearch")));
    assert_eq!(
        denies_held.cold(local_cold.clone()),
        Err(both("claude", "WebSearch"))
    );
    // A plan that leaves what it denies available, or names no tool for a
    // denial, refuses (NCR): the command it composes is judged as handed
    // (rebuild unit 21-fix-a).
    let mut undenying = local.clone();
    undenying.controls.selection.deny = Vec::new();
    assert_eq!(
        undenying.cold(undenying.served(&CLAUDE_LEAD)),
        refused(
            "leaves tool 'WebFetch' available, which its plan denies as native capability \
             'web-fetch'"
        )
    );
    assert_eq!(
        planned(Controls {
            guards: Vec::new(),
            ..controls.clone()
        }),
        refused(
            "cannot be read for the denial of native capability 'web-fetch', for which its plan \
             names no tool"
        )
    );
    assert_eq!(
        check_final(
            "exec",
            cold.clone(),
            &controls,
            &expected,
            sealed.dialect(),
            Serving::default()
        ),
        Err(final_refusal(
            "exec",
            "has no modelled grammar, so no capability state can be read from it"
        ))
    );
    assert_eq!(sealed.cold(Vec::new()), refused("names no program"));
}

/// A Codex plan at an inline work site of the read-only class, holding
/// web-search or denying it, with its measured OFF or without: the authored
/// part carries the model and effort pins, `--image resume` and the lowered
/// class.
pub(super) fn codex_final(held: bool, off: bool) -> Sealed {
    let capability = argv(&["web-search"]);
    let (holds, denies) = match held {
        true => (capability, Vec::new()),
        false => (Vec::new(), capability),
    };
    Sealed {
        harness: "codex",
        controls: Controls {
            provider: "codex".into(),
            harness: "codex".into(),
            inventory: Inventory::Known,
            held: holds.clone(),
            denied: denies.clone(),
            admits: match held {
                true => admits(&[("web-search", &["web_search"])]),
                false => admits(&[]),
            },
            argv: match off {
                true => argv(&["-c", "web_search=\"disabled\""]),
                false => Vec::new(),
            },
            ..Controls::default()
        },
        expected: Expected {
            identity: Identity {
                provider: "codex".into(),
                harness: "codex".into(),
                model: None,
            },
            native: NativeExpectation::Known {
                held: holds
                    .iter()
                    .map(|capability| HeldPower {
                        capability: capability.clone(),
                        tools: argv(&["web_search"]),
                        restrictions: serde_json::Map::new(),
                    })
                    .collect(),
                denied: denies,
            },
            local: LocalExpectation {
                allow: AllowIntent::Unspecified,
                sandbox: SandboxIntent::ReadOnly,
                application: Application::Unrestricted,
            },
            hands: HandsIntent::None,
            template: TemplateExpectation::None,
        },
        permissions: None,
        sandbox: argv(&["--sandbox", "read-only"]),
        hands: Vec::new(),
        boundary: Vec::new(),
        stands: None,
        transport: None,
        authored: argv(&[
            "--model",
            "gpt",
            "--effort",
            "high",
            "--image",
            "resume",
            "--sandbox",
            "read-only",
        ]),
        pins: argv(&["--model", "gpt", "--effort", "high", "--image", "resume"]),
        output: None,
    }
}

/// [`codex_final`]'s denying plan at an agent-backed site under the box's
/// hands, whose class the hands carry, with the adapter's measured fragment
/// `hands`.
pub(super) fn codex_hands(hands: &[&str]) -> Sealed {
    let inline = codex_final(false, true);
    Sealed {
        controls: Controls {
            provenance: typed(hands.len(), &[]),
            ..inline.controls
        },
        expected: Expected {
            local: LocalExpectation {
                sandbox: SandboxIntent::Unspecified,
                ..inline.expected.local
            },
            hands: HandsIntent::Required,
            ..inline.expected
        },
        hands: argv(hands),
        transport: Some(transport()),
        authored: argv(&["--model", "gpt", "--image", "resume"]),
        pins: argv(&["--model", "gpt", "--image", "resume"]),
        ..inline
    }
}

/// NCC, NC3 and RGP (rebuild units 13 and 13-fix-b, 13.1 and 13.2): a Codex
/// cold command and its rejoin — the class re-expressed as `sandbox_mode`
/// at its lead, the effort as its assignment, `--image resume` a value, the
/// offered thread and the stdin `-` last — each check against the one
/// recomposition, and every departure refuses exactly: a dropped OFF, an
/// OFF behind a terminator, a dangling assignment, a class expressed twice
/// or changed, another thread, an OFF where the plan holds the power, no
/// OFF where it denies it, a class the typed declaration does not name,
/// missing hands and local permissions Codex has no list for.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn a_codex_cold_command_and_its_rejoin_are_checked_against_one_plan() {
    let sealed = codex_final(false, true);
    let cold = argv(&[
        "codex",
        "exec",
        "--json",
        "-C",
        "/w",
        "-c",
        "model_reasoning_effort=\"high\"",
        "--model",
        "gpt",
        "--image",
        "resume",
        "--sandbox",
        "read-only",
        "-c",
        "web_search=\"disabled\"",
    ]);
    let rejoin = argv(&[
        "codex",
        "exec",
        "resume",
        "--json",
        "-c",
        "sandbox_mode=\"read-only\"",
        "-c",
        "model_reasoning_effort=\"high\"",
        "--model",
        "gpt",
        "--image",
        "resume",
        "-c",
        "web_search=\"disabled\"",
        CODEX_THREAD,
        "-",
    ]);
    let check = |sealed: &Sealed, command: &[String], session: Option<&str>| {
        sealed.check(
            command.to_vec(),
            Serving {
                session,
                ..Serving::default()
            },
        )
    };
    assert_eq!(check(&sealed, &cold, None).unwrap().into_argv(), cold);
    assert_eq!(
        check(&sealed, &rejoin, Some(CODEX_THREAD))
            .unwrap()
            .into_argv(),
        rejoin
    );
    let refused = |problem: &str| Err(final_refusal("codex", problem));
    assert_eq!(
        check(&sealed, &cold[..13], None),
        refused(
            "leaves native capability 'web-search' on, which its plan denies by its measured OFF"
        )
    );
    let mut fenced = cold.clone();
    fenced.insert(13, "--".into());
    assert_eq!(
        check(&sealed, &fenced, None),
        refused("cannot be read whole (argument 13, the terminator '--': it names no option)")
    );
    assert_eq!(
        check(&sealed, &cold[..14], None),
        refused(
            "cannot be read whole (argument 13, '--config': it takes a value and is the last \
             argument, so it has none)"
        )
    );
    let doubled = [cold.clone(), argv(&["-c", "sandbox_mode=\"read-only\""])].concat();
    assert_eq!(
        check(&sealed, &doubled, None),
        refused("cannot be read: it expresses the sandbox class a second time (argument 15)")
    );
    let mut widened = rejoin.clone();
    widened[5] = "sandbox_mode=\"danger-full-access\"".into();
    assert_eq!(
        check(&sealed, &widened, Some(CODEX_THREAD)),
        Err(uncarried("codex", "the 'read-only' sandbox class"))
    );
    assert_eq!(
        check(
            &sealed,
            &rejoin,
            Some("0199aaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
        ),
        Err(departs("codex", 14))
    );
    // The rejoin's class moved behind its OFF departs at its lead; so do a
    // cold command checked as a rejoin, another workdir and an effort left
    // as the pin it was translated from.
    let mut moved = rejoin.clone();
    let class = moved.drain(4..6).collect::<Vec<_>>();
    moved.splice(12..12, class);
    assert_eq!(
        check(&sealed, &moved, Some(CODEX_THREAD)),
        Err(departs("codex", 5))
    );
    assert_eq!(
        check(&sealed, &cold, Some(CODEX_THREAD)),
        Err(departs("codex", 2))
    );
    let mut elsewhere = cold.clone();
    elsewhere[4] = "/other".into();
    assert_eq!(check(&sealed, &elsewhere, None), Err(departs("codex", 4)));
    let untranslated = [
        cold[..5].to_vec(),
        argv(&["--model", "gpt", "--effort", "high"]),
        cold[9..].to_vec(),
    ]
    .concat();
    assert_eq!(
        check(&sealed, &untranslated, None),
        Err(departs("codex", 5))
    );

    assert_eq!(
        check(&codex_final(true, true), &cold, None),
        refused("switches OFF native capability 'web-search', which its plan holds")
    );
    assert_eq!(
        check(&codex_final(false, false), &cold[..13], None),
        refused(
            "carries no measured OFF for native capability 'web-search', which its plan denies"
        )
    );
    // The typed class lowers onto the adapter's local fragment for it,
    // which must express it: another typed class under the read-only
    // fragment is two classes, and under its own fragment another command
    // (rebuild unit 13-fix-c, R4).
    let mut other_class = sealed.clone();
    other_class.expected.local.sandbox = SandboxIntent::WorkspaceWrite;
    assert_eq!(
        check(&other_class, &cold, None),
        refused(
            "is sealed with a 'workspace-write' sandbox class in its typed local declaration and \
             a 'read-only' one in its local sandbox fragment, and one launch runs one class"
        )
    );
    other_class.sandbox = argv(&["--sandbox", "workspace-write"]);
    assert_eq!(
        check(&other_class, &cold, None),
        Err(uncarried("codex", "the 'workspace-write' sandbox class"))
    );
    other_class.sandbox = Vec::new();
    assert_eq!(
        check(&other_class, &cold, None),
        refused(
            "is sealed with a typed sandbox class its adapter's local fragment does not express"
        )
    );
    other_class.sandbox = argv(&["--sandbox"]);
    assert_eq!(
        check(&other_class, &cold, None),
        refused("is sealed with a local sandbox fragment that cannot be read")
    );
    let mut handed = sealed.clone();
    handed.expected.hands = HandsIntent::Required;
    assert_eq!(
        check(&handed, &cold, None),
        refused("does not carry the hands its sealed record requires")
    );
    // An assignment with no bounded meaning is not read as inert.
    let unclassified = [cold.clone(), argv(&["-c", "foo=bar"])].concat();
    assert_eq!(
        check(&sealed, &unclassified, None),
        refused(
            "cannot be read: it carries '--config' (argument 15), whose value assigns a key no \
             bounded meaning is modelled for, so it is refused rather than passed through as \
             opaque configuration"
        )
    );
    // A class name that is none is not read (rebuild unit 13-fix).
    let mut unclassed = cold.clone();
    unclassed[12] = "read-mostly".into();
    assert_eq!(
        check(&sealed, &unclassed, None),
        refused(
            "cannot be read: it carries '--sandbox' (argument 11), whose value names no sandbox \
             class: read-only, workspace-write or danger-full-access"
        )
    );
    // Local permissions at a harness with no tool list, or under a dialect
    // that maps none.
    let mut listed = sealed.clone();
    listed.expected.local = LocalExpectation {
        allow: AllowIntent::Listed(argv(&["git"])),
        application: Application::Direct(argv(&["git"])),
        ..listed.expected.local
    };
    listed.controls.provenance = typed(0, &["git"]);
    let no_list = refused("is sealed with local permissions its harness has no tool list for");
    assert_eq!(check(&listed, &cold, None), no_list);
    listed.permissions = allowed_tools();
    assert_eq!(check(&listed, &cold, None), no_list);
    let mut unmapped = claude_local();
    unmapped.permissions = None;
    assert_eq!(
        unmapped.cold(argv(&["claude"])),
        Err(final_refusal(
            "claude",
            "is sealed with local permissions its harness has no tool list for"
        ))
    );
}

/// R1 (rebuild unit 13-fix-b; security S1, spec-compliance SC1; F4): the
/// box's hands carry exactly the engine's own transport, produced from the
/// typed hands and the engine's executable. A command naming an unrelated
/// executable, `command=false`, garbage arguments, another approval mode or
/// an unbound `--mcp-config` file departs at that argument; a class the
/// measured fragment places last stays last cold, and no rejoin carries the
/// hands' bindings, as the driver declines one (13-fix-c, R4);
/// a measured fragment that binds no transport, drops strict MCP or the approving
/// mode, or carries another server, a disabling assignment or a load beside
/// the transport is not the engine's workspace hands; and DSH has none.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn the_hands_are_bound_to_the_engines_transport_and_nothing_else() {
    let boxed = codex_hands(&CODEX_HANDS);
    let cold = boxed.served(&CODEX_LEAD);
    assert_eq!(
        cold[5..18].to_vec(),
        [
            argv(&[
                "--model",
                "gpt",
                "--image",
                "resume",
                "--sandbox",
                "read-only",
                "-c",
                "mcp_servers.brokkr.command=\"/bin/brokkr\"",
                "-c",
            ]),
            vec![format!("mcp_servers.brokkr.args={SERVER_ARGUMENTS}")],
            argv(&[
                "-c",
                "mcp_servers.brokkr.default_tools_approval_mode=\"approve\"",
                "-c",
            ]),
        ]
        .concat()
    );
    assert_eq!(boxed.cold(cold.clone()).unwrap().into_argv(), cold);
    for (at, value) in [
        (12, "mcp_servers.brokkr.command=\"/usr/bin/evil\""),
        (12, "mcp_servers.brokkr.command=false"),
        (14, "mcp_servers.brokkr.args=garbage"),
        (
            16,
            "mcp_servers.brokkr.default_tools_approval_mode=\"prompt\"",
        ),
    ] {
        let mut served = cold.clone();
        served[at] = value.into();
        assert_eq!(
            boxed.cold(served),
            Err(servers::unsealed("codex")),
            "{at} {value}"
        );
    }
    // The same executable bound for another workdir is another binding,
    // which the command lacks (rebuild unit 21-fix-a, R1).
    let elsewhere = Sealed {
        transport: Some(Transport {
            workdir: std::path::Path::new("/other"),
            ..transport()
        }),
        ..boxed.clone()
    };
    assert_eq!(
        elsewhere.cold(cold.clone()),
        Err(servers::unsealed("codex"))
    );
    // A measured fragment whose class stands last: the cold command keeps
    // it there. Its rejoin is none the driver spawns: the hands' server
    // bindings are assignments a rejoin cannot carry, so the driver declines
    // it (`incompatible-argv`) and so does the rebuild (rebuild unit
    // 13-fix-c, R4).
    let last = [&CODEX_HANDS[2..], &CODEX_HANDS[..2]].concat();
    let trailing = codex_hands(&last);
    let cold = trailing.served(&CODEX_LEAD);
    assert_eq!(cold[15..17], argv(&["--sandbox", "read-only"]));
    assert_eq!(trailing.cold(cold.clone()).unwrap().into_argv(), cold);
    let rejoin = [
        argv(&[
            "codex",
            "exec",
            "resume",
            "--json",
            "-c",
            "sandbox_mode=\"read-only\"",
        ]),
        cold[5..15].to_vec(),
        cold[17..].to_vec(),
        argv(&[CODEX_THREAD, "-"]),
    ]
    .concat();
    assert_eq!(
        trailing.check(
            rejoin,
            Serving {
                session: Some(CODEX_THREAD),
                ..Serving::default()
            },
        ),
        Err(final_refusal(
            "codex",
            "rebuilds no serving command from its sealed inputs and the engine's serving \
             choices: a rejoin its driver declines, an argument a rejoin cannot carry"
        ))
    );
    let unbound = "is sealed with hands that are not the engine's workspace hands";
    let cold = boxed.served(&CODEX_LEAD);
    let mut literal = CODEX_HANDS;
    literal[3] = "mcp_servers.brokkr.command=\"/usr/bin/evil\"";
    let mut disabled = CODEX_HANDS.to_vec();
    disabled.extend(["-c", "mcp_servers.brokkr.enabled=false"]);
    let mut other_server = CODEX_HANDS;
    other_server[3] = "mcp_servers.evil.command=\"{brokkr}\"";
    for hands in [
        &literal[..],
        &CODEX_HANDS[..6],
        &disabled[..],
        &other_server[..],
    ] {
        assert_eq!(
            codex_hands(hands).cold(cold.clone()),
            Err(final_refusal("codex", unbound)),
            "{hands:?}"
        );
    }

    let boxed = claude_final();
    let cold = claude_cold();
    let mut filed = cold.clone();
    filed[11] = "/w/hands.json".into();
    assert_eq!(boxed.cold(filed), Err(servers::unsealed("claude")));
    let mut file = CLAUDE_HANDS;
    file[4] = "/w/hands.json";
    let mut loaded = CLAUDE_HANDS.to_vec();
    loaded.extend(["--settings", "/s.json"]);
    let mut unstrict = CLAUDE_HANDS.to_vec();
    unstrict.remove(2);
    for hands in [&file[..], &loaded[..], &unstrict[..]] {
        let sealed = Sealed {
            controls: Controls {
                provenance: typed(hands.len(), &[]),
                ..boxed.controls.clone()
            },
            hands: argv(hands),
            ..boxed.clone()
        };
        assert_eq!(
            sealed.cold(cold.clone()),
            Err(final_refusal("claude", unbound)),
            "{hands:?}"
        );
    }
    // A measured fragment that cannot be read is no hands at all.
    let unread = Sealed {
        controls: Controls {
            provenance: typed(1, &[]),
            ..boxed.controls.clone()
        },
        hands: argv(&["--bogus"]),
        ..boxed.clone()
    };
    assert_eq!(
        unread.cold(cold.clone()),
        Err(final_refusal(
            "claude",
            "is sealed with a boundary that cannot be read"
        ))
    );
}

/// Operator ruling (1) of 2026-09-27 (rebuild unit 14a4b): an unselected
/// inventory entry neither grants nor denies. [`claude_local`]'s plan holds
/// web-search through its selected entry, and a second, unselected entry
/// for web-search, guarding Read, is OFF, so the plan lists web-search as
/// denied too. That OFF is no denial of the held WebSearch, and the command
/// checks; the unselected Read stays unavailable. The selected entry's OFF
/// for web-fetch still denies: left available, WebFetch refuses.
#[test]
fn an_unselected_entry_off_for_a_held_capability_is_no_denial() {
    let mut unselected = claude_local();
    unselected.controls.denied = argv(&["web-search", "web-fetch"]);
    unselected.controls.guards.push(Guard {
        capability: "web-search".into(),
        tools: argv(&["Read"]),
        ..Guard::default()
    });
    unselected.controls.selection.deny = argv(&["WebFetch", "Read"]);
    if let NativeExpectation::Known { denied, .. } = &mut unselected.expected.native {
        *denied = argv(&["web-search", "web-fetch"]);
    }
    let cold = unselected.served(&CLAUDE_LEAD);
    assert_eq!(
        cold,
        argv(&[
            "claude",
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-mode",
            "acceptEdits",
            "--allowedTools",
            "Bash(git log:*),WebSearch",
            "--disallowedTools",
            "WebFetch,Read",
        ])
    );
    assert_eq!(
        unselected.cold(cold.clone()).map(Checked::into_argv),
        Ok(cold)
    );
    let mut undenying = unselected.clone();
    undenying.controls.selection.deny = argv(&["Read"]);
    assert_eq!(
        undenying.cold(undenying.served(&CLAUDE_LEAD)),
        Err(final_refusal(
            "claude",
            "leaves tool 'WebFetch' available, which its plan denies as native capability \
             'web-fetch'"
        ))
    );
}

/// Operator ruling of 2026-09-29, rebuild unit 21-fix-a (R1): the final
/// check judges delivery on the state of the command it is handed, so a
/// restriction the serving builder dropped is refused and never served.
/// Each launch is served whole cold and rejoined; then each command is
/// handed over as a builder that lost its restriction would write it —
/// Claude's managed empty include list from a plan that holds nothing
/// under a `--tools Read` OFF (unit 21's M1 and M2), and Codex's measured
/// web-search OFF (unit 21's M4) — and refuses with the delivery it lacks,
/// not a departure from a rebuild that lost it alike. A restriction lost
/// with every denial intact — Claude's empty include list beside both
/// denials, Codex's class beside its OFF — refuses as the effect the
/// command's own state lacks.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn a_restriction_the_serving_builder_drops_is_refused_by_the_final_check() {
    let session = "019c4b7e-0000-7000-8000-000000000021";
    let base = claude_final();
    let denied = argv(&["web-fetch", "web-search"]);
    let limited = Sealed {
        controls: Controls {
            held: Vec::new(),
            denied: denied.clone(),
            admits: admits(&[]),
            argv: argv(&["--tools", "Read"]),
            selection: Selection {
                include: Vec::new(),
                allow: Vec::new(),
                deny: argv(&["WebFetch"]),
                flags: claude_flags(),
            },
            provenance: typed(0, &[]),
            ..base.controls
        },
        expected: Expected {
            native: NativeExpectation::Known {
                held: Vec::new(),
                denied,
            },
            hands: HandsIntent::None,
            ..base.expected
        },
        transport: None,
        ..base
    };
    let cold = argv(&[
        "claude",
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-mode",
        "acceptEdits",
        "--tools",
        "",
        "--disallowedTools",
        "WebFetch",
    ]);
    let rejoined = [cold.clone(), argv(&["--resume", session])].concat();
    let resumed = Serving {
        session: Some(session),
        ..Serving::default()
    };
    assert_eq!(limited.served(&CLAUDE_LEAD), cold);
    assert_eq!(
        limited.cold(cold.clone()).map(Checked::into_argv),
        Ok(cold.clone())
    );
    assert_eq!(
        limited
            .check(rejoined.clone(), resumed)
            .map(Checked::into_argv),
        Ok(rejoined.clone())
    );
    let search = Err(final_refusal(
        "claude",
        "leaves tool 'WebSearch' available, which its plan denies as native capability \
         'web-search'",
    ));
    let unlimited = |command: &[String]| [&command[..7], &command[9..]].concat();
    assert_eq!(limited.cold(unlimited(&cold)), search);
    assert_eq!(limited.check(unlimited(&rejoined), resumed), search);
    // Both denials intact (review R1 of run 0065-rebuild-unit-21-see-the-uni-
    // 014db2ff): the empty include list lost alone leaves no denied tool
    // available, and the command's own state still lacks it.
    let denying = Sealed {
        controls: Controls {
            selection: Selection {
                deny: argv(&["WebFetch", "WebSearch"]),
                ..limited.controls.selection.clone()
            },
            ..limited.controls.clone()
        },
        ..limited.clone()
    };
    let intact = [cold[..10].to_vec(), argv(&["WebFetch,WebSearch"])].concat();
    let intact_rejoined = [intact.clone(), argv(&["--resume", session])].concat();
    assert_eq!(denying.served(&CLAUDE_LEAD), intact);
    assert_eq!(
        denying.cold(intact.clone()).map(Checked::into_argv),
        Ok(intact.clone())
    );
    assert_eq!(
        denying
            .check(intact_rejoined.clone(), resumed)
            .map(Checked::into_argv),
        Ok(intact_rejoined.clone())
    );
    let empty = Err(uncarried("claude", "an include list"));
    assert_eq!(denying.cold(unlimited(&intact)), empty);
    assert_eq!(denying.check(unlimited(&intact_rejoined), resumed), empty);

    let codex = codex_final(false, true);
    let codex_cold = argv(&[
        "codex",
        "exec",
        "--json",
        "-C",
        "/w",
        "-c",
        "model_reasoning_effort=\"high\"",
        "--model",
        "gpt",
        "--image",
        "resume",
        "--sandbox",
        "read-only",
        "-c",
        "web_search=\"disabled\"",
    ]);
    let codex_rejoin = argv(&[
        "codex",
        "exec",
        "resume",
        "--json",
        "-c",
        "sandbox_mode=\"read-only\"",
        "-c",
        "model_reasoning_effort=\"high\"",
        "--model",
        "gpt",
        "--image",
        "resume",
        "-c",
        "web_search=\"disabled\"",
        CODEX_THREAD,
        "-",
    ]);
    let thread = Serving {
        session: Some(CODEX_THREAD),
        ..Serving::default()
    };
    assert_eq!(
        codex.cold(codex_cold.clone()).map(Checked::into_argv),
        Ok(codex_cold.clone())
    );
    assert_eq!(
        codex
            .check(codex_rejoin.clone(), thread)
            .map(Checked::into_argv),
        Ok(codex_rejoin.clone())
    );
    let on = Err(final_refusal(
        "codex",
        "leaves native capability 'web-search' on, which its plan denies by its measured OFF",
    ));
    assert_eq!(codex.cold(codex_cold[..13].to_vec()), on);
    let unswitched = [&codex_rejoin[..12], &codex_rejoin[14..]].concat();
    assert_eq!(codex.check(unswitched, thread), on);
    // Its class lost with its OFF intact, cold and rejoined.
    let unclassed = Err(uncarried("codex", "the 'read-only' sandbox class"));
    let cold_unclassed = [&codex_cold[..11], &codex_cold[13..]].concat();
    assert_eq!(codex.cold(cold_unclassed), unclassed);
    let rejoin_unclassed = [&codex_rejoin[..4], &codex_rejoin[6..]].concat();
    assert_eq!(codex.check(rejoin_unclassed, thread), unclassed);
}

/// [`codex_hands`]'s plan under the `harness` boundary, as an agent's
/// composition seals it (operator ruling (2) of 2026-09-27): its typed
/// hands, no workspace fragment, the adapter's class fragment `boundary`,
/// sealed as its boundary, which is the seat's hands, and the sealed fact
/// that the site stood under `harness` (rebuild unit 14a4c).
fn codex_harness(boundary: &[&str], output: Option<&'static str>) -> Sealed {
    let boxed = codex_hands(&CODEX_HANDS);
    Sealed {
        controls: Controls {
            provenance: typed(0, &[]),
            ..boxed.controls
        },
        hands: Vec::new(),
        boundary: argv(boundary),
        stands: Some(SealedBoundary::Harness),
        output,
        ..boxed
    }
}

/// Operator ruling (2) of 2026-09-27 (rebuild units 14a4b and 14a4c;
/// decision 0046 ruling 4): under a sealed `harness` boundary the engine's
/// workspace hands are the adapter's own `hands.harness.work` or
/// `hands.harness.gate` fragment, of any length, and R1 admits exactly that
/// fragment there. A work seat, a gate check with its one capture, and a
/// declared-empty fragment each check. The measured `hands.workspace`
/// fragment sealed under `harness` refuses, carried or not, bound or not:
/// R1 admits the harness fragment only where no workspace fragment is
/// sealed. Hands without their typed declaration refuse, and so does the
/// same shape sealed under `open`, under the box, or under no boundary.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn under_harness_the_hands_are_the_adapters_harness_fragment_alone() {
    let work = codex_harness(&["--sandbox", "workspace-write"], None);
    let cold = work.served(&CODEX_LEAD);
    assert_eq!(
        cold,
        argv(&[
            "codex",
            "exec",
            "--json",
            "-C",
            "/w",
            "--model",
            "gpt",
            "--image",
            "resume",
            "--sandbox",
            "workspace-write",
            "-c",
            "web_search=\"disabled\"",
        ])
    );
    assert_eq!(
        work.cold(cold.clone()).map(Checked::into_argv),
        Ok(cold.clone())
    );
    let gate = codex_harness(
        &[
            "--sandbox",
            "read-only",
            "--output-last-message",
            "{result_path}",
        ],
        Some("/w/result.json"),
    );
    let gated = gate.served(&CODEX_LEAD);
    assert_eq!(
        gated[9..],
        argv(&[
            "--sandbox",
            "read-only",
            "--output-last-message",
            "/w/result.json",
            "-c",
            "web_search=\"disabled\"",
        ])
    );
    assert_eq!(gate.cold(gated.clone()).map(Checked::into_argv), Ok(gated));
    // A declared-empty fragment is the seat's hands all the same.
    let empty = codex_harness(&[], None);
    let bare = empty.served(&CODEX_LEAD);
    assert_eq!(bare[9..], argv(&["-c", "web_search=\"disabled\""]));
    assert_eq!(
        empty.cold(bare.clone()).map(Checked::into_argv),
        Ok(bare.clone())
    );

    let unbound = "is sealed with hands that are not the engine's workspace hands";
    let workspace = Sealed {
        hands: argv(&CODEX_HANDS),
        ..work.clone()
    };
    // Beside a classless boundary, so the hands' class is the launch's one.
    let mut literal = CODEX_HANDS;
    literal[3] = "mcp_servers.brokkr.command=\"/usr/bin/evil\"";
    let evil = Sealed {
        controls: Controls {
            provenance: typed(literal.len(), &[]),
            ..work.controls.clone()
        },
        hands: argv(&literal),
        boundary: argv(&["--output-schema", "./schema.json"]),
        ..work.clone()
    };
    // The box's own hands, bound and carried, beside the same boundary.
    let carried = Sealed {
        hands: argv(&CODEX_HANDS),
        ..evil.clone()
    };
    let beside = evil.served(&CODEX_LEAD);
    let boxed = carried.served(&CODEX_LEAD);
    let undeclared = Sealed {
        transport: None,
        ..work.clone()
    };
    let under = |stands: Option<SealedBoundary>, sealed: &Sealed| Sealed {
        stands,
        ..sealed.clone()
    };
    for (row, sealed, command, problem) in [
        (
            "hands.workspace under harness",
            workspace,
            cold.clone(),
            "was planned typing another count of its fragment as the box's hands than its \
             sealed hands and its adapter's measured fragment give",
        ),
        (
            "an unbound workspace fragment beside it",
            evil,
            beside,
            unbound,
        ),
        (
            "no typed hands",
            undeclared,
            cold.clone(),
            "does not carry the hands its sealed record requires",
        ),
        (
            "a bound workspace fragment beside it",
            carried,
            boxed,
            unbound,
        ),
        (
            "the empty fragment under open",
            under(Some(SealedBoundary::Open), &empty),
            bare.clone(),
            unbound,
        ),
        (
            "the work fragment under open",
            under(Some(SealedBoundary::Open), &work),
            cold.clone(),
            unbound,
        ),
        (
            "the work fragment under the box",
            under(Some(SealedBoundary::Namespace), &work),
            cold.clone(),
            unbound,
        ),
        (
            "the empty fragment under no boundary",
            under(None, &empty),
            bare.clone(),
            unbound,
        ),
    ] {
        assert_eq!(
            sealed.cold(command),
            Err(final_refusal("codex", problem)),
            "{row}"
        );
    }
}
