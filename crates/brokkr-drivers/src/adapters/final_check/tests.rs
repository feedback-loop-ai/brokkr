//! The final check of a complete serving command (rebuild units 13 to 21,
//! U7a and U9c1), over the sealed launches and fixtures every part of this
//! suite shares. Moved here with `check_final` from the `native_controls`
//! suite, which judges the plans and commands below the drivers (decision
//! 0132 ruling 8).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::{check_final, Checked};
use crate::fixtures_tests::dsh_plan::denied as dsh_denied;
use crate::fixtures_tests::native::*;
use crate::native_controls::grammar::{self, ListKind};
use crate::native_controls::*;
use brokkr_protocol::test_support::read_state;

mod departures;
use departures::{codex_final, codex_hands};

mod plans;
use plans::{dsh_sealed, DSH_ENDING, DSH_OVERLAY, DSH_PROMPT, DSH_TAIL, DSH_UNPROMPTED};

mod generated;
use generated::{CODEX_GATE, CODEX_WORK, HANDS_TOOL, RESULT};

mod refusals;

/// The engine's complete MCP server set at the final check (U7a), with the
/// mutation oracle's effect matcher.
mod servers;

/// Every Codex TOML value decoding to itself (R2), moved here by U8a.
mod toml;

/// Codex's isolation options and permission profile (U9c1).
mod isolation;
use isolation::UNCLASSED;

/// The fixtures' transports and their hand-written pins (U8a2c).
mod transport;
use transport::{escaped_transport, transport, ESCAPED_ARGUMENTS, ESCAPED_COMMAND};
use transport::{MCP_DOCUMENT, REACH, SERVER_ARGUMENTS, SPEC};

mod inventory;

// ---------------------------------- rebuild unit 13: the final assessment

/// A final-command refusal around its `problem`, written out by hand.
fn final_refusal(harness: &str, problem: &str) -> Refusal {
    Refusal {
        authored: false,
        cause: format!(
            "the final command of harness '{harness}' {problem}; a complete command is parsed \
             back before its spawn and must express exactly the capability state its sealed plan \
             records, so it is refused rather than spawned (operator ruling 2 of 2026-09-23; \
             design D6)"
        ),
    }
}

/// A final command whose argument `at`, its program counted as argument 0,
/// is the first to depart from the complete command its sealed inputs and
/// the engine's serving choices rebuild (rebuild unit 13-fix-c, R4),
/// written out by hand.
fn departs(harness: &str, at: usize) -> Refusal {
    final_refusal(
        harness,
        &format!(
            "departs at argument {at} from the complete command its sealed inputs and the \
             engine's serving choices rebuild: missing, extra, reordered and respelled arguments \
             are refused alike"
        ),
    )
}

/// A final command whose own state lacks `effect` of the capability state
/// its sealed plan composes (rebuild unit 21-fix-a, R1), written out by
/// hand: refused before any rebuild is compared.
fn uncarried(harness: &str, effect: &str) -> Refusal {
    final_refusal(
        harness,
        &format!(
            "does not carry {effect} as its sealed plan composes it, a restriction lost however \
             its serving builder rebuilds it"
        ),
    )
}

/// A final command whose own state carries `effect` beyond the capability
/// state its sealed plan composes (rebuild unit 21-fix-a, R1), written out
/// by hand.
fn uncomposed(harness: &str, effect: &str) -> Refusal {
    final_refusal(
        harness,
        &format!(
            "carries {effect} its sealed plan does not compose, however its serving builder \
             rebuilds it"
        ),
    )
}

/// The composer's refusal of typed hands that do not carry `what` of their
/// transport (rebuild unit 13-fix-c, R1), written out by hand.
fn unhanded(provider: &str, count: usize, what: &str) -> Refusal {
    Refusal {
        authored: false,
        cause: format!(
            "the capability plan for provider '{provider}' types {count} arguments of the \
             engine's fragment as the box's hands, but they carry no {what}; the box's hands are \
             delivered whole, so the launch is refused rather than composed without them \
             (decision 0043; design D6)"
        ),
    }
}

/// The grammar's refusal of a repeated option, as its cause reads.
fn repeats(option: &str) -> String {
    format!(
        "repeats option '{option}', which the grammar admits once; a CLI that resolves a \
         duplicate last-wins would resolve it against the control the engine composed"
    )
}

/// The composer's refusal of a tool both admitted and denied (rebuild unit
/// 13-fix, F6), written out by hand.
fn both(provider: &str, tool: &str) -> Refusal {
    form_refusal(provider, &format!("tool '{tool}' both admitted and denied"))
}

/// The Claude adapter's measured `hands.workspace` fragment.
const CLAUDE_HANDS: [&str; 7] = [
    "--tools",
    "",
    "--strict-mcp-config",
    "--mcp-config",
    "{hands_mcp_json}",
    "--allowedTools",
    "mcp__brokkr__workspace",
];

/// The Codex adapter's measured `hands.workspace` fragment.
const CODEX_HANDS: [&str; 8] = [
    "--sandbox",
    "read-only",
    "-c",
    "mcp_servers.brokkr.command=\"{brokkr}\"",
    "-c",
    "mcp_servers.brokkr.args={hands_args_toml}",
    "-c",
    "mcp_servers.brokkr.default_tools_approval_mode=\"approve\"",
];

/// The Claude lead a serving command opens with, before its composition.
const CLAUDE_LEAD: [&str; 5] = [
    "claude",
    "-p",
    "--output-format",
    "stream-json",
    "--verbose",
];
/// The Codex cold lead.
const CODEX_LEAD: [&str; 5] = ["codex", "exec", "--json", "-C", "/w"];

const CODEX_THREAD: &str = "01a06183-5173-7aa2-8fd6-c2f4923a93a1";

/// One sealed launch (rebuild units 13-fix-b and 13-fix-c): its plan, its
/// expected state, the adapter's dialect — its local sandbox fragment, its
/// hands and its boundary, as declared — the transport the engine binds its
/// hands to, the authored part as the launch writes it (template, the
/// adapter's pins, then the lowered local permissions or class fragment),
/// the pins the engine serves, and the result path it owns.
#[derive(Debug, Clone)]
struct Sealed {
    harness: &'static str,
    controls: Controls,
    expected: Expected,
    permissions: Option<ListFlag>,
    sandbox: Vec<String>,
    hands: Vec<String>,
    boundary: Vec<String>,
    stands: Option<SealedBoundary>,
    transport: Option<Transport<'static>>,
    authored: Vec<String>,
    pins: Vec<String>,
    output: Option<&'static str>,
}

