//! The steps of [`resolve_reference`](super::resolve_reference) (#288,
//! slice H): the agent's name, the hands law on a mapped chain before its
//! capability gaps resolve, the resolved chain as the site's candidates,
//! and the charter the site will be told, bound to its library's read.
//! `resolve_reference` reads as their sequence.

use std::collections::BTreeMap;
use std::path::Path;

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::realms::Boundary;
use serde_json::Value;

use super::opened::Opened;
use super::{
    enforce_model_policy, expand_command, expand_lowering, library_refusal, lint_secret_refs,
    missing_clause, owned_input, refuse_permission_pins, CharterOwner, CharterPin, CompileError,
    InputFault, LibraryRead, SiteFacts, SiteLaw,
};
use crate::agents::{Adapter, Adapters, Candidate, Report, Resolution};
use crate::argv::{
    check_argv_dispatch, check_dispatch_kind, hands_placeholder_in_kind, Dispatch, DispatchKind,
    Executable,
};

/// One agent reference as its site wrote it: the engine executable and the
/// directory of the layer that declared the site, which its `{brokkr}` and
/// `./` tokens expand to, the site and its declaration, the secrets it
/// binds, the boundary the bundle compiles under, and the agent it names.
#[derive(Clone, Copy)]
pub(super) struct ReferenceAt<'s> {
    pub(super) engine: &'s Executable,
    pub(super) dir: &'s Path,
    pub(super) what: &'s str,
    pub(super) raw: &'s Value,
    pub(super) secrets: &'s [String],
    pub(super) boundary: Boundary,
    pub(super) name: &'s str,
}

/// The site's `agent`: a non-empty string.
pub(super) fn agent_name<'v>(what: &str, raw: &'v Value) -> Result<&'v str, CompileError> {
    raw.get("agent")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            CompileError::Invalid(format!("seat '{what}' agent must be a non-empty string"))
        })
}

/// The hands law and the route policy on the reported chain, where the
/// agent declares hands and every entry is mapped.
pub(super) fn judge_mapped_hands(
    at: ReferenceAt<'_>,
    report: &Report,
    agents: &mut Opened<'_>,
    sites: &mut BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    let ReferenceAt {
        dir,
        what,
        raw,
        secrets,
        boundary,
        name,
        ..
    } = at;
    check_report_dispatch(what, report, agents.adapters()?)?;
    // D33: judge every mapped hands link before resolving capability gaps.
    // In particular dsh/LaneTally earn the tier refusal under namespace,
    // and the missing harness.gate refusal under harness. An unmapped
    // chain still receives the resolver's precise unmapped-model error.
    if report.agent.hands.is_some() && report.entries.iter().all(|entry| entry.provider.is_some()) {
        let candidates: Vec<Candidate> = report
            .entries
            .iter()
            .map(|entry| Candidate {
                agent: name.to_string(),
                model: entry.model.clone(),
                effort: entry.effort.clone(),
                provider: entry.provider.clone().expect("mapped above"),
                argv: entry.argv.clone(),
                hands_fragment: entry.hands_fragment.clone(),
                harness: entry.harness.clone(),
                // The hands law reads argv, class and boundary; the
                // resume assessment and the discovery notice are not its
                // terms, and this projection is discarded after that
                // judgment.
                resume: Default::default(),
                hands_notice: None,
                route_overlay: entry.route_overlay.clone(),
                route_credential: entry.route_credential.clone(),
                // The entry's own lowering, refused or composed, never a
                // valid empty one standing in for it (design D5.7).
                lowering: entry.lowering.clone(),
            })
            .collect();
        enforce_model_policy(
            what,
            raw,
            &candidates,
            secrets,
            agents,
            SiteLaw {
                boundary,
                dir,
                agent_hands: report.agent.hands.as_ref(),
            },
            sites,
        )?;
    }
    Ok(())
}

