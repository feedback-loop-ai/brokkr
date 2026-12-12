//! What the sealed plan and each sealed contribution owe a final command
//! (rebuild units 13-fix to 21-fix-a): the known powers, the sandbox
//! classes, the include limits and boundary denials, and a DSH command's
//! fixed positions.

use super::*;

/// R2 (rebuild unit 13-fix-b; spec-compliance SC2; NCR and decision 0066
/// ruling 1): the known-power floor is the composer's, and it is the
/// check's. Codex under a matching read-only class that neither holds nor
/// denies web search, a Claude plan silent on web fetch, and a Codex plan
/// whose inventory is unmeasured each refuse with the composer's own
/// refusal, whatever the command carries. DSH and LaneTally keep their
/// declared uncertainty and check.
#[test]
fn every_known_native_power_is_answered_before_a_command_checks() {
    let mut silent = codex_final(false, false);
    silent.controls.denied = Vec::new();
    silent.expected.native = NativeExpectation::Known {
        held: Vec::new(),
        denied: Vec::new(),
    };
    let unanswered = unready_refusal(
        "codex",
        "web-search",
        "neither holds it nor switches it off",
    );
    assert_eq!(silent.composed(), Err(unanswered.clone()));
    let cold = argv(&[
        "codex",
        "exec",
        "--json",
        "-C",
        "/w",
        "--sandbox",
        "read-only",
    ]);
    assert_eq!(silent.cold(cold.clone()), Err(unanswered));

    let mut fetchless = claude_local();
    fetchless.controls.denied = Vec::new();
    fetchless.controls.selection.deny = Vec::new();
    fetchless.expected.native = NativeExpectation::Known {
        held: vec![HeldPower {
            capability: "web-search".into(),
            tools: argv(&["WebSearch"]),
            restrictions: serde_json::Map::new(),
        }],
        denied: Vec::new(),
    };
    assert_eq!(
        fetchless.cold(argv(&["claude"])),
        Err(unready_refusal(
            "claude",
            "web-fetch",
            "neither holds it nor switches it off"
        ))
    );

    let mut unmeasured = codex_final(false, false);
    unmeasured.controls.denied = Vec::new();
    unmeasured.controls.inventory = Inventory::Unmeasured("not measured".into());
    unmeasured.expected.native = NativeExpectation::Unmeasured("not measured".into());
    assert_eq!(
        unmeasured.cold(cold),
        Err(unready_refusal(
            "codex",
            "web-search",
            "declares the provider's inventory unmeasured (not measured)"
        ))
    );

    let uncertain = inventory::unmeasured_lanetally();
    let served = uncertain.served(&CLAUDE_LEAD);
    assert_eq!(
        served,
        argv(&[
            "claude",
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-mode",
            "acceptEdits",
            "--allowedTools",
            "Bash(git log:*)",
        ])
    );
    assert_eq!(uncertain.cold(served.clone()).unwrap().into_argv(), served);
}

/// R3 (rebuild unit 13-fix-b; correctness C1; NCT): a permission pattern
/// both admitted and denied refuses in the check exactly as the composer
/// refuses it. A sealed `Bash(git log:*)` allowance beside the identical
/// boundary denial, or beside a bare `Bash` denial, and the hands' tool
/// beside a denial of their server, each refuse with the composer's
/// refusal, whatever the command carries.
#[test]
fn an_exactly_denied_local_permission_refuses_as_the_composer_refuses_it() {
    let local = claude_local();
    let served = argv(&[
        "claude",
        "--permission-mode",
        "acceptEdits",
        "--allowedTools",
        "Bash(git log:*),WebSearch",
        "--disallowedTools",
        "Bash(git log:*),WebFetch",
    ]);
    // A pattern is named by its tool alone.
    for denial in ["Bash(git log:*)", "Bash"] {
        let denying = Sealed {
            boundary: argv(&["--disallowedTools", denial]),
            ..local.clone()
        };
        assert_eq!(denying.composed(), Err(both("claude", "Bash")), "{denial}");
        assert_eq!(
            denying.cold(served.clone()),
            Err(both("claude", "Bash")),
            "{denial}"
        );
    }
    let boxed = Sealed {
        boundary: argv(&["--disallowedTools", "mcp__brokkr"]),
        ..claude_final()
    };
    assert_eq!(
        boxed.cold(claude_cold()),
        Err(both("claude", "mcp__brokkr"))
    );
}

