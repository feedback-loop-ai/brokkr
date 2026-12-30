use super::*;

/// Which contribution [`expressed_sandbox`] judges (design D5.6): bytes an
/// author or the selected hands fragment wrote, or the resolved native plan,
/// which alone may also write the exact key its measured denial uses. The
/// context selects that one allowance; it never skips a competing-control
/// check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Contribution {
    Written,
    Native,
}

/// The one `--sandbox` class an argv expresses under the codex grammar, or
/// `None` where it names none. Read through the public protocol grammar
/// rather than by token matching, so a joined, attached or aliased spelling
/// is the same option. Anything the grammar cannot place refuses — an
/// unreadable contribution is uncertainty, and uncertainty refuses typed
/// admission — naming its position and never its token. So does a COMPETING control beside the class (design D5.3,
/// made explicit by D5.5): a switch that lifts or replaces the sandbox
/// (`--full-auto`, `--dangerously-bypass-approvals-and-sandbox`), or a
/// configuration assignment into `sandbox_mode` or `sandbox_workspace_write`,
/// which is the same control through an opaque door, or `--add-dir`, which
/// adds a filesystem root the class would not reach (review return S1: a
/// control on the same reach, in the split or the `=` spelling, whatever
/// its value). So does an OPAQUE
/// contribution (review return F2): an option the grammar types as a load
/// (`--profile`) reads a whole configuration document the engine cannot
/// see into, and a configuration assignment outside the two tables the
/// shipped fragments are established to write — the hands transport under
/// `mcp_servers.brokkr` and the effort under `model_reasoning_effort` — is
/// unqualified; either could set the same control, so neither leaves a
/// class checkable. These are refused wherever they stand — the selected
/// fragment, the authored command or the resolved native plan — and never
/// reconciled by argument order or trusted for their provenance. So is the
/// root selector `--cd` in every spelling the grammar reads as it (`--cd
/// PATH`, `--cd=PATH`, `-C PATH`, `-CPATH`; unit 2-fix A1): whatever its
/// value — the current workspace included — it moves what the class is
/// measured from, and which of two selectors a harness honours is not
/// established, so it is refused rather than ordered. `whom` names the
/// requester: an agent's link (`seat 'x' link 1`), or an inline seat
/// (`seat 'x'`, rebuild unit 5d).
pub(super) fn expressed_sandbox(
    whom: &str,
    part: &str,
    argv: &[String],
    contribution: Contribution,
) -> Result<Option<String>, CompileError> {
    use brokkr_protocol::native_controls::grammar;
    /// The two codex switches whose effect on the sandbox is not a class.
    const SANDBOX_SWITCHES: [&str; 2] =
        ["--full-auto", "--dangerously-bypass-approvals-and-sandbox"];
    /// The two configuration tables that reach the same control.
    const SANDBOX_TABLES: [&str; 2] = ["sandbox_mode", "sandbox_workspace_write"];
    /// The option that widens the sandbox's reach by a root, whose value
    /// is authored bytes and is never echoed.
    const ADDED_ROOT: &str = "--add-dir";
    /// The option that selects the root itself, canonical for `-C`.
    const ROOT_SELECTOR: &str = "--cd";
    /// The configuration keys an existing fragment is ESTABLISHED to write
    /// (design D5.3): the boxed hands transport, as a table, and the
    /// effort assignment, exactly. Every other assignment is unqualified.
    const ESTABLISHED_TABLES: [&str; 1] = ["mcp_servers.brokkr"];
    const ESTABLISHED_KEYS: [&str; 1] = ["model_reasoning_effort"];
    /// The one further key a RESOLVED NATIVE plan is established to write
    /// (design D5.6): the measured web-search denial `-c`,
    /// `web_search="disabled"`, exactly this key — not a table, not a
    /// descendant, and never in written bytes.
    const NATIVE_KEY: &str = "web_search";
    let command = match grammar::parse("codex", argv).expect("the codex grammar is modelled") {
        Ok(command) => command,
        // The problem's rendering quotes its token, and an attached or
        // joined token carries its value (unit 2-fix review return S2): only
        // the position and the grammar's cause, which is built from fixed
        // text and canonical option names alone, are named.
        Err(problem) => {
            let (argument, cause) = (problem.at + 1, problem.cause);
            return Err(CompileError::Invalid(format!(
                "{whom} requests a typed 'tools.sandbox', but the {part} it \
                 would be judged against cannot be read: the 'codex' command grammar cannot place \
                 argument {argument}, whose token is not echoed because it can carry a value: it \
                 {cause} — refused (design D5.3)"
            )));
        }
    };
    let mut expressed = None;
    for node in &command.nodes {
        if node.name() == "--sandbox" {
            expressed = node.values.first().cloned();
        }
        if let Some(switch) = SANDBOX_SWITCHES.iter().find(|name| node.name() == **name) {
            return Err(CompileError::Invalid(format!(
                "{whom} requests a typed 'tools.sandbox', but the {part} \
                 carries `{switch}`, a switch that lifts or replaces the sandbox a `--sandbox` \
                 class would express, so no typed class can be checked against it — refused \
                 (design D5.3)"
            )));
        }
        if node.name() == ADDED_ROOT {
            return Err(CompileError::Invalid(format!(
                "{whom} requests a typed 'tools.sandbox', but the {part} \
                 carries `{ADDED_ROOT}`, which adds a filesystem root the `--sandbox` class \
                 would not reach, a competing control on the same reach that no typed class can \
                 be checked against — refused (design D5.3)"
            )));
        }
        if node.name() == ROOT_SELECTOR {
            return Err(CompileError::Invalid(format!(
                "{whom} requests a typed 'tools.sandbox', but the {part} \
                 carries `{ROOT_SELECTOR}`, which selects the root the `--sandbox` class is \
                 measured from, a competing root control that no typed class can be checked \
                 against whatever its value or position — refused (design D5.3)"
            )));
        }
        if node.spec.effect == grammar::Effect::Load {
            let option = node.name();
            return Err(CompileError::Invalid(format!(
                "{whom} requests a typed 'tools.sandbox', but the {part} \
                 carries `{option}`, which loads an opaque configuration document the engine \
                 cannot see into and that can set the same control, so no typed class can be \
                 checked against it — refused (design D5.3)"
            )));
        }
        if node.spec.effect == grammar::Effect::Config {
            if let Some(table) = SANDBOX_TABLES.iter().find(|table| {
                node.values
                    .iter()
                    .any(|value| grammar::config_under(&grammar::config_key(value), table))
            }) {
                // Only written bytes reach here: a resolved native plan's
                // every declared assignment passed the bounded reader at
                // adapter load, which admits no sandbox table (rebuild units
                // 11 and 12).
                return Err(CompileError::Invalid(format!(
                    "{whom} requests a typed 'tools.sandbox', but the {part} \
                     assigns '{table}' through the harness's configuration, a second door to the \
                     same control that no typed class can be checked against — refused (design \
                     D5.3)"
                )));
            }
            // An assignment outside the established keys is not echoed:
            // its key is authored bytes, and only its position is named. A
            // resolved native plan's assignments are all established ones
            // (rebuild units 11 and 12), so only written bytes reach here.
            let established = node.values.iter().all(|value| {
                let key = grammar::config_key(value);
                ESTABLISHED_TABLES
                    .iter()
                    .any(|table| grammar::config_under(&key, table))
                    || ESTABLISHED_KEYS.contains(&key.as_str())
                    || (contribution == Contribution::Native && key == NATIVE_KEY)
            });
            if !established {
                let at = node.at;
                return Err(CompileError::Invalid(format!(
                    "{whom} requests a typed 'tools.sandbox', but the {part} \
                     assigns configuration at argument {at} outside the keys an existing fragment \
                     is established to write (the hands transport under 'mcp_servers.brokkr' and \
                     the effort 'model_reasoning_effort'); an unqualified assignment could reach \
                     the same control, so no typed class can be checked against it — refused \
                     (design D5.3)"
                )));
            }
        }
    }
    Ok(expressed)
}