/// The executable each fixture harness is served by; LaneTally's wrapper
/// forwards Claude's.
fn program(harness: &str) -> &'static str {
    match harness {
        "codex" => "codex",
        "dsh" => "dsh",
        _ => "claude",
    }
}

impl Sealed {
    fn dialect(&self) -> Dialect<'_> {
        Dialect {
            permissions: self.permissions.as_ref(),
            sandbox: &self.sandbox,
            hands: &self.hands,
            boundary: &self.boundary,
            stands: self.stands,
        }
    }

    /// The engine's fragment as the launch composes it: the hands the
    /// transport binds, then the boundary with its result path.
    fn fragment(&self) -> Vec<String> {
        let hands = match self.transport {
            Some(transport) => transport.expand(&self.hands).expect("a UTF-8 transport"),
            None => Vec::new(),
        };
        let boundary = self
            .boundary
            .iter()
            .map(|part| part.replace("{result_path}", self.output.unwrap_or_default()));
        hands.into_iter().chain(boundary).collect()
    }

    /// What the one production composer composes for the launch.
    fn composed(&self) -> Result<Composed, Refusal> {
        compose_for_provider(
            self.harness,
            &self.authored,
            &self.fragment(),
            &self.controls,
        )
    }

    /// The composition served cold after `lead`, exactly.
    fn served(&self, lead: &[&str]) -> Vec<String> {
        let composed = self.composed().unwrap();
        [argv(lead), composed.extra, composed.managed].concat()
    }

    /// The final check of `command` under this sealed launch, served by the
    /// fixture's executable at `/w` with its pins, result path and hands.
    fn check(&self, command: Vec<String>, serving: Serving<'_>) -> Result<Checked, Refusal> {
        check_final(
            self.harness,
            command,
            &self.controls,
            &self.expected,
            self.dialect(),
            Serving {
                program: program(self.harness),
                workdir: match serving.workdir {
                    "" => "/w",
                    chosen => chosen,
                },
                pins: &self.pins,
                output: self.output,
                hands: self.transport,
                ..serving
            },
        )
    }

    /// [`Sealed::check`], served by the engine with nothing chosen beside
    /// the plan.
    fn cold(&self, command: Vec<String>) -> Result<Checked, Refusal> {
        self.check(command, Serving::default())
    }
}

/// The adapter's tool-permission flag for Claude and LaneTally.
fn allowed_tools() -> Option<ListFlag> {
    Some(ListFlag {
        flag: "--allowedTools".into(),
        separator: ",".into(),
    })
}

/// A Claude plan holding web-search and denying web-fetch under the box's
/// hands and the adapter's permission template.
fn claude_final() -> Sealed {
    let guard = |capability: &str, tool: &str| Guard {
        capability: capability.into(),
        tools: argv(&[tool]),
        ..Guard::default()
    };
    Sealed {
        harness: "claude",
        controls: Controls {
            overlay: Vec::new(),
            provider: "claude".into(),
            harness: "claude".into(),
            inventory: Inventory::Known,
            held: argv(&["web-search"]),
            denied: argv(&["web-fetch"]),
            admits: admits(&[("web-search", &["WebSearch"])]),
            argv: Vec::new(),
            selection: Selection {
                include: argv(&["WebSearch"]),
                allow: argv(&["WebSearch"]),
                deny: argv(&["WebFetch"]),
                flags: claude_flags(),
            },
            guards: vec![
                guard("web-search", "WebSearch"),
                guard("web-fetch", "WebFetch"),
            ],
            provenance: typed(CLAUDE_HANDS.len(), &[]),
        },
        expected: Expected {
            identity: Identity {
                provider: "claude".into(),
                harness: "claude".into(),
                model: None,
            },
            native: NativeExpectation::Known {
                held: vec![HeldPower {
                    capability: "web-search".into(),
                    tools: argv(&["WebSearch"]),
                    restrictions: serde_json::Map::new(),
                }],
                denied: argv(&["web-fetch"]),
            },
            local: LocalExpectation {
                allow: AllowIntent::Unspecified,
                sandbox: SandboxIntent::Unspecified,
                application: Application::Unrestricted,
            },
            hands: HandsIntent::Required,
            template: TemplateExpectation::Declared(argv(&["--permission-mode", "acceptEdits"])),
        },
        permissions: allowed_tools(),
        sandbox: Vec::new(),
        hands: argv(&CLAUDE_HANDS),
        boundary: Vec::new(),
        stands: None,
        transport: Some(transport()),
        authored: argv(&["--permission-mode", "acceptEdits"]),
        pins: Vec::new(),
        output: None,
    }
}

/// [`claude_final`]'s plan at an unboxed site whose typed allow lowered
/// `Bash(git log:*)`: no hands, no include list, the local permission
/// carried beside the holding's own.
fn claude_local() -> Sealed {
    let boxed = claude_final();
    Sealed {
        controls: Controls {
            provenance: typed(0, &["Bash(git log:*)"]),
            ..boxed.controls
        },
        expected: Expected {
            local: LocalExpectation {
                allow: AllowIntent::Listed(argv(&["git"])),
                sandbox: SandboxIntent::Unspecified,
                application: Application::Direct(argv(&["Bash(git log:*)"])),
            },
            hands: HandsIntent::None,
            ..boxed.expected
        },
        transport: None,
        authored: argv(&[
            "--permission-mode",
            "acceptEdits",
            "--allowedTools",
            "Bash(git log:*)",
        ]),
        ..boxed
    }
}

/// The cold Claude command [`claude_final`] composes, as a literal.
fn claude_cold() -> Vec<String> {
    argv(&[
        "claude",
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-mode",
        "acceptEdits",
        "--tools",
        "WebSearch",
        "--strict-mcp-config",
        "--mcp-config",
        MCP_DOCUMENT,
        "--allowedTools",
        "mcp__brokkr__workspace,WebSearch",
        "--disallowedTools",
        "WebFetch",
    ])
}