/// NCC "Codex managed argv has no unchecked path", NC2, NCR and F4 (rebuild
/// units 13-fix and 13-fix-b): every sealed contribution other than the
/// hands carries only effects whose meaning is established. An opaque load,
/// a server's configuration, a permission mode other than the template's
/// `acceptEdits`, a search or sandbox-bypass switch, `--full-auto` and an
/// approval policy in the template, the boundary or the plan's own
/// controls refuse as sealed; so does an OFF anywhere but in the plan's own
/// controls, and a boundary that cannot be read. The template's mode, an
/// agent's boundary class and the plan's own OFF check.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn a_sealed_contribution_carries_only_established_effects() {
    let unestablished = |harness: &str, effect: &str, source: &str| {
        Err(final_refusal(
            harness,
            &format!(
                "is sealed with {effect} in {source}, an effect whose meaning its sealed record \
                 does not establish"
            ),
        ))
    };
    let local = claude_local();
    let claude = |template: &[&str], boundary: &[&str], native: &[&str]| {
        let template = argv(template);
        let sealed = Sealed {
            controls: Controls {
                argv: argv(native),
                ..local.controls.clone()
            },
            expected: Expected {
                template: TemplateExpectation::Declared(template.clone()),
                ..local.expected.clone()
            },
            boundary: argv(boundary),
            authored: [template, argv(&["--allowedTools", "Bash(git log:*)"])].concat(),
            ..local.clone()
        };
        sealed.cold(sealed.served(&CLAUDE_LEAD))
    };
    let mode = ["--permission-mode", "acceptEdits"];
    assert_eq!(claude(&mode, &[], &[]).map(|c| c.into_argv().len()), Ok(11));
    for (template, boundary, native, effect, source) in [
        (
            &mode[..],
            &["--mcp-config", "/x.json"][..],
            &[][..],
            "'--mcp-config'",
            "its boundary",
        ),
        (
            &mode,
            &["--plugin-dir", "/p"],
            &[],
            "'--plugin-dir'",
            "its boundary",
        ),
        (
            &mode,
            &["--strict-mcp-config"],
            &[],
            "'--strict-mcp-config'",
            "its boundary",
        ),
        (
            &["--permission-mode", "acceptEdits", "--settings", "/s.json"],
            &[],
            &[],
            "'--settings'",
            "its permission template",
        ),
        (
            &["--permission-mode", "bypassPermissions"],
            &[],
            &[],
            "'--permission-mode'",
            "its permission template",
        ),
        (
            &mode,
            &[],
            &["--agents", "/a.json"],
            "'--agents'",
            "its plan's native controls",
        ),
    ] {
        assert_eq!(
            claude(template, boundary, native),
            unestablished("claude", effect, source),
            "{effect}"
        );
    }

    // Codex: `fragment` as an agent site's boundary beside the plan
    // holding web-search or denying it by its OFF.
    let codex = |held: bool, template: &[&str], fragment: &[&str], native: &[&str]| {
        let mut sealed = codex_final(held, !held);
        sealed.expected.local.sandbox = SandboxIntent::Unspecified;
        sealed.expected.template = match template.is_empty() {
            true => TemplateExpectation::None,
            false => TemplateExpectation::Declared(argv(template)),
        };
        sealed.controls.argv.splice(0..0, argv(native));
        sealed.boundary = argv(fragment);
        sealed.authored = argv(template);
        sealed.pins = Vec::new();
        sealed.cold(sealed.served(&CODEX_LEAD))
    };
    let class = ["--sandbox", "read-only"];
    let with = |effect: &[&'static str]| [&class[..], effect].concat();
    for held in [true, false] {
        assert_eq!(
            codex(held, &[], &class, &[]).map(|c| c.into_argv().len()),
            Ok(if held { 7 } else { 9 }),
            "{held}"
        );
        for (effect, named) in [
            (&["--search"][..], "'--search'"),
            (
                &["--dangerously-bypass-approvals-and-sandbox"][..],
                "'--dangerously-bypass-approvals-and-sandbox'",
            ),
            (&["--full-auto"][..], "'--full-auto'"),
            (&["--ask-for-approval", "never"][..], "'--ask-for-approval'"),
            (
                &["-c", "mcp_servers.x.command=\"y\""][..],
                "'--config' into the 'mcp_servers' configuration",
            ),
        ] {
            assert_eq!(
                codex(held, &[], &with(effect), &[]),
                unestablished("codex", named, "its boundary"),
                "{held} {effect:?}"
            );
        }
    }
    assert_eq!(
        codex(false, &[], &class, &["-c", "mcp_servers.x.command=\"y\""]),
        unestablished(
            "codex",
            "'--config' into the 'mcp_servers' configuration",
            "its plan's native controls"
        )
    );
    assert_eq!(
        codex(false, &["--profile", "p"], &class, &[]),
        unestablished("codex", "'--profile'", "its permission template")
    );
    let off = ["-c", "web_search=\"disabled\""];
    for (template, fragment, source) in [
        (&[][..], with(&off), "its boundary"),
        (&off[..], class.to_vec(), "its permission template"),
    ] {
        assert_eq!(
            codex(true, template, &fragment, &[]),
            Err(final_refusal(
                "codex",
                &format!(
                    "is sealed with an OFF for native capability 'web-search' in {source}, where \
                     only its plan's native controls switch a power OFF"
                )
            )),
            "{source}"
        );
    }
    let mut offed = CODEX_HANDS.to_vec();
    offed.extend(off);
    let hands = codex_hands(&offed);
    assert_eq!(
        hands.cold(hands.served(&CODEX_LEAD)),
        Err(final_refusal(
            "codex",
            "is sealed with an OFF for native capability 'web-search' in its hands, where only \
             its plan's native controls switch a power OFF"
        ))
    );
    // A boundary that cannot be read, whatever the command says.
    let mut unread = codex_final(false, true);
    unread.boundary = argv(&["--bogus"]);
    assert_eq!(
        unread.cold(argv(&CODEX_LEAD)),
        Err(final_refusal(
            "codex",
            "is sealed with a boundary that cannot be read"
        ))
    );
}

