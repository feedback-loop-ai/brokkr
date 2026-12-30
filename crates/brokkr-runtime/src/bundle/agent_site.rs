use super::*;

/// One library charter a site was bound to, as its read holds it: the site
/// and agent a refusal names, the reference as written, the digest of the
/// buffer read and what the read holds. No layer's walk pins a library's
/// file, so before the bundle is sealed the read itself is checked to still
/// stand — its owner, every entry on its way and its bytes — as a layer's
/// charter is by that layer's seal (rebuild unit 18-fix-b return, F2).
pub(super) struct LibraryRead {
    pub(super) site: String,
    pub(super) agent: String,
    pub(super) reference: String,
    pub(super) digest: String,
    pub(super) bytes: u64,
    pub(super) held: Held,
}

impl LibraryRead {
    /// Refused, where the read no longer stands as it was read.
    pub(super) fn check(&self) -> Result<(), CompileError> {
        match self.held.intact(&self.digest, self.bytes) {
            true => Ok(()),
            false => Err(library_refusal(
                &self.site,
                &self.agent,
                &self.reference,
                "which the compile no longer holds as it was read: its library's directory, an \
                 entry on its way, or its bytes changed after the read that bound it",
            )),
        }
    }
}

/// The refusal of the charter `reference` the library's `agent` names for
/// the seat `site`, for the reason `clause`.
pub(super) fn library_refusal(
    site: &str,
    agent: &str,
    reference: &str,
    clause: &str,
) -> CompileError {
    CompileError::Invalid(format!(
        "seat '{site}': agent '{agent}' names charter {}, {clause}. What a seat is told must be \
         what the bundle's identity names, so it is refused (decision 0065 slice one, design D7)",
        bounded_reference(reference)
    ))
}

/// One resolved agent reference, ready to become an ordinary seat body.
pub(super) struct ResolvedSeat {
    pub(super) role_path: PathBuf,
    pub(super) command: Vec<String>,
    pub(super) candidates: Vec<Candidate>,
    pub(super) limits: Option<Limits>,
    pub(super) inputs: Option<Vec<String>>,
    pub(super) results: Option<Vec<String>>,
    /// Decision 0043: the agent's hands, when it declared them.
    pub(super) hands: Option<HandsSpec>,
}

pub(super) fn resolved_hands(seat: &ResolvedSeat) -> Option<HandsSpec> {
    seat.hands.clone()
}
/// Resolve `"agent": "<name>"` into an ordinary seat body, and record
/// the resolution under this invocation site.
pub(super) fn resolve_reference(
    compiler: &mut SiteCompiler<'_>,
    dir: &Path,
    what: &str,
    raw: &Value,
    secrets: &[String],
    site: SiteRole,
) -> Result<ResolvedSeat, CompileError> {
    let (boundary, engine) = (compiler.boundary, compiler.engine);
    // Decision 0065 slice one (design D5.2): the site's own typed `tools`
    // narrows a PRIVATE clone of the office before composition. Shape is
    // judged here, narrowing inside the resolver, and the effective value
    // is what the chain below is composed from.
    let requested = decode_site_tools(what, raw)?;
    let (name, report) = crew::bind::resolve_bound_report(compiler, what, raw, &requested)?;
    let SiteCompiler { agents, sites, .. } = compiler;
    let effective = report.agent.local();
    let access = report.agent.access;
    let at = ReferenceAt {
        engine,
        dir,
        what,
        raw,
        secrets,
        boundary,
        name: &name,
    };
    judge_mapped_hands(at, &report, agents, sites)?;
    let adapters = agents.adapters()?;
    let resolution = crate::agents::resolve_report(report, adapters)
        .map_err(|e| CompileError::Invalid(format!("seat '{what}': {e}")))?;
    refuse_member_declarations(what, &name, site, &resolution)?;
    let candidates = resolved_candidates(at, &resolution, adapters)?;
    site_facts(sites, what).record = Some(resolution.record.clone());
    let (pin, read) = bind_charter(
        what,
        &resolution,
        crate::container::hands_boundary(boundary),
    )?;
    site_facts(sites, what).charter = Some(pin);
    agents.reads.push(read);
    // The capability pass judges exactly the chain this site will run
    // (decision 0065): one outcome per candidate, never their union.
    site_facts(sites, what).chain = candidates.clone();
    // The effective local declaration, beside the site's other facts
    // (design D5.2): a checked value even where nothing was declared.
    site_facts(sites, what).local = Some(effective);
    // #896 round 2: the office's access travels with its hands.
    site_facts(sites, what).access = Some(access);
    Ok(ResolvedSeat {
        role_path: resolution.charter.clone(),
        command: candidates[0].argv.clone(),
        candidates,
        limits: resolution.limits,
        inputs: resolution.inputs.clone(),
        results: resolution.results.clone(),
        hands: resolution.hands.clone(),
    })
}