/// The one class design D5.3's table admits on a serving path, keyed on
/// the path alone — the boundary and the seat's class — and never on
/// adapter data (review return F1): a box and a harness gate hold
/// read-only, harness work holds workspace-write. The selected fragment
/// is the path's REPRESENTATION and must express this class exactly; it
/// is not an authority, so an adapter whose fragment expresses a wider
/// class does not widen the table.
pub(super) fn admitted_sandbox(
    boundary: Boundary,
    seat_class: SeatClass,
) -> (Sandbox, &'static str) {
    if boundary.is_boxed() {
        (Sandbox::ReadOnly, "a boxed site")
    } else {
        match seat_class {
            SeatClass::Gate => (Sandbox::ReadOnly, "a harness gate"),
            SeatClass::Work => (Sandbox::WorkspaceWrite, "a harness work seat"),
        }
    }
}

/// The fragment the engine selects for one link on its serving path, named
/// for a refusal: `hands.workspace` under a box, the `hands.harness` member
/// the class selects under `harness`, an absent member read as empty. Under
/// `open` no engine fragment expresses a class, so there is none.
pub(super) fn sandbox_fragment<'c>(
    boundary: Boundary,
    seat_class: SeatClass,
    adapter: &'c Adapter,
    candidate: &'c Candidate,
) -> Option<(&'static str, &'c [String])> {
    if boundary.is_boxed() {
        Some(("`hands.workspace` fragment", &candidate.hands_fragment))
    } else if boundary == Boundary::Harness {
        Some(match seat_class {
            SeatClass::Gate => (
                "`hands.harness.gate` fragment",
                adapter.harness.gate.as_deref().unwrap_or(&[]),
            ),
            SeatClass::Work => (
                "`hands.harness.work` fragment",
                adapter.harness.work.as_deref().unwrap_or(&[]),
            ),
        })
    } else {
        None
    }
}