/// F2 (rebuild units 13-fix and 13-fix-b; D5.3 and the operator's "narrow"
/// ruling): every sealed sandbox contribution — the typed class, the
/// template's, the hands', the boundary's and the plan's own — names the
/// one admitted class the launch runs. The inline gate and work sites, an
/// agent's gate and work fragments and the box's hands check. Two classes,
/// `danger-full-access` wherever it stands, and a class at a harness with
/// no mapping refuse as sealed; the same class expressed twice recomposes a
/// command that cannot be read.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn every_sealed_sandbox_contribution_names_one_admitted_class() {
    use SandboxIntent::{DangerFullAccess, ReadOnly, Unspecified, WorkspaceWrite};
    let refused = |problem: &str| Err(final_refusal("codex", problem));
    // A denying Codex plan at a site of `class`, with `local` beside the
    // pins, `boundary` after the hands and `native` before its OFF.
    let site = |class: SandboxIntent,
                local: &[&str],
                template: &[&str],
                boundary: &[&str],
                native: &[&str]| {
        let mut sealed = codex_final(false, true);
        sealed.expected.local.sandbox = class;
        sealed.expected.template = match template.is_empty() {
            true => TemplateExpectation::None,
            false => TemplateExpectation::Declared(argv(template)),
        };
        sealed.controls.argv.splice(0..0, argv(native));
        sealed.pins = argv(&["--model", "gpt"]);
        sealed.sandbox = argv(local);
        // A gate's fragment captures into the result path the engine chose
        // (rebuild unit 13-fix-d, R1).
        let placed = local
            .iter()
            .map(|part| part.replace("{result_path}", RESULT));
        sealed.authored = [argv(template), sealed.pins.clone(), placed.collect()].concat();
        sealed.boundary = argv(boundary);
        let captures = |fragment: &[&str]| fragment.contains(&"{result_path}");
        sealed.output = (captures(local) || captures(boundary)).then_some(RESULT);
        sealed
    };
    // What is sealed refuses before any command is compared: the lead alone.
    let checked = |sealed: &Sealed| sealed.cold(argv(&CODEX_LEAD));
    let gate: &[&str] = &CODEX_GATE;
    let work: &[&str] = &["--sandbox", "workspace-write"];
    for (name, sealed) in [
        ("inline gate", site(ReadOnly, gate, &[], &[], &[])),
        ("inline work", site(WorkspaceWrite, work, &[], &[], &[])),
        ("agent gate", site(Unspecified, &[], &[], gate, &[])),
        ("agent work", site(Unspecified, &[], &[], work, &[])),
        ("boxed", codex_hands(&CODEX_HANDS)),
        ("boxed, typed", {
            let mut boxed = codex_hands(&CODEX_HANDS);
            boxed.expected.local.sandbox = ReadOnly;
            boxed
        }),
    ] {
        let served = sealed.served(&CODEX_LEAD);
        assert_eq!(
            sealed.cold(served.clone()),
            Ok(Checked { argv: served }),
            "{name}"
        );
    }
    let conflict = |one: &str, first: &str, other: &str, second: &str| {
        refused(&format!(
            "is sealed with a '{one}' sandbox class in {first} and a '{other}' one in {second}, \
             and one launch runs one class"
        ))
    };
    assert_eq!(
        checked(&site(
            Unspecified,
            &[],
            &[],
            work,
            &["--sandbox", "read-only"]
        )),
        conflict(
            "workspace-write",
            "its boundary",
            "read-only",
            "its plan's native controls"
        )
    );
    assert_eq!(
        checked(&site(
            Unspecified,
            &[],
            &["--sandbox", "read-only"],
            work,
            &[]
        )),
        conflict(
            "read-only",
            "its permission template",
            "workspace-write",
            "its boundary"
        )
    );
    let mut writable = CODEX_HANDS;
    writable[1] = "workspace-write";
    let mut boxed = codex_hands(&writable);
    boxed.expected.local.sandbox = ReadOnly;
    assert_eq!(
        checked(&boxed),
        conflict(
            "read-only",
            "its typed local declaration",
            "workspace-write",
            "its hands"
        )
    );
    assert_eq!(
        checked(&site(WorkspaceWrite, work, &[], gate, &[])),
        conflict(
            "workspace-write",
            "its typed local declaration",
            "read-only",
            "its boundary"
        )
    );
    // Danger-full-access is admitted nowhere.
    let forbidden = |source: &str| {
        refused(&format!(
            "is sealed with the 'danger-full-access' sandbox class in {source}, which no path \
             admits (operator ruling of 2026-09-25, \"narrow\"; design D5.3)"
        ))
    };
    let danger: &[&str] = &["--sandbox", "danger-full-access"];
    assert_eq!(
        checked(&site(Unspecified, &[], &[], danger, &[])),
        forbidden("its boundary")
    );
    assert_eq!(
        checked(&site(DangerFullAccess, danger, &[], &[], &[])),
        forbidden("its typed local declaration")
    );
    // One class expressed twice: the typed class the engine lowers beside
    // a boundary's own class, and a template's rejoin assignment beside
    // it, recompose a command that cannot be read. The recomposition
    // carries the pins and the adapter's local fragment (13-fix-c, R4).
    // Two gate fragments are two captures, refused as such (13-fix-d, R1).
    assert_eq!(
        checked(&site(ReadOnly, gate, &[], &["--sandbox", "read-only"], &[])),
        refused(&format!(
            "recomposes from its sealed inputs a command that cannot be read whole (argument 7, \
             '--sandbox': it {})",
            repeats("--sandbox")
        ))
    );
    assert_eq!(
        checked(&site(
            ReadOnly,
            gate,
            &["-c", "sandbox_mode=\"read-only\""],
            &[],
            &[]
        )),
        refused(
            "recomposes from its sealed inputs a command that cannot be read: it expresses the \
             sandbox class a second time (argument 5)"
        )
    );
    // Claude has no mapping for a class.
    let mut classed = claude_local();
    classed.expected.local.sandbox = ReadOnly;
    assert_eq!(
        classed.cold(argv(&["claude"])),
        Err(final_refusal(
            "claude",
            "is sealed with a sandbox class in its typed local declaration, which its harness has \
             no established mapping for (design D5.3)"
        ))
    );
}