/// A panel member or sequence step has no `limits` or `inputs` of its own,
/// so an agent it references may declare neither.
fn refuse_member_declarations(
    what: &str,
    name: &str,
    site: SiteRole,
    resolution: &crate::agents::Resolution,
) -> Result<(), CompileError> {
    if site != SiteRole::Member {
        return Ok(());
    }
    for (key, present) in [
        ("limits", resolution.limits.is_some()),
        ("inputs", resolution.inputs.is_some()),
    ] {
        if present {
            return Err(CompileError::Invalid(format!(
                "seat '{what}' references agent '{name}', which declares \
                 '{key}'; a panel member or sequence step has no {key} of its \
                 own — the seat above it does — so the declaration could only \
                 be discarded silently"
            )));
        }
    }
    Ok(())
}

/// Rebuild unit 5c-fix-b (chief R1; operator ruling 1 of 2026-09-23): a
/// model or effort pin never carries a permission control. An adapter
/// whose `model_flag` or `effort_flag` spells one is refused as a
/// declaration, whichever model or effort it would pin, and every later
/// `template` contribution of the candidate's composition must be a model
/// or effort pin ([`brokkr_protocol::native_controls::pin_fault`]), so a
/// model or effort value cannot smuggle one either. The refusal names the
/// field and the control's canonical spelling, or the contribution's
/// position and a fixed cause, and never a token.
pub(super) fn refuse_permission_pins(
    what: &str,
    candidate: &crate::agents::Candidate,
    adapters: &crate::agents::Adapters,
) -> Result<(), CompileError> {
    use brokkr_protocol::native_controls::{permission_control, pin_fault};
    let provider = &candidate.provider;
    // A resolved candidate was composed from its provider's adapter, whose
    // driver template opens the composition (operator ruling of 2026-09-30,
    // unit 26c): the pins judged are the ones that adapter and that
    // composition carry.
    let pins = adapters.adapter(provider).into_iter().flat_map(|adapter| {
        [
            ("model_flag", &adapter.model_flag),
            ("effort_flag", &adapter.effort_flag),
        ]
    });
    for (field, flag) in pins {
        if let Some(control) = flag.as_deref().and_then(permission_control) {
            return Err(CompileError::Invalid(format!(
                "seat '{what}': the '{provider}' adapter declares its {field} as the \
                 permission control '{control}'; a model or effort pin names a model or an \
                 effort and never carries a permission mode, so the declaration is refused \
                 rather than composed (operator ruling 1 of 2026-09-23; rebuild unit \
                 5c-fix-b)"
            )));
        }
    }
    let segments = crate::engine::composed(candidate)
        .map_or(&[][..], |composition| composition.segments.as_slice());
    for (at, pin) in segments.iter().enumerate().skip(1) {
        if pin.origin != brokkr_protocol::native_controls::Origin::Template {
            continue;
        }
        // #1052 ask 2: the route overlay its adapter's route declares is a
        // template contribution that is neither a pin nor a permission
        // control. The composition emits exactly one `--patch` pair, and
        // the two-overlay refusal above guarantees no authored one stands
        // beside it, so the candidate's own argv names it.
        if is_declared_route_overlay(&pin.argv, candidate) {
            continue;
        }
        if let Some(fault) = pin_fault(&segments[0].argv, &pin.argv) {
            return Err(CompileError::Invalid(format!(
                "seat '{what}': the '{provider}' adapter's composition carries a template \
                 contribution (segment {}) behind its driver template that {fault}; only a model \
                 or effort pin may follow the driver template, and its tokens are not echoed \
                 because they can carry a value (operator ruling 1 of 2026-09-23; rebuild unit \
                 5c-fix-b)",
                at + 1
            )));
        }
    }
    Ok(())
}

/// Whether `argv` is the one `--patch` pair a composition carrying a
/// declared route overlay emitted (#1052 ask 2), which no pin/permission
/// check owns.
fn is_declared_route_overlay(argv: &[String], candidate: &crate::agents::Candidate) -> bool {
    candidate.route_overlay.is_some()
        && crate::agents::is_patch_pair(argv)
        && candidate.argv.windows(2).any(|pair| pair == argv)
}