/// The resolved chain as the site's candidates, each composed argv judged
/// as an inline one is.
pub(super) fn resolved_candidates(
    at: ReferenceAt<'_>,
    resolution: &Resolution,
    adapters: &Adapters,
) -> Result<Vec<Candidate>, CompileError> {
    let ReferenceAt {
        engine,
        dir,
        what,
        secrets,
        ..
    } = at;
    // The composed argv faces the SAME secret-reference lint as an inline
    // one (decision 0012), and `{brokkr}` is expanded by the same
    // function, so a resolved seat is an inline seat by construction.
    let mut candidates = Vec::with_capacity(resolution.candidates.len());
    let boxed_hands = at.boundary.is_boxed() && resolution.hands.is_some();
    for candidate in &resolution.candidates {
        refuse_permission_pins(what, candidate, adapters)?;
        lint_secret_refs(what, &candidate.argv, secrets)?;
        let expanded = expand_command(engine, dir, &candidate.argv);
        check_expanded_dispatch(what, candidate, &expanded, adapters, boxed_hands)?;
        candidates.push(Candidate {
            agent: candidate.agent.clone(),
            model: candidate.model.clone(),
            effort: candidate.effort.clone(),
            provider: candidate.provider.clone(),
            argv: expanded,
            hands_fragment: candidate.hands_fragment.clone(),
            harness: candidate.harness.clone(),
            resume: candidate.resume.clone(),
            hands_notice: candidate.hands_notice.clone(),
            route_overlay: candidate.route_overlay.clone(),
            route_credential: candidate.route_credential.clone(),
            lowering: expand_lowering(engine, dir, &candidate.lowering),
        });
    }
    Ok(candidates)
}

/// Refuse any composed link in `report` whose command reads as a different
/// driver dispatch than its adapter's declared `driver` (#1481).
///
/// Every loaded adapter declares a non-empty `driver` (≥ 1 token) and
/// `agents::compose` places `[model_flag, concrete]` (2 tokens) directly
/// behind it, so the prefix after the model pin already has ≥ 3 tokens; later
/// composition segments (`route_overlay`, `effort_flag`, `hands.workspace`,
/// `tool_permissions`) always land at index ≥ 3 and cannot alter tokens 1–2
/// (removal-control invariant pinned by
/// `later_composition_segments_cannot_reach_dispatch_head` in
/// `agents::compose::tests`).
fn loaded_adapter<'a>(
    what: &str,
    provider: &str,
    adapters: &'a Adapters,
) -> Result<&'a Adapter, CompileError> {
    adapters.adapter(provider).ok_or_else(|| {
        CompileError::Invalid(format!(
            "seat '{what}': adapter '{provider}' not found in loaded adapters"
        ))
    })
}

/// Borrow the library adapter named after an inline seat's dispatched driver
/// `kind`, refusing when that adapter's declared `driver` does not read as
/// `kind` (#1481). Every inline adapter borrow in the compiler passes through
/// this one rule.
/// The permission template segment behind an inline-verified `adapter`'s
/// driver verb (#1481).
pub(super) fn inline_template_segment(
    adapter: &Adapter,
) -> Option<brokkr_protocol::native_controls::Segment> {
    let template = brokkr_protocol::native_controls::harness_arguments(&adapter.driver);
    (!template.is_empty()).then(|| {
        brokkr_protocol::native_controls::Segment::new(
            brokkr_protocol::native_controls::Origin::Template,
            template,
        )
    })
}

pub(super) fn inline_adapter<'a>(
    what: &str,
    kind: &str,
    adapters: &'a Adapters,
) -> Result<Option<&'a Adapter>, CompileError> {
    let Some(adapter) = adapters.adapter(kind) else {
        return Ok(None);
    };
    check_dispatch_kind(
        DispatchKind::Driver(kind.to_owned()),
        DispatchKind::of(&adapter.driver),
    )
    .map_err(|mismatch| {
        CompileError::Invalid(format!(
            "seat '{what}': inline command dispatches {}, but adapter '{kind}' declared \
             driver reads as {}; the adapter named '{kind}' must declare a driver that \
             dispatches '{kind}', or be renamed so the inline seat does not borrow its facts",
            mismatch.expected, mismatch.actual
        ))
    })?;
    Ok(Some(adapter))
}