/// R1 (rebuild unit 13-fix-b): the engine's hands transport is produced
/// from its typed inputs alone. The adapter's measured fragments expand to
/// exactly the document and the server's arguments written out below, and
/// another workdir or declaration is another binding.
#[test]
fn the_engines_hands_transport_is_expanded_from_its_typed_inputs() {
    let bound = transport();
    assert_eq!(
        bound.expand(&argv(&CLAUDE_HANDS)),
        Some(argv(&[
            "--tools",
            "",
            "--strict-mcp-config",
            "--mcp-config",
            MCP_DOCUMENT,
            "--allowedTools",
            "mcp__brokkr__workspace",
        ]))
    );
    assert_eq!(
        bound.expand(&argv(&CODEX_HANDS)),
        Some(
            [
                argv(&[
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
                ]),
            ]
            .concat()
        )
    );
    let networked = crate::hands::HandsSpec {
        network: true,
        binds: Vec::new(),
        max_cpus: None,
        egress: None,
    };
    for other in [
        Transport {
            workdir: std::path::Path::new("/other"),
            ..bound
        },
        Transport {
            artifacts: std::path::Path::new("/other"),
            ..bound
        },
        Transport {
            spec: &networked,
            ..bound
        },
    ] {
        assert_ne!(
            other.expand(&argv(&CLAUDE_HANDS)),
            bound.expand(&argv(&CLAUDE_HANDS))
        );
    }
}

/// R1 (rebuild unit 13-fix-c; security S1, correctness C1, spec-compliance
/// SC1): typed hands carry their whole transport through the ONE composer,
/// and hands are never inferred from an include list. A Claude fragment that
/// leaves the empty include restriction and the workspace allowance out has
/// both written by the composer; one without strict MCP or the MCP
/// document refuses whole, as a Codex one does (`isolation.rs`, U9c1). A
/// denial of the hands tool, or of the hands'
/// server, refuses as both admitted and denied although the fragment never
/// spelled the allowance.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn typed_hands_carry_their_whole_transport_through_the_composer() {
    let sealed = claude_final();
    let listless = argv(&["--strict-mcp-config", "--mcp-config", "{hands_mcp_json}"]);
    let in_box = |count: usize, controls: &Controls| Controls {
        provenance: typed(count, &[]),
        ..controls.clone()
    };
    assert_eq!(
        compose_for_provider(
            "claude",
            &sealed.authored,
            &listless,
            &in_box(3, &sealed.controls)
        )
        .map(|composed| composed.extra),
        Ok(argv(&[
            "--permission-mode",
            "acceptEdits",
            "--strict-mcp-config",
            "--mcp-config",
            "{hands_mcp_json}",
            "--tools",
            "WebSearch",
            "--allowedTools",
            "mcp__brokkr__workspace,WebSearch",
            "--disallowedTools",
            "WebFetch",
        ]))
    );
    // Holding nothing, the written restriction is the empty one.
    let holding_nothing = Controls {
        held: Vec::new(),
        denied: argv(&["web-search", "web-fetch"]),
        admits: admits(&[]),
        selection: Selection {
            include: Vec::new(),
            allow: Vec::new(),
            deny: argv(&["WebSearch", "WebFetch"]),
            flags: claude_flags(),
        },
        ..in_box(3, &sealed.controls)
    };
    assert_eq!(
        compose_for_provider("claude", &[], &listless, &holding_nothing)
            .map(|composed| composed.extra),
        Ok(argv(&[
            "--strict-mcp-config",
            "--mcp-config",
            "{hands_mcp_json}",
            "--tools",
            "",
            "--allowedTools",
            "mcp__brokkr__workspace",
            "--disallowedTools",
            "WebSearch,WebFetch",
        ]))
    );
    for (hands, what) in [
        (
            argv(&[
                "--tools",
                "",
                "--mcp-config",
                "{hands_mcp_json}",
                "--allowedTools",
                "mcp__brokkr__workspace",
            ]),
            "strict MCP configuration ('--strict-mcp-config')",
        ),
        (
            argv(&[
                "--tools",
                "",
                "--strict-mcp-config",
                "--allowedTools",
                "mcp__brokkr__workspace",
            ]),
            "MCP document ('--mcp-config')",
        ),
    ] {
        assert_eq!(
            compose_for_provider(
                "claude",
                &sealed.authored,
                &hands,
                &in_box(hands.len(), &sealed.controls)
            ),
            Err(unhanded("claude", hands.len(), what)),
            "{hands:?}"
        );
    }
    // The hands tool, or the hands' server, denied beside a fragment that
    // never spelled the allowance.
    for denial in ["mcp__brokkr__workspace", "mcp__brokkr"] {
        let fragment = [
            argv(&CLAUDE_HANDS[..5]),
            argv(&["--disallowedTools", denial]),
        ]
        .concat();
        assert_eq!(
            compose_for_provider(
                "claude",
                &sealed.authored,
                &fragment,
                &in_box(5, &sealed.controls)
            ),
            Err(both("claude", denial)),
            "{denial}"
        );
    }
    // A harness with no hands transport is owed none (rebuild unit 26b).
    let dsh = argv(&["--model", "flash"]);
    assert_eq!(
        compose_for_provider("dsh", &[], &dsh, &in_box(2, &dsh_denied())),
        Ok(Composed {
            extra: dsh,
            managed: Vec::new()
        })
    );
    // The bytes of a hands fragment the plan does not type as hands are a
    // managed boundary: no allowance and no hands base is written for them.
    let untyped = Controls {
        provenance: typed(0, &[]),
        ..sealed.controls.clone()
    };
    assert_eq!(
        compose_for_provider("claude", &[], &listless, &untyped).map(|composed| composed.extra),
        Ok(argv(&[
            "--strict-mcp-config",
            "--mcp-config",
            "{hands_mcp_json}",
            "--allowedTools",
            "WebSearch",
            "--disallowedTools",
            "WebFetch",
        ]))
    );
}