/// F3 (rebuild unit 13-fix; NC2): a Codex web assignment is ON or OFF only
/// by its measured meaning. The plan's exact measured OFF, composed through
/// the one composer, denies web search and checks, and a held power's
/// absent OFF checks; the same OFF where the plan holds the power refuses.
/// A spaced, trailing-space or garbage spelling, another value and a
/// search mode from the plan's own controls refuse as they are read, held
/// or denied.
#[test]
fn a_codex_web_assignment_is_on_or_off_only_by_its_measured_meaning() {
    let run = |held: bool, native: &[&str]| {
        let mut sealed = codex_final(held, false);
        sealed.controls.argv = argv(native);
        sealed.authored = argv(&["--sandbox", "read-only"]);
        sealed.pins = Vec::new();
        let served = sealed.served(&CODEX_LEAD);
        (sealed.cold(served.clone()), served)
    };
    let off = ["-c", "web_search=\"disabled\""];
    for (held, native) in [(false, &off[..]), (true, &[][..])] {
        let (checked, served) = run(held, native);
        assert_eq!(checked.map(Checked::into_argv), Ok(served), "{held}");
    }
    assert_eq!(
        run(true, &off).0,
        Err(final_refusal(
            "codex",
            "switches OFF native capability 'web-search', which its plan holds"
        ))
    );
    for (assignment, table) in [
        ("web_search=\"disabled\" ", "web_search"),
        ("web_search = \"disabled\"", "web_search"),
        ("web_search=garbage", "web_search"),
        ("web_search=\"live\"", "web_search"),
        ("web_search_mode=\"disabled\"", "web_search_mode"),
    ] {
        for held in [true, false] {
            assert_eq!(
                run(held, &["-c", assignment]).0,
                Err(final_refusal(
                    "codex",
                    &format!(
                        "cannot be read: it carries '--config' (argument 7) into the '{table}' \
                         configuration in a spelling or with a value whose meaning is not \
                         established, so it is read as neither ON nor OFF"
                    )
                )),
                "{held} {assignment:?}"
            );
        }
    }
}

/// An OFF for a power the plan never answered for is refused, and so is
/// one in a plan that answers for nothing the harness knows (rebuild unit
/// 13-fix-b). A plan's own controls that cannot be read, or that select a
/// session, refuse though no command carries them.
#[test]
fn the_plan_native_contribution_is_read_whole_and_carried() {
    let sealed = codex_final(false, true);
    let native = |controls: &[&str]| {
        let mut planned = sealed.clone();
        planned.controls.argv = argv(controls);
        planned.cold(argv(&CODEX_LEAD))
    };
    let unread = |problem: &str| {
        Err(final_refusal(
            "codex",
            &format!("was planned with native controls that cannot be read whole {problem}"),
        ))
    };
    let off = ["-c", "web_search=\"disabled\""];
    for (controls, problem) in [
        (
            [&off[..], &["--"]].concat(),
            "(argument 3, the terminator '--': it names no option)",
        ),
        (
            [&off[..], &["stray"]].concat(),
            "(argument 3, a positional argument, whose text is not echoed: it is a bare word, and \
             no positional argument is part of the supported shape)",
        ),
        (
            vec!["--bogus"],
            "(argument 1, '--bogus': it names no option)",
        ),
        (
            vec!["-c"],
            "(argument 1, '--config': it takes a value and is the last argument, so it has none)",
        ),
    ] {
        assert_eq!(native(&controls), unread(problem), "{controls:?}");
    }
    // An OFF where the plan never answered for the power.
    let mut unanswered = sealed.clone();
    unanswered.controls.denied = Vec::new();
    unanswered.controls.inventory = Inventory::Unmeasured("not measured".into());
    unanswered.expected.native = NativeExpectation::Unmeasured("not measured".into());
    assert_eq!(
        unanswered.cold(argv(&CODEX_LEAD)),
        Err(final_refusal(
            "codex",
            "switches OFF native capability 'web-search', which its plan neither holds nor denies"
        ))
    );

    let local = claude_local();
    let claude = |controls: &[&str]| {
        let mut planned = local.clone();
        planned.controls.argv = argv(controls);
        planned.cold(argv(&["claude"]))
    };
    let refused = |problem: &str| Err(final_refusal("claude", problem));
    assert_eq!(
        claude(&["--disallowedTools", "Read,,Write"]),
        refused(
            "was planned with native controls that cannot be read: it carries \
             '--disallowedTools' (argument 1), whose value joins an empty pattern: a doubled, \
             leading or trailing separator"
        )
    );
    assert_eq!(
        claude(&["--resume", "session-1"]),
        refused("was planned with native controls that select a session")
    );
    // A native list the plan composed, dropped from the command with the
    // denial it folds into, leaves the denied tool available (rebuild unit
    // 21-fix-a).
    let mut listing = local.clone();
    listing.controls.argv = argv(&["--disallowedTools", "Read"]);
    let served = listing.served(&CLAUDE_LEAD);
    assert_eq!(
        listing.cold(served.clone()).map(Checked::into_argv),
        Ok(served.clone())
    );
    assert_eq!(
        listing.cold(served[..9].to_vec()),
        refused(
            "leaves tool 'WebFetch' available, which its plan denies as native capability \
             'web-fetch'"
        )
    );
}

