use super::*;

/// Decode one site's typed `tools` (decision 0065 slice one, design D5.2)
/// through the agents' strict decoder, naming the site as every other
/// refusal of it does. A site that writes no `tools` requests nothing.
pub(super) fn decode_site_tools(
    what: &str,
    raw: &Value,
) -> Result<crate::agents::LocalTools, CompileError> {
    match raw.as_object() {
        Some(site) => crate::agents::decode_local_tools(&format!("seat '{what}'"), site)
            .map_err(CompileError::Invalid),
        None => Ok(crate::agents::LocalTools::unspecified()),
    }
}

/// Decode, judge and record the typed local declaration of a site whose
/// command no office composes — an inline driver site or a dialect-generated
/// check (design D5.3), whose command is `command`. Decoding is not runnable
/// admission. A typed allow at an inline Claude or LaneTally site is lowered
/// onto its adapter's tool permissions by unit 3's own lowering (rebuild
/// unit 5b), and recorded for the engine to append as its `local` segment;
/// every other nonempty field is kept exactly and refused rather than
/// recorded beside an unchanged command. An unspecified declaration is
/// recorded as a checked value, distinct from a site never visited.
///
/// Rebuild unit 5d (operator ruling of 2026-09-25): a typed sandbox at a
/// seat — `seat`, a site whose own `class` rules it, never a panel member,
/// sequence step or select case — whose command dispatches the codex
/// driver is lowered by [`lower_inline_sandbox`]; everywhere else it keeps
/// its refusal.
pub(super) fn record_inline_tools(
    expand: (&Executable, &Path),
    what: &str,
    raw: &Value,
    seat: bool,
    command: &[String],
    adapters: Option<&crate::agents::Adapters>,
    sites: &mut BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    let local = decode_site_tools(what, raw)?;
    let lowered = match &local.allow {
        Some(allow) => Some(lower_inline_allow(what, raw, command, allow, adapters)?),
        None => None,
    };
    let sandboxed = match local.sandbox {
        Some(class) if seat && dispatch_driver(command).as_deref() == Some("codex") => {
            Some(lower_inline_sandbox(what, raw, command, class, adapters)?)
        }
        Some(_) => {
            return Err(CompileError::Invalid(format!(
                "seat '{what}' declares 'tools.sandbox' on a site whose command no office \
                 composes; the engine does not yet lower a typed local sandbox into an authored \
                 command, so the restriction would be recorded and not delivered — it is kept \
                 exactly and refused rather than run unrestricted, until decision 0065 slice \
                 one's lowering and origin transport prove its delivery (design D5.3); an \
                 authored flag cannot stand in for it"
            )))
        }
        None => None,
    };
    record_judged_tools(expand, what, local, lowered, sandboxed, sites);
    Ok(())
}