/// R3 (rebuild unit 13-fix-c; correctness C2): a held tool any denial would
/// remove refuses in the shared authority path, whether or not an emitted
/// list names it. The chief's reproduction — holding WebSearch, denying
/// WebFetch, the selection's include and allow lists empty, and the
/// boundary denying WebSearch — refuses at composition and at the check; a
/// denial with a specifier, which removes only the calls it matches, leaves
/// the held tool available and composes.
#[test]
fn a_held_tool_no_emitted_list_names_is_never_denied() {
    let local = claude_local();
    let unlisted = Sealed {
        controls: Controls {
            selection: Selection {
                include: Vec::new(),
                allow: Vec::new(),
                deny: argv(&["WebFetch"]),
                flags: claude_flags(),
            },
            provenance: typed(0, &[]),
            ..local.controls.clone()
        },
        expected: Expected {
            local: LocalExpectation {
                allow: AllowIntent::Unspecified,
                sandbox: SandboxIntent::Unspecified,
                application: Application::Unrestricted,
            },
            ..local.expected.clone()
        },
        authored: argv(&["--permission-mode", "acceptEdits"]),
        boundary: argv(&["--disallowedTools", "WebSearch"]),
        ..local.clone()
    };
    assert_eq!(unlisted.composed(), Err(both("claude", "WebSearch")));
    assert_eq!(
        unlisted.cold(argv(&CLAUDE_LEAD)),
        Err(both("claude", "WebSearch"))
    );
    let narrowed = Sealed {
        boundary: argv(&["--disallowedTools", "WebSearch(site:x)"]),
        ..unlisted.clone()
    };
    let cold = argv(&[
        "claude",
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-mode",
        "acceptEdits",
        "--disallowedTools",
        "WebSearch(site:x),WebFetch",
    ]);
    assert_eq!(narrowed.served(&CLAUDE_LEAD), cold);
    assert_eq!(narrowed.cold(cold.clone()).unwrap().into_argv(), cold);
}

/// R4 (rebuild unit 13-fix-c; NCC): a gate captures into exactly the result
/// path the engine chose, as the adapter's local fragment names it. The
/// inline gate's cold and rejoining commands check, the capture travelling
/// with the rejoin; another result path departs at its argument; a fragment
/// capturing where the engine chose no path, and a chosen path no fragment
/// captures into, refuse.
#[test]
fn a_codex_gate_captures_into_exactly_the_result_path_the_engine_chose() {
    let mut gate = codex_final(false, true);
    gate.sandbox = argv(&CODEX_GATE);
    gate.output = Some(RESULT);
    gate.authored = [
        gate.pins.clone(),
        argv(&["--sandbox", "read-only", "--output-last-message", RESULT]),
    ]
    .concat();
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
        "--output-last-message",
        RESULT,
        "-c",
        "web_search=\"disabled\"",
    ]);
    assert_eq!(gate.cold(cold.clone()).unwrap().into_argv(), cold);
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
        "--output-last-message",
        RESULT,
        "-c",
        "web_search=\"disabled\"",
        CODEX_THREAD,
        "-",
    ]);
    assert_eq!(
        gate.check(
            rejoin.clone(),
            Serving {
                session: Some(CODEX_THREAD),
                ..Serving::default()
            }
        )
        .unwrap()
        .into_argv(),
        rejoin
    );
    let mut elsewhere = cold.clone();
    elsewhere[14] = "/r/other.json".into();
    assert_eq!(gate.cold(elsewhere), Err(departs("codex", 14)));
    let unchosen = Sealed {
        output: None,
        ..gate.clone()
    };
    assert_eq!(
        unchosen.cold(cold.clone()),
        Err(final_refusal(
            "codex",
            "is sealed with a fragment that captures into a result path the engine did not \
             choose"
        ))
    );
    let mut work = codex_final(false, true);
    work.expected.local.sandbox = SandboxIntent::WorkspaceWrite;
    work.sandbox = argv(&CODEX_WORK);
    work.output = Some(RESULT);
    assert_eq!(
        work.cold(argv(&CODEX_LEAD)),
        Err(final_refusal(
            "codex",
            "is served with a result path none of its sealed fragments captures into"
        ))
    );
}

/// A capture other than the engine's one in `source` (rebuild unit
/// 13-fix-d, R1), written out by hand.
fn foreign_capture(source: &str) -> Refusal {
    final_refusal(
        "codex",
        &format!(
            "carries a result capture ('--output-last-message') in {source} other than the \
             engine's one capture into the result path it owns, a harness write path outside the \
             result sink"
        ),
    )
}

/// `{result_path}` standing in `source` outside the one capture's value
/// (rebuild unit 13-fix-d, R1), written out by hand.
fn stray_placeholder(source: &str) -> Refusal {
    final_refusal(
        "codex",
        &format!(
            "carries the engine's result path placeholder in {source} outside the value of the \
             one result capture, and a placeholder is never a binding"
        ),
    )
}

/// [`codex_final`]'s denying inline gate whose adapter fragment is
/// `fragment`, served with the result path `output`: the launch's own
/// authored part carries the fragment as the engine fills it.
fn codex_gate(fragment: &[&str], output: Option<&'static str>) -> Sealed {
    let mut gate = codex_final(false, true);
    let filled = fragment
        .iter()
        .map(|part| part.replace("{result_path}", output.unwrap_or_default()));
    gate.authored = [gate.pins.clone(), filled.collect()].concat();
    gate.sandbox = argv(fragment);
    gate.output = output;
    gate
}