/// NCT "Explicit restrictive tool lists retain their meaning" (rebuild
/// units 13, 13-fix and 13-fix-b): every sealed include limit other than
/// the hands' own base — the template's, the boundary's and the plan's
/// native one — binds, empty or not, through the composer's own refusals: a
/// limit leaving out a held tool, the hands' tool or a lowered local
/// permission's tool refuses as the composer refuses it. A limit naming
/// them all composes, and an include list narrowed in the command departs.
#[test]
fn every_sealed_include_limit_binds_the_final_command_empty_or_not() {
    let local = claude_local();
    // The unboxed plan with `limit` as the template's, the boundary's or
    // the plan's native include list.
    let limited = |owner: usize, limit: &str| {
        let mut sealed = local.clone();
        let written = argv(&["--tools", limit]);
        match owner {
            0 => {
                let template = [argv(&["--permission-mode", "acceptEdits"]), written].concat();
                sealed.authored = [
                    template.clone(),
                    argv(&["--allowedTools", "Bash(git log:*)"]),
                ]
                .concat();
                sealed.expected.template = TemplateExpectation::Declared(template);
            }
            1 => sealed.boundary = written,
            _ => sealed.controls.argv = written,
        }
        sealed
    };
    let owners = [
        "the adapter template's",
        "the adapter's managed boundary fragment's",
        "the capability plan's",
    ];
    let restriction = |owner: &str, naming: &str, conflict: &str| Refusal {
        authored: false,
        cause: format!(
            "{owner} explicit '--tools' restriction for provider 'claude' (naming {naming}) \
             {conflict}; an explicit tool list is a hard limit that nothing widens, so the \
             conflict is refused whole rather than unioned (design D6)"
        ),
    };
    for (owner, name) in owners.iter().enumerate() {
        for (limit, naming) in [("", "no tool"), ("Read", "Read")] {
            let sealed = limited(owner, limit);
            let refusal = restriction(
                name,
                naming,
                "does not name tool 'WebSearch', which the plan admits for native capability \
                 'web-search'",
            );
            assert_eq!(sealed.composed(), Err(refusal.clone()), "{name} {limit:?}");
            assert_eq!(
                sealed.cold(argv(&["claude"])),
                Err(refusal),
                "{name} {limit:?}"
            );
        }
        let sealed = limited(owner, "WebSearch");
        assert_eq!(
            sealed.cold(argv(&["claude"])),
            Err(restriction(
                name,
                "WebSearch",
                "does not name tool 'Bash', which the local permissions of the site's typed \
                 'tools.allow' admit"
            )),
            "{name}"
        );
        let sealed = limited(owner, "WebSearch,Bash");
        let served = sealed.served(&CLAUDE_LEAD);
        assert_eq!(
            sealed.cold(served.clone()).map(Checked::into_argv),
            Ok(served.clone()),
            "{name}"
        );
        let narrowed: Vec<String> = served
            .iter()
            .map(|part| match part.as_str() {
                "WebSearch,Bash" => "WebSearch".to_string(),
                _ => part.clone(),
            })
            .collect();
        // Wherever the list stands, the command's own state lacks it
        // (rebuild unit 21-fix-a, R1).
        assert_eq!(
            sealed.cold(narrowed),
            Err(uncarried("claude", "an include list")),
            "{name}"
        );
    }
    // Beside the box's hands, a template limit leaves out their tool.
    let mut boxed = claude_final();
    let template = argv(&["--permission-mode", "acceptEdits", "--tools", "WebSearch"]);
    boxed.expected.template = TemplateExpectation::Declared(template);
    assert_eq!(
        boxed.cold(argv(&["claude"])),
        Err(Refusal {
            authored: true,
            cause: unplaced("claude", 5, "'--tools'", &repeats("--tools")),
        })
    );
}

