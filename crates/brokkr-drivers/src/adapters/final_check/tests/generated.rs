//! Every generated sealed launch checks or refuses exactly as its own model
//! says, and every single mutation of a checked command refuses (rebuild
//! units 13-fix to 13-fix-c, R5).

use super::*;

/// What one generated launch is expected to do (rebuild unit 13-fix-c, R5),
/// specified by the generator's own model and never read from the composer
/// or the builder it checks: the complete command the check admits, or the
/// refusal the check gives — beside the composer's own, where the composer
/// refuses the sealed inputs itself.
#[derive(Debug, Clone)]
enum Outcome {
    Checks(Vec<String>),
    Refused {
        composer: Option<Refusal>,
        check: Refusal,
    },
}

/// One generated sealed launch (rebuild units 13-fix, 13-fix-b and
/// 13-fix-c): how it was built, the launch, the engine's serving choices and
/// its [`Outcome`].
struct Generated {
    label: String,
    sealed: Sealed,
    serving: Serving<'static>,
    outcome: Outcome,
}

impl Generated {
    fn check(&self, command: Vec<String>) -> Result<Checked, Refusal> {
        self.sealed.check(command, self.serving)
    }

    /// A readable command a refused launch is presented with: its lead,
    /// followed by what its sealed inputs compose where the composer admits
    /// them and the result reads, since delivery is judged on the command
    /// handed over (rebuild unit 21-fix-a). The refusal expected stays the
    /// model's.
    fn presented(&self) -> Vec<String> {
        match self.sealed.harness {
            "codex" => self.served(&CODEX_LEAD),
            "dsh" => argv(&["dsh", "--profile", "headless", "--patch", DSH_OVERLAY, "p"]),
            _ => self.served(&CLAUDE_LEAD),
        }
    }

    fn served(&self, lead: &[&str]) -> Vec<String> {
        let harness = self.sealed.harness;
        let readable = |command: &Vec<String>| {
            grammar::parse_final(harness, &command[1..]).is_some_and(|parsed| parsed.is_ok())
        };
        match self.sealed.composed() {
            Ok(_) => Some(self.sealed.served(lead)).filter(readable),
            Err(_) => None,
        }
        .unwrap_or_else(|| argv(lead))
    }
}

/// The index of the first argument `command` departs from `expected` at.
fn first_departure(command: &[String], expected: &[String]) -> usize {
    (0..)
        .find(|&at| command.get(at) != expected.get(at))
        .expect("a mutation changes the command")
}

/// A final command no serving command is rebuilt for, `cause` saying why.
fn unbuilt(harness: &str, cause: &str) -> Refusal {
    final_refusal(
        harness,
        &format!(
            "rebuilds no serving command from its sealed inputs and the engine's serving \
             choices: {cause}"
        ),
    )
}

/// How a generated plan answers for one known native power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Held,
    Denied,
    Unanswered,
}

/// Names once each, in first-seen order.
fn once(names: Vec<String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for name in names {
        if !seen.contains(&name) {
            seen.push(name);
        }
    }
    seen
}

/// Whether the bare or server-wide denial `denial` removes the admission
/// `admission`: a denial with no specifier denies its tool, and a server's
/// own name every tool the server serves; a denial with a specifier denies
/// only the calls it matches (design D6; rebuild unit 13-fix, F6).
fn removes(denial: &str, admission: &str) -> bool {
    let tool = admission.split('(').next().unwrap_or_default();
    admission == denial
        || (!denial.contains('(')
            && (tool == denial
                || (denial.starts_with("mcp__")
                    && tool
                        .strip_prefix(denial)
                        .is_some_and(|rest| rest.starts_with("__")))))
}

/// The hands tool the box serves.
pub(super) const HANDS_TOOL: &str = "mcp__brokkr__workspace";

/// One Claude or LaneTally generated launch.
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
struct ClaudeCase {
    harness: &'static str,
    search: Answer,
    fetch: Answer,
    unmeasured: bool,
    /// `boxed` and `dormant` carry the adapter's whole hands fragment,
    /// `listless` the fragment without its include restriction and
    /// allowance, which the composer writes itself (R1); `unboxed` and
    /// `lowered` carry none, `lowered` with a lowered local permission.
    site: &'static str,
    template_limit: bool,
    boundary: &'static str,
    native: &'static str,
    /// Whether the selection names the held tools, or leaves its include
    /// and allow lists empty (R3).
    named: bool,
    /// Whether the plan carries a selection mapping at all; without one
    /// its selection is empty, as a plan with no selection decodes
    /// (rebuild unit 13-fix-d, R3).
    mapped: bool,
    /// Whether every explicit limit names the hands tool beside the held
    /// ones (rebuild unit 13-fix-d, R2).
    limits_name_hands: bool,
    rejoin: bool,
}

/// One list or plain part of a seat's argv, in the model.
struct Part {
    list: Option<ListKind>,
    tokens: Vec<String>,
}

fn plain_part(tokens: &[&str]) -> Part {
    Part {
        list: None,
        tokens: argv(tokens),
    }
}

fn list_part(kind: ListKind, flag: &str, value: &str) -> Part {
    Part {
        list: Some(kind),
        tokens: argv(&[flag, value]),
    }
}