/// R1 (rebuild unit 13-fix-d; security S1): the result capture is one typed
/// sink the engine emits from the result path it chose, at the one parsed
/// position of the adapter's fragment, whichever spelling writes it. The
/// chief's three reproductions refuse: a capture into `{result_path}.other`,
/// an authored capture at a work seat that chose no path, and a placeholder
/// in `--model` beside a literal destination. So does a capture in every
/// other contribution, a literal destination even where it equals the chosen
/// path, `{result_path}` anywhere but the capture's value, and two captures.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn the_result_capture_is_one_typed_sink_the_engine_emits() {
    const CHOSEN: &str = "/r/chosen.json";
    let lead = || argv(&CODEX_LEAD);
    let cold = |capture: &[&str]| {
        [
            argv(&CODEX_LEAD),
            argv(&["-c", "model_reasoning_effort=\"high\"", "--model", "gpt"]),
            argv(&["--image", "resume", "--sandbox", "read-only"]),
            argv(capture),
            argv(&["-c", "web_search=\"disabled\""]),
        ]
        .concat()
    };
    // The one capture, however it is spelled, carries the chosen path.
    for (fragment, capture) in [
        (
            ["--sandbox", "read-only", "-o", "{result_path}"].as_slice(),
            ["-o", CHOSEN].as_slice(),
        ),
        (
            &[
                "--sandbox",
                "read-only",
                "--output-last-message={result_path}",
            ],
            &["--output-last-message=/r/chosen.json"],
        ),
        (&CODEX_GATE, &["--output-last-message", CHOSEN]),
    ] {
        let gate = codex_gate(fragment, Some(CHOSEN));
        assert_eq!(
            gate.cold(cold(capture)).map(Checked::into_argv),
            Ok(cold(capture)),
            "{fragment:?}"
        );
    }
    // The chief's first: a capture into a suffixed placeholder.
    let suffixed = [
        "--sandbox",
        "read-only",
        "--output-last-message",
        "{result_path}.other",
    ];
    assert_eq!(
        codex_gate(&suffixed, Some(CHOSEN)).cold(lead()),
        Err(foreign_capture("its local sandbox fragment"))
    );
    // A literal destination, even the chosen one, is not the typed sink.
    let literal = ["--sandbox", "read-only", "--output-last-message", CHOSEN];
    assert_eq!(
        codex_gate(&literal, Some(CHOSEN)).cold(lead()),
        Err(foreign_capture("its local sandbox fragment"))
    );
    // The chief's third: a placeholder in `--model` beside a literal
    // destination; and the placeholder beside the one capture.
    let modelled = [
        "--sandbox",
        "read-only",
        "--model",
        "{result_path}",
        "--output-last-message",
        "/lit",
    ];
    assert_eq!(
        codex_gate(&modelled, Some(CHOSEN)).cold(lead()),
        Err(foreign_capture("its local sandbox fragment"))
    );
    let beside = [&CODEX_GATE[..], &["--model", "{result_path}"]].concat();
    assert_eq!(
        codex_gate(&beside, Some(CHOSEN)).cold(lead()),
        Err(stray_placeholder("its local sandbox fragment"))
    );
    let pinned = Sealed {
        pins: argv(&["--model", "{result_path}"]),
        ..codex_gate(&CODEX_GATE, Some(CHOSEN))
    };
    assert_eq!(
        pinned.cold(lead()),
        Err(stray_placeholder("its adapter's pins"))
    );
    // The chief's second: a work seat, which chose no result path, whose
    // recipe's words capture outside it; and a capture in every other
    // contribution, at a work seat or beside the gate's own.
    let mut work = codex_final(false, true);
    work.expected.local.sandbox = SandboxIntent::WorkspaceWrite;
    work.sandbox = argv(&CODEX_WORK);
    let victim = argv(&["--output-last-message", "/outside/victim"]);
    assert_eq!(
        work.check(
            lead(),
            Serving {
                authored: &victim,
                ..Serving::default()
            }
        ),
        Err(foreign_capture("the recipe's words"))
    );
    let short = argv(&["-o", "/outside/victim"]);
    for (sealed, source) in [
        (
            Sealed {
                pins: [work.pins.clone(), short.clone()].concat(),
                ..work.clone()
            },
            "its adapter's pins",
        ),
        (
            Sealed {
                expected: Expected {
                    template: TemplateExpectation::Declared(short.clone()),
                    ..work.expected.clone()
                },
                ..work.clone()
            },
            "its permission template",
        ),
        (
            Sealed {
                boundary: victim.clone(),
                ..work.clone()
            },
            "its boundary",
        ),
        (
            Sealed {
                controls: Controls {
                    argv: [short.clone(), work.controls.argv.clone()].concat(),
                    ..work.controls.clone()
                },
                ..work.clone()
            },
            "its plan's native controls",
        ),
        (
            Sealed {
                boundary: victim.clone(),
                ..codex_gate(&CODEX_GATE, Some(CHOSEN))
            },
            "its boundary",
        ),
        (
            codex_hands(&[&CODEX_HANDS[..], &["-o", "/outside/victim"]].concat()),
            "its hands",
        ),
    ] {
        assert_eq!(
            sealed.cold(lead()),
            Err(foreign_capture(source)),
            "{source}"
        );
    }
    // Two captures: a gate has exactly one.
    let twice = Sealed {
        boundary: argv(&["--output-last-message", "{result_path}"]),
        ..codex_gate(&CODEX_GATE, Some(CHOSEN))
    };
    assert_eq!(
        twice.cold(lead()),
        Err(final_refusal(
            "codex",
            "is sealed with more than one result capture, and a gate has exactly one"
        ))
    );
}

/// The refusal of a limit `owner` carries, naming `names`, that does not
/// name the hands tool the site's typed hands admit (rebuild unit 13-fix-d,
/// R2), written out by hand.
fn hands_outside(provider: &str, owner: &str, names: &str) -> Refusal {
    Refusal {
        authored: false,
        cause: format!(
            "{owner} explicit '--tools' restriction for provider '{provider}' (naming {names}) \
             does not name tool 'mcp__brokkr__workspace', which the site's typed hands admit; an \
             explicit tool list is a hard limit that nothing widens, so the conflict is refused \
             whole rather than unioned (design D6)"
        ),
    }
}