/// NCC, NCT and NCR (rebuild units 13, 13-fix and 13-fix-b): what the plan's
/// selection and its native lists admit and deny, and the subset each
/// holding admits, reach the recomposed command. A plan narrowing web search
/// to `WebSearch` checks where its selection denies the excluded `WebPeek`
/// and refuses where it leaves `WebPeek` available, as does a command that
/// drops that denial (rebuild unit 21-fix-a); a selection admission and a
/// native list's name dropped from the command depart.
#[test]
fn the_plan_selection_and_each_holding_subset_reach_the_final_command() {
    let refused = |problem: &str| Err(final_refusal("claude", problem));
    let local = claude_local();
    let served = |sealed: &Sealed| sealed.served(&CLAUDE_LEAD);
    let mut narrowed = local.clone();
    narrowed.controls.guards[0].tools = argv(&["WebSearch", "WebPeek"]);
    narrowed.controls.selection.deny = argv(&["WebPeek", "WebFetch"]);
    let command = served(&narrowed);
    assert_eq!(command[10], "WebPeek,WebFetch");
    assert_eq!(
        narrowed.cold(command.clone()).map(Checked::into_argv),
        Ok(command.clone())
    );
    let mut dropped = command.clone();
    dropped[10] = "WebFetch".into();
    let unadmitted_peek = refused(
        "leaves tool 'WebPeek' available, which its plan's holding of native capability \
         'web-search' does not admit",
    );
    assert_eq!(narrowed.cold(dropped), unadmitted_peek);
    let mut undenied = narrowed.clone();
    undenied.controls.selection.deny = argv(&["WebFetch"]);
    assert_eq!(undenied.cold(served(&undenied)), unadmitted_peek);
    // The selection's admission dropped from the command.
    let mut unadmitted = served(&local);
    unadmitted[8] = "Bash(git log:*)".into();
    assert_eq!(
        local.cold(unadmitted),
        Err(uncarried("claude", "an allow list"))
    );
    // The plan's own native lists, the selection admitting nothing.
    let native = |controls: &[&str]| {
        let mut sealed = local.clone();
        sealed.controls.argv = argv(controls);
        sealed.controls.selection.allow = Vec::new();
        sealed
    };
    let admitting = native(&["--allowedTools", "WebSearch"]);
    let command = served(&admitting);
    assert_eq!(command[8], "Bash(git log:*),WebSearch");
    assert_eq!(
        admitting.cold(command.clone()).map(Checked::into_argv),
        Ok(command)
    );
    let denying = native(&["--disallowedTools", "WebPeek"]);
    let command = served(&denying);
    assert_eq!(
        command[7..],
        argv(&[
            "--allowedTools",
            "Bash(git log:*)",
            "--disallowedTools",
            "WebFetch,WebPeek"
        ])
    );
    assert_eq!(
        denying.cold(command.clone()).map(Checked::into_argv),
        Ok(command.clone())
    );
    let mut undenied = command.clone();
    undenied[10] = "WebFetch".into();
    assert_eq!(
        denying.cold(undenied),
        Err(uncarried("claude", "a deny list"))
    );
}

/// F1 (rebuild units 13-fix and 13-fix-b; NCT and NCC): a denial the
/// boundary composed is owed like every other contribution. The unboxed
/// local plan under a boundary narrowing `Read` recomposes a command that
/// checks; `Read` removed from the final command lacks the deny list its
/// plan composes (rebuild unit 21-fix-a, R1).
#[test]
fn a_boundary_denial_is_owed_by_the_final_command() {
    let mut sealed = claude_local();
    sealed.boundary = argv(&["--disallowedTools", "Read"]);
    let composed = sealed.composed().unwrap();
    assert_eq!(
        composed.extra,
        argv(&[
            "--permission-mode",
            "acceptEdits",
            "--allowedTools",
            "Bash(git log:*),WebSearch",
            "--disallowedTools",
            "Read,WebFetch",
        ])
    );
    let cold = sealed.served(&CLAUDE_LEAD);
    assert_eq!(
        sealed.cold(cold.clone()).map(Checked::into_argv),
        Ok(cold.clone())
    );
    let unread: Vec<String> = cold.iter().map(|part| part.replace("Read,", "")).collect();
    assert_eq!(sealed.cold(unread), Err(uncarried("claude", "a deny list")));
}

/// F6 (rebuild units 13-fix and 13-fix-b; NCT and D6): the one builder
/// writes an include list the check reads back. Holding `WebSearch`,
/// denying `WebFetch`, lowering `Bash(git log:*)` and limited by the plan's
/// own `--tools WebSearch,Bash`, the composer names both tools in the
/// include list it writes, and the served command checks; `Bash` dropped
/// from it departs.
#[test]
fn a_compatible_local_permission_composes_and_checks_under_a_limit() {
    let mut sealed = claude_local();
    sealed.controls.argv = argv(&["--tools", "WebSearch,Bash"]);
    assert_eq!(
        sealed.composed().unwrap().extra,
        argv(&[
            "--permission-mode",
            "acceptEdits",
            "--allowedTools",
            "Bash(git log:*),WebSearch",
            "--tools",
            "WebSearch,Bash",
            "--disallowedTools",
            "WebFetch",
        ])
    );
    let served = sealed.served(&CLAUDE_LEAD);
    assert_eq!(
        sealed.cold(served.clone()).map(Checked::into_argv),
        Ok(served.clone())
    );
    let mut narrowed = served.clone();
    narrowed[10] = "WebSearch".into();
    assert_eq!(
        sealed.cold(narrowed),
        Err(uncarried("claude", "an include list"))
    );
}

/// A seat's prompt that spells a tool-list option and a session selector,
/// as a DSH serving command carries it last.
pub(super) const DSH_PROMPT: &str = "--disallowedTools WebSearch --session x";

pub(super) const DSH_OVERLAY: &str = "/t/brokkr-dsh-seat-1.yml";

/// A managed DSH launch carrying no web holding.
pub(super) fn dsh_sealed() -> Sealed {
    let controls = dsh_denied();
    Sealed {
        harness: "dsh",
        controls: controls.clone(),
        expected: Expected {
            identity: Identity {
                provider: "dsh".into(),
                harness: "dsh".into(),
                model: Some("m".into()),
            },
            native: NativeExpectation::Known {
                held: Vec::new(),
                denied: controls.denied,
            },
            local: LocalExpectation {
                allow: AllowIntent::Unspecified,
                sandbox: SandboxIntent::Unspecified,
                application: Application::Unrestricted,
            },
            hands: HandsIntent::None,
            template: TemplateExpectation::None,
        },
        permissions: None,
        sandbox: Vec::new(),
        hands: Vec::new(),
        boundary: Vec::new(),
        stands: None,
        transport: None,
        authored: argv(&[
            "--model",
            "m",
            "--effort",
            "high",
            "--patch",
            "/r/route.yml",
        ]),
        pins: Vec::new(),
        output: None,
    }
}