/// Record a site's judged local declaration and what it lowered to: the
/// half of [`record_inline_tools`] that refuses nothing. The generated
/// dialect validator declares no `tools`, so it records the unspecified
/// declaration here directly (operator ruling of 2026-09-30, unit 26c).
pub(super) fn record_judged_tools(
    (engine, dir): (&Executable, &Path),
    what: &str,
    local: crate::agents::LocalTools,
    lowered: Option<InlineAllow>,
    sandboxed: Option<InlineClass>,
    sites: &mut BTreeMap<String, SiteFacts>,
) {
    let facts = site_facts(sites, what);
    facts.local = Some(local);
    // Expanded as an agent's composition is, segment by segment, so the
    // engine's contribution names this machine's paths as the command does.
    let expanded = |segment: Segment| Segment {
        origin: segment.origin,
        argv: expand_command(engine, dir, &segment.argv),
    };
    // A seat's allow and its sandbox never both lower: the one lowers only
    // for claude and lanetally, the other only for codex. Whichever did
    // brings its adapter's template (rebuild unit 5d reuses 5c's).
    let (lowered, allow_template, permissions) = lowered
        .map_or((None, None, None), |(lowered, template, permissions)| {
            (Some(lowered), template, permissions)
        });
    let (sandboxed, sandbox_template, declared) = sandboxed.map_or(
        (None, None, Vec::new()),
        |(sandboxed, template, declared)| (Some(sandboxed), template, declared),
    );
    // Rebuild unit 14a1: the dialect the lowering read, recorded before
    // anything is expanded — the class's fragment as the adapter declares
    // it, carried beside and never read back from the segment emitted.
    facts.inline_dialect = Some(crate::agents::DeclaredDialect {
        permissions,
        sandbox: declared,
        ..Default::default()
    });
    let template = allow_template.or(sandbox_template);
    // Rebuild unit 5c-fix: the declaration is recorded as its own typed
    // fact, beside and never read back from the segment to be emitted.
    let lowers = lowered.is_some() || sandboxed.is_some();
    facts.declared_template = lowers.then(|| match &template {
        Some(declared) => {
            TemplateExpectation::Declared(expand_command(engine, dir, &declared.argv))
        }
        None => TemplateExpectation::None,
    });
    facts.inline_local = lowered.map(|lowered| crate::agents::LocalLowering {
        segment: expanded(lowered.segment),
        limits: lowered.limits,
    });
    facts.inline_sandbox = sandboxed.map(|sandboxed| InlineSandbox {
        segment: expanded(sandboxed.segment),
        ..sandboxed
    });
    facts.inline_template = template.map(expanded);
}

/// Rebuild unit 5d (operator ruling of 2026-09-25, "narrow"; design D5.3):
/// the one inline shape whose typed sandbox the engine delivers — a seat
/// whose command dispatches the codex driver, with no hands and no
/// capability-bearing option of its author's. A work seat is admitted
/// exactly `workspace-write` and a gate exactly `read-only`; the class is
/// then expressed by the fragment the adapter declares for that class of
/// seat (`hands.harness.work` or `hands.harness.gate`), which must express
/// exactly it, judged by the same reading [`admit_local_sandbox`] judges an
/// agent's fragment with. The gate fragment opens the adapter's declared
/// result door. Beside it comes the adapter's permission template, as unit
/// 5c places it, or `None` where the adapter declares none, and the
/// fragment as the adapter declares it (rebuild unit 14a1).
pub(super) fn lower_inline_sandbox(
    what: &str,
    raw: &Value,
    command: &[String],
    class: Sandbox,
    adapters: Option<&crate::agents::Adapters>,
) -> Result<InlineClass, CompileError> {
    let requested = class.name();
    let refuse = |cause: String| {
        CompileError::Invalid(format!(
            "seat '{what}' declares 'tools.sandbox' '{requested}' {cause}"
        ))
    };
    if raw.get("hands").is_some() {
        return Err(refuse(
            "beside the site's own hands; hands replace the harness's tools, so an inline \
             sandbox would stand beside the box's restriction rather than express it — it is \
             kept exactly and refused (decision 0065 slice one, design D5.3)"
                .to_string(),
        ));
    }
    let seat_class = parse_class(what, raw)?;
    let (admitted, site_kind) = match seat_class {
        SeatClass::Gate => (Sandbox::ReadOnly, "an inline Codex gate"),
        SeatClass::Work => (Sandbox::WorkspaceWrite, "an inline Codex work seat"),
    };
    if class != admitted {
        let admitted = admitted.name();
        return Err(refuse(format!(
            "at {site_kind}, where only '{admitted}' is admitted: a gate changes no files, so it \
             runs read-only and delivers its result through the last-message door, a work seat \
             runs workspace-write, and danger-full-access is admitted nowhere (operator ruling of \
             2026-09-25, inline Codex sandbox classes are narrowed; design D5.3)"
        )));
    }
    refuse_authored_sandbox(command, &refuse)?;
    let adapter = adapters
        .map(|adapters| inline_adapter(what, "codex", adapters))
        .transpose()?
        .flatten()
        .ok_or_else(|| {
            refuse(
                "for driver 'codex', which no loaded adapter declares; with no sandbox control \
                 the class cannot be expressed, so it is refused rather than run unrestricted \
                 (decision 0065 slice one, design D5.3)"
                    .to_string(),
            )
        })?;
    let (part, fragment, door) = inline_codex_fragment(adapter, seat_class, &refuse)?;
    let fragment = fragment.unwrap_or(&[]);
    let whom = format!("seat '{what}'");
    match expressed_sandbox(&whom, part, fragment, Contribution::Written)? {
        Some(found) if found == requested => {}
        _ => {
            return Err(refuse(format!(
                "at {site_kind}, but the codex adapter's {part} does not express exactly that \
                 class; a missing or different fragment is not a representation, and a fragment \
                 is neither called narrower nor clamped — refused (design D5.3)"
            )))
        }
    }
    let template = crate::agents::template_segment(adapter);
    let sandboxed = InlineSandbox {
        class,
        segment: Segment::new(Origin::Local, fragment),
        door,
    };
    // The whole launch, native plan included, is judged once the plan is
    // resolved ([`admit_inline_launch`]; rebuild unit 5d-fix-b).
    Ok((sandboxed, template, fragment.to_vec()))
}