/// R2 (rebuild unit 13-fix-d; correctness C2, security S3): the hands tool
/// the composer synthesizes passes the same hard-limit admission as one the
/// fragment carries. The chief's reproduction — required Claude hands
/// carrying strict MCP and its document, both native powers denied, the
/// managed boundary's `--tools ""` — refuses at composition and at the
/// check exactly as the same hands carrying the allowance do; so do the
/// template's and the plan's limits that leave the hands tool out. A limit
/// naming it composes and checks.
#[test]
fn a_synthesized_hands_allowance_meets_every_hard_limit() {
    let boxed = claude_final();
    let denying = |hands: &[&str], template: &[&str], boundary: &[&str], native: &[&str]| {
        let authored = [argv(&["--permission-mode", "acceptEdits"]), argv(template)].concat();
        Sealed {
            controls: Controls {
                held: Vec::new(),
                denied: argv(&["web-search", "web-fetch"]),
                admits: admits(&[]),
                argv: argv(native),
                selection: Selection {
                    include: Vec::new(),
                    allow: Vec::new(),
                    deny: argv(&["WebSearch", "WebFetch"]),
                    flags: claude_flags(),
                },
                provenance: typed(hands.len(), &[]),
                ..boxed.controls.clone()
            },
            expected: Expected {
                native: NativeExpectation::Known {
                    held: Vec::new(),
                    denied: argv(&["web-search", "web-fetch"]),
                },
                template: TemplateExpectation::Declared(authored.clone()),
                ..boxed.expected.clone()
            },
            hands: argv(hands),
            boundary: argv(boundary),
            authored,
            ..boxed.clone()
        }
    };
    let synthesized = &CLAUDE_HANDS[2..5];
    let carrying = &CLAUDE_HANDS[2..];
    let managed = "the adapter's managed boundary fragment's";
    for hands in [synthesized, carrying] {
        let limited = denying(hands, &[], &["--tools", ""], &[]);
        let refusal = hands_outside("claude", managed, "no tool");
        assert_eq!(limited.composed(), Err(refusal.clone()), "{hands:?}");
        assert_eq!(limited.cold(argv(&CLAUDE_LEAD)), Err(refusal), "{hands:?}");
    }
    for (template, native, owner) in [
        (
            ["--tools", "Read"].as_slice(),
            [].as_slice(),
            "the adapter template's",
        ),
        (
            [].as_slice(),
            ["--tools", "Read"].as_slice(),
            "the capability plan's",
        ),
    ] {
        let limited = denying(synthesized, template, &[], native);
        let refusal = hands_outside("claude", owner, "Read");
        assert_eq!(limited.composed(), Err(refusal.clone()), "{owner}");
        assert_eq!(limited.cold(argv(&CLAUDE_LEAD)), Err(refusal), "{owner}");
    }
    let named = denying(synthesized, &[], &["--tools", HANDS_TOOL], &[]);
    let cold = argv(&[
        "claude",
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-mode",
        "acceptEdits",
        "--strict-mcp-config",
        "--mcp-config",
        MCP_DOCUMENT,
        "--tools",
        "",
        "--allowedTools",
        HANDS_TOOL,
        "--disallowedTools",
        "WebSearch,WebFetch",
    ]);
    assert_eq!(named.served(&CLAUDE_LEAD), cold);
    assert_eq!(named.cold(cold.clone()).map(Checked::into_argv), Ok(cold));
}

/// R3 (rebuild unit 13-fix-d; correctness C1, security S2, spec-compliance
/// SC1): availability is judged on every path that composes, a plan with no
/// selection mapping included. The chief's two reproductions — a held
/// WebSearch beside a denied WebFetch, and required hands with both powers
/// denied, each under an empty selection and a boundary denying what is
/// held — refuse as both admitted and denied at composition and at the
/// check, exactly as they do with the mapping supplied. With no mapping, a
/// boundary that denies only what the plan denies composes and checks, and
/// a denial the plan selects has no list to be written into and refuses.
#[test]
fn availability_is_judged_without_a_selection_mapping() {
    let unmapped = |sealed: Sealed| Sealed {
        controls: Controls {
            selection: Selection::default(),
            ..sealed.controls
        },
        ..sealed
    };
    let mapped = |sealed: &Sealed| Sealed {
        controls: Controls {
            selection: Selection {
                flags: claude_flags(),
                ..Selection::default()
            },
            ..sealed.controls.clone()
        },
        ..sealed.clone()
    };
    let local = claude_local();
    let held = unmapped(Sealed {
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
            ..local.expected.clone()
        },
        authored: argv(&["--permission-mode", "acceptEdits"]),
        boundary: argv(&["--disallowedTools", "WebSearch,WebFetch"]),
        ..local
    });
    let boxed = claude_final();
    let hands = unmapped(Sealed {
        controls: Controls {
            held: Vec::new(),
            denied: argv(&["web-search", "web-fetch"]),
            admits: admits(&[]),
            ..boxed.controls.clone()
        },
        expected: Expected {
            native: NativeExpectation::Known {
                held: Vec::new(),
                denied: argv(&["web-search", "web-fetch"]),
            },
            ..boxed.expected.clone()
        },
        boundary: argv(&[
            "--disallowedTools",
            "mcp__brokkr__workspace,WebSearch,WebFetch",
        ]),
        ..boxed
    });
    for (sealed, tool) in [(held.clone(), "WebSearch"), (hands, HANDS_TOOL)] {
        for sealed in [mapped(&sealed), sealed] {
            let mapping = sealed.controls.selection.flags.is_some();
            assert_eq!(sealed.composed(), Err(both("claude", tool)), "{mapping}");
            assert_eq!(
                sealed.cold(argv(&CLAUDE_LEAD)),
                Err(both("claude", tool)),
                "{mapping}"
            );
        }
    }
    let delivered = Sealed {
        boundary: argv(&["--disallowedTools", "WebFetch"]),
        ..held.clone()
    };
    let cold = [
        argv(&CLAUDE_LEAD),
        argv(&["--permission-mode", "acceptEdits"]),
        argv(&["--disallowedTools", "WebFetch"]),
    ]
    .concat();
    assert_eq!(delivered.served(&CLAUDE_LEAD), cold);
    assert_eq!(
        delivered.cold(cold.clone()).map(Checked::into_argv),
        Ok(cold)
    );
    let selected = Sealed {
        controls: Controls {
            selection: Selection {
                deny: argv(&["WebFetch"]),
                ..Selection::default()
            },
            ..delivered.controls.clone()
        },
        boundary: Vec::new(),
        ..delivered
    };
    assert_eq!(
        selected.composed(),
        Err(form_refusal(
            "claude",
            "a final tool list with no selection mapping to write it into,"
        ))
    );
}