/// Design D5.3: a typed `tools.sandbox` is admitted only where an EXISTING
/// engine fragment already expresses exactly that class, and refused
/// everywhere else — never dropped, clamped or called narrower. Runs after
/// every standing refusal of the site (the hands law, the gate tier, the
/// judges list, the egress bar), so those keep their precedence. The
/// admitted shapes are actual codex dispatch with hands: `hands.workspace`
/// under a boxed boundary, `hands.harness.gate` for a gate and
/// `hands.harness.work` for a work seat under `harness`. Every link of the
/// chain is judged, so a later candidate cannot hide behind the primary.
pub(super) fn admit_local_sandbox(
    what: &str,
    raw: &Value,
    candidates: &[Candidate],
    law: SiteLaw<'_>,
    agents: &mut Opened<'_>,
    sites: &BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    let Some(requested) = sites
        .get(what)
        .and_then(|facts| facts.local.as_ref())
        .and_then(|local| local.sandbox)
    else {
        return Ok(());
    };
    // Rebuild unit 5d: an inline Codex seat's class was judged and lowered
    // where it was recorded (`lower_inline_sandbox`), onto the engine's own
    // control; the standing refusals above have had their say. No inline
    // site records a class any other way: `record_inline_tools` lowers it
    // or refuses the site (operator ruling of 2026-09-30, unit 26c), so no
    // guard on the lowering stands here, where the exact-coverage gate would
    // count it unreachable. The removal control is
    // `an_inline_site_records_a_checked_empty_declaration_and_refuses_each_nonempty_field`,
    // and a class recorded without its lowering still refuses at dispatch
    // (`the_dispatch_door_admits_only_the_record_sealed_for_its_spawn`).
    if candidates.is_empty() {
        return Ok(());
    }
    let class = requested.name();
    let boundary = law.boundary;
    if law.agent_hands.is_none() {
        return Err(CompileError::Invalid(format!(
            "seat '{what}' requests 'tools.sandbox' '{class}' without hands; no engine path \
             expresses a sandbox class for a site without hands, so the class would be recorded \
             and not delivered — refused under the `{boundary}` boundary until decision 0065 \
             slice one's lowering proves it (design D5.3)"
        )));
    }
    let seat_class = parse_class(what, raw)?;
    let adapters = agents.adapters()?;
    let ask = SandboxAsk {
        what,
        requested,
        boundary,
        seat_class,
    };
    for (index, candidate) in candidates.iter().enumerate() {
        judge_sandbox_link(&ask, index + 1, candidate, adapters)?;
    }
    Ok(())
}