/// The patterns of a list part's value.
fn patterns(part: &Part) -> Vec<String> {
    part.tokens[1]
        .split(',')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn claude_case(case: ClaudeCase) -> Generated {
    let ClaudeCase {
        harness,
        site,
        boundary,
        native,
        ..
    } = case;
    let guard = |capability: &str, tool: &str| Guard {
        capability: capability.into(),
        tools: argv(&[tool]),
        ..Guard::default()
    };
    let powers = [
        ("web-search", "WebSearch", case.search),
        ("web-fetch", "WebFetch", case.fetch),
    ];
    let answered = |answer: Answer| -> Vec<(&str, &str)> {
        powers
            .iter()
            .filter(|power| !case.unmeasured && power.2 == answer)
            .map(|power| (power.0, power.1))
            .collect()
    };
    let (held, denied) = (answered(Answer::Held), answered(Answer::Denied));
    let hands = matches!(site, "boxed" | "dormant" | "listless");
    let lowered = site == "lowered";
    let held_tools: Vec<String> = held.iter().map(|power| power.1.to_string()).collect();
    let denied_tools: Vec<String> = denied.iter().map(|power| power.1.to_string()).collect();
    let mut needed = held_tools.clone();
    if lowered {
        needed.push("Bash".into());
    }
    if hands && case.limits_name_hands {
        needed.push(HANDS_TOOL.into());
    }
    let limit = needed.join(",");
    let mut template = argv(&["--permission-mode", "acceptEdits"]);
    if case.template_limit {
        template.extend(argv(&["--tools", &limit]));
    }
    let local = match lowered {
        true => argv(&["--allowedTools", "Bash(git log:*)"]),
        false => Vec::new(),
    };
    let hands_argv = match site {
        "boxed" | "dormant" => argv(&CLAUDE_HANDS),
        "listless" => argv(&CLAUDE_HANDS[2..5]),
        _ => Vec::new(),
    };
    let rest = match boundary {
        "narrowing" => argv(&["--disallowedTools", "Read"]),
        "limit" => argv(&["--tools", &limit]),
        "denies held" => argv(&["--disallowedTools", "WebSearch"]),
        "denies hands" => argv(&["--disallowedTools", HANDS_TOOL]),
        "denies server" => argv(&["--disallowedTools", "mcp__brokkr"]),
        "denies local" => argv(&["--disallowedTools", "Bash"]),
        "denies denied" => argv(&["--disallowedTools", &denied_tools.join(",")]),
        _ => Vec::new(),
    };
    let plan_argv = match native {
        "narrowing" => argv(&["--disallowedTools", "Glob"]),
        "limit" => argv(&["--tools", &limit]),
        "denies held" => argv(&["--disallowedTools", "WebSearch"]),
        _ => Vec::new(),
    };
    let lowering: &[&str] = match lowered {
        true => &["Bash(git log:*)"],
        false => &[],
    };
    let selected = match case.named && case.mapped {
        true => held_tools.clone(),
        false => Vec::new(),
    };
    // What the selection denies: nothing without a mapping.
    let selected_denials = match case.mapped {
        true => denied_tools.clone(),
        false => Vec::new(),
    };
    let controls = Controls {
        overlay: Vec::new(),
        provider: harness.into(),
        harness: harness.into(),
        inventory: match case.unmeasured {
            true => Inventory::Unmeasured("not measured".into()),
            false => Inventory::Known,
        },
        held: held.iter().map(|power| power.0.to_string()).collect(),
        denied: denied.iter().map(|power| power.0.to_string()).collect(),
        admits: held
            .iter()
            .map(|power| (power.0.to_string(), argv(&[power.1])))
            .collect(),
        argv: plan_argv.clone(),
        selection: Selection {
            include: selected.clone(),
            allow: selected.clone(),
            deny: selected_denials.clone(),
            flags: claude_flags().filter(|_| case.mapped),
        },
        guards: vec![
            guard("web-search", "WebSearch"),
            guard("web-fetch", "WebFetch"),
        ],
        provenance: typed(hands_argv.len(), lowering),
    };
    let expected = Expected {
        identity: Identity {
            provider: harness.into(),
            harness: harness.into(),
            model: None,
        },
        native: match case.unmeasured {
            true => NativeExpectation::Unmeasured("not measured".into()),
            false => NativeExpectation::Known {
                held: held
                    .iter()
                    .map(|power| HeldPower {
                        capability: power.0.into(),
                        tools: argv(&[power.1]),
                        restrictions: serde_json::Map::new(),
                    })
                    .collect(),
                denied: denied.iter().map(|power| power.0.to_string()).collect(),
            },
        },
        local: match site {
            "lowered" => LocalExpectation {
                allow: AllowIntent::Listed(argv(&["git"])),
                sandbox: SandboxIntent::Unspecified,
                application: Application::Direct(argv(lowering)),
            },
            "dormant" => LocalExpectation {
                allow: AllowIntent::Listed(argv(&["git"])),
                sandbox: SandboxIntent::Unspecified,
                application: Application::Dormant,
            },
            _ => LocalExpectation {
                allow: AllowIntent::Unspecified,
                sandbox: SandboxIntent::Unspecified,
                application: Application::Unrestricted,
            },
        },
        hands: match hands {
            true => HandsIntent::Required,
            false => HandsIntent::None,
        },
        template: TemplateExpectation::Declared(template.clone()),
    };
    let authored = [template.clone(), local.clone()].concat();
    let label = format!("{case:?}");
    let sealed = Sealed {
        harness,
        controls,
        expected,
        permissions: allowed_tools(),
        sandbox: Vec::new(),
        hands: hands_argv.clone(),
        boundary: rest.clone(),
        stands: None,
        transport: hands.then(transport),
        authored: authored.clone(),
        pins: Vec::new(),
        output: None,
    };
    let serving = Serving {
        session: case.rejoin.then_some("session-1"),
        ..Serving::default()
    };
    let refused = |refusal: Refusal| Outcome::Refused {
        composer: Some(refusal.clone()),
        check: refusal,
    };
    let generated = |outcome: Outcome| Generated {
        label: label.clone(),
        sealed: sealed.clone(),
        serving,
        outcome,
    };

    // The known-power floor, Claude's alone.
    if harness == "claude" {
        if case.unmeasured {
            return generated(refused(unready_refusal(
                harness,
                "web-search",
                "declares the provider's inventory unmeasured (not measured)",
            )));
        }
        if let Some(power) = powers.iter().find(|power| power.2 == Answer::Unanswered) {
            return generated(refused(unready_refusal(
                harness,
                power.0,
                "neither holds it nor switches it off",
            )));
        }
    }
    // The seat writes an include list at most once: a second is refused at
    // its own position, counted from one.
    let seat = [authored.clone(), hands_argv.clone(), rest.clone()].concat();
    if let Some(at) = seat
        .iter()
        .enumerate()
        .filter(|(_, part)| *part == "--tools")
        .nth(1)
        .map(|(at, _)| at)
    {
        return generated(refused(Refusal {
            authored: true,
            cause: unplaced(harness, at + 1, "'--tools'", &repeats("--tools")),
        }));
    }

    // The seat's parts, the hands expanded as the engine binds them.
    let mut parts = vec![plain_part(&["--permission-mode", "acceptEdits"])];
    if case.template_limit {
        parts.push(list_part(ListKind::Include, "--tools", &limit));
    }
    if lowered {
        parts.push(list_part(
            ListKind::Allow,
            "--allowedTools",
            "Bash(git log:*)",
        ));
    }
    match site {
        "boxed" | "dormant" => {
            parts.push(list_part(ListKind::Include, "--tools", ""));
            parts.push(plain_part(&[
                "--strict-mcp-config",
                "--mcp-config",
                MCP_DOCUMENT,
            ]));
            parts.push(list_part(ListKind::Allow, "--allowedTools", HANDS_TOOL));
        }
        "listless" => {
            parts.push(plain_part(&[
                "--strict-mcp-config",
                "--mcp-config",
                MCP_DOCUMENT,
            ]));
        }
        _ => {}
    }
    if !rest.is_empty() {
        let kind = match boundary {
            "limit" => ListKind::Include,
            _ => ListKind::Deny,
        };
        parts.push(list_part(kind, &rest[0], &rest[1]));
    }
    let plan_list = |kind: ListKind| -> Option<Vec<String>> {
        let flag = match kind {
            ListKind::Include => "--tools",
            ListKind::Allow => "--allowedTools",
            ListKind::Deny => "--disallowedTools",
        };
        (plan_argv.first().map(String::as_str) == Some(flag)).then(|| argv(&[&plan_argv[1]]))
    };
    let own =
        |parts: &[Part], kind: ListKind| parts.iter().position(|part| part.list == Some(kind));

    // The final include list: the held tools and the lowered local tool,
    // wherever the box's hands stand or any limit restricts the launch.
    let limited = case.template_limit || boundary == "limit" || native == "limit";
    // Every allowance meets every limit, the hands tool the composer
    // synthesizes as surely as one the fragment carries (rebuild unit
    // 13-fix-d, R2): the first limit, the seat's in order and then the
    // plan's, that leaves it out refuses.
    if hands && !case.limits_name_hands {
        let owners = [
            (case.template_limit, "the adapter template's"),
            (
                boundary == "limit",
                "the adapter's managed boundary fragment's",
            ),
            (native == "limit", "the capability plan's"),
        ];
        if let Some((_, owner)) = owners.iter().find(|(limits, _)| *limits) {
            let names = match needed.is_empty() {
                true => "no tool".to_string(),
                false => needed.join(", "),
            };
            return generated(refused(hands_outside(harness, owner, &names)));
        }
    }
    let lowered_tools: Vec<String> = match lowered {
        true => argv(&["Bash"]),
        false => Vec::new(),
    };
    let include = (hands || limited)
        .then(|| once([selected.clone(), held_tools.clone(), lowered_tools].concat()));
    // The final allow list: what the seat carries, the hands tool wherever
    // the plan types hands, then the selection's (R1).
    let carried = own(&parts, ListKind::Allow)
        .map(|at| patterns(&parts[at]))
        .unwrap_or_default();
    let hands_tool = match hands {
        true => argv(&[HANDS_TOOL]),
        false => Vec::new(),
    };
    let allow = once([carried.clone(), hands_tool, selected.clone()].concat());
    // The final deny list: what the seat carries, then the selection's and
    // the plan's own.
    let carried_denials = own(&parts, ListKind::Deny)
        .map(|at| patterns(&parts[at]))
        .unwrap_or_default();
    let denials: Vec<String> = once(
        [
            selected_denials.clone(),
            plan_list(ListKind::Deny).unwrap_or_default(),
        ]
        .concat(),
    )
    .into_iter()
    .filter(|name| !carried_denials.contains(name))
    .collect();

    // With no selection mapping, a plan list and a final list that differs
    // from the seat's own have nowhere to be written (rebuild unit
    // 13-fix-d, R3).
    if !case.mapped {
        if let Some(flag) = plan_argv.first() {
            return generated(refused(form_refusal(
                harness,
                &format!("a managed '{flag}' with no selection mapping to fold it into,"),
            )));
        }
        let own_include = own(&parts, ListKind::Include).map(|at| patterns(&parts[at]));
        let rewritten = include
            .as_ref()
            .is_some_and(|names| Some(names) != own_include.as_ref());
        let gained = allow.iter().any(|name| !carried.contains(name));
        if rewritten || gained || !denials.is_empty() {
            return generated(refused(form_refusal(
                harness,
                "a final tool list with no selection mapping to write it into,",
            )));
        }
    }

    // A held tool, a lowered local tool or the hands tool that any denial
    // removes refuses, whether or not an emitted list names it (R1, R3).
    let admitted: Vec<String> = [
        include.clone().unwrap_or_else(|| selected.clone()),
        allow.clone(),
        held_tools.clone(),
    ]
    .concat();
    if let Some(denial) = carried_denials
        .iter()
        .chain(&denials)
        .find(|denial| admitted.iter().any(|admission| removes(denial, admission)))
    {
        return generated(refused(both(harness, denial)));
    }
    // Each denied power's tool is unavailable in the final command, outside
    // its include list or denied; with no mapping, only the seat's own
    // lists deliver a denial, and a command that leaves one available is
    // refused by the check alone (rebuild unit 13-fix-d, R3).
    let final_denials = [carried_denials.clone(), denials.clone()].concat();
    let leaves = powers.iter().find(|power| {
        !case.unmeasured
            && power.2 == Answer::Denied
            && include
                .as_ref()
                .is_none_or(|names| names.iter().any(|name| name == power.1))
            && !final_denials.iter().any(|denial| removes(denial, power.1))
    });
    if let Some((capability, tool, _)) = leaves {
        return generated(Outcome::Refused {
            composer: None,
            check: final_refusal(
                harness,
                &format!(
                    "leaves tool '{tool}' available, which its plan denies as native capability \
                     '{capability}'"
                ),
            ),
        });
    }

    // The folded command.
    let mut appended: Vec<String> = Vec::new();
    if let Some(names) = &include {
        match own(&parts, ListKind::Include) {
            Some(at) => parts[at].tokens[1] = names.join(","),
            None => appended.extend([String::from("--tools"), names.join(",")]),
        }
    }
    match own(&parts, ListKind::Allow) {
        Some(at) => parts[at].tokens[1] = allow.join(","),
        None if !allow.is_empty() => {
            appended.extend([String::from("--allowedTools"), allow.join(",")])
        }
        None => {}
    }
    match own(&parts, ListKind::Deny) {
        Some(at) if !denials.is_empty() => {
            parts[at].tokens[1] = [carried_denials, denials].concat().join(",")
        }
        Some(_) => {}
        None if !denials.is_empty() || plan_list(ListKind::Deny).is_some() => {
            appended.extend([String::from("--disallowedTools"), denials.join(",")])
        }
        None => {}
    }
    let mut command = argv(&CLAUDE_LEAD);
    command.extend(parts.into_iter().flat_map(|part| part.tokens));
    command.extend(appended);
    if case.rejoin {
        command.extend(argv(&["--resume", "session-1"]));
    }
    generated(Outcome::Checks(command))
}

/// Claude and LaneTally sealed launches (rebuild units 13-fix, 13-fix-b and
/// 13-fix-c, R5). The main space: each holding of the two native powers ON
/// or OFF, the box's whole hands, hands whose fragment leaves the include
/// restriction and the allowance to the composer (R1), an unboxed site with
/// or without a lowered local permission and a boxed one with a dormant
/// list, the template's include limit, the boundary's narrowing or limit,
/// the plan's own narrowing or limit, cold and rejoined. The floors: a
/// known power unanswered and an unmeasured inventory, which Claude refuses
/// and LaneTally, with no floor of its own, checks. The exact permission
/// conflicts: a held tool, the hands tool, the hands' server and a lowered
/// local tool, each denied by the boundary or the plan, with the selection
/// naming the held tools or leaving its lists empty (R3). Rebuild unit
/// 13-fix-d adds incompatible limits — each limit a hands site carries,
/// naming the held tools but not the hands tool (R2) — and plans with no
/// selection mapping at all, their denials delivered by the boundary or
/// not (R3).
#[expect(
    clippy::excessive_nesting,
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn claude_states() -> Vec<Generated> {
    use Answer::{Denied, Held, Unanswered};
    let base = ClaudeCase {
        harness: "claude",
        search: Held,
        fetch: Denied,
        unmeasured: false,
        site: "unboxed",
        template_limit: false,
        boundary: "none",
        native: "none",
        named: true,
        mapped: true,
        limits_name_hands: true,
        rejoin: false,
    };
    let answered = [
        (Held, Held),
        (Held, Denied),
        (Denied, Held),
        (Denied, Denied),
    ];
    let mut states = Vec::new();
    for harness in ["claude", "lanetally"] {
        // Incompatible limits (rebuild unit 13-fix-d, R2): every limit a
        // hands site can carry, naming the held tools but not the hands
        // tool.
        for (search, fetch) in answered {
            for site in ["boxed", "listless", "dormant"] {
                for (template_limit, boundary, native) in [
                    (true, "none", "none"),
                    (false, "limit", "none"),
                    (false, "none", "limit"),
                ] {
                    for rejoin in [false, true] {
                        states.push(claude_case(ClaudeCase {
                            harness,
                            search,
                            fetch,
                            site,
                            template_limit,
                            boundary,
                            native,
                            limits_name_hands: false,
                            rejoin,
                            ..base
                        }));
                    }
                }
            }
        }
        // Absent selection mappings (rebuild unit 13-fix-d, R3): the
        // selection empty, the boundary delivering what the plan denies,
        // denying what it holds, or denying the hands, their server or the
        // lowered local tool.
        for (search, fetch) in answered {
            for site in ["boxed", "listless", "unboxed", "lowered"] {
                let hands = matches!(site, "boxed" | "listless");
                for boundary in [
                    "none",
                    "denies denied",
                    "denies held",
                    "denies hands",
                    "denies server",
                    "denies local",
                ] {
                    let applies = match boundary {
                        "denies denied" => search == Denied || fetch == Denied,
                        "denies hands" | "denies server" => hands,
                        "denies local" => site == "lowered",
                        _ => true,
                    };
                    for rejoin in [false, true].into_iter().filter(|_| applies) {
                        states.push(claude_case(ClaudeCase {
                            harness,
                            search,
                            fetch,
                            site,
                            boundary,
                            mapped: false,
                            rejoin,
                            ..base
                        }));
                    }
                }
            }
        }
        for (search, fetch) in [
            (Held, Held),
            (Held, Denied),
            (Denied, Held),
            (Denied, Denied),
        ] {
            for site in ["boxed", "listless", "dormant", "unboxed", "lowered"] {
                for template_limit in [false, true] {
                    for boundary in ["none", "narrowing", "limit"] {
                        for native in ["none", "narrowing", "limit"] {
                            for rejoin in [false, true] {
                                states.push(claude_case(ClaudeCase {
                                    harness,
                                    search,
                                    fetch,
                                    site,
                                    template_limit,
                                    boundary,
                                    native,
                                    rejoin,
                                    ..base
                                }));
                            }
                        }
                    }
                }
            }
        }
        for (search, fetch, unmeasured) in [
            (Held, Unanswered, false),
            (Unanswered, Denied, false),
            (Unanswered, Unanswered, false),
            (Unanswered, Unanswered, true),
        ] {
            for site in ["boxed", "unboxed"] {
                for rejoin in [false, true] {
                    states.push(claude_case(ClaudeCase {
                        harness,
                        search,
                        fetch,
                        unmeasured,
                        site,
                        rejoin,
                        ..base
                    }));
                }
            }
        }
        for site in ["boxed", "listless", "unboxed", "lowered"] {
            let hands = matches!(site, "boxed" | "listless");
            for (boundary, native) in [
                ("denies held", "none"),
                ("none", "denies held"),
                ("denies hands", "none"),
                ("denies server", "none"),
                ("denies local", "none"),
            ] {
                let applies = match boundary {
                    "denies hands" | "denies server" => hands,
                    "denies local" => site == "lowered",
                    _ => true,
                };
                for named in [true, false].into_iter().filter(|_| applies) {
                    states.push(claude_case(ClaudeCase {
                        harness,
                        site,
                        boundary,
                        native,
                        named,
                        ..base
                    }));
                }
            }
        }
    }
    states
}

/// The adapter's measured `hands.harness.gate` fragment, its result path
/// the engine's to fill.
pub(super) const CODEX_GATE: [&str; 4] = [
    "--sandbox",
    "read-only",
    "--output-last-message",
    "{result_path}",
];
/// The adapter's measured `hands.harness.work` fragment.
pub(super) const CODEX_WORK: [&str; 2] = ["--sandbox", "workspace-write"];
/// The result path the engine owns in the fixtures.
pub(super) const RESULT: &str = "/r/result.json";

/// Codex sealed launches (rebuild units 13-fix, 13-fix-b and 13-fix-c, R5):
/// web search held, denied by its OFF, unanswered or under an unmeasured
/// inventory; at an inline gate or work site, whose typed class lowers onto
/// the adapter's local fragment, an agent's gate or work boundary, the
/// box's hands — whose class the hands carry, the typed class unspecified
/// or matching — the hands bound through an executable and a workdir TOML
/// must escape (R2), and hands without their class or their arguments
/// binding (R1); cold and rejoined. A gate captures into the engine's
/// result path. A boxed rejoin is one the driver declines, since the
/// hands' bindings are assignments a rejoin cannot carry.
#[expect(
    clippy::excessive_nesting,
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn codex_states() -> Vec<Generated> {
    use SandboxIntent::{ReadOnly, Unspecified, WorkspaceWrite};
    type Site = (
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
        Vec<&'static str>,
        &'static [SandboxIntent],
        SandboxIntent,
    );
    let argless: Vec<&str> = [&CODEX_HANDS[..4], &CODEX_HANDS[6..]].concat();
    let sites: Vec<Site> = vec![
        (
            "inline gate",
            &CODEX_GATE,
            &[],
            Vec::new(),
            &[ReadOnly],
            ReadOnly,
        ),
        (
            "inline work",
            &CODEX_WORK,
            &[],
            Vec::new(),
            &[WorkspaceWrite],
            WorkspaceWrite,
        ),
        (
            "agent gate",
            &[],
            &CODEX_GATE,
            Vec::new(),
            &[Unspecified],
            ReadOnly,
        ),
        (
            "agent work",
            &[],
            &CODEX_WORK,
            Vec::new(),
            &[Unspecified],
            WorkspaceWrite,
        ),
        (
            "boxed",
            &[],
            &[],
            CODEX_HANDS.to_vec(),
            &[Unspecified, ReadOnly],
            ReadOnly,
        ),
        (
            "boxed, escaped",
            &[],
            &[],
            CODEX_HANDS.to_vec(),
            &[Unspecified],
            ReadOnly,
        ),
        (
            "boxed, classless",
            &[],
            &[],
            CODEX_HANDS[2..].to_vec(),
            &[Unspecified],
            ReadOnly,
        ),
        (
            "boxed, argless",
            &[],
            &[],
            argless,
            &[Unspecified],
            ReadOnly,
        ),
    ];
    let mut states = Vec::new();
    for answer in ["held", "denied", "unanswered", "unmeasured"] {
        for (site, local, boundary, hands, classes, runs) in &sites {
            let boxed = !hands.is_empty();
            let bound = match *site {
                "boxed, escaped" => escaped_transport(),
                _ => transport(),
            };
            for class in *classes {
                for rejoin in [false, true] {
                    let capability = argv(&["web-search"]);
                    let (held, denied) = match answer {
                        "held" => (capability.clone(), Vec::new()),
                        "denied" => (Vec::new(), capability.clone()),
                        _ => (Vec::new(), Vec::new()),
                    };
                    let off = match answer {
                        "denied" => argv(&["-c", "web_search=\"disabled\""]),
                        _ => Vec::new(),
                    };
                    let unmeasured = answer == "unmeasured";
                    let controls = Controls {
                        provider: "codex".into(),
                        harness: "codex".into(),
                        inventory: match unmeasured {
                            true => Inventory::Unmeasured("not measured".into()),
                            false => Inventory::Known,
                        },
                        held: held.clone(),
                        denied: denied.clone(),
                        admits: match answer {
                            "held" => admits(&[("web-search", &["web_search"])]),
                            _ => admits(&[]),
                        },
                        argv: off.clone(),
                        provenance: typed(hands.len(), &[]),
                        ..Controls::default()
                    };
                    let expected = Expected {
                        identity: Identity {
                            provider: "codex".into(),
                            harness: "codex".into(),
                            model: None,
                        },
                        native: match unmeasured {
                            true => NativeExpectation::Unmeasured("not measured".into()),
                            false => NativeExpectation::Known {
                                held: held
                                    .iter()
                                    .map(|capability| HeldPower {
                                        capability: capability.clone(),
                                        tools: argv(&["web_search"]),
                                        restrictions: serde_json::Map::new(),
                                    })
                                    .collect(),
                                denied: denied.clone(),
                            },
                        },
                        local: LocalExpectation {
                            allow: AllowIntent::Unspecified,
                            sandbox: *class,
                            application: Application::Unrestricted,
                        },
                        hands: match boxed {
                            false => HandsIntent::None,
                            true => HandsIntent::Required,
                        },
                        template: TemplateExpectation::None,
                    };
                    let gate =
                        local.contains(&"{result_path}") || boundary.contains(&"{result_path}");
                    let output = gate.then_some(RESULT);
                    let placed = |fragment: &[&str]| -> Vec<String> {
                        fragment
                            .iter()
                            .map(|part| part.replace("{result_path}", RESULT))
                            .collect()
                    };
                    let pins = argv(&["--model", "gpt", "--effort", "high"]);
                    let sealed = Sealed {
                        harness: "codex",
                        controls,
                        expected,
                        permissions: None,
                        sandbox: argv(local),
                        hands: argv(hands),
                        boundary: argv(boundary),
                        stands: None,
                        transport: boxed.then_some(bound),
                        authored: [pins.clone(), placed(local)].concat(),
                        pins,
                        output,
                    };
                    // An agent's work site is served from its own workdir,
                    // which the cold lead names (R4).
                    let workdir = match *site {
                        "agent work" => "/srv/site",
                        _ => "/w",
                    };
                    let serving = Serving {
                        workdir,
                        session: rejoin.then_some(CODEX_THREAD),
                        ..Serving::default()
                    };
                    let refused = |composer: Option<Refusal>, check: Refusal| Outcome::Refused {
                        composer,
                        check,
                    };
                    let outcome = match (*site, answer) {
                        ("boxed, argless", _) => refused(
                            Some(unhanded(
                                "codex",
                                6,
                                "server arguments binding ('mcp_servers.brokkr.args')",
                            )),
                            final_refusal(
                                "codex",
                                "is sealed with hands that are not the engine's workspace hands",
                            ),
                        ),
                        ("boxed, classless", _) => {
                            let refusal = unhanded("codex", 6, UNCLASSED);
                            refused(Some(refusal.clone()), refusal)
                        }
                        (_, "unanswered" | "unmeasured") => {
                            let refusal = unready_refusal(
                                "codex",
                                "web-search",
                                match unmeasured {
                                    true => {
                                        "declares the provider's inventory unmeasured (not \
                                         measured)"
                                    }
                                    false => "neither holds it nor switches it off",
                                },
                            );
                            refused(Some(refusal.clone()), refusal)
                        }
                        _ if boxed && rejoin => refused(
                            None,
                            unbuilt(
                                "codex",
                                "a rejoin its driver declines, an argument a rejoin cannot carry",
                            ),
                        ),
                        _ => {
                            let hands_argv: Vec<String> = match (boxed, *site) {
                                (false, _) => Vec::new(),
                                (true, "boxed, escaped") => [
                                    argv(&["--sandbox", "read-only", "-c", ESCAPED_COMMAND, "-c"]),
                                    vec![format!("mcp_servers.brokkr.args={ESCAPED_ARGUMENTS}")],
                                    argv(&[
                                        "-c",
                                        "mcp_servers.brokkr.default_tools_approval_mode=\"approve\"",
                                    ]),
                                ]
                                .concat(),
                                (true, _) => [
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
                                .concat(),
                            };
                            let effort =
                                argv(&["-c", "model_reasoning_effort=\"high\"", "--model", "gpt"]);
                            let rest = [placed(local), hands_argv, placed(boundary)].concat();
                            Outcome::Checks(match rejoin {
                                false => [
                                    argv(&["codex", "exec", "--json", "-C", workdir]),
                                    effort,
                                    rest,
                                    off.clone(),
                                ]
                                .concat(),
                                true => {
                                    // The class leaves the passthrough and
                                    // leads as its assignment.
                                    let at = rest
                                        .iter()
                                        .position(|part| part == "--sandbox")
                                        .expect("a class stands");
                                    let mut passthrough = rest.clone();
                                    passthrough.drain(at..at + 2);
                                    [
                                        argv(&["codex", "exec", "resume", "--json", "-c"]),
                                        vec![grammar::rejoin_class(*runs)],
                                        effort,
                                        passthrough,
                                        off.clone(),
                                        argv(&[CODEX_THREAD, "-"]),
                                    ]
                                    .concat()
                                }
                            })
                        }
                    };
                    states.push(Generated {
                        label: format!(
                            "codex, {answer}, {site}, typed {}, rejoin {rejoin}",
                            brokkr_protocol::test_support::sandbox_word(*class)
                        ),
                        sealed,
                        serving,
                        outcome,
                    });
                }
            }
        }
    }
    states
}

/// DSH sealed launches with its native web OFF: cold, streamed new
/// and rejoined, each ending with the prompt as data; and a rejoin chosen
/// without the stream reading its driver spawns one under, which rebuilds
/// nothing.
fn dsh_states() -> Vec<Generated> {
    let lead = argv(&["dsh", "--profile", "headless", "--patch", DSH_OVERLAY]);
    let stream = ["--output-format", "stream-json"];
    let legacy = Some(crate::adapter_data::DshStreamMode::LegacyPlugin);
    let mut states: Vec<Generated> = [
        ("cold", Vec::new(), None, None),
        (
            "new",
            argv(&[&stream[..], &["--new"]].concat()),
            None,
            legacy,
        ),
        (
            "rejoin",
            argv(&[&stream[..], &["--session", "session-1"]].concat()),
            Some("session-1"),
            legacy,
        ),
    ]
    .into_iter()
    .map(|(shape, ending, session, stream)| Generated {
        label: format!("dsh, {shape}"),
        sealed: dsh_sealed(),
        serving: Serving {
            session,
            overlay: Some(DSH_OVERLAY),
            stream,
            prompt: Some(DSH_PROMPT),
            ..Serving::default()
        },
        outcome: Outcome::Checks([lead.clone(), ending, argv(&[DSH_PROMPT])].concat()),
    })
    .collect();
    states.push(Generated {
        label: "dsh, rejoin unstreamed".into(),
        sealed: dsh_sealed(),
        serving: Serving {
            session: Some("session-1"),
            overlay: Some(DSH_OVERLAY),
            prompt: Some(DSH_PROMPT),
            ..Serving::default()
        },
        outcome: Outcome::Refused {
            composer: None,
            check: unbuilt(
                "dsh",
                "a rejoin without the stream reading a dsh rejoin is spawned under",
            ),
        },
    });
    states
}

/// Codex launches whose result capture is misbound (rebuild unit 13-fix-d,
/// R1), web search held or denied, cold and rejoined, each refused before
/// any command is compared: a capture into a suffixed placeholder, a
/// literal destination in the boundary, a placeholder in `--model` beside a
/// literal destination, a placeholder in the pins, a capture in the pins or
/// the plan's controls at a work seat, a gate fragment where the engine
/// chose no result path, a chosen path no fragment captures into, and two
/// captures.
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn capture_states() -> Vec<Generated> {
    use SandboxIntent::{ReadOnly, Unspecified, WorkspaceWrite};
    let refuse = |problem: &str| final_refusal("codex", problem);
    let mut states = Vec::new();
    for answer in ["held", "denied"] {
        let site = |class: SandboxIntent, local: &[&str], boundary: &[&str], output| {
            let mut sealed = codex_final(answer == "held", answer == "denied");
            sealed.expected.local.sandbox = class;
            sealed.sandbox = argv(local);
            sealed.boundary = argv(boundary);
            sealed.output = output;
            let filled = local
                .iter()
                .map(|part| part.replace("{result_path}", RESULT));
            sealed.authored = [sealed.pins.clone(), filled.collect()].concat();
            sealed
        };
        let gate = || site(ReadOnly, &CODEX_GATE, &[], Some(RESULT));
        let work = || site(WorkspaceWrite, &CODEX_WORK, &[], None);
        let cases = [
            (
                "suffixed",
                site(
                    ReadOnly,
                    &["--sandbox", "read-only", "-o", "{result_path}.other"],
                    &[],
                    Some(RESULT),
                ),
                foreign_capture("its local sandbox fragment"),
            ),
            (
                "literal",
                site(
                    Unspecified,
                    &[],
                    &["--sandbox", "read-only", "--output-last-message", RESULT],
                    Some(RESULT),
                ),
                foreign_capture("its boundary"),
            ),
            (
                "modelled",
                site(
                    ReadOnly,
                    &[
                        "--sandbox",
                        "read-only",
                        "--model",
                        "{result_path}",
                        "-o",
                        "/lit",
                    ],
                    &[],
                    Some(RESULT),
                ),
                foreign_capture("its local sandbox fragment"),
            ),
            (
                "pinned placeholder",
                Sealed {
                    pins: argv(&["--model", "{result_path}"]),
                    ..gate()
                },
                stray_placeholder("its adapter's pins"),
            ),
            (
                "pinned capture",
                Sealed {
                    pins: argv(&["--model", "gpt", "-o", "/outside/victim"]),
                    ..work()
                },
                foreign_capture("its adapter's pins"),
            ),
            (
                "native capture",
                {
                    let mut work = work();
                    work.controls
                        .argv
                        .splice(0..0, argv(&["-o", "/outside/victim"]));
                    work
                },
                foreign_capture("its plan's native controls"),
            ),
            (
                "unchosen",
                Sealed {
                    output: None,
                    ..gate()
                },
                refuse(
                    "is sealed with a fragment that captures into a result path the engine did \
                     not choose",
                ),
            ),
            (
                "uncaptured",
                Sealed {
                    output: Some(RESULT),
                    ..work()
                },
                refuse("is served with a result path none of its sealed fragments captures into"),
            ),
            (
                "twice",
                Sealed {
                    boundary: argv(&["--output-last-message", "{result_path}"]),
                    ..gate()
                },
                refuse("is sealed with more than one result capture, and a gate has exactly one"),
            ),
        ];
        for (what, sealed, check) in cases {
            for rejoin in [false, true] {
                states.push(Generated {
                    label: format!("codex, {answer}, capture {what}, rejoin {rejoin}"),
                    sealed: sealed.clone(),
                    serving: Serving {
                        session: rejoin.then_some(CODEX_THREAD),
                        ..Serving::default()
                    },
                    outcome: Outcome::Refused {
                        composer: None,
                        check: check.clone(),
                    },
                });
            }
        }
    }
    states
}

/// Every generated launch, each harness's.
fn generated() -> Vec<Generated> {
    [
        claude_states(),
        codex_states(),
        capture_states(),
        dsh_states(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Metamorphic property 1 (rebuild units 13-fix, 13-fix-b and 13-fix-c;
/// operator ruling 2 and design D6; R5): every generated sealed launch
/// checks exactly the complete command its own model writes out, or is
/// refused exactly as written out — the known-power floors, the exact
/// permission conflicts, typed hands without their transport and an
/// include list written twice by the composer's own refusal, a boxed Codex
/// rejoin and an unstreamed DSH rejoin by the rebuild's; since rebuild unit
/// 13-fix-d also incompatible limits, absent selection mappings and
/// misbound captures.
#[test]
fn every_generated_sealed_state_checks_or_refuses_exactly() {
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    for state in generated() {
        let harness = state.sealed.harness;
        let kind = match &state.outcome {
            Outcome::Checks(command) => {
                assert_eq!(
                    state.check(command.clone()).map(Checked::into_argv),
                    Ok(command.clone()),
                    "{}",
                    state.label
                );
                "checked"
            }
            Outcome::Refused { composer, check } => {
                if let Some(refusal) = composer {
                    assert_eq!(
                        state.sealed.composed().map(|_| ()),
                        Err(refusal.clone()),
                        "{}",
                        state.label
                    );
                }
                assert_eq!(
                    state.check(state.presented()),
                    Err(check.clone()),
                    "{}",
                    state.label
                );
                "refused"
            }
        };
        *tally.entry(format!("{harness}, {kind}")).or_default() += 1;
    }
    let expected: BTreeMap<String, usize> = [
        ("claude, checked", 482),
        ("claude, refused", 480),
        ("lanetally, checked", 498),
        ("lanetally, refused", 464),
        ("codex, checked", 22),
        ("codex, refused", 86),
        ("dsh, checked", 3),
        ("dsh, refused", 1),
    ]
    .into_iter()
    .map(|(kind, count)| (kind.to_string(), count))
    .collect();
    assert_eq!(tally, expected);
}

/// One node's value altered to another meaning, as its whole span of
/// tokens, and whether the altered value is still read (and departs) or
/// is refused as read into the capability table named; `None` for a
/// switch, which has no value to alter, and for the translated effort,
/// whose other levels the grammar bounds.
fn altered(node: &grammar::Node) -> Option<(Vec<String>, Option<&'static str>)> {
    let spelled = |value: String| {
        let mut tokens = vec![node.spelling.clone()];
        tokens.extend(node.values[..node.values.len() - 1].iter().cloned());
        tokens.push(value);
        tokens
    };
    let last = node.values.last()?;
    if node.joined {
        return None;
    }
    // A tool no generated launch names.
    if node.list().is_some() {
        return Some((
            spelled(match last.is_empty() {
                true => "Grep".to_string(),
                false => format!("{last},Grep"),
            }),
            None,
        ));
    }
    let value = match node.name() {
        "--sandbox" if last == "read-only" => "workspace-write".to_string(),
        "--sandbox" => "read-only".to_string(),
        "--permission-mode" => "bypassPermissions".to_string(),
        "--mcp-config" => "/x.json".to_string(),
        "--output-format" => return None,
        "--config" => {
            let (key, value) = last.split_once('=')?;
            let other = match key {
                "web_search" => {
                    return Some((spelled(format!("{key}=\"live\"")), Some("web_search")))
                }
                "sandbox_mode" if value.contains("read-only") => "\"workspace-write\"",
                "sandbox_mode" => "\"read-only\"",
                key if key.ends_with(".default_tools_approval_mode") => "\"prompt\"",
                key if key.ends_with(".command") => "\"/bin/other\"",
                key if key.ends_with(".args") => "[\"other\"]",
                _ => return None,
            };
            format!("{key}={other}")
        }
        // Every other value — a model, a workdir, a result path, a session —
        // is data, and another is another command.
        _ => format!("{last}x"),
    };
    Some((spelled(value), None))
}

/// A final command refused as read: an assignment at `at` into `table`
/// whose meaning is not established.
fn unestablished_assignment(harness: &str, at: usize, table: &str) -> Refusal {
    final_refusal(
        harness,
        &format!(
            "cannot be read: it carries '--config' (argument {at}) into the '{table}' \
             configuration in a spelling or with a value whose meaning is not established, so it \
             is read as neither ON nor OFF"
        ),
    )
}

/// The refusal a readable mutation earns before any departure where it
/// no longer delivers what its plan denies (rebuild unit 21-fix-a), read
/// from the mutated command alone: Codex's one measured OFF, and each
/// Claude or LaneTally tool outside the last include list and denied by no
/// bare name or server prefix.
fn undelivered(state: &Generated, command: &[String]) -> Option<Refusal> {
    let harness = state.sealed.harness;
    let controls = &state.sealed.controls;
    let leaves = |problem: String| Some(final_refusal(harness, &problem));
    if harness == "codex" {
        let off = command.iter().any(|part| part == "web_search=\"disabled\"");
        return match off || controls.denied.is_empty() {
            true => None,
            false => leaves(
                "leaves native capability 'web-search' on, which its plan denies by its \
                 measured OFF"
                    .into(),
            ),
        };
    }
    let parsed = grammar::parse_final(harness, &command[1..])?.ok()?;
    let lists = |kind: ListKind| -> Vec<Vec<&str>> {
        parsed
            .command
            .nodes
            .iter()
            .filter(|node| node.list() == Some(kind))
            .map(|node| {
                node.values
                    .iter()
                    .flat_map(|value| value.split(','))
                    .filter(|pattern| !pattern.is_empty())
                    .collect()
            })
            .collect()
    };
    let include = lists(ListKind::Include).pop();
    let deny: Vec<&str> = lists(ListKind::Deny).concat();
    let available = |tool: &str| {
        include.as_ref().is_none_or(|names| names.contains(&tool))
            && !deny.iter().any(|pattern| {
                !pattern.contains('(')
                    && (*pattern == tool
                        || (pattern.starts_with("mcp__")
                            && tool
                                .strip_prefix(pattern)
                                .is_some_and(|rest| rest.starts_with("__"))))
            })
    };
    let guarded = |capability: &str| -> Vec<&String> {
        controls
            .guards
            .iter()
            .filter(|guard| guard.capability == capability)
            .flat_map(|guard| &guard.tools)
            .collect()
    };
    let admitted: Vec<&String> = controls.admits.values().flatten().collect();
    for capability in &controls.held {
        if let Some(tool) = guarded(capability)
            .into_iter()
            .find(|tool| !admitted.contains(tool) && available(tool))
        {
            return leaves(format!(
                "leaves tool '{tool}' available, which its plan's holding of native capability \
                 '{capability}' does not admit"
            ));
        }
    }
    controls
        .denied
        .iter()
        .filter(|capability| !controls.held.contains(capability))
        .find_map(|capability| {
            let tool = guarded(capability)
                .into_iter()
                .find(|tool| available(tool))?;
            leaves(format!(
                "leaves tool '{tool}' available, which its plan denies as native capability \
                 '{capability}'"
            ))
        })
}

/// Every single mutation of one checked command, each beside the refusal
/// written out for it (rebuild units 13-fix, 13-fix-b and 13-fix-c, R4 and
/// R5), or, where it drops what its plan denies, the delivery refusal
/// [`undelivered`] writes out (rebuild unit 21-fix-a), or, where its own
/// state lacks or adds an effect, the refusal [`servers::unmatched`] writes out
/// (rebuild unit 21-fix-a, R1). The executable is
/// replaced. Every option — capability-bearing or
/// not, nothing dropped as inert — is dropped and altered; a list of several
/// is shrunk by one pattern and reordered; a list written `--flag value` is
/// respelled `--flag=value`; every two consecutive options are swapped; a
/// foreign effect is added last; the rejoined session is altered. A mutation
/// that reads refuses at the first argument it departs at, counted from the
/// executable; one that cannot be read refuses at its position. A DSH
/// command, which serves no composition, has its executable, prompt,
/// overlay and session altered, its prompt dropped and a positional added.
#[expect(
    clippy::too_many_lines,
    reason = "baseline 2026-09-29, decision 0065 slice one merged with main; split after #319"
)]
fn mutations(state: &Generated, expected: &[String]) -> Vec<(String, Vec<String>, Refusal)> {
    let harness = state.sealed.harness;
    let refuse = |problem: &str| final_refusal(harness, problem);
    let departing = |command: &[String]| {
        undelivered(state, command)
            .or_else(|| servers::unmatched(harness, expected, command))
            .unwrap_or_else(|| departs(harness, first_departure(command, expected)))
    };
    let mut out = Vec::new();
    let mut executable = expected.to_vec();
    executable[0] = "/usr/bin/other".into();
    out.push((
        "replace the executable".into(),
        executable,
        departs(harness, 0),
    ));
    let positional = |at: usize, cause: &str| {
        refuse(&format!(
            "cannot be read whole (argument {at}, {}: it {cause})",
            grammar::POSITIONAL_LABEL
        ))
    };
    if harness == "dsh" {
        let last = expected.len() - 1;
        let streamed = state.serving.stream.is_some();
        for (what, at) in [("alter the prompt", last), ("alter the overlay", 4)] {
            let mut command = expected.to_vec();
            command[at].push('x');
            out.push((what.into(), command, departs(harness, at)));
        }
        if let Some(at) = expected.iter().position(|part| part == "session-1") {
            let mut session = expected.to_vec();
            session[at].push('x');
            out.push(("alter the session".into(), session, departs(harness, at)));
        }
        let (at, dropped, added) = match streamed {
            true => (7, DSH_ENDING, DSH_ENDING),
            false => (5, DSH_UNPROMPTED, DSH_TAIL),
        };
        out.push((
            "drop the prompt".into(),
            expected[..last].to_vec(),
            positional(at, dropped),
        ));
        out.push((
            "add a positional".into(),
            [expected.to_vec(), argv(&["extra"])].concat(),
            positional(at, added),
        ));
        return out;
    }
    let parsed = grammar::parse_final(harness, &expected[1..])
        .expect("a modelled harness")
        .expect("the checked command parses");
    let nodes: Vec<&grammar::Node> = parsed.command.nodes.iter().collect();
    let span = |node: &grammar::Node| (node.at + 1, node.at + 1 + node.tokens);
    let spliced = |from: usize, to: usize, tokens: &[String]| {
        let mut command = expected.to_vec();
        command.splice(from..to, tokens.iter().cloned());
        command
    };
    for node in &nodes {
        let (from, to) = span(node);
        let name = node.name();
        let dropped = spliced(from, to, &[]);
        out.push((
            format!("drop {name} at {from}"),
            dropped.clone(),
            departing(&dropped),
        ));
        if let Some((tokens, unread)) = altered(node) {
            let command = spliced(from, to, &tokens);
            let refusal = match unread {
                Some(table) => unestablished_assignment(harness, from, table),
                None => departing(&command),
            };
            out.push((format!("alter {name} at {from}"), command, refusal));
        }
        if node.list().is_some() && !node.joined {
            let value = node.values.last().expect("a list has a value");
            let joined = spliced(from, to, &[format!("{}={value}", node.spelling)]);
            out.push((
                format!("respell {name} at {from}"),
                joined,
                departs(harness, from),
            ));
            let patterns: Vec<&str> = value.split(',').collect();
            if patterns.len() > 1 {
                let reversed: Vec<&str> = patterns.iter().rev().copied().collect();
                for (what, value) in [
                    ("shrink", patterns[..patterns.len() - 1].join(",")),
                    ("reorder", reversed.join(",")),
                ] {
                    let command = spliced(from, to, &[node.spelling.clone(), value]);
                    out.push((
                        format!("{what} {name} at {from}"),
                        command.clone(),
                        departing(&command),
                    ));
                }
            }
        }
    }
    // Every two consecutive options exchanged, whatever lies between them.
    for index in 1..nodes.len() {
        let ((a, b), (c, d)) = (span(nodes[index - 1]), span(nodes[index]));
        if expected[a..b] == expected[c..d] {
            continue;
        }
        let command = [
            &expected[..a],
            &expected[c..d],
            &expected[b..c],
            &expected[a..b],
            &expected[d..],
        ]
        .concat();
        out.push((
            format!(
                "swap {} and {} at {a}",
                nodes[index - 1].name(),
                nodes[index].name()
            ),
            command.clone(),
            departing(&command),
        ));
    }
    if let Some(at) = expected.iter().position(|part| part == CODEX_THREAD) {
        let command = spliced(at, at + 1, &argv(&["0199aaaa-bbbb-cccc-dddd-eeeeeeeeeeee"]));
        out.push(("alter the thread".into(), command, departs(harness, at)));
    }
    // A foreign effect added last, before a rejoin's ending.
    let tail = match state.serving.session {
        Some(_) => 2,
        None => 0,
    };
    let end = expected.len() - tail;
    // `None`: judged as every other readable mutation is, by its delivery,
    // its effects and then its departure at `end` (rebuild unit 21-fix-a).
    let lacks = |kind: ListKind| parsed.command.lists(kind).next().is_none();
    let rejoined = harness == "codex" && state.serving.session.is_some();
    let mut added: Vec<(Vec<&str>, Option<Refusal>)> = match harness {
        "codex" => vec![
            (vec!["--search"], None),
            (vec!["--full-auto"], None),
            (vec!["--add-dir", "/"], None),
            (vec!["--profile", "p"], None),
            (vec!["-c", "mcp_servers.x.command=\"y\""], None),
            (vec!["-c", "web_search=\"disabled\""], None),
            (
                vec!["--sandbox", "read-only"],
                Some(match rejoined {
                    true => refuse(&format!(
                        "cannot be read: it expresses the sandbox class a second time (argument \
                         {end})"
                    )),
                    false => refuse(&format!(
                        "cannot be read whole (argument {end}, '--sandbox': it {})",
                        repeats("--sandbox")
                    )),
                }),
            ),
            (
                vec!["-c", "sandbox_workspace_write.network_access=true"],
                Some(unestablished_assignment(
                    harness,
                    end,
                    "sandbox_workspace_write",
                )),
            ),
        ],
        _ => vec![
            (vec!["--add-dir", "/"], None),
            (vec!["--settings", "/s.json"], None),
            (vec!["--agents", "/a.json"], None),
            (vec!["--plugin-dir", "/p"], None),
            (
                vec!["--session-id", "session-2"],
                Some(refuse(&format!(
                    "cannot be read: it carries '--session-id' (argument {end}), a session \
                     selector other than a rejoin's"
                ))),
            ),
        ],
    };
    if harness != "codex" {
        for (kind, flag) in [
            (ListKind::Include, "--tools"),
            (ListKind::Allow, "--allowedTools"),
            (ListKind::Deny, "--disallowedTools"),
        ] {
            if lacks(kind) {
                added.push((vec![flag, "Glob"], None));
            }
        }
    }
    for (effect, refusal) in added {
        let command = spliced(end, end, &argv(&effect));
        let refusal = refusal.unwrap_or_else(|| departing(&command));
        out.push((format!("add {}", effect.join(" ")), command, refusal));
    }
    out
}

/// Metamorphic property 2 (rebuild units 13-fix, 13-fix-b and 13-fix-c;
/// operator ruling 2, design D6, R4 and R5): every single mutation of every
/// command property 1 checks — the executable replaced, an option dropped,
/// altered, respelled, shrunk, reordered or added, two consecutive options
/// swapped, the session, overlay or prompt changed — is refused by the final
/// check with exactly the refusal written out for it, never spawned.
#[test]
fn every_single_mutation_of_a_checked_command_refuses() {
    let mut tally: BTreeMap<&str, usize> = BTreeMap::new();
    let mut survivors = Vec::new();
    for state in generated() {
        let Outcome::Checks(expected) = &state.outcome else {
            continue;
        };
        for (what, command, refusal) in mutations(&state, expected) {
            *tally.entry(state.sealed.harness).or_default() += 1;
            let checked = state.check(command);
            if checked != Err(refusal.clone()) {
                survivors.push(format!(
                    "{}: {what}: {checked:?}, not {}",
                    state.label, refusal.cause
                ));
            }
        }
    }
    assert_eq!(survivors, Vec::<String>::new());
    assert_eq!(
        tally,
        BTreeMap::from([
            ("claude", 15243),
            ("codex", 557),
            ("dsh", 16),
            ("lanetally", 15649)
        ])
    );
}