/// R4 (rebuild unit 13-fix-c; ruling 1): the parts no capability rule
/// composes — the recipe's words, which lead, and the adapter's model and
/// effort pins, which follow its template — are carried as served and carry
/// no capability-bearing effect or session. Pins after the template check,
/// and the same pins before it depart; a capability-bearing option, a
/// session selector or an unreadable word in either refuses.
#[test]
fn the_recipes_words_and_the_adapters_pins_carry_nothing_capability_bearing() {
    let pins = argv(&["--model", "opus", "--effort", "high"]);
    let pinned = Sealed {
        authored: [argv(&["--permission-mode", "acceptEdits"]), pins.clone()].concat(),
        pins: pins.clone(),
        ..claude_final()
    };
    let cold = pinned.served(&CLAUDE_LEAD);
    assert_eq!(
        cold[5..11],
        argv(&[
            "--permission-mode",
            "acceptEdits",
            "--model",
            "opus",
            "--effort",
            "high"
        ])
    );
    assert_eq!(pinned.cold(cold.clone()).unwrap().into_argv(), cold);
    let early = [
        cold[..5].to_vec(),
        pins.clone(),
        cold[5..7].to_vec(),
        cold[11..].to_vec(),
    ]
    .concat();
    assert_eq!(pinned.cold(early), Err(departs("claude", 5)));
    let sealed = claude_final();
    let carrying = "is served with the recipe's words or its adapter's pins carrying what cannot \
                    be read, a session or a capability-bearing effect, which only its sealed plan \
                    composes";
    for words in [
        argv(&["--allowedTools", "Bash"]),
        argv(&["--settings", "/s.json"]),
        argv(&["--resume", "session-1"]),
        argv(&["hello"]),
    ] {
        for (authored, pins) in [(words.clone(), Vec::new()), (Vec::new(), words.clone())] {
            let served = Sealed {
                pins,
                ..sealed.clone()
            };
            assert_eq!(
                served.check(
                    claude_cold(),
                    Serving {
                        authored: &authored,
                        ..Serving::default()
                    }
                ),
                Err(final_refusal("claude", carrying)),
                "{words:?}"
            );
        }
    }
}

/// NCC "Final serialization is checked rather than trusted" and "A checked
/// command cannot be changed before serving" (rebuild units 13 and
/// 13-fix-b, 13.1): the complete cold and rejoining Claude commands parse
/// back to exactly the ordered state written out below by hand, pass into
/// a private checked value holding the command unchanged, and a checked
/// command changed afterwards is another command its own check refuses.
#[test]
fn a_complete_claude_command_checks_into_a_value_the_spawn_consumes_unchanged() {
    let sealed = claude_final();
    let cold = claude_cold();
    assert_eq!(sealed.served(&CLAUDE_LEAD), cold);
    assert!(sealed.composed().unwrap().managed.is_empty());
    let parsed = grammar::parse_final("claude", &cold[1..]).unwrap().unwrap();
    assert_eq!(
        read_state(&parsed.command, grammar::Bound::default()),
        Ok(State {
            effects: vec![
                Expressed::Control("--permission-mode", argv(&["acceptEdits"])),
                Expressed::List(ListKind::Include, argv(&["WebSearch"])),
                Expressed::Control("--strict-mcp-config", Vec::new()),
                Expressed::Control("--mcp-config", argv(&[MCP_DOCUMENT])),
                Expressed::List(
                    ListKind::Allow,
                    argv(&["mcp__brokkr__workspace", "WebSearch"])
                ),
                Expressed::List(ListKind::Deny, argv(&["WebFetch"])),
            ],
            session: None,
            prompt: None,
        })
    );
    let check = |command: &[String], session: Option<&str>| {
        sealed.check(
            command.to_vec(),
            Serving {
                session,
                ..Serving::default()
            },
        )
    };
    let checked = check(&cold, None).unwrap();
    assert_eq!(checked.argv(), cold.as_slice());
    // NCP: prompt text that spells a tool-list option, joined to its
    // option, is one prompt value; the real denial keeps its own position.
    // The recipe's words lead the rebuilt command, and a word the engine
    // did not serve departs where it stands (rebuild unit 13-fix-c, R4).
    let prompt = argv(&["--append-system-prompt=--disallowedTools WebSearch"]);
    let mut prompted = cold.clone();
    prompted.insert(5, prompt[0].clone());
    let worded = |command: &[String]| {
        sealed.check(
            command.to_vec(),
            Serving {
                authored: &prompt,
                ..Serving::default()
            },
        )
    };
    assert_eq!(worded(&prompted).unwrap().into_argv(), prompted);
    assert_eq!(check(&prompted, None), Err(departs("claude", 5)));
    assert_eq!(worded(&cold), Err(departs("claude", 5)));
    let resumed = [cold.clone(), argv(&["--resume", "session-1"])].concat();
    assert_eq!(
        check(&resumed, Some("session-1")).unwrap().into_argv(),
        resumed
    );
    // A rejoin checked cold, or a cold command checked as a rejoin, or
    // another session, is not the command the engine chose.
    assert_eq!(check(&resumed, None), Err(departs("claude", 16)));
    assert_eq!(check(&cold, Some("session-1")), Err(departs("claude", 16)));
    assert_eq!(
        check(&resumed, Some("session-2")),
        Err(departs("claude", 17))
    );
    // Review F4: a switch that forks or copies the rejoined conversation is
    // a selector, as the adapter's structural reader judges it, and not
    // the rejoin the engine chose.
    for switch in ["--fork-session", "--bg"] {
        let forked = [resumed.clone(), argv(&[switch])].concat();
        assert_eq!(
            check(&forked, Some("session-1")),
            Err(final_refusal(
                "claude",
                &format!(
                    "cannot be read: it carries '{switch}' (argument 18), a session selector \
                     other than a rejoin's"
                ),
            )),
            "{switch}"
        );
    }
    let mut changed = checked.into_argv();
    changed.extend(argv(&["--add-dir", "/"]));
    assert_eq!(
        check(&changed, None),
        Err(uncomposed("claude", "'--add-dir'"))
    );
}