/// Design D5.6 (unit 2-fix S1): the RESOLVED native plan of every link is
/// the third contribution a typed class is judged beside. It exists only
/// after resolution, so this runs where the plans are sealed and before
/// their notices and facts are published, after [`admit_local_sandbox`]
/// has already admitted the matching hands fragment. The whole argv each
/// plan resolved to — the selected ON or OFF and any substituted
/// restriction transport — is read once through the same typed decoder the
/// driver reads it with, and judged by the same guard: no disposition label
/// or engine provenance exempts it, and a valid denial beside a competing
/// control does not end the scan. Only the selected hands fragment
/// represents the class, so any native `--sandbox`, matching or not,
/// competes. An inline Codex seat's plan is judged with its whole launch by
/// [`admit_inline_launch`] instead.
pub(super) fn managed_outcome_controls(
    outcome: &crate::capabilities::Outcome,
) -> Result<brokkr_protocol::native_controls::Controls, CompileError> {
    Ok(
        brokkr_protocol::native_controls::managed(&json!({"native_controls": outcome.controls()}))
            .map_err(|refusal| CompileError::Invalid(refusal.to_string()))?
            .expect("the plan is read from under its own key"),
    )
}

pub(super) fn admit_native_sandbox(
    what: &str,
    requested: Sandbox,
    site: &crate::capabilities::SiteCapabilities,
) -> Result<(), CompileError> {
    let class = requested.name();
    for (index, outcome) in site.outcomes.iter().enumerate() {
        let link = index + 1;
        let whom = format!("seat '{what}' link {link}");
        let provider = &outcome.provider;
        let plan = managed_outcome_controls(outcome)?;
        let part = "resolved native control argv";
        if expressed_sandbox(&whom, part, &plan.argv, Contribution::Native)?.is_some() {
            return Err(CompileError::Invalid(format!(
                "{whom} requests 'tools.sandbox' '{class}', but the {part} of provider \
                 '{provider}' carries `--sandbox`, a second sandbox control beside the selected \
                 hands fragment; only that fragment represents a typed class, so even a matching \
                 native class competes — refused (design D5.3)"
            )));
        }
    }
    Ok(())
}

/// Rebuild unit 5d-fix-b (chief F1 and F2; design D5.3): the admission of an
/// inline Codex seat's whole launch over its compiled plan — the authored
/// command, the recorded template, the engine's `local` fragment and each
/// resolved native plan, in the order dispatch composes them — by
/// [`grammar::judge_inline_codex_launch`], the same judgment the dispatch
/// door runs (rebuild unit 5d-fix-c1). The capture follows the admitted
/// class: a `read-only` class is a gate's and captures into the
/// engine-owned result path. The seat is named bounded ([`bounded_site`]).
pub(super) fn admit_inline_launch(
    what: &str,
    parts: &[String],
    facts: &SiteFacts,
    site: &crate::capabilities::SiteCapabilities,
) -> Result<(), CompileError> {
    use brokkr_protocol::native_controls::grammar;
    let Some(lowered) = &facts.inline_sandbox else {
        return Ok(());
    };
    let capture = (lowered.class == Sandbox::ReadOnly).then_some(RESULT_PATH);
    for outcome in &site.outcomes {
        let plan = managed_outcome_controls(outcome)?;
        let segments: Vec<Segment> = std::iter::once(Segment::new(
            Origin::Authored,
            brokkr_protocol::native_controls::harness_arguments(parts),
        ))
        .chain(facts.inline_template.clone())
        .chain([
            lowered.segment.clone(),
            Segment::new(Origin::Native, &plan.argv),
        ])
        .collect();
        // Compile has no run, so it hands no run's paths: every profile refuses (U9c2).
        grammar::judge_inline_codex_launch(lowered.class.intent(), &segments, capture, None)
            .map_err(|cause| {
                CompileError::Invalid(format!(
                    "seat {} declares 'tools.sandbox' '{}', but {} (operator ruling of \
                     2026-09-25; rebuild unit 5d-fix-b; design D5.3)",
                    bounded_site(what),
                    lowered.class.name(),
                    inline_codex_refusal(what, &cause)
                ))
            })?;
    }
    Ok(())
}