/// NCC "Managed effects and expected state remain independent" (rebuild
/// units 13, 13-fix, 13-fix-b and 13-fix-c): the DSH inventory must match
/// the independently sealed expectation. The command patches the one staged
/// overlay, rejoins exactly the chosen session under the stream reading and
/// carries exactly the chosen prompt, each compared token for token (R4); a
/// serving choice with no place in the shape rebuilds nothing; the
/// driver-input grammar is not the serving one; and DSH's hands transport
/// rides its staged overlay alone (#896).
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn a_dsh_command_checks_only_under_its_sealed_native_inventory() {
    let sealed = dsh_sealed();
    let cold = argv(&[
        "dsh",
        "--profile",
        "headless",
        "--patch",
        DSH_OVERLAY,
        DSH_PROMPT,
    ]);
    let rejoin = [
        cold[..5].to_vec(),
        argv(&[
            "--output-format",
            "stream-json",
            "--session",
            "session-1",
            DSH_PROMPT,
        ]),
    ]
    .concat();
    let check =
        |sealed: &Sealed, command: &[String], session: Option<&str>, staged: Option<&str>| {
            sealed.check(
                command.to_vec(),
                Serving {
                    session,
                    overlay: staged,
                    stream: session
                        .is_some()
                        .then_some(crate::adapter_data::DshStreamMode::LegacyPlugin),
                    prompt: Some(DSH_PROMPT),
                    ..Serving::default()
                },
            )
        };
    let staged = Some(DSH_OVERLAY);
    assert_eq!(
        check(&sealed, &cold, None, staged).unwrap().into_argv(),
        cold
    );
    assert_eq!(
        check(&sealed, &rejoin, Some("session-1"), staged)
            .unwrap()
            .into_argv(),
        rejoin
    );
    // A stream reading chosen cold opens `--new`, and a cold command is not
    // that command.
    let streamed = |command: &[String]| {
        sealed.check(
            command.to_vec(),
            Serving {
                overlay: staged,
                stream: Some(crate::adapter_data::DshStreamMode::LegacyPlugin),
                prompt: Some(DSH_PROMPT),
                ..Serving::default()
            },
        )
    };
    let new = [
        cold[..5].to_vec(),
        argv(&["--output-format", "stream-json", "--new", DSH_PROMPT]),
    ]
    .concat();
    assert_eq!(streamed(&new).unwrap().into_argv(), new);
    assert_eq!(streamed(&cold), Err(departs("dsh", 5)));
    assert_eq!(streamed(&rejoin), Err(departs("dsh", 7)));
    let refused = |problem: &str| Err(final_refusal("dsh", problem));
    for (native, problem) in [
        (NativeExpectation::Unmeasured("other".into()), "was planned under another native inventory than its sealed record expects"),
        (NativeExpectation::Known { held: Vec::new(), denied: Vec::new() },
         "was planned holding, denying or admitting other native powers than its sealed record expects"),
    ] {
        let mut other = sealed.clone();
        other.expected.native = native;
        assert_eq!(check(&other, &cold, None, staged), refused(problem));
    }
    assert_eq!(
        check(&sealed, &cold, None, Some("/t/other.yml")),
        Err(departs("dsh", 4))
    );
    let unbuilt = |cause: &str| {
        final_refusal(
            "dsh",
            &format!(
                "rebuilds no serving command from its sealed inputs and the engine's serving \
                 choices: {cause}"
            ),
        )
    };
    assert_eq!(
        check(&sealed, &cold, None, None),
        Err(unbuilt(
            "no staged overlay or no prompt, which every dsh command carries"
        ))
    );
    assert_eq!(
        check(&sealed, &rejoin, Some("session-2"), staged),
        Err(departs("dsh", 8))
    );
    assert_eq!(
        sealed.check(
            rejoin.clone(),
            Serving {
                session: Some("session-1"),
                overlay: staged,
                prompt: Some(DSH_PROMPT),
                ..Serving::default()
            }
        ),
        Err(unbuilt(
            "a rejoin without the stream reading a dsh rejoin is spawned under"
        ))
    );
    let mut reprompted = cold.clone();
    reprompted[5] = "--new".into();
    assert_eq!(
        check(&sealed, &reprompted, None, staged),
        Err(departs("dsh", 5))
    );
    assert_eq!(
        check(
            &sealed,
            &argv(&["dsh", "--model", "m", "--effort", "high"]),
            None,
            staged
        ),
        refused(
            "cannot be read whole (argument 1, a positional argument, whose text is not echoed: \
             it stands where the '--profile headless --patch' lead a dsh serving command opens \
             with belongs)"
        )
    );
    // DSH's hands ride the staged overlay its driver writes (#896).
    let handed = Sealed {
        expected: Expected {
            hands: HandsIntent::Required,
            ..sealed.expected.clone()
        },
        transport: Some(transport()),
        ..sealed.clone()
    };
    assert_eq!(
        check(&handed, &cold, None, staged).map(Checked::into_argv),
        Ok(cold.clone())
    );
    // Another harness patches nothing, streams nothing and reads its prompt
    // on stdin.
    let claude = claude_final();
    for serving in [
        Serving {
            overlay: staged,
            ..Serving::default()
        },
        Serving {
            stream: Some(crate::adapter_data::DshStreamMode::LegacyPlugin),
            ..Serving::default()
        },
        Serving {
            prompt: Some(DSH_PROMPT),
            ..Serving::default()
        },
    ] {
        assert_eq!(
            claude.check(claude_cold(), serving),
            Err(final_refusal(
                "claude",
                "rebuilds no serving command from its sealed inputs and the engine's serving \
                 choices: a staged overlay, a stream shape or a prompt argument, which only a dsh \
                 command carries, while this harness reads its prompt on stdin"
            )),
            "{serving:?}"
        );
    }
}