/// What [`lower_inline_sandbox`] lowered: the class, the adapter's template
/// and the fragment the class lowered onto, as the adapter declares it.
type InlineClass = (InlineSandbox, Option<Segment>, Vec<String>);

/// What an option an author wrote beside a typed inline Codex sandbox is
/// (rebuild unit 5d; operator ruling 1 of 2026-09-23), or `None` for one
/// that bears no capability. Judged on the parsed node under the codex
/// grammar, so every spelling of an option is judged at once, and its value
/// is never echoed: the grammar's own capability classification (a list,
/// a load, a catalogue control — `--sandbox` itself among them — or a
/// configuration assignment into a capability table or with no bounded
/// meaning), and beside it the two inert-typed options whose value the
/// engine's control owns: the root the class is measured from and the
/// file the gate's result door writes.
pub(super) fn authored_sandbox_control(
    node: &brokkr_protocol::native_controls::grammar::Node,
) -> Option<&'static str> {
    Some(match node.name() {
        "--sandbox" => "a sandbox class, which the typed declaration alone supplies",
        "--cd" => "a root selector, which moves the root the sandbox class is measured from",
        "--output-last-message" => {
            "a result capture, which the engine's gate control owns as the last-message door"
        }
        _ => match node.bears_capability() {
            Ok(false) => return None,
            Ok(true) => "which bears a capability the realm grants and the engine composes",
            Err(_) => "a configuration assignment with no bounded meaning",
        },
    })
}

/// The placeholder an adapter's gate fragment captures into, which the
/// engine fills with the result path it owns at dispatch.
pub const RESULT_PATH: &str = "{result_path}";

/// A refusal of an inline Codex launch as admission and the dispatch door
/// both word it (rebuild unit 5d-fix-c1, chief F4 of run
/// `0065-rebuild-unit-5d-fix-b-see-t-8067eebc`): the seat in the one
/// bounded representation, [`bounded_site`], beside the value-free cause of
/// [`judge_inline_codex_launch`], the judgment both boundaries call.
///
/// [`judge_inline_codex_launch`]: brokkr_protocol::native_controls::grammar::judge_inline_codex_launch
pub(crate) fn inline_codex_refusal(site: &str, cause: &impl std::fmt::Display) -> String {
    crate::engine::launch_refusal::inline_codex_named(&bounded_site(site), cause)
}