fn check_report_dispatch(
    what: &str,
    report: &Report,
    adapters: &Adapters,
) -> Result<(), CompileError> {
    for entry in &report.entries {
        if entry.gap.is_some() {
            continue;
        }
        let Some(provider) = entry.provider.as_deref() else {
            continue;
        };
        let adapter = loaded_adapter(what, provider, adapters)?;
        if let Err(mismatch) = check_argv_dispatch(&adapter.driver, &entry.argv) {
            return Err(CompileError::Invalid(format!(
                "seat '{what}': adapter '{provider}' declared driver reads as {}, \
                 but composed command reads as {} after model flag and model; \
                 the driver kind must be declared in the adapter's driver array, not \
                 supplied or altered by composition",
                mismatch.expected, mismatch.actual
            )));
        }
    }
    Ok(())
}

/// Refuse a resolved candidate whose expanded command reads as a different
/// driver dispatch than its adapter's declared `driver`, or whose kind token
/// carries a `Transport::expand` placeholder under boxed hands (#1481).
fn check_expanded_dispatch(
    what: &str,
    candidate: &Candidate,
    expanded: &[String],
    adapters: &Adapters,
    boxed_hands: bool,
) -> Result<(), CompileError> {
    let provider = &candidate.provider;
    let adapter = loaded_adapter(what, provider, adapters)?;
    if let Err(mismatch) = check_argv_dispatch(&adapter.driver, expanded) {
        return Err(CompileError::Invalid(format!(
            "seat '{what}': adapter '{provider}' declared driver reads as {}, \
             but composed command reads as {} after placeholder expansion; \
             the driver kind must be declared literally in the adapter's driver array, \
             not supplied or altered by expansion",
            mismatch.expected, mismatch.actual
        )));
    }
    if boxed_hands && !Dispatch::of(expanded).is_exec() {
        if let Some(placeholder) = hands_placeholder_in_kind(expanded) {
            let declared = DispatchKind::of(&adapter.driver);
            return Err(CompileError::Invalid(format!(
                "seat '{what}': adapter '{provider}' declared driver reads as {declared}, \
                 but hands transport expansion would rewrite placeholder '{placeholder}' \
                 in the driver kind token; the driver kind must be declared literally in \
                 the adapter's driver array"
            )));
        }
    }
    Ok(())
}

/// The charter this site will be told, pinned to the read of its library
/// that supplied the bytes the library record pins, and that read, held
/// until the seal.
pub(super) fn bind_charter(
    what: &str,
    resolution: &Resolution,
) -> Result<(CharterPin, LibraryRead), CompileError> {
    // Second council H6: the charter this site will be told, bound to the
    // digest its library record pins, so the dispatch door can compare the
    // bytes it is about to hand over against the bytes the compile read.
    // Rebuild unit 17: its owner is the library the office was loaded
    // from, with that library's own root, whether it stands outside the
    // recipe or inside it.
    // Rebuild unit 18-fix-b (council F1, F2): the pin is the binding of a
    // bound read from the library's directory, which must supply the bytes
    // the library record pins; a charter no such read binds is refused here
    // rather than compiled into a seat every dispatch refuses.
    let source = &resolution.charter_source;
    let refused =
        |clause: String| library_refusal(what, &resolution.agent, &source.reference, &clause);
    let bound = match owned_input(&source.library, &source.reference) {
        Ok(bound) if sha256_bytes(&bound.bytes) == source.digest => bound,
        Ok(_) => {
            return Err(refused(
                "whose bytes changed after its library was loaded".into(),
            ))
        }
        Err(InputFault::Missing(error)) => return Err(refused(missing_clause(&error))),
        Err(InputFault::Place(place)) => return Err(refused(place.to_string())),
    };
    let owner = CharterOwner::Library {
        agent: resolution.agent.clone(),
        root: source.library.clone(),
    };
    let pin = CharterPin::of(owner, &source.reference, resolution.charter.clone(), &bound);
    // Rebuild unit 18-fix-b return (F2): the read is held until the seal,
    // which checks it still stands, its owner included.
    let read = LibraryRead {
        site: what.to_string(),
        agent: resolution.agent.clone(),
        reference: source.reference.clone(),
        digest: source.digest.clone(),
        bytes: bound.bytes.len() as u64,
        held: bound.held,
    };
    Ok((pin, read))
}

#[cfg(test)]
mod tests;