/// NCC "Final serialization is checked rather than trusted", NCT and RGP
/// (rebuild units 13, 13-fix-b and 13-fix-c, 13.1): a dropped denial, an
/// extra tool, a lost include list and an extra word refuse on the
/// command's own state as a list its plan does not compose (rebuild unit
/// 21-fix-a, R1); each other departure of a final Claude command from its
/// rebuilt command — another executable, lead or spelling — refuses at the
/// argument it departs at; and a changed
/// separator, a duplicated engine prefix option, a session selector that
/// is not a rejoin and a bare word each refuse as read. An explicitly empty
/// include list is not an absent one, and `--tools=` is not `--tools ""`:
/// the complete argv is compared token for token (R4).
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn every_departure_of_a_final_claude_command_from_its_plan_refuses_exactly() {
    let sealed = claude_final();
    let cold = claude_cold();
    let edited = |edit: &dyn Fn(&mut Vec<String>)| {
        let mut command = cold.clone();
        edit(&mut command);
        sealed.cold(command)
    };
    // A list dropped or changed is judged on the command's own state before
    // any rebuild (rebuild unit 21-fix-a, R1).
    assert_eq!(
        edited(&|command| command.truncate(14)),
        Err(uncarried("claude", "a deny list"))
    );
    assert_eq!(
        edited(&|command| command[13].push_str(",WebFetch")),
        Err(uncarried("claude", "an allow list"))
    );
    assert_eq!(
        edited(&|command| {
            command.drain(7..9);
        }),
        Err(uncarried("claude", "an include list"))
    );
    // The executable, the lead and an option's spelling are the command's
    // too.
    assert_eq!(
        edited(&|command| command[0] = "/usr/bin/other".into()),
        Err(departs("claude", 0))
    );
    assert_eq!(
        edited(&|command| command[3] = "json".into()),
        Err(departs("claude", 3))
    );
    assert_eq!(
        edited(&|command| command[12] = "--allowed-tools".into()),
        Err(departs("claude", 12))
    );
    assert_eq!(
        edited(&|command| command[13] = "mcp__brokkr__workspace;WebSearch".into()),
        Err(final_refusal(
            "claude",
            "cannot be read: it carries '--allowedTools' (argument 12), whose value names a tool \
             that is not a plain name of ASCII letters, digits and '_' leading with a letter, \
             within 128 bytes",
        ))
    );
    assert_eq!(
        edited(&|command| command
            .splice(5..5, argv(&["--output-format", "json"]))
            .for_each(drop)),
        Err(final_refusal(
            "claude",
            &format!(
                "cannot be read whole (argument 5, '--output-format': it {})",
                repeats("--output-format")
            ),
        ))
    );
    assert_eq!(
        edited(&|command| command.extend(argv(&["--session-id", "session-1"]))),
        Err(final_refusal(
            "claude",
            "cannot be read: it carries '--session-id' (argument 16), a session selector other \
             than a rejoin's",
        ))
    );
    // A word after the variadic deny list is one more denied value, and a
    // word after a switch has nowhere to go.
    assert_eq!(
        edited(&|command| command.push("hello".into())),
        Err(uncarried("claude", "a deny list"))
    );
    assert_eq!(
        edited(&|command| command.insert(5, "hello".into())),
        Err(final_refusal(
            "claude",
            "cannot be read whole (argument 5, a positional argument, whose text is not echoed: \
             it is a bare word, and no positional argument is part of the supported shape)",
        ))
    );

    // Empty and absent: a plan that holds nothing keeps the hands' empty
    // include list, which no command may drop or respell: `--tools=` is
    // another token than `--tools ""` (rebuild unit 13-fix-c, R4).
    let denying = Sealed {
        controls: Controls {
            held: Vec::new(),
            denied: argv(&["web-search", "web-fetch"]),
            admits: admits(&[]),
            selection: Selection {
                include: Vec::new(),
                allow: Vec::new(),
                deny: argv(&["WebSearch", "WebFetch"]),
                flags: claude_flags(),
            },
            ..sealed.controls.clone()
        },
        expected: Expected {
            native: NativeExpectation::Known {
                held: Vec::new(),
                denied: argv(&["web-search", "web-fetch"]),
            },
            template: TemplateExpectation::None,
            ..sealed.expected.clone()
        },
        authored: Vec::new(),
        ..sealed.clone()
    };
    let split = [
        argv(&CLAUDE_LEAD),
        argv(&[
            "--tools",
            "",
            "--strict-mcp-config",
            "--mcp-config",
            MCP_DOCUMENT,
            "--allowedTools",
            "mcp__brokkr__workspace",
            "--disallowedTools",
            "WebSearch,WebFetch",
        ]),
    ]
    .concat();
    assert_eq!(denying.served(&CLAUDE_LEAD), split);
    assert_eq!(denying.cold(split.clone()).unwrap().into_argv(), split);
    let joined = [
        split[..5].to_vec(),
        argv(&["--tools="]),
        split[7..].to_vec(),
    ]
    .concat();
    assert_eq!(denying.cold(joined), Err(departs("claude", 5)));
    // Absent, with both denials intact, refuses on its own state (rebuild
    // unit 21-fix-a, R1).
    let absent = [split[..5].to_vec(), split[7..].to_vec()].concat();
    assert_eq!(
        denying.cold(absent),
        Err(uncarried("claude", "an include list"))
    );
    // Without a lead, the executable alone is not the driver's command.
    let unled = [argv(&["claude"]), split[5..].to_vec()].concat();
    assert_eq!(denying.cold(unled), Err(departs("claude", 1)));
}

/// R4 (rebuild units 13-fix-b and 13-fix-c; NCC): the final command
/// carries every argument in the order its rebuilt command does. Swapping
/// the allow and deny pairs, the include list and the permission mode, or
/// the MCP document and strict MCP refuses at the first argument moved,
/// although each list and control is still there.
#[test]
fn the_final_command_keeps_every_effect_in_its_composed_order() {
    let sealed = claude_final();
    let cold = claude_cold();
    // `cold` with the spans [a, b) and [b, c) exchanged.
    let swapped = |a: usize, b: usize, c: usize| {
        [
            cold[..a].to_vec(),
            cold[b..c].to_vec(),
            cold[a..b].to_vec(),
            cold[c..].to_vec(),
        ]
        .concat()
    };
    for (a, b, c, at) in [(12, 14, 16, 12), (5, 7, 9, 5), (9, 10, 12, 9)] {
        let command = swapped(a, b, c);
        assert_ne!(command, cold);
        assert_eq!(sealed.cold(command), Err(departs("claude", at)), "{a}");
    }
}