/// Rebuild unit 5b (design D5.3, D5.7): the one inline shape whose typed
/// allow the engine delivers — a command that dispatches the claude or
/// lanetally driver, with no hands and no capability-bearing option of its
/// author's (rebuild unit 5b-fix), whose adapter maps every name. The list
/// is lowered by the same function that lowers an agent's, and every other
/// shape refuses with its own cause. Beside it comes the adapter's declared
/// permission template, which the engine emits here as it does for an
/// agent (rebuild unit 5c), or `None` where the adapter declares none, and
/// the permission flag the list lowered onto (rebuild unit 14a1).
fn lower_inline_allow(
    what: &str,
    raw: &Value,
    command: &[String],
    allow: &[String],
    adapters: Option<&crate::agents::Adapters>,
) -> Result<InlineAllow, CompileError> {
    let refuse = |cause: String| {
        CompileError::Invalid(format!("seat '{what}' declares 'tools.allow' {cause}"))
    };
    let driver = match dispatch_driver(command) {
        Some(kind) if kind == "claude" || kind == "lanetally" => kind,
        other => {
            let dispatches = match other {
                Some(kind) => format!("dispatches the '{kind}' driver"),
                None => "dispatches no built-in driver".to_string(),
            };
            return Err(refuse(format!(
                "on an inline site whose command {dispatches}; the engine lowers a typed local \
                 allow into an inline command only for the claude and lanetally drivers, whose \
                 adapters map it onto their tool permissions, so here the restriction would be \
                 recorded and not delivered — it is kept exactly and refused rather than run \
                 unrestricted (decision 0065 slice one, design D5.3); an authored flag cannot \
                 stand in for it"
            )));
        }
    };
    if raw.get("hands").is_some() {
        return Err(refuse(
            "beside the site's own hands; hands replace the harness's tools, so a direct local \
             list at an inline site would stand beside the box's restriction rather than express \
             it — it is kept exactly and refused (decision 0065 slice one, design D5.3)"
                .to_string(),
        ));
    }
    // Operator ruling 1 of 2026-09-23: the engine composes the typed list
    // as its own contribution, and nothing it composes is merged with or
    // ordered against a capability control of the author's, read under the
    // harness's own grammar.
    let grammar = brokkr_protocol::native_controls::grammar::grammar(&driver)
        .expect("the claude and lanetally grammars are modelled");
    let authored = grammar
        .parse(brokkr_protocol::native_controls::harness_arguments(command))
        .map_err(|problem| {
            // The problem's rendering quotes its token, and a joined or
            // misplaced token carries its value (rebuild unit 5b-fix2, S2):
            // only the position, a bounded label and the grammar's cause,
            // built from fixed text and canonical option names, are named.
            refuse(format!(
                "while its authored command cannot be read: the '{}' command grammar cannot \
                 place argument {} ({}), whose token is not echoed because it can carry a value: \
                 it {}. A control nobody can read is a control nobody can rule on, so it is \
                 refused rather than passed through (decision 0066 ruling 6; operator ruling 1 \
                 of 2026-09-23)",
                grammar.harness,
                problem.at + 1,
                unplaced_label(grammar, &problem.token),
                problem.cause
            ))
        })?;
    refuse_authored_control(&authored, authored_capability_control, "list", &refuse)?;
    let adapter = adapters
        .map(|adapters| inline_adapter(what, &driver, adapters))
        .transpose()?
        .flatten()
        .ok_or_else(|| {
            refuse(format!(
                "for driver '{driver}', which no loaded adapter declares; with no tool permission \
                 mapping the restriction cannot be expressed, so it is refused rather than run \
                 unrestricted (decision 0065 slice one, design D5.3)"
            ))
        })?;
    let lowered = crate::agents::lower_allow(adapter, allow, "site")
        .map_err(|cause| CompileError::Invalid(format!("seat '{what}': {cause}")))?;
    let template = crate::agents::template_segment(adapter);
    Ok((
        lowered,
        template,
        crate::agents::declared_permissions(adapter),
    ))
}

/// What [`lower_inline_allow`] lowered: the list, the adapter's template
/// and the permission flag the list lowered onto.
type InlineAllow = (
    crate::agents::LocalLowering,
    Option<Segment>,
    Option<brokkr_protocol::native_controls::ListFlag>,
);