/// DSH's serving command at its fixed positions (rebuild units 13 and
/// 13-fix, F5; design D6), as its driver spawns it: the lead, the one
/// overlay path, nothing or the stream output with `--new` or a plain
/// `--session`, and last the seat's prompt, which is data whatever it
/// spells — an option, a session flag, stdin's `-` or nothing. Every other
/// part refuses at its position under the positional label, and so do a
/// missing prompt and an extra positional. The driver's input keeps only
/// the separate `--model` and `--patch` spellings its extraction admits.
#[test]
fn a_dsh_serving_command_parses_only_at_its_fixed_positions() {
    let placed = |parts: &[&str]| {
        grammar::parse_final("dsh", &argv(parts))
            .expect("a modelled harness")
            .map(|parsed| {
                (
                    parsed.overlay,
                    parsed.session,
                    parsed.prompt,
                    parsed.command.nodes.len(),
                )
            })
            .map_err(|problem| problem.to_string())
    };
    let lead = ["--profile", "headless", "--patch", "/o.yml"];
    let stream = ["--output-format", "stream-json"];
    let overlay = || Some("/o.yml".to_string());
    for prompt in ["fix it", DSH_PROMPT, "--new", "-", ""] {
        let said = Some(prompt.to_string());
        assert_eq!(
            placed(&[&lead[..], &[prompt]].concat()),
            Ok((overlay(), None, said.clone(), 0)),
            "{prompt:?}"
        );
        assert_eq!(
            placed(&[&lead[..], &stream, &["--new", prompt]].concat()),
            Ok((overlay(), None, said.clone(), 0)),
            "{prompt:?}"
        );
        assert_eq!(
            placed(&[&lead[..], &stream, &["--session", "session-1", prompt]].concat()),
            Ok((overlay(), Some("session-1".into()), said, 0)),
            "{prompt:?}"
        );
    }
    let positional = "a positional argument, whose text is not echoed";
    let with = |parts: &[&str]| argv(&[&lead[..], parts].concat());
    let streamed = |parts: &[&str]| argv(&[&lead[..], &stream, parts].concat());
    for (parts, at, cause) in [
        (argv(&["--model", "m"]), 1, DSH_OPENING),
        (
            argv(&["--profile", "work", "--patch", "/o.yml", "p"]),
            2,
            DSH_OPENING,
        ),
        (
            argv(&["--profile", "headless", "--model", "m", "p"]),
            3,
            DSH_OPENING,
        ),
        (argv(&["--profile", "headless", "--patch"]), 4, DSH_UNSTAGED),
        (
            argv(&["--profile", "headless", "--patch", "--new", "p"]),
            4,
            DSH_UNSTAGED,
        ),
        (
            argv(&["--profile", "headless", "--patch", "", "p"]),
            4,
            DSH_UNSTAGED,
        ),
        (argv(&lead), 5, DSH_UNPROMPTED),
        (with(&["p", "extra"]), 5, DSH_TAIL),
        (with(&["--new", "p"]), 5, DSH_TAIL),
        (
            with(&["--output-format", "json", "--new", "p"]),
            6,
            DSH_TAIL,
        ),
        (streamed(&[]), 7, DSH_ENDING),
        (streamed(&["--new"]), 7, DSH_ENDING),
        (streamed(&["--session", "session-1"]), 7, DSH_ENDING),
        (streamed(&["--resume", "p"]), 7, DSH_ENDING),
        (streamed(&["--session", "--new", "p"]), 7, DSH_ENDING),
        (streamed(&["--new", "p", "extra"]), 7, DSH_ENDING),
        (
            streamed(&["--session", "session-1", "p", "x"]),
            7,
            DSH_ENDING,
        ),
    ] {
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let parts = parts.as_slice();
        assert_eq!(
            placed(parts),
            Err(grammar_problem("dsh", at, positional, cause)),
            "{parts:?}"
        );
    }
    // The driver's input: the separate spellings alone.
    for joined in [&["--model=m"][..], &["--patch=/r.yml"][..]] {
        assert_eq!(
            problem_of("dsh", &argv(joined)),
            grammar_problem(
                "dsh",
                1,
                &format!("'{}'", &joined[0][..7]),
                "names no option, or names one that has no equals-joined spelling"
            ),
            "{joined:?}"
        );
    }
}

/// Where a DSH serving command's positional parts belong, in the words its
/// grammar refuses a misplaced one by.
const DSH_OPENING: &str =
    "stands where the '--profile headless --patch' lead a dsh serving command opens with belongs";
const DSH_UNSTAGED: &str = "stands where the path of the one staged overlay belongs, and is none";
pub(super) const DSH_UNPROMPTED: &str =
    "stands where the seat's prompt, the one positional a dsh serving \
                              command ends with, belongs, and is none";
pub(super) const DSH_TAIL: &str =
    "stands after the overlay, where only the seat's prompt as the last \
                        argument, or '--output-format stream-json', belongs";
pub(super) const DSH_ENDING: &str =
    "stands where '--new', or '--session' and a plain session identifier \
                          of ASCII letters, digits, underscores and dashes, and then the seat's prompt, end a \
                          dsh serving command";