/// Operator ruling 1 of 2026-09-23: the first option of an inline site's
/// authored command that `control` names, beside the typed list or class
/// the engine composes, refuses the site; `typed` says which it is. The
/// one wording of [`lower_inline_allow`] and of an inline Codex sandbox's
/// reading (#288, slice I).
pub(super) fn refuse_authored_control(
    authored: &brokkr_protocol::native_controls::grammar::Command,
    control: fn(&brokkr_protocol::native_controls::grammar::Node) -> Option<&'static str>,
    typed: &str,
    refuse: &impl Fn(String) -> CompileError,
) -> Result<(), CompileError> {
    if let Some((node, kind)) = authored
        .nodes
        .iter()
        .find_map(|node| control(node).map(|kind| (node, kind)))
    {
        return Err(refuse(format!(
            "while its authored command carries '{}' (argument {}), {kind}; the engine composes \
             the typed {typed} as its own contribution and a recipe authors no capability-bearing \
             option beside it, so the site is refused rather than reconciled (operator ruling 1 \
             of 2026-09-23; decision 0065 slice one, design D5.3)",
            node.name(),
            node.at + 1
        )));
    }
    Ok(())
}

/// What a capability-bearing option an author wrote at an inline typed
/// site is (operator ruling 1 of 2026-09-23; rebuild units 5b-fix and
/// 5b-fix2), or `None` for an option that bears no capability. Judged on
/// the parsed node, so every spelling of one option — split, `=`-joined,
/// an alias, repeated or variadic — is judged at once, and its value is
/// never echoed and, but for an effort's, never read: a permission mode is
/// refused whichever mode it names. Web
/// and search reach Claude only as tool names, which ride a list; an
/// option the grammar does not model never parses. The whole sweep of the
/// Claude/LaneTally grammar, with the options judged inert and why, is
/// recorded in evidence.md ("Unit 5b-fix2").
///
/// An effort is the one option whose VALUE decides it (rebuild unit
/// 5b-fix3, R2): the CLI reference's `ultracode` requests `xhigh` with
/// workflows turned on, so only the reference's plain levels stand, by this
/// fixed classification and never by an adapter's declaration — adding a
/// name to adapter data does not make its meaning inert — and the refusal
/// names the fixed levels, never the value or the adapter's list (R1).
fn authored_capability_control(
    node: &brokkr_protocol::native_controls::grammar::Node,
) -> Option<&'static str> {
    use brokkr_protocol::native_controls::grammar::Effect;
    /// The effort values the CLI reference gives as a level and nothing
    /// more (https://code.claude.com/docs/en/cli-reference, `--effort`).
    const PLAIN_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
    Some(match (node.spec.effect, node.name()) {
        (Effect::List(_), _) => "a tool list",
        (Effect::Load | Effect::Config, _) => {
            "which loads or configures a server, a plugin or a settings document"
        }
        (Effect::Session, _) => {
            "a session selector, and a rejoined session restores its saved working directory"
        }
        (_, "--permission-mode") => "a permission mode",
        (_, "--strict-mcp-config") => "an MCP configuration control",
        (_, "--add-dir") => "an additional directory, which grants file access",
        (_, "--bg") => {
            "a background session, which runs under a supervisor the engine does not launch"
        }
        (_, "--input-format") => {
            "an input format, whose streamed input can carry control messages the engine does not \
             compose"
        }
        (_, "--effort")
            if !node
                .values
                .iter()
                .all(|value| PLAIN_EFFORTS.iter().any(|plain| plain == value)) =>
        {
            "an effort other than the reference's plain levels (low, medium, high, xhigh, max), \
             which can turn on more than effort"
        }
        _ => return None,
    })
}

/// A bounded, value-free label for the token a grammar could not place
/// (rebuild unit 5b-fix2, S2): the modelled option it names, read before
/// any `=` and named by its canonical spelling whichever alias was written
/// (rebuild unit 5b-fix3, R3), or what kind of token it is. An unmodelled
/// name is authored text of any length, so it is never echoed either.
pub(super) fn unplaced_label(
    grammar: &brokkr_protocol::native_controls::grammar::Grammar,
    token: &str,
) -> String {
    if !token.starts_with('-') || token == "-" {
        return "a bare word".to_string();
    }
    let name = token.split_once('=').map_or(token, |(name, _)| name);
    grammar
        .options
        .iter()
        .find(|spec| spec.canonical == name || spec.aliases.contains(&name))
        .map_or_else(
            || format!("an option the '{}' grammar does not model", grammar.harness),
            |spec| format!("'{}'", spec.canonical),
        )
}
